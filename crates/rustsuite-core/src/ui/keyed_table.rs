//! A small table kept in one settings key: a line a row, a tab between cells, with an optional
//! leading "Enabled" column.

use super::Eol;
use crate::core::{Settings, os_message};

/// The column name that makes the first column a tick box.
pub const KEYED_ENABLED: &str = "Enabled";
pub const KEYED_DEFAULT_BUTTONS: [&str; 3] = ["Add", "Edit", "Remove"];
pub const KEYED_MIN_HEIGHT: i32 = 150;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeyedRows {
    cols: Vec<String>,
    enabled_column: bool,
    rows: Vec<Vec<String>>,
}

impl KeyedRows {
    pub fn new(cols: &[&str]) -> KeyedRows {
        KeyedRows { cols: cols.iter().map(|c| c.to_string()).collect(), enabled_column: cols.first() == Some(&KEYED_ENABLED), rows: Vec::new() }
    }

    pub fn columns(&self) -> &[String] {
        &self.cols
    }

    pub fn enabled_column(&self) -> bool {
        self.enabled_column
    }

    pub fn first_data_column(&self) -> usize {
        usize::from(self.enabled_column)
    }

    pub fn rows(&self) -> Vec<Vec<String>> {
        self.rows.clone()
    }

    pub fn row(&self, i: usize) -> &[String] {
        &self.rows[i]
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Empty cells, "true" in an Enabled column.
    pub fn blank(&self) -> Vec<String> {
        let mut r = vec![String::new(); self.cols.len()];
        if self.enabled_column {
            r[0] = "true".to_string();
        }
        r
    }

    /// Empty lines are skipped; missing cells are empty and extra ones dropped.
    pub fn load(&mut self, value: &str) {
        self.rows.clear();
        if value.is_empty() {
            return;
        }
        for line in value.split('\n') {
            if line.is_empty() {
                continue;
            }
            let mut r = self.blank();
            for (slot, cell) in r.iter_mut().zip(line.split('\t')) {
                *slot = cell.to_string();
            }
            self.rows.push(r);
        }
    }

    /// A newline inside a cell becomes a space; a tab inside a cell is not escaped.
    pub fn serialize(&self) -> String {
        let mut sb = String::new();
        for r in &self.rows {
            sb.push_str(&r.join("\t").replace('\n', " "));
            sb.push('\n');
        }
        sb
    }

    pub fn read(&mut self, settings: &Settings, key: &str) {
        self.load(&settings.get(key, ""));
    }

    pub fn save(&self, settings: &Settings, key: &str) {
        settings.set(key, &self.serialize());
    }

    /// "" past the end of a short row.
    pub fn value_at(&self, r: usize, c: usize) -> &str {
        self.rows[r].get(c).map_or("", String::as_str)
    }

    /// On unless it says "false".
    pub fn is_enabled(&self, r: usize) -> bool {
        self.value_at(r, 0) != "false"
    }

    /// False when there is no such column.
    pub fn set_enabled(&mut self, r: usize, on: bool) -> bool {
        if !self.enabled_column {
            return false;
        }
        self.rows[r][0] = on.to_string();
        true
    }

    pub fn add(&mut self, row: Vec<String>) {
        self.rows.push(row);
    }

    pub fn set(&mut self, i: usize, row: Vec<String>) {
        self.rows[i] = row;
    }

    pub fn remove(&mut self, i: usize) -> Vec<String> {
        self.rows.remove(i)
    }

    /// The row it went to, or `None` with nothing changed.
    pub fn move_row(&mut self, selected: Option<usize>, d: i32) -> Option<usize> {
        let i = selected?;
        let to = i64::try_from(i).ok()? + i64::from(d);
        if to < 0 || to >= self.rows.len() as i64 {
            return None;
        }
        let to = to as usize;
        let r = self.rows.remove(i);
        self.rows.insert(to, r);
        Some(to)
    }

    /// The row `form` makes from what was entered: `values[c]` for each column the form asked
    /// for (already stripped, or raw for a password), `None` for a locked column or one before
    /// the first data column. A locked cell keeps the edited row's value, or "" for a new row;
    /// an edited row keeps its Enabled cell.
    pub fn form_row(&self, editing: Option<&[String]>, values: &[Option<String>]) -> Vec<String> {
        let mut r = self.blank();
        if let Some(e) = editing
            && self.enabled_column
        {
            r[0] = e[0].clone();
        }
        for (c, slot) in r.iter_mut().enumerate().skip(self.first_data_column()) {
            *slot = match values.get(c).cloned().flatten() {
                Some(v) => v,
                None => editing.and_then(|e| e.get(c)).cloned().unwrap_or_default(),
            };
        }
        r
    }
}

pub fn is_password_column(name: &str) -> bool {
    name.to_lowercase().contains("password")
}

/// The last that equals it ignoring case.
pub fn choice_match(values: &[String], value: &str) -> Option<usize> {
    values.iter().rposition(|v| v.eq_ignore_ascii_case(value))
}

pub fn text_lines(text: &str) -> Vec<String> {
    Eol::lf(text).lines().map(String::from).collect()
}

pub fn read_all_lines(path: &std::path::Path) -> Result<Vec<String>, String> {
    let bytes = std::fs::read(path).map_err(|e| io_message(&e, path))?;
    let text = String::from_utf8(bytes).map_err(|_| format!("{} (not UTF-8 text)", path.display()))?;
    Ok(text_lines(&text))
}

/// Names the file and the system's reason.
pub fn io_message(e: &std::io::Error, path: &std::path::Path) -> String {
    format!("{} ({})", path.display(), os_message(e))
}
