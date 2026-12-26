//! Content security policies as browsers read them: what is wrong with how they are written, and what they let a page do.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;

use crate::core::is_token;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Error,
    Warning,
    Info,
}

/// Something that is wrong with a policy.
pub type Notice = (Level, String);

/// A host that no site has a reason to name: a policy that lets it in lets in any host.
const ANY_HOST: &str = "7963124546083337415.owasp.org";

/// What a list of sources may hold.
struct Grammar {
    source: &'static str,
    empty: &'static str,
    keywords: &'static [&'static str],
    /// Whether nonces and hashes are sources too.
    inline: bool,
}

const SOURCES: Grammar = Grammar {
    source: "source-expression",
    empty: "Source-expression lists cannot be empty (use 'none' instead)",
    keywords: &[
        "*",
        "'none'",
        "'self'",
        "'strict-dynamic'",
        "'unsafe-inline'",
        "'unsafe-eval'",
        "'unsafe-hashes'",
        "'wasm-unsafe-eval'",
        "'trusted-types-eval'",
        "'report-sample'",
        "'report-sha256'",
        "'report-sha384'",
        "'report-sha512'",
        "'unsafe-allow-redirects'",
        "'inline-speculation-rules'",
    ],
    inline: true,
};
const ANCESTORS: Grammar =
    Grammar { source: "ancestor-source", empty: "Ancestor-source lists cannot be empty (use 'none' instead)", keywords: &["*", "'none'", "'self'"], inline: false };

const SANDBOX: [&str; 14] = [
    "allow-downloads",
    "allow-forms",
    "allow-modals",
    "allow-orientation-lock",
    "allow-pointer-lock",
    "allow-popups",
    "allow-popups-to-escape-sandbox",
    "allow-presentation",
    "allow-same-origin",
    "allow-scripts",
    "allow-storage-access-by-user-activation",
    "allow-top-navigation",
    "allow-top-navigation-by-user-activation",
    "allow-top-navigation-to-custom-protocols",
];

/// Browsers ignore them in a `<meta>`.
const NOT_IN_META: [&str; 3] = ["frame-ancestors", "report-uri", "sandbox"];

static NONCE_OR_HASH: LazyLock<Regex> = LazyLock::new(|| Regex::new("(?i)^'(nonce|sha256|sha384|sha512)-([a-z0-9+/_-]+={0,2})'$").expect("static pattern"));
/// Its scheme, host, port and path.
static HOST: LazyLock<Regex> = LazyLock::new(|| {
    let part = "(?:[a-z0-9._~!$&'()*+=:@-]|%[0-9a-f]{2})";
    Regex::new(&format!(r"(?i)^(?:([a-z][a-z0-9+.-]*)://)?(\*|(?:\*\.)?[a-z0-9-]+(?:\.[a-z0-9-]+)*\.?)(?::([0-9]+|\*))?(/(?:{part}+(?:/{part}*)*)?)?$")).expect("static pattern")
});

/// The value of a directive that lists sources.
#[derive(Default)]
pub struct Sources {
    /// As written, only what has no case in lower case.
    seen: HashSet<String>,
    /// Whether they let in a host that they do not name, over HTTP and over HTTPS.
    any_host: [bool; 2],
}

impl Sources {
    fn read(values: &[&str], grammar: &Grammar, notices: &mut Vec<Notice>) -> Self {
        let mut sources = Sources::default();
        if values.is_empty() {
            notices.push((Level::Error, grammar.empty.into()));
        }
        for value in values {
            sources.add(value, grammar, notices);
        }
        if values.len() > 1 && sources.has("'none'") {
            notices.push((Level::Error, format!("'none' must not be combined with any other {}", grammar.source)));
        }
        sources
    }

