//! The scope tables: what they show of each rule, and what the prefix dialog and the advanced
//! entry make of what was typed.

use crate::core::scope::split_prefix;
use crate::core::{Bytes, Scope, ScopeRule, regex_quote};

pub const SCOPE_PREFIX_COLUMNS: [&str; 3] = ["Enabled", "Prefix", "Include subdomains"];
pub const SCOPE_ADVANCED_COLUMNS: [&str; 5] = ["Enabled", "Protocol", "Host / IP range", "Port", "File"];
pub const SCOPE_PROTOCOLS: [&str; 3] = ["any", "http", "https"];
pub const SCOPE_PREFIX_WIDTHS: [f32; 3] = [60.0, 358.0, 120.0];
pub const SCOPE_ADVANCED_WIDTHS: [f32; 5] = [60.0, 80.0, 190.0, 60.0, 150.0];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScopeCell {
    Tick(bool),
    Text(String),
}

/// A prefix table shows the rule in a line and its subdomains tick; an advanced table shows the
/// four patterns readably, or a prefix rule as its prefix in the host column.
pub fn scope_cell(rule: &ScopeRule, advanced: bool, c: usize) -> ScopeCell {
    if c == 0 {
        return ScopeCell::Tick(rule.enabled);
    }
    if !advanced {
        return match c {
            1 => ScopeCell::Text(rule.describe()),
            _ => ScopeCell::Tick(rule.is_prefix() && rule.subdomains),
        };
    }
    let prefix = rule.prefix.as_deref();
    ScopeCell::Text(match (c, prefix) {
        (1, Some(_)) | (3, Some(_)) | (4.., Some(_)) => String::new(),
        (1, None) => rule.protocol.clone(),
        (2, Some(p)) => format!("{p}{}", if rule.subdomains { " (and subdomains)" } else { "" }),
        (2, None) => Scope::display(rule.host.as_str()),
        (3, None) => Scope::display(rule.port.as_str()),
        _ => Scope::display(rule.file.as_str()),
    })
}

pub fn scope_cell_editable(rule: &ScopeRule, advanced: bool, c: usize) -> bool {
    c == 0 || (!advanced && c == 2 && rule.is_prefix())
}

pub fn prefix_dialog_title(include: bool, editing: bool) -> String {
    format!("{} prefix for {} URLs", if editing { "Edit" } else { "Add" }, if include { "in-scope" } else { "out-of-scope" })
}

pub const PREFIX_NOT_A_URL: &str = "Enter a URL prefix such as https://example.com/app.";

/// `None` when the text is not a URL and the dialog stays open.
pub fn prefix_dialog_ok(editing: Option<&ScopeRule>, prefix: &str, subdomains: bool) -> Option<ScopeRule> {
    let p = Scope::normalise_prefix(prefix)?;
    let mut r = editing.cloned().unwrap_or_default();
    r.prefix = Some(p);
    r.subdomains = subdomains;
    r.enabled = editing.is_none_or(|e| e.enabled);
    Some(r)
}

/// A prefix already listed is enabled instead. False when the text is not a URL.
pub fn add_url(rules: &mut Vec<ScopeRule>, text: &str) -> bool {
    let Some(p) = Scope::normalise_prefix(text) else { return false };
    if let Some(r) = rules.iter_mut().find(|r| r.prefix.as_deref() == Some(p.as_str())) {
        r.enabled = true;
        return true;
    }
    rules.extend(ScopeRule::prefix(&p, false));
    true
}

/// On edit, a field left at the readable form of its stored pattern keeps the pattern verbatim.
pub fn kept_or_typed(typed: &str, stored: &str, editing: bool) -> String {
    if editing && typed == Scope::display(stored) { stored.to_string() } else { typed.to_string() }
}

/// A rule written as regexes is no longer a prefix rule.
pub fn commit_rule(editing: Option<&ScopeRule>, protocol: &str, host: &str, port: &str, file: &str) -> ScopeRule {
    let is_edit = editing.is_some();
    let mut r = editing.cloned().unwrap_or_default();
    r.protocol = protocol.to_string();
    r.host = kept_or_typed(Bytes::trim(host), &r.host, is_edit);
    r.port = kept_or_typed(Bytes::trim(port), &r.port, is_edit);
    r.file = kept_or_typed(Bytes::trim(file), &r.file, is_edit);
    r.prefix = None;
    r.subdomains = false;
    if !is_edit {
        r.enabled = true;
    }
    r
}

/// Each `None` leaves that control of the advanced entry as it was.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SeedFields {
    pub protocol: Option<String>,
    pub host: Option<String>,
    pub port: Option<String>,
    pub file: Option<String>,
}

fn listed(protocol: &str) -> Option<String> {
    SCOPE_PROTOCOLS.contains(&protocol).then(|| protocol.to_string())
}

/// A prefix rule becomes the equivalent regexes, so editing it turns it into an advanced rule.
pub fn seed_fields(rule: &ScopeRule) -> SeedFields {
    let Some(prefix) = rule.prefix.as_deref() else {
        return SeedFields {
            protocol: listed(&rule.protocol),
            host: Some(Scope::display(rule.host.as_str())),
            port: Some(Scope::display(rule.port.as_str())),
            file: Some(Scope::display(rule.file.as_str())),
        };
    };
    let has_scheme = prefix.contains("://");
    let p = if has_scheme { prefix.to_string() } else { format!("https://{prefix}") };
    let Some((scheme, host, port, path)) = split_prefix(&p) else { return SeedFields::default() };
    let q = regex_quote(&host);
    SeedFields {
        protocol: listed(if has_scheme { &scheme } else { "any" }),
        host: Some(if rule.subdomains { format!("(^|\\.){q}$") } else { format!("^{q}$") }),
        port: Some(port.map_or(String::new(), |port| format!("^{port}$"))),
        file: Some(if path.is_empty() { String::new() } else { format!("^{}", regex_quote(path)) }),
    }
}

pub const SCOPE_EDIT_REGEX: &str = "This rule matches by regex. Select \"Use advanced scope control\" to edit it.";
pub const SCOPE_NO_URL_ON_CLIPBOARD: &str = "The clipboard does not contain a URL.";
pub const SCOPE_NO_URLS_IN_FILE: &str = "No URLs were found in the file.";
