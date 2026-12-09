mod agents;
mod art;
mod config;
mod docker;
mod markup;
mod media;
mod mpris;
mod palette;
mod stats;
mod update;

use std::sync::{Arc, Mutex};

use notch_core::{BUS_NAME, CONTRACT, Docker, Media, OBJECT_PATH, Palette, Snapshot, Stats};
use tokio::sync::watch;
use zbus::fdo::{RequestNameFlags, RequestNameReply};
use zbus::object_server::SignalEmitter;
use zbus::{Connection, connection, interface};

use crate::agents::{AgentsIface, Tracker};
use crate::config::Config;
use crate::docker::DockerIface;
use crate::media::MediaIface;
use crate::stats::StatsIface;
use crate::update::UpdateIface;

#[derive(Default)]
pub struct State {
    pub panel_open: bool,
    pub media: Option<Media>,
    pub palette: Option<Palette>,
    /// Bus name of the active media player.
    pub active_bus: Option<String>,
    pub stats: Option<Stats>,
    pub agents: Tracker,
    pub docker: Option<Docker>,
    pub config: Arc<Config>,
}

pub struct Control {
    state: Arc<Mutex<State>>,
    panel_open: watch::Sender<bool>,
}

#[interface(name = "io.github.jayantparashar10.Notch.Control")]
impl Control {
    fn set_panel_open(&mut self, open: bool) {
        self.state.lock().unwrap().panel_open = open;
        self.panel_open.send_replace(open);
    }

    fn get_snapshot(&self) -> String {
        let state = self.state.lock().unwrap();
        let snapshot = Snapshot {
            contract: CONTRACT,
            panel_open: state.panel_open,
            ui: state.config.ui(),
            media: state.media.clone(),
            palette: state.palette.clone(),
            stats: state.stats.clone(),
            agents: state.agents.agents(&state.config.glow),
            docker: state.docker.clone(),
        };
        serde_json::to_string(&snapshot).expect("Snapshot always serializes")
    }

    #[zbus(signal)]
    pub async fn config_changed(emitter: &SignalEmitter<'_>, json: &str) -> zbus::Result<()>;
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> zbus::Result<()> {
    let config = config::load().unwrap_or_else(|e| {
        eprintln!("notchd: using the default settings: {e}");
        Config::default()
    });
    let state = Arc::new(Mutex::new(State {
        config: Arc::new(config),
        ..State::default()
    }));
    let (open_tx, open_rx) = watch::channel(false);

    // For testing in the devkit session: serve there, but follow the real session's players.
    let source = match std::env::var("NOTCHD_MEDIA_BUS") {
        Ok(address) => Some(
            connection::Builder::address(address.as_str())
                .build()
                .await?,
        ),
        Err(_) => None,
    };
    let service = connection::Builder::session().build().await?;
    let source: Connection = source.unwrap_or_else(|| service.clone());

    let server = service.object_server();
    let control = Control {
        state: state.clone(),
        panel_open: open_tx,
    };
    server.at(OBJECT_PATH, control).await?;
    let media = MediaIface {
        state: state.clone(),
        source: source.clone(),
    };
    server.at(OBJECT_PATH, media).await?;
    server.at(OBJECT_PATH, StatsIface).await?;
    let agents = AgentsIface {
        state: state.clone(),
    };
    server.at(OBJECT_PATH, agents).await?;
    let docker_client = docker::client();
    let docker_refresh = Arc::new(tokio::sync::Notify::new());
    let docker = DockerIface {
        client: docker_client.clone(),
        refresh: docker_refresh.clone(),
    };
    server.at(OBJECT_PATH, docker).await?;
    server.at(OBJECT_PATH, UpdateIface::default()).await?;

    // Claim the name only once the objects exist, and never take it from a running notchd.
    let reply = service
        .request_name_with_flags(BUS_NAME, RequestNameFlags::DO_NOT_QUEUE)
        .await?;
    if reply != RequestNameReply::PrimaryOwner {
        return Err(zbus::Error::NameTaken);
    }

    tokio::try_join!(
        media::run(service.clone(), source, state.clone(), open_rx.clone()),
        stats::run(service.clone(), state.clone(), open_rx.clone()),
        agents::run(service.clone(), state.clone()),
        docker::run(
            service.clone(),
            state.clone(),
            docker_client,
            docker_refresh,
            open_rx
        ),
        config::run(service, state),
    )?;
    Ok(())
}
