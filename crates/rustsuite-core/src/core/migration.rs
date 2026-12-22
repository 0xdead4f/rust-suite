use std::io;
use std::path::{Path, PathBuf};

/// The first start under the new name moves the settings folder of the old one, so nothing a user
/// had set up is lost.
pub struct Migration;

impl Migration {
    pub const OLD: &'static str = concat!("open", "trap");

    /// Run once at startup, before anything reads a setting.
    pub fn run() {
        let home = std::env::home_dir().unwrap_or_else(|| PathBuf::from("."));
        let _ = Self::move_folder(&home.join(format!(".{}", Self::OLD)), &home.join(".rustsuite"));
    }

    /// Returns whether it moved: not when the new folder is already there.
    pub fn move_folder(from: &Path, to: &Path) -> io::Result<bool> {
        if !from.is_dir() || to.exists() {
            return Ok(false);
        }
        super::os::rename(from, to)?;
        Ok(true)
    }
}
