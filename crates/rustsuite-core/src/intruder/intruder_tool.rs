//! Intruder's settings keys and texts, the state a project saves, and what stops an attack from
//! starting.

use std::collections::BTreeMap;

use serde_json::Value;

use super::config_text::MARK;
use crate::core::Bytes;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SavedTabs {
    /// A project saved before Intruder had tabs: one marked request.
    Marked(String),
    /// One row per tab: title, target, marked request and (later projects) the Host-header
    /// tick, then the attack configuration. Rows too short to hold a request are left out.
    Tabs(Vec<Vec<String>>),
    Nothing,
}

pub struct IntruderTool;

impl IntruderTool {
    pub const NAME: &'static str = "intruder";
    pub const INTRO_HIDDEN: &'static str = "intruder.introHidden";
    pub const PAYLOADS_INTRO_HIDDEN: &'static str = "intruder.payloads.introHidden";
    pub const CONFIG_KIND: &'static str = "intruder-attack";
    pub const INTRO: &'static str = "Configure automated attacks that send the same request many times, substituting specific values with predetermined payloads each time.";
    /// `\u{1}`..`\u{2}` is set in bold.
    pub const PAYLOADS_INTRO: &'static str =
        "To get started, highlight the part of the request or target you want to replace, then click \u{1}Add \u{a7}\u{2} to set a payload position.";
    pub const RENAME_PROMPT: &'static str = "Enter the new tab name";
    pub const CONFIG_FILE: &'static str = "intruder-attack-config.properties";
    /// Indexes into a saved tab's row.
    pub const S_TITLE: usize = 0;
    pub const S_TARGET: usize = 1;
    pub const S_MARKED: usize = 2;
    pub const S_HOST: usize = 3;
    pub const S_CONFIG: usize = 4;

    pub fn save_state(rows: &[[String; 5]]) -> Option<Value> {
        if rows.is_empty() {
            return None;
        }
        Some(Value::Array(rows.iter().map(|r| Value::Array(r.iter().map(|s| Value::String(s.clone())).collect())).collect()))
    }

    pub fn saved_tabs(state: &Value) -> SavedTabs {
        match state {
            Value::String(marked) => SavedTabs::Marked(marked.clone()),
            Value::Array(rows) if !rows.is_empty() => SavedTabs::Tabs(
                rows.iter()
                    .filter_map(|r| r.as_array()?.iter().map(|v| v.as_str().map(str::to_string)).collect::<Option<Vec<String>>>())
                    .filter(|r| r.len() > Self::S_MARKED)
                    .collect(),
            ),
            _ => SavedTabs::Nothing,
        }
    }

    /// Text rather than an object: a version that knows only rows of texts still opens the project.
    pub fn config_cell(config: &BTreeMap<String, String>) -> String {
        serde_json::to_string(config).unwrap_or_default()
    }

    pub fn saved_config(row: &[String]) -> Option<BTreeMap<String, String>> {
        serde_json::from_str(row.get(Self::S_CONFIG)?).ok()
    }

    /// The saved state without the payload files it names, which would be read here and sent to the
    /// project's targets.
    pub fn without_files(state: Value) -> Value {
        let SavedTabs::Tabs(mut rows) = Self::saved_tabs(&state) else { return state };
        for row in &mut rows {
            if let Some(mut config) = Self::saved_config(row) {
                config.retain(|k, _| !(k.starts_with("payloads/") && k.ends_with("/file")));
                row[Self::S_CONFIG] = Self::config_cell(&config);
            }
        }
        Value::from(rows)
    }

    pub fn parse_boolean(s: &str) -> bool {
        s.eq_ignore_ascii_case("true")
    }

    /// Kept above any title that is a number.
    pub fn tab_counter<'a>(counter: i32, titles: impl IntoIterator<Item = &'a str>) -> i32 {
        titles.into_iter().filter_map(|t| Bytes::trim(t).parse::<i32>().ok()).fold(counter, i32::max)
    }

    /// The request without its position markers, every line ended CRLF, as Latin-1 bytes.
    pub fn repeater_request(marked: &str) -> Vec<u8> {
        let plain = marked.replace(MARK, "");
        Bytes::bytes(&plain.replace("\r\n", "\n").replace('\n', "\r\n"))
    }

    /// No positions, a payload list that came out empty (only the first position's, when one set serves
    /// every position), no host.
    pub fn attack_errors(position_count: i32, materialised: &[Vec<String>], per_position: bool, host: &str) -> Vec<String> {
        let mut errors = Vec::new();
        if position_count == 0 {
            errors.push("No payload positions defined.".to_string());
        }
        for (k, p) in materialised.iter().enumerate() {
            if p.is_empty() && (!per_position || k == 0) {
                errors.push(format!("Payload position {}: The payload list is empty.", k + 1));
            }
        }
        if host.is_empty() {
            errors.push("No target host is set.".to_string());
        }
        errors
    }

    pub fn lists_message(lists: &str, dir: &str) -> String {
        let custom = lists == "custom" && !dir.trim().is_empty();
        format!(
            "Predefined payload lists are loaded from {}.\nEach text file in a custom directory is offered as a list, one payload per line.",
            if custom { dir } else { "the built-in lists" }
        )
    }

    /// Which of `count` tabs a new tab copies its configuration from: none for "default".
    pub fn new_tab_source(start: &str, count: usize) -> Option<usize> {
        if count == 0 || start == "default" {
            return None;
        }
        Some(if start == "first" { 0 } else { count - 1 })
    }

    /// The entries of `m` under `prefix`, the prefix taken off.
    pub fn under(m: &BTreeMap<String, String>, prefix: &str) -> BTreeMap<String, String> {
        m.iter().filter_map(|(k, v)| k.strip_prefix(prefix).map(|rest| (rest.to_string(), v.clone()))).collect()
    }
}
