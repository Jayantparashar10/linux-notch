//! Claude Code and Codex sessions, followed through their hook events, and the glow they produce.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use notch_core::{AgentSession, AgentState, Agents, Approval, Glow, OBJECT_PATH};
use serde::Deserialize;
use serde_json::Value;
use tokio::sync::oneshot;
use zbus::object_server::SignalEmitter;
use zbus::{Connection, fdo, interface};

use crate::config::GlowConfig;
use crate::{State, markup};

/// A session still "working" after this long without an event is taken to have crashed.
const STALE_AFTER: Duration = Duration::from_secs(10 * 60);
const EXPIRE_CHECK: Duration = Duration::from_secs(30);
/// Longer request text is cut; the card scrolls, but a whole file is more than anyone reads there.
const MAX_BODY_CHARS: usize = 20_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Source {
    Claude,
    Codex,
}

impl Source {
    fn parse(name: &str) -> Option<Self> {
        match name {
            "claude" => Some(Source::Claude),
            "codex" => Some(Source::Codex),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Source::Claude => "claude",
            Source::Codex => "codex",
        }
    }

    fn color(self, glow: &GlowConfig) -> &str {
        match self {
            Source::Claude => &glow.claude,
            Source::Codex => &glow.codex,
        }
    }
}

/// The only hook fields read; everything else is ignored.
#[derive(Deserialize)]
struct HookEvent {
    hook_event_name: String,
    session_id: String,
    #[serde(default)]
    cwd: String,
    #[serde(default)]
    notification_type: Option<String>,
    /// Read only from PermissionRequest, to show what is being approved.
    #[serde(default)]
    tool_name: String,
    #[serde(default)]
    tool_input: Value,
}

struct PendingApproval {
    session: (Source, String),
    shown: Approval,
    /// Dropping this answers the waiting hook with "no decision".
    reply: oneshot::Sender<String>,
}

struct Session {
    project: String,
    state: AgentState,
    updated: Instant,
    /// Rows are shown in the order sessions were first seen.
    first_seen: u64,
}

#[derive(Default)]
pub struct Tracker {
    sessions: HashMap<(Source, String), Session>,
    next_seen: u64,
    /// Set by a `Stop` event until the next change is sent.
    flash: Option<Source>,
    approvals: Vec<PendingApproval>,
    next_request: u64,
}

impl Tracker {
    /// Applies one hook event. Returns false for unknown events and unreadable input.
    pub fn report(&mut self, source: Source, json: &str, now: Instant) -> bool {
        let Ok(event) = serde_json::from_str::<HookEvent>(json) else {
            return false;
        };
        let state = match event.hook_event_name.as_str() {
            "UserPromptSubmit" | "PreToolUse" | "PostToolUse" => Some(AgentState::Working),
            "PermissionRequest" => Some(AgentState::NeedsApproval),
            "Notification" if event.notification_type.as_deref() == Some("permission_prompt") => {
                Some(AgentState::NeedsApproval)
            }
            "Stop" => Some(AgentState::Finished),
            "StopFailure" => Some(AgentState::Error),
            "SessionEnd" | "Interrupt" => None,
            _ => return false,
        };

        let key = (source, event.session_id);
        // The agent moved on (for example the user answered in the terminal).
        if !matches!(
            event.hook_event_name.as_str(),
            "PermissionRequest" | "Notification"
        ) {
            self.approvals.retain(|a| a.session != key);
        }
        let Some(state) = state else {
            self.sessions.remove(&key);
            return true;
        };
        if state == AgentState::Finished {
            self.flash = Some(source);
        }
        let project = Path::new(&event.cwd)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let next_seen = &mut self.next_seen;
        let session = self.sessions.entry(key).or_insert_with(|| {
            *next_seen += 1;
            Session {
                project: String::new(),
                state,
                updated: now,
                first_seen: *next_seen,
            }
        });
        session.state = state;
        session.updated = now;
        if !project.is_empty() {
            session.project = project;
        }
        true
    }

