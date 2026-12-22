//! The history and site map filter: its defaults, its toggles and the bar's wording.

use std::sync::Arc;

use rustsuite_core::core::{Bytes, HttpMessage, HttpService, LogEntry, Scope};
use rustsuite_core::proxy::HistoryFilter;

fn svc() -> HttpService {
    HttpService::new("example.com", 443, true)
}

fn entry(path: &str, status: i32, kind: &str) -> LogEntry {
    let request = format!("GET {path} HTTP/1.1\r\nHost: example.com\r\n\r\n");
    let e = LogEntry::new("proxy", svc(), HttpMessage::new(Bytes::bytes(&request)));
    if status > 0 {
        let response = format!("HTTP/1.1 {status} X\r\nContent-Type: {kind}\r\n\r\n<p>");
        e.set_response(HttpMessage::new(Bytes::bytes(&response)));
    }
    e
}

#[test]
fn the_site_map_starts_the_way_the_reference_does() {
    let f = HistoryFilter::site_map_defaults();
    assert_eq!(f.summary(), "Hiding not found items; hiding CSS, image and general binary content; hiding 4xx responses; hiding empty folders", "bar text");
    assert!(!f.test(&entry("/missing", 404, "text/html")), "404 hidden");
    assert!(!f.test(&entry("/style.css", 200, "text/css")), "CSS hidden");
    assert!(!f.test(&entry("/forbidden", 403, "text/html")), "4xx hidden");
    assert!(f.test(&entry("/", 200, "text/html")), "a page shows");
}

#[test]
fn the_proxy_history_starts_the_way_the_reference_does() {
    let f = HistoryFilter::proxy_defaults();
    assert_eq!(f.summary(), "Hiding CSS and image content; hiding specific extensions", "bar text");
    assert!(!f.test(&entry("/app.js", 200, "text/html")), "js extension hidden");
    assert!(f.test(&entry("/api/items", 200, "application/json")), "JSON shows");
    assert!(f.test(&entry("/missing", 404, "text/html")), "404 shows in the history");
}

#[test]
fn scope_annotations_and_the_clear_text() {
    let mut f = HistoryFilter::new();
    assert_eq!(f.summary(), "Showing all items", "nothing active");
    assert!(f.is_everything(), "everything");
    f.in_scope_only = true;
    f.hide_not_found = true;
    let scope = Arc::new(Scope::new());
    f.scope = Some(scope.clone());
    assert_eq!(f.summary(), "Hiding out of scope and not found items", "joined wording");
    assert!(!f.test(&entry("/", 200, "text/html")), "out of scope hidden");
    scope.include_url(&svc(), Some("/"), true);
    assert!(f.test(&entry("/", 200, "text/html")), "in scope shows");
    f.show_all();
    f.notes_only = true;
    let noted = entry("/n", 200, "text/html");
    noted.set_notes("look here");
    assert!(f.test(&noted), "noted item shows");
    assert!(!f.test(&entry("/", 200, "text/html")), "unnoted hidden");
    f.show_all();
    f.highlighted_only = true;
    noted.set_highlight("red");
    assert!(f.test(&noted), "highlighted shows");
    assert!(!f.test(&entry("/", 200, "text/html")), "plain hidden");
}

#[test]
fn extension_lists_only_apply_when_switched_on() {
    let mut f = HistoryFilter::new();
    f.ext_show_only = "php".to_string();
    assert!(f.test(&entry("/a.html", 200, "text/html")), "list off");
    f.ext_show_only_on = true;
    assert!(!f.test(&entry("/a.html", 200, "text/html")), "list on");
    assert!(f.test(&entry("/a.php", 200, "text/html")), "listed extension shows");
}

#[test]
fn a_copy_carries_every_setting() {
    let mut f = HistoryFilter::site_map_defaults();
    f.search_term = "token".to_string();
    f.search_regex = true;
    let c = f.clone();
    assert_eq!(c.summary(), f.summary(), "same summary");
    assert_eq!(c.search_term, "token", "search term");
    assert!(c.search_regex, "regex flag");
}

/// A character past U+00FF is in no message, so it matches nothing (not even a `?`).
#[test]
fn the_full_text_search_finds_what_text_search_found() {
    let alone: Vec<LogEntry> = (0..=255u8).map(|b| LogEntry::new("proxy", svc(), HttpMessage::new(vec![b]))).collect();
    let terms: Vec<String> = (0..=255u8).map(|b| (b as char).to_string()).chain(["\u{212a}", "\u{1e9e}", "\u{130}", "\u{101}", "A\n"].map(String::from)).collect();
    let mut f = HistoryFilter::new();
    for case_sensitive in [false, true] {
        f.search_case_sensitive = case_sensitive;
        for t in &terms {
            f.search_term = t.clone();
            for (b, e) in (0..=255u8).zip(&alone) {
                let text = format!("{}\n", b as char);
                let found = if case_sensitive { text.contains(t.as_str()) } else { text.to_lowercase().contains(&t.to_lowercase()) };
                assert_eq!(f.test(e), f.is_everything() || found, "{t:?} in {b:#04x}, case sensitive {case_sensitive}");
            }
        }
    }
    let e = entry("/x", 200, "text/html");
    f.search_term = "\r\n\nHTTP/1.1 200".to_string();
    assert!(f.test(&e), "across the line break between request and response");
    f.search_case_sensitive = false;
    f.search_term = "\n\nhttp/1.1 200".to_string();
    assert!(f.test(&e));
    f.search_regex = true;
    f.search_term = r"/x HTTP/1\.1\s+host".to_string();
    assert!(f.test(&e), "a pattern, case ignored");
    f.search_case_sensitive = true;
    assert!(!f.test(&e), "a pattern, case counted");
}
