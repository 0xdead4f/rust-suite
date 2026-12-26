//! Rules on headers: those that say what the server runs, those that ask a browser for protection and are missing or wrong,
//! and those with which a browser says where a request comes from.

mod kinds;

use std::sync::LazyLock;

use fancy_regex::Regex;

use super::Rule;
use crate::core::{Bytes, HttpService, JavaPattern, lenient_base64_decode, on_site, split_rows};
use crate::scanner::{Element, Exchange, Hit, Kind, Maturity, Severity, Threshold};
use kinds::*;

pub static RULES: &[Rule] = &[
    Rule { id: 10019, name: "Content-Type Header Missing", maturity: Maturity::Release, check: content_type },
    Rule { id: 10020, name: "Anti-clickjacking Header", maturity: Maturity::Release, check: anti_clickjacking },
    Rule { id: 10021, name: "X-Content-Type-Options Header Missing", maturity: Maturity::Release, check: content_type_options },
    Rule { id: 10034, name: "Heartbleed OpenSSL Vulnerability (Indicative)", maturity: Maturity::Release, check: heartbleed },
    Rule { id: 10035, name: "Strict-Transport-Security Header", maturity: Maturity::Release, check: strict_transport_security },
    Rule { id: 10036, name: "HTTP Server Response Header", maturity: Maturity::Release, check: server },
    Rule { id: 10037, name: "Server Leaks Information via \"X-Powered-By\" HTTP Response Header Field(s)", maturity: Maturity::Release, check: powered_by },
    Rule { id: 10039, name: "X-Backend-Server Header Information Leak", maturity: Maturity::Release, check: backend_server },
    Rule { id: 10052, name: "X-ChromeLogger-Data (XCOLD) Header Information Leak", maturity: Maturity::Release, check: chrome_logger },
    Rule { id: 10056, name: "X-Debug-Token Information Leak", maturity: Maturity::Release, check: debug_token },
    Rule { id: 10061, name: "X-AspNet-Version Response Header", maturity: Maturity::Release, check: asp_net_version },
    Rule { id: 10063, name: "Permissions Policy Header Not Set", maturity: Maturity::Beta, check: permissions_policy },
    Rule { id: 90004, name: "Insufficient Site Isolation Against Spectre Vulnerability", maturity: Maturity::Beta, check: site_isolation },
    Rule { id: 90005, name: "Fetch Metadata Request Headers", maturity: Maturity::Alpha, check: fetch_metadata },
];

const HSTS: &str = "Strict-Transport-Security";

fn pattern(re: &str) -> Regex {
    JavaPattern::compile(re, JavaPattern::CASE_INSENSITIVE).expect("static pattern")
}

fn starts_with(line: &str, name: &str) -> bool {
    line.get(..name.len()).is_some_and(|start| start.eq_ignore_ascii_case(name))
}

/// The lines of the response that start with `name`, those of longer names too, if it has a header of just that name.
fn lines(e: &Exchange, name: &str) -> Vec<String> {
    if e.header(name).is_none() {
        return Vec::new();
    }
    e.response.header_lines().into_iter().filter(|line| starts_with(line, name)).collect()
}

/// The first `<meta>` that is meant as this header.
fn meta<'a>(e: &'a Exchange, header: &str) -> Option<Element<'a>> {
    e.html().elements("meta").find(|m| m.attr("http-equiv").is_some_and(|v| v.eq_ignore_ascii_case(header)))
}

/// Some servers refuse with a status beyond 599, such as 999.
fn is_redirect_or_error(e: &Exchange) -> bool {
    e.status() >= 300
}

fn content_type(e: &Exchange, _: Threshold, hits: &mut Vec<Hit>) {
    if e.response.body().is_empty() {
        return;
    }
    let types = e.headers("Content-Type");
    if types.is_empty() {
        hits.push(CONTENT_TYPE_MISSING.hit().param("content-type"));
    }
    hits.extend(types.iter().filter(|t| t.is_empty()).map(|_| CONTENT_TYPE_EMPTY.hit().param("content-type")));
}

fn anti_clickjacking(e: &Exchange, threshold: Threshold, hits: &mut Vec<Hit>) {
    let low = threshold == Threshold::Low;
    if e.response.body().is_empty() || !e.is_text() || !low && (!e.is_html() || is_redirect_or_error(e)) {
        return;
    }
    let in_csp = e.headers("Content-Security-Policy").iter().any(|v| v.contains("frame-ancestors"));
    if in_csp && !low {
        return;
    }
    let mut raise = |kind: &'static Kind, evidence: &str| {
        let hit = kind.hit().param("x-frame-options").evidence(evidence);
        hits.push(if in_csp { Hit { risk: Severity::Low, ..hit.other(XFO_IN_CSP) } } else { hit });
    };
    let options = e.headers("X-Frame-Options");
    if options.is_empty() {
        raise(&XFO_MISSING, "");
    }
    for option in &options {
        let lower = option.to_lowercase();
        if !lower.contains("deny") && !lower.contains("sameorigin") {
            raise(&XFO_MALFORMED, option);
        }
    }
    if options.len() > 1 {
        raise(&XFO_MULTIPLE, "");
    }
    if let Some(meta) = meta(e, "X-Frame-Options") {
        raise(&XFO_META, meta.outer());
    }
}

