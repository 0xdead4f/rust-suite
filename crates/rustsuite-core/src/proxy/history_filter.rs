//! The display filter of a history or site-map table.

use std::sync::Arc;

use fancy_regex::Regex;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use crate::core::{Bytes, HttpMessage, JavaPattern, LogEntry, Scope};

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct HistoryFilter {
    pub in_scope_only: bool,
    pub hide_without_responses: bool,
    pub hide_not_found: bool,
    pub parameterised_only: bool,
    pub show_html: bool,
    pub show_script: bool,
    pub show_xml: bool,
    pub show_json: bool,
    pub show_css: bool,
    pub show_images: bool,
    pub show_other_text: bool,
    pub show_other_binary: bool,
    pub show2xx: bool,
    pub show3xx: bool,
    pub show4xx: bool,
    pub show5xx: bool,
    pub ext_show_only_on: bool,
    pub ext_hide_on: bool,
    /// Comma-separated.
    pub ext_show_only: String,
    pub ext_hide: String,
    pub notes_only: bool,
    pub highlighted_only: bool,
    pub hide_empty_folders: bool,

    /// Matches the URL only.
    pub url_search: String,

    /// Searches the full text of the request and the response.
    pub search_term: String,
    pub search_regex: bool,
    pub search_case_sensitive: bool,
    pub search_negative: bool,

    #[serde(skip)]
    pub scope: Option<Arc<Scope>>,

    /// Rebuilt when the term or its case flag changes.
    #[serde(skip)]
    compiled: PatternCache,
}

/// A clone starts empty.
#[derive(Default)]
struct PatternCache(Mutex<Option<Compiled>>);

/// `re` is `None` when the term does not compile.
struct Compiled {
    term: String,
    case_sensitive: bool,
    re: Option<Arc<Regex>>,
    /// ISO-8859-1, lower-cased unless case counts; `None` with a character past U+00FF, which no message holds.
    needle: Option<Arc<[u8]>>,
}

impl Clone for PatternCache {
    fn clone(&self) -> Self {
        PatternCache::default()
    }
}

impl Default for HistoryFilter {
    fn default() -> Self {
        HistoryFilter {
            in_scope_only: false,
            hide_without_responses: false,
            hide_not_found: false,
            parameterised_only: false,
            show_html: true,
            show_script: true,
            show_xml: true,
            show_json: true,
            show_css: true,
            show_images: true,
            show_other_text: true,
            show_other_binary: true,
            show2xx: true,
            show3xx: true,
            show4xx: true,
            show5xx: true,
            ext_show_only_on: false,
            ext_hide_on: false,
            ext_show_only: "asp,aspx,jsp,php".to_string(),
            ext_hide: "js,gif,jpg,png,ico,css,woff,woff2,ttf,svg".to_string(),
            notes_only: false,
            highlighted_only: false,
            hide_empty_folders: false,
            url_search: String::new(),
            search_term: String::new(),
            search_regex: false,
            search_case_sensitive: false,
            search_negative: false,
            scope: None,
            compiled: PatternCache::default(),
        }
    }
}

