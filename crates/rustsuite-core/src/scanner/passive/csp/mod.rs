//! The policy that says where a page may get things from, and whether caches may keep it.

mod caching;
mod policy;

use std::collections::HashSet;

use self::policy::{Level, Notice, Policy, RESOURCES, SCRIPT, STYLE};
use super::Rule;
use crate::scanner::{Confidence, Exchange, Hit, Html, Kind, Maturity, Severity, Threshold};

pub static RULES: &[Rule] = &[
    Rule { id: 10015, name: "Re-examine Cache-control Directives", maturity: Maturity::Release, check: caching::cache_control },
    Rule { id: 10038, name: "Content Security Policy (CSP) Header Not Set", maturity: Maturity::Release, check: missing },
    Rule { id: 10049, name: "Content Cacheability", maturity: Maturity::Beta, check: caching::cacheable },
    Rule { id: 10050, name: "Retrieved from Cache", maturity: Maturity::Release, check: caching::from_cache },
    Rule { id: 10055, name: "CSP", maturity: Maturity::Release, check: weak },
];

const HEADER: &str = "content-security-policy";
const X_HEADER: &str = "X-Content-Security-Policy";
const WEBKIT_HEADER: &str = "X-WebKit-CSP";

static MISSING: Kind = Kind {
    id: "10038-1",
    name: "Content Security Policy (CSP) Header Not Set",
    risk: Severity::Medium,
    confidence: Confidence::Certain,
    description: "Content Security Policy (CSP) is an added layer of security that helps to detect and mitigate certain types of attacks, including Cross Site Scripting (XSS) and data injection attacks. These attacks are used for everything from data theft to site defacement or distribution of malware. CSP provides a set of standard HTTP headers that allow website owners to declare approved sources of content that browsers should be allowed to load on that page \u{2014} covered types are JavaScript, CSS, HTML frames, fonts, images and embeddable objects such as Java applets, ActiveX, audio and video files.",
    solution: "Ensure that your web server, application server, load balancer, etc. is configured to set the Content-Security-Policy header.",
    references: &[
        "https://developer.mozilla.org/en-US/docs/Web/HTTP/Guides/CSP",
        "https://cheatsheetseries.owasp.org/cheatsheets/Content_Security_Policy_Cheat_Sheet.html",
        "https://www.w3.org/TR/CSP/",
        "https://w3c.github.io/webappsec-csp/",
        "https://web.dev/articles/csp",
        "https://caniuse.com/#feat=contentsecuritypolicy",
        "https://content-security-policy.com/",
    ],
    cwe: 693,
    wasc: 15,
};
static OBSOLETE: Kind = Kind {
    id: "10038-2",
    name: "Obsolete Content Security Policy (CSP) Header Found",
    risk: Severity::Info,
    description: "The \"X-Content-Security-Policy\" and \"X-WebKit-CSP\" headers are no longer recommended.",
    ..MISSING
};
static REPORT_ONLY: Kind = Kind {
    id: "10038-3",
    name: "Content Security Policy (CSP) Report-Only Header Found",
    risk: Severity::Info,
    description: "The response contained a Content-Security-Policy-Report-Only header, this may indicate a work-in-progress implementation, or an oversight in promoting pre-Prod to Prod, etc.\n\nContent Security Policy (CSP) is an added layer of security that helps to detect and mitigate certain types of attacks, including Cross Site Scripting (XSS) and data injection attacks. These attacks are used for everything from data theft to site defacement or distribution of malware. CSP provides a set of standard HTTP headers that allow website owners to declare approved sources of content that browsers should be allowed to load on that page \u{2014} covered types are JavaScript, CSS, HTML frames, fonts, images and embeddable objects such as Java applets, ActiveX, audio and video files.",
    references: &["https://www.w3.org/TR/CSP2/", "https://w3c.github.io/webappsec-csp/", "https://caniuse.com/#feat=contentsecuritypolicy", "https://content-security-policy.com/"],
    ..MISSING
};

