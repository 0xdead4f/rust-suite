use super::http_client::is_whole;
use super::{Bytes, HttpMessage, HttpMode, HttpService, LogEntry, java_regex, java_regex_hit, split_authority, split_host, split_url};
use crate::ui::{Convert, TextCharset};
use parking_lot::{Mutex, RwLock, RwLockWriteGuard};
use regex::{Captures, Regex};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::LazyLock;

/// One include or exclude rule. A prefix rule matches every URL under its prefix, optionally on
/// subdomains too; an advanced rule holds a regex for each of protocol, host, port and file.
///
/// The compiled patterns are cached: the scope is consulted several times per request.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ScopeRule {
    pub enabled: bool,
    /// any | http | https
    pub protocol: String,
    pub host: String,
    pub port: String,
    pub file: String,
    /// `None` for an advanced rule.
    pub prefix: Option<String>,
    pub subdomains: bool,
    #[serde(skip)]
    cache: RuleCache,
}

impl Default for ScopeRule {
    fn default() -> Self {
        ScopeRule {
            enabled: true,
            protocol: "any".to_string(),
            host: String::new(),
            port: String::new(),
            file: String::new(),
            prefix: None,
            subdomains: false,
            cache: RuleCache::default(),
        }
    }
}

/// Each with the text it was built from. A copied rule starts with none and builds its own.
#[derive(Default)]
struct RuleCache(Mutex<CacheState>);

impl Clone for RuleCache {
    fn clone(&self) -> Self {
        RuleCache::default()
    }
}

impl fmt::Debug for RuleCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RuleCache")
    }
}

#[derive(Default)]
struct CacheState {
    host: Option<Compiled>,
    port: Option<Compiled>,
    file: Option<Compiled>,
    parsed: Option<ParsedPrefix>,
}

/// `None` where it does not compile.
struct Compiled {
    source: String,
    pattern: Option<fancy_regex::Regex>,
}

struct ParsedPrefix {
    parsed_for: String,
    scheme: Option<String>,
    host: Option<String>,
    path: String,
    port: i32,
}

impl ScopeRule {
    pub fn new(protocol: &str, host: &str, port: &str, file: &str) -> ScopeRule {
        ScopeRule { protocol: protocol.to_string(), host: host.to_string(), port: port.to_string(), file: file.to_string(), ..ScopeRule::default() }
    }

    /// `None` for text that is not a URL.
    pub fn prefix(prefix: &str, subdomains: bool) -> Option<ScopeRule> {
        let p = Scope::normalise_prefix(Some(prefix))?;
        Some(ScopeRule { prefix: Some(p), subdomains, ..ScopeRule::default() })
    }

    pub fn is_prefix(&self) -> bool {
        self.prefix.is_some()
    }

    pub fn matches(&self, svc: &HttpService, path: Option<&str>) -> bool {
        if !self.enabled {
            return false;
        }
        if let Some(prefix) = &self.prefix {
            return self.matches_prefix(prefix, svc, path);
        }
        self.is_about(svc) && apply(&mut self.cache.0.lock().file, &self.file, path.unwrap_or(""))
    }

    /// Whether this server is one of those an advanced rule names.
    fn is_about(&self, svc: &HttpService) -> bool {
        if !self.protocol.eq_ignore_ascii_case("any") && svc.secure() != self.protocol.eq_ignore_ascii_case("https") {
            return false;
        }
        let mut c = self.cache.0.lock();
        let mut named = |host| in_ip_range(&self.host, host).unwrap_or_else(|| apply(&mut c.host, &self.host, host));
        // A name is the same with a dot at its end.
        let host = named(svc.host()) || svc.host().strip_suffix('.').is_some_and(named);
        host && apply(&mut c.port, &self.port, &svc.port().to_string())
    }

    fn matches_prefix(&self, prefix: &str, svc: &HttpService, path: Option<&str>) -> bool {
        // A plain prefix: /app covers /app/login and /application alike.
        self.path_on(svc, prefix).is_some_and(|p| p.is_empty() || p == "/" || path.unwrap_or("/").starts_with(&p))
    }

    /// The path of a prefix that is about this server.
    fn path_on(&self, svc: &HttpService, prefix: &str) -> Option<String> {
        let mut c = self.cache.0.lock();
        let p = parsed(&mut c.parsed, prefix);
        let p_host = p.host.as_ref()?;
        if let Some(scheme) = &p.scheme
            && svc.secure() != (scheme == "https")
        {
            return None;
        }
        let h = svc.host().to_lowercase();
        let h = h.strip_suffix('.').unwrap_or(&h);
        if h != p_host.strip_suffix('.').unwrap_or(p_host) && !(self.subdomains && h.ends_with(&format!(".{p_host}"))) {
            return None;
        }
        if p.port > 0 && svc.port() != p.port {
            return None;
        }
        Some(p.path.clone())
    }