    fn add(&mut self, value: &str, grammar: &Grammar, notices: &mut Vec<Notice>) {
        let lower = value.to_ascii_lowercase();
        let (what, key) = if grammar.keywords.contains(&lower.as_str()) {
            if lower == "*" {
                self.any_host = [true; 2];
            }
            (grammar.source, lower)
        } else if let Some(found) = NONCE_OR_HASH.captures(value).filter(|_| grammar.inline) {
            let (_, [kind, digest]) = found.extract();
            let kind = kind.to_ascii_lowercase();
            let key = format!("'{kind}-{digest}'");
            let expected = match kind.as_str() {
                "sha256" => 44,
                "sha384" => 64,
                "sha512" => 88,
                _ => 0,
            };
            if expected == 0 {
                ("nonce", key)
            } else {
                if digest.len() != expected {
                    notices.push((Level::Warning, format!("Wrong length for {kind}: expected {expected}, got {}", digest.len())));
                }
                if digest.contains(['-', '_']) {
                    notices.push((Level::Warning, "'_' and '-' in hashes can never match actual elements".into()));
                }
                ("hash", key)
            }
        } else if let Some(scheme) = lower.strip_suffix(':').filter(|s| is_scheme(s)) {
            self.let_in(|https| covers(scheme, https));
            ("scheme", lower)
        } else if let Some(host) = HOST.captures(value) {
            if SOURCES.keywords.contains(&format!("'{lower}'").as_str()) {
                notices.push((Level::Warning, format!("This host name is unusual, and likely meant to be a keyword that is missing the required quotes: '{value}'.")));
            }
            let part = |i: usize| host.get(i).map(|m| m.as_str().to_ascii_lowercase());
            let name = part(2).is_some_and(|h| h.strip_prefix('*').map_or(h == ANY_HOST, |end| ANY_HOST.ends_with(end)));
            let path = part(4).is_none_or(|p| p == "/");
            // Without a scheme it depends on that of the page.
            if let Some(scheme) = part(1).filter(|_| name && path) {
                let port = part(3);
                self.let_in(|https| covers(&scheme, https) && port.as_deref().is_none_or(|p| p == "*" || p == if https { "443" } else { "80" }));
            }
            ("host", value.to_string())
        } else {
            notices.push((Level::Error, format!("Unrecognized {} {value}", grammar.source)));
            return;
        };
        if !self.seen.insert(key) {
            notices.push((Level::Warning, format!("Duplicate {what} {value}")));
        }
    }

    fn let_in(&mut self, over: impl Fn(bool) -> bool) {
        self.any_host = [self.any_host[0] || over(false), self.any_host[1] || over(true)];
    }

    /// Whether the keyword `name`, with its quotes, is one of them.
    pub fn has(&self, name: &str) -> bool {
        self.seen.contains(name)
    }

    pub fn hashes(&self) -> impl Iterator<Item = &str> {
        self.seen.iter().map(String::as_str).filter(|s| s.starts_with("'sha"))
    }
}

fn is_scheme(s: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_alphabetic()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b))
}

/// Whether a source with `scheme` is good for HTTP, or for HTTPS: what is safer than asked for is fine.
fn covers(scheme: &str, https: bool) -> bool {
    matches!(scheme, "http" | "ws") || (https && matches!(scheme, "https" | "wss"))
}

/// Something that a page gets from elsewhere, or sends there.
pub struct Resource {
    /// Its own directive.
    pub name: &'static str,
    /// The first of these that a policy has decides.
    governed_by: &'static [&'static str],
    /// What a sandbox must allow for it.
    sandbox: Option<&'static str>,
}

const SCRIPT_ELEMENT: &[&str] = &["script-src-elem", "script-src", "default-src"];
const STYLE_ELEMENT: &[&str] = &["style-src-elem", "style-src", "default-src"];
pub const SCRIPT: &[&str] = &["script-src", "default-src"];
pub const STYLE: &[&str] = &["style-src", "default-src"];

