//! Signed releases: checking them, unpacking them and installing them in the user's home.
//!
//! A release is `linux-notch-x86_64-linux.tar.gz` with a minisign signature next to it
//! (`.minisig`). Its single top folder, `linux-notch/`, holds `VERSION`, `bin/notchd`,
//! `bin/notchctl`, `systemd/` units and the extension zip.

use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use flate2::read::GzDecoder;
use minisign_verify::{PublicKey, Signature};
use semver::Version;

pub const REPO: &str = "Jayantparashar10/linux-notch";
pub const ASSET: &str = "linux-notch-x86_64-linux.tar.gz";
pub const EXTENSION_UUID: &str = "notch@jayantparashar10.github.io";
const EXTENSION_ZIP: &str = "notch@jayantparashar10.github.io.shell-extension.zip";
const UNITS: [&str; 3] = [
    "notchd.service",
    "notch-update.service",
    "notch-update.timer",
];
const MAX_DOWNLOAD_BYTES: u64 = 100 * 1024 * 1024;

/// The key releases are signed with: the second line of `minisign.pub` in the repository.
pub fn release_key() -> PublicKey {
    let key = include_str!("../../../minisign.pub")
        .lines()
        .nth(1)
        .expect("minisign.pub has a key line");
    PublicKey::from_base64(key.trim()).expect("minisign.pub holds a valid key")
}

pub fn verify(tarball: &[u8], signature: &str, key: &PublicKey) -> Result<(), String> {
    let signature =
        Signature::decode(signature).map_err(|e| format!("unreadable signature: {e}"))?;
    key.verify(tarball, &signature, false)
        .map_err(|_| "the signature does not match: this file was not signed with the Linux Notch release key".into())
}

/// An unpacked release.
pub struct Release {
    dir: PathBuf,
    pub version: Version,
}

/// Unpacks a release that has already been verified.
pub fn unpack(tarball: &[u8], into: &Path) -> Result<Release, String> {
    tar::Archive::new(GzDecoder::new(tarball))
        .unpack(into)
        .map_err(|e| format!("cannot unpack the release: {e}"))?;
    let dir = into.join("linux-notch");
    let version = std::fs::read_to_string(dir.join("VERSION"))
        .map_err(|e| format!("the release has no VERSION file: {e}"))?;
    let version = Version::parse(version.trim()).map_err(|e| format!("bad VERSION: {e}"))?;
    Ok(Release { dir, version })
}

/// Where a user install lives.
pub struct Home {
    pub bin: PathBuf,
    pub units: PathBuf,
    pub data: PathBuf,
    pub extensions: PathBuf,
}

impl Home {
    pub fn new(home: &Path) -> Self {
        Home {
            bin: home.join(".local/bin"),
            units: home.join(".config/systemd/user"),
            data: home.join(".local/share/linux-notch"),
            extensions: home.join(".local/share/gnome-shell/extensions"),
        }
    }

    pub fn installed_version(&self) -> Option<Version> {
        let text = std::fs::read_to_string(self.data.join("VERSION")).ok()?;
        Version::parse(text.trim()).ok()
    }

    pub fn extension_zip(&self) -> PathBuf {
        self.data.join(EXTENSION_ZIP)
    }

    /// A symlink there means a development checkout; the installer leaves it alone.
    pub fn extension_is_linked(&self) -> bool {
        self.extensions.join(EXTENSION_UUID).is_symlink()
    }
}

/// Copies the binaries, units, extension zip and VERSION into place. Each file is written
/// next to its target and renamed over it, so a running notchd or notchctl is never left
/// half-written.
pub fn place_files(release: &Release, home: &Home) -> Result<(), String> {
    for name in ["notchd", "notchctl"] {
        place(
            &release.dir.join("bin").join(name),
            &home.bin.join(name),
            0o755,
        )?;
    }
    for unit in UNITS {
        place(
            &release.dir.join("systemd").join(unit),
            &home.units.join(unit),
            0o644,
        )?;
    }
    place(
        &release.dir.join(EXTENSION_ZIP),
        &home.extension_zip(),
        0o644,
    )?;
    place(
        &release.dir.join("VERSION"),
        &home.data.join("VERSION"),
        0o644,
    )
}

fn place(from: &Path, to: &Path, mode: u32) -> Result<(), String> {
    let error = |e: std::io::Error| format!("{}: {e}", to.display());
    std::fs::create_dir_all(to.parent().expect("targets are in a folder")).map_err(error)?;
    let partial = to.with_extension("notch-new");
    std::fs::copy(from, &partial).map_err(error)?;
    std::fs::set_permissions(&partial, std::fs::Permissions::from_mode(mode)).map_err(error)?;
    std::fs::rename(&partial, to).map_err(error)
}

/// What to run after the files are in place, in order.
pub fn activation_commands(home: &Home) -> Vec<Vec<String>> {
    let mut commands: Vec<Vec<String>> = [
        &["systemctl", "--user", "daemon-reload"][..],
        &[
            "systemctl",
            "--user",
            "enable",
            "notchd.service",
            "notch-update.timer",
        ],
        &["systemctl", "--user", "restart", "notchd.service"],
        &["systemctl", "--user", "start", "notch-update.timer"],
    ]
    .iter()
    .map(|command| command.iter().map(|s| s.to_string()).collect())
    .collect();
    if !home.extension_is_linked() {
        commands.push(vec![
            "gnome-extensions".into(),
            "install".into(),
            "--force".into(),
            home.extension_zip().display().to_string(),
        ]);
    }
    commands
}