const fn kind(id: &'static str, name: &'static str) -> Kind {
    Kind {
        id,
        name,
        risk: Severity::Medium,
        confidence: Confidence::Certain,
        description: "Content Security Policy (CSP) is an added layer of security that helps to detect and mitigate certain types of attacks. Including (but not limited to) Cross Site Scripting (XSS), and data injection attacks. These attacks are used for everything from data theft to site defacement or distribution of malware. CSP provides a set of standard HTTP headers that allow website owners to declare approved sources of content that browsers should be allowed to load on that page \u{2014} covered types are JavaScript, CSS, HTML frames, fonts, images and embeddable objects such as Java applets, ActiveX, audio and video files.",
        solution: "Ensure that your web server, application server, load balancer, etc. is properly configured to set the Content-Security-Policy header.",
        references: &[
            "https://www.w3.org/TR/CSP/",
            "https://caniuse.com/#search=content+security+policy",
            "https://content-security-policy.com/",
            "https://github.com/HtmlUnit/htmlunit-csp",
            "https://web.dev/articles/csp#resource-options",
        ],
        cwe: 693,
        wasc: 15,
    }
}

static X_CSP: Kind = Kind { risk: Severity::Low, ..kind("10055-1", "CSP: X-Content-Security-Policy") };
static WEBKIT_CSP: Kind = Kind { risk: Severity::Low, ..kind("10055-2", "CSP: X-WebKit-CSP") };
static NOTICES: Kind = Kind { risk: Severity::Low, ..kind("10055-3", "CSP: Notices") };
static WILDCARD: Kind = kind("10055-4", "CSP: Wildcard Directive");
static INLINE_SCRIPT: Kind = kind("10055-5", "CSP: script-src unsafe-inline");
static INLINE_STYLE: Kind = kind("10055-6", "CSP: style-src unsafe-inline");
static HASHED_SCRIPT: Kind = Kind {
    references: &["https://www.w3.org/TR/CSP3/#unsafe-hashes-usage", "https://content-security-policy.com/examples/allow-inline-script/"],
    ..kind("10055-7", "CSP: script-src unsafe-hashes")
};
static HASHED_STYLE: Kind = Kind {
    references: &["https://www.w3.org/TR/CSP3/#unsafe-hashes-usage", "https://content-security-policy.com/examples/allow-inline-style/"],
    ..kind("10055-8", "CSP: style-src unsafe-hashes")
};
static MALFORMED: Kind = kind("10055-9", "CSP: Malformed Policy (Non-ASCII)");
static EVAL: Kind = kind("10055-10", "CSP: script-src unsafe-eval");
static MISPLACED: Kind = Kind {
    description: "The policy specified via meta element contains either or both the sandbox or frame-ancestors directive, which are not permitted inside meta CSP definitions.",
    ..kind("10055-11", "CSP: Meta Policy Invalid Directive")
};
static NO_FALLBACK: Kind = Kind {
    description: "The Content Security Policy fails to define one of the directives that has no fallback. Missing/excluding them is the same as allowing anything.",
    ..kind("10055-13", "CSP: Failure to Define Directive with No Fallback")
};
static WASM_EVAL: Kind = Kind { risk: Severity::Info, ..kind("10055-14", "CSP: script-src wasm-unsafe-eval") };

const COMMAS: &str = "A meta element's Content-Security-Policy contained commas. Browsers handle these differently: Chromium based browsers (and, it is believed, Safari) split the content on commas into separate policies, as was done for this analysis, while Firefox treats the whole content as a single policy. The effective policy may therefore differ between browsers.";

/// What each `<meta http-equiv="Content-Security-Policy">` has as its `http-equiv` and its content.
fn metas(html: &Html) -> impl Iterator<Item = (String, Option<String>)> {
    html.elements("meta").filter_map(|m| Some((m.attr("http-equiv").filter(|name| name.eq_ignore_ascii_case(HEADER))?, m.attr("content"))))
}

fn missing(e: &Exchange, threshold: Threshold, hits: &mut Vec<Hit>) {
    // Only pages are bound by a policy, but a low threshold looks at everything.
    if threshold != Threshold::Low && (!e.is_html() || e.is_redirect()) {
        return;
    }
    if e.header(HEADER).is_none() && metas(e.html()).next().is_none() {
        hits.push(MISSING.hit());
    }
    if e.header(X_HEADER).or_else(|| e.header(WEBKIT_HEADER)).is_some() {
        hits.push(OBSOLETE.hit());
    }
    if e.header("Content-Security-Policy-Report-Only").is_some() {
        hits.push(REPORT_ONLY.hit());
    }
}

