//! The configuration library: saved items of one kind, plain text files under
//! `~/.rustsuite/library/<kind>/` so they can be shared.

use crate::core::os;
use std::path::{Path, PathBuf};

pub struct LibraryDialog;

impl LibraryDialog {
    pub const COLUMNS: [&'static str; 3] = ["Name", "Functions", "Last used"];
    pub const CUSTOM: &'static str = "Custom";
    pub const SAVE_TITLE: &'static str = "Save to library";

    pub fn dir(kind: &str) -> PathBuf {
        std::env::home_dir().unwrap_or_else(|| PathBuf::from(".")).join(".rustsuite").join("library").join(kind)
    }

    pub fn names(kind: &str) -> Vec<String> {
        Self::names_in(&Self::dir(kind))
    }

    pub fn names_in(dir: &Path) -> Vec<String> {
        let mut out: Vec<String> = match std::fs::read_dir(dir) {
            Ok(entries) => entries.flatten().filter_map(|e| e.file_name().to_str()?.strip_suffix(".txt").map(str::to_string)).collect(),
            Err(_) => Vec::new(),
        };
        out.sort();
        out
    }

    pub fn read(kind: &str, name: &str) -> Option<String> {
        Self::read_in(&Self::dir(kind), name)
    }

    pub fn read_in(dir: &Path, name: &str) -> Option<String> {
        std::fs::read_to_string(dir.join(format!("{name}.txt"))).ok()
    }

    /// A character other than a letter, digit, space, `_`, `.` or `-` in the name becomes `_`; a
    /// Windows device name gets `_` after it ([`os::guard_file_name`]).
    pub fn write(kind: &str, name: &str, text: &str) -> Result<(), String> {
        Self::write_in(&Self::dir(kind), name, text)
    }

    pub fn write_in(dir: &Path, name: &str, text: &str) -> Result<(), String> {
        let safe: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, ' ' | '_' | '.' | '-') { c } else { '_' }).collect();
        std::fs::create_dir_all(dir)
            .and_then(|()| std::fs::write(dir.join(os::guard_file_name(&format!("{safe}.txt"))), text))
            .map_err(|e| format!("Could not save to the library: {e}"))
    }

    /// The table's rows: none unless the Custom chip is on, then each item whose name holds
    /// the search (stripped, without case), with its kind and when it was last written.
    pub fn rows(kind: &str, custom: bool, query: &str) -> Vec<[String; 3]> {
        Self::rows_in(&Self::dir(kind), kind, custom, query)
    }

    pub fn rows_in(dir: &Path, kind: &str, custom: bool, query: &str) -> Vec<[String; 3]> {
        if !custom {
            return Vec::new();
        }
        let q = query.trim().to_lowercase();
        Self::names_in(dir)
            .into_iter()
            .filter(|n| q.is_empty() || n.to_lowercase().contains(&q))
            .map(|n| {
                let used = std::fs::metadata(dir.join(format!("{n}.txt")))
                    .and_then(|m| m.modified())
                    .map(|t| chrono::DateTime::<chrono::Local>::from(t).format("%H:%M %d %b %Y").to_string())
                    .unwrap_or_default();
                [n, kind.to_string(), used]
            })
            .collect()
    }
}
