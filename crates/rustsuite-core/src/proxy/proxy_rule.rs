//! One row of an interception rule chain.

use serde::{Deserialize, Serialize};

use crate::core::{Bytes, HttpMessage, HttpService, JavaPattern, Scope, in_ip_range};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProxyRule {
    pub enabled: bool,
    /// `and` | `or`.
    pub boolean_op: String,
    pub match_item: String,
    pub relationship: String,
    pub condition: String,
}

impl Default for ProxyRule {
    fn default() -> Self {
        ProxyRule { enabled: true, boolean_op: "or".to_string(), match_item: "URL".to_string(), relationship: "matches".to_string(), condition: String::new() }
    }
}

impl ProxyRule {
    pub fn new(enabled: bool, op: &str, item: &str, rel: &str, cond: &str) -> Self {
        ProxyRule { enabled, boolean_op: op.to_string(), match_item: item.to_string(), relationship: rel.to_string(), condition: cond.to_string() }
    }

    pub const REQUEST_ITEMS: [&'static str; 12] =
        ["domain name", "ip address", "protocol", "HTTP method", "URL", "file extension", "request", "cookie", "any header", "body", "param name", "param value"];

    pub const RESPONSE_ITEMS: [&'static str; 15] = [
        "domain name",
        "ip address",
        "protocol",
        "HTTP method",
        "URL",
        "file extension",
        "request",
        "cookie",
        "any header",
        "body",
        "param name",
        "param value",
        "response code",
        "content type",
        "page title",
    ];

    pub fn relationships_for(item: &str, response: bool) -> &'static [&'static str] {
        match item {
            "ip address" => &["is in range", "is not in range"],
            "protocol" => &["is http", "is https"],
            "URL" => &["matches", "does not match", "is in target scope"],
            "request" if response => &["contains parameters", "does not contain parameters", "was intercepted", "was not intercepted", "was modified", "was not modified"],
            "request" => &["contains parameters", "does not contain parameters"],
            "cookie" | "any header" if response => &["in request matches", "in request does not match", "in response matches", "in response does not match"],
            "body" if response => &["of request matches", "of request does not match", "of response matches", "of response does not match"],
            _ => &["matches", "does not match"],
        }
    }

    pub fn takes_condition(item: &str) -> bool {
        item != "protocol" && item != "request"
    }

    /// A blank `remote_ip` is an unknown one.
    #[allow(clippy::too_many_arguments)]
    pub fn test(
        &self,
        svc: &HttpService,
        request: Option<&HttpMessage>,
        response: Option<&HttpMessage>,
        remote_ip: &str,
        was_intercepted: bool,
        was_modified: bool,
        scope: Option<&Scope>,
    ) -> bool {
        let rel = self.relationship.as_str();
        let negate = rel.contains("does not") || rel.starts_with("is not") || rel.starts_with("was not");
        let result = self.evaluate(svc, request, response, remote_ip, was_intercepted, was_modified, scope);
        negate != result
    }

    #[allow(clippy::too_many_arguments)]
    fn evaluate(
        &self,
        svc: &HttpService,
        request: Option<&HttpMessage>,
        response: Option<&HttpMessage>,
        remote_ip: &str,
        was_intercepted: bool,
        was_modified: bool,
        scope: Option<&Scope>,
    ) -> bool {
        let rel = self.relationship.as_str();
        let of_request = |f: fn(&HttpMessage) -> String| request.map_or_else(String::new, f);
        match self.match_item.as_str() {
            "domain name" => self.rx(svc.host()),
            "ip address" => ip_in_range(remote_ip, &self.condition),
            "protocol" => svc.secure() == rel.ends_with("https"),
            "HTTP method" => self.rx(&of_request(HttpMessage::method)),
            "URL" => {
                if rel == "is in target scope" {
                    return match (scope, request) {
                        (Some(scope), Some(request)) => scope.is_in_scope(svc, request.path().as_str()),
                        _ => false,
                    };
                }
                self.rx(&of_request(HttpMessage::request_target))
            }
            "file extension" => self.rx(&of_request(HttpMessage::file_extension)),
            "request" => {
                if rel.starts_with("was intercepted") || rel.starts_with("was not intercepted") {
                    return was_intercepted;
                }
                if rel.starts_with("was modified") || rel.starts_with("was not modified") {
                    return was_modified;
                }
                request.is_some_and(HttpMessage::has_parameters)
            }
            "cookie" => {
                let in_response = rel.starts_with("in response");
                let Some(m) = (if in_response { response } else { request }) else {
                    return false;
                };
                let h = if in_response { join_headers(m, "set-cookie") } else { m.header("Cookie").unwrap_or_default() };
                self.rx(&h)
            }
            "any header" => {
                let m = if rel.starts_with("in response") { response } else { request };
                m.is_some_and(|m| self.rx(&m.header_lines().join("\n")))
            }
            "body" => {
                let m = if rel.starts_with("of response") { response } else { request };
                m.is_some_and(|m| self.rx(&m.body_text()))
            }
            "param name" => request.is_some_and(|r| r.parameters().iter().any(|p| self.rx(p.name()))),
            "param value" => request.is_some_and(|r| r.parameters().iter().any(|p| self.rx(p.value()))),
            "response code" => response.is_some_and(|r| self.rx(&r.status_code().to_string())),
            "content type" => response.is_some_and(|r| self.rx(&r.content_type())),
            "page title" => response.is_some_and(|r| self.rx(&r.html_title())),
            _ => false,
        }
    }