impl HistoryFilter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn site_map_defaults() -> Self {
        HistoryFilter { hide_not_found: true, show_css: false, show_images: false, show_other_binary: false, show4xx: false, hide_empty_folders: true, ..Self::default() }
    }

    pub fn proxy_defaults() -> Self {
        HistoryFilter { show_css: false, show_images: false, ext_hide_on: true, ..Self::default() }
    }

    pub fn test(&self, e: &LogEntry) -> bool {
        // First, as it rejects the most rows for the least work.
        if !self.url_search.trim().is_empty() && !e.url().to_lowercase().contains(&self.url_search.to_lowercase()) {
            return false;
        }

        if self.in_scope_only && !self.scope.as_ref().is_some_and(|s| s.is_entry_in_scope(e)) {
            return false;
        }
        if self.hide_without_responses && !e.has_response() {
            return false;
        }
        if self.hide_not_found && e.status() == 404 {
            return false;
        }
        if self.parameterised_only && !e.has_parameters() {
            return false;
        }
        if self.notes_only && e.notes().trim().is_empty() {
            return false;
        }
        if self.highlighted_only && e.highlight().trim().is_empty() {
            return false;
        }

        let sc = e.status();
        let band_hidden = match sc {
            200..=299 => !self.show2xx,
            300..=399 => !self.show3xx,
            400..=499 => !self.show4xx,
            500..=599 => !self.show5xx,
            _ => false,
        };
        if band_hidden {
            return false;
        }

        if e.has_response() {
            let shown = match e.mime_type().as_str() {
                "HTML" => self.show_html,
                "script" => self.show_script,
                "XML" => self.show_xml,
                "JSON" => self.show_json,
                "CSS" => self.show_css,
                "images" => self.show_images,
                "other text" => self.show_other_text,
                "other binary" => self.show_other_binary,
                _ => true,
            };
            if !shown {
                return false;
            }
        }

        let ext = e.file_extension();
        if self.ext_show_only_on && !self.ext_show_only.trim().is_empty() && !ext_list_contains(&self.ext_show_only, &ext) {
            return false;
        }
        if self.ext_hide_on && !self.ext_hide.trim().is_empty() && ext_list_contains(&self.ext_hide, &ext) {
            return false;
        }

        // Last, as the most expensive.
        if !self.search_term.trim().is_empty() && self.full_text_match(e) == self.search_negative {
            return false;
        }
        true
    }

    /// Over the request, a line break and the response, read as ISO-8859-1.
    fn full_text_match(&self, e: &LogEntry) -> bool {
        let (request, response) = (e.request(), e.response());
        let mut hay = [request.as_deref().map_or(&[][..], HttpMessage::raw), b"\n", response.as_deref().map_or(&[][..], HttpMessage::raw)].concat();
        let (re, needle) = self.compiled();
        if self.search_regex {
            // An invalid regex, or one that gives up, is a miss.
            return re.is_some_and(|p| p.is_match(&Bytes::str(&hay)).unwrap_or(false));
        }
        let Some(needle) = needle else { return false };
        if !self.search_case_sensitive {
            hay.iter_mut().for_each(|b| *b = latin1_lowercase(*b));
        }
        Bytes::index_of(&hay, &needle).is_some()
    }

    fn compiled(&self) -> (Option<Arc<Regex>>, Option<Arc<[u8]>>) {
        let mut cache = self.compiled.0.lock();
        if let Some(c) = &*cache
            && c.term == self.search_term
            && c.case_sensitive == self.search_case_sensitive
        {
            return (c.re.clone(), c.needle.clone());
        }
        let flags = if self.search_case_sensitive { 0 } else { JavaPattern::CASE_INSENSITIVE };
        let re = JavaPattern::compile(&self.search_term, flags).map(Arc::new);
        let term = if self.search_case_sensitive { self.search_term.clone() } else { self.search_term.to_lowercase() };
        let needle = term.chars().map(|c| u8::try_from(c).ok()).collect::<Option<Arc<[u8]>>>();
        let c = cache.insert(Compiled { term: self.search_term.clone(), case_sensitive: self.search_case_sensitive, re, needle });
        (c.re.clone(), c.needle.clone())
    }

    pub fn is_everything(&self) -> bool {
        !self.in_scope_only
            && !self.hide_without_responses
            && !self.hide_not_found
            && !self.parameterised_only
            && !self.notes_only
            && !self.highlighted_only
            && self.all_mime_shown()
            && self.all_status_shown()
            && !(self.ext_show_only_on && !self.ext_show_only.trim().is_empty())
            && !(self.ext_hide_on && !self.ext_hide.trim().is_empty())
            && self.search_term.trim().is_empty()
    }

    /// Such as "Hiding out of scope and not found items; hiding CSS, image and general binary content".
    pub fn summary(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        let listed = |flags: &[(bool, &'static str)]| -> Vec<&'static str> { flags.iter().filter(|(on, _)| *on).map(|(_, w)| *w).collect() };

        let items = listed(&[
            (self.in_scope_only, "out of scope"),
            (self.hide_not_found, "not found"),
            (self.hide_without_responses, "unanswered"),
            (self.parameterised_only, "unparameterised"),
        ]);
        if !items.is_empty() {
            parts.push(format!("hiding {} items", join(&items)));
        }

        let content = listed(&[
            (!self.show_html, "HTML"),
            (!self.show_script, "script"),
            (!self.show_xml, "XML"),
            (!self.show_json, "JSON"),
            (!self.show_css, "CSS"),
            (!self.show_images, "image"),
            (!self.show_other_text, "other text"),
            (!self.show_other_binary, "general binary"),
        ]);
        if content.len() == 8 {
            parts.push("hiding all content types".to_string());
        } else if !content.is_empty() {
            parts.push(format!("hiding {} content", join(&content)));
        }

        let codes = listed(&[(!self.show2xx, "2xx"), (!self.show3xx, "3xx"), (!self.show4xx, "4xx"), (!self.show5xx, "5xx")]);
        if !codes.is_empty() {
            parts.push(format!("hiding {} responses", join(&codes)));
        }

        if self.ext_show_only_on && !self.ext_show_only.trim().is_empty() {
            parts.push(format!("showing only {} extensions", self.ext_show_only.replace(',', ", ")));
        }
        if self.ext_hide_on && !self.ext_hide.trim().is_empty() {
            parts.push("hiding specific extensions".to_string());
        }
        if self.notes_only {
            parts.push("showing only items with notes".to_string());
        }
        if self.highlighted_only {
            parts.push("showing only highlighted items".to_string());
        }
        if !self.search_term.trim().is_empty() {
            let lead = if self.search_negative { "hiding items matching" } else { "showing only items matching" };
            parts.push(format!("{lead} \"{}\"", self.search_term));
        }
        if self.hide_empty_folders {
            parts.push("hiding empty folders".to_string());
        }

        if parts.is_empty() {
            return "Showing all items".to_string();
        }
        // Every part starts with a lower-case ASCII word.
        let s = parts.join("; ");
        format!("{}{}", s[..1].to_uppercase(), &s[1..])
    }

    fn all_mime_shown(&self) -> bool {
        self.show_html && self.show_script && self.show_xml && self.show_json && self.show_css && self.show_images && self.show_other_text && self.show_other_binary
    }

    fn all_status_shown(&self) -> bool {
        self.show2xx && self.show3xx && self.show4xx && self.show5xx
    }

    /// Keeps the extension lists, the search options and the URL search.
    pub fn show_all(&mut self) {
        self.in_scope_only = false;
        self.hide_without_responses = false;
        self.hide_not_found = false;
        self.parameterised_only = false;
        self.notes_only = false;
        self.highlighted_only = false;
        self.show_html = true;
        self.show_script = true;
        self.show_xml = true;
        self.show_json = true;
        self.show_css = true;
        self.show_images = true;
        self.show_other_text = true;
        self.show_other_binary = true;
        self.show2xx = true;
        self.show3xx = true;
        self.show4xx = true;
        self.show5xx = true;
        self.ext_show_only_on = false;
        self.ext_hide_on = false;
        self.search_term = String::new();
        self.hide_empty_folders = false;
    }
}

/// Splits on commas and spaces; a leading dot is dropped.
fn ext_list_contains(list: &str, ext: &str) -> bool {
    let ext = ext.to_lowercase();
    list.split([',', ' ', '\t', '\n', '\x0B', '\x0C', '\r']).any(|part| {
        let p = Bytes::trim(part).to_lowercase();
        let p = p.strip_prefix('.').unwrap_or(&p);
        !p.is_empty() && p == ext
    })
}

/// ISO-8859-1: A-Z and À-Þ (but ×) move up by 0x20.
fn latin1_lowercase(b: u8) -> u8 {
    match b {
        b'A'..=b'Z' | 0xC0..=0xD6 | 0xD8..=0xDE => b + 0x20,
        _ => b,
    }
}

/// `a`, `a and b`, `a, b and c`.
fn join(words: &[&str]) -> String {
    match words {
        [] => String::new(),
        [one] => one.to_string(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latin1_lowercase_is_unicodes() {
        for b in 0..=255u8 {
            assert_eq!((latin1_lowercase(b) as char).to_string(), (b as char).to_lowercase().to_string(), "{b:#04x}");
        }
    }

    #[test]
    fn summary_vectors() {
        let with = |f: fn(&mut HistoryFilter)| {
            let mut h = HistoryFilter::new();
            f(&mut h);
            h.summary()
        };
        let no_mime = |h: &mut HistoryFilter| {
            h.show_html = false;
            h.show_script = false;
            h.show_xml = false;
            h.show_json = false;
            h.show_css = false;
            h.show_images = false;
            h.show_other_text = false;
            h.show_other_binary = false;
        };
        assert_eq!(with(no_mime), "Hiding all content types");
        assert_eq!(
            with(|h| {
                h.show2xx = false;
                h.show3xx = false;
            }),
            "Hiding 2xx and 3xx responses"
        );
        assert_eq!(with(|h| h.ext_show_only_on = true), "Showing only asp, aspx, jsp, php extensions");
        assert_eq!(with(|h| h.search_term = "tok".into()), "Showing only items matching \"tok\"");
        assert_eq!(
            with(|h| {
                h.search_term = "tok".into();
                h.search_negative = true;
            }),
            "Hiding items matching \"tok\""
        );
        assert_eq!(
            with(|h| {
                h.in_scope_only = true;
                h.hide_not_found = true;
                h.hide_without_responses = true;
                h.parameterised_only = true;
            }),
            "Hiding out of scope, not found, unanswered and unparameterised items"
        );
        assert_eq!(
            with(|h| {
                h.notes_only = true;
                h.highlighted_only = true;
                h.hide_empty_folders = true;
            }),
            "Showing only items with notes; showing only highlighted items; hiding empty folders"
        );
        assert_eq!(with(|h| h.show_script = false), "Hiding script content");
        assert_eq!(
            with(|h| {
                h.show_html = false;
                h.show_script = false;
            }),
            "Hiding HTML and script content"
        );
        assert!(HistoryFilter::new().is_everything());
        assert!(!HistoryFilter::proxy_defaults().is_everything());
    }

    #[test]
    fn extension_lists_split_on_commas_and_spaces() {
        assert!(ext_list_contains(" .PHP , asp", "php"));
        assert!(ext_list_contains("js\tcss", "css"));
        assert!(!ext_list_contains("js,,", ""));
    }
}
