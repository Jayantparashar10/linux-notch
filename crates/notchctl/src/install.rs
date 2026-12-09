//! Adds `notchctl hook` to Claude Code's and Codex's hook settings.
//!
//! Existing hooks are never removed or changed, each file is backed up before it is written,
//! and running this again adds nothing new.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use toml_edit::{ArrayOfTables, DocumentMut, Item, Table, value};

const CLAUDE_EVENTS: &[&str] = &[
    "UserPromptSubmit",
    "PreToolUse",
    "PostToolUse",
    "PermissionRequest",
    "Notification",
    "Stop",
    "StopFailure",
    "SessionEnd",
];

const CODEX_EVENTS: &[&str] = &[
    "UserPromptSubmit",
    "PreToolUse",
    "PostToolUse",
    "PermissionRequest",
    "Stop",
    "Interrupt",
    "SessionEnd",
];

/// What happened to one settings file.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    Added {
        events: usize,
        backup: Option<PathBuf>,
    },
    AlreadyInstalled,
}

pub fn claude_settings_path() -> PathBuf {
    match std::env::var_os("CLAUDE_CONFIG_DIR") {
        Some(dir) => PathBuf::from(dir).join("settings.json"),
        None => home().join(".claude/settings.json"),
    }
}

pub fn codex_config_path() -> PathBuf {
    match std::env::var_os("CODEX_HOME") {
        Some(dir) => PathBuf::from(dir).join("config.toml"),
        None => home().join(".codex/config.toml"),
    }
}

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default()
}

/// The hook command, with an absolute path because hooks may not see the user's PATH.
pub fn hook_command(notchctl: &Path, source: &str) -> String {
    format!("{} hook {source}", notchctl.display())
}

/// Any command that runs `notchctl hook <source>`, from any install location, counts.
fn is_ours(command: &str, source: &str) -> bool {
    command.contains("notchctl") && command.ends_with(&format!(" hook {source}"))
}

pub fn install_claude(path: &Path, command: &str) -> Result<Outcome, String> {
    let text = read_or_empty(path)?;
    let mut settings: Value = if text.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?
    };
    let hooks = settings
        .as_object_mut()
        .ok_or_else(|| format!("{}: not a JSON object", path.display()))?
        .entry("hooks")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or_else(|| format!("{}: \"hooks\" is not an object", path.display()))?;

    let mut added = 0;
    for event in CLAUDE_EVENTS {
        let groups = hooks
            .entry(*event)
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .ok_or_else(|| format!("{}: hooks.{event} is not a list", path.display()))?;
        let installed = groups.iter().any(|group| {
            group["hooks"].as_array().is_some_and(|handlers| {
                handlers
                    .iter()
                    .any(|h| h["command"].as_str().is_some_and(|c| is_ours(c, "claude")))
            })
        });
        if !installed {
            // A PermissionRequest hook has to wait for the answer; the others run in the background.
            let handler = if *event == "PermissionRequest" {
                json!({"type": "command", "command": command})
            } else {
                json!({"type": "command", "command": command, "async": true})
            };
            groups.push(json!({"hooks": [handler]}));
            added += 1;
        }
    }
    let text = serde_json::to_string_pretty(&settings).expect("JSON values always serialize");
    write_with_backup(path, added, &(text + "\n"))
}

pub fn install_codex(path: &Path, command: &str) -> Result<Outcome, String> {
    let text = read_or_empty(path)?;
    let mut config: DocumentMut = text
        .parse()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let hooks = config
        .entry("hooks")
        .or_insert_with(|| {
            let mut table = Table::new();
            table.set_implicit(true);
            Item::Table(table)
        })
        .as_table_mut()
        .ok_or_else(|| format!("{}: [hooks] is not a table", path.display()))?;

    let mut added = 0;
    for event in CODEX_EVENTS {
        let groups = hooks
            .entry(event)
            .or_insert_with(|| Item::ArrayOfTables(ArrayOfTables::new()))
            .as_array_of_tables_mut()
            .ok_or_else(|| {
                format!(
                    "{}: hooks.{event} is not written as [[hooks.{event}]]",
                    path.display()
                )
            })?;
        let installed = groups.iter().any(|group| {
            group["hooks"].as_array_of_tables().is_some_and(|handlers| {
                handlers
                    .iter()
                    .any(|h| h["command"].as_str().is_some_and(|c| is_ours(c, "codex")))
            })
        });
        if !installed {
            let mut handler = Table::new();
            handler["type"] = value("command");
            handler["command"] = value(command);
            let mut handlers = ArrayOfTables::new();
            handlers.push(handler);
            let mut group = Table::new();
            group.insert("hooks", Item::ArrayOfTables(handlers));
            groups.push(group);
            added += 1;
        }
    }
    write_with_backup(path, added, &config.to_string())
}

fn read_or_empty(path: &Path) -> Result<String, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