pub static RESOURCES: [Resource; 13] = [
    Resource { name: "script-src", governed_by: SCRIPT_ELEMENT, sandbox: Some("allow-scripts") },
    Resource { name: "style-src", governed_by: STYLE_ELEMENT, sandbox: None },
    Resource { name: "img-src", governed_by: &["img-src", "default-src"], sandbox: None },
    Resource { name: "connect-src", governed_by: &["connect-src", "default-src"], sandbox: None },
    Resource { name: "frame-src", governed_by: &["frame-src", "child-src", "default-src"], sandbox: None },
    Resource { name: "frame-ancestors", governed_by: &["frame-ancestors"], sandbox: None },
    Resource { name: "font-src", governed_by: &["font-src", "default-src"], sandbox: None },
    Resource { name: "media-src", governed_by: &["media-src", "default-src"], sandbox: None },
    Resource { name: "object-src", governed_by: &["object-src", "default-src"], sandbox: None },
    Resource { name: "manifest-src", governed_by: &["manifest-src", "default-src"], sandbox: None },
    Resource { name: "worker-src", governed_by: &["worker-src", "child-src", "script-src", "default-src"], sandbox: Some("allow-scripts") },
    Resource { name: "form-action", governed_by: &["form-action", "navigate-to"], sandbox: Some("allow-forms") },
    Resource { name: "base-uri", governed_by: &["base-uri"], sandbox: None },
];

#[derive(Default)]
pub struct Policy {
    names: HashSet<String>,
    lists: HashMap<String, Sources>,
    /// What the sandbox allows, if there is one.
    sandbox: Option<HashSet<String>>,
    /// Whether it came in a `<meta>` and has a directive that does not work there.
    pub misplaced: bool,
}

impl Policy {
    /// The policies of an ASCII `text`, which commas part. One without directives does not count.
    pub fn parse_list(text: &str, meta: bool, notices: &mut Vec<Notice>) -> Vec<Policy> {
        text.split(',').filter_map(|one| Policy::parse(one, meta, notices)).collect()
    }

    fn parse(text: &str, meta: bool, notices: &mut Vec<Notice>) -> Option<Policy> {
        let mut policy = None;
        for directive in text.split(';') {
            let mut words = directive.split_ascii_whitespace();
            if let Some(name) = words.next() {
                policy.get_or_insert_with(Policy::default).add(name.to_ascii_lowercase(), &words.collect::<Vec<_>>(), meta, notices);
            }
        }
        policy
    }