/// The name of a header as the response writes it.
fn as_written(e: &Exchange, name: &str) -> String {
    e.response_head().lines().find_map(|l| l.get(..name.len()).filter(|n| n.eq_ignore_ascii_case(name))).unwrap_or(name).to_string()
}

/// Those that say something, each on a line of its own.
fn lines(parts: &[&str]) -> String {
    parts.iter().filter(|p| !p.trim().is_empty()).copied().collect::<Vec<_>>().join("\n")
}

fn weak(e: &Exchange, threshold: Threshold, hits: &mut Vec<Hit>) {
    // As in `missing`.
    if threshold != Threshold::Low && !e.is_html() {
        return;
    }
    let headers = e.headers(HEADER);
    for (name, kind, other) in [
        (
            X_HEADER,
            &X_CSP,
            "The header X-Content-Security-Policy was found on this response. While it is a good sign that CSP is implemented to some degree the policy specified in this header has not been analyzed by the scanner. To ensure full support by modern browsers ensure that the Content-Security-Policy header is defined and attached to responses.",
        ),
        (
            WEBKIT_HEADER,
            &WEBKIT_CSP,
            "The header X-WebKit-CSP was found on this response. While it is a good sign that CSP is implemented to some degree the policy specified in this header has not been analyzed by the scanner. To ensure full support by modern browsers ensure that the Content-Security-Policy header is defined and attached to responses.",
        ),
    ] {
        if let Some(value) = e.header(name) {
            let risk = if headers.is_empty() { Severity::Low } else { Severity::Info };
            hits.push(Hit { risk, ..kind.hit() }.param(as_written(e, name)).evidence(value).other(other));
        }
    }

    let metas = metas(e.html()).filter_map(|(name, content)| Some((content?, Some(name))));
    let written = as_written(e, HEADER);
    let (mut policies, mut texts) = (Vec::new(), Vec::new());
    let (mut in_header, mut commas) = (false, "");
    for (text, meta) in headers.into_iter().map(|text| (text, None)).chain(metas) {
        if !text.is_ascii() {
            let bad: String = text.chars().filter(|c| !matches!(c, ' '..='~')).collect();
            let other = format!(
                "A non-ASCII character was encountered while attempting to parse the policy, thus rendering it invalid (no further evaluation occurred). The following invalid characters were collected: {bad}"
            );
            hits.push(MALFORMED.hit().param(written.as_str()).evidence(text).other(other));
            continue;
        }
        let mut notices = Vec::new();
        let parsed = Policy::parse_list(&text, meta.is_some(), &mut notices);
        let note = if meta.is_some() && text.contains(',') { COMMAS } else { "" };
        if !notices.is_empty() {
            let risk = if notices.iter().all(|(level, _)| *level == Level::Info) { Severity::Info } else { Severity::Low };
            let param = if meta.is_some() { HEADER } else { &written };
            hits.push(Hit { risk, ..NOTICES.hit() }.param(param).evidence(text.as_str()).other(lines(&[&told(&notices), note])));
        }
        if parsed.is_empty() {
            continue;
        }
        if let Some(name) = meta {
            if parsed.iter().any(|p| p.misplaced) {
                hits.push(MISPLACED.hit().param(name).evidence(text.as_str()).other(note));
            }
            if !note.is_empty() {
                commas = note;
            }
        } else {
            in_header = true;
        }
        policies.extend(parsed);
        texts.push(text);
    }
    let Some(evidence) = texts.first() else { return };
    let several = if policies.len() > 1 {
        format!(
            "The response contained {} Content-Security-Policy policies (header and/or meta). They were analyzed together using browser-style intersection (a resource is allowed only if every policy allows it):\n{}",
            policies.len(),
            texts.join("\n")
        )
    } else {
        String::new()
    };
    let param = if in_header { &written } else { "" };
    for (kind, other) in allowed(&policies, threshold) {
        hits.push(kind.hit().param(param).evidence(evidence.as_str()).other(lines(&[&other, &several, commas])));
    }
}

