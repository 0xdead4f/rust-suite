//! The payload processing rules, the URL-encoding after them, and the add/edit rule window.

use super::payload_rules::PayloadRules;
use crate::core::{java_regex_cached, java_regex_hit};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RuleKind {
    Prefix,
    Suffix,
    MatchReplace,
    Substring,
    ReverseSubstring,
    Case,
    Encode,
    Decode,
    Hash,
    Raw,
    Skip,
    Base,
}

impl RuleKind {
    pub const VALUES: [RuleKind; 12] = [
        RuleKind::Prefix,
        RuleKind::Suffix,
        RuleKind::MatchReplace,
        RuleKind::Substring,
        RuleKind::ReverseSubstring,
        RuleKind::Case,
        RuleKind::Encode,
        RuleKind::Decode,
        RuleKind::Hash,
        RuleKind::Raw,
        RuleKind::Skip,
        RuleKind::Base,
    ];

    pub fn label(self) -> &'static str {
        match self {
            RuleKind::Prefix => "Add prefix",
            RuleKind::Suffix => "Add suffix",
            RuleKind::MatchReplace => "Match/replace",
            RuleKind::Substring => "Substring",
            RuleKind::ReverseSubstring => "Reverse substring",
            RuleKind::Case => "Modify case",
            RuleKind::Encode => "Encode",
            RuleKind::Decode => "Decode",
            RuleKind::Hash => "Hash",
            RuleKind::Raw => "Add raw payload",
            RuleKind::Skip => "Skip if matches regex",
            RuleKind::Base => "Replace placeholder with base value",
        }
    }
}

impl fmt::Display for RuleKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    pub enabled: bool,
    pub kind: RuleKind,
    /// Prefix, suffix, regex, placeholder, or the option chosen from the rule's list.
    pub a: String,
    /// Replacement.
    pub b: String,
    /// Substring start.
    pub from: i32,
    /// Substring length.
    pub length: i32,
}

impl Rule {
    pub fn new(kind: RuleKind) -> Rule {
        Rule { enabled: true, kind, a: String::new(), b: String::new(), from: 0, length: 0 }
    }

    pub fn describe(&self) -> String {
        let a = &self.a;
        match self.kind {
            RuleKind::Prefix => format!("Add prefix: {a}"),
            RuleKind::Suffix => format!("Add suffix: {a}"),
            RuleKind::MatchReplace => format!("Match [{a}] replace with [{}]", self.b),
            RuleKind::Substring => format!("Substring: from {}, length {}", self.from, self.length),
            RuleKind::ReverseSubstring => format!("Reverse substring: from {}, length {}", self.from, self.length),
            RuleKind::Case => format!("Modify case: {a}"),
            RuleKind::Encode | RuleKind::Decode | RuleKind::Raw => a.clone(),
            RuleKind::Hash => format!("Hash: {a}"),
            RuleKind::Skip => format!("Skip if matches: {a}"),
            RuleKind::Base => format!("Replace placeholder [{a}] with base value"),
        }
    }
}

/// An ordered list of rules, then the URL-encoding of the characters named. A rule that drops the
/// payload gives `None`, which takes it out of the attack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PayloadProcessor {
    pub rules: Vec<Rule>,
    pub encode_on: bool,
    pub url_chars: String,
}

impl Default for PayloadProcessor {
    fn default() -> Self {
        Self::new()
    }
}

