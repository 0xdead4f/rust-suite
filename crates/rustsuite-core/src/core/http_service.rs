use super::Bytes;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::fmt;
use std::hash::{Hash, Hasher};

/// A remote endpoint. Equality, hashing and ordering ignore the host's case; the port is
/// range-checked only on connect.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct HttpService {
    host: String,
    port: i32,
    secure: bool,
}

impl HttpService {
    pub fn new(host: impl Into<String>, port: i32, secure: bool) -> Self {
        HttpService { host: host.into(), port, secure }
    }

    pub fn host(&self) -> &str {
        &self.host
    }
    pub fn port(&self) -> i32 {
        self.port
    }
    pub fn secure(&self) -> bool {
        self.secure
    }
    pub fn protocol(&self) -> &'static str {
        if self.secure { "https" } else { "http" }
    }

    pub fn default_port(&self) -> bool {
        self.port == if self.secure { 443 } else { 80 }
    }

    pub fn url(&self) -> String {
        if self.default_port() { format!("{}://{}", self.protocol(), self.host) } else { format!("{}://{}:{}", self.protocol(), self.host, self.port) }
    }

    pub fn parse(url: &str) -> Option<HttpService> {
        let (scheme, authority, _) = split_url(Bytes::trim(url))?;
        let (host, port) = split_authority(authority)?;
        let secure = scheme.eq_ignore_ascii_case("https");
        Some(HttpService::new(host, port.unwrap_or(if secure { 443 } else { 80 }), secure))
    }
}

/// Whether a redirect from one to the other stays on the site.
pub fn on_site(from: &HttpService, to: &HttpService) -> bool {
    from.host().eq_ignore_ascii_case(to.host()) && from.port() == to.port()
}

/// A URL's scheme, authority and the rest (from the first `/`, `?` or `#`), every byte as typed:
/// a library's parser encodes and tidies what a tester means to send.
pub fn split_url(url: &str) -> Option<(&str, &str, &str)> {
    let (scheme, after) = url.split_once("://")?;
    let named = scheme.starts_with(|c: char| c.is_ascii_alphabetic()) && scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c));
    let (authority, rest) = after.split_at(after.find(['/', '?', '#']).unwrap_or(after.len()));
    named.then_some((scheme, authority, rest))
}

/// Whether it is a token of HTTP, such as a method or the name of a header.
pub(crate) fn is_token(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

/// A request target starts at the root, though a URL may go from its host straight to a query.
pub fn rooted(target: &str) -> String {
    if target.starts_with('/') { target.to_string() } else { format!("/{target}") }
}

/// The host (IPv6 in its brackets) without the user name and password, and what follows it.
pub(crate) fn split_host(authority: &str) -> Option<(&str, &str)> {
    let named = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let end = if named.starts_with('[') { named.find(']')? + 1 } else { named.find(':').unwrap_or(named.len()) };
    Some(named.split_at(end))
}

/// The host and port, without the user name and password.
pub(crate) fn split_authority(authority: &str) -> Option<(&str, Option<i32>)> {
    let (host, port) = split_host(authority)?;
    if host.is_empty() || host.contains(|c: char| c.is_whitespace() || c.is_control()) {
        return None;
    }
    match port.strip_prefix(':') {
        Some("") => Some((host, None)),
        Some(p) => Some((host, Some(p.parse::<u16>().ok()?.into()))),
        None => port.is_empty().then_some((host, None)),
    }
}

fn folded(host: &str) -> impl Iterator<Item = char> + '_ {
    host.chars().flat_map(char::to_lowercase)
}

impl fmt::Display for HttpService {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.url())
    }
}

impl PartialEq for HttpService {
    fn eq(&self, o: &Self) -> bool {
        self.port == o.port && self.secure == o.secure && folded(&self.host).eq(folded(&o.host))
    }
}

impl Eq for HttpService {}

impl Hash for HttpService {
    fn hash<H: Hasher>(&self, h: &mut H) {
        for c in folded(&self.host) {
            c.hash(h);
        }
        self.port.hash(h);
        self.secure.hash(h);
    }
}

impl Ord for HttpService {
    fn cmp(&self, o: &Self) -> Ordering {
        folded(&self.host).cmp(folded(&o.host)).then(self.port.cmp(&o.port)).then(self.secure.cmp(&o.secure))
    }
}

impl PartialOrd for HttpService {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> Option<(String, i32, bool)> {
        HttpService::parse(s).map(|h| (h.host().to_string(), h.port(), h.secure()))
    }

    #[test]
    fn parse_takes_any_host_a_tester_may_meet() {
        assert_eq!(p("https://example.org"), Some(("example.org".into(), 443, true)));
        assert_eq!(p(" http://example.org:8080/a?b#c "), Some(("example.org".into(), 8080, false)));
        assert_eq!(p("HTTPS://Ex.ORG:"), Some(("Ex.ORG".into(), 443, true)));
        assert_eq!(p("http://u:pw@h"), Some(("h".into(), 80, false)));
        assert_eq!(p("http://[::1]:9"), Some(("[::1]".into(), 9, false)));
        assert_eq!(p("http://[fe80::1%eth0]"), Some(("[fe80::1%eth0]".into(), 80, false)));
        assert_eq!(p("http://10.0.0.1"), Some(("10.0.0.1".into(), 80, false)));
        assert_eq!(p("ftp://99999999999.com"), Some(("99999999999.com".into(), 80, false)));
        assert_eq!(p("wss://h:443"), Some(("h".into(), 443, false)));
        for (odd, host) in [
            ("http://h/ü", "h"),
            ("http://h/a b|{{7*7}}", "h"),
            ("http://h/%zz", "h"),
            ("http://my_host", "my_host"),
            ("http://-a-.1b", "-a-.1b"),
            ("http://256.1.1", "256.1.1"),
            ("http://hösT", "hösT"),
        ] {
            assert_eq!(p(odd), Some((host.into(), 80, false)), "{odd}");
        }
        for bad in ["example.org", "localhost:8080", "http://", "http:///p", "http://a b", "http://h:abc", "http://h:99999999999", "1http://x", "http://[::1", "http://[::1]x"] {
            assert_eq!(p(bad), None, "{bad}");
        }
    }

    #[test]
    fn identity_ignores_host_case() {
        let a = HttpService::new("Example.ORG", 80, false);
        let b = HttpService::new("example.org", 80, false);
        assert_eq!(a, b);
        assert_eq!(a.cmp(&b), Ordering::Equal);
        assert!(HttpService::new("a", 80, false) < HttpService::new("B", 1, false));
        assert_eq!(a.url(), "http://Example.ORG");
        assert_eq!(HttpService::new("h", 8443, true).to_string(), "https://h:8443");
    }
}
