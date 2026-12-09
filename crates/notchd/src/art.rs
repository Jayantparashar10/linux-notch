//! Loads artwork and keeps a copy named by its content hash.
//!
//! Browsers can reuse one artwork path for new content, and the shell caches images by path,
//! so the extension is always given the hashed copy.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};

use url::Url;

const MAX_DOWNLOAD_BYTES: u64 = 10 * 1024 * 1024;

/// Reads `file://` artwork, or downloads `https://` artwork. Other schemes are ignored,
/// so nothing is sent over plain HTTP.
pub fn fetch(url: &str) -> Option<Vec<u8>> {
    let parsed = Url::parse(url).ok()?;
    match parsed.scheme() {
        "file" => std::fs::read(parsed.to_file_path().ok()?).ok(),
        "https" => match ureq::get(url).call() {
            Ok(mut response) => response
                .body_mut()
                .with_config()
                .limit(MAX_DOWNLOAD_BYTES)
                .read_to_vec()
                .ok(),
            Err(e) => {
                eprintln!("notchd: artwork download failed: {e}");
                None
            }
        },
        _ => None,
    }
}

pub fn hash(bytes: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

/// `$XDG_RUNTIME_DIR/notch/art`: private to the user and cleared at logout.
pub fn cache_dir() -> PathBuf {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_else(|| "/tmp".into());
    PathBuf::from(runtime).join("notch/art")
}

pub fn store(dir: &Path, hash: u64, bytes: &[u8]) -> Option<PathBuf> {
    std::fs::create_dir_all(dir).ok()?;
    let path = dir.join(format!("{hash:016x}"));
    if !path.exists() {
        std::fs::write(&path, bytes).ok()?;
    }
    Some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_file_urls_and_ignores_other_schemes() {
        let dir = std::env::temp_dir().join(format!("notch-art-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("cover with space");
        std::fs::write(&file, b"bytes").unwrap();
        let url = Url::from_file_path(&file).unwrap();

        assert_eq!(fetch(url.as_str()), Some(b"bytes".to_vec()));
        assert_eq!(fetch("http://example.com/cover.png"), None);
        assert_eq!(fetch("not a url"), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn stores_one_copy_per_content() {
        let dir = std::env::temp_dir().join(format!("notch-store-test-{}", std::process::id()));
        let a = store(&dir, hash(b"a"), b"a").unwrap();
        let again = store(&dir, hash(b"a"), b"a").unwrap();
        let b = store(&dir, hash(b"b"), b"b").unwrap();
        assert_eq!(a, again);
        assert_ne!(a, b);
        assert_eq!(std::fs::read(b).unwrap(), b"b");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