    /// Whether it matches every path of this server.
    fn covers(&self, svc: &HttpService) -> bool {
        match &self.prefix {
            Some(prefix) => self.enabled && self.path_on(svc, prefix).is_some_and(|p| p.is_empty() || p == "/"),
            None => self.file.trim().is_empty() && self.matches(svc, None),
        }
    }

    /// Whether it may match some path of this server.
    fn concerns(&self, svc: &HttpService) -> bool {
        self.enabled && self.prefix.as_ref().map_or_else(|| self.is_about(svc), |prefix| self.path_on(svc, prefix).is_some())
    }

    /// As [`matches`](Self::matches), for one of the [`readings`] of a path.
    fn matches_reading(&self, svc: &HttpService, path: &str, any_case: bool) -> bool {
        let Some(prefix) = &self.prefix else {
            // The expression may be about the path as it is sent, with its characters encoded.
            let encoded = url::Url::parse("http://localhost").map(|mut url| {
                url.set_path(&Bytes::utf8(path));
                url.path().to_string()
            });
            return self.matches(svc, Some(path)) || encoded.is_ok_and(|p| self.matches(svc, Some(&p)));
        };
        let fold = |s: &str| if any_case { s.to_lowercase() } else { s.to_string() };
        let path = fold(path);
        // A rule typed by the user is Unicode; a message has a character for each byte.
        let of_rule = |p: String| [Bytes::str(p.as_bytes()), p].iter().flat_map(|p| readings(p, RESPELLS)).any(|p| path.starts_with(&fold(&p)));
        self.enabled && self.path_on(svc, prefix).is_some_and(of_rule)
    }

    /// The rule in one line: its prefix, or the parts it constrains, such as `file matches logout`.
    pub fn describe(&self) -> String {
        if let Some(p) = &self.prefix {
            return p.clone();
        }
        let mut b = String::new();
        if !self.protocol.eq_ignore_ascii_case("any") {
            b.push_str(&self.protocol);
            b.push(' ');
        }
        if !self.host.trim().is_empty() {
            b.push_str(&format!("host matches {}; ", Scope::display(self.host.as_str())));
        }
        if !self.port.trim().is_empty() {
            b.push_str(&format!("port {}; ", Scope::display(self.port.as_str())));
        }
        if !self.file.trim().is_empty() {
            b.push_str(&format!("file matches {}; ", Scope::display(self.file.as_str())));
        }
        let s = super::Bytes::trim(&b);
        let s = s.strip_suffix(';').unwrap_or(s);
        if s.is_empty() { "any URL".to_string() } else { s.to_string() }
    }
}

impl fmt::Display for ScopeRule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.describe())
    }
}

/// Whether `host` is an address inside `range`: one address, `10.0.0.0/8`, `10.0.0.1-10.0.0.9` or
/// `10.0.0.1-9`. `None` when `range` is none of these. Names are not looked up.
pub(crate) fn in_ip_range(range: &str, host: &str) -> Option<bool> {
    let (first, last) = ip_range(range)?;
    Some(ip_address(host).is_some_and(|ip| first <= ip && ip <= last))
}

fn ip_address(s: &str) -> Option<IpAddr> {
    let s = s.trim();
    let s = s.strip_prefix('[').and_then(|s| s.strip_suffix(']')).unwrap_or(s);
    s.parse::<IpAddr>().ok().map(|ip| ip.to_canonical())
}

fn ip_range(range: &str) -> Option<(IpAddr, IpAddr)> {
    if let Some((net, bits)) = range.split_once('/') {
        let bits: u32 = bits.trim().parse().ok()?;
        return match ip_address(net)? {
            IpAddr::V4(net) if bits <= 32 => {
                let (net, rest) = (net.to_bits(), u32::MAX.checked_shr(bits).unwrap_or(0));
                Some((Ipv4Addr::from_bits(net & !rest).into(), Ipv4Addr::from_bits(net | rest).into()))
            }
            IpAddr::V6(net) if bits <= 128 => {
                let (net, rest) = (net.to_bits(), u128::MAX.checked_shr(bits).unwrap_or(0));
                Some((Ipv6Addr::from_bits(net & !rest).into(), Ipv6Addr::from_bits(net | rest).into()))
            }
            _ => None,
        };
    }
    let Some((first, last)) = range.split_once('-') else {
        return ip_address(range).map(|ip| (ip, ip));
    };
    let first = ip_address(first)?;
    let last = match (first, last.trim().parse::<u8>()) {
        (IpAddr::V4(ip), Ok(end)) => {
            let [a, b, c, _] = ip.octets();
            Ipv4Addr::new(a, b, c, end).into()
        }
        _ => ip_address(last)?,
    };
    (first.is_ipv4() == last.is_ipv4()).then_some((first, last))
}

