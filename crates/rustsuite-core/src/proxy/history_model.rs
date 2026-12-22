//! The proxy history table's rows, with filtering.

use std::sync::Arc;

use chrono::{Local, TimeZone};
use parking_lot::{Mutex, RwLock};

use crate::core::LogEntry;

pub const HISTORY_COLUMNS: [&str; 18] = [
    "#",
    "Host",
    "Method",
    "URL",
    "Params",
    "Edited",
    "Status code",
    "Length",
    "MIME type",
    "Extension",
    "Title",
    "Notes",
    "TLS",
    "IP",
    "Time",
    "Cookies",
    "Start response timer",
    "Listener port",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HistoryCell {
    Null,
    Int(i32),
    Long(i64),
    Bool(bool),
    Str(String),
}

/// Rows are inclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryChange {
    RowsInserted(usize, usize),
    DataChanged,
}

pub type HistoryPredicate = Arc<dyn Fn(&LogEntry) -> bool + Send + Sync>;

pub type HistoryListener = Arc<dyn Fn(HistoryChange) + Send + Sync>;

struct Rows {
    all: Vec<Arc<LogEntry>>,
    shown: Vec<Arc<LogEntry>>,
    filter: HistoryPredicate,
}

/// Listeners are told after the rows are updated, on the caller's thread.
pub struct HistoryModel {
    tool_filter: Option<String>,
    rows: Mutex<Rows>,
    listeners: RwLock<Vec<HistoryListener>>,
}

fn everything() -> HistoryPredicate {
    Arc::new(|_| true)
}

impl HistoryModel {
    /// `None` keeps the entries of every tool.
    pub fn new(tool_filter: Option<&str>) -> HistoryModel {
        HistoryModel {
            tool_filter: tool_filter.map(str::to_string),
            rows: Mutex::new(Rows { all: Vec::new(), shown: Vec::new(), filter: everything() }),
            listeners: RwLock::new(Vec::new()),
        }
    }

    pub fn add_listener(&self, l: HistoryListener) {
        self.listeners.write().push(l);
    }

    fn fire(&self, change: HistoryChange) {
        let listeners = self.listeners.read().clone();
        for l in listeners {
            l(change);
        }
    }

    pub fn set_filter(&self, f: Option<HistoryPredicate>) {
        self.rows.lock().filter = f.unwrap_or_else(everything);
        self.reapply();
    }

    fn kept(&self, e: &LogEntry) -> bool {
        self.tool_filter.as_deref().is_none_or(|t| t == e.tool())
    }

    pub fn add(&self, e: &Arc<LogEntry>) {
        if !self.kept(e) {
            return;
        }
        let inserted = {
            let mut r = self.rows.lock();
            r.all.push(e.clone());
            if (r.filter)(e) {
                r.shown.push(e.clone());
                Some(r.shown.len() - 1)
            } else {
                None
            }
        };
        if let Some(i) = inserted {
            self.fire(HistoryChange::RowsInserted(i, i));
        }
    }

    pub fn reapply(&self) {
        {
            let mut r = self.rows.lock();
            let shown: Vec<Arc<LogEntry>> = r.all.iter().filter(|e| (r.filter)(e)).cloned().collect();
            r.shown = shown;
        }
        self.fire(HistoryChange::DataChanged);
    }

    /// Raises a single change.
    pub fn reload(&self, entries: &[Arc<LogEntry>]) {
        {
            let mut r = self.rows.lock();
            r.all = entries.iter().filter(|e| self.kept(e)).cloned().collect();
        }
        self.reapply();
    }

    /// Does not filter the rows again.
    pub fn fire_data_changed(&self) {
        self.fire(HistoryChange::DataChanged);
    }

    pub fn clear(&self) {
        {
            let mut r = self.rows.lock();
            r.all.clear();
            r.shown.clear();
        }
        self.fire(HistoryChange::DataChanged);
    }

    pub fn at(&self, row: i32) -> Option<Arc<LogEntry>> {
        let r = self.rows.lock();
        usize::try_from(row).ok().and_then(|i| r.shown.get(i).cloned())
    }