fn write_with_backup(path: &Path, added: usize, text: &str) -> Result<Outcome, String> {
    if added == 0 {
        return Ok(Outcome::AlreadyInstalled);
    }
    let backup = if path.exists() {
        let seconds = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let backup = PathBuf::from(format!("{}.notch-backup-{seconds}", path.display()));
        std::fs::copy(path, &backup).map_err(|e| format!("{}: {e}", backup.display()))?;
        Some(backup)
    } else {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        None
    };
    std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(Outcome::Added {
        events: added,
        backup,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("notch-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            TempDir(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn backups(dir: &Path) -> Vec<PathBuf> {
        std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.to_string_lossy().contains("notch-backup"))
            .collect()
    }

    #[test]
    fn claude_keeps_existing_settings_and_hooks() {
        let dir = TempDir::new("claude");
        let path = dir.0.join("settings.json");
        let before = r#"{
  "model": "opus",
  "hooks": {
    "Stop": [{"hooks": [{"type": "command", "command": "notify-send done"}]}]
  },
  "permissions": {"allow": ["Bash(ls)"]}
}"#;
        std::fs::write(&path, before).unwrap();
        let command = "/opt/notch/notchctl hook claude";

        let outcome = install_claude(&path, command).unwrap();
        assert!(matches!(
            outcome,
            Outcome::Added {
                events: 8,
                backup: Some(_)
            }
        ));
        assert_eq!(
            std::fs::read_to_string(&backups(&dir.0)[0]).unwrap(),
            before
        );

        let after: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(after["model"], "opus");
        assert_eq!(after["permissions"]["allow"][0], "Bash(ls)");
        let stop = after["hooks"]["Stop"].as_array().unwrap();
        assert_eq!(stop[0]["hooks"][0]["command"], "notify-send done");
        assert_eq!(stop[1]["hooks"][0]["command"], command);
        assert_eq!(stop[1]["hooks"][0]["async"], true);
        let permission = &after["hooks"]["PermissionRequest"][0]["hooks"][0];
        assert_eq!(permission["command"], command);
        assert!(
            permission.get("async").is_none(),
            "must wait for the answer"
        );
        // Key order is kept, so the user's file reads the same.
        let keys: Vec<_> = after.as_object().unwrap().keys().cloned().collect();
        assert_eq!(keys, ["model", "hooks", "permissions"]);

        assert_eq!(
            install_claude(&path, command).unwrap(),
            Outcome::AlreadyInstalled
        );
        assert_eq!(backups(&dir.0).len(), 1);
    }

    #[test]
    fn claude_creates_a_missing_file() {
        let dir = TempDir::new("claude-new");
        let path = dir.0.join("sub/settings.json");
        let outcome = install_claude(&path, "notchctl hook claude").unwrap();
        assert_eq!(
            outcome,
            Outcome::Added {
                events: 8,
                backup: None
            }
        );
        let after: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(after["hooks"].as_object().unwrap().len(), 8);
    }

    #[test]
    fn claude_refuses_an_unexpected_layout() {
        let dir = TempDir::new("claude-bad");
        let path = dir.0.join("settings.json");
        std::fs::write(&path, r#"{"hooks": {"Stop": "oops"}}"#).unwrap();
        assert!(install_claude(&path, "notchctl hook claude").is_err());
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            r#"{"hooks": {"Stop": "oops"}}"#
        );
    }

    #[test]
    fn codex_keeps_comments_and_existing_hooks() {
        let dir = TempDir::new("codex");
        let path = dir.0.join("config.toml");
        let before = r#"# my settings
model = "gpt-5"

[[hooks.Stop]]
[[hooks.Stop.hooks]]
type = "command"
command = "notify-send done" # keep me

[projects."/home/u/x"]
trust_level = "trusted"
"#;
        std::fs::write(&path, before).unwrap();
        let command = "/opt/notch/notchctl hook codex";

        let outcome = install_codex(&path, command).unwrap();
        assert!(matches!(
            outcome,
            Outcome::Added {
                events: 7,
                backup: Some(_)
            }
        ));
        let after = std::fs::read_to_string(&path).unwrap();
        assert!(after.starts_with("# my settings\nmodel = \"gpt-5\"\n"));
        assert!(after.contains("command = \"notify-send done\" # keep me"));
        assert!(after.contains("trust_level = \"trusted\""));

        let config: DocumentMut = after.parse().unwrap();
        let stop = config["hooks"]["Stop"].as_array_of_tables().unwrap();
        assert_eq!(stop.len(), 2);
        assert_eq!(
            stop.get(1).unwrap()["hooks"][0]["command"].as_str(),
            Some(command)
        );
        assert!(config["hooks"]["Interrupt"].as_array_of_tables().is_some());

        assert_eq!(
            install_codex(&path, command).unwrap(),
            Outcome::AlreadyInstalled
        );
        assert_eq!(backups(&dir.0).len(), 1);
    }

    #[test]
    fn codex_refuses_an_unexpected_layout() {
        let dir = TempDir::new("codex-bad");
        let path = dir.0.join("config.toml");
        std::fs::write(&path, "hooks = 3\n").unwrap();
        assert!(install_codex(&path, "notchctl hook codex").is_err());
    }

    #[test]
    fn recognises_hooks_from_another_install_path() {
        assert!(is_ours("/usr/bin/notchctl hook claude", "claude"));
        assert!(is_ours("/home/u/.cargo/bin/notchctl hook codex", "codex"));
        assert!(!is_ours("/usr/bin/notchctl hook codex", "claude"));
        assert!(!is_ours("notify-send hook claude", "claude"));
    }
}