    /// A case-insensitive regex search; a pattern that does not compile or gives up falls back to plain
    /// containment.
    fn rx(&self, value: &str) -> bool {
        if self.condition.trim().is_empty() {
            return true;
        }
        JavaPattern::cached(&self.condition, JavaPattern::CASE_INSENSITIVE)
            .and_then(|re| re.is_match(value).ok())
            .unwrap_or_else(|| value.to_lowercase().contains(&self.condition.to_lowercase()))
    }

    /// A strict left fold over the rows' and/or operators, with no short-circuit.
    #[allow(clippy::too_many_arguments)]
    pub fn evaluate_chain(
        rules: &[ProxyRule],
        svc: &HttpService,
        request: Option<&HttpMessage>,
        response: Option<&HttpMessage>,
        remote_ip: &str,
        was_intercepted: bool,
        was_modified: bool,
        scope: Option<&Scope>,
    ) -> bool {
        let mut acc: Option<bool> = None;
        for r in rules.iter().filter(|r| r.enabled) {
            let v = r.test(svc, request, response, remote_ip, was_intercepted, was_modified, scope);
            acc = Some(match acc {
                None => v,
                Some(a) if r.boolean_op.eq_ignore_ascii_case("and") => a && v,
                Some(a) => a || v,
            });
        }
        acc == Some(true)
    }
}

/// The header lines whose lower-cased text starts with `lower`.
fn join_headers(m: &HttpMessage, lower: &str) -> String {
    let mut sb = String::new();
    for l in m.header_lines() {
        if l.to_lowercase().starts_with(lower) {
            sb.push_str(&l);
            sb.push('\n');
        }
    }
    sb
}