    /// The first directive of a name counts, but what is wrong with the others is told too.
    fn add(&mut self, name: String, values: &[&str], meta: bool, notices: &mut Vec<Notice>) {
        let mut tell = |level, text: String| notices.push((level, text));
        let (mut sources, mut sandbox) = (None, None);
        match name.as_str() {
            "frame-ancestors" => sources = Some(Sources::read(values, &ANCESTORS, notices)),
            "base-uri" | "form-action" | "navigate-to" | "default-src" | "child-src" | "connect-src" | "fenced-frame-src" | "font-src" | "frame-src" | "img-src"
            | "manifest-src" | "media-src" | "object-src" | "prefetch-src" | "script-src" | "script-src-attr" | "script-src-elem" | "style-src" | "style-src-attr"
            | "style-src-elem" | "worker-src" => {
                if name == "prefetch-src" {
                    tell(Level::Warning, "The prefetch-src directive has been deprecated".into());
                }
                sources = Some(Sources::read(values, &SOURCES, notices));
            }
            "sandbox" => sandbox = Some(read_sandbox(values, notices)),
            "report-uri" => {
                tell(Level::Warning, "The report-uri directive has been deprecated in favor of the new report-to directive".into());
                if values.is_empty() {
                    tell(Level::Error, "The report-uri value requires at least one value".into());
                }
                let mut seen = HashSet::new();
                for _ in values.iter().filter(|v| !seen.insert(**v)) {
                    tell(Level::Info, "Duplicate report-to URI; are you sure you intend to get multiple copies of each report?".into());
                }
            }
            "report-to" => match values {
                [] => tell(Level::Error, "The report-to directive requires a value".into()),
                [group] if is_token(group) => {}
                [group] => tell(Level::Error, format!("Expecting RFC 7230 token but found \"{group}\"")),
                _ => tell(Level::Error, format!("The report-to directive requires exactly one value (found {})", values.len())),
            },
            "plugin-types" => read_plugin_types(values, notices),
            "trusted-types" => read_trusted_types(values, notices),
            "require-trusted-types-for" => {
                if values.is_empty() {
                    tell(Level::Error, "The require-trusted-types-for directive requires a value".into());
                }
                for value in values.iter().filter(|v| !v.eq_ignore_ascii_case("'script'")) {
                    tell(Level::Error, format!("Unrecognized require-trusted-types-for value {value}"));
                }
            }
            "webrtc" => {
                if !matches!(values, [one] if one.eq_ignore_ascii_case("'allow'") || one.eq_ignore_ascii_case("'block'")) {
                    tell(Level::Error, "The webrtc directive requires either 'allow' or 'block'".into());
                }
            }
            "block-all-mixed-content" | "upgrade-insecure-requests" => {
                if !values.is_empty() {
                    tell(Level::Error, format!("The {name} directive does not support values"));
                }
            }
            _ if !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') => {
                return tell(Level::Error, format!("Directive name {name} contains characters outside the range ALPHA / DIGIT / \"-\""));
            }
            _ => return tell(Level::Warning, format!("Unrecognized directive {name}")),
        }
        if !self.names.insert(name.clone()) {
            return notices.push((Level::Warning, format!("Duplicate directive {name}")));
        }
        if meta && NOT_IN_META.contains(&name.as_str()) {
            self.misplaced = true;
            return notices.push((Level::Warning, format!("The {name} directive is ignored in a policy delivered via a meta element")));
        }
        if let Some(sources) = sources {
            self.lists.insert(name, sources);
        }
        self.sandbox = self.sandbox.take().or(sandbox);
    }

    /// The first of `directives` that it has.
    pub fn governing(&self, directives: &[&str]) -> Option<&Sources> {
        directives.iter().find_map(|d| self.lists.get(*d))
    }

    fn sandbox_allows(&self, what: &str) -> bool {
        self.sandbox.as_ref().is_none_or(|s| s.contains(what))
    }

    /// Whether `resource` may be on a host that nobody named.
    pub fn allows_any_host(&self, resource: &Resource, https: bool) -> bool {
        resource.sandbox.is_none_or(|s| self.sandbox_allows(s))
            && self.governing(resource.governed_by).is_none_or(|s| {
                // Only scripts that a trusted script adds get in then, wherever they are.
                let trusted_only = resource.name == "script-src" && s.has("'strict-dynamic'");
                s.any_host[usize::from(https)] && !trusted_only
            })
    }

    /// Whether any script in the page itself runs.
    pub fn allows_inline_script(&self) -> bool {
        self.sandbox_allows("allow-scripts") && self.governing(SCRIPT_ELEMENT).is_none_or(|s| allows_inline(s) && !s.has("'strict-dynamic'"))
    }

    pub fn allows_inline_style(&self) -> bool {
        self.governing(STYLE_ELEMENT).is_none_or(allows_inline)
    }

    /// Whether scripts may do what one of `keywords` allows, such as `'unsafe-eval'`.
    pub fn script_may(&self, keywords: &[&str]) -> bool {
        self.governing(SCRIPT).is_none_or(|s| keywords.iter().any(|k| s.has(k)))
    }
}

/// A nonce or a hash undoes `'unsafe-inline'`.
fn allows_inline(s: &Sources) -> bool {
    s.has("'unsafe-inline'") && s.hashes().next().is_none() && !s.seen.iter().any(|s| s.starts_with("'nonce-"))
}

fn read_sandbox(values: &[&str], notices: &mut Vec<Notice>) -> HashSet<String> {
    let mut allowed = HashSet::new();
    for value in values {
        let lower = value.to_ascii_lowercase();
        if !SANDBOX.contains(&lower.as_str()) {
            let hint = if value.starts_with('\'') { " - note that sandbox keywords do not have \"'\"s" } else { "" };
            notices.push((Level::Error, format!("Unrecognized sandbox keyword {value}{hint}")));
        } else if !allowed.insert(lower) {
            notices.push((Level::Warning, format!("Duplicate sandbox keyword {value}")));
        }
    }
    allowed
}

