//! An attack configuration as text, and the helpers for a marked request.

use super::ResultsWindow;
use crate::core::HttpService;
use crate::ui::Properties;
use std::collections::BTreeMap;

/// Encloses a payload position.
pub const MARK: char = '\u{00A7}';

const COMMENT: &str = "RustSuite Intruder attack configuration";

pub fn config_text(config: &BTreeMap<String, String>) -> String {
    ResultsWindow::configuration_text(config, COMMENT)
}

/// Text that is not a configuration gives an empty map.
pub fn config_from(text: Option<&str>) -> BTreeMap<String, String> {
    Properties::load(text.unwrap_or_default()).map(|p| p.into_iter().collect()).unwrap_or_default()
}

/// Rewrite the request's Host header so it names the target; a request without one gains it after
/// the start line.
pub fn with_host(marked: &str, svc: &HttpService) -> String {
    let host = if svc.default_port() { svc.host().to_string() } else { format!("{}:{}", svc.host(), svc.port()) };
    let mut lines = marked.split_inclusive('\n');
    let Some(start) = lines.next().filter(|l| l.ends_with('\n')) else { return marked.to_string() };
    let headers: Vec<&str> = lines.take_while(|l| !matches!(*l, "\n" | "\r\n")).collect();
    let rest = &marked[start.len() + headers.iter().map(|l| l.len()).sum::<usize>()..];
    let named = headers.iter().position(|l| l.get(..5).is_some_and(|n| n.eq_ignore_ascii_case("Host:")));

    let mut out = String::with_capacity(marked.len() + host.len() + 8);
    let mut push = |line: &str| match line.strip_suffix('\n') {
        Some(l) => {
            out.push_str(l.strip_suffix('\r').unwrap_or(l));
            out.push_str("\r\n");
        }
        None => out.push_str(line),
    };
    push(start);
    if named.is_none() {
        push(&format!("Host: {host}\n"));
    }
    for (i, l) in headers.iter().enumerate() {
        if named == Some(i) {
            push(&format!("Host: {host}{}", if l.ends_with('\n') { "\n" } else { "" }));
        } else {
            push(l);
        }
    }
    // The blank line, then the body as it was written.
    let (blank, body) = rest.split_at(rest.find('\n').map_or(0, |i| i + 1));
    push(blank);
    out.push_str(body);
    out
}

/// The text between each marker pair.
pub fn original_values(marked_text: &str) -> Vec<String> {
    let parts: Vec<&str> = marked_text.split(MARK).collect();
    parts.iter().skip(1).step_by(2).map(|s| s.to_string()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_header_is_rewritten_or_added() {
        let svc = HttpService::new("example.com", 8443, true);
        let got = with_host("GET / HTTP/1.1\r\nhost: old\r\n\r\n", &svc);
        assert_eq!(got, "GET / HTTP/1.1\r\nHost: example.com:8443\r\n\r\n");
        let added = with_host("GET / HTTP/1.1\r\nAccept: */*\r\n\r\n", &HttpService::new("h", 80, false));
        assert_eq!(added, "GET / HTTP/1.1\r\nHost: h\r\nAccept: */*\r\n\r\n");
        assert_eq!(with_host("GET / HTTP/1.1", &svc), "GET / HTTP/1.1", "no line ends to go by");
        assert_eq!(with_host("GET / HTTP/1.1\nHost: old", &svc), "GET / HTTP/1.1\r\nHost: example.com:8443");
        let body = "{\n\"a\": 1\r\nhost: b\n\n}";
        let got = with_host(&format!("POST / HTTP/1.1\nHost: old\nA: b\n\n{body}"), &svc);
        assert_eq!(got, format!("POST / HTTP/1.1\r\nHost: example.com:8443\r\nA: b\r\n\r\n{body}"), "the body is left alone");
        assert_eq!(original_values("a\u{A7}one\u{A7}b\u{A7}two\u{A7}c"), vec!["one", "two"]);
    }
}
