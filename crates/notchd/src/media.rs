//! The `Media` interface and the loop that follows MPRIS players.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::StreamExt;
use notch_core::{Media, OBJECT_PATH, Palette};
use tokio::sync::mpsc;
use url::Url;
use zbus::fdo::{self, DBusProxy, PropertiesProxy};
use zbus::names::InterfaceName;
use zbus::object_server::SignalEmitter;
use zbus::proxy::CacheProperties;
use zbus::{Connection, MatchRule, MessageStream, interface, message};

use crate::config::{self, FallbackRule};
use crate::mpris::{self, PlayerEntry, PlayerProxy, Players};
use crate::{State, art, palette};

pub struct MediaIface {
    pub state: Arc<Mutex<State>>,
    /// The bus the players are on; the session bus except while testing in the devkit session.
    pub source: Connection,
}

#[interface(name = "io.github.jayantparashar10.Notch.Media")]
impl MediaIface {
    async fn play_pause(&self) -> fdo::Result<()> {
        Ok(self.active_player().await?.play_pause().await?)
    }

    async fn next(&self) -> fdo::Result<()> {
        Ok(self.active_player().await?.next().await?)
    }

    async fn previous(&self) -> fdo::Result<()> {
        Ok(self.active_player().await?.previous().await?)
    }

    #[zbus(signal)]
    pub async fn media_changed(emitter: &SignalEmitter<'_>, json: &str) -> zbus::Result<()>;

    #[zbus(signal)]
    pub async fn palette_changed(emitter: &SignalEmitter<'_>, json: &str) -> zbus::Result<()>;
}

/// Where the active track's artwork comes from. The title is part of it because browsers
/// can reuse one artwork URL for a new track.
#[derive(Clone, PartialEq)]
struct ArtKey {
    bus: String,
    title: String,
    url: Option<String>,
}

#[derive(Default)]
struct Art {
    key: Option<ArtKey>,
    /// The stored copy the extension is showing.
    path: Option<PathBuf>,
}

type Loaded = (ArtKey, Option<(PathBuf, Palette)>);

impl MediaIface {
    async fn active_player(&self) -> fdo::Result<PlayerProxy<'static>> {
        let bus = self.state.lock().unwrap().active_bus.clone();
        let bus = bus.ok_or_else(|| fdo::Error::Failed("no media player".into()))?;
        Ok(PlayerProxy::builder(&self.source)
            .destination(bus)
            .cache_properties(CacheProperties::No)
            .build()
            .await?)
    }
}

pub async fn run(
    service: Connection,
    source: Connection,
    state: Arc<Mutex<State>>,
    mut panel_open: tokio::sync::watch::Receiver<bool>,
) -> zbus::Result<()> {
    let emitter = SignalEmitter::new(&service, OBJECT_PATH)?;
    let dbus = DBusProxy::new(&source).await?;
    let mut owner_changes = dbus.receive_name_owner_changed().await?;
    let rule = MatchRule::builder()
        .msg_type(message::Type::Signal)
        .interface("org.freedesktop.DBus.Properties")
        .member("PropertiesChanged")
        .path(mpris::PATH)
        .arg(0, mpris::PLAYER_IFACE)
        .build()?;
    let mut prop_changes = MessageStream::for_match_rule(rule, &source, None).await?;

    let palettes = Arc::new(Mutex::new(HashMap::new()));
    let (loaded_tx, mut loaded_rx) = mpsc::unbounded_channel::<Loaded>();
    let mut art = Art::default();

    let mut players = Players::default();
    for name in dbus.list_names().await? {
        if mpris::is_player(&name)
            && let Some(entry) = load_player(&source, &name).await
        {
            players.add(entry);
        }
    }
    let config = state.lock().unwrap().config.clone();
    update_art(
        &emitter,
        &state,
        &players,
        &config.fallback,
        &mut art,
        &palettes,
        &loaded_tx,
    )
    .await?;
    publish(&emitter, &state, &players, &art).await?;

    let mut tick = tokio::time::interval(Duration::from_secs(1));
    loop {
        tokio::select! {
            Some(signal) = owner_changes.next() => {
                let args = signal.args()?;
                let name = args.name().as_str();
                if mpris::is_player(name) {
                    players.remove(name);
                    if args.new_owner().is_some()
                        && let Some(entry) = load_player(&source, name).await
                    {
                        players.add(entry);
                    }
                }
            }
            Some(Ok(msg)) = prop_changes.next() => {
                let sender = msg.header().sender().map(|s| s.to_string());
                if let Some(bus) = sender.and_then(|s| players.bus_for_unique(&s))
                    && let Some(all) = player_props(&source, &bus).await
                {
                    players.update(&bus, mpris::parse_props(&all));
                }
            }
            // Position is not signalled; read it while the panel shows it.
            _ = tick.tick() => {
                if *panel_open.borrow()
                    && let Some(active) = players.active_mut()
                    && active.props.playing
                    && let Some(position) = position(&source, &active.bus).await
                {
                    active.props.position_us = position;
                }
            }
            Ok(()) = panel_open.changed() => {
                if *panel_open.borrow_and_update()
                    && let Some(bus) = players.active().map(|p| p.bus.clone())
                    && let Some(all) = player_props(&source, &bus).await
                {
                    players.update(&bus, mpris::parse_props(&all));
                }
            }
            Some((key, loaded)) = loaded_rx.recv() => {
                let (path, palette) = loaded.unzip();
                if art.key.as_ref() == Some(&key) {
                    replace_art_file(&mut art, path);
                    set_palette(&emitter, &state, palette).await?;
                } else if let Some(path) = path
                    && art.path.as_ref() != Some(&path)
                {
                    // The track changed while this was loading.
                    let _ = std::fs::remove_file(path);
                }
            }
        }
        let config = state.lock().unwrap().config.clone();
        update_art(
            &emitter,
            &state,
            &players,
            &config.fallback,
            &mut art,
            &palettes,
            &loaded_tx,
        )
        .await?;
        publish(&emitter, &state, &players, &art).await?;
    }
}

/// Starts loading the active track's artwork when it changes. Without artwork or a matching
/// fallback rule, the default colours are used.
async fn update_art(
    emitter: &SignalEmitter<'_>,
    state: &Mutex<State>,
    players: &Players,
    rules: &[FallbackRule],
    art: &mut Art,
    palettes: &Arc<Mutex<HashMap<u64, Palette>>>,
    loaded_tx: &mpsc::UnboundedSender<Loaded>,
) -> zbus::Result<()> {
    let key = players.active().map(|p| ArtKey {
        bus: p.bus.clone(),
        title: p.props.title.clone(),
        url: p.props.art_url.clone().or_else(|| {
            config::fallback_image(rules, &p.identity, &p.bus, &p.props.title)
                .and_then(|path| Url::from_file_path(path).ok())
                .map(String::from)
        }),
    });
    if key == art.key {
        return Ok(());
    }
    art.key = key.clone();

    let Some((key, url)) = key.and_then(|k| k.url.clone().map(|url| (k, url))) else {
        replace_art_file(art, None);
        return set_palette(emitter, state, None).await;
    };
    let palettes = palettes.clone();
    let loaded_tx = loaded_tx.clone();
    tokio::task::spawn_blocking(move || {
        // The loop may have ended; then nobody needs the result.
        let _ = loaded_tx.send((key, load_art(&url, &palettes)));
    });
    Ok(())
}

/// The stored copy and its palette, or `None` if the artwork cannot be read or decoded.
fn load_art(url: &str, palettes: &Mutex<HashMap<u64, Palette>>) -> Option<(PathBuf, Palette)> {
    let bytes = art::fetch(url)?;
    let hash = art::hash(&bytes);
    let cached = palettes.lock().unwrap().get(&hash).cloned();
    let palette = match cached {
        Some(palette) => palette,
        None => {
            let palette = palette::from_image(&bytes)?;
            palettes.lock().unwrap().insert(hash, palette.clone());
            palette
        }
    };
    Some((art::store(&art::cache_dir(), hash, &bytes)?, palette))
}

/// Shows `path` and deletes the previous copy, unless both tracks share the artwork.
fn replace_art_file(art: &mut Art, path: Option<PathBuf>) {
    if let Some(old) = art.path.take()
        && Some(&old) != path.as_ref()
    {
        let _ = std::fs::remove_file(old);
    }
    art.path = path;
}

async fn set_palette(
    emitter: &SignalEmitter<'_>,
    state: &Mutex<State>,
    palette: Option<Palette>,
) -> zbus::Result<()> {
    {
        let mut state = state.lock().unwrap();
        if state.palette == palette {
            return Ok(());
        }
        state.palette = palette.clone();
    }
    let json = serde_json::to_string(&palette).expect("Palette always serializes");
    MediaIface::palette_changed(emitter, &json).await
}

async fn publish(
    emitter: &SignalEmitter<'_>,
    state: &Mutex<State>,
    players: &Players,
    art: &Art,
) -> zbus::Result<()> {
    let media = players.active().map(|p| Media {
        player: p.identity.clone(),
        playing: p.props.playing,
        title: p.props.title.clone(),
        artist: p.props.artist.clone(),
        art_path: art.path.as_ref().map(|p| p.display().to_string()),
        length_us: p.props.length_us,
        position_us: p.props.position_us,
    });
    {
        let mut state = state.lock().unwrap();
        state.active_bus = players.active().map(|p| p.bus.clone());
        if state.media == media {
            return Ok(());
        }
        state.media = media.clone();
    }
    let json = serde_json::to_string(&media).expect("Media always serializes");
    MediaIface::media_changed(emitter, &json).await
}

async fn properties(source: &Connection, bus: &str) -> Option<PropertiesProxy<'static>> {
    PropertiesProxy::builder(source)
        .destination(bus.to_owned())
        .path(mpris::PATH)
        .cache_properties(CacheProperties::No)
        .build()
        .await
        .ok()
}

