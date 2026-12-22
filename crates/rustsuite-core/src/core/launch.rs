use super::{Bytes, Debug, Settings};
use parking_lot::RwLock;
use std::path::{Path, PathBuf};

static TEMP_DIR: RwLock<Option<PathBuf>> = RwLock::new(None);

/// Where temporary files go (Settings > Suite).
pub struct Launch;

impl Launch {
    pub const TEMP_MODE: &'static str = "temp.mode";
    pub const TEMP_DIR: &'static str = "temp.dir";

    /// Call at startup, before anything makes a temporary file. Returns the folder now in use.
    pub fn apply_temp_dir(s: &Settings) -> String {
        if s.get(Self::TEMP_MODE, "default") == "custom" {
            let dir = Bytes::trim(&s.get(Self::TEMP_DIR, "")).to_string();
            if !dir.is_empty() {
                let p = Path::new(&dir);
                match std::fs::create_dir_all(p) {
                    Ok(()) if p.is_dir() && writable(p) => {
                        *TEMP_DIR.write() = Some(std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf()));
                    }
                    Ok(()) => Debug::log(&format!("temporary files location is not a writable folder, using the default: {dir}")),
                    Err(e) => Debug::log(&format!("temporary files location cannot be used, using the default: {dir} ({e})")),
                }
            }
        }
        Self::temp_dir().to_string_lossy().into_owned()
    }

    pub fn temp_dir() -> PathBuf {
        TEMP_DIR.read().clone().unwrap_or_else(std::env::temp_dir)
    }

    /// `None` goes back to the system's.
    pub fn set_temp_dir(dir: Option<PathBuf>) {
        *TEMP_DIR.write() = dir;
    }
}

/// Whether a file can be made in the folder.
pub(crate) fn writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".rustsuite-write-test-{}", std::process::id()));
    match std::fs::OpenOptions::new().write(true).create_new(true).open(&probe) {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(e) => e.kind() == std::io::ErrorKind::AlreadyExists,
    }
}
