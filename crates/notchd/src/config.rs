//! `~/.config/notch/config.toml`, reloaded when it is saved. Every setting is optional.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use notch_core::{OBJECT_PATH, Ui};
use notify::event::{EventKind, ModifyKind};
use notify::{RecursiveMode, Watcher};
use regex::Regex;
use serde::Deserialize;
use zbus::Connection;
use zbus::object_server::SignalEmitter;

use crate::{Control, State, agents};

pub const WIDGETS: [&str; 5] = ["media", "agents", "stats", "calendar", "docker"];
/// Editors write a file in several steps; wait for them to finish.
const SETTLE: Duration = Duration::from_millis(100);

pub struct Config {
    pub widget_order: Vec<String>,
    pub glow: GlowConfig,
    pub stats_open_interval: Duration,
    pub stats_closed_interval: Duration,
    pub docker_interval: Duration,
    pub approval_timeout: Duration,
    pub fallback: Vec<FallbackRule>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GlowConfig {
    pub claude: String,
    pub codex: String,
    pub error: String,
    pub pulse_ms: u32,
    pub approval_pulse_ms: u32,
}

pub struct FallbackRule {
    /// Matched against the player's MPRIS `Identity` and its bus name.
    player: Regex,
    title: Regex,
    image: PathBuf,
}

impl Default for Config {
    fn default() -> Self {
        parse("", Path::new("")).expect("the defaults are valid")
    }
}

impl Config {
    pub fn ui(&self) -> Ui {
        Ui {
            widget_order: self.widget_order.clone(),
        }
    }
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields, default)]
struct File {
    widgets: WidgetsFile,
    glow: GlowFile,
    poll: PollFile,
    approval: ApprovalFile,
    artwork_fallback: Vec<RuleFile>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, default)]
struct WidgetsFile {
    order: Vec<String>,
}