    /// Applies a PermissionRequest and returns its request id and the channel its answer
    /// arrives on. `None` if `json` is not a PermissionRequest.
    pub fn request_approval(
        &mut self,
        source: Source,
        json: &str,
        now: Instant,
    ) -> Option<(String, oneshot::Receiver<String>)> {
        if !self.report(source, json, now) {
            return None;
        }
        let event: HookEvent = serde_json::from_str(json).ok()?;
        if event.hook_event_name != "PermissionRequest" {
            return None;
        }
        let session = (source, event.session_id);
        let project = self.sessions.get(&session).map(|s| s.project.clone());
        let input = &event.tool_input;
        let command = input["command"]
            .as_str()
            .or_else(|| input["file_path"].as_str())
            .map(str::to_owned)
            .unwrap_or_else(|| match input {
                Value::Null => String::new(),
                other => other.to_string(),
            });
        self.next_request += 1;
        let request_id = self.next_request.to_string();
        let (reply, answer) = oneshot::channel();
        self.approvals.push(PendingApproval {
            session,
            shown: Approval {
                request_id: request_id.clone(),
                source: source.name().into(),
                project: project.unwrap_or_default(),
                tool: event.tool_name,
                command,
                description: input["description"].as_str().map(str::to_owned),
                body: approval_body(input),
            },
            reply,
        });
        Some((request_id, answer))
    }

    /// Sends the answer to the waiting hook. Returns false if the request is gone.
    pub fn decide(&mut self, request_id: &str, behavior: &str) -> bool {
        let Some(i) = self
            .approvals
            .iter()
            .position(|a| a.shown.request_id == request_id)
        else {
            return false;
        };
        self.approvals.remove(i).reply.send(behavior.into()).is_ok()
    }

    /// Drops a request nobody answered. Returns false if it was already answered or dropped.
    pub fn forget(&mut self, request_id: &str) -> bool {
        let before = self.approvals.len();
        self.approvals.retain(|a| a.shown.request_id != request_id);
        self.approvals.len() != before
    }

    /// Drops sessions that have been "working" for too long without an event.
    /// Returns true if any were dropped.
    pub fn expire(&mut self, now: Instant) -> bool {
        let before = self.sessions.len();
        self.sessions.retain(|_, s| {
            s.state != AgentState::Working || now.duration_since(s.updated) < STALE_AFTER
        });
        self.sessions.len() != before
    }

    pub fn agents(&self, glow: &GlowConfig) -> Agents {
        let mut sessions: Vec<_> = self.sessions.iter().collect();
        sessions.sort_by_key(|(_, s)| s.first_seen);
        Agents {
            sessions: sessions
                .iter()
                .map(|((source, id), s)| AgentSession {
                    source: source.name().into(),
                    session_id: id.clone(),
                    project: s.project.clone(),
                    state: s.state,
                    color: source.color(glow).into(),
                })
                .collect(),
            glow: self.glow(glow),
            approvals: self.approvals.iter().map(|a| a.shown.clone()).collect(),
        }
    }

    pub fn clear_flash(&mut self) {
        self.flash = None;
    }

    /// The most urgent session decides: needs approval, then error, then working.
    /// Among equals, the most recently updated one wins.
    fn glow(&self, config: &GlowConfig) -> Option<Glow> {
        let rank = |state| match state {
            AgentState::NeedsApproval => Some(3),
            AgentState::Error => Some(2),
            AgentState::Working => Some(1),
            AgentState::Finished => None,
        };
        let top = self
            .sessions
            .iter()
            .filter_map(|((source, _), s)| Some(((rank(s.state)?, s.updated), *source, s.state)))
            .max_by_key(|(order, _, _)| *order);
        let pulse = |color: &str, period_ms, urgent| Glow {
            color: color.into(),
            period_ms,
            flash: false,
            urgent,
        };
        match top {
            Some((_, source, AgentState::NeedsApproval)) => {
                Some(pulse(source.color(config), config.approval_pulse_ms, true))
            }
            Some((_, _, AgentState::Error)) => Some(pulse(&config.error, config.pulse_ms, false)),
            Some((_, source, _)) => Some(pulse(source.color(config), config.pulse_ms, false)),
            None => self.flash.map(|source| Glow {
                color: source.color(config).into(),
                period_ms: 0,
                flash: true,
                urgent: false,
            }),
        }
    }
}

/// The card text for a permission request: the description as Markdown, then what the tool
/// will act on. Bash gives a command, plan approvals a Markdown plan, file tools a path and
/// the new text; anything else is shown as JSON.
fn approval_body(input: &Value) -> String {
    let text = |key: &str| {
        input[key]
            .as_str()
            .map(|s| s.chars().take(MAX_BODY_CHARS).collect::<String>())
    };
    let mut parts = Vec::new();
    if let Some(description) = text("description") {
        parts.push(markup::markdown(&description));
    }
    if let Some(command) = text("command") {
        parts.push(markup::code_block(&command));
    } else if let Some(plan) = text("plan") {
        parts.push(markup::markdown(&plan));
    } else if let Some(path) = text("file_path") {
        parts.push(markup::code_block(&path));
        if let Some(new_text) = text("content").or_else(|| text("new_string")) {
            parts.push(markup::code_block(&new_text));
        }
    } else if !input.is_null() {
        let json = serde_json::to_string_pretty(input).expect("JSON values always serialize");
        parts.push(markup::code_block(
            &json.chars().take(MAX_BODY_CHARS).collect::<String>(),
        ));
    }
    parts.join("\n\n")
}