/// The notices as a text, the worst first.
fn told(notices: &[Notice]) -> String {
    let mut text = String::new();
    for (level, title) in [(Level::Error, "Errors:"), (Level::Warning, "Warnings:"), (Level::Info, "Info Items:")] {
        let mut some = notices.iter().filter(|(l, _)| *l == level).map(|(_, notice)| notice.as_str()).peekable();
        if some.peek().is_some() {
            for line in std::iter::once(title).chain(some) {
                text.push_str(line);
                text.push('\n');
            }
        }
    }
    text
}

/// What `policies` allow together that they had better not, and what there is to say about it.
fn allowed(policies: &[Policy], threshold: Threshold) -> Vec<(&'static Kind, String)> {
    let all = |allows: fn(&Policy) -> bool| policies.iter().all(allows);
    let mut found = Vec::new();
    let any_host = RESOURCES.iter().filter(|r| [false, true].iter().any(|https| policies.iter().all(|p| p.allows_any_host(r, *https)))).map(|r| r.name);
    let (no_fallback, wildcard): (Vec<_>, Vec<_>) = any_host.partition(|name| matches!(*name, "form-action" | "frame-ancestors" | "base-uri"));
    if !no_fallback.is_empty() {
        found.push((&NO_FALLBACK, format!("The directive(s): {} is/are among the directives that do not fallback to default-src.", no_fallback.join(", "))));
    }
    if !wildcard.is_empty() {
        let names = wildcard.join(", ");
        found.push((&WILDCARD, format!("The following directives either allow wildcard sources (or ancestors), are not defined, or are overly broadly defined:\n{names}")));
    }
    if all(Policy::allows_inline_script) {
        found.push((&INLINE_SCRIPT, "script-src includes unsafe-inline.".into()));
    }
    if all(Policy::allows_inline_style) {
        found.push((&INLINE_STYLE, "style-src includes unsafe-inline.".into()));
    }
    if share_unsafe_hash(policies, SCRIPT) {
        found.push((&HASHED_SCRIPT, "script-src includes unsafe-hashes, an attacker will be able to use any of the code covered by such hashes.".into()));
    }
    if share_unsafe_hash(policies, STYLE) {
        found.push((&HASHED_STYLE, "style-src includes unsafe-hashes, an attacker will be able to use any of the code covered by such hashes.".into()));
    }
    // That nothing keeps scripts from it is not enough: a policy has to say so.
    let declared = |keyword: &str| policies.iter().filter_map(|p| p.governing(SCRIPT)).any(|s| s.has(keyword));
    if all(|p| p.script_may(&["'unsafe-eval'"])) && declared("'unsafe-eval'") {
        found.push((&EVAL, "script-src includes unsafe-eval.".into()));
    } else if threshold == Threshold::Low && all(|p| p.script_may(&["'unsafe-eval'", "'wasm-unsafe-eval'"])) && declared("'wasm-unsafe-eval'") {
        found.push((
            &WASM_EVAL,
            "script-src includes wasm-unsafe-eval, which allows WebAssembly to be compiled (but not eval() to be used). This is often needed by legitimate code.".into(),
        ));
    }
    found
}

/// Whether there is code that each of `policies` which has one of `directives` allows by its hash in an attribute.
fn share_unsafe_hash(policies: &[Policy], directives: &[&str]) -> bool {
    let mut shared: Option<HashSet<&str>> = None;
    for sources in policies.iter().filter_map(|p| p.governing(directives)) {
        if !sources.has("'unsafe-hashes'") {
            return false;
        }
        shared = Some(sources.hashes().filter(|h| shared.as_ref().is_none_or(|s| s.contains(h))).collect());
    }
    shared.is_some_and(|s| !s.is_empty())
}

#[cfg(test)]
mod tests {
    use super::super::testing::hits_at;
    use super::*;

    const SELF: &str = "default-src 'self'; form-action 'none'; frame-ancestors 'none'";
    const HASH: &str = "'sha256-jzgBGA4UWFFmpOBq0JpdsySukE1FrEN5bUpoK8Z29fY='";
    const REASONABLE_META: &str = "default-src 'self'; script-src 'self' storage.googleapis.com cdn.temasys.io cdn.tiny.cloud *.google-analytics.com; style-src 'self' *.googleapis.com; font-src 'self' data: *.googleapis.com fonts.gstatic.com; worker-src 'self'; form-action 'none'; base-uri 'none'";

