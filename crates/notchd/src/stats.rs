//! The `Stats` interface and the loop that samples the system.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use notch_core::{Gpu, OBJECT_PATH, Stats};
use nvml_wrapper::Nvml;
use nvml_wrapper::enum_wrappers::device::TemperatureSensor;
use sysinfo::{Components, Disks, Networks, System};
use tokio::sync::watch;
use zbus::object_server::SignalEmitter;
use zbus::{Connection, interface};

use crate::State;

pub struct StatsIface;

#[interface(name = "io.github.jayantparashar10.Notch.Stats")]
impl StatsIface {
    #[zbus(signal)]
    pub async fn stats_updated(emitter: &SignalEmitter<'_>, json: &str) -> zbus::Result<()>;
}

/// Samples often while the panel is open and rarely while it is closed (both set in the config).
/// GPUs are read only while it is open.
pub async fn run(
    service: Connection,
    state: Arc<Mutex<State>>,
    mut panel_open: watch::Receiver<bool>,
) -> zbus::Result<()> {
    let emitter = SignalEmitter::new(&service, OBJECT_PATH)?;
    let mut collector = Collector::new();
    loop {
        let open = *panel_open.borrow_and_update();
        // NVML's first use can take a while; keep it off the D-Bus thread.
        let (back, stats) = tokio::task::spawn_blocking(move || {
            let stats = collector.sample(open);
            (collector, stats)
        })
        .await
        .expect("sampling does not panic");
        collector = back;

        let wait = {
            let mut state = state.lock().unwrap();
            state.stats = Some(stats.clone());
            if open {
                state.config.stats_open_interval
            } else {
                state.config.stats_closed_interval
            }
        };
        let json = serde_json::to_string(&stats).expect("Stats always serializes");
        StatsIface::stats_updated(&emitter, &json).await?;

        tokio::select! {
            _ = tokio::time::sleep(wait) => {}
            changed = panel_open.changed() => {
                if changed.is_err() {
                    return Ok(());
                }
            }
        }
    }
}

struct Collector {
    system: System,
    networks: Networks,
    disks: Disks,
    components: Components,
    last_network_refresh: Instant,
    /// Loaded on the first GPU read; `None` inside means NVML is not available.
    nvml: Option<Option<Nvml>>,
    igpu: Option<PathBuf>,
}

impl Collector {
    fn new() -> Self {
        Collector {
            system: System::new().expect("sysinfo supports Linux"),
            networks: Networks::new_with_refreshed_list().expect("sysinfo supports Linux"),
            disks: Disks::new_with_refreshed_list().expect("sysinfo supports Linux"),
            components: Components::new_with_refreshed_list().expect("sysinfo supports Linux"),
            last_network_refresh: Instant::now(),
            nvml: None,
            igpu: find_igpu(Path::new("/sys/class/drm")),
        }
    }

    fn sample(&mut self, with_gpu: bool) -> Stats {
        self.system.refresh_cpu_usage();
        self.system.refresh_memory();
        self.disks.refresh(false);
        self.components.refresh(false);

        let seconds = self.last_network_refresh.elapsed().as_secs_f64();
        self.networks.refresh(true);
        self.last_network_refresh = Instant::now();
        let (rx, tx) = self
            .networks
            .iter()
            .filter(|(name, _)| name.to_str().is_some_and(counts_as_traffic))
            .fold((0, 0), |(rx, tx), (_, data)| {
                (rx + data.received(), tx + data.transmitted())
            });

        let root = self
            .disks
            .iter()
            .find(|d| d.mount_point() == Path::new("/"));
        let (disk_total, disk_free) =
            root.map_or((0, 0), |d| (d.total_space(), d.available_space()));

        Stats {
            cpu_percent: self.system.global_cpu_usage(),
            cpu_cores: self.system.cpus().iter().map(|c| c.usage()).collect(),
            cpu_temp_c: self
                .temperature("k10temp Tctl")
                .or_else(|| self.temperature("coretemp Package id 0")),
            mem_used: self.system.used_memory(),
            mem_total: self.system.total_memory(),
            swap_used: self.system.used_swap(),
            swap_total: self.system.total_swap(),
            net_rx_per_s: (rx as f64 / seconds) as u64,
            net_tx_per_s: (tx as f64 / seconds) as u64,
            disk_used: disk_total - disk_free,
            disk_total,
            nvidia: if with_gpu { self.nvidia() } else { None },
            igpu: if with_gpu { self.igpu() } else { None },
        }
    }

    fn temperature(&self, label: &str) -> Option<f32> {
        self.components
            .iter()
            .find(|c| c.label() == label)
            .and_then(|c| c.temperature())
    }

    fn nvidia(&mut self) -> Option<Gpu> {
        let nvml = self.nvml.get_or_insert_with(|| {
            Nvml::init()
                .map_err(|e| eprintln!("notchd: NVIDIA GPU stats unavailable: {e}"))
                .ok()
        });
        let device = nvml.as_ref()?.device_by_index(0).ok()?;
        let memory = device.memory_info().ok()?;
        Some(Gpu {
            busy_percent: device.utilization_rates().ok()?.gpu,
            mem_used: memory.used,
            mem_total: memory.total,
            temp_c: device
                .temperature(TemperatureSensor::Gpu)
                .ok()
                .map(|t| t as f32),
        })
    }

    fn igpu(&self) -> Option<Gpu> {
        let device = self.igpu.as_ref()?;
        let read = |file: &str| -> Option<u64> {
            std::fs::read_to_string(device.join(file))
                .ok()?
                .trim()
                .parse()
                .ok()
        };
        Some(Gpu {
            busy_percent: read("gpu_busy_percent")? as u32,
            mem_used: read("mem_info_vram_used").unwrap_or(0),
            mem_total: read("mem_info_vram_total").unwrap_or(0),
            temp_c: self.temperature("amdgpu edge"),
        })
    }
}

/// Physical interfaces only: loopback and container or VM bridges would count traffic twice.
fn counts_as_traffic(interface: &str) -> bool {
    interface != "lo"
        && !["docker", "veth", "br-", "virbr"]
            .iter()
            .any(|prefix| interface.starts_with(prefix))
}

/// The first DRM device that reports `gpu_busy_percent` (amdgpu does).
fn find_igpu(drm: &Path) -> Option<PathBuf> {
    let mut cards: Vec<PathBuf> = std::fs::read_dir(drm)
        .ok()?
        .filter_map(|entry| entry.ok().map(|e| e.path().join("device")))
        .filter(|device| device.join("gpu_busy_percent").exists())
        .collect();
    cards.sort();
    cards.into_iter().next()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_physical_interfaces_only() {
        assert!(counts_as_traffic("wlo1"));
        assert!(counts_as_traffic("enp3s0"));
        assert!(!counts_as_traffic("lo"));
        assert!(!counts_as_traffic("docker0"));
        assert!(!counts_as_traffic("veth1a2b3c"));
        assert!(!counts_as_traffic("br-0f1e2d"));
    }

    #[test]
    fn finds_the_device_with_gpu_busy_percent() {
        let drm = std::env::temp_dir().join(format!("notch-drm-test-{}", std::process::id()));
        for card in ["card1", "card2"] {
            std::fs::create_dir_all(drm.join(card).join("device")).unwrap();
        }
        std::fs::write(drm.join("card2/device/gpu_busy_percent"), "7\n").unwrap();
        assert_eq!(find_igpu(&drm), Some(drm.join("card2/device")));
        std::fs::remove_dir_all(drm).unwrap();
    }
}