pub struct AgentsIface {
    pub state: Arc<Mutex<State>>,
}

#[interface(name = "io.github.jayantparashar10.Notch.Agents")]
impl AgentsIface {
    /// `json` is a hook's stdin. Unknown events are accepted and ignored.
    async fn report_event(
        &self,
        source: &str,
        json: &str,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> fdo::Result<()> {
        let source = Source::parse(source)
            .ok_or_else(|| fdo::Error::InvalidArgs(format!("unknown source {source:?}")))?;
        let agents = {
            let mut state = self.state.lock().unwrap();
            if !state.agents.report(source, json, Instant::now()) {
                return Ok(());
            }
            let agents = state.agents.agents(&state.config.glow);
            state.agents.clear_flash();
            agents
        };
        Ok(emit(&emitter, &agents).await?)
    }

    /// For a PermissionRequest hook: shows the request in the notch and waits for Allow or
    /// Deny, at most the configured timeout. Returns "allow", "deny" or "" (no decision).
    async fn request_approval(
        &self,
        source: &str,
        json: &str,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> fdo::Result<String> {
        let source = Source::parse(source)
            .ok_or_else(|| fdo::Error::InvalidArgs(format!("unknown source {source:?}")))?;
        let (pending, agents, timeout) = {
            let mut state = self.state.lock().unwrap();
            let pending = state.agents.request_approval(source, json, Instant::now());
            let agents = state.agents.agents(&state.config.glow);
            state.agents.clear_flash();
            (pending, agents, state.config.approval_timeout)
        };
        emit(&emitter, &agents).await?;
        let Some((request_id, answer)) = pending else {
            return Ok(String::new());
        };

        let behavior = tokio::time::timeout(timeout, answer)
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default();
        let timed_out = {
            let mut state = self.state.lock().unwrap();
            state
                .agents
                .forget(&request_id)
                .then(|| state.agents.agents(&state.config.glow))
        };
        if let Some(agents) = timed_out {
            emit(&emitter, &agents).await?;
        }
        Ok(behavior)
    }

    async fn decide(
        &self,
        request_id: &str,
        behavior: &str,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> fdo::Result<()> {
        if behavior != "allow" && behavior != "deny" {
            return Err(fdo::Error::InvalidArgs(format!(
                "behavior must be \"allow\" or \"deny\", not {behavior:?}"
            )));
        }
        let agents = {
            let mut state = self.state.lock().unwrap();
            if !state.agents.decide(request_id, behavior) {
                return Err(fdo::Error::Failed(format!(
                    "no request {request_id:?} is waiting"
                )));
            }
            state.agents.agents(&state.config.glow)
        };
        Ok(emit(&emitter, &agents).await?)
    }

    #[zbus(signal)]
    pub async fn agents_changed(emitter: &SignalEmitter<'_>, json: &str) -> zbus::Result<()>;
}

pub async fn emit(emitter: &SignalEmitter<'_>, agents: &Agents) -> zbus::Result<()> {
    let json = serde_json::to_string(agents).expect("Agents always serializes");
    AgentsIface::agents_changed(emitter, &json).await
}

/// Resets crashed sessions so they do not glow forever.
pub async fn run(service: Connection, state: Arc<Mutex<State>>) -> zbus::Result<()> {
    let emitter = SignalEmitter::new(&service, OBJECT_PATH)?;
    let mut tick = tokio::time::interval(EXPIRE_CHECK);
    loop {
        tick.tick().await;
        let agents = {
            let mut state = state.lock().unwrap();
            if !state.agents.expire(Instant::now()) {
                continue;
            }
            state.agents.agents(&state.config.glow)
        };
        emit(&emitter, &agents).await?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    fn glow_config() -> GlowConfig {
        Config::default().glow
    }

    fn fixture(name: &str) -> Vec<String> {
        let path = format!(
            "{}/../../tests/fixtures/hooks/{name}",
            env!("CARGO_MANIFEST_DIR")
        );
        std::fs::read_to_string(path)
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    fn event(name: &str, session: &str) -> String {
        format!(
            r#"{{"hook_event_name":"{name}","session_id":"{session}","cwd":"/home/u/{session}"}}"#
        )
    }

    /// Replays a fixture and returns the session state after each event.
    fn replay(source: Source, name: &str) -> Vec<(String, Option<AgentState>)> {
        let mut tracker = Tracker::default();
        let now = Instant::now();
        fixture(name)
            .iter()
            .map(|line| {
                tracker.report(source, line, now);
                let event: HookEvent = serde_json::from_str(line).unwrap();
                let state = tracker
                    .agents(&glow_config())
                    .sessions
                    .first()
                    .map(|s| s.state);
                (event.hook_event_name, state)
            })
            .collect()
    }

    fn expected_task() -> Vec<(String, Option<AgentState>)> {
        use AgentState::*;
        [
            ("SessionStart", None),
            ("UserPromptSubmit", Some(Working)),
            ("PreToolUse", Some(Working)),
            ("PostToolUse", Some(Working)),
            ("Stop", Some(Finished)),
            ("SessionEnd", None),
        ]
        .map(|(e, s)| (e.to_string(), s))
        .to_vec()
    }

    fn expected_permission() -> Vec<(String, Option<AgentState>)> {
        let mut expected = expected_task();
        expected[3] = ("PermissionRequest".into(), Some(AgentState::NeedsApproval));
        expected
    }

    #[test]
    fn claude_fixtures() {
        assert_eq!(replay(Source::Claude, "claude-task.jsonl"), expected_task());
        assert_eq!(
            replay(Source::Claude, "claude-permission.jsonl"),
            expected_permission()
        );
    }

    #[test]
    fn codex_fixtures() {
        assert_eq!(replay(Source::Codex, "codex-task.jsonl"), expected_task());
        assert_eq!(
            replay(Source::Codex, "codex-permission.jsonl"),
            expected_permission()
        );
    }

    #[test]
    fn fixture_sessions_are_named_after_their_folder() {
        let mut tracker = Tracker::default();
        tracker.report(
            Source::Codex,
            &fixture("codex-task.jsonl")[1],
            Instant::now(),
        );
        assert_eq!(
            tracker.agents(&glow_config()).sessions[0].project,
            "codex-work"
        );
    }

    #[test]
    fn glow_follows_the_most_urgent_session() {
        let mut tracker = Tracker::default();
        let t = Instant::now();
        assert_eq!(tracker.agents(&glow_config()).glow, None);

        tracker.report(Source::Claude, &event("UserPromptSubmit", "a"), t);
        let glow = tracker.agents(&glow_config()).glow.unwrap();
        assert_eq!(
            (glow.color.as_str(), glow.period_ms, glow.urgent),
            ("#FF8A3D", 2400, false)
        );

        // A newer working Codex session takes the colour.
        tracker.report(
            Source::Codex,
            &event("PreToolUse", "b"),
            t + Duration::from_secs(1),
        );
        assert_eq!(
            tracker.agents(&glow_config()).glow.unwrap().color,
            "#3D8BFF"
        );
        assert_eq!(tracker.agents(&glow_config()).sessions.len(), 2);

        // Needing approval beats working, however old.
        tracker.report(Source::Claude, &event("PermissionRequest", "a"), t);
        let glow = tracker.agents(&glow_config()).glow.unwrap();
        assert_eq!(
            (glow.color.as_str(), glow.period_ms, glow.urgent),
            ("#FF8A3D", 800, true)
        );

        tracker.report(Source::Claude, &event("StopFailure", "a"), t);
        assert_eq!(
            tracker.agents(&glow_config()).glow.unwrap().color,
            "#FF3B30"
        );
    }

    #[test]
    fn stop_flashes_once_when_nothing_else_glows() {
        let mut tracker = Tracker::default();
        let t = Instant::now();
        tracker.report(Source::Codex, &event("PreToolUse", "a"), t);
        tracker.report(Source::Codex, &event("Stop", "a"), t);
        let glow = tracker.agents(&glow_config()).glow.unwrap();
        assert!(glow.flash);
        assert_eq!(glow.color, "#3D8BFF");
        tracker.clear_flash();
        assert_eq!(tracker.agents(&glow_config()).glow, None);
        assert_eq!(
            tracker.agents(&glow_config()).sessions[0].state,
            AgentState::Finished
        );
    }

    #[test]
    fn stale_working_sessions_expire() {
        let mut tracker = Tracker::default();
        let t = Instant::now();
        tracker.report(Source::Claude, &event("PreToolUse", "working"), t);
        tracker.report(Source::Claude, &event("PermissionRequest", "waiting"), t);
        assert!(!tracker.expire(t + STALE_AFTER - Duration::from_secs(1)));
        assert!(tracker.expire(t + STALE_AFTER));
        let left: Vec<_> = tracker
            .agents(&glow_config())
            .sessions
            .into_iter()
            .map(|s| s.session_id)
            .collect();
        assert_eq!(left, ["waiting"]);
    }

    #[test]
    fn approval_carries_what_the_fixtures_ask_for() {
        let t = Instant::now();
        for (source, file, command) in [
            (
                Source::Claude,
                "claude-permission.jsonl",
                "touch notch-permission-test",
            ),
            (
                Source::Codex,
                "codex-permission.jsonl",
                "touch notch-permission-test",
            ),
        ] {
            let mut tracker = Tracker::default();
            let lines = fixture(file);
            let (id, _answer) = tracker.request_approval(source, &lines[3], t).unwrap();
            let agents = tracker.agents(&glow_config());
            let approval = &agents.approvals[0];
            assert_eq!(approval.request_id, id);
            assert_eq!(approval.tool, "Bash");
            assert_eq!(approval.command, command);
            assert!(approval.description.is_some());
            assert_eq!(agents.sessions[0].state, AgentState::NeedsApproval);
        }
    }

    #[test]
    fn approval_bodies_per_tool() {
        let body = |input: &str| approval_body(&serde_json::from_str(input).unwrap());
        assert_eq!(
            body(r#"{"command":"ls -l > out.txt","description":"List **all** files in `src`"}"#),
            "List <b>all</b> files in <tt>src</tt>\n\n<tt>ls -l &gt; out.txt</tt>"
        );
        assert_eq!(
            body(r##"{"plan":"# Plan\n\n1. Build\n2. Test"}"##),
            "<span weight=\"bold\" size=\"large\">Plan</span>\n\n1. Build\n2. Test"
        );
        assert_eq!(
            body(r#"{"file_path":"/src/a.rs","content":"fn main() {}\n"}"#),
            "<tt>/src/a.rs</tt>\n\n<tt>fn main() {}</tt>"
        );
        assert_eq!(
            body(r#"{"url":"https://x"}"#),
            "<tt>{\n  &quot;url&quot;: &quot;https://x&quot;\n}</tt>"
        );
        assert_eq!(body("null"), "");
        let long = format!(r#"{{"command":"{}"}}"#, "x".repeat(MAX_BODY_CHARS + 100));
        assert_eq!(body(&long).len(), "<tt></tt>".len() + MAX_BODY_CHARS);
    }

    #[test]
    fn decide_answers_the_waiting_request_once() {
        let mut tracker = Tracker::default();
        let request = r#"{"hook_event_name":"PermissionRequest","session_id":"a","tool_name":"Edit","tool_input":{"file_path":"/x/y.rs"}}"#;
        let (id, mut answer) = tracker
            .request_approval(Source::Claude, request, Instant::now())
            .unwrap();
        assert_eq!(
            tracker.agents(&glow_config()).approvals[0].command,
            "/x/y.rs"
        );
        assert!(tracker.decide(&id, "deny"));
        assert_eq!(answer.try_recv().unwrap(), "deny");
        assert!(!tracker.decide(&id, "allow"));
        assert!(!tracker.forget(&id));
        assert!(tracker.agents(&glow_config()).approvals.is_empty());
    }

    #[test]
    fn the_session_moving_on_drops_its_request() {
        let mut tracker = Tracker::default();
        let t = Instant::now();
        let (_, mut answer) = tracker
            .request_approval(Source::Codex, &event("PermissionRequest", "a"), t)
            .unwrap();
        let (_, mut other) = tracker
            .request_approval(Source::Codex, &event("PermissionRequest", "b"), t)
            .unwrap();
        tracker.report(Source::Codex, &event("PostToolUse", "a"), t);
        assert!(
            answer.try_recv().is_err(),
            "dropped, so the hook gets no decision"
        );
        assert!(other.try_recv().is_err());
        let left: Vec<_> = tracker
            .agents(&glow_config())
            .approvals
            .into_iter()
            .map(|a| a.project)
            .collect();
        assert_eq!(left, ["b"]);
        assert!(
            tracker
                .request_approval(Source::Codex, &event("PreToolUse", "a"), t)
                .is_none()
        );
    }

    #[test]
    fn ignores_unknown_events_and_bad_input() {
        let mut tracker = Tracker::default();
        let t = Instant::now();
        assert!(!tracker.report(Source::Claude, &event("SubagentStart", "a"), t));
        assert!(!tracker.report(Source::Claude, "not json", t));
        assert!(!tracker.report(Source::Claude, r#"{"hook_event_name":"Stop"}"#, t));
        assert!(tracker.agents(&glow_config()).sessions.is_empty());
    }
}
