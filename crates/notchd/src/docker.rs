//! The `Docker` interface and the loop that lists containers while the panel is open.

use std::sync::{Arc, Mutex};

use bollard::models::{ContainerStatsResponse, ContainerSummary, ContainerSummaryStateEnum};
use bollard::query_parameters::{ListContainersOptionsBuilder, StatsOptionsBuilder};
use futures_util::StreamExt;
use futures_util::future::join_all;
use notch_core::{Container, Docker, OBJECT_PATH};
use tokio::sync::{Notify, watch};
use zbus::object_server::SignalEmitter;
use zbus::{Connection, fdo, interface};

use crate::State;

/// The Docker client, or why there is none (for example a broken Docker context).
pub type Client = Result<bollard::Docker, String>;

pub fn client() -> Client {
    bollard::Docker::connect_with_local_defaults().map_err(|e| describe(&e))
}

pub struct DockerIface {
    pub client: Client,
    /// Wakes the loop so a start or stop shows at once.
    pub refresh: Arc<Notify>,
}

#[interface(name = "io.github.jayantparashar10.Notch.Docker")]
impl DockerIface {
    async fn start(&self, id: &str) -> fdo::Result<()> {
        let result = self.docker()?.start_container(id, None).await;
        self.done(result)
    }

    async fn stop(&self, id: &str) -> fdo::Result<()> {
        let result = self.docker()?.stop_container(id, None).await;
        self.done(result)
    }

    async fn restart(&self, id: &str) -> fdo::Result<()> {
        let result = self.docker()?.restart_container(id, None).await;
        self.done(result)
    }

    #[zbus(signal)]
    pub async fn containers_changed(emitter: &SignalEmitter<'_>, json: &str) -> zbus::Result<()>;
}

impl DockerIface {
    fn docker(&self) -> fdo::Result<&bollard::Docker> {
        self.client
            .as_ref()
            .map_err(|e| fdo::Error::Failed(e.clone()))
    }

