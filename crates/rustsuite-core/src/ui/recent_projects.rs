//! The startup screen's recently used project files, most recent first, in a small tab-separated
//! file. A backslash, tab or line end inside a name or path is written escaped.

use super::{absolute, file_name};
use crate::core::os;
use crate::core::settings::settings_file;
use std::path::{Path, PathBuf};

/// `opened` is in epoch milliseconds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecentProjectsEntry {
    pub name: String,
    pub file: PathBuf,
    pub last_accessed: i64,
}

pub struct RecentProjects;

const MAX: usize = 20;

impl RecentProjects {
    /// Beside the settings, so that tests, which have a file of their own for those, leave the user's list alone.
    pub fn store() -> PathBuf {
        settings_file().unwrap_or_else(|| ".rustsuite/settings.json".into()).with_file_name("recent-projects.tsv")
    }

    pub fn load() -> Vec<RecentProjectsEntry> {
        Self::load_from(&Self::store())
    }

    pub fn load_from(p: &Path) -> Vec<RecentProjectsEntry> {
        let mut out = Vec::new();
        let Ok(text) = std::fs::read_to_string(p) else { return out };
        for line in text.lines() {
            let f: Vec<&str> = line.splitn(3, '\t').collect();
            if f.len() < 3 {
                continue;
            }
            let file = PathBuf::from(Self::unescape(f[1]));
            // Skip projects whose file was deleted or moved. The name shown is always the file's own,
            // whatever an older entry recorded.
            if !file.is_file() {
                continue;
            }
            let Ok(last) = f[2].parse::<i64>() else { continue };
            let name = file_name(&file);
            out.push(RecentProjectsEntry { name, file, last_accessed: last });
        }
        out
    }

    /// `name` is only a fallback for a file with no name: the two are never allowed to drift.
    pub fn record(name: Option<&str>, file: Option<&Path>) {
        Self::record_in(&Self::store(), name, file);
    }

    pub fn record_in(p: &Path, name: Option<&str>, file: Option<&Path>) {
        let Some(file) = file else { return };
        let mut list = Self::load_from(p);
        let abs = absolute(file);
        list.retain(|e| !os::same_name(absolute(&e.file), &abs));
        let own = file_name(file);
        let shown = if own.trim().is_empty() { name.unwrap_or("").to_string() } else { own };
        let now = chrono::Utc::now().timestamp_millis();
        list.insert(0, RecentProjectsEntry { name: shown, file: file.to_path_buf(), last_accessed: now });
        list.truncate(MAX);
        let mut b = String::new();
        for e in &list {
            b.push_str(&Self::escape(&e.name));
            b.push('\t');
            b.push_str(&Self::escape(&absolute(&e.file).to_string_lossy()));
            b.push('\t');
            b.push_str(&e.last_accessed.to_string());
            b.push('\n');
        }
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(p, b);
    }

    pub fn escape(s: &str) -> String {
        let mut b = String::with_capacity(s.len() + 8);
        for c in s.chars() {
            match c {
                '\\' => b.push_str("\\\\"),
                '\t' => b.push_str("\\t"),
                '\r' => b.push_str("\\r"),
                '\n' => b.push_str("\\n"),
                _ => b.push(c),
            }
        }
        b
    }

    pub fn unescape(s: &str) -> String {
        let chars: Vec<char> = s.chars().collect();
        let mut b = String::with_capacity(s.len());
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i];
            if c != '\\' || i + 1 == chars.len() {
                b.push(c);
                i += 1;
                continue;
            }
            i += 1;
            match chars[i] {
                '\\' => b.push('\\'),
                't' => b.push('\t'),
                'r' => b.push('\r'),
                'n' => b.push('\n'),
                n => {
                    b.push(c);
                    b.push(n);
                }
            }
            i += 1;
        }
        b
    }

    pub fn base_name(f: &Path) -> String {
        let n = file_name(f);
        match n.rfind('.') {
            Some(dot) if dot > 0 => n[..dot].to_string(),
            _ => n,
        }
    }
}
