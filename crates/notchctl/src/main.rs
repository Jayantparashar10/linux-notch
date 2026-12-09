mod install;

use std::io::{Read, Write};
use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

use futures_util::StreamExt;
use notch_core::{AgentsProxy, BUS_NAME, ControlProxy, OBJECT_PATH};
use zbus::{Connection, MatchRule, MessageStream, message};

const USAGE: &str = "usage: notchctl status | watch | hook <claude|codex> | install-hooks | glow test <claude|codex>";
const HOOK_TIMEOUT: Duration = Duration::from_secs(2);
/// notchd ends a request after the configured timeout; this only guards against a stuck notchd.
const APPROVAL_GUARD: Duration = Duration::from_secs(15 * 60);

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args.as_slice() {
        ["status"] => status().await,
        ["watch"] => watch().await,
        ["glow", "test", source @ ("claude" | "codex")] => glow_test(source).await,
        ["install-hooks"] => return install_hooks(),
        ["hook", source @ ("claude" | "codex")] => {
            hook(source).await;
            Ok(())
        }
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("notchctl: {e}");
            ExitCode::FAILURE
        }
    }
}

async fn status() -> zbus::Result<()> {
    let conn = Connection::session().await?;
    let control = ControlProxy::new(&conn).await?;
    // A closed pipe (for example `notchctl status | head`) is not an error.
    let _ = writeln!(std::io::stdout(), "{}", control.get_snapshot().await?);
    Ok(())
}

/// Prints every signal notchd sends, one per line, until interrupted.
async fn watch() -> zbus::Result<()> {
    let conn = Connection::session().await?;
    let rule = MatchRule::builder()
        .msg_type(message::Type::Signal)
        .sender(BUS_NAME)
        .path(OBJECT_PATH)
        .build()?;
    let mut signals = MessageStream::for_match_rule(rule, &conn, None).await?;
    while let Some(msg) = signals.next().await {
        let msg = msg?;
        let header = msg.header();
        let interface = header
            .interface()
            .map(|i| i.to_string())
            .unwrap_or_default();
        let interface = interface
            .trim_start_matches(BUS_NAME)
            .trim_start_matches('.');
        let member = header.member().map(|m| m.to_string()).unwrap_or_default();
        let json: String = msg.body().deserialize().unwrap_or_default();
        // Stop quietly when the reader goes away, for example `notchctl watch | head`.
        if writeln!(std::io::stdout(), "{interface}.{member} {json}").is_err() {
            break;
        }
    }
    Ok(())
}

/// Plays a short fake session so the glow can be checked without running an agent.
async fn glow_test(source: &str) -> zbus::Result<()> {
    let conn = Connection::session().await?;
    let agents = AgentsProxy::new(&conn).await?;
    let steps = [
        ("UserPromptSubmit", "working", 5),
        ("PermissionRequest", "needs approval", 3),
        ("Stop", "finished", 2),
        ("SessionEnd", "ended", 0),
    ];
    for (event, state, seconds) in steps {
        println!("{source}: {state}");
        let json = format!(
            r#"{{"hook_event_name":"{event}","session_id":"notchctl-glow-test","cwd":"/glow-test"}}"#
        );
        agents.report_event(source, &json).await?;
        tokio::time::sleep(Duration::from_secs(seconds)).await;
    }
    Ok(())
}

fn install_hooks() -> ExitCode {
    let notchctl = match std::env::current_exe() {
        Ok(path) => path,
        Err(e) => {
            eprintln!("notchctl: cannot find its own path: {e}");
            return ExitCode::FAILURE;
        }
    };
    let targets = [
        (
            "Claude Code",
            "claude",
            install::claude_settings_path(),
            install::install_claude as fn(&Path, &str) -> Result<install::Outcome, String>,
        ),
        (
            "Codex",
            "codex",
            install::codex_config_path(),
            install::install_codex,
        ),
    ];
    let mut failed = false;
    for (name, source, path, install) in targets {
        match install(&path, &install::hook_command(&notchctl, source)) {
            Ok(install::Outcome::Added { events, backup }) => {
                println!(
                    "{name}: added hooks for {events} events to {}",
                    path.display()
                );
                if let Some(backup) = backup {
                    println!("{name}: previous file saved as {}", backup.display());
                }
            }
            Ok(install::Outcome::AlreadyInstalled) => {
                println!("{name}: hooks already installed in {}", path.display());
            }
            Err(e) => {
                eprintln!("{name}: not changed: {e}");
                failed = true;
            }
        }
    }
    println!("Codex runs new hooks only after you trust them: run /hooks in Codex once.");
    if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

/// Forwards a hook's stdin to notchd. An agent must never be slowed down or stopped by the
/// notch, so failures are ignored, including notchd not running.
///
/// A PermissionRequest waits for Allow or Deny in the notch and prints the decision for the
/// agent. Printing nothing leaves the decision to the agent's own prompt.
async fn hook(source: &str) {
    let mut json = String::new();
    if std::io::stdin().read_to_string(&mut json).is_err() {
        return;
    }
    let is_permission_request = serde_json::from_str::<serde_json::Value>(&json)
        .is_ok_and(|event| event["hook_event_name"] == "PermissionRequest");

    let conn = async { AgentsProxy::new(&Connection::session().await?).await };
    if is_permission_request {
        let request = async { conn.await?.request_approval(source, &json).await };
        if let Ok(Ok(behavior)) = tokio::time::timeout(APPROVAL_GUARD, request).await
            && let Some(decision) = decision_json(&behavior)
        {
            println!("{decision}");
        }
    } else {
        let report = async { conn.await?.report_event(source, &json).await };
        let _ = tokio::time::timeout(HOOK_TIMEOUT, report).await;
    }
}

/// The PermissionRequest answer; Claude Code and Codex read the same format.
fn decision_json(behavior: &str) -> Option<String> {
    let decision = match behavior {
        "allow" => serde_json::json!({"behavior": "allow"}),
        "deny" => serde_json::json!({"behavior": "deny", "message": "Denied from the notch."}),
        _ => return None,
    };
    let output = serde_json::json!({
        "hookSpecificOutput": {"hookEventName": "PermissionRequest", "decision": decision}
    });
    Some(output.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decision_json_matches_the_hook_format() {
        assert_eq!(
            decision_json("allow").unwrap(),
            r#"{"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":{"behavior":"allow"}}}"#
        );
        assert_eq!(
            decision_json("deny").unwrap(),
            r#"{"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":{"behavior":"deny","message":"Denied from the notch."}}}"#
        );
        assert_eq!(decision_json(""), None);
    }
}
