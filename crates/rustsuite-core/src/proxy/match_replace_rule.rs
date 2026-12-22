//! Match-and-replace rules over requests, responses and WebSocket text messages.

use serde::{Deserialize, Serialize};

use crate::core::{Bytes, HttpMessage, JavaPattern, regex_quote};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MatchReplaceRule {
    pub enabled: bool,
    /// One of [`MatchReplaceRule::TYPES`] or [`MatchReplaceRule::WS_TYPES`].
    #[serde(rename = "type")]
    pub kind: String,
    pub r#match: String,
    pub replace: String,
    pub comment: String,
    pub name: String,
    /// Matched as written, not as a regular expression.
    pub literal: bool,
}

impl Default for MatchReplaceRule {
    fn default() -> Self {
        MatchReplaceRule {
            enabled: true,
            kind: Self::REQ_HEADER.to_string(),
            r#match: String::new(),
            replace: String::new(),
            comment: String::new(),
            name: String::new(),
            literal: false,
        }
    }
}

impl MatchReplaceRule {
    pub const REQ_HEADER: &'static str = "request header";
    pub const REQ_BODY: &'static str = "request body";
    pub const RESP_HEADER: &'static str = "response header";
    pub const RESP_BODY: &'static str = "response body";
    pub const REQ_FIRST_LINE: &'static str = "request first line";
    pub const TYPES: [&'static str; 5] = [Self::REQ_HEADER, Self::REQ_BODY, Self::RESP_HEADER, Self::RESP_BODY, Self::REQ_FIRST_LINE];

    pub const WS_TO_SERVER: &'static str = "to server";
    pub const WS_TO_CLIENT: &'static str = "to client";
    pub const WS_BOTH: &'static str = "both directions";
    pub const WS_TYPES: [&'static str; 3] = [Self::WS_BOTH, Self::WS_TO_SERVER, Self::WS_TO_CLIENT];

    pub fn new(enabled: bool, kind: &str, r#match: &str, replace: &str, comment: &str) -> Self {
        MatchReplaceRule { enabled, kind: kind.to_string(), r#match: r#match.to_string(), replace: replace.to_string(), comment: comment.to_string(), ..Self::default() }
    }

    fn pattern(&self) -> String {
        if self.literal { regex_quote(&self.r#match) } else { self.r#match.clone() }
    }

    /// With a leading capital, as a table shows it.
    pub fn shown(kind: &str) -> String {
        if kind == Self::WS_TO_SERVER {
            return "Client to server".to_string();
        }
        if kind == Self::WS_TO_CLIENT {
            return "Server to client".to_string();
        }
        let mut chars = kind.chars();
        match chars.next() {
            Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
            None => String::new(),
        }
    }

    pub fn applies_to_request(&self) -> bool {
        self.kind.starts_with("request")
    }

    pub fn is_header_rule(&self) -> bool {
        self.kind.ends_with("header")
    }

    /// In order. Content-Length is left as it was.
    pub fn apply_all(rules: &[MatchReplaceRule], m: &mut HttpMessage, is_request: bool) {
        for r in rules.iter().filter(|r| r.enabled && r.applies_to_request() == is_request) {
            r.apply(m);
        }
    }

    pub fn apply_all_ws(rules: &[MatchReplaceRule], text: &str, to_server: bool) -> String {
        let mut out = text.to_string();
        for r in rules {
            if !r.enabled || r.r#match.trim().is_empty() {
                continue;
            }
            if r.kind == Self::WS_TO_SERVER && !to_server {
                continue;
            }
            if r.kind == Self::WS_TO_CLIENT && to_server {
                continue;
            }
            out = regex_replace(&out, &r.pattern(), &r.replace, false);
        }
        out
    }

    fn apply(&self, m: &mut HttpMessage) {
        // With nothing to search for, a header rule adds its replacement.
        let adding = self.r#match.trim().is_empty();
        if adding && (!self.is_header_rule() || self.replace.trim().is_empty()) {
            return;
        }
        if self.is_header_rule() {
            let headers = m.header_text();
            let out = if adding {
                format!("{headers}\r\n{}", self.replace)
            } else {
                // Without its closing blank line.
                let head = headers.strip_suffix("\r\n").unwrap_or(&headers);
                let out = regex_replace(head, &self.pattern(), &self.replace, true);
                if out == head {
                    return;
                }
                out
            };
            // A removed header leaves an empty line, which would end the head early.
            let mut head: String = out.lines().filter(|l| !l.is_empty()).flat_map(|l| [l, "\r\n"]).collect();
            head.push_str("\r\n");
            m.set_raw(Bytes::concat(&[&Bytes::bytes(&head), m.body()]));
        } else if self.kind == Self::REQ_FIRST_LINE {
            let Some(nl) = Bytes::index_of(m.raw(), Bytes::CRLF) else { return };
            let first = Bytes::str(&m.raw()[..nl]);
            let out = regex_replace(&first, &self.pattern(), &self.replace, false);
            if out != first {
                m.set_raw(Bytes::concat(&[&Bytes::bytes(&out), &m.raw()[nl..]]));
            }
        } else {
            let chunked = m.header("Transfer-Encoding").is_some_and(|te| te.to_lowercase().contains("chunked"));
            let data = chunked.then(|| dechunk(m.body())).flatten();
            let body = Bytes::str(data.as_deref().unwrap_or(m.body()));
            let out = regex_replace(&body, &self.pattern(), &self.replace, false);
            if out != body {
                let out = Bytes::bytes(&out);
                // In one chunk; trailers are not kept.
                let size = format!("{:x}\r\n", out.len());
                let framed = match data {
                    Some(_) if out.is_empty() => b"0\r\n\r\n".to_vec(),
                    Some(_) => Bytes::concat(&[size.as_bytes(), &out, b"\r\n0\r\n\r\n"]),
                    None => out,
                };
                m.set_body(&framed);
            }
        }
    }

    /// All switched off until wanted.
    pub fn defaults() -> Vec<MatchReplaceRule> {
        let off = |kind, r#match, replace, comment| MatchReplaceRule::new(false, kind, r#match, replace, comment);
        vec![
            off(Self::REQ_HEADER, "^User-Agent.*$", "User-Agent: Mozilla/4.0 (compatible; MSIE 9.0; Windows NT 6.1; Win64; x64; Trident/5.0)", "Emulate IE"),
            off(
                Self::REQ_HEADER,
                "^User-Agent.*$",
                "User-Agent: Mozilla/5.0 (iPhone; CPU iPhone OS 14_0_1 like Mac OS X) AppleWebKit/605.1.15 \
                 (KHTML, like Gecko) Version/14.0 Mobile/15E148 Safari/604.1",
                "Emulate iOS",
            ),
            off(
                Self::REQ_HEADER,
                "^User-Agent.*$",
                "User-Agent: Mozilla/5.0 (Linux; Android 10; Mobile) AppleWebKit/537.36 (KHTML, like Gecko) \
                 Chrome/120.0 Mobile Safari/537.36",
                "Emulate Android",
            ),
            off(Self::REQ_HEADER, "^If-Modified-Since.*$", "", "Require non-cached response"),
            off(Self::REQ_HEADER, "^If-None-Match.*$", "", "Require non-cached response"),
            off(Self::REQ_HEADER, "^Referer.*$", "", "Hide Referer header"),
            off(Self::REQ_HEADER, "^Accept-Encoding.*$", "", "Require non-compressed responses"),
            off(Self::RESP_HEADER, "^Set-Cookie.*$", "", "Ignore cookies"),
            off(Self::REQ_HEADER, "^Host: foo.example.org$", "Host: bar.example.org", "Rewrite Host header"),
            off(Self::REQ_HEADER, "", "Origin: foo.example.org", "Add spoofed CORS origin"),
            off(Self::RESP_HEADER, "^Strict\\-Transport\\-Security.*$", "", "Remove HSTS headers"),
            off(Self::RESP_HEADER, "", "X-XSS-Protection: 0", "Disable browser XSS protection"),
        ]
    }
}

/// The data of a chunked body; `None` when it is not framed as chunks.
fn dechunk(mut body: &[u8]) -> Option<Vec<u8>> {
    let mut data = Vec::new();
    loop {
        let nl = Bytes::index_of(body, Bytes::CRLF)?;
        let size = Bytes::str(&body[..nl]);
        let n = usize::from_str_radix(Bytes::trim(size.split(';').next()?), 16).ok()?;
        body = &body[nl + 2..];
        if n == 0 {
            return Some(data);
        }
        data.extend_from_slice(body.get(..n)?);
        body = body.get(n + 2..)?;
    }
}

/// Case-insensitive, with a literal replacement. A pattern that does not compile or gives up falls back to a
/// literal, case-sensitive replace of its text.
fn regex_replace(input: &str, pattern: &str, replacement: &str, multiline: bool) -> String {
    let flags = JavaPattern::CASE_INSENSITIVE | if multiline { JavaPattern::MULTILINE } else { 0 };
    JavaPattern::cached(pattern, flags).and_then(|re| JavaPattern::replace_all(&re, input, replacement)).unwrap_or_else(|| input.replace(pattern, replacement))
}

#[cfg(test)]
mod tests {
    use super::*;

    type R = MatchReplaceRule;

    fn applied(rules: &[R], input: &str, is_request: bool) -> String {
        let mut m = HttpMessage::new(Bytes::bytes(input));
        R::apply_all(rules, &mut m, is_request);
        Bytes::str(m.raw())
    }

    fn one(kind: &str, r#match: &str, replace: &str, input: &str) -> String {
        applied(&[R::new(true, kind, r#match, replace, "")], input, R::new(true, kind, "", "", "").applies_to_request())
    }

    #[test]
    fn an_added_header_is_a_line_of_its_own() {
        assert_eq!(one(R::REQ_HEADER, "", "Origin: foo.example.org", "GET / HTTP/1.1\r\nHost: a\r\n\r\nbody"), "GET / HTTP/1.1\r\nHost: a\r\nOrigin: foo.example.org\r\n\r\nbody");
    }

    #[test]
    fn header_remove_and_remove_last() {
        assert_eq!(one(R::REQ_HEADER, "^Referer.*$", "", "GET / HTTP/1.1\r\nHost: a\r\nReferer: x\r\nAccept: */*\r\n\r\n"), "GET / HTTP/1.1\r\nHost: a\r\nAccept: */*\r\n\r\n");
        assert_eq!(one(R::REQ_HEADER, "^Referer.*$", "", "GET / HTTP/1.1\r\nHost: a\r\nReferer: x\r\n\r\n"), "GET / HTTP/1.1\r\nHost: a\r\n\r\n");
    }

    #[test]
    fn header_remove_adjacent() {
        assert_eq!(
            one(R::REQ_HEADER, "^If-.*$", "", "GET / HTTP/1.1\r\nHost: a\r\nIf-Modified-Since: x\r\nIf-None-Match: y\r\nAccept: */*\r\n\r\nBODY"),
            "GET / HTTP/1.1\r\nHost: a\r\nAccept: */*\r\n\r\nBODY"
        );
    }

    #[test]
    fn replacement_is_literal() {
        assert_eq!(
            one(R::REQ_HEADER, "^User-Agent.*$", "User-Agent: $1 \\o/", "GET / HTTP/1.1\r\nHost: a\r\nUser-Agent: x\r\n\r\n"),
            "GET / HTTP/1.1\r\nHost: a\r\nUser-Agent: $1 \\o/\r\n\r\n"
        );
    }

    #[test]
    fn body_rule_keeps_content_length() {
        assert_eq!(one(R::REQ_BODY, "b", "XYZ", "POST / HTTP/1.1\r\nContent-Length: 3\r\n\r\nabc"), "POST / HTTP/1.1\r\nContent-Length: 3\r\n\r\naXYZc");
    }

    #[test]
    fn a_body_rule_on_a_chunked_body_keeps_the_chunks_whole() {
        let chunked = "POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n";
        assert_eq!(one(R::REQ_BODY, "hello", "hi", &format!("{chunked}3\r\nhel\r\n2\r\nlo\r\n0\r\n\r\n")), format!("{chunked}2\r\nhi\r\n0\r\n\r\n"));
        assert_eq!(one(R::REQ_BODY, "^3$", "x", &format!("{chunked}3\r\nabc\r\n0\r\n\r\n")), format!("{chunked}3\r\nabc\r\n0\r\n\r\n"), "the sizes are not data");
    }

    #[test]
    fn first_line_rule() {
        assert_eq!(one(R::REQ_FIRST_LINE, "^GET", "POST", "GET /a HTTP/1.1\r\nHost: a\r\n\r\n"), "POST /a HTTP/1.1\r\nHost: a\r\n\r\n");
    }

    #[test]
    fn literal_rule_case_insensitive() {
        let mut r = R::new(true, R::REQ_BODY, "a.c", "Q", "");
        r.literal = true;
        assert_eq!(applied(&[r], "POST / HTTP/1.1\r\n\r\nabc a.c A.C", true), "POST / HTTP/1.1\r\n\r\nabc Q Q");
    }

    #[test]
    fn stock_hsts_and_xss_rules() {
        let mut rules = R::defaults();
        for r in &mut rules {
            r.enabled = r.comment == "Remove HSTS headers" || r.comment == "Disable browser XSS protection";
        }
        assert_eq!(applied(&rules, "HTTP/1.1 200 OK\r\nStrict-Transport-Security: max-age=1\r\nX: y\r\n\r\n", false), "HTTP/1.1 200 OK\r\nX: y\r\nX-XSS-Protection: 0\r\n\r\n");
    }

    #[test]
    fn head_without_blank_line() {
        assert_eq!(one(R::REQ_HEADER, "^Host.*$", "Host: b", "GET / HTTP/1.1\r\nHost: a"), "GET / HTTP/1.1\r\nHost: b\r\n\r\n");
    }

    #[test]
    fn a_bad_pattern_falls_back_to_a_case_sensitive_literal_replace() {
        assert_eq!(one(R::REQ_BODY, "a(", "b", "POST / HTTP/1.1\r\n\r\nA( a("), "POST / HTTP/1.1\r\n\r\nA( b");
    }

    #[test]
    fn ws_replacement_literal_dollar() {
        let rules = [R::new(true, R::WS_BOTH, "ROLE", "x$1", "")];
        assert_eq!(R::apply_all_ws(&rules, "role Role", true), "x$1 x$1");
    }

    #[test]
    fn shown_types() {
        let shown: Vec<String> = R::TYPES.iter().chain(R::WS_TYPES.iter()).map(|t| R::shown(t)).collect();
        assert_eq!(
            shown.join(";"),
            "Request header;Request body;Response header;Response body;Request first line;\
             Both directions;Client to server;Server to client"
        );
        assert_eq!(R::shown(""), "");
    }

    #[test]
    fn defaults_are_twelve_disabled_rules() {
        let d = R::defaults();
        assert_eq!(d.len(), 12);
        assert!(d.iter().all(|r| !r.enabled && !r.literal && r.name.is_empty()));
        assert_eq!(d[9].replace, "Origin: foo.example.org");
        assert!(d[1].replace.contains("Mobile/15E148 Safari/604.1") && d[1].replace.contains("605.1.15 (KHTML"));
        let saved = serde_json::to_value(&d[0]).unwrap();
        assert_eq!((saved["type"].as_str(), saved["match"].as_str()), (Some(R::REQ_HEADER), Some("^User-Agent.*$")));
    }
}