/// `v0.2.0` or `0.2.0` from a release tag; `None` if it is not a version.
pub fn tag_version(tag: &str) -> Option<Version> {
    Version::parse(tag.trim_start_matches('v')).ok()
}

/// The tag of the newest published release.
pub fn latest_tag() -> Result<String, String> {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let mut response = ureq::get(&url)
        .header("User-Agent", "notchctl")
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| match e {
            // GitHub answers 404 for the latest release of a repository that has none.
            ureq::Error::StatusCode(404) => "no release has been published yet".to_owned(),
            e => format!("cannot reach GitHub: {e}"),
        })?;
    let text = response
        .body_mut()
        .read_to_string()
        .map_err(|e| format!("unexpected answer from GitHub: {e}"))?;
    let body: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("unexpected answer from GitHub: {e}"))?;
    body["tag_name"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| "GitHub lists no release".into())
}

pub fn download(url: &str) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    ureq::get(url)
        .header("User-Agent", "notchctl")
        .call()
        .map_err(|e| format!("cannot download {url}: {e}"))?
        .into_body()
        .into_reader()
        .take(MAX_DOWNLOAD_BYTES)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("cannot download {url}: {e}"))?;
    Ok(bytes)
}

pub fn asset_url(tag: &str, name: &str) -> String {
    format!("https://github.com/{REPO}/releases/download/{tag}/{name}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Vec<u8> {
        let path = format!(
            "{}/../../tests/fixtures/release/{name}",
            env!("CARGO_MANIFEST_DIR")
        );
        std::fs::read(path).unwrap()
    }

    fn test_key() -> PublicKey {
        let text = String::from_utf8(fixture("test-key.pub")).unwrap();
        PublicKey::from_base64(text.lines().nth(1).unwrap().trim()).unwrap()
    }

    fn signature() -> String {
        String::from_utf8(fixture(&format!("{ASSET}.minisig"))).unwrap()
    }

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

    #[test]
    fn only_a_matching_signature_passes() {
        let tarball = fixture(ASSET);
        assert_eq!(verify(&tarball, &signature(), &test_key()), Ok(()));

        let mut tampered = tarball.clone();
        let middle = tampered.len() / 2;
        tampered[middle] ^= 1;
        assert!(verify(&tampered, &signature(), &test_key()).is_err());

        // Signed with the test key, so the real release key must refuse it.
        assert!(verify(&tarball, &signature(), &release_key()).is_err());
        assert!(verify(&tarball, "not a signature", &test_key()).is_err());
    }

    #[test]
    fn installs_into_a_home_and_upgrades_in_place() {
        let temp = TempDir::new("release");
        let release = unpack(&fixture(ASSET), &temp.0.join("unpacked")).unwrap();
        assert_eq!(release.version, Version::new(9, 9, 9));

        let home = Home::new(&temp.0.join("home"));
        assert_eq!(home.installed_version(), None);
        place_files(&release, &home).unwrap();
        place_files(&release, &home).unwrap();

        assert_eq!(home.installed_version(), Some(Version::new(9, 9, 9)));
        for name in ["notchd", "notchctl"] {
            let mode = std::fs::metadata(home.bin.join(name))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o755, "{name}");
        }
        for unit in UNITS {
            assert!(home.units.join(unit).exists(), "{unit}");
        }
        assert!(home.extension_zip().exists());
        let leftovers = std::fs::read_dir(&home.bin)
            .unwrap()
            .filter(|e| {
                e.as_ref()
                    .unwrap()
                    .path()
                    .extension()
                    .is_some_and(|x| x == "notch-new")
            })
            .count();
        assert_eq!(leftovers, 0);
    }

    #[test]
    fn a_linked_extension_is_left_alone() {
        let temp = TempDir::new("linked");
        let home = Home::new(&temp.0);
        assert!(
            activation_commands(&home)
                .iter()
                .any(|c| c[0] == "gnome-extensions")
        );

        std::fs::create_dir_all(&home.extensions).unwrap();
        std::os::unix::fs::symlink(&temp.0, home.extensions.join(EXTENSION_UUID)).unwrap();
        assert!(home.extension_is_linked());
        assert!(
            !activation_commands(&home)
                .iter()
                .any(|c| c[0] == "gnome-extensions")
        );
    }

    #[test]
    fn reads_release_tags() {
        assert_eq!(tag_version("v0.2.0"), Some(Version::new(0, 2, 0)));
        assert_eq!(tag_version("0.2.0"), Some(Version::new(0, 2, 0)));
        assert_eq!(tag_version("nightly"), None);
        assert!(tag_version("v0.2.0").unwrap() > Version::parse("0.1.1").unwrap());
        assert!(tag_version("v0.2.0-beta.1").unwrap() < Version::new(0, 2, 0));
    }

    #[test]
    fn the_release_key_is_the_repositorys() {
        let key = include_str!("../../../minisign.pub");
        assert!(key.contains("RWQH2jXZ4/a/5DC5KQA2X4pCypb06tGYSUvzsXx0iURG39rlWymo0QR/"));
        release_key();
    }
}