fn content_type_options(e: &Exchange, threshold: Threshold, hits: &mut Vec<Hit>) {
    if e.response.body().is_empty() || threshold != Threshold::Low && is_redirect_or_error(e) {
        return;
    }
    let mut raise = |evidence: &str| hits.push(CONTENT_TYPE_OPTIONS.hit().param("x-content-type-options").evidence(evidence).other(CONTENT_TYPE_OPTIONS_OTHER));
    let options = e.headers("X-Content-Type-Options");
    if options.is_empty() {
        raise("");
    }
    for option in options.iter().filter(|o| !o.to_lowercase().contains("nosniff")) {
        raise(option);
    }
}

/// The version may have been patched without a new number, so this is only a hint.
fn heartbleed(e: &Exchange, _: Threshold, hits: &mut Vec<Hit>) {
    static OPENSSL: LazyLock<Regex> = LazyLock::new(|| pattern(r"Server:.*?(OpenSSL/([0-9.]+[a-z-0-9]+))"));
    const VULNERABLE: [&str; 11] = ["1.0.1-Beta1", "1.0.1-Beta2", "1.0.1-Beta3", "1.0.1", "1.0.1a", "1.0.1b", "1.0.1c", "1.0.1d", "1.0.1e", "1.0.1f", "1.0.2-beta"];
    for line in e.response.header_lines() {
        for found in OPENSSL.captures_iter(&line).flatten() {
            if VULNERABLE.iter().any(|v| v.eq_ignore_ascii_case(&found[2])) {
                let other = format!(
                    "{} is in use. Note however that the reported version could contain back-ported security fixes, and so the issue could be a false positive. This is common \
                    on Red Hat, for instance.",
                    &found[1]
                );
                hits.push(HEARTBLEED.hit().evidence(&found[1]).other(other));
                return;
            }
        }
    }
}

fn strict_transport_security(e: &Exchange, threshold: Threshold, hits: &mut Vec<Hit>) {
    let low = threshold == Threshold::Low;
    match e.headers(HSTS).as_slice() {
        [first, ..] if !e.is_https() => {
            if low {
                hits.push(HSTS_ON_PLAIN.hit().evidence(first));
            }
        }
        [] => {
            if e.is_https() && (low || !e.is_redirect() || !redirects_to_same_site(e)) {
                hits.push(HSTS_MISSING.hit());
            }
        }
        [value] => hits.extend(hsts_fault(value)),
        _ => hits.push(HSTS_MULTIPLE.hit()),
    }
    if let Some(name) = meta(e, HSTS).and_then(|m| m.attr("http-equiv")) {
        hits.push(HSTS_META.hit().evidence(name));
    }
}

/// The page it leads to is then the one to look at.
fn redirects_to_same_site(e: &Exchange) -> bool {
    e.header("Location").is_some_and(|to| {
        let start = to.split(['/', '?', '#']).next().unwrap_or_default();
        let relative = start.find(':').unwrap_or(0) == 0;
        relative || HttpService::parse(&to).is_some_and(|to| to.secure() && on_site(&e.service, &to))
    })
}

