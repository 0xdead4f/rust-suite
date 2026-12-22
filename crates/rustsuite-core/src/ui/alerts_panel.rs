//! The event log's table, newest first.

use std::sync::Arc;

use crate::core::Alert;

pub struct AlertsPanel;

impl AlertsPanel {
    pub const COLUMNS: [&'static str; 3] = ["Time", "Tool", "Message"];
    pub const WIDTHS: [f32; 3] = [90.0, 90.0, 900.0];
    pub const CLEAR: &'static str = "clear";

    /// Row 0 is the newest alert.
    pub fn value_at(alerts: &[Arc<Alert>], r: usize, c: usize) -> String {
        let Some(a) = alerts.len().checked_sub(r + 1).map(|i| &alerts[i]) else { return String::new() };
        match c {
            0 => Self::time_text(a.time),
            1 => a.tool.clone(),
            _ => Self::message_text(a),
        }
    }

    /// Local time: "3:04:05 PM".
    pub fn time_text(millis: i64) -> String {
        use chrono::{Local, TimeZone};
        match Local.timestamp_millis_opt(millis) {
            chrono::LocalResult::Single(t) | chrono::LocalResult::Ambiguous(t, _) => t.format("%-I:%M:%S %p").to_string(),
            chrono::LocalResult::None => String::new(),
        }
    }

    /// After `[n]  ` once the same alert has been raised n > 1 times in a row.
    pub fn message_text(a: &Alert) -> String {
        let n = a.repeats();
        if n > 1 { format!("[{n}]  {}", a.message) } else { a.message.clone() }
    }
}