impl Default for WidgetsFile {
    fn default() -> Self {
        WidgetsFile {
            order: WIDGETS.map(String::from).to_vec(),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, default)]
struct GlowFile {
    claude: String,
    codex: String,
    error: String,
    pulse_seconds: f64,
    approval_pulse_seconds: f64,
}

impl Default for GlowFile {
    fn default() -> Self {
        GlowFile {
            claude: "#FF8A3D".into(),
            codex: "#3D8BFF".into(),
            error: "#FF3B30".into(),
            pulse_seconds: 2.4,
            approval_pulse_seconds: 0.8,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, default)]
struct PollFile {
    stats_open_seconds: f64,
    stats_closed_seconds: f64,
    docker_seconds: f64,
}

impl Default for PollFile {
    fn default() -> Self {
        PollFile {
            stats_open_seconds: 1.0,
            stats_closed_seconds: 5.0,
            docker_seconds: 2.0,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, default)]
struct ApprovalFile {
    timeout_seconds: f64,
}

impl Default for ApprovalFile {
    fn default() -> Self {
        ApprovalFile {
            timeout_seconds: 30.0,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RuleFile {
    player: String,
    title: String,
    image: String,
}

pub fn path() -> PathBuf {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".config"));
    config.join("notch/config.toml")
}

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default()
}

/// A missing file gives the defaults.
pub fn load() -> Result<Config, String> {
    let path = path();
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    parse(&text, &home()).map_err(|e| format!("{}: {e}", path.display()))
}

fn parse(text: &str, home: &Path) -> Result<Config, String> {
    let file: File = toml::from_str(text).map_err(|e| e.to_string())?;

    for (i, name) in file.widgets.order.iter().enumerate() {
        if !WIDGETS.contains(&name.as_str()) {
            return Err(format!(
                "widgets.order: unknown widget {name:?}; use {}",
                WIDGETS.join(", ")
            ));
        }
        if file.widgets.order[..i].contains(name) {
            return Err(format!("widgets.order: {name:?} is listed twice"));
        }
    }
    for (key, value) in [
        ("glow.claude", &file.glow.claude),
        ("glow.codex", &file.glow.codex),
        ("glow.error", &file.glow.error),
    ] {
        if !is_colour(value) {
            return Err(format!("{key}: {value:?} is not a colour like \"#FF8A3D\""));
        }
    }
    let seconds = |key: &str, value: f64| {
        if value.is_finite() && value > 0.0 {
            Ok(Duration::from_secs_f64(value))
        } else {
            Err(format!("{key}: must be a number of seconds above 0"))
        }
    };

    let fallback = file
        .artwork_fallback
        .into_iter()
        .map(|rule| {
            Ok(FallbackRule {
                player: Regex::new(&rule.player)
                    .map_err(|e| format!("artwork_fallback.player: {e}"))?,
                title: Regex::new(&rule.title)
                    .map_err(|e| format!("artwork_fallback.title: {e}"))?,
                image: match rule.image.strip_prefix("~/") {
                    Some(rest) => home.join(rest),
                    None => PathBuf::from(rule.image),
                },
            })
        })
        .collect::<Result<_, String>>()?;

    Ok(Config {
        widget_order: file.widgets.order,
        glow: GlowConfig {
            claude: file.glow.claude,
            codex: file.glow.codex,
            error: file.glow.error,
            pulse_ms: seconds("glow.pulse_seconds", file.glow.pulse_seconds)?.as_millis() as u32,
            approval_pulse_ms: seconds(
                "glow.approval_pulse_seconds",
                file.glow.approval_pulse_seconds,
            )?
            .as_millis() as u32,
        },
        stats_open_interval: seconds("poll.stats_open_seconds", file.poll.stats_open_seconds)?,
        stats_closed_interval: seconds(
            "poll.stats_closed_seconds",
            file.poll.stats_closed_seconds,
        )?,
        docker_interval: seconds("poll.docker_seconds", file.poll.docker_seconds)?,
        approval_timeout: seconds("approval.timeout_seconds", file.approval.timeout_seconds)?,
        fallback,
    })
}

fn is_colour(value: &str) -> bool {
    value.len() == 7 && value.starts_with('#') && value[1..].chars().all(|c| c.is_ascii_hexdigit())
}

/// The image of the first rule that matches, if any.
pub fn fallback_image<'a>(
    rules: &'a [FallbackRule],
    identity: &str,
    bus: &str,
    title: &str,
) -> Option<&'a Path> {
    rules
        .iter()
        .find(|r| {
            (r.player.is_match(identity) || r.player.is_match(bus)) && r.title.is_match(title)
        })
        .map(|r| r.image.as_path())
}

/// Reloads the file when it changes. A broken file is reported and the last good settings stay.
pub async fn run(service: Connection, state: Arc<Mutex<State>>) -> zbus::Result<()> {
    let emitter = SignalEmitter::new(&service, OBJECT_PATH)?;
    let path = path();
    let dir = path
        .parent()
        .expect("the config file is in a folder")
        .to_owned();
    // Editors save by replacing the file, so watch its folder.
    if let Err(e) = std::fs::create_dir_all(&dir) {
        eprintln!("notchd: {}: {e}; settings will not reload", dir.display());
        return Ok(());
    }
    let (changed_tx, mut changed_rx) = tokio::sync::mpsc::unbounded_channel();
    let name = path.file_name().map(ToOwned::to_owned);
    let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        if let Ok(event) = event
            && is_content_change(&event.kind)
            && event.paths.iter().any(|p| p.file_name() == name.as_deref())
        {
            let _ = changed_tx.send(());
        }
    });
    let mut watcher = match watcher {
        Ok(watcher) => watcher,
        Err(e) => {
            eprintln!(
                "notchd: cannot watch {}: {e}; settings will not reload",
                dir.display()
            );
            return Ok(());
        }
    };
    if let Err(e) = watcher.watch(&dir, RecursiveMode::NonRecursive) {
        eprintln!(
            "notchd: cannot watch {}: {e}; settings will not reload",
            dir.display()
        );
        return Ok(());
    }

    while changed_rx.recv().await.is_some() {
        tokio::time::sleep(SETTLE).await;
        while changed_rx.try_recv().is_ok() {}

        let config = match load() {
            Ok(config) => config,
            Err(e) => {
                eprintln!("notchd: keeping the previous settings: {e}");
                continue;
            }
        };
        eprintln!("notchd: loaded {}", path.display());
        let (ui, agents) = {
            let mut state = state.lock().unwrap();
            state.config = Arc::new(config);
            (state.config.ui(), state.agents.agents(&state.config.glow))
        };
        let json = serde_json::to_string(&ui).expect("Ui always serializes");
        Control::config_changed(&emitter, &json).await?;
        agents::emit(&emitter, &agents).await?;
    }
    Ok(())
}