async fn player_props(
    source: &Connection,
    bus: &str,
) -> Option<std::collections::HashMap<String, zbus::OwnedVariant>> {
    let iface = InterfaceName::from_static_str_unchecked(mpris::PLAYER_IFACE);
    properties(source, bus).await?.get_all(iface).await.ok()
}

async fn position(source: &Connection, bus: &str) -> Option<i64> {
    let iface = InterfaceName::from_static_str_unchecked(mpris::PLAYER_IFACE);
    let value = properties(source, bus)
        .await?
        .get(iface, "Position")
        .await
        .ok()?;
    mpris::int(&value)
}

// A player that vanishes while it is being read is skipped.
async fn load_player(source: &Connection, bus: &str) -> Option<PlayerEntry> {
    let dbus = DBusProxy::new(source).await.ok()?;
    let unique = dbus.get_name_owner(bus.try_into().ok()?).await.ok()?;
    let root = InterfaceName::from_static_str_unchecked(mpris::ROOT_IFACE);
    let identity = properties(source, bus)
        .await?
        .get(root, "Identity")
        .await
        .ok();
    let identity = identity
        .and_then(|v| <&str>::try_from(&v).ok().map(str::to_owned))
        .unwrap_or_else(|| bus.trim_start_matches(mpris::PREFIX).to_owned());
    let props = mpris::parse_props(&player_props(source, bus).await?);
    Some(PlayerEntry {
        bus: bus.to_owned(),
        unique: unique.to_string(),
        identity,
        props,
    })
}