impl PayloadProcessor {
    pub const COLUMNS: [&'static str; 2] = ["Enabled", "Rule"];
    pub const ENCODE_LABEL: &'static str = "URL-encode these characters:";
    pub const DEFAULT_URL_CHARS: &'static str = ".\\=<>?+&*;:\"{}|^`#";

    pub fn new() -> PayloadProcessor {
        PayloadProcessor { rules: Vec::new(), encode_on: true, url_chars: Self::DEFAULT_URL_CHARS.to_string() }
    }

    /// Every rule on, and at least one.
    pub fn all_enabled(&self) -> bool {
        !self.rules.is_empty() && self.rules.iter().all(|r| r.enabled)
    }

    pub fn toggle_all(&mut self) {
        if self.rules.is_empty() {
            return;
        }
        let on = !self.all_enabled();
        self.rules.iter_mut().for_each(|r| r.enabled = on);
    }

    pub fn remove(&mut self, selected: Option<usize>) {
        if let Some(i) = selected.filter(|&i| i < self.rules.len()) {
            self.rules.remove(i);
        }
    }

    /// Up (-1) or Down (1): the row the selection moves to.
    pub fn move_rule(&mut self, selected: Option<usize>, delta: i32) -> Option<usize> {
        let i = selected?;
        let to = i as i64 + i64::from(delta);
        if to < 0 || to >= self.rules.len() as i64 {
            return None;
        }
        let r = self.rules.remove(i);
        self.rules.insert(to as usize, r);
        Some(to as usize)
    }

    pub fn row(&self, r: usize) -> (bool, String) {
        let rule = &self.rules[r];
        (rule.enabled, rule.describe())
    }

    /// The payload after its rules but before the URL-encoding of the request.
    pub fn process_plain(&self, payload: &str, base: &str) -> Option<String> {
        let mut s = payload.to_string();
        for r in self.rules.iter().filter(|r| r.enabled) {
            s = Self::apply(r, &s, payload, base)?;
        }
        Some(s)
    }

    /// Whether a rule that is on works from the position's own value, so each position needs its own
    /// payloads.
    pub fn uses_base(&self) -> bool {
        self.rules.iter().any(|r| r.enabled && r.kind == RuleKind::Base)
    }

    /// `raw` is the payload as it was before any rule, `base` the value the position holds in the request.
    pub fn apply(r: &Rule, s: &str, raw: &str, base: &str) -> Option<String> {
        Some(match r.kind {
            RuleKind::Prefix => format!("{}{s}", r.a),
            RuleKind::Suffix => format!("{s}{}", r.a),
            RuleKind::MatchReplace => PayloadRules::match_replace(s, &r.a, &r.b),
            RuleKind::Substring => PayloadRules::substring(s, r.from, r.length),
            RuleKind::ReverseSubstring => PayloadRules::reverse_substring(s, r.from, r.length),
            RuleKind::Case => PayloadRules::modify_case(s, &r.a),
            RuleKind::Encode => PayloadRules::encode(s, &r.a),
            RuleKind::Decode => PayloadRules::decode(s, &r.a),
            RuleKind::Hash => PayloadRules::hash(s, &r.a),
            RuleKind::Raw => {
                if r.a.starts_with("Prepend") {
                    format!("{raw}{s}")
                } else {
                    format!("{s}{raw}")
                }
            }
            RuleKind::Skip => {
                if Self::skips(s, Some(&r.a)) {
                    return None;
                }
                s.to_string()
            }
            RuleKind::Base => {
                if r.a.is_empty() {
                    s.to_string()
                } else {
                    s.replace(&r.a, base)
                }
            }
        })
    }

    pub fn url_encode(s: &str, chars: &str) -> String {
        let mut out = String::with_capacity(s.len());
        for c in s.chars() {
            if chars.contains(c) {
                out.push_str(&format!("%{:02X}", u32::from(c) & 0xFF));
            } else {
                out.push(c);
            }
        }
        out
    }

    pub fn skips(payload: &str, regex: Option<&str>) -> bool {
        let Some(regex) = regex.filter(|r| !r.is_empty()) else { return false };
        java_regex_cached(regex, false, false).is_some_and(|re| java_regex_hit(&re, payload))
    }

    /// 1 lower, 2 upper, 3 Propername, 4 ProperName, anything else left as is.
    pub fn apply_case(s: &str, mode: i32) -> String {
        match mode {
            1 => s.to_lowercase(),
            2 => s.to_uppercase(),
            3 => proper_name(s),
            4 => proper_case(s),
            _ => s.to_string(),
        }
    }
}

/// The one-char mapping, else the char itself.
fn upper_char(c: char) -> char {
    let mut m = c.to_uppercase();
    if m.len() == 1 { m.next().unwrap_or(c) } else { c }
}

fn lower_char(c: char) -> char {
    let mut m = c.to_lowercase();
    if m.len() == 1 { m.next().unwrap_or(c) } else { c }
}

/// A char outside the BMP is two surrogates, neither a letter.
fn is_letter(c: char) -> bool {
    u32::from(c) <= 0xFFFF && c.is_alphabetic()
}

/// First letter only.
fn proper_name(s: &str) -> String {
    let mut chars = s.chars();
    let Some(first) = chars.next() else { return String::new() };
    let first = if u32::from(first) <= 0xFFFF { upper_char(first) } else { first };
    let mut out = String::with_capacity(s.len());
    out.push(first);
    out.push_str(&chars.as_str().to_lowercase());
    out
}

/// Each word.
fn proper_case(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut start_of_word = true;
    for c in s.chars() {
        if is_letter(c) {
            out.push(if start_of_word { upper_char(c) } else { lower_char(c) });
            start_of_word = false;
        } else {
            out.push(c);
            start_of_word = true;
        }
    }
    out
}

/// The add/edit rule window's fields. Every type has fields of its own, so nothing typed for one
/// shows up in another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleDialog {
    /// `None` while "Select rule type" shows.
    pub kind: Option<RuleKind>,
    pub prefix: String,
    pub suffix: String,
    pub match_regex: String,
    pub replace: String,
    pub from: String,
    pub length: String,
    pub rfrom: String,
    pub rlength: String,
    pub skip: String,
    pub base_placeholder: String,
    /// Index into [`PayloadRules::CASES`].
    pub case: usize,
    /// Index into [`PayloadRules::ENCODINGS`].
    pub encoding: usize,
    /// Index into [`PayloadRules::DECODINGS`].
    pub decoding: usize,
    /// Index into [`PayloadRules::hashes`].
    pub hash: usize,
    /// Index into [`PayloadRules::RAW`].
    pub raw: usize,
    enabled: bool,
}

impl RuleDialog {
    pub const PICK: &'static str = "Select rule type";
    pub const GUIDANCE: &'static str = "Enter the details of the payload processing rule.";