    /// Raises a single change.
    pub fn remove(&self, es: &[Arc<LogEntry>]) {
        {
            let mut r = self.rows.lock();
            // ponytail: a scan and a shift per entry, O(deleted x rows); a pointer set and
            // `retain` if thousands go at once.
            for e in es {
                if let Some(i) = r.all.iter().position(|x| Arc::ptr_eq(x, e)) {
                    r.all.remove(i);
                }
            }
        }
        self.reapply();
    }

    pub fn row_count(&self) -> usize {
        self.rows.lock().shown.len()
    }

    /// `Null` past the last row.
    pub fn value_at(&self, row: usize, col: usize) -> HistoryCell {
        let Some(e) = self.rows.lock().shown.get(row).cloned() else { return HistoryCell::Null };
        let blank_zero = |n: i64| HistoryCell::Str(if n == 0 { String::new() } else { n.to_string() });
        match col {
            0 => HistoryCell::Int(e.number()),
            1 => HistoryCell::Str(e.service().url()),
            2 => HistoryCell::Str(e.method()),
            3 => HistoryCell::Str(e.path_and_query()),
            4 => HistoryCell::Bool(e.has_parameters()),
            5 => HistoryCell::Bool(e.edited()),
            6 => HistoryCell::Str(e.status_text()),
            7 => blank_zero(e.response_len() as i64),
            8 => HistoryCell::Str(e.mime_type()),
            9 => HistoryCell::Str(e.file_extension()),
            10 => HistoryCell::Str(e.title()),
            11 => HistoryCell::Str(e.notes()),
            12 => HistoryCell::Bool(e.service().secure()),
            13 => HistoryCell::Str(e.remote_ip()),
            14 => HistoryCell::Str(format_time(e.time())),
            15 => HistoryCell::Str(e.cookies()),
            16 if e.duration_millis() <= 0 => HistoryCell::Null,
            16 => HistoryCell::Long(e.duration_millis()),
            17 => blank_zero(i64::from(e.listener_port())),
            _ => HistoryCell::Str(String::new()),
        }
    }
}

/// HH:mm:ss d MMM yyyy in the local time zone.
fn format_time(millis: i64) -> String {
    Local.timestamp_millis_opt(millis).single().map_or_else(String::new, |t| t.format("%H:%M:%S %-d %b %Y").to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{HttpMessage, HttpService};

    fn entry(tool: &str, path: &str) -> Arc<LogEntry> {
        let svc = HttpService::new("example.com", 80, false);
        Arc::new(LogEntry::new(tool, svc, HttpMessage::new(format!("GET {path} HTTP/1.1\r\nHost: example.com\r\n\r\n").into_bytes())))
    }

    #[test]
    fn rows_follow_the_tool_and_the_filter_and_say_what_changed() {
        let m = HistoryModel::new(Some("proxy"));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let s = seen.clone();
        m.add_listener(Arc::new(move |c| s.lock().push(c)));
        let (a, b) = (entry("proxy", "/a"), entry("proxy", "/b"));
        m.add(&entry("repeater", "/r"));
        m.add(&a);
        m.add(&b);
        assert_eq!(m.row_count(), 2, "another tool's entry is not kept");
        assert_eq!(seen.lock().as_slice(), [HistoryChange::RowsInserted(0, 0), HistoryChange::RowsInserted(1, 1)]);
        m.set_filter(Some(Arc::new(|e: &LogEntry| e.path_and_query() == "/b")));
        assert_eq!(m.row_count(), 1);
        assert!(Arc::ptr_eq(&m.at(0).unwrap(), &b));
        assert!(m.at(1).is_none() && m.at(-1).is_none());
        m.remove(std::slice::from_ref(&b));
        assert_eq!(m.row_count(), 0);
        m.set_filter(None);
        assert_eq!(m.row_count(), 1, "the removed entry stays gone");
        assert_eq!(m.value_at(0, 3), HistoryCell::Str("/a".into()));
        assert_eq!(m.value_at(0, 6), HistoryCell::Str(String::new()), "no status reads blank");
        a.set_error("failed to connect");
        assert_eq!(m.value_at(0, 6), HistoryCell::Str("Error".into()));
        assert_eq!(a.body_note().as_deref(), Some("Error: failed to connect"));
        assert_eq!(m.value_at(0, 16), HistoryCell::Null, "no duration is null");
    }
}