    fn done<T>(&self, result: Result<T, bollard::errors::Error>) -> fdo::Result<()> {
        self.refresh.notify_one();
        result
            .map(|_| ())
            .map_err(|e| fdo::Error::Failed(describe(&e)))
    }
}

/// Lists containers while the panel is open (interval set in the config); nothing while it is closed.
pub async fn run(
    service: Connection,
    state: Arc<Mutex<State>>,
    client: Client,
    refresh: Arc<Notify>,
    mut panel_open: watch::Receiver<bool>,
) -> zbus::Result<()> {
    let emitter = SignalEmitter::new(&service, OBJECT_PATH)?;
    loop {
        if !*panel_open.borrow_and_update() {
            if panel_open.changed().await.is_err() {
                return Ok(());
            }
            continue;
        }

        let containers = match &client {
            Ok(docker) => collect(docker).await,
            Err(e) => Docker {
                error: Some(e.clone()),
                containers: Vec::new(),
            },
        };
        let (changed, wait) = {
            let mut state = state.lock().unwrap();
            let changed = state.docker.as_ref() != Some(&containers);
            state.docker = Some(containers.clone());
            (changed, state.config.docker_interval)
        };
        if changed {
            let json = serde_json::to_string(&containers).expect("Docker always serializes");
            DockerIface::containers_changed(&emitter, &json).await?;
        }

        tokio::select! {
            _ = tokio::time::sleep(wait) => {}
            _ = refresh.notified() => {}
            _ = panel_open.changed() => {}
        }
    }
}

async fn collect(docker: &bollard::Docker) -> Docker {
    let options = ListContainersOptionsBuilder::new().all(true).build();
    let summaries = match docker.list_containers(Some(options)).await {
        Ok(summaries) => summaries,
        Err(e) => {
            return Docker {
                error: Some(describe(&e)),
                containers: Vec::new(),
            };
        }
    };
    let mut containers: Vec<Container> = join_all(summaries.into_iter().map(|summary| async {
        let mut container = container(summary);
        if container.running {
            container.cpu_percent = cpu_percent(docker, &container.id).await;
        }
        container
    }))
    .await;
    containers.sort_by(|a, b| b.running.cmp(&a.running).then_with(|| a.name.cmp(&b.name)));
    Docker {
        error: None,
        containers,
    }
}

fn container(summary: ContainerSummary) -> Container {
    let name = summary
        .names
        .and_then(|names| names.into_iter().next())
        .unwrap_or_default();
    Container {
        id: summary.id.unwrap_or_default(),
        name: name.trim_start_matches('/').to_owned(),
        image: short_image(summary.image.unwrap_or_default()),
        running: summary.state == Some(ContainerSummaryStateEnum::RUNNING),
        status: summary.status.unwrap_or_default(),
        cpu_percent: None,
    }
}

/// An untagged image is listed by digest; shorten it to 12 characters as `docker ps` does.
fn short_image(image: String) -> String {
    match image.strip_prefix("sha256:") {
        Some(digest) => digest.chars().take(12).collect(),
        None => image,
    }
}

/// Docker waits about a second to include the previous sample, which the percentage needs.
async fn cpu_percent(docker: &bollard::Docker, id: &str) -> Option<f32> {
    let options = StatsOptionsBuilder::new()
        .stream(false)
        .one_shot(false)
        .build();
    let stats = docker.stats(id, Some(options)).next().await?.ok()?;
    cpu_from_stats(&stats)
}

/// Scaled so one fully busy core reads 100%, as `docker stats` shows it.
fn cpu_from_stats(stats: &ContainerStatsResponse) -> Option<f32> {
    let now = stats.cpu_stats.as_ref()?;
    let before = stats.precpu_stats.as_ref()?;
    let container = now.cpu_usage.as_ref()?.total_usage? as f64
        - before.cpu_usage.as_ref()?.total_usage.unwrap_or(0) as f64;
    let system = now.system_cpu_usage? as f64 - before.system_cpu_usage.unwrap_or(0) as f64;
    if system <= 0.0 {
        return None;
    }
    Some((container / system * f64::from(now.online_cpus?) * 100.0) as f32)
}

/// One line for the widget.
fn describe(error: &bollard::errors::Error) -> String {
    if let bollard::errors::Error::SocketNotFoundError(_) = error {
        return "Docker is not running".into();
    }
    let mut source: Option<&dyn std::error::Error> = Some(error);
    while let Some(err) = source {
        if let Some(io) = err.downcast_ref::<std::io::Error>() {
            match io.kind() {
                std::io::ErrorKind::PermissionDenied => {
                    return "No permission to use Docker (is your user in the docker group?)"
                        .into();
                }
                std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused => {
                    return "Docker is not running".into();
                }
                _ => {}
            }
        }
        source = err.source();
    }
    format!("Docker: {error}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use bollard::models::{ContainerCpuStats, ContainerCpuUsage};

    fn cpu(total: u64, system: u64) -> ContainerCpuStats {
        ContainerCpuStats {
            cpu_usage: Some(ContainerCpuUsage {
                total_usage: Some(total),
                ..Default::default()
            }),
            system_cpu_usage: Some(system),
            online_cpus: Some(16),
            ..Default::default()
        }
    }

    #[test]
    fn cpu_matches_docker_stats_formula() {
        // The container used 1/16 of all CPU time: one full core of sixteen.
        let stats = ContainerStatsResponse {
            cpu_stats: Some(cpu(2_000, 32_000)),
            precpu_stats: Some(cpu(1_000, 16_000)),
            ..Default::default()
        };
        assert_eq!(cpu_from_stats(&stats), Some(100.0));
        let idle = ContainerStatsResponse {
            cpu_stats: Some(cpu(1_000, 16_000)),
            precpu_stats: Some(cpu(1_000, 16_000)),
            ..Default::default()
        };
        assert_eq!(cpu_from_stats(&idle), None);
    }

    #[test]
    fn untagged_images_are_shortened() {
        assert_eq!(
            short_image("sha256:b1d9df8ab81559494794e522b380878cf9ba82".into()),
            "b1d9df8ab815"
        );
        assert_eq!(short_image("busybox:latest".into()), "busybox:latest");
    }

    #[test]
    fn missing_socket_means_not_running() {
        let error = bollard::errors::Error::SocketNotFoundError("/run/docker.sock".into());
        assert_eq!(describe(&error), "Docker is not running");
    }

    #[test]
    fn summary_becomes_a_container() {
        let summary = ContainerSummary {
            id: Some("abc".into()),
            names: Some(vec!["/web".into()]),
            image: Some("nginx".into()),
            state: Some(ContainerSummaryStateEnum::RUNNING),
            status: Some("Up 5 minutes".into()),
            ..Default::default()
        };
        let container = container(summary);
        assert_eq!(container.name, "web");
        assert!(container.running);
        assert_eq!(container.status, "Up 5 minutes");
    }
}
