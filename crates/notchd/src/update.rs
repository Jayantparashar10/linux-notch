//! The `Update` interface behind the notch's App Update tab. The work is done by notchctl and
//! the notch-update systemd units; this reports their state and starts them.

use std::path::PathBuf;
use std::sync::Mutex;

use notch_core::{OBJECT_PATH, UPDATE_CHECK_FILE, UpdateCheck, UpdateStatus};
use semver::Version;
use tokio::process::Command;
use zbus::object_server::SignalEmitter;
use zbus::{Connection, fdo, interface};

const TIMER: &str = "notch-update.timer";
const PACKAGE_MESSAGE: &str = "Installed from the linux-notch package; update it with apt";

#[derive(Default)]
pub struct UpdateIface {
    busy: Mutex<Option<String>>,
}

#[interface(name = "io.github.jayantparashar10.Notch.Update")]
impl UpdateIface {
    async fn get_status(&self) -> String {
        to_json(&self.status().await)
    }

    async fn set_automatic(
        &self,
        on: bool,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> fdo::Result<()> {
        user_install()?;
        let action = if on { "enable" } else { "disable" };
        run("systemctl", &["--user", action, "--now", TIMER]).await?;
        self.emit(&emitter).await
    }

    async fn check_now(
        &self,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> fdo::Result<()> {
        let notchctl = notchctl()?;
        self.while_busy("checking", &emitter, async {
            // A failed check is recorded in the check file and shown from there.
            let _ = run(&notchctl, &["update", "--check"]).await;
        })
        .await
    }

    /// Runs in the notch-update unit, not here: installing restarts notchd, which would
    /// stop anything it had started itself. The call returns at once, because that restart
    /// would cut off its reply; an install that ends without one is reported by UpdateChanged.
    async fn install_now(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> fdo::Result<()> {
        user_install()?;
        self.claim("installing")?;
        self.emit(&emitter).await?;
        let connection = connection.clone();
        tokio::spawn(async move {
            let _ = run("systemctl", &["--user", "start", "notch-update.service"]).await;
            let server = connection.object_server();
            let Ok(iface) = server.interface::<_, UpdateIface>(OBJECT_PATH).await else {
                return;
            };
            let update = iface.get().await;
            *update.busy.lock().unwrap() = None;
            let _ = update.emit(iface.signal_emitter()).await;
        });
        Ok(())
    }

    #[zbus(signal)]
    pub async fn update_changed(emitter: &SignalEmitter<'_>, json: &str) -> zbus::Result<()>;
}

impl UpdateIface {
    async fn status(&self) -> UpdateStatus {
        let version = env!("CARGO_PKG_VERSION").to_owned();
        let check = read_check().unwrap_or_default();
        let update_available = is_newer(check.latest.as_deref(), &version);
        let automatic = match user_install() {
            Ok(()) => Some(timer_enabled().await),
            Err(_) => None,
        };
        UpdateStatus {
            version,
            latest: check.latest,
            update_available,
            automatic,
            busy: self.busy.lock().unwrap().clone(),
            checked_at: (check.checked_at > 0).then_some(check.checked_at),
            error: check.error,
        }
    }

    async fn emit(&self, emitter: &SignalEmitter<'_>) -> fdo::Result<()> {
        let json = to_json(&self.status().await);
        Ok(Self::update_changed(emitter, &json).await?)
    }

    fn claim(&self, what: &str) -> fdo::Result<()> {
        let mut busy = self.busy.lock().unwrap();
        if let Some(running) = busy.as_deref() {
            return Err(fdo::Error::Failed(format!("already {running}")));
        }
        *busy = Some(what.to_owned());
        Ok(())
    }

    async fn while_busy(
        &self,
        what: &str,
        emitter: &SignalEmitter<'_>,
        work: impl Future<Output = ()>,
    ) -> fdo::Result<()> {
        self.claim(what)?;
        self.emit(emitter).await?;
        work.await;
        *self.busy.lock().unwrap() = None;
        self.emit(emitter).await
    }
}

fn is_newer(latest: Option<&str>, current: &str) -> bool {
    let parse = |v: &str| Version::parse(v).ok();
    matches!((latest.and_then(parse), parse(current)), (Some(latest), Some(current)) if latest > current)
}

fn to_json(status: &UpdateStatus) -> String {
    serde_json::to_string(status).expect("UpdateStatus always serializes")
}

fn read_check() -> Option<UpdateCheck> {
    let path = PathBuf::from(std::env::var_os("HOME")?).join(UPDATE_CHECK_FILE);
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

/// Updates are for the install in `~/.local/bin`; the package is updated by apt.
fn user_install() -> fdo::Result<()> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let exe = std::env::current_exe().ok();
    match (home, exe) {
        (Some(home), Some(exe)) if exe.starts_with(home.join(".local/bin")) => Ok(()),
        _ => Err(fdo::Error::NotSupported(PACKAGE_MESSAGE.into())),
    }
}

fn notchctl() -> fdo::Result<String> {
    let exe = std::env::current_exe().map_err(|e| fdo::Error::Failed(e.to_string()))?;
    Ok(exe.with_file_name("notchctl").display().to_string())
}

async fn timer_enabled() -> bool {
    let output = Command::new("systemctl")
        .args(["--user", "is-enabled", TIMER])
        .output()
        .await;
    output.is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == "enabled")
}

async fn run(program: &str, args: &[&str]) -> fdo::Result<()> {
    let output = Command::new(program)
        .args(args)
        .output()
        .await
        .map_err(|e| fdo::Error::Failed(format!("{program}: {e}")))?;
    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        Err(fdo::Error::Failed(format!(
            "{program} {}: {}",
            args.join(" "),
            stderr.trim()
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_higher_version_is_an_update() {
        assert!(is_newer(Some("0.2.1"), "0.2.0"));
        assert!(!is_newer(Some("0.2.0"), "0.2.0"));
        assert!(!is_newer(Some("0.1.9"), "0.2.0"));
        assert!(!is_newer(Some("0.2.1-beta.1"), "0.2.1"));
        assert!(!is_newer(None, "0.2.0"));
        assert!(!is_newer(Some("latest"), "0.2.0"));
    }
}