    fn reasonable() -> String {
        REASONABLE_META.replace("worker-src", "frame-ancestors 'none'; worker-src")
    }

    fn rule(id: u32) -> &'static Rule {
        RULES.iter().find(|r| r.id == id).unwrap()
    }

    fn ids(hits: &[Hit]) -> Vec<&str> {
        hits.iter().map(|h| h.kind.id).collect()
    }

    /// With each of `policies` in a header of its own, and those of `metas` in the page.
    fn weak_at(threshold: Threshold, policies: &[&str], metas: &[&str]) -> Vec<Hit> {
        let headers: String = policies.iter().map(|p| format!("Content-Security-Policy:{p}\n")).collect();
        let metas: String = metas.iter().map(|p| format!("<meta http-equiv=\"content-security-policy\" content=\"{p}\">")).collect();
        let response = format!("HTTP/1.1 200 OK\n{headers}Content-Type: text/html;charset=ISO-8859-1\n\n<html><head>{metas}<meta /></head></html>");
        hits_at(rule(10055), threshold, "GET /test/ HTTP/1.1", &response)
    }

    fn weak(policies: &[&str], metas: &[&str]) -> Vec<Hit> {
        weak_at(Threshold::Medium, policies, metas)
    }

    #[test]
    fn a_page_without_a_policy_is_told() {
        const HTML: &str = "Content-Type: text/html";
        const TEXT: &str = "Content-Type: text/plain";
        const CSP: &str = "Content-Security-Policy: x";
        const X: &str = "X-Content-Security-Policy: x";
        const WEBKIT: &str = "X-WebKit-CSP: x";
        const REPORT: &str = "Content-Security-Policy-Report-Only: x";
        use Threshold::{Low, Medium};
        let cases: [(Threshold, u32, &[&str], &[&str]); 16] = [
            (Medium, 200, &[HTML], &["10038-1"]),
            (Medium, 301, &[HTML], &[]),
            (Low, 301, &[HTML], &["10038-1"]),
            (Medium, 200, &[HTML, CSP], &[]),
            (Medium, 200, &[HTML, WEBKIT], &["10038-1", "10038-2"]),
            (Medium, 200, &[HTML, X], &["10038-1", "10038-2"]),
            (Medium, 200, &[HTML, CSP, X, WEBKIT], &["10038-2"]),
            (Medium, 200, &[TEXT], &[]),
            (Medium, 200, &[], &[]),
            (Low, 200, &[TEXT], &["10038-1"]),
            (Low, 200, &[TEXT, CSP], &[]),
            (Low, 200, &[TEXT, CSP, X, WEBKIT], &["10038-2"]),
            (Low, 200, &[TEXT, CSP, X], &["10038-2"]),
            (Low, 200, &[TEXT, CSP, WEBKIT], &["10038-2"]),
            (Medium, 200, &[HTML, REPORT], &["10038-1", "10038-3"]),
            (Medium, 200, &[HTML, REPORT, CSP], &["10038-3"]),
        ];
        for (threshold, status, headers, expected) in cases {
            let response = format!("HTTP/1.1 {status} OK\n{}", headers.join("\n"));
            assert_eq!(ids(&hits_at(rule(10038), threshold, "GET / HTTP/1.1", &response)), expected, "{threshold:?} {status} {headers:?}");
        }
        for name in ["Content-Security-Policy", "CONTENT-SECURITY-POLICY", "content-security-policy"] {
            let response = format!("HTTP/1.1 200 OK\n{HTML}\n\n<html><head><meta http-equiv=\"{name}\" content=\"default-src 'self'\"></head><H1>Test</H1></html>");
            assert_eq!(hits_at(rule(10038), Medium, "GET / HTTP/1.1", &response), []);
        }
        for (kind, name, risk) in [
            (&MISSING, "Content Security Policy (CSP) Header Not Set", Severity::Medium),
            (&OBSOLETE, "Obsolete Content Security Policy (CSP) Header Found", Severity::Info),
            (&REPORT_ONLY, "Content Security Policy (CSP) Report-Only Header Found", Severity::Info),
        ] {
            assert_eq!((kind.name, kind.risk, kind.confidence, kind.cwe, kind.wasc), (name, risk, Confidence::Certain, 693, 15));
        }
        assert_eq!((OBSOLETE.references, REPORT_ONLY.references[0]), (MISSING.references, "https://www.w3.org/TR/CSP2/"));
    }

    #[test]
    fn only_a_low_threshold_looks_at_what_is_not_a_page() {
        let response = "HTTP/1.1 200 OK\nContent-Security-Policy:report-uri /__cspreport__\nContent-Type: image/png\n\n<html></html>";
        assert_eq!(hits_at(rule(10055), Threshold::Medium, "GET /test/ HTTP/1.1", response), []);
        assert_eq!(ids(&hits_at(rule(10055), Threshold::Low, "GET /test/ HTTP/1.1", response)), ["10055-3", "10055-13", "10055-4", "10055-5", "10055-6"]);
    }

    #[test]
    fn a_weak_policy_is_told() {
        let restricted = "form-action 'none'; base-uri 'none'; frame-ancestors 'none'";
        let connections = format!("connect-src *; default-src 'self'; {restricted}");
        let inline = format!("script-src 'unsafe-inline'; {restricted}");
        let hashed = format!("default-src 'self'; script-src 'unsafe-hashes' {HASH}");
        let cases: &[(&[&str], &[&str])] = &[
            (&[&reasonable()], &[]),
            (&[&format!("{}; require-trusted-types-for 'script'", reasonable())], &[]),
            (&[&format!("{}; trusted-types 'none'", reasonable())], &[]),
            (&[SELF], &["10055-13"]),
            (&[&format!("{SELF}; base-uri *")], &["10055-13"]),
            (&[&format!("{SELF}, {SELF}; base-uri 'self'")], &[]),
            (&["frame-ancestors *; default-src 'self'; form-action 'none'; base-uri 'none'"], &["10055-13"]),
            (&["connect-src *; default-src 'self'; form-action 'none'; base-uri 'none'; frame-ancestors 'self'"], &["10055-4"]),
            (&[&connections, &format!("connect-src 'self'; default-src 'self'; {restricted}")], &[]),
            (&[connections.as_str(); 2], &["10055-4"]),
            (&[inline.as_str(); 2], &["10055-4", "10055-5", "10055-6"]),
            (&[&format!("{}, script-src 'unsafe-inline'", reasonable())], &[]),
            (&[&reasonable(), "style-src 'unsafe-inline'"], &[]),
            (&["script-src 'unsafe-inline'"], &["10055-13", "10055-4", "10055-5", "10055-6"]),
            (&[&format!("script-src 'strict-dynamic' 'unsafe-inline'; {restricted}")], &["10055-4", "10055-6"]),
            (&["script-src 'unsafe-eval'"], &["10055-13", "10055-4", "10055-6", "10055-10"]),
            (&["script-src 'wasm-unsafe-eval'"], &["10055-13", "10055-4", "10055-6"]),
            (&["img-src 'self'"], &["10055-13", "10055-4", "10055-5", "10055-6"]),
            (&[&hashed], &["10055-13", "10055-7"]),
            (&["default-src 'self'; style-src 'unsafe-hashes' 'sha256-xyz4zkCjuC3lZcD2UmnqDG0vurmq12W/XKM5Vd0+MlQ='"], &["10055-13", "10055-8"]),
            (&[&format!("{hashed}; {restricted}"), &format!("default-src 'self'; script-src 'self'; {restricted}")], &[]),
            (&[&reasonable().replace("form-action 'none'; ", "")], &["10055-13"]),
            (&[REASONABLE_META], &["10055-13"]),
        ];
        for (policies, expected) in cases {
            let hits = weak(policies, &[]);
            assert_eq!(ids(&hits), *expected, "{policies:?}");
            for h in hits {
                assert_eq!((h.param.as_str(), h.evidence.as_str(), h.risk, h.confidence), ("Content-Security-Policy", policies[0], Severity::Medium, Confidence::Certain));
            }
        }
    }

    #[test]
    fn webassembly_is_told_at_a_low_threshold() {
        let cases: [(&[&str], &[&str]); 3] = [
            (&["script-src 'wasm-unsafe-eval'"], &["10055-13", "10055-4", "10055-6", "10055-14"]),
            (&["script-src 'wasm-unsafe-eval'", "script-src 'self'"], &["10055-13", "10055-4", "10055-6"]),
            (&["script-src 'wasm-unsafe-eval' 'unsafe-eval'"], &["10055-13", "10055-4", "10055-6", "10055-10"]),
        ];
        for (policies, expected) in cases {
            assert_eq!(ids(&weak_at(Threshold::Low, policies, &[])), expected, "{policies:?}");
        }
        assert_eq!((WASM_EVAL.name, WASM_EVAL.risk), ("CSP: script-src wasm-unsafe-eval", Severity::Info));
    }

    #[test]
    fn what_is_wrong_with_a_policy_is_quoted() {
        let base = format!("{SELF}; base-uri 'none'; ");
        let quotes = "Warnings:\nThis host name is unusual, and likely meant to be a keyword that is missing the required quotes: 'none'.\n";
        let cases = [
            ("default-src none; report-to csp-endpoint ".to_string(), quotes, 2),
            (format!("{}; prefetch-src *", reasonable()), "Warnings:\nThe prefetch-src directive has been deprecated\n", 1),
            (base.clone() + "trusted-types", "Empty trusted-types directive blocks all policy names", 1),
            (base.clone() + "require-trusted-types-for", "The require-trusted-types-for directive requires a value", 1),
            (base.clone() + "trusted-types *", "Wildcard policy names (*) permit any policy name", 1),
            (base + "trusted-types * 'allow-duplicates'", "Wildcard policy names (*) permit any policy name", 1),
        ];
        for (policy, other, count) in cases {
            let hits = weak(&[&policy], &[]);
            assert_eq!((hits.len(), hits[0].kind.id, hits[0].risk, hits[0].evidence.as_str()), (count, "10055-3", Severity::Low, policy.trim()));
            assert!(if other.ends_with('\n') { hits[0].other == other } else { hits[0].other.contains(other) }, "{}", hits[0].other);
        }
        // Each header is told about by itself.
        let noisy = "default-src none; form-action 'none'; base-uri 'none'; frame-ancestors 'none'";
        let hits = weak(&[&reasonable(), noisy], &[]);
        assert_eq!((ids(&hits), hits[0].evidence.as_str(), hits[0].other.as_str()), (vec!["10055-3"], noisy, quotes));
        let hits = weak(&["report-uri /a /a; img-src; x"], &[]);
        assert_eq!(hits[0].other.lines().filter(|l| l.ends_with(':')).collect::<Vec<_>>(), ["Errors:", "Warnings:", "Info Items:"]);
    }

    #[test]
    fn what_is_told_names_the_directives_and_every_policy() {
        let hits = weak(&["connect-src *; default-src 'self'; form-action 'none'"], &[]);
        assert_eq!(hits[0].other, "The directive(s): frame-ancestors, base-uri is/are among the directives that do not fallback to default-src.");
        assert_eq!(hits[1].other, "The following directives either allow wildcard sources (or ancestors), are not defined, or are overly broadly defined:\nconnect-src");
        let [first, second] = ["script-src", "default-src"].map(|d| format!("{d} 'unsafe-inline'; form-action 'none'; base-uri 'none'; frame-ancestors 'none'"));
        let told = "The response contained 2 Content-Security-Policy policies (header and/or meta).";
        for policies in [vec![first.clone(), second.clone()], vec![format!("{first}, {second}")]] {
            let hits = weak(&policies.iter().map(String::as_str).collect::<Vec<_>>(), &[]);
            let inline = hits.iter().find(|h| h.kind.id == "10055-5").unwrap();
            assert_eq!(inline.evidence, policies[0]);
            assert!(inline.other.starts_with(&format!("script-src includes unsafe-inline.\n{told}")) && inline.other.ends_with(&policies.join("\n")), "{}", inline.other);
        }
    }

    #[test]
    fn older_headers_are_told() {
        for (name, id) in [("X-Content-Security-Policy", "10055-1"), ("X-WebKit-CSP", "10055-2")] {
            for (more, risk) in [(String::new(), Severity::Low), (format!("Content-Security-Policy: {}\n", reasonable()), Severity::Info)] {
                let response = format!("HTTP/1.1 200 OK\n{name}:{}\n{more}Content-Type: text/html\n\n<html></html>", reasonable());
                let hits = hits_at(rule(10055), Threshold::Medium, "GET /test/ HTTP/1.1", &response);
                assert_eq!((ids(&hits), hits[0].risk, hits[0].param.as_str(), hits[0].evidence.as_str()), (vec![id], risk, name, reasonable().as_str()));
                assert_eq!(hits[0].name, format!("CSP: {name}"));
            }
        }
    }

    #[test]
    fn a_policy_in_a_meta_element_counts_with_the_others() {
        let commas = "Chromium based browsers (and, it is believed, Safari) split the content";
        let trailing = format!("{REASONABLE_META},");
        let misplaced = format!("{REASONABLE_META}; sandbox, default-src 'self'; report-uri /r");
        let empty = format!("{REASONABLE_META}; trusted-types,");
        let ancestors = format!("{REASONABLE_META}; frame-ancestors *");
        let reasonable = reasonable();
        // The policies, what is told, and how many of it mention commas.
        let cases: [(&[&str], &str, &[&str], usize); 7] = [
            (&[], REASONABLE_META, &["10055-13"], 0),
            (&[], &trailing, &["10055-13"], 1),
            (&[], &misplaced, &["10055-3", "10055-11", "10055-13"], 3),
            (&[], &empty, &["10055-3", "10055-13"], 2),
            (&[&reasonable], REASONABLE_META, &[], 0),
            (&[&reasonable], &ancestors, &["10055-3", "10055-11"], 0),
            (&[], " ", &[], 0),
        ];
        for (headers, meta, expected, mentions) in cases {
            let hits = weak(headers, &[meta]);
            assert_eq!(ids(&hits), expected, "{meta}");
            assert_eq!(hits.iter().filter(|h| h.other.contains(commas)).count(), mentions, "{meta}");
            assert!(hits.iter().filter(|h| h.kind.id == "10055-13").all(|h| h.other.contains("frame-ancestors") && h.param.is_empty()));
        }
    }

    #[test]
    fn a_policy_that_is_not_ascii_does_not_count() {
        // Header bytes are read one by one.
        let policy = "default-src \u{2018}self\u{2019} \u{201c}";
        let hits = weak(&[policy], &["script-src 'unsafe-inline'"]);
        assert_eq!((hits[0].kind.id, hits[0].param.as_str()), ("10055-9", "Content-Security-Policy"));
        assert!(hits[0].other.ends_with("collected: \u{e2}\u{80}\u{98}\u{e2}\u{80}\u{99}\u{e2}\u{80}\u{9c}"), "{}", hits[0].other);
        let inline = hits.iter().find(|h| h.kind.id == "10055-5").unwrap();
        assert_eq!((inline.param.as_str(), inline.evidence.as_str()), ("", "script-src 'unsafe-inline'"));
        let hits = hits_at(
            rule(10055),
            Threshold::Medium,
            "GET / HTTP/1.1",
            "HTTP/1.1 200 OK\nContent-Type: text/html; charset=utf-8\n\n<meta http-equiv=Content-Security-Policy content=\"img-src \u{2018}\">",
        );
        assert_eq!((ids(&hits), hits[0].param.as_str(), hits[0].evidence.as_str()), (vec!["10055-9"], HEADER, "img-src \u{2018}"));
        assert!(hits[0].other.ends_with("collected: \u{2018}"));
    }

    #[test]
    fn a_hostile_policy_takes_no_longer_than_another() {
        let started = std::time::Instant::now();
        for part in ["a ", "'sha256-a' ", ",", ";", "img-src a;", "img-src a,", "x,", "*.", "a/", "'", "%20"] {
            let policy = format!("default-src {}", part.repeat(20_000));
            weak(&[&policy], &[&policy]);
        }
        let head = "X-Other: a\n".repeat(20_000);
        let metas = "<meta http-equiv=content-security-policy content=\u{e9}>".repeat(20_000);
        let response = format!("HTTP/1.1 200 OK\n{head}Content-Type: text/html\n\n{metas}");
        assert_eq!(hits_at(rule(10055), Threshold::Medium, "GET / HTTP/1.1", &response).len(), 20_000);
        assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());
    }
}
