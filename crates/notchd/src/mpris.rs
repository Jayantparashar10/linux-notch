//! MPRIS player state, and which player is active.

use std::collections::HashMap;

use zbus::{OwnedVariant, proxy};

pub const PREFIX: &str = "org.mpris.MediaPlayer2.";
pub const PATH: &str = "/org/mpris/MediaPlayer2";
pub const ROOT_IFACE: &str = "org.mpris.MediaPlayer2";
pub const PLAYER_IFACE: &str = "org.mpris.MediaPlayer2.Player";

/// playerctld re-exports whichever player is active, so following it would show every track twice.
pub fn is_player(bus: &str) -> bool {
    bus.starts_with(PREFIX) && bus != "org.mpris.MediaPlayer2.playerctld"
}

#[proxy(
    interface = "org.mpris.MediaPlayer2.Player",
    default_path = "/org/mpris/MediaPlayer2"
)]
pub trait Player {
    fn play_pause(&self) -> zbus::Result<()>;
    fn next(&self) -> zbus::Result<()>;
    fn previous(&self) -> zbus::Result<()>;
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Props {
    pub playing: bool,
    pub title: String,
    pub artist: String,
    pub art_url: Option<String>,
    pub length_us: i64,
    pub position_us: i64,
}

/// Reads the `org.mpris.MediaPlayer2.Player` properties. Missing or mistyped values are left empty.
pub fn parse_props(all: &HashMap<String, OwnedVariant>) -> Props {
    let mut props = Props {
        playing: all.get("PlaybackStatus").and_then(string).as_deref() == Some("Playing"),
        position_us: all.get("Position").and_then(int).unwrap_or(0),
        ..Props::default()
    };
    let Some(metadata) = all.get("Metadata").and_then(dict) else {
        return props;
    };
    props.title = metadata
        .get("xesam:title")
        .and_then(string)
        .unwrap_or_default();
    props.artist = metadata
        .get("xesam:artist")
        .and_then(artists)
        .unwrap_or_default();
    props.art_url = metadata
        .get("mpris:artUrl")
        .and_then(string)
        .filter(|url| !url.is_empty());
    props.length_us = metadata.get("mpris:length").and_then(int).unwrap_or(0);
    props
}

fn string(v: &OwnedVariant) -> Option<String> {
    <&str>::try_from(v).ok().map(str::to_owned)
}

// The spec says int64, but some players send uint64.
pub fn int(v: &OwnedVariant) -> Option<i64> {
    i64::try_from(v)
        .ok()
        .or_else(|| u64::try_from(v).ok().map(|n| n as i64))
}

fn dict(v: &OwnedVariant) -> Option<HashMap<String, OwnedVariant>> {
    HashMap::try_from(v.try_clone().ok()?).ok()
}

// The spec says a list of strings, but some players send one string.
fn artists(v: &OwnedVariant) -> Option<String> {
    let list = Vec::<String>::try_from(v.try_clone().ok()?);
    list.map(|names| names.join(", "))
        .ok()
        .or_else(|| string(v))
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlayerEntry {
    /// Well-known name, for example `org.mpris.MediaPlayer2.spotify`.
    pub bus: String,
    /// Unique name that owns `bus`; signals arrive from this name.
    pub unique: String,
    pub identity: String,
    pub props: Props,
}

/// All players, the one that most recently started playing first.
#[derive(Debug, Default)]
pub struct Players(Vec<PlayerEntry>);

impl Players {
    pub fn add(&mut self, entry: PlayerEntry) {
        self.remove(&entry.bus);
        if entry.props.playing {
            self.0.insert(0, entry);
        } else {
            self.0.push(entry);
        }
    }

    pub fn remove(&mut self, bus: &str) {
        self.0.retain(|p| p.bus != bus);
    }

    pub fn bus_for_unique(&self, unique: &str) -> Option<String> {
        self.0
            .iter()
            .find(|p| p.unique == unique)
            .map(|p| p.bus.clone())
    }

    pub fn update(&mut self, bus: &str, props: Props) {
        let Some(i) = self.0.iter().position(|p| p.bus == bus) else {
            return;
        };
        let started = props.playing && !self.0[i].props.playing;
        self.0[i].props = props;
        if started {
            let entry = self.0.remove(i);
            self.0.insert(0, entry);
        }
    }

    pub fn active(&self) -> Option<&PlayerEntry> {
        self.0.first()
    }

    pub fn active_mut(&mut self) -> Option<&mut PlayerEntry> {
        self.0.first_mut()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::Variant;

    fn ov(v: Variant<'_>) -> OwnedVariant {
        OwnedVariant::try_from(v).unwrap()
    }

    fn entry(bus: &str, playing: bool) -> PlayerEntry {
        PlayerEntry {
            bus: bus.into(),
            unique: format!(":1.{bus}"),
            identity: bus.into(),
            props: Props {
                playing,
                ..Props::default()
            },
        }
    }

    fn order(players: &Players) -> Vec<&str> {
        players.0.iter().map(|p| p.bus.as_str()).collect()
    }

    #[test]
    fn parses_chromium_metadata() {
        let metadata: HashMap<&str, Variant> = HashMap::from([
            ("xesam:title", Variant::from("Song")),
            ("xesam:artist", Variant::from(vec!["T-Series"])),
            (
                "mpris:artUrl",
                Variant::from("file:///tmp/.org.chromium.Chromium.gQZoWj"),
            ),
            ("mpris:length", Variant::from(255_141_000_i64)),
        ]);
        let all = HashMap::from([
            ("PlaybackStatus".to_string(), ov(Variant::from("Playing"))),
            ("Position".to_string(), ov(Variant::from(1_000_i64))),
            ("Metadata".to_string(), ov(Variant::from(metadata))),
        ]);
        assert_eq!(
            parse_props(&all),
            Props {
                playing: true,
                title: "Song".into(),
                artist: "T-Series".into(),
                art_url: Some("file:///tmp/.org.chromium.Chromium.gQZoWj".into()),
                length_us: 255_141_000,
                position_us: 1_000,
            }
        );
    }

    #[test]
    fn accepts_off_spec_types_and_missing_fields() {
        let metadata: HashMap<&str, Variant> = HashMap::from([
            ("xesam:artist", Variant::from("One Artist")),
            ("mpris:length", Variant::from(5_u64)),
            ("mpris:artUrl", Variant::from("")),
        ]);
        let all = HashMap::from([
            ("PlaybackStatus".to_string(), ov(Variant::from("Paused"))),
            ("Metadata".to_string(), ov(Variant::from(metadata))),
        ]);
        let props = parse_props(&all);
        assert!(!props.playing);
        assert_eq!(props.artist, "One Artist");
        assert_eq!(props.length_us, 5);
        assert_eq!(props.art_url, None);
        assert_eq!(parse_props(&HashMap::new()), Props::default());
    }

    #[test]
    fn ignores_playerctld() {
        assert!(is_player("org.mpris.MediaPlayer2.chromium.instance25794"));
        assert!(!is_player("org.mpris.MediaPlayer2.playerctld"));
        assert!(!is_player("org.gnome.Shell"));
    }

    #[test]
    fn most_recently_started_player_is_active() {
        let mut players = Players::default();
        players.add(entry("a", false));
        players.add(entry("b", true));
        players.add(entry("c", false));
        assert_eq!(order(&players), ["b", "a", "c"]);

        let playing = Props {
            playing: true,
            ..Props::default()
        };
        players.update("c", playing.clone());
        assert_eq!(order(&players), ["c", "b", "a"]);

        // Staying in "playing" does not reorder; pausing keeps the player active.
        players.update("b", playing);
        players.update("c", Props::default());
        assert_eq!(order(&players), ["c", "b", "a"]);

        players.remove("c");
        assert_eq!(players.active().map(|p| p.bus.as_str()), Some("b"));
    }
}
