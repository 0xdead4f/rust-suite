//! What a history table's right-click menu offers for the selected entries, and what its items do without a window.

use std::path::Path;
use std::sync::{Arc, LazyLock};

use regex::Regex;

use crate::core::{Bytes, LogEntry, Settings, SuiteContext};
use crate::ui::{Hotkeys, MessageActions, truncate};

/// First among the "Send to" items, in this order.
const REFERENCE_SENDS: [&str; 2] = ["intruder", "repeater"];

/// Background and name; the first row clears the highlight.
pub const HIGHLIGHTS: [(Option<&str>, &str); 10] = [
    (None, "none"),
    (Some("#ff6b6b"), "red"),
    (Some("#ffa94d"), "orange"),
    (Some("#ffe066"), "yellow"),
    (Some("#8ce99a"), "green"),
    (Some("#66d9e8"), "cyan"),
    (Some("#74c0fc"), "blue"),
    (Some("#faa2c1"), "pink"),
    (Some("#e599f7"), "magenta"),
    (Some("#ced4da"), "grey"),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HistoryMenuAction {
    RemoveFromScope,
    AddToScope,
    SendTo {
        tool: String,
    },
    OpenResponseInBrowser,
    /// For "In original session" and "In current browser session" alike.
    OpenInBrowser,
    NewHistoryWindow,
    AddNotes,
    /// The colour's name, "none" for none.
    Highlight(&'static str),
    Delete,
    ClearHistory,
    CopyUrls,
    CopyCurl,
    CopyLinks,
    SaveItem,
    AddToSiteMap,
    Documentation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Swatch {
    Dashed,
    Colour(&'static str),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryMenuItem {
    pub label: String,
    /// The key shown at the item's right, such as `Ctrl+R`.
    pub accel: Option<String>,
    pub action: HistoryMenuAction,
    /// Highlight rows only.
    pub swatch: Option<Swatch>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HistoryMenuEntry {
    /// The first entry's URL, cut to 60 characters; it cannot be chosen.
    Heading(String),
    Separator,
    Item(HistoryMenuItem),
    Submenu {
        label: String,
        entries: Vec<HistoryMenuEntry>,
    },
}

pub struct HistoryContextMenu;

impl HistoryContextMenu {
    /// `sel` is in table order; nothing selected gives no rows. `with_model` adds the history window items,
    /// `with_remover` the delete item.
    pub fn entries(ctx: &SuiteContext, sel: &[Arc<LogEntry>], with_model: bool, with_remover: bool) -> Vec<HistoryMenuEntry> {
        use HistoryMenuAction as A;
        use HistoryMenuEntry::{Heading, Separator, Submenu};
        let Some(first) = sel.first() else { return Vec::new() };
        let single = sel.len() == 1;
        let settings = Some(&**ctx.settings());
        let item = |label: &str, hotkey: Option<&str>, action: A| {
            HistoryMenuEntry::Item(HistoryMenuItem { label: label.to_string(), accel: Self::accelerator(settings, label, hotkey), action, swatch: None })
        };

        let sinks = ctx.sink_names();
        let mut m = vec![Heading(truncate(&first.url(), 60)), Separator];
        for tool in MessageActions::EXCHANGE.into_iter().filter(|t| sinks.iter().any(|s| s == t)) {
            m.push(item(&MessageActions::send_label(tool), None, A::SendTo { tool: tool.into() }));
        }
        if m.len() > 2 {
            m.push(Separator);
        }
        if single && ctx.scope().is_entry_in_scope(first) {
            m.push(item("Remove from scope", None, A::RemoveFromScope));
        } else {
            m.push(item(if single { "Add to scope" } else { "Add selection to scope" }, None, A::AddToScope));
        }
        m.push(Separator);

        let mut ordered: Vec<String> = REFERENCE_SENDS.iter().filter(|t| sinks.iter().any(|s| s == *t)).map(|t| t.to_string()).collect();
        let reference = ordered.len();
        for t in &sinks {
            if !MessageActions::EXCHANGE.contains(&t.as_str()) && !ordered.contains(t) {
                ordered.push(t.clone());
            }
        }
        let browser_rows = |m: &mut Vec<HistoryMenuEntry>| {
            if first.response().is_some() {
                m.push(item("Open response in browser", None, A::OpenResponseInBrowser));
            }
            let rows = vec![item("In original session", None, A::OpenInBrowser), item("In current browser session", None, A::OpenInBrowser)];
            m.push(Submenu { label: "Request in browser".into(), entries: rows });
        };
        for (n, tool) in ordered.iter().enumerate() {
            if n == reference {
                browser_rows(&mut m);
            }
            let label = MessageActions::send_label(tool);
            let hk = match tool.as_str() {
                "intruder" => Some("Ctrl+I"),
                "repeater" => Some("Ctrl+R"),
                _ => None,
            };
            m.push(item(&label, hk, A::SendTo { tool: tool.clone() }));
        }
        if ordered.len() == reference {
            browser_rows(&mut m);
        }
        m.push(Separator);
        if with_model {
            m.push(item("Show new history window", None, A::NewHistoryWindow));
            m.push(Separator);
        }

        m.push(item("Add notes", None, A::AddNotes));
        let host = first.service().host().to_string();
        let highlights = HIGHLIGHTS
            .iter()
            .map(|&(colour, name)| {
                HistoryMenuEntry::Item(HistoryMenuItem {
                    label: host.clone(),
                    accel: None,
                    action: A::Highlight(name),
                    swatch: Some(colour.map_or(Swatch::Dashed, Swatch::Colour)),
                })
            })
            .collect();
        m.push(Submenu { label: "Highlight".into(), entries: highlights });

        if with_remover {
            m.push(item(if single { "Delete item" } else { "Delete selected items" }, None, A::Delete));
        }
        if with_model {
            m.push(item("Clear history", None, A::ClearHistory));
        }
        m.push(item(if single { "Copy URL" } else { "Copy selected URLs" }, None, A::CopyUrls));
        m.push(item("Copy as curl command (bash)", None, A::CopyCurl));
        if first.response().is_some() {
            m.push(item("Copy links in response", None, A::CopyLinks));
        }
        m.push(item("Save item", None, A::SaveItem));
        m.push(item("Add to site map", None, A::AddToSiteMap));
        m.push(Separator);
        m.push(item("Proxy history documentation", None, A::Documentation));
        m
    }

    /// The key bound to the action `label`; with none, `default` unless another action has that key.
    pub fn accelerator(settings: Option<&Settings>, label: &str, default: Option<&str>) -> Option<String> {
        let bound = Hotkeys::binding_of(settings, label);
        let text = match default {
            Some(d) if bound.is_empty() && Hotkeys::bound(settings, d).is_none() => d.to_string(),
            _ => bound,
        };
        Hotkeys::key_stroke(&text).map(|_| text)
    }

    pub fn remove_from_scope(ctx: &SuiteContext, first: &LogEntry) {
        ctx.scope().remove_url(first.service(), Some(&path_of(first)), false);
        ctx.scope_changed();
    }

    pub fn add_to_scope(ctx: &SuiteContext, sel: &[Arc<LogEntry>]) {
        for e in sel {
            ctx.scope().include_url(e.service(), Some(&path_of(e)), false);
        }
        ctx.scope_changed();
    }

    pub fn set_notes(ctx: &SuiteContext, e: &Arc<LogEntry>, text: &str) {
        e.set_notes(text);
        ctx.store().updated(e);
    }

    /// "none" clears it.
    pub fn highlight(ctx: &SuiteContext, sel: &[Arc<LogEntry>], name: &str) {
        for e in sel {
            e.set_highlight(if name == "none" { "" } else { name });
            ctx.store().updated(e);
        }
    }

    pub fn add_to_site_map(ctx: &SuiteContext, sel: &[Arc<LogEntry>]) {
        for e in sel {
            // One deleted from the site map comes back.
            if e.off_site_map() {
                e.set_off_site_map(false);
                ctx.store().updated(e);
            }
            ctx.site_map_changed(e);
        }
    }

    /// One to a line, trimmed.
    pub fn urls(sel: &[Arc<LogEntry>]) -> String {
        let all: String = sel.iter().map(|e| e.url() + "\n").collect();
        Bytes::trim(&all).to_string()
    }

    /// Empty for an entry with no request.
    pub fn curl(e: &LogEntry) -> String {
        e.request().map(|r| MessageActions::curl(Some(e.service()), &r)).unwrap_or_default()
    }

    /// Each `href`, `src` and `action` value of the response body, first seen first, once each.
    pub fn links(e: &LogEntry) -> String {
        static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)(?:href|src|action)[ \t\n\x0B\x0C\r]*=[ \t\n\x0B\x0C\r]*["']([^"'#]+)"#).expect("valid pattern"));
        let Some(resp) = e.response() else { return String::new() };
        let body = Bytes::str(resp.body());
        let mut out: Vec<&str> = Vec::new();
        for c in LINK.captures_iter(&body) {
            let link = c.get(1).map_or("", |m| m.as_str());
            if !out.contains(&link) {
                out.push(link);
            }
        }
        out.join("\n")
    }

    /// Request, blank line, response; whichever are there.
    pub fn item_bytes(e: &LogEntry) -> Vec<u8> {
        let mut out = e.request().map(|r| r.raw().to_vec()).unwrap_or_default();
        out.extend_from_slice(b"\n\n");
        if let Some(r) = e.response() {
            out.extend_from_slice(r.raw());
        }
        out
    }

    /// The error names the path and the system's reason.
    pub fn save_item(e: &LogEntry, path: &Path) -> Result<(), String> {
        std::fs::write(path, Self::item_bytes(e)).map_err(|err| {
            let s = err.to_string();
            let reason = s.find(" (os error").map_or(s.as_str(), |i| &s[..i]);
            format!("{} ({reason})", path.display())
        })
    }
}

/// "/" when the entry has no request.
fn path_of(e: &LogEntry) -> String {
    e.request().map_or_else(|| "/".to_string(), |r| r.path())
}