fn read_plugin_types(values: &[&str], notices: &mut Vec<Notice>) {
    notices.push((Level::Warning, "The plugin-types directive has been deprecated".into()));
    if values.is_empty() {
        notices.push((Level::Error, "The plugin-types directive requires at least one value".into()));
    }
    let mut seen = HashSet::new();
    for value in values {
        match value.split_once('/') {
            Some((kind, subtype)) if is_token(kind) && is_token(subtype) => {
                if kind == "*" || subtype == "*" {
                    notices.push((Level::Warning, "Media types can only be matched literally. Make sure using `*` is not an oversight.".into()));
                }
                if !seen.insert(value.to_ascii_lowercase()) {
                    notices.push((Level::Warning, format!("Duplicate media type {value}")));
                }
            }
            _ => notices.push((Level::Error, format!("Expecting media-type but found \"{value}\""))),
        }
    }
}

fn read_trusted_types(values: &[&str], notices: &mut Vec<Notice>) {
    if values.is_empty() {
        notices.push((Level::Warning, "Empty trusted-types directive blocks all policy names (use 'none' to be explicit)".into()));
    }
    let mut seen = HashSet::new();
    for value in values {
        let quoted = value.starts_with('\'');
        // The names of policies have a case, the keywords have none.
        let key = if quoted { value.to_ascii_lowercase() } else { value.to_string() };
        let known = match key.as_str() {
            "'none'" | "'allow-duplicates'" | "*" => true,
            _ => !quoted && key.bytes().all(|b| b.is_ascii_alphanumeric() || b"-#=_/@.%".contains(&b)),
        };
        if !known {
            notices.push((Level::Error, format!("Unrecognized trusted-types value {value}")));
        } else if !seen.insert(key) {
            notices.push((Level::Warning, format!("Duplicate trusted-types value {value}")));
        } else if *value == "*" {
            notices.push((Level::Warning, "Wildcard policy names (*) permit any policy name, which may reduce security".into()));
        }
    }
    if values.len() > 1 && seen.contains("'none'") {
        notices.push((Level::Error, "'none' must not be combined with any other trusted-types value".into()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> (Vec<Policy>, Vec<Notice>) {
        let mut notices = Vec::new();
        (Policy::parse_list(text, false, &mut notices), notices)
    }

    #[test]
    fn what_is_wrong_with_a_policy_is_told() {
        use Level::{Error, Info, Warning};
        const SHA256: &str = "'sha256-jzgBGA4UWFFmpOBq0JpdsySukE1FrEN5bUpoK8Z29fY='";
        let cases: [(&str, &[(Level, &str)]); 44] = [
            ("", &[]),
            (" ; ,;", &[]),
            ("default-src 'self' https: data: *.a.com:* https://b.com:443/c/%20d/ 'nonce-YQ==' 'Report-Sample'", &[]),
            ("script-src 'NONE'; SANDBOX allow-forms Allow-Scripts; report-to a; upgrade-insecure-requests; block-all-mixed-content; webrtc 'block'", &[]),
            ("trusted-types a b#c 'allow-duplicates'; require-trusted-types-for 'script'; frame-ancestors 'self' https: a.com", &[]),
            ("not-a-directive x", &[(Warning, "Unrecognized directive not-a-directive")]),
            ("img-src: a.com", &[(Error, "Directive name img-src: contains characters outside the range ALPHA / DIGIT / \"-\"")]),
            ("img-src a.com; IMG-SRC b.com", &[(Warning, "Duplicate directive img-src")]),
            ("img-src a.com, img-src b.com", &[]),
            ("img-src", &[(Error, "Source-expression lists cannot be empty (use 'none' instead)")]),
            ("frame-ancestors", &[(Error, "Ancestor-source lists cannot be empty (use 'none' instead)")]),
            ("img-src 'none' a.com", &[(Error, "'none' must not be combined with any other source-expression")]),
            ("frame-ancestors 'none' a.com", &[(Error, "'none' must not be combined with any other ancestor-source")]),
            ("img-src 'bad'", &[(Error, "Unrecognized source-expression 'bad'")]),
            ("img-src 'nonce-'", &[(Error, "Unrecognized source-expression 'nonce-'")]),
            ("img-src a_b.com", &[(Error, "Unrecognized source-expression a_b.com")]),
            ("img-src https://a.com/?b", &[(Error, "Unrecognized source-expression https://a.com/?b")]),
            ("frame-ancestors 'unsafe-inline'", &[(Error, "Unrecognized ancestor-source 'unsafe-inline'")]),
            ("frame-ancestors 'nonce-YQ=='", &[(Error, "Unrecognized ancestor-source 'nonce-YQ=='")]),
            ("img-src * *", &[(Warning, "Duplicate source-expression *")]),
            ("img-src 'self' 'SELF'", &[(Warning, "Duplicate source-expression 'SELF'")]),
            ("img-src a.com a.com", &[(Warning, "Duplicate host a.com")]),
            ("img-src data: DATA:", &[(Warning, "Duplicate scheme DATA:")]),
            ("img-src 'nonce-a' 'nonce-A' 'NONCE-a'", &[(Warning, "Duplicate nonce 'NONCE-a'")]),
            ("img-src Self", &[(Warning, "This host name is unusual, and likely meant to be a keyword that is missing the required quotes: 'Self'.")]),
            ("img-src 'sha256-YQ=='", &[(Warning, "Wrong length for sha256: expected 44, got 4")]),
            (&format!("img-src {SHA256} {SHA256}"), &[(Warning, "Duplicate hash 'sha256-jzgBGA4UWFFmpOBq0JpdsySukE1FrEN5bUpoK8Z29fY='")]),
            (&SHA256.replace("'sha256-jz", "img-src 'sha256-_z"), &[(Warning, "'_' and '-' in hashes can never match actual elements")]),
            ("prefetch-src 'none'", &[(Warning, "The prefetch-src directive has been deprecated")]),
            ("sandbox allow-forms allow-forms", &[(Warning, "Duplicate sandbox keyword allow-forms")]),
            ("sandbox allow-all", &[(Error, "Unrecognized sandbox keyword allow-all")]),
            ("sandbox 'allow-forms'", &[(Error, "Unrecognized sandbox keyword 'allow-forms' - note that sandbox keywords do not have \"'\"s")]),
            ("report-to", &[(Error, "The report-to directive requires a value")]),
            ("report-to a b", &[(Error, "The report-to directive requires exactly one value (found 2)")]),
            ("report-to a/b", &[(Error, "Expecting RFC 7230 token but found \"a/b\"")]),
            (
                "report-uri /a /a",
                &[
                    (Warning, "The report-uri directive has been deprecated in favor of the new report-to directive"),
                    (Info, "Duplicate report-to URI; are you sure you intend to get multiple copies of each report?"),
                ],
            ),
            ("upgrade-insecure-requests 1", &[(Error, "The upgrade-insecure-requests directive does not support values")]),
            ("webrtc", &[(Error, "The webrtc directive requires either 'allow' or 'block'")]),
            ("trusted-types 'none' a", &[(Error, "'none' must not be combined with any other trusted-types value")]),
            ("trusted-types a a", &[(Warning, "Duplicate trusted-types value a")]),
            ("trusted-types 'a'", &[(Error, "Unrecognized trusted-types value 'a'")]),
            ("require-trusted-types-for script", &[(Error, "Unrecognized require-trusted-types-for value script")]),
            ("plugin-types a", &[(Warning, "The plugin-types directive has been deprecated"), (Error, "Expecting media-type but found \"a\"")]),
            (
                "plugin-types */*",
                &[(Warning, "The plugin-types directive has been deprecated"), (Warning, "Media types can only be matched literally. Make sure using `*` is not an oversight.")],
            ),
        ];
        for (text, expected) in cases {
            let expected: Vec<Notice> = expected.iter().map(|(level, text)| (*level, text.to_string())).collect();
            assert_eq!(parse(text).1, expected, "{text}");
        }
    }

    #[test]
    fn sources_let_in_any_host_or_only_their_own() {
        let cases = [
            ("*", [true, true]),
            ("http:", [true, true]),
            ("https:", [false, true]),
            ("wss:", [false, true]),
            ("data:", [false, false]),
            ("http://*", [true, true]),
            ("https://*:443/", [false, true]),
            ("http://*:80", [true, false]),
            ("https://*:80", [false, false]),
            ("http://*:443", [false, true]),
            ("https://*:8443", [false, false]),
            ("https://*:*", [false, true]),
            ("https://*/a", [false, false]),
            ("https://*.org", [false, true]),
            ("https://*.com", [false, false]),
            ("*:443", [false, false]),
            ("a.com", [false, false]),
            ("'self'", [false, false]),
            ("'none'", [false, false]),
            ("", [false, false]),
        ];
        for (source, expected) in cases {
            let (policies, _) = parse(&format!("img-src {source}"));
            assert_eq!([false, true].map(|https| policies[0].allows_any_host(&RESOURCES[2], https)), expected, "{source}");
        }
    }

    #[test]
    fn a_resource_without_a_directive_falls_back_to_another() {
        let open = |text: &str| -> Vec<&str> {
            let (policies, _) = parse(text);
            RESOURCES.iter().filter(|r| policies[0].allows_any_host(r, true)).map(|r| r.name).collect()
        };
        assert_eq!(open("default-src *; form-action 'none'; base-uri a.com; frame-ancestors a.com").len(), 10);
        assert_eq!(open("default-src 'none'; navigate-to 'none'"), ["frame-ancestors", "base-uri"]);
        assert_eq!(open("default-src 'none'; child-src *; sandbox"), ["frame-src", "frame-ancestors", "base-uri"]);
        assert_eq!(
            open("default-src 'none'; script-src *; script-src-elem 'none'; base-uri 'none'; frame-ancestors 'none'; sandbox allow-scripts allow-forms"),
            ["worker-src", "form-action"]
        );
        assert_eq!(open("default-src 'none'; script-src * 'strict-dynamic'; navigate-to 'none'; base-uri 'none'; frame-ancestors 'none'"), ["worker-src"]);
    }

    #[test]
    fn inline_code_runs_unless_something_stops_it() {
        let cases = [
            ("img-src *", (true, true)),
            ("default-src 'unsafe-inline'", (true, true)),
            ("default-src *", (false, false)),
            ("default-src 'unsafe-inline' 'strict-dynamic'", (false, true)),
            ("default-src 'unsafe-inline' 'nonce-YQ=='", (false, false)),
            ("default-src 'unsafe-inline' 'sha256-YQ=='", (false, false)),
            ("default-src 'unsafe-inline'; script-src-elem 'self'; style-src 'self'", (false, false)),
            ("default-src 'unsafe-inline'; sandbox allow-forms", (false, true)),
        ];
        for (text, expected) in cases {
            let (policies, _) = parse(text);
            assert_eq!((policies[0].allows_inline_script(), policies[0].allows_inline_style()), expected, "{text}");
        }
    }

    #[test]
    fn a_meta_element_cannot_hold_every_directive() {
        for name in NOT_IN_META {
            let mut notices = Vec::new();
            let policies = Policy::parse_list(&format!("{name} allow-forms"), true, &mut notices);
            assert!(policies[0].misplaced && policies[0].lists.is_empty() && policies[0].sandbox.is_none(), "{name}");
            assert_eq!(notices.last(), Some(&(Level::Warning, format!("The {name} directive is ignored in a policy delivered via a meta element"))));
        }
        assert!(!Policy::parse_list("img-src *", true, &mut Vec::new())[0].misplaced);
    }
}