/// A blank pattern matches anything. One that does not compile falls back to a substring test, so a
/// half-typed pattern does not silently take the target out of scope.
fn apply(slot: &mut Option<Compiled>, source: &str, value: &str) -> bool {
    if source.trim().is_empty() {
        return true;
    }
    if slot.as_ref().is_none_or(|c| c.source != source) {
        *slot = Some(Compiled { source: source.to_string(), pattern: java_regex(source, true, false) });
    }
    match slot.as_ref().and_then(|c| c.pattern.as_ref()) {
        Some(re) => java_regex_hit(re, value),
        None => value.to_lowercase().contains(&source.to_lowercase()),
    }
}

/// Scheme and host in lower case.
pub(crate) fn split_prefix(url: &str) -> Option<(String, String, Option<i32>, &str)> {
    let (scheme, authority, rest) = split_url(url)?;
    let (host, port) = split_authority(authority)?;
    let path = rest.split(['?', '#']).next().unwrap_or("");
    Some((scheme.to_lowercase(), host.to_lowercase(), port.filter(|&p| p > 0), path))
}

/// A prefix without a scheme takes any scheme and port.
fn parsed<'c>(slot: &'c mut Option<ParsedPrefix>, prefix: &str) -> &'c ParsedPrefix {
    if slot.as_ref().is_none_or(|p| p.parsed_for != prefix) {
        let has_scheme = prefix.contains("://");
        let text = if has_scheme { prefix.to_string() } else { format!("http://{prefix}") };
        let mut p = ParsedPrefix { parsed_for: prefix.to_string(), scheme: None, host: None, path: String::new(), port: 0 };
        if let Some((scheme, host, port, path)) = split_prefix(&text) {
            p.scheme = has_scheme.then_some(scheme);
            p.host = Some(host);
            p.port = port.unwrap_or(match p.scheme.as_deref() {
                None => 0,
                Some("https") => 443,
                Some(_) => 80,
            });
            p.path = path.to_string();
        }
        *slot = Some(p);
    }
    slot.as_ref().expect("parsed above")
}

/// A character of one byte written as two or three, which an old server takes for it.
static OVERLONG: LazyLock<Regex> = LazyLock::new(|| Regex::new("(?:[\u{c0}\u{c1}]|\u{e0}[\u{80}\u{81}])[\u{80}-\u{bf}]").expect("a valid pattern"));

fn character(overlong: &str) -> String {
    let b = Bytes::bytes(overlong);
    char::from((b[b.len() - 2] & 1) << 6 | b[b.len() - 1] & 0x3f).to_string()
}

/// What a server may do to a path before it looks it up. Those before [`RESPELLS`] only spell it in another way.
const STEPS: [fn(&str) -> String; 8] = [
    |p| Bytes::str(&Convert::url_decode(p, TextCharset::Latin1)),
    |p| p.replace('\\', "/"),
    |p| {
        let mut p = p.to_string();
        while p.contains("//") {
            p = p.replace("//", "/");
        }
        p
    },
    |p| p.replace(['\t', '\r', '\n'], ""),
    |p| OVERLONG.replace_all(p, |c: &Captures| character(&c[0])).into_owned(),
    |p| p.split(['?', '#']).next().unwrap_or_default().to_string(),
    |p| p.split('/').map(|s| s.split(';').next().unwrap_or_default()).collect::<Vec<_>>().join("/"),
    resolved,
];
const RESPELLS: usize = 4;
/// A path in ordinary use has a few.
const MAX_READINGS: usize = 100;

/// `path`, and all that the first so many of the [`STEPS`] make of it in any order: one server may stand before another.
fn readings(path: &str, steps: usize) -> Vec<String> {
    let mut all = vec![path.to_string()];
    let mut i = 0;
    while i < all.len() && all.len() <= MAX_READINGS {
        for step in &STEPS[..steps] {
            let next = step(&all[i]);
            if !all.contains(&next) {
                all.push(next);
            }
        }
        i += 1;
    }
    all
}