/// Reading the file also produces events (access, metadata); reacting to those would reload
/// in a loop.
fn is_content_change(kind: &EventKind) -> bool {
    match kind {
        EventKind::Create(_) | EventKind::Remove(_) => true,
        EventKind::Modify(ModifyKind::Metadata(_)) => false,
        EventKind::Modify(_) => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONFIG: &str = r##"
        [widgets]
        order = ["agents", "media"]

        [glow]
        claude = "#112233"
        pulse_seconds = 1.5

        [poll]
        docker_seconds = 4

        [approval]
        timeout_seconds = 45

        [[artwork_fallback]]
        player = "chromium|chrome|firefox"
        title = "(?i)netflix"
        image = "~/.config/notch/art/netflix.png"

        [[artwork_fallback]]
        player = "Ardia"
        title = ""
        image = "/opt/any.png"
    "##;

    #[test]
    fn empty_file_gives_the_defaults() {
        let config = parse("", Path::new("/home/u")).unwrap();
        assert_eq!(config.widget_order, WIDGETS);
        assert_eq!(config.glow.claude, "#FF8A3D");
        assert_eq!(config.glow.pulse_ms, 2400);
        assert_eq!(config.glow.approval_pulse_ms, 800);
        assert_eq!(config.stats_open_interval, Duration::from_secs(1));
        assert_eq!(config.stats_closed_interval, Duration::from_secs(5));
        assert_eq!(config.approval_timeout, Duration::from_secs(30));
        assert!(config.fallback.is_empty());
    }

    #[test]
    fn settings_override_only_what_they_name() {
        let config = parse(CONFIG, Path::new("/home/u")).unwrap();
        assert_eq!(config.widget_order, ["agents", "media"]);
        assert_eq!(config.glow.claude, "#112233");
        assert_eq!(config.glow.codex, "#3D8BFF");
        assert_eq!(config.glow.pulse_ms, 1500);
        assert_eq!(config.docker_interval, Duration::from_secs(4));
        assert_eq!(config.stats_open_interval, Duration::from_secs(1));
        assert_eq!(config.approval_timeout, Duration::from_secs(45));
    }

    #[test]
    fn first_matching_rule_wins() {
        let config = parse(CONFIG, Path::new("/home/u")).unwrap();
        let rules = &config.fallback;
        let bus = "org.mpris.MediaPlayer2.chromium.instance25794";
        assert_eq!(
            fallback_image(rules, "Ardia", bus, "Stranger Things | Netflix"),
            Some(Path::new("/home/u/.config/notch/art/netflix.png"))
        );
        assert_eq!(
            fallback_image(rules, "Ardia", bus, "A YouTube video"),
            Some(Path::new("/opt/any.png"))
        );
        assert_eq!(
            fallback_image(rules, "Spotify", "org.mpris.MediaPlayer2.spotify", "Song"),
            None
        );
    }

    #[test]
    fn reading_the_file_does_not_count_as_a_change() {
        use notify::event::{AccessKind, CreateKind, DataChange, MetadataKind, RenameMode};
        assert!(!is_content_change(&EventKind::Access(AccessKind::Read)));
        assert!(!is_content_change(&EventKind::Modify(
            ModifyKind::Metadata(MetadataKind::AccessTime)
        )));
        assert!(is_content_change(&EventKind::Modify(ModifyKind::Data(
            DataChange::Any
        ))));
        assert!(is_content_change(&EventKind::Modify(ModifyKind::Name(
            RenameMode::To
        ))));
        assert!(is_content_change(&EventKind::Create(CreateKind::File)));
    }

    #[test]
    fn mistakes_are_explained() {
        let error = |text| parse(text, Path::new("/")).err().unwrap();
        assert!(error("not = [toml").contains("TOML"));
        assert!(error("[glow]\nclaude = \"orange\"").contains("glow.claude"));
        assert!(error("[glow]\npluse_seconds = 2").contains("pluse_seconds"));
        assert!(error("[poll]\ndocker_seconds = 0").contains("poll.docker_seconds"));
        assert!(error("[widgets]\norder = [\"media\", \"weather\"]").contains("weather"));
        assert!(error("[widgets]\norder = [\"media\", \"media\"]").contains("twice"));
        assert!(
            error("[[artwork_fallback]]\nplayer = \"(\"\ntitle = \"\"\nimage = \"x\"")
                .contains("artwork_fallback.player")
        );
    }
}
