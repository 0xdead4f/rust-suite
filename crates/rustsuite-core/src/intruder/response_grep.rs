use super::result::{CellValue, ColumnClass};
use crate::core::{Bytes, HttpMessage, java_regex_syntax, regex_quote};
use fancy_regex::Regex;
use std::borrow::Cow;
use std::cell::LazyCell;
use std::collections::HashMap;

/// The grep-match list and how its expressions are compared.
#[derive(Debug, Clone, Default)]
pub struct Match {
    pub expressions: Vec<String>,
    pub regex: bool,
    pub case_sensitive: bool,
    pub exclude_headers: bool,
}

impl Match {
    pub fn simple(expressions: Vec<String>) -> Match {
        Match { expressions, regex: false, case_sensitive: false, exclude_headers: false }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Extract {
    pub name: String,
    pub start_after: String,
    pub end_at: String,
    pub regex: String,
    pub case_sensitive: bool,
    pub exclude_headers: bool,
    pub max_length: i32,
}

impl Extract {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        name: impl Into<String>,
        start_after: impl Into<String>,
        end_at: impl Into<String>,
        regex: impl Into<String>,
        case_sensitive: bool,
        exclude_headers: bool,
        max_length: i32,
    ) -> Extract {
        Extract { name: name.into(), start_after: start_after.into(), end_at: end_at.into(), regex: regex.into(), case_sensitive, exclude_headers, max_length }
    }

    /// The given name, else the expression that defines the rule.
    pub fn caption(&self) -> String {
        if !self.name.trim().is_empty() {
            return Bytes::trim(&self.name).to_string();
        }
        if !self.regex.is_empty() {
            return self.regex.clone();
        }
        self.start_after.clone()
    }

    fn uses_regex(&self) -> bool {
        !self.regex.is_empty()
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Payloads {
    pub enabled: bool,
    pub case_sensitive: bool,
    pub exclude_headers: bool,
    pub pre_encoded: bool,
}

impl Payloads {
    pub const OFF: Payloads = Payloads { enabled: false, case_sensitive: false, exclude_headers: false, pre_encoded: false };

    pub fn new(enabled: bool, case_sensitive: bool, exclude_headers: bool, pre_encoded: bool) -> Payloads {
        Payloads { enabled, case_sensitive, exclude_headers, pre_encoded }
    }
}

/// The response analysis an attack applies to every result, a column each.
pub struct ResponseGrep {
    match_: Match,
    extracts: Vec<Extract>,
    payloads: Payloads,
    /// `None`: an expression that did not compile, which never matches.
    match_patterns: Vec<Option<Regex>>,
    /// `None`: a delimiter rule, or a bad regex.
    extract_patterns: Vec<Option<Regex>>,
    originals: HashMap<String, String>,
}

pub const PAYLOAD_COLUMN: &str = "Payload grep";

impl ResponseGrep {
    pub fn new(match_: Option<Match>, extracts: Option<Vec<Extract>>, payloads: Option<Payloads>) -> ResponseGrep {
        let match_ = match_.unwrap_or_else(|| Match::simple(Vec::new()));
        let extracts = extracts.unwrap_or_default();
        let payloads = payloads.unwrap_or(Payloads::OFF);

        let match_patterns = match_.expressions.iter().map(|e| compile(&if match_.regex { e.clone() } else { regex_quote(e) }, match_.case_sensitive)).collect();
        let extract_patterns = extracts.iter().map(|x| if x.uses_regex() { compile(&x.regex, x.case_sensitive) } else { None }).collect();

        ResponseGrep { match_, extracts, payloads, match_patterns, extract_patterns, originals: HashMap::new() }
    }

    pub fn column_count(&self) -> usize {
        self.match_.expressions.len() + self.extracts.len() + usize::from(self.payloads.enabled)
    }

    /// Match expressions, extract rules, then payload grep.
    pub fn column_names(&self) -> Vec<String> {
        let mut out = self.match_.expressions.clone();
        out.extend(self.extracts.iter().map(Extract::caption));
        if self.payloads.enabled {
            out.push(PAYLOAD_COLUMN.to_string());
        }
        out
    }

    pub fn column_classes(&self) -> Vec<ColumnClass> {
        let mut out = Vec::with_capacity(self.column_count());
        out.extend(self.match_.expressions.iter().map(|_| ColumnClass::Boolean));
        out.extend(self.extracts.iter().map(|_| ColumnClass::String));
        if self.payloads.enabled {
            out.push(ColumnClass::Integer);
        }
        out
    }

    /// What the payloads were before encoding; one that is not named is taken to be unchanged.
    pub fn set_originals(&mut self, sent_to_original: HashMap<String, String>) {
        self.originals = sent_to_original;
    }

    /// `sent` holds the payloads placed in the request; `None` is a position left at its base value.
    pub fn evaluate(&self, resp: Option<&HttpMessage>, sent: Option<&[Option<String>]>) -> Vec<CellValue> {
        let mut out = Vec::with_capacity(self.column_count());
        // Built on first use, so an attack without grep columns, the default, builds neither.
        let whole = LazyCell::new(|| resp.map(|r| Bytes::str(r.raw())));
        let body = LazyCell::new(|| resp.map(|r| Bytes::str(r.body())));
        let text = |headers_too: bool| if headers_too { whole.as_deref() } else { body.as_deref() };

        for p in &self.match_patterns {
            let hit = match (text(!self.match_.exclude_headers), p) {
                (Some(t), Some(p)) => p.is_match(t).unwrap_or(false),
                _ => false,
            };
            out.push(CellValue::Bool(hit));
        }
        for (rule, regex) in self.extracts.iter().zip(&self.extract_patterns) {
            let v = text(!rule.exclude_headers).map(|t| extract(rule, regex.as_ref(), t)).unwrap_or_default();
            out.push(CellValue::Str(v));
        }
        if self.payloads.enabled {
            let n = text(!self.payloads.exclude_headers).map_or(0, |t| self.count_payloads(t, sent));
            out.push(CellValue::Int(n));
        }
        out
    }

    fn count_payloads(&self, text: &str, sent: Option<&[Option<String>]>) -> i32 {
        let Some(sent) = sent else { return 0 };
        let text = fold(text, self.payloads.case_sensitive);
        let mut total = 0;
        let mut seen: Vec<&str> = Vec::new();
        for p in sent.iter().flatten() {
            if p.is_empty() || seen.contains(&p.as_str()) {
                continue;
            }
            seen.push(p);
            let needle = if self.payloads.pre_encoded { self.originals.get(p).unwrap_or(p) } else { p };
            if !needle.is_empty() {
                total += text.matches(&*fold(needle, self.payloads.case_sensitive)).count() as i32;
            }
        }
        total
    }
}

/// `None` where it does not compile.
fn compile(regex: &str, case_sensitive: bool) -> Option<Regex> {
    let flags = if case_sensitive { "(?s)" } else { "(?s)(?i)" };
    Regex::new(&format!("{flags}{}", java_regex_syntax(regex))).ok()
}

/// `s` as it is compared. A response is text of one Latin-1 character a byte, whose lower case
/// takes as many bytes of UTF-8, so a place found in the folded text is the same place in `s`.
fn fold(s: &str, case_sensitive: bool) -> Cow<'_, str> {
    if case_sensitive { Cow::Borrowed(s) } else { Cow::Owned(s.to_lowercase()) }
}

fn extract(rule: &Extract, regex: Option<&Regex>, s: &str) -> String {
    let found = if rule.uses_regex() {
        let caps = regex.and_then(|re| re.captures(s).ok().flatten());
        caps.and_then(|c| c.get(1).or_else(|| c.get(0))).map(|m| m.as_str())
    } else {
        between(rule, s)
    };
    let max = if rule.max_length > 0 { rule.max_length as usize } else { usize::MAX };
    found.unwrap_or_default().chars().take(max).collect()
}

fn between<'a>(rule: &Extract, s: &'a str) -> Option<&'a str> {
    let text = fold(s, rule.case_sensitive);
    let start = fold(&rule.start_after, rule.case_sensitive);
    let from = text.find(&*start)? + start.len();
    let end = if rule.end_at.is_empty() { text[from..].find(['\r', '\n']) } else { text[from..].find(&*fold(&rule.end_at, rule.case_sensitive)) };
    Some(&s[from..end.map_or(s.len(), |n| from + n)])
}
