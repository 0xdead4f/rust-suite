//! An attack's results table: its columns and rows, their order, the text the Save menu writes, and
//! where a project keeps its saved attacks.

use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::attack_file::{AttackFile, EXTENSION, Saved};
use super::result::{CellValue, ColumnClass, Result};
use crate::core::{Bytes, HttpMessage, HttpService, os_message};
use crate::ui::{NumberSorter, Properties, SortKey, io_message};

const NL: &str = if cfg!(windows) { "\r\n" } else { "\n" };

pub struct ResultsWindow;

impl ResultsWindow {
    /// The columns every attack has, before any the response matching adds.
    pub const FIXED: usize = 11;
    pub const COLUMNS: [&'static str; 11] =
        ["Request", "Payload", "Status code", "Time of day", "Response received", "Response completed", "Error", "Timeout", "Length", "Cookies", "Comment"];
    /// The table keeps them in proportion at any width.
    pub const WIDTHS: [f32; 11] = [159.0, 397.0, 191.0, 180.0, 162.0, 162.0, 127.0, 127.0, 159.0, 200.0, 398.0];
    pub const EXTRA_WIDTH: f32 = 130.0;
    /// Left out until they are asked for: Time of day, Response completed and Cookies.
    pub const OPTIONAL: [usize; 3] = [3, 5, 9];
    /// The one column a user may edit.
    pub const COMMENT: usize = 10;
    pub const ERROR: usize = 6;
    pub const TIMEOUT: usize = 7;
    /// `#rrggbb` (blank for "None") and the name shown.
    pub const HIGHLIGHTS: [(&'static str, &'static str); 10] = [
        ("", "None"),
        ("#ff6b6b", "Red"),
        ("#ffa94d", "Orange"),
        ("#ffe066", "Yellow"),
        ("#8ce99a", "Green"),
        ("#66d9e8", "Cyan"),
        ("#74c0fc", "Blue"),
        ("#faa2c1", "Pink"),
        ("#e599f7", "Magenta"),
        ("#ced4da", "Grey"),
    ];

    pub fn title(attack_number: i32, svc: Option<&HttpService>) -> String {
        format!("{attack_number}. Intruder attack of {}", svc.map(HttpService::url).unwrap_or_default())
    }

    /// The attack's own title, then the file it came from.
    pub fn saved_title(title: Option<&str>, file_name: &str) -> String {
        let title = match title {
            Some(t) if !t.trim().is_empty() => t,
            _ => "Intruder attack",
        };
        format!("{title} (saved: {file_name})")
    }

    pub fn column_names(extra: &[String]) -> Vec<String> {
        Self::COLUMNS.iter().map(|c| c.to_string()).chain(extra.iter().cloned()).collect()
    }

    pub fn column_class(column: usize, extra: &[ColumnClass]) -> ColumnClass {
        if column >= Self::FIXED {
            return extra.get(column - Self::FIXED).copied().unwrap_or(ColumnClass::String);
        }
        match column {
            0 | 2 | 8 => ColumnClass::Integer,
            4 | 5 => ColumnClass::Long,
            6 | 7 => ColumnClass::Boolean,
            _ => ColumnClass::String,
        }
    }

    pub fn widths(extra: usize) -> Vec<f32> {
        Self::WIDTHS.iter().copied().chain(std::iter::repeat_n(Self::EXTRA_WIDTH, extra)).collect()
    }

    /// `now_ms` stands in for a sending time that is not known.
    pub fn row(r: &Result, columns: usize, now_ms: i64) -> Vec<CellValue> {
        let answered = r.response.is_some();
        let failed = r.error.as_deref().is_some_and(|e| !e.is_empty());
        let timed_out = failed && r.error.as_deref().is_some_and(|e| e.to_lowercase().contains("timed out"));
        let mut row = vec![
            CellValue::Int(r.number),
            r.payload.clone().map_or(CellValue::Null, CellValue::Str),
            if r.status > 0 { CellValue::Int(r.status) } else { CellValue::Null },
            CellValue::Str(Self::time_of_day(if r.sent_at > 0 { r.sent_at } else { now_ms })),
            if answered { CellValue::Long(if r.first_byte >= 0 { r.first_byte.min(r.millis) } else { r.millis }) } else { CellValue::Null },
            if answered { CellValue::Long(r.millis) } else { CellValue::Null },
            CellValue::Bool(failed && !timed_out),
            CellValue::Bool(timed_out),
            if answered { CellValue::Int(r.length) } else { CellValue::Null },
            CellValue::Str(Self::cookies(r.response.as_ref())),
            CellValue::Str(String::new()),
        ];
        row.resize(columns.max(Self::FIXED), CellValue::Null);
        for (i, v) in r.extra.iter().enumerate() {
            if Self::FIXED + i < row.len() {
                row[Self::FIXED + i] = v.clone();
            }
        }
        row
    }

    pub fn time_of_day(epoch_ms: i64) -> String {
        use chrono::TimeZone as _;
        match chrono::Local.timestamp_millis_opt(epoch_ms) {
            chrono::LocalResult::Single(t) | chrono::LocalResult::Ambiguous(t, _) => t.format("%H:%M:%S %-d %b %Y").to_string(),
            chrono::LocalResult::None => String::new(),
        }
    }

    /// `name=value` pairs parted by `"; "`: each `Set-Cookie` header in the first 64 KiB up to the
    /// first `;`.
    pub fn cookies(response: Option<&HttpMessage>) -> String {
        let Some(response) = response else { return String::new() };
        let raw = response.raw();
        let head = Bytes::str(&raw[..raw.len().min(65536)]);
        let mut out = String::new();
        for line in head.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)) {
            if line.is_empty() {
                break;
            }
            if !line.get(..11).is_some_and(|h| h.eq_ignore_ascii_case("Set-Cookie:")) {
                continue;
            }
            let pair = Bytes::trim(&line[11..]);
            let pair = pair.find(';').map_or(pair, |semi| &pair[..semi]);
            if !out.is_empty() {
                out.push_str("; ");
            }
            out.push_str(pair);
        }
        out
    }

    /// An empty cell first; numbers and flags by their value; text in natural order.
    pub fn compare(a: &CellValue, b: &CellValue, class: ColumnClass) -> Ordering {
        match (a, b) {
            (CellValue::Null, CellValue::Null) => Ordering::Equal,
            (CellValue::Null, _) => Ordering::Less,
            (_, CellValue::Null) => Ordering::Greater,
            _ if class == ColumnClass::String => NumberSorter::natural(&Self::text_ref(a), &Self::text_ref(b)),
            (CellValue::Bool(x), CellValue::Bool(y)) => x.cmp(y),
            _ => match (Self::number(a), Self::number(b)) {
                (Some(x), Some(y)) => x.cmp(&y),
                _ => NumberSorter::natural(&Self::text_ref(a), &Self::text_ref(b)),
            },
        }
    }

    /// Borrowed when the cell holds text.
    fn text_ref(v: &CellValue) -> Cow<'_, str> {
        match v {
            CellValue::Str(s) => Cow::Borrowed(s),
            v => Cow::Owned(Self::text(v)),
        }
    }

    fn number(v: &CellValue) -> Option<i64> {
        match v {
            CellValue::Int(n) => Some(i64::from(*n)),
            CellValue::Long(n) => Some(*n),
            _ => None,
        }
    }

    /// Rows that compare equal keep model order. Filtering is the caller's.
    pub fn sorted(rows: &[Vec<CellValue>], classes: &[ColumnClass], keys: &[SortKey]) -> Vec<usize> {
        let mut view: Vec<usize> = (0..rows.len()).collect();
        if keys.is_empty() {
            return view;
        }
        view.sort_by(|&a, &b| Self::compare_rows(rows, classes, keys, a, b));
        view
    }

    pub fn compare_rows(rows: &[Vec<CellValue>], classes: &[ColumnClass], keys: &[SortKey], a: usize, b: usize) -> Ordering {
        let null = CellValue::Null;
        for k in keys {
            let class = classes.get(k.column).copied().unwrap_or(ColumnClass::String);
            let (x, y) = (rows[a].get(k.column).unwrap_or(&null), rows[b].get(k.column).unwrap_or(&null));
            let o = Self::compare(x, y, class);
            let o = if k.ascending { o } else { o.reverse() };
            if o != Ordering::Equal {
                return o;
            }
        }
        a.cmp(&b)
    }

    pub fn text(v: &CellValue) -> String {
        match v {
            CellValue::Null => String::new(),
            CellValue::Int(n) => n.to_string(),
            CellValue::Long(n) => n.to_string(),
            CellValue::Bool(b) => b.to_string(),
            CellValue::Str(s) => s.clone(),
        }
    }

    /// Quoted, its quotes doubled, when it holds a comma, a quote or a line break.
    pub fn csv(s: &str) -> String {
        if s.contains(',') || s.contains('"') || s.contains('\n') {
            return format!("\"{}\"", s.replace('"', "\"\""));
        }
        s.to_string()
    }

    /// Every row the table holds, shown or not, in the order they came.
    pub fn csv_text(names: &[String], rows: &[Vec<CellValue>]) -> String {
        let mut out = String::new();
        out.push_str(&names.iter().map(|n| Self::csv(n)).collect::<Vec<_>>().join(","));
        out.push_str(NL);
        for row in rows {
            let line: Vec<String> = (0..names.len()).map(|c| Self::csv(&row.get(c).map(Self::text).unwrap_or_default())).collect();
            out.push_str(&line.join(","));
            out.push_str(NL);
        }
        out
    }

    /// Each response kept, under a line naming its request and payload, and how many there were.
    pub fn responses_text(results: &[Result]) -> (Vec<u8>, usize) {
        let mut out = Vec::new();
        let mut kept = 0;
        for r in results {
            let Some(resp) = &r.response else { continue };
            let payload = r.payload.as_deref().unwrap_or("");
            let more = if payload.is_empty() { String::new() } else { format!(" payload {payload}") };
            out.extend_from_slice(format!("======== request {}{more} ========\r\n", r.number).as_bytes());
            out.extend_from_slice(resp.raw());
            out.extend_from_slice(b"\r\n");
            kept += 1;
        }
        (out, kept)
    }

    pub fn configuration_text(config: &BTreeMap<String, String>, title: &str) -> String {
        let mut p = Properties::new();
        for (k, v) in config {
            p.set_property(k, v);
        }
        p.store(Some(title))
    }

    /// A folder beside the project, named after its file.
    pub fn attack_folder(project: &Path) -> PathBuf {
        let absolute = if project.is_absolute() { project.to_path_buf() } else { std::env::current_dir().map(|d| d.join(project)).unwrap_or_else(|_| project.to_path_buf()) };
        let name = absolute.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        absolute.parent().unwrap_or(Path::new("")).join(format!("{name}.attacks"))
    }

    /// Every run of characters other than letters, digits, `.`, `_` and `-` becomes one `-`, then
    /// `-2`, `-3`, ... until the name is free.
    pub fn project_file(dir: &Path, title: &str) -> PathBuf {
        let mut base = String::new();
        let mut run = false;
        for c in title.chars() {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                base.push(c);
                run = false;
            } else if !run {
                base.push('-');
                run = true;
            }
        }
        let mut f = dir.join(format!("{base}.{EXTENSION}"));
        let mut n = 2;
        while f.exists() {
            f = dir.join(format!("{base}-{n}.{EXTENSION}"));
            n += 1;
        }
        f
    }

    /// Given the saved-attack extension when its name has no dot.
    pub fn with_extension(f: &Path) -> PathBuf {
        let name = Self::file_name(f);
        if name.contains('.') { f.to_path_buf() } else { f.with_file_name(format!("{name}.{EXTENSION}")) }
    }

    pub fn file_name(f: &Path) -> String {
        f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    }

    pub fn write_file(f: &Path, bytes: &[u8]) -> std::result::Result<(), String> {
        std::fs::write(f, bytes).map_err(|e| io_message(&e, f))
    }

    pub fn read_saved(f: &Path) -> std::result::Result<Saved, String> {
        let mut file = std::fs::File::open(f).map_err(|e| io_message(&e, f))?;
        AttackFile::read(&mut file).map_err(|e| if e.kind() == std::io::ErrorKind::UnexpectedEof { "the file is cut short".to_string() } else { os_message(&e) })
    }
}
