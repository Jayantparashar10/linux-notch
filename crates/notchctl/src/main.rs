mod install;
mod release;

use std::io::{IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use futures_util::StreamExt;
use notch_core::{AgentsProxy, BUS_NAME, ControlProxy, OBJECT_PATH};
use zbus::{Connection, MatchRule, MessageStream, message};

const USAGE: &str = "usage: notchctl status | watch | hook <claude|codex> | install-hooks | glow test <claude|codex>
       notchctl install <linux-notch-x86_64-linux.tar.gz> | update [--check] | --version";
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
        ["--version"] => {
            println!("notchctl {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        ["install", tarball] => return report(install_file(Path::new(tarball))),
        ["update"] => return report(update(true)),
        ["update", "--check"] => return report(update(false)),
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

fn report(result: Result<(), String>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("notchctl: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Installs a downloaded release; its signature must be next to it as `<file>.minisig`.
fn install_file(tarball: &Path) -> Result<(), String> {
    let signature_path = PathBuf::from(format!("{}.minisig", tarball.display()));
    let read = |path: &Path| std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()));
    let signature = String::from_utf8_lossy(&read(&signature_path)?).into_owned();
    install_release(&read(tarball)?, &signature)
}

/// Checks GitHub for a newer release and, when `install` is set, installs it. Every check is
/// recorded for the notch's App Update tab.
fn update(install: bool) -> Result<(), String> {
    let current =
        semver::Version::parse(env!("CARGO_PKG_VERSION")).expect("the crate version is valid");
    let check = release::latest_tag().and_then(|tag| {
        let version = release::tag_version(&tag)
            .ok_or_else(|| format!("release tag {tag:?} is not a version"))?;
        Ok((tag, version))
    });
    record_check(&check);
    let (tag, latest) = check?;
    if latest <= current {
        println!("Linux Notch {current} is up to date.");
        return Ok(());
    }
    if !install {
        println!(
            "Linux Notch {latest} is available (installed: {current}). Install it with: notchctl update"
        );
        return Ok(());
    }
    println!("Updating Linux Notch {current} to {latest}.");
    let tarball = release::download(&release::asset_url(&tag, release::ASSET))?;
    let signature = release::download(&release::asset_url(
        &tag,
        &format!("{}.minisig", release::ASSET),
    ))?;
    install_release(&tarball, &String::from_utf8_lossy(&signature))
}

/// Failing to record the check only loses the "last checked" line in the notch.
fn record_check(check: &Result<(String, semver::Version), String>) {
    let Some(home) = std::env::var_os("HOME") else {
        return;
    };
    let record = notch_core::UpdateCheck {
        checked_at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
        latest: check.as_ref().ok().map(|(_, version)| version.to_string()),
        error: check.as_ref().err().cloned(),
    };
    let path = PathBuf::from(home).join(notch_core::UPDATE_CHECK_FILE);
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let json = serde_json::to_string(&record).expect("UpdateCheck always serializes");
    let _ = std::fs::write(path, json);
}

/// Checks the signature first; nothing is unpacked or written before it passes.
fn install_release(tarball: &[u8], signature: &str) -> Result<(), String> {
    release::verify(tarball, signature, &release::release_key())?;
    let home = release::Home::new(&PathBuf::from(
        std::env::var_os("HOME").ok_or("HOME is not set")?,
    ));
    let unpacked = std::env::temp_dir().join(format!("notchctl-install-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&unpacked);
    let result = (|| {
        let new = release::unpack(tarball, &unpacked)?;
        if let Some(installed) = home.installed_version()
            && new.version < installed
        {
            return Err(format!(
                "{} is older than the installed {installed}; not installing it",
                new.version
            ));
        }
        release::place_files(&new, &home)?;
        for command in release::activation_commands(&home) {
            run(&command)?;
        }
        enable_extension(&home);
        println!(
            "Linux Notch {} is installed in {}.",
            new.version,
            home.bin.display()
        );
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&unpacked);
    result?;

    if home.extension_is_linked() {
        println!("The extension folder links to a checkout, so the extension was left as it is.");
    } else {
        println!("Log out and back in to load the extension.");
    }
    if Path::new("/usr/bin/notchd").exists() {
        println!(
            "The linux-notch package is also installed; this install takes over. Remove the package with: sudo apt remove linux-notch"
        );
    }
    Ok(())
}

fn run(command: &[String]) -> Result<(), String> {
    let status = std::process::Command::new(&command[0])
        .args(&command[1..])
        .status()
        .map_err(|e| format!("{}: {e}", command.join(" ")))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("`{}` failed ({status})", command.join(" ")))
    }
}

fn gsettings(args: &[&str]) -> Option<String> {
    let output = std::process::Command::new("gsettings")
        .args(args)
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// Adds the extension to GNOME's enabled list, and offers to turn user extensions on when they
/// are switched off. Problems here only print advice: the install itself has succeeded.
fn enable_extension(home: &release::Home) {
    if home.extension_is_linked() {
        return;
    }
    let uuid = release::EXTENSION_UUID;
    // The shell only knows a new extension after the next login, so write the list directly.
    if let Some(list) = gsettings(&["get", "org.gnome.shell", "enabled-extensions"])
        && !list.contains(uuid)
    {
        let names: Vec<&str> = list
            .trim_start_matches("@as")
            .trim()
            .trim_matches(['[', ']'])
            .split(',')
            .map(|name| name.trim().trim_matches('\''))
            .filter(|name| !name.is_empty())
            .collect();
        let new_list = names
            .iter()
            .chain([&uuid])
            .map(|name| format!("'{name}'"))
            .collect::<Vec<_>>()
            .join(", ");
        if gsettings(&[
            "set",
            "org.gnome.shell",
            "enabled-extensions",
            &format!("[{new_list}]"),
        ])
        .is_none()
        {
            println!("Could not enable the extension; run: gnome-extensions enable {uuid}");
        }
    }

    if gsettings(&["get", "org.gnome.shell", "disable-user-extensions"]).as_deref() != Some("true")
    {
        return;
    }
    println!("User extensions are switched off in GNOME, so the notch will not show.");
    if std::io::stdin().is_terminal() {
        print!(
            "Switch user extensions on? This also starts the other extensions on your list. [y/N] "
        );
        let _ = std::io::stdout().flush();
        let mut answer = String::new();
        let _ = std::io::stdin().read_line(&mut answer);
        if answer.trim().eq_ignore_ascii_case("y") {
            gsettings(&["set", "org.gnome.shell", "disable-user-extensions", "false"]);
            println!("User extensions are on.");
            return;
        }
    }
    println!(
        "Turn them on with the Extensions app, or: gsettings set org.gnome.shell disable-user-extensions false"
    );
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
