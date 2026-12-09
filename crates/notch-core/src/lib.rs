//! The D-Bus contract between notchd, notchctl and the extension.

use serde::{Deserialize, Serialize};
use zbus::proxy;

pub const BUS_NAME: &str = "io.github.jayantparashar10.Notch";
pub const OBJECT_PATH: &str = "/io/github/jayantparashar10/Notch";

/// Raised whenever a JSON shape or D-Bus method changes. The extension compares it with its own
/// copy (`CONTRACT` in dbus.js) and waits for the next login when they differ, which happens
/// between an update and that login.
pub const CONTRACT: u32 = 2;

/// Returned as JSON by `Control.GetSnapshot`.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Snapshot {
    pub contract: u32,
    pub panel_open: bool,
    pub ui: Ui,
    pub media: Option<Media>,
    pub palette: Option<Palette>,
    pub stats: Option<Stats>,
    pub agents: Agents,
    pub docker: Option<Docker>,
}

/// Docker containers, read only while the panel is open. Sent as JSON by
/// `Docker.ContainersChanged`. `error` is a one-line reason when Docker cannot be used.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Docker {
    pub error: Option<String>,
    pub containers: Vec<Container>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Container {
    pub id: String,
    pub name: String,
    pub image: String,
    pub running: bool,
    /// Docker's own description, for example "Up 5 minutes".
    pub status: String,
    /// Only for running containers.
    pub cpu_percent: Option<f32>,
}

/// Settings the extension needs. Sent as JSON by `Control.ConfigChanged` when the config file changes.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Ui {
    /// Widget names in display order; widgets not listed are hidden.
    pub widget_order: Vec<String>,
}

/// Agent sessions and the glow they produce. Sent as JSON by `Agents.AgentsChanged`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Agents {
    pub sessions: Vec<AgentSession>,
    pub glow: Option<Glow>,
    /// Permission requests waiting for Allow or Deny, oldest first.
    pub approvals: Vec<Approval>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Approval {
    /// Pass to `Agents.Decide`.
    pub request_id: String,
    /// "claude" or "codex".
    pub source: String,
    pub project: String,
    pub tool: String,
    /// The shell command, file path or other input the tool will use.
    pub command: String,
    /// Codex sends a short explanation with some requests.
    pub description: Option<String>,
    /// What the card shows, as Pango markup: the description rendered from Markdown, then
    /// the command, plan, file or other input.
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentSession {
    /// "claude" or "codex".
    pub source: String,
    pub session_id: String,
    /// Last part of the session's working directory.
    pub project: String,
    pub state: AgentState,
    /// The source's colour, as `#rrggbb`.
    pub color: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentState {
    Working,
    NeedsApproval,
    Finished,
    Error,
}

/// What the extension draws: a pulse with `period_ms`, or one flash when `flash` is set.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Glow {
    pub color: String,
    pub period_ms: u32,
    pub flash: bool,
    /// Shown even over fullscreen windows.
    pub urgent: bool,
}

/// The active media player. Sent as JSON by `Media.MediaChanged`, or `null` when there is none.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Media {
    /// The player's MPRIS `Identity`, for example "Ardia" or "Spotify".
    pub player: String,
    pub playing: bool,
    pub title: String,
    pub artist: String,
    /// A local copy of the artwork, named by its content hash.
    pub art_path: Option<String>,
    pub length_us: i64,
    pub position_us: i64,
}

/// Colours taken from the artwork, as `#rrggbb`. Sent as JSON by `Media.PaletteChanged`,
/// or `null` to use the default colours.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Palette {
    pub background: String,
    pub accent: String,
    pub text: String,
}

/// System statistics. Sent as JSON by `Stats.StatsUpdated`. Memory and disk sizes are in bytes,
/// network rates in bytes per second.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Stats {
    pub cpu_percent: f32,
    pub cpu_cores: Vec<f32>,
    pub cpu_temp_c: Option<f32>,
    pub mem_used: u64,
    pub mem_total: u64,
    pub swap_used: u64,
    pub swap_total: u64,
    pub net_rx_per_s: u64,
    pub net_tx_per_s: u64,
    pub disk_used: u64,
    pub disk_total: u64,
    /// Read only while the panel is open.
    pub nvidia: Option<Gpu>,
    /// Read only while the panel is open.
    pub igpu: Option<Gpu>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Gpu {
    pub busy_percent: u32,
    pub mem_used: u64,
    pub mem_total: u64,
    pub temp_c: Option<f32>,
}

/// The result of the last update check, written by `notchctl update` to
/// `~/.local/share/linux-notch/update-check.json` and read by notchd.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UpdateCheck {
    /// Seconds since the Unix epoch.
    pub checked_at: u64,
    /// The newest published version, when the check succeeded.
    pub latest: Option<String>,
    pub error: Option<String>,
}

/// What the App Update tab shows. Returned as JSON by `Update.GetStatus` and sent by
/// `Update.UpdateChanged`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UpdateStatus {
    /// The running notchd.
    pub version: String,
    pub latest: Option<String>,
    pub update_available: bool,
    /// Whether the daily update timer is on; `None` when installed from the linux-notch
    /// package, which apt updates instead.
    pub automatic: Option<bool>,
    /// "checking" or "installing" while that runs.
    pub busy: Option<String>,
    pub checked_at: Option<u64>,
    pub error: Option<String>,
}

pub const UPDATE_CHECK_FILE: &str = ".local/share/linux-notch/update-check.json";

#[proxy(
    interface = "io.github.jayantparashar10.Notch.Control",
    default_service = "io.github.jayantparashar10.Notch",
    default_path = "/io/github/jayantparashar10/Notch"
)]
pub trait Control {
    fn set_panel_open(&self, open: bool) -> zbus::Result<()>;
    fn get_snapshot(&self) -> zbus::Result<String>;
}

#[proxy(
    interface = "io.github.jayantparashar10.Notch.Agents",
    default_service = "io.github.jayantparashar10.Notch",
    default_path = "/io/github/jayantparashar10/Notch"
)]
pub trait Agents {
    /// `json` is the hook's stdin, passed through unchanged.
    fn report_event(&self, source: &str, json: &str) -> zbus::Result<()>;

    /// For a PermissionRequest hook: waits for Allow or Deny in the notch and returns
    /// "allow" or "deny", or "" when nobody answered in time.
    fn request_approval(&self, source: &str, json: &str) -> zbus::Result<String>;

    /// `behavior` is "allow" or "deny".
    fn decide(&self, request_id: &str, behavior: &str) -> zbus::Result<()>;
}