/// Anything that is not an address or a range of them is a prefix.
fn ip_in_range(ip: &str, range: &str) -> bool {
    if ip.trim().is_empty() || range.trim().is_empty() {
        return false;
    }
    in_ip_range(range, ip).unwrap_or_else(|| ip.starts_with(Bytes::trim(range)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(s: &str) -> HttpMessage {
        HttpMessage::new(Bytes::bytes(s))
    }

    fn get(target: &str) -> HttpMessage {
        msg(&format!("GET {target} HTTP/1.1\r\nHost: shop.test\r\n\r\n"))
    }

    fn shop() -> HttpService {
        HttpService::new("shop.test", 443, true)
    }

    fn on(item: &str, rel: &str, cond: &str, req: &HttpMessage) -> bool {
        ProxyRule::new(true, "or", item, rel, cond).test(&shop(), Some(req), None, "", false, false, None)
    }

    #[test]
    fn an_absent_cookie_is_empty() {
        assert!(!on("cookie", "matches", "null", &get("/")));
        assert!(on("cookie", "does not match", "x", &get("/")));
    }

    #[test]
    fn file_extension_rule_table() {
        let cond = "(^gif$|^jpg$|^png$|^css$|^js$|^ico$|^svg$|^eot$|^woff$|^woff2$|^ttf$)";
        for (path, want) in [("/a.js", false), ("/a.JS", false), ("/a", true), ("/a.js?x=1", false), ("/dir.v1/a", true), ("/a.tar.gz", true), ("/", true)] {
            assert_eq!(on("file extension", "does not match", cond, &get(path)), want, "{path}");
        }
    }

    #[test]
    fn params_rule() {
        assert!(on("request", "contains parameters", "", &get("/a?x=1")));
        assert!(!on("request", "contains parameters", "", &get("/a")));
        let post = msg("POST /a HTTP/1.1\r\nContent-Type: application/x-www-form-urlencoded\r\n\r\nq=1");
        assert!(on("request", "contains parameters", "", &post));
    }

    #[test]
    fn ip_range() {
        let rule = |range: &str, ip: &str| ProxyRule::new(true, "or", "ip address", "is in range", range).test(&shop(), None, None, ip, false, false, None);
        assert!(rule("10.0.0.1-10.0.0.9", "10.0.0.5"));
        assert!(!rule("10.0.0.1-10.0.0.9", "10.0.0.10"));
        assert!(rule("10.0.", "10.0.3.4"));
        assert!(!rule("10.0.", ""));
        for (range, ip, want) in [
            (" 10.0.0.1 - 10.0.0.9 ", "10.0.0.5", true),
            ("10.0.0.1-10.0.0.9", "2606:4700:0:0:0:0:0:1", false),
            ("2606:4700::-2606:4700::ffff", "2606:4700:0:0:0:0:0:1", true),
            ("10.0.0.x-10.0.0.9", "10.0.0.7", false),
            ("10.0.0.0/30", "10.0.0.3", true),
            ("10.0.0.0/30", "10.0.0.4", false),
            ("10.0.0.1", "10.0.0.10", false),
        ] {
            assert_eq!(rule(range, ip), want, "{range} {ip}");
        }
    }

    #[test]
    fn content_type_and_bad_regex() {
        let resp = msg("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n");
        let rule = ProxyRule::new(true, "or", "content type", "matches", "text");
        assert!(rule.test(&shop(), Some(&get("/")), Some(&resp), "", false, false, None));
        assert!(!rule.test(&shop(), Some(&get("/")), None, "", false, false, None));
        // "([a" does not compile: case-insensitive containment instead.
        assert!(on("URL", "matches", "([a", &get("/x([A")));
    }

    #[test]
    fn chain_left_fold() {
        let chain = [ProxyRule::new(true, "or", "URL", "matches", "a"), ProxyRule::new(true, "and", "URL", "matches", "b"), ProxyRule::new(true, "or", "URL", "matches", "c")];
        for (path, want) in [("/a", false), ("/ab", true), ("/c", true), ("/x", false)] {
            let got = ProxyRule::evaluate_chain(&chain, &shop(), Some(&get(path)), None, "", false, false, None);
            assert_eq!(got, want, "{path}");
        }
        assert!(!ProxyRule::evaluate_chain(&[], &shop(), Some(&get("/a")), None, "", false, false, None));
    }

    #[test]
    fn response_side_items() {
        let svc = HttpService::new("a", 80, false);
        let req = get("/");
        let test = |item: &str, rel: &str, cond: &str, resp: Option<&HttpMessage>, modified: bool| {
            ProxyRule::new(true, "or", item, rel, cond).test(&svc, Some(&req), resp, "", false, modified, None)
        };
        let cookie = msg("HTTP/1.1 200 OK\r\nSet-Cookie: sid=1\r\n\r\n");
        assert!(test("cookie", "in response matches", "sid", Some(&cookie), false));
        let page = msg("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n<title>Login</title>");
        assert!(test("page title", "matches", "^Login$", Some(&page), false));
        assert!(!test("protocol", "is https", "", None, false));
        assert!(!test("request", "was not modified", "", None, true));
        assert!(!test("URL", "is in target scope", "", None, false));
    }

    #[test]
    fn relationships_for() {
        let r = ProxyRule::relationships_for;
        assert_eq!(r("domain name", false), ["matches", "does not match"]);
        assert_eq!(r("request", true).len(), 6);
        assert_eq!(r("request", false), ["contains parameters", "does not contain parameters"]);
        assert_eq!(r("cookie", true)[2], "in response matches");
        assert_eq!(r("any header", false), ["matches", "does not match"]);
        assert_eq!(r("body", true)[3], "of response does not match");
        assert_eq!(r("URL", false), ["matches", "does not match", "is in target scope"]);
        assert_eq!(r("ip address", false), ["is in range", "is not in range"]);
        assert_eq!(r("protocol", false), ["is http", "is https"]);
        assert!(!ProxyRule::takes_condition("protocol") && ProxyRule::takes_condition("URL"));
    }
}