/// The path with `.` and `..` taken out.
fn resolved(path: &str) -> String {
    let mut out = Vec::new();
    let mut segments = path.split('/').skip(1).peekable();
    while let Some(s) = segments.next() {
        if s == ".." {
            out.pop();
        }
        if s != "." && s != ".." {
            out.push(s);
        } else if segments.peek().is_none() {
            out.push("");
        }
    }
    format!("/{}", out.join("/"))
}

/// The target scope every tool consults. Each rule list has its own lock, so it can be edited while
/// traffic flows.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Scope {
    include: RwLock<Vec<ScopeRule>>,
    exclude: RwLock<Vec<ScopeRule>>,
}

impl Scope {
    pub fn new() -> Scope {
        Scope::default()
    }

    pub fn include(&self) -> Vec<ScopeRule> {
        self.include.read().clone()
    }
    pub fn exclude(&self) -> Vec<ScopeRule> {
        self.exclude.read().clone()
    }
    /// Hold the guard only for the edit.
    pub fn include_mut(&self) -> RwLockWriteGuard<'_, Vec<ScopeRule>> {
        self.include.write()
    }
    /// Hold the guard only for the edit.
    pub fn exclude_mut(&self) -> RwLockWriteGuard<'_, Vec<ScopeRule>> {
        self.exclude.write()
    }

    /// Adds `https://` when no scheme was given, lower-cases the host and drops a default port.
    pub fn normalise_prefix<'a>(text: impl Into<Option<&'a str>>) -> Option<String> {
        let s = super::Bytes::trim(text.into()?);
        if s.is_empty() {
            return None;
        }
        let full = if s.contains("://") { s.to_string() } else { format!("https://{s}") };
        let (scheme, host, port, path) = split_prefix(&full)?;
        let port = match (scheme.as_str(), port) {
            (_, None) | ("https", Some(443)) | ("http", Some(80)) => String::new(),
            (_, Some(port)) => format!(":{port}"),
        };
        Some(format!("{scheme}://{host}{port}{}", if path == "/" { "" } else { path }))
    }

    /// A pattern as readable text, for display or to seed a URL field: without its anchors and without
    /// the `\Q...\E` that rules made from a target have.
    pub fn display<'a>(pattern: impl Into<Option<&'a str>>) -> String {
        let Some(s) = pattern.into() else {
            return String::new();
        };
        let s = s.strip_prefix('^').unwrap_or(s);
        let s = s.strip_suffix('$').unwrap_or(s);
        s.replace("\\Q", "").replace("\\E", "")
    }

    pub fn is_in_scope<'a>(&self, svc: &HttpService, path: impl Into<Option<&'a str>>) -> bool {
        let path = path.into();
        if !self.include.read().iter().any(|r| r.matches(svc, path)) {
            return false;
        }
        !self.exclude.read().iter().any(|r| r.matches(svc, path))
    }

    /// Whether every path of this server is in scope, so that none can lead out of it.
    fn covers(&self, svc: &HttpService) -> bool {
        self.include.read().iter().any(|r| r.covers(svc)) && !self.exclude.read().iter().any(|r| r.concerns(svc))
    }

    /// Whether an exclude rule takes this path, whatever the server makes of it.
    fn excludes(&self, svc: &HttpService, path: &str) -> bool {
        let exclude = self.exclude.read();
        if !exclude.iter().any(|r| r.concerns(svc)) {
            return false;
        }
        let read = readings(path, STEPS.len());
        read.len() > MAX_READINGS || read.iter().any(|p| exclude.iter().any(|r| r.matches_reading(svc, p, true)))
    }

    /// For a request about to be sent: also where its path leads. An exclude rule is asked about whatever the server may
    /// make of the path, an include rule only about where its `..` lead.
    pub fn is_request_in_scope(&self, svc: &HttpService, path: &str) -> bool {
        // `*` is for OPTIONS. A server may find a host in anything else.
        if !(path.is_empty() || path == "*" || path.starts_with('/')) {
            return false;
        }
        let path = if path.is_empty() { "/" } else { path };
        if self.covers(svc) {
            return true;
        }
        if !self.is_in_scope(svc, path) {
            return false;
        }
        let include = self.include.read();
        let led_out = |p: &String| {
            let to = resolved(p);
            to != *p && !include.iter().any(|r| r.matches_reading(svc, &to, false))
        };
        let read = readings(path, STEPS.len());
        read.len() <= MAX_READINGS && !read.iter().any(led_out) && !self.excludes(svc, path)
    }

    /// As [`is_request_in_scope`](Self::is_request_in_scope), for the whole request. Over HTTP/1 it goes out as it is written,
    /// and a server may find another request in it, or another path in its first line. One server may also stand for several
    /// sites, and take the one to ask from the target or from the Host header.
    pub fn is_message_in_scope(&self, svc: &HttpService, request: &HttpMessage, mode: HttpMode) -> bool {
        let path = request.path();
        // As it is written, and as the name of a site on this server: some take what is before an `@`.
        let sites = |url: String| {
            let authority = split_url(&url).map_or(&*url, |(_, authority, _)| authority).split(['/', '\\', '?', '#']).next();
            let here = authority.into_iter().flat_map(|a| a.split('@')).filter_map(split_host).filter(|(host, _)| !host.is_empty());
            let here = here.map(|(host, _)| HttpService::new(host, svc.port(), svc.secure()));
            HttpService::parse(&url).into_iter().chain(here).collect::<Vec<_>>()
        };
        let named = request.headers("Host").into_iter().map(|host| format!("{}://{host}", svc.protocol())).chain([request.request_target()]);
        if named.flat_map(sites).any(|site| self.excludes(&site, &path)) || !self.is_request_in_scope(svc, &path) {
            return false;
        }
        mode != HttpMode::Http1 || is_one_request(request) || (self.covers(svc) && !self.names_excluded(svc, request))
    }

    /// Whether any word of the request is the name of a site on this server with something out of scope.
    fn names_excluded(&self, svc: &HttpService, request: &HttpMessage) -> bool {
        let exclude = self.exclude.read();
        let text = Bytes::str(request.raw());
        let words = text.split(|c: char| !c.is_alphanumeric() && !"-._".contains(c)).filter(|word| !word.is_empty() && !exclude.is_empty());
        words.map(|word| HttpService::new(word, svc.port(), svc.secure())).any(|site| exclude.iter().any(|r| r.concerns(&site)))
    }

    /// Reads the path from the entry's snapshot, so nothing is loaded from disk.
    pub fn is_entry_in_scope(&self, e: &LogEntry) -> bool {
        let path = if e.has_request() { e.request_path() } else { "/".to_string() };
        self.is_in_scope(e.service(), Some(path.as_str()))
    }

    pub fn prefix_for(svc: &HttpService, path: Option<&str>, whole_host: bool) -> Option<String> {
        let tail = if whole_host { "" } else { path.unwrap_or("") };
        Self::normalise_prefix(Some(format!("{}{tail}", svc.url()).as_str()))
    }

    pub fn include_url(&self, svc: &HttpService, path: Option<&str>, whole_host: bool) {
        let Some(p) = Self::prefix_for(svc, path, whole_host) else {
            return;
        };
        add_prefix(&mut self.include.write(), &p);
    }

    pub fn exclude_url(&self, svc: &HttpService, path: Option<&str>, whole_host: bool) {
        let Some(p) = Self::prefix_for(svc, path, whole_host) else {
            return;
        };
        add_prefix(&mut self.exclude.write(), &p);
    }

    /// Removes the include rule for exactly that prefix, or adds an exclude rule when a wider rule
    /// includes it.
    pub fn remove_url(&self, svc: &HttpService, path: Option<&str>, whole_host: bool) {
        let Some(p) = Self::prefix_for(svc, path, whole_host) else {
            return;
        };
        let removed = {
            let mut include = self.include.write();
            let before = include.len();
            include.retain(|r| r.prefix.as_deref() != Some(p.as_str()));
            include.len() != before
        };
        if !removed && self.is_in_scope(svc, if whole_host { Some("/") } else { path }) {
            self.exclude_url(svc, path, whole_host);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.include.read().is_empty()
    }
}

fn add_prefix(rules: &mut Vec<ScopeRule>, p: &str) {
    if let Some(r) = rules.iter_mut().find(|r| r.prefix.as_deref() == Some(p)) {
        r.enabled = true;
        return;
    }
    if let Some(r) = ScopeRule::prefix(p, false) {
        rules.push(r);
    }
}

/// Whether no server can find another request in this one, or another path in its first line.
pub(crate) fn is_one_request(request: &HttpMessage) -> bool {
    let line = request.start_line();
    matches!(line.split([' ', '\t']).collect::<Vec<_>>()[..], [_, target, version] if !target.is_empty() && version.starts_with("HTTP/")) && is_whole(request)
}