    pub fn title(existing: Option<&Rule>) -> &'static str {
        if existing.is_none() { "Add payload processing rule" } else { "Edit payload processing rule" }
    }

    /// A list value that is not on offer leaves that list on its first entry.
    pub fn new(existing: Option<&Rule>) -> RuleDialog {
        let mut d = RuleDialog {
            kind: None,
            prefix: String::new(),
            suffix: String::new(),
            match_regex: String::new(),
            replace: String::new(),
            from: "0".into(),
            length: "0".into(),
            rfrom: "0".into(),
            rlength: "0".into(),
            skip: String::new(),
            base_placeholder: "{base}".into(),
            case: 0,
            encoding: 0,
            decoding: 0,
            hash: 0,
            raw: 0,
            enabled: true,
        };
        let Some(e) = existing else { return d };
        d.kind = Some(e.kind);
        d.enabled = e.enabled;
        let pick = |list: &[&str], v: &str, cur: usize| list.iter().position(|x| *x == v).unwrap_or(cur);
        match e.kind {
            RuleKind::Prefix => d.prefix = e.a.clone(),
            RuleKind::Suffix => d.suffix = e.a.clone(),
            RuleKind::MatchReplace => {
                d.match_regex = e.a.clone();
                d.replace = e.b.clone();
            }
            RuleKind::Substring => {
                d.from = e.from.to_string();
                d.length = e.length.to_string();
            }
            RuleKind::ReverseSubstring => {
                d.rfrom = e.from.to_string();
                d.rlength = e.length.to_string();
            }
            RuleKind::Case => d.case = pick(&PayloadRules::CASES, &e.a, 0),
            RuleKind::Encode => d.encoding = pick(&PayloadRules::ENCODINGS, &e.a, 0),
            RuleKind::Decode => d.decoding = pick(&PayloadRules::DECODINGS, &e.a, 0),
            RuleKind::Hash => {
                let hashes = PayloadRules::hashes();
                d.hash = hashes.iter().position(|h| *h == e.a).unwrap_or(0);
            }
            RuleKind::Raw => d.raw = pick(&PayloadRules::RAW, &e.a, 0),
            RuleKind::Skip => d.skip = e.a.clone(),
            RuleKind::Base => d.base_placeholder = e.a.clone(),
        }
        d
    }

    pub fn accept(&self) -> Option<Rule> {
        let mut r = Rule::new(self.kind?);
        r.enabled = self.enabled;
        match r.kind {
            RuleKind::Prefix => r.a = self.prefix.clone(),
            RuleKind::Suffix => r.a = self.suffix.clone(),
            RuleKind::MatchReplace => {
                r.a = self.match_regex.clone();
                r.b = self.replace.clone();
            }
            RuleKind::Substring => {
                r.from = number(&self.from);
                r.length = number(&self.length);
            }
            RuleKind::ReverseSubstring => {
                r.from = number(&self.rfrom);
                r.length = number(&self.rlength);
            }
            RuleKind::Case => r.a = PayloadRules::CASES[self.case].to_string(),
            RuleKind::Encode => r.a = PayloadRules::ENCODINGS[self.encoding].to_string(),
            RuleKind::Decode => r.a = PayloadRules::DECODINGS[self.decoding].to_string(),
            RuleKind::Hash => r.a = PayloadRules::hashes()[self.hash].clone(),
            RuleKind::Raw => r.a = PayloadRules::RAW[self.raw].to_string(),
            RuleKind::Skip => r.a = self.skip.clone(),
            RuleKind::Base => r.a = self.base_placeholder.clone(),
        }
        Some(r)
    }
}

/// At least 0, and 0 where it does not parse.
fn number(text: &str) -> i32 {
    text.trim().parse::<i32>().map_or(0, |n| n.max(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dialog_round_trips_a_rule() {
        let mut r = Rule::new(RuleKind::MatchReplace);
        r.a = "\\{x\\}".into();
        r.b = "y".into();
        r.enabled = false;
        assert_eq!(RuleDialog::new(Some(&r)).accept(), Some(r));
        let mut d = RuleDialog::new(None);
        assert_eq!(d.accept(), None);
        d.kind = Some(RuleKind::Substring);
        d.from = " 2 ".into();
        d.length = "-4".into();
        let s = d.accept().unwrap();
        assert_eq!((s.from, s.length, s.enabled), (2, 0, true));
    }

    #[test]
    fn chain_drops_and_toggles() {
        let mut p = PayloadProcessor::new();
        let mut skip = Rule::new(RuleKind::Skip);
        skip.a = "^x".into();
        p.rules.push(skip);
        assert_eq!(p.process_plain("xa", ""), None);
        assert_eq!(p.process_plain("a<b", ""), Some("a<b".into()));
        p.toggle_all();
        assert!(!p.rules[0].enabled);
        assert_eq!(p.process_plain("xa", ""), Some("xa".into()));
        assert_eq!(p.move_rule(Some(0), 1), None);
        assert_eq!(PayloadProcessor::apply_case("élan vital", 4), "Élan Vital");
    }
}