/// What is wrong with the one header there is.
fn hsts_fault(value: &str) -> Option<Hit> {
    static ZERO_MAX_AGE: LazyLock<Regex> = LazyLock::new(|| pattern(r#"\bmax-age\s*=\s*'*"*\s*0\s*"*'*\s*"#));
    static MAX_AGE: LazyLock<Regex> = LazyLock::new(|| pattern(r#"\bmax-age\s*=\s*'*"*\s*\s*\d+\s*"*'*\s*"#));
    static QUOTED_NAME: LazyLock<Regex> = LazyLock::new(|| pattern(r#"['+|"+]\s*max"#));
    if !value.chars().all(|c| matches!(c, ' '..='~')) {
        return Some(HSTS_MALFORMED_CONTENT.hit().evidence(HSTS));
    }
    if let Ok(Some(zero)) = ZERO_MAX_AGE.find(value) {
        return Some(HSTS_DISABLED.hit().evidence(zero.as_str()));
    }
    let has = |re: &Regex| re.is_match(value).unwrap_or(false);
    let kind = if !has(&MAX_AGE) {
        &HSTS_NO_MAX_AGE
    } else if has(&QUOTED_NAME) {
        &HSTS_MALFORMED_MAX_AGE
    } else {
        return None;
    };
    Some(kind.hit().evidence(value))
}

fn server(e: &Exchange, threshold: Threshold, hits: &mut Vec<Hit>) {
    static VERSION: LazyLock<Regex> = LazyLock::new(|| pattern(r"\d+\.\d+(?:\.\d+)?"));
    for value in e.headers("Server") {
        if VERSION.is_match(&value).unwrap_or(false) {
            hits.push(SERVER_VERSION.hit().evidence(value));
        } else if threshold == Threshold::Low {
            hits.push(SERVER_NAMED.hit().evidence(value));
        }
    }
}

fn powered_by(e: &Exchange, _: Threshold, hits: &mut Vec<Hit>) {
    if let [first, others @ ..] = lines(e, "X-Powered-By").as_slice() {
        let mut other = String::new();
        if !others.is_empty() {
            other = format!("The following X-Powered-By headers were also found:\n{}\r\n", others.join("\r\n"));
        }
        hits.push(POWERED_BY.hit().evidence(first).other(other));
    }
}

fn backend_server(e: &Exchange, _: Threshold, hits: &mut Vec<Hit>) {
    hits.extend(e.headers("X-Backend-Server").into_iter().map(|value| BACKEND_SERVER.hit().evidence(value)));
}

fn chrome_logger(e: &Exchange, _: Threshold, hits: &mut Vec<Hit>) {
    for value in ["X-ChromeLogger-Data", "X-ChromePhp-Data"].iter().flat_map(|name| e.headers(name)) {
        let other = match lenient_base64_decode(&value) {
            Some(log) => format!("The following represents an attempt to base64 decode the value:\n{}", String::from_utf8_lossy(&log)),
            None => format!("Header value could not be base64 decoded: {value}"),
        };
        hits.push(CHROME_LOGGER.hit().evidence(value).other(other));
    }
}

/// The header with the link says more, so it goes first.
fn debug_token(e: &Exchange, _: Threshold, hits: &mut Vec<Hit>) {
    let line = ["X-Debug-Token-Link", "X-Debug-Token"].iter().find_map(|name| lines(e, name).into_iter().next());
    hits.extend(line.map(|line| DEBUG_TOKEN.hit().evidence(line).other(DEBUG_TOKEN_OTHER)));
}

fn asp_net_version(e: &Exchange, _: Threshold, hits: &mut Vec<Hit>) {
    for version in ["X-AspNet-Version", "X-AspNetMvc-Version"].iter().filter_map(|name| e.header(name)) {
        hits.push(ASP_NET_VERSION.hit().evidence(version).other("An attacker can use this information to exploit known vulnerabilities."));
    }
}

fn permissions_policy(e: &Exchange, threshold: Threshold, hits: &mut Vec<Hit>) {
    if !e.is_html() && !e.is_javascript() || e.is_redirect() && threshold != Threshold::Low {
        return;
    }
    if e.header("Feature-Policy").is_some() {
        hits.push(PERMISSIONS_POLICY_DEPRECATED.hit().evidence("Feature-Policy"));
    } else if e.header("Permissions-Policy").is_none() {
        hits.push(PERMISSIONS_POLICY_MISSING.hit());
    }
}

fn site_isolation(e: &Exchange, _: Threshold, hits: &mut Vec<Hit>) {
    // An error page is not a resource that needs protection.
    if !e.is_success() {
        return;
    }
    let mut judge = |kind: &'static Kind, header: &str, isolating: &[&str]| {
        let values = e.headers(header);
        if values.is_empty() {
            hits.push(kind.hit().param(header));
        }
        for directive in values.iter().flat_map(|v| split_rows(v, ";")).map(Bytes::trim) {
            if !directive.starts_with("report-to") && !isolating.iter().any(|i| i.eq_ignore_ascii_case(directive)) {
                hits.push(kind.hit().param(header).evidence(directive));
            }
        }
    };
    // With CORS the server has said who may read it.
    if !e.response.header_lines().iter().any(|line| starts_with(line, "Access-Control-Allow-")) {
        judge(&CORP, "Cross-Origin-Resource-Policy", &["same-origin", "cross-origin"]);
    }
    if e.headers("Content-Type").iter().any(|t| t.starts_with("text/html") || t.starts_with("application/xml")) {
        judge(&COEP, "Cross-Origin-Embedder-Policy", &["require-corp", "credentialless"]);
        judge(&COOP, "Cross-Origin-Opener-Policy", &["same-origin"]);
    }
}

fn fetch_metadata(e: &Exchange, _: Threshold, hits: &mut Vec<Hit>) {
    const DESTINATIONS: &[&str] = &[
        "audio",
        "audioworklet",
        "document",
        "embed",
        "empty",
        "font",
        "frame",
        "iframe",
        "image",
        "manifest",
        "object",
        "paintworklet",
        "report",
        "script",
        "serviceworker",
        "sharedworker",
        "style",
        "track",
        "video",
        "worker",
        "xslt",
    ];
    let mut judge = |header: &str, missing: &'static Kind, invalid: &'static Kind, valid: &[&str]| match e.request.header(header) {
        None => hits.push(missing.hit().param(header)),
        Some(value) if !valid.contains(&value.as_str()) => hits.push(invalid.hit().param(header).evidence(value)),
        Some(_) => {}
    };
    judge("Sec-Fetch-Site", &FETCH_SITE_MISSING, &FETCH_SITE_INVALID, &["same-origin", "same-site", "cross-site", "none"]);
    judge("Sec-Fetch-Mode", &FETCH_MODE_MISSING, &FETCH_MODE_INVALID, &["cors", "no-cors", "navigate", "same-origin", "websocket"]);
    judge("Sec-Fetch-Dest", &FETCH_DEST_MISSING, &FETCH_DEST_INVALID, DESTINATIONS);
    judge("Sec-Fetch-User", &FETCH_USER_MISSING, &FETCH_USER_INVALID, &["?1"]);
}

#[cfg(test)]
mod tests {
    use super::Threshold::{High, Low, Medium};
    use super::*;
    use crate::scanner::Confidence;
    use crate::scanner::passive::testing::{exchange, hits_at};

    const HTTPS: &str = "GET https://example.com/test/ HTTP/1.1";
    const HTTP: &str = "GET http://example.com/test/ HTTP/1.1";
    const GET: &str = "GET / HTTP/1.1";
    const HTML: &str = "Content-Type: text/html;charset=ISO-8859-1";

    /// `response` may leave out its status line when that is 200.
    fn hits(id: u32, threshold: Threshold, request: &str, response: &str) -> Vec<Hit> {
        let whole = if response.starts_with("HTTP/") { response.to_string() } else { format!("HTTP/1.1 200 OK\n{response}") };
        hits_at(RULES.iter().find(|r| r.id == id).unwrap(), threshold, request, whole.trim_end())
    }

    /// The threshold, the response, and the kinds that it raises with their evidence.
    type Case<'a> = (Threshold, &'a str, &'a [(&'a str, &'a str)]);

    fn check(id: u32, request: &str, cases: &[Case]) {
        for (threshold, response, expected) in cases {
            let hits = hits(id, *threshold, request, response);
            assert_eq!(hits.iter().map(|h| (h.kind.id, h.evidence.as_str())).collect::<Vec<_>>(), *expected, "{threshold:?} {response}");
        }
    }

    #[test]
    fn rules_have_the_names_that_zap_gives_them() {
        let name = |id| RULES.iter().find(|r| r.id == id).map(|r| r.name);
        assert_eq!((name(10035), name(10036)), (Some("Strict-Transport-Security Header"), Some("HTTP Server Response Header")));
    }

    #[test]
    fn a_page_says_what_type_it_is() {
        check(
            10019,
            HTTPS,
            &[
                (Medium, "Content-Type:", &[]),
                (Medium, "", &[]),
                (Medium, "Content-Type: text/html;charset=ISO-8859-1\n\n<html></html>", &[]),
                (Medium, "Content-Type:\n\n<html></html>", &[("10019-2", "")]),
                (Medium, "Server: Apache-Coyote/1.1\n\n<html></html>", &[("10019-1", "")]),
            ],
        );
        let missing = &hits(10019, Medium, HTTPS, "\n<html></html>")[0];
        let empty = &hits(10019, Medium, HTTPS, "Content-Type: \n\n<html></html>")[0];
        assert_eq!((&*missing.name, &*empty.name, &*missing.param), ("Content-Type Header Missing", "Content-Type Header Empty", "content-type"));
    }

    #[test]
    fn a_page_says_who_may_frame_it() {
        const META: &str = "<meta http-equiv=\"X-Frame-Options\" content=\"DENY\">";
        const CSP: &str = "Content-Security-Policy: default-src 'self'; frame-ancestors 'none'";
        const MISSING: &[(&str, &str)] = &[("10020-1", "")];
        let html = |headers: &str| format!("{headers}\n{HTML}\n\n<html></html>").trim_start().to_string();
        let error = format!("HTTP/1.1 401 Unauthorized\n{HTML}\n\n<html></html>");
        let redirect = format!("HTTP/1.1 302 Found\n{HTML}\n\n<html></html>");
        let text = "Content-Type: text/plain;charset=ISO-8859-1\n\nBlah";
        let text_error = format!("HTTP/1.1 401 Unauthorized\n{text}");
        let bad = html(&format!("{CSP}\nX-Frame-Options: BAD"));
        check(
            10020,
            HTTP,
            &[
                (Medium, &html("X-Frame-Options: DENY"), &[]),
                (Medium, &html("X-Frame-Options: deny"), &[]),
                (Medium, &html("X-Frame-Options: dEnY"), &[]),
                (Medium, &html("X-Frame-Options: SAMEORIGIN"), &[]),
                (Medium, &html("X-Frame-Options: ALLOW-FROM https://www.anotherdomain.com/"), &[("10020-4", "ALLOW-FROM https://www.anotherdomain.com/")]),
                (Medium, &html("X-Frame-Options: STUFF"), &[("10020-4", "STUFF")]),
                (Medium, &html("X-Frame-Options: DENY\nX-Frame-Options: SAMEORIGIN"), &[("10020-2", "")]),
                (Medium, &html(""), MISSING),
                (Medium, HTML, &[]),
                (Low, &error, MISSING),
                (Medium, &error, &[]),
                (High, &error, &[]),
                (Low, &redirect, MISSING),
                (Medium, &redirect, &[]),
                (Low, text, MISSING),
                (Medium, text, &[]),
                (Medium, &text_error, &[]),
                (High, &text_error, &[]),
                (Low, "Content-Type: image/png\n\nPNG", &[]),
                (Medium, &format!("{HTML}\n\n<html>{META}</html>"), &[("10020-1", ""), ("10020-3", META)]),
                (Medium, &format!("X-Frame-Options: DENY\n{HTML}\n\n<html>{META}</html>"), &[("10020-3", META)]),
                (Medium, &html("Content-Security-Policy: default-src 'self';"), MISSING),
                (Medium, &html(CSP), &[]),
                (Medium, &html(&format!("{CSP}\nX-Frame-Options: DENY")), &[]),
                (Low, &bad, &[("10020-4", "BAD")]),
                (Medium, &bad, &[]),
                (High, &bad, &[]),
            ],
        );
        for (response, risk, other) in [(html(""), Severity::Medium, ""), (bad, Severity::Low, XFO_IN_CSP)] {
            let hit = &hits(10020, Low, HTTP, &response)[0];
            assert_eq!((hit.risk, hit.confidence, &*hit.param, &*hit.other), (risk, Confidence::Firm, "x-frame-options", other));
        }
    }

    #[test]
    fn a_page_forbids_to_guess_its_type() {
        let page = |headers: &str| format!("{headers}\n{HTML}\n\n<html></html>");
        let (absent, redirect, error) = (page("Server: x"), page("HTTP/1.1 301 Moved Permanently\nLocation: http://www.example.org/test2"), page("HTTP/1.1 500 Oops"));
        check(
            10021,
            HTTPS,
            &[
                (Medium, &page("X-Content-Type-Options: nosniff"), &[]),
                (Medium, &page("X-Content-Type-Options: NOSNIFF"), &[]),
                (Medium, &absent, &[("10021", "")]),
                (Medium, HTML, &[]),
                (Medium, &page("X-Content-Type-Options: sniff"), &[("10021", "sniff")]),
                (Low, &redirect, &[("10021", "")]),
                (Medium, &redirect, &[]),
                (High, &redirect, &[]),
                (Low, &error, &[("10021", "")]),
                (Medium, &error, &[]),
                (Medium, &page("HTTP/1.1 999 Request denied"), &[]),
            ],
        );
        let hit = &hits(10021, Medium, HTTPS, &absent)[0];
        assert_eq!((&*hit.param, &*hit.other), ("x-content-type-options", CONTENT_TYPE_OPTIONS_OTHER));
    }

    #[test]
    fn an_openssl_with_heartbleed_is_known_by_its_version() {
        check(
            10034,
            HTTPS,
            &[
                (Medium, "", &[]),
                (Medium, "Server: Apache/2.4.1 (OpenSSL/1.1.1)", &[]),
                (Medium, "Server: Apache/2.4.1", &[]),
                (Medium, "X: OpenSSL/1.0.1", &[]),
                (Medium, "Server: Apache-Coyote/1.1 (openssl/1.0.1-beta1)", &[("10034", "openssl/1.0.1-beta1")]),
                (Medium, "Server: Apache-Coyote/1.1 (openssl/1.0.1)\nServer: Apache-Coyote/1.1 (OpenSSL/1.1.1)", &[("10034", "openssl/1.0.1")]),
                (Medium, "Server: Apache-Coyote/1.1 (OpenSSL/1.1.1)\nServer: Apache-Coyote/1.1 (openssl/1.0.1)", &[("10034", "openssl/1.0.1")]),
            ],
        );
        for version in ["1.0.1-Beta1", "1.0.1-Beta2", "1.0.1-Beta3", "1.0.1", "1.0.1a", "1.0.1b", "1.0.1c", "1.0.1d", "1.0.1e", "1.0.1f", "1.0.2-beta"] {
            let software = format!("OpenSSL/{version}");
            let hits = hits(10034, Medium, HTTPS, &format!("Server: Apache-Coyote/1.1 ({software})"));
            let [hit] = hits.as_slice() else { panic!("{version}: {hits:?}") };
            assert_eq!((hit.risk, hit.confidence, hit.kind.cwe, hit.kind.wasc, &hit.evidence), (Severity::High, Confidence::Tentative, 119, 20, &software));
            assert!(hit.other.starts_with(&format!("{software} is in use. Note ")) && hit.other.ends_with("This is common on Red Hat, for instance."), "{}", hit.other);
        }
    }

    #[test]
    fn a_site_asks_for_https_only() {
        const MISSING: &[(&str, &str)] = &[("10035-1", "")];
        const YEAR: &str = "Strict-Transport-Security: max-age=31536000";
        const META: &str = "<html><meta http-equiv=\"Strict-Transport-Security\" content=\"max-age=31536000\" /></html>";
        let curly = format!("{YEAR}\u{201d}");
        let to = |location: &str| format!("HTTP/1.1 301 Moved\nLocation: {location}");
        check(
            10035,
            HTTPS,
            &[
                (Medium, "", MISSING),
                (Medium, "Strict-Transport-Security: max-age=86400", &[]),
                (Medium, "Strict-Transport-Security: max-age=\"86400\"; includeSubDomains", &[]),
                (Medium, &format!("Strict-Transport-Security: max-age=86400\n{YEAR}"), &[("10035-3", "")]),
                (Medium, "Strict-Transport-Security: max-age=0", &[("10035-2", "max-age=0")]),
                (Medium, "Strict-Transport-Security: includeSubDomains; Max-Age = \"0\"", &[("10035-2", "Max-Age = \"0\"")]),
                (Medium, "Strict-Transport-Security:", &[("10035-5", "")]),
                (Medium, "Strict-Transport-Security: max-age=x", &[("10035-5", "max-age=x")]),
                (Medium, &curly, &[("10035-8", "Strict-Transport-Security")]),
                (Medium, "Strict-Transport-Security: \"max-age=84600\"", &[("10035-7", "\"max-age=84600\"")]),
                (Medium, &format!("{YEAR}\n\n{META}"), &[("10035-6", "Strict-Transport-Security")]),
                (Medium, &to("https://example.com/default/"), &[]),
                (Low, &to("https://example.com/default/"), MISSING),
                (Medium, &to("/default/"), &[]),
                (Low, &to("/default/"), MISSING),
                (Medium, &to("next?to=http://other.com/"), &[]),
                (Medium, &to("https://other.com/default/"), MISSING),
                (Medium, &to("https://example.com:8443/"), MISSING),
                (Medium, &to("http://example.com/default/"), MISSING),
                (Medium, "HTTP/1.1 301 Moved", MISSING),
            ],
        );
        check(10035, HTTP, &[(Medium, "", &[]), (Low, "", &[]), (Medium, YEAR, &[]), (Low, YEAR, &[("10035-4", "max-age=31536000")])]);
        let risk = |request, response| hits(10035, Low, request, response).iter().map(|h| (h.risk, h.confidence)).collect::<Vec<_>>();
        assert_eq!((risk(HTTPS, ""), risk(HTTP, YEAR)), (vec![(Severity::Low, Confidence::Certain)], vec![(Severity::Info, Confidence::Certain)]));
    }

    #[test]
    fn a_server_names_itself_and_its_version() {
        for version in ["Apache/2.4.1 (Unix)", "nginx/1.21.6", "Microsoft-IIS/10.0", "openresty/1.21.4.1", "Jetty(9.4.z-SNAPSHOT)"] {
            check(10036, HTTP, &[(Medium, &format!("Server: {version}"), &[("10036-2", version)])]);
        }
        for name in ["Apache", "AmazonS3", "CDN77-Turbo", "ECS (dcb/7F5B)"] {
            let header = format!("Server: {name}");
            check(10036, HTTP, &[(Medium, &header, &[]), (Low, &header, &[("10036-1", name)])]);
        }
        check(10036, HTTP, &[(Medium, "", &[]), (Low, "", &[])]);
        let risk = |server| hits(10036, Low, HTTP, server)[0].risk;
        assert_eq!((risk("Server: Apache"), risk("Server: Apache/2.4.1")), (Severity::Info, Severity::Low));
    }

    #[test]
    fn a_framework_names_itself_once_or_more() {
        for (headers, evidence, other) in [
            ("X-Powered-By: Servlet/3.0", "X-Powered-By: Servlet/3.0", ""),
            (
                "X-Powered-By: PHP/5.4\nX-Powered-By: Servlet/3.0\nX-Powered-By: ASP.NET",
                "X-Powered-By: PHP/5.4",
                "The following X-Powered-By headers were also found:\nX-Powered-By: Servlet/3.0\r\nX-Powered-By: ASP.NET\r\n",
            ),
            ("X-Powered-By: PHP/5.4\nx-pOwEReD-bY: Servlet/3.0", "X-Powered-By: PHP/5.4", "The following X-Powered-By headers were also found:\nx-pOwEReD-bY: Servlet/3.0\r\n"),
        ] {
            let hits = hits(10037, Medium, HTTPS, &format!("Server: Apache-Coyote/1.1\n{headers}"));
            assert_eq!(hits.iter().map(|h| (h.evidence.as_str(), h.other.as_str())).collect::<Vec<_>>(), [(evidence, other)]);
        }
        check(10037, HTTPS, &[(Medium, "Server: Apache-Coyote/1.1", &[])]);
    }

    #[test]
    fn headers_give_away_what_is_behind_the_site() {
        const HOST: &str = "developer1.webapp.scl3.mozilla.com";
        check(10039, HTTP, &[(Medium, "", &[]), (Medium, &format!("X-Backend-Server: {HOST}"), &[("10039", HOST)])]);
        check(
            10061,
            HTTP,
            &[
                (Medium, "X-AspNet-Version: 1/1.1\nX-XSS-Protection: 0", &[("10061", "1/1.1")]),
                (Medium, "X-AspNetMvc-Version: 1/1.1\nX-XSS-Protection: 0", &[("10061", "1/1.1")]),
                (Medium, "dummy: 1/1.1\nX-XSS-Protection: 0", &[]),
            ],
        );
    }

    #[test]
    fn a_debug_token_is_raised_once_and_its_link_first() {
        const LINK: &str = "X-Debug-Token-Link: https://www.example.com/_profiler/9687e6";
        check(
            10056,
            HTTPS,
            &[
                (Medium, "Server: Apache-Coyote/1.1", &[]),
                (Medium, "X-Debug-Token: 9687e6", &[("10056", "X-Debug-Token: 9687e6")]),
                (Medium, "X-Debug-Token-Link: /_profiler/97b958", &[("10056", "X-Debug-Token-Link: /_profiler/97b958")]),
                (Medium, &format!("X-Debug-Token: 9687e6\n{LINK}"), &[("10056", LINK)]),
            ],
        );
    }

    #[test]
    fn a_chrome_log_is_decoded() {
        const LOG: &str = "eyJ2ZXJzaW9uIjoiNC4wIiwiY29sdW1ucyI6WyJsYWJlbCIsImxvZyIsImJhY2t0cmFjZSIsInR5cGUiXSwicm93cyI6W1sicmVxdWVzdCIsIk1hdGNoZWQgcm91dGUgXCJhcHBfc2VjdXJpdHlfbG\
            9naW5cIiAocGFyYW1ldGVyczogXCJfY29udHJvbGxlclwiOiBcIkJhY2tFbmRcXEFwcEJ1bmRsZVxcQ29udHJvbGxlclxcU2VjdXJpdHlDb250cm9sbGVyOjpsb2dpbkFjdGlvblwiLCBcIl9yb3V0\
            ZVwiOiBcImFwcF9zZWN1cml0eV9sb2dpblwiKSIsInVua25vd24iLCJpbmZvIl0sWyJzZWN1cml0eSIsIlBvcHVsYXRlZCBTZWN1cml0eUNvbnRleHQgd2l0aCBhbiBhbm9ueW1vdXMgVG9rZW4iLC\
            J1bmtub3duIiwiaW5mbyJdXSwicmVxdWVzdF91cmkiOiJcL2xvZ2luIn0=";
        assert_eq!(hits(10052, Medium, HTTP, "\nSome text <h1>Some Title Element</h1>"), []);
        for name in ["X-ChromeLogger-Data", "X-ChromePhp-Data"] {
            let hits = hits(10052, Medium, HTTP, &format!("{name}: {LOG}"));
            let [hit] = hits.as_slice() else { panic!("{name}: {hits:?}") };
            assert_eq!(hit.evidence, LOG);
            let start = "The following represents an attempt to base64 decode the value:\n{\"version\":\"4.0\",\"columns\":[";
            assert!(hit.other.starts_with(start) && hit.other.ends_with(r#""request_uri":"\/login"}"#), "{}", hit.other);
        }
        let broken = Bytes::str(format!("\u{ea}{LOG}").as_bytes());
        let hit = &hits(10052, Medium, HTTP, &format!("X-ChromePhp-Data: \u{ea}{LOG}"))[0];
        assert_eq!((&hit.evidence, &hit.other), (&broken, &format!("Header value could not be base64 decoded: {broken}")));
    }

    #[test]
    fn a_page_says_which_features_it_uses() {
        const MISSING: &[(&str, &str)] = &[("10063-1", "")];
        const MOVED: &str = "HTTP/1.1 301 Moved Permanently\nContent-Type: text/html";
        check(
            10063,
            HTTP,
            &[
                (Medium, "Content-Type: text/html", MISSING),
                (Medium, "Content-Type: text/javascript", MISSING),
                (Medium, "Content-Type: application/json", &[]),
                (Medium, "Permissions-Policy: vibrate 'none'\nContent-Type: text/HTML", &[]),
                (Medium, "Feature-Policy: vibrate 'none'\nContent-Type: text/HTML", &[("10063-2", "Feature-Policy")]),
                (Medium, MOVED, &[]),
                (Low, MOVED, MISSING),
            ],
        );
        check(10063, "GET http://example.com/a.js?b HTTP/1.1", &[(Medium, "Content-Type: application/json", MISSING)]);
    }

    #[test]
    fn a_page_is_isolated_from_other_sites() {
        // The headers for what may read it, what it may load and what may open it, `-` for one that is not there.
        let response = |first: &str, policies: [&str; 3]| {
            let names = ["Cross-Origin-Resource-Policy", "Cross-Origin-Embedder-Policy", "Cross-Origin-Opener-Policy"];
            let headers = names.iter().zip(policies).filter(|(_, value)| *value != "-").map(|(name, value)| format!("\n{name}: {value}"));
            format!("{first}{}", headers.collect::<String>())
        };
        let (ok, html, xml) = ("HTTP/1.1 200 OK", "Content-Type: text/html; charset=iso-8859-1", "Content-Type: application/xml");
        let (corp, corep, coop) = ("same-origin", "require-corp", "same-origin");
        for (first, policies, expected) in [
            (ok, ["-"; 3], &[("90004-1", "")][..]),
            (ok, [corp, corep, coop], &[]),
            ("HTTP/1.1 400 OK", [corp, corep, coop], &[]),
            ("HTTP/1.1 400 OK\nContent-Type: text/html", ["-"; 3], &[]),
            ("HTTP/1.1 500 Internal Server Error", ["-"; 3], &[]),
            (html, ["-"; 3], &[("90004-1", ""), ("90004-2", ""), ("90004-3", "")]),
            (ok, ["-", corep, coop], &[("90004-1", "")]),
            (ok, ["same-site", corep, coop], &[("90004-1", "same-site")]),
            (ok, ["unexpected", corep, coop], &[("90004-1", "unexpected")]),
            (ok, ["same-SITE", corep, coop], &[("90004-1", "same-SITE")]),
            (ok, ["cross-origin", corep, coop], &[]),
            ("Access-Control-Allow-Origin: *", ["-", corep, coop], &[]),
            ("access-control-allow-origin: *", ["-", corep, coop], &[]),
            (xml, [corp, "-", coop], &[("90004-2", "")]),
            (html, [corp, "unsafe-none", coop], &[("90004-2", "unsafe-none")]),
            (html, [corp, "require-corp", coop], &[]),
            (html, [corp, "credentialless", coop], &[]),
            (html, [corp, corep, "-"], &[("90004-3", "")]),
            (html, [corp, corep, "same-origin-allow-popups"], &[("90004-3", "same-origin-allow-popups")]),
            ("Content-Type: application/json", [corp, "-", "-"], &[]),
            (ok, [corp, "-", "-"], &[]),
            (html, [";", "require-corp;;", "same-origin; ;"], &[("90004-3", "")]),
            (html, ["same-origin;report-to=\"corp\"", "require-corp;report-to=\"coep\"", "same-origin; report-to=\"coop\";"], &[]),
        ] {
            check(90004, GET, &[(Medium, &response(first, policies), expected)]);
        }
        let hits = hits(90004, Medium, GET, html);
        assert_eq!(hits.iter().map(|h| h.param.as_str()).collect::<Vec<_>>(), ["Cross-Origin-Resource-Policy", "Cross-Origin-Embedder-Policy", "Cross-Origin-Opener-Policy"]);
    }

    #[test]
    fn a_browser_says_where_a_request_comes_from() {
        let valid = [("Sec-Fetch-Site", "same-origin"), ("Sec-Fetch-Mode", "navigate"), ("Sec-Fetch-Dest", "audio"), ("Sec-Fetch-User", "?1")];
        let found = |headers: &[(&str, &str)]| {
            let request = headers.iter().fold(GET.to_string(), |request, (name, value)| format!("{request}\n{name}: {value}"));
            hits(90005, Medium, &request, "").into_iter().map(|h| (h.kind.id, h.param, h.evidence)).collect::<Vec<_>>()
        };
        for (i, (invalid, missing_id, invalid_id)) in
            [("same", "90005-1", "90005-5"), ("socket", "90005-2", "90005-6"), ("doc", "90005-3", "90005-7"), ("none", "90005-4", "90005-8")].into_iter().enumerate()
        {
            let name = valid[i].0.to_string();
            let mut headers = valid.to_vec();
            headers[i].1 = invalid;
            assert_eq!(found(&headers), [(invalid_id, name.clone(), invalid.to_string())]);
            headers.remove(i);
            assert_eq!(found(&headers), [(missing_id, name, String::new())]);
        }
        assert_eq!(found(&valid), []);
        assert_eq!(found(&valid.map(|(name, value)| (name.to_lowercase(), value)).each_ref().map(|(name, value)| (name.as_str(), *value))), []);
    }

    #[test]
    fn hostile_headers_are_read_in_no_time() {
        let started = std::time::Instant::now();
        let names = ["Server", HSTS, "X-Powered-By", "X-ChromeLogger-Data", "Cross-Origin-Opener-Policy", "X-Frame-Options", "Location", "\u{e9}"];
        for part in ["Server:", "OpenSSL/1", "1.", "max-age=", "max-age='\" ", " ", "'", "' \"", ";", "\u{20ac}", "=", ":"] {
            let value = format!("max-age={}x", part.repeat(10_000));
            let headers: String = names.iter().map(|name| format!("\n{name}: {value}")).collect();
            for (threshold, status) in [(Low, "200 OK"), (Medium, "302 Found")] {
                let e = exchange(GET, &format!("HTTP/1.1 {status}\n{HTML}{headers}\n\n<meta http-equiv='"));
                for rule in RULES {
                    (rule.check)(&e, threshold, &mut Vec::new());
                }
            }
        }
        for rule in RULES {
            hits_at(rule, Low, "", "");
        }
        assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());
    }
}
