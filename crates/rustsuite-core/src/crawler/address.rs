//! The addresses of a crawl: where a link leads, always written in one way, and what makes two requests the same.

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::fmt::Write;
use std::net::Ipv6Addr;
use std::sync::LazyLock;

use regex::{Captures, Regex};

use super::{CrawlOptions, Parameters};
use crate::core::{Bytes, HttpService, JavaPattern, java_regex_hit, split_url};
use crate::ui::{Convert, TextCharset};

/// Of a link and its base together. No server takes a longer address, and a page with a long base may have many links.
const MAX_LENGTH: usize = 16 * 1024;

/// Those a link may lead to. All but the first two are listed, and never fetched.
const SCHEMES: [&str; 4] = ["http", "https", "ftp", "file"];

/// Parameters that hold a session, or a token against cross-site request forgery.
const SESSION_NAMES: [&str; 13] =
    ["_token", "authenticity_token", "asp.net_sessionid", "aspsessionid", "cfid", "cftoken", "jsessionid", "phpsessid", "sessid", "sid", "siteserver", "viewstate", "zenid"];
/// In the name of any other that holds such a token.
const TOKEN_WORDS: [&str; 3] = ["csrf", "xsrf", "requestverificationtoken"];

/// Where `url` leads when it is relative to `base`, which may be empty for a `url` that is absolute.
///
/// The address is absolute and in ASCII, fit to be sent. Two links to one place come out the same: the scheme and the host are in
/// lower case, there is no user name, default port or fragment, the path has no `.`, `..` or empty segment, and the parameters are
/// sorted. What is escaped stays as it is, and what may not be in an address is escaped. Parameters by which addresses never
/// differ are left out: those that hold a session or an anti-CSRF token, and [`CrawlOptions::irrelevant_parameters`].
///
/// `None` for one that leads to no server, such as `mailto:` or a script.
pub fn canonical(url: &str, base: &str, options: &CrawlOptions) -> Option<String> {
    if url.len().saturating_add(base.len()) > MAX_LENGTH {
        return None;
    }
    let mut address = resolve(base, url);
    if !is_legal(&address) {
        // It was never escaped, so `%` and `#` are not special in it either.
        address = escape(&address, b"");
    }
    let (scheme, _, rest) = split_url(&address)?;
    let scheme = scheme.to_ascii_lowercase();
    let service = HttpService::parse(&address).filter(|s| SCHEMES.contains(&scheme.as_str()) && is_host(s.host()))?;
    let port = if service.default_port() { String::new() } else { format!(":{}", service.port()) };
    let rest = escape(rest.split('#').next().unwrap_or_default(), b"%");
    let (path, query) = rest.split_once('?').unwrap_or((&rest, ""));
    let path = follow_dots(path, true).replace("%7E", "~");
    let kept: Vec<String> = parameters(query)
        .into_iter()
        .filter(|(name, _)| !is_irrelevant(name, options))
        .map(|(name, value)| if value.is_empty() { name.into() } else { format!("{name}={value}") })
        .collect();
    let mark = if kept.is_empty() { "" } else { "?" };
    Some(format!("{scheme}://{}{port}{path}{mark}{}", service.host().to_ascii_lowercase(), kept.join("&")))
}

/// What says whether a request was made already: two with the same identity are the same to a crawl.
///
/// `url` is as [`canonical`] writes it, and counts as [`CrawlOptions::parameters`] and [`CrawlOptions::odata`] say. Of the `body`
/// of a form, the parameters that [`canonical`] leaves out do not count, nor any `..._token`.
pub fn identity(method: &str, url: &str, body: &str, options: &CrawlOptions) -> String {
    let is_form = ["POST", "PUT"].iter().any(|with| method.eq_ignore_ascii_case(with));
    let body = if is_form { relevant_form(body, options) } else { body.into() };
    format!("{method} {}\n{body}", relevant_address(url, options))
}

fn relevant_form(body: &str, options: &CrawlOptions) -> String {
    let pairs = body.trim_end_matches('&').split('&').map(|pair| (pair, pair.split_once('=').unwrap_or((pair, ""))));
    // A `page_token` counts in a query only: in a form such a name has another value on every page, as the `user_token` of DVWA.
    let is_token = |name: &str| name.to_ascii_lowercase().ends_with("_token");
    let kept = pairs.filter(|(_, (name, _))| !is_token(name) && !is_irrelevant(name, options)).map(|(pair, (name, value))| if value.is_empty() { name } else { pair });
    kept.collect::<Vec<_>>().join("&")
}

fn relevant_address(url: &str, options: &CrawlOptions) -> String {
    if options.parameters == Parameters::UseAll {
        return url.into();
    }
    let (path, query) = url.split_once('?').unwrap_or((url, ""));
    let mut address = if options.odata { without_keys(path, options.parameters) } else { path.into() };
    if options.parameters == Parameters::IgnoreValues {
        let names: BTreeSet<&str> = parameters(query).into_iter().map(|(name, _)| name).filter(|name| !name.is_empty() && !is_irrelevant(name, options)).collect();
        for (i, name) in names.into_iter().enumerate() {
            address.push(if i == 0 { '?' } else { '&' });
            address.push_str(name);
        }
    }
    address
}

/// An OData path without the keys in it, or with their names only.
fn without_keys(path: &str, parameters: Parameters) -> String {
    static ONE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(/[\w%]*)\([\w']*\)").expect("static pattern"));
    static SEVERAL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(/[\w%]*)\((.*)\)").expect("static pattern"));
    static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"([\w%]*)=[\w']*").expect("static pattern"));
    if let Cow::Owned(cleaned) = ONE.replace(path, "$1()") {
        return cleaned;
    }
    let names = |keys: &str| NAME.captures_iter(keys).map(|key| key[1].to_string()).collect::<Vec<_>>().join(",");
    let cleaned = SEVERAL.replace(path, |found: &Captures| {
        let names = if parameters == Parameters::IgnoreValues { names(&found[2]) } else { String::new() };
        format!("{}({names})", &found[1])
    });
    cleaned.into_owned()
}

/// Whether requests never differ by the parameter `name`, which may be escaped.
fn is_irrelevant(name: &str, options: &CrawlOptions) -> bool {
    let plain = String::from_utf8_lossy(&Convert::url_decode(name, TextCharset::UTF8)).into_owned();
    let lower = plain.to_lowercase();
    SESSION_NAMES.contains(&lower.as_str())
        || TOKEN_WORDS.iter().any(|word| lower.contains(word))
        // As Symfony has it, in `user[_token]`.
        || lower.ends_with("[_token]")
        || options.irrelevant_parameters.iter().any(|p| [name, &plain, &lower].iter().any(|name| p == name || matches_whole(p, name)))
}

/// Whether `pattern`, one of the user's, matches all of `text`. One that does not compile matches nothing.
pub(super) fn matches_whole(pattern: &str, text: &str) -> bool {
    JavaPattern::cached(&format!(r"\A(?:{pattern})\z"), 0).is_some_and(|re| java_regex_hit(&re, text))
}

/// The names and values in a query, as they are there but sorted, and each pair once.
fn parameters(query: &str) -> BTreeSet<(&str, &str)> {
    query.split('&').filter(|pair| !matches!(*pair, "" | "=")).map(|pair| pair.split_once('=').unwrap_or((pair, ""))).collect()
}

/// An address taken apart as RFC 1808 has it.
#[derive(Clone, Copy)]
struct Parts<'a> {
    scheme: Option<&'a str>,
    location: Option<&'a str>,
    path: &'a str,
    parameters: Option<&'a str>,
    query: Option<&'a str>,
    fragment: Option<&'a str>,
}

impl<'a> Parts<'a> {
    fn of(url: &'a str) -> Self {
        fn cut(text: &str, at: char) -> (&str, Option<&str>) {
            text.split_once(at).map_or((text, None), |(before, after)| (before, Some(after)))
        }
        let is_scheme = |s: &str| s.starts_with(char::is_alphabetic) && s.chars().all(|c| c.is_alphanumeric() || ".+-".contains(c));
        let (url, fragment) = cut(url, '#');
        let (scheme, url) = url.split_once(':').filter(|(scheme, _)| is_scheme(scheme)).map_or((None, url), |(scheme, rest)| (Some(scheme), rest));
        let (location, url) = match url.strip_prefix("//") {
            Some(rest) => {
                let end = rest.find('/').or_else(|| rest.find('?')).or_else(|| rest.find(';')).unwrap_or(rest.len());
                (Some(&rest[..end]), &rest[end..])
            }
            None => (None, url),
        };
        let (url, query) = cut(url, '?');
        let (path, parameters) = cut(url, ';');
        Parts { scheme, location, path, parameters, query, fragment }
    }
}

/// `url` made absolute as RFC 1808 says in section 4, except that nothing climbs above the root.
fn resolve(base: &str, url: &str) -> String {
    let (base, url) = (Parts::of(Bytes::trim(base)), Bytes::trim(url));
    let mut to = if url.is_empty() { base } else { Parts::of(url) };
    let joined;
    if to.scheme.is_none() {
        to.scheme = base.scheme;
        if to.location.is_none() {
            to.location = base.location;
            if to.path.starts_with('/') {
                while let Some(rest) = to.path.strip_prefix("/..").filter(|rest| rest.is_empty() || rest.starts_with('/')) {
                    to.path = rest;
                }
            } else if to.path.is_empty() {
                to.path = base.path;
                if to.parameters.is_none() {
                    to.parameters = base.parameters;
                    to.query = to.query.or(base.query);
                }
            } else {
                let folder = base.path.rfind('/').map_or("", |end| &base.path[..=end]);
                joined = follow_dots(&format!("{folder}{}", to.path), false);
                to.path = &joined;
            }
        }
    }
    let mut address = String::new();
    for (before, part, after) in [("", to.scheme, ":"), ("//", to.location, ""), ("", Some(to.path), ""), (";", to.parameters, ""), ("?", to.query, ""), ("#", to.fragment, "")] {
        if let Some(part) = part {
            address.extend([before, part, after]);
        }
    }
    address
}

/// `path` from the root on, without its `.` segments, and without its `..` and the segments these take back. That of a `whole`
/// address also loses its empty segments, but keeps a `..` that it ends in above the root.
fn follow_dots(path: &str, whole: bool) -> String {
    let mut kept: Vec<&str> = Vec::new();
    for piece in path.strip_prefix('/').unwrap_or(path).split_inclusive('/') {
        match piece.strip_suffix('/').unwrap_or(piece) {
            "." => {}
            "" if whole => {}
            ".." => {
                if kept.pop().is_none() && whole && piece == ".." {
                    kept.push(piece);
                }
            }
            _ => kept.push(piece),
        }
    }
    format!("/{}", kept.concat())
}

/// Whether nothing in `address` has to be escaped. Letters of any language may stay in it for now.
fn is_legal(address: &str) -> bool {
    let bytes = address.as_bytes();
    let path = split_url(address).and_then(|(_, _, rest)| rest.split(['?', '#']).next()).unwrap_or_default();
    let legal = |(at, c): (usize, char)| match c {
        '#' | '[' | ']' => true,
        '%' => bytes.get(at + 1..at + 3).is_some_and(|hex| hex.iter().all(u8::is_ascii_hexdigit)),
        _ if c.is_ascii() => is_plain(c as u8),
        _ => !c.is_whitespace() && !c.is_control(),
    };
    !path.contains(['[', ']']) && address.matches('#').count() <= 1 && address.char_indices().all(legal)
}

fn is_plain(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b";/?:@&=+$,-_.!~*'()".contains(&b)
}

/// `text` with every byte escaped that is neither plain nor in `keep`.
pub(super) fn escape(text: impl AsRef<[u8]>, keep: &[u8]) -> String {
    let text = text.as_ref();
    let mut escaped = String::with_capacity(text.len());
    for &b in text {
        if is_plain(b) || keep.contains(&b) {
            escaped.push(b.into());
        } else {
            let _ = write!(escaped, "%{b:02X}");
        }
    }
    escaped
}

/// The name of a file or a folder, or a path of them, as it is in an address.
pub(super) fn from_name(name: &str) -> String {
    escape(name, b"").replace('?', "%3F")
}

/// Whether `host` is an IP address or a name as DNS has them. A `_` may be in it, as in names on local networks.
fn is_host(host: &str) -> bool {
    if let Some(ip) = host.strip_prefix('[') {
        return ip.strip_suffix(']').is_some_and(|ip| ip.parse::<Ipv6Addr>().is_ok());
    }
    let labels: Vec<&str> = host.strip_suffix('.').unwrap_or(host).split('.').collect();
    let is_label = |l: &&str| !l.is_empty() && !l.starts_with('-') && !l.ends_with('-') && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    let is_ip = || labels.len() == 4 && labels.iter().all(|l| l.parse::<u8>().is_ok());
    let is_name = || labels.len() == 1 || labels.last().is_some_and(|l| !l.starts_with(|c: char| c.is_ascii_digit()));
    labels.iter().all(is_label) && (is_name() || is_ip())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn canonical_of(url: &str) -> Option<String> {
        canonical(url, "", &CrawlOptions::default())
    }

    #[test]
    fn a_link_is_resolved_as_rfc_1808_says() {
        let rfc = "http://a/b/c/d;p?q#f";
        for (base, url, expected) in [
            (rfc, "g:h", "g:h"),
            (rfc, "g", "http://a/b/c/g"),
            (rfc, "./g", "http://a/b/c/g"),
            (rfc, "g/", "http://a/b/c/g/"),
            (rfc, "/g", "http://a/g"),
            (rfc, "//g", "http://g"),
            (rfc, "?y", "http://a/b/c/d;p?y"),
            (rfc, "g?y", "http://a/b/c/g?y"),
            (rfc, "g?y/./x", "http://a/b/c/g?y/./x"),
            (rfc, "#s", "http://a/b/c/d;p?q#s"),
            (rfc, "g#s", "http://a/b/c/g#s"),
            (rfc, "g#s/./x", "http://a/b/c/g#s/./x"),
            (rfc, "g?y#s", "http://a/b/c/g?y#s"),
            (rfc, ";x", "http://a/b/c/d;x"),
            (rfc, "g;x", "http://a/b/c/g;x"),
            (rfc, "g;x?y#s", "http://a/b/c/g;x?y#s"),
            (rfc, ".", "http://a/b/c/"),
            (rfc, "./", "http://a/b/c/"),
            (rfc, "..", "http://a/b/"),
            (rfc, "../", "http://a/b/"),
            (rfc, "../g", "http://a/b/g"),
            (rfc, "../..", "http://a/"),
            (rfc, "../../", "http://a/"),
            (rfc, "../../g", "http://a/g"),
            (rfc, "", rfc),
            (rfc, "../../../g", "http://a/g"),
            (rfc, "../../../../g", "http://a/g"),
            (rfc, "/../g", "http://a/g"),
            (rfc, "/./g", "http://a/./g"),
            (rfc, "g.", "http://a/b/c/g."),
            (rfc, ".g", "http://a/b/c/.g"),
            (rfc, "g..", "http://a/b/c/g.."),
            (rfc, "..g", "http://a/b/c/..g"),
            (rfc, "./../g", "http://a/b/g"),
            (rfc, "./g/.", "http://a/b/c/g/"),
            (rfc, "g/./h", "http://a/b/c/g/h"),
            (rfc, "g/../h", "http://a/b/c/h"),
            (rfc, "http:g", "http:g"),
            (rfc, "http:", "http:"),
            ("http://www.abc.de", "/xy/z", "http://www.abc.de/xy/z"),
            ("http://www.abc.de", "xyz", "http://www.abc.de/xyz"),
            ("http://www.abc.de/w/x", "y/z", "http://www.abc.de/w/y/z"),
            ("http://www.abc.de#anchor", "y", "http://www.abc.de/y"),
            ("http://www.abc.de?y=z", "test", "http://www.abc.de/test"),
            ("http://www.abc.de;y;z", "test", "http://www.abc.de/test"),
            ("http://www.abc.de/x?y=z&u=v#123", "", "http://www.abc.de/x?y=z&u=v#123"),
            ("http://base.url", "http://www.abc.de/x?y=z&u=v#123", "http://www.abc.de/x?y=z&u=v#123"),
            ("https://base.url", "//www.test.com", "https://www.test.com"),
            ("http://abc.de/123", "?x=y", "http://abc.de/123?x=y"),
            ("http://abc.de/123", ";x=y", "http://abc.de/123;x=y"),
            ("http://abc.de/123", "#test", "http://abc.de/123#test"),
            ("http://abc.de/123/xyz", "../test", "http://abc.de/test"),
            ("http://abc.de/./", "test/./xyz/./123", "http://abc.de/test/xyz/123"),
            ("http://abc.de", "test/.", "http://abc.de/test/"),
            ("http://abc.de/x/../", "y/../z/../test/123/..", "http://abc.de/test/"),
            // The name of a file may start with dots.
            ("http://a/x", "/..g", "http://a/..g"),
            (" http://a/x ", "\n y\t", "http://a/y"),
        ] {
            assert_eq!(resolve(base, url), expected, "{url:?} at {base:?}");
        }
    }

    #[test]
    fn an_address_is_written_in_one_way() {
        for (url, expected) in [
            ("http://example.com:80/", "http://example.com/"),
            ("http://example.com:443/", "http://example.com:443/"),
            ("https://example.com:443/", "https://example.com/"),
            ("https://example.com:80/", "https://example.com:80/"),
            ("http://example.com", "http://example.com/"),
            ("http://example.com/", "http://example.com/"),
            ("https://example.com/", "https://example.com/"),
            ("ftp://example.com/", "ftp://example.com/"),
            ("http://example.com/../../x", "http://example.com/x"),
            ("http://example.com/a//b/c//", "http://example.com/a/b/c/"),
            ("http://example.com/a/./b/./c", "http://example.com/a/b/c"),
            ("http://example.com/..", "http://example.com/.."),
            ("http://example.com/path/%C3%A1/", "http://example.com/path/%C3%A1/"),
            ("http://example.com/path/?par%C3%A2m=v%C3%A3lue", "http://example.com/path/?par%C3%A2m=v%C3%A3lue"),
            ("http://example.com/?par%26am%3D1=val%26u%3De1", "http://example.com/?par%26am%3D1=val%26u%3De1"),
            ("http://example.com/?name1=value1.1&name1=value1.2&name2=value2&name2=value3", "http://example.com/?name1=value1.1&name1=value1.2&name2=value2&name2=value3"),
            ("http://example.com/?&name2=value2&name3=value3&name1=value1.2&name1=value1.1", "http://example.com/?name1=value1.1&name1=value1.2&name2=value2&name3=value3"),
            // Beside ZAP's cases.
            ("HTTP://User:pw@EXAMPLE.com:/A?#top", "http://example.com/A"),
            ("http://example.com:8080?b&a=&a=&=&=c", "http://example.com:8080/?=c&a&b"),
            ("http://example.com/%7Eme/a/b/../c;v=1/.", "http://example.com/~me/a/c;v=1/"),
            ("http://[::1]:81/a?x[]=1", "http://[::1]:81/a?x%5B%5D=1"),
            ("http://my_host.local/", "http://my_host.local/"),
            ("http://127.0.0.1/", "http://127.0.0.1/"),
            // Letters are escaped, and what is escaped stays.
            ("http://example.com/\u{e9}%20?\u{e9}=1", "http://example.com/%C3%A9%20?%C3%A9=1"),
            // What was never escaped is escaped whole.
            ("http://example.com/a b%20c?d|e#f", "http://example.com/a%20b%2520c?d%7Ce%23f"),
            ("http://example.com/100%", "http://example.com/100%25"),
            ("http://example.com/a[1]", "http://example.com/a%5B1%5D"),
        ] {
            assert_eq!(canonical_of(url).as_deref(), Some(expected), "{url}");
            assert_eq!(canonical_of(expected).as_deref(), Some(expected), "{expected} again");
        }
    }

    #[test]
    fn a_relative_address_starts_at_its_base() {
        let base = "http://example.com/path/";
        for (url, expected) in [
            ("relative", "http://example.com/path/relative"),
            ("a/b/c", "http://example.com/path/a/b/c"),
            ("../", "http://example.com/"),
            ("../../..", "http://example.com/"),
            ("/absolute/path", "http://example.com/absolute/path"),
            ("", "http://example.com/path/"),
        ] {
            assert_eq!(canonical(url, base, &CrawlOptions::default()).as_deref(), Some(expected), "{url}");
        }
    }

    #[test]
    fn what_has_no_server_leads_nowhere() {
        for url in [
            "javascript:",
            "javascript://Something",
            "javascript:ignore()",
            "mailto:",
            "mailto:ignore@example.com",
            "tel:",
            "tel:+1-900-555-0191",
            "//",
            "",
            "relative",
            "http:",
            "http:g",
            "http://",
            "http:///path",
            "data:text/html,http://example.com/",
            "ws://example.com/",
            "http://a..b/",
            "http://-a/",
            "http://1.2.3.256/",
            "http://${host}/",
            "http://example.com:x/",
            "http://[::1/",
        ] {
            assert_eq!(canonical_of(url), None, "{url}");
        }
        assert_eq!(canonical("a", &format!("http://example.com/{}/", "a".repeat(MAX_LENGTH)), &CrawlOptions::default()), None);
    }

    #[test]
    fn parameters_that_say_nothing_are_left_out() {
        let url = "http://example.com/?name1=value1&name2=value2&name3=value3";
        let named = |names: &[&str]| CrawlOptions { irrelevant_parameters: names.iter().map(|n| n.to_string()).collect(), ..Default::default() };
        for (names, expected) in [
            (&["name1", "name3"][..], "http://example.com/?name2=value2"),
            (&["name[13]"], "http://example.com/?name2=value2"),
            (&["name", "("], url),
            (&["Name1"], url),
            (&["name.*"], "http://example.com/"),
        ] {
            assert_eq!(canonical(url, "", &named(names)).as_deref(), Some(expected), "{names:?}");
        }
        let tagged = "http://example.com/?UTM_Source=x&pageId=1";
        assert_eq!(canonical_of(tagged).as_deref(), Some("http://example.com/?pageId=1"));
        assert_eq!(canonical(tagged, "", &named(&["pageId"])).as_deref(), Some("http://example.com/?UTM_Source=x"));
        let tokens = "http://example.com/?JSESSIONID=1&sid=2&my_csrf_field=3&authenticity_token=4&side=5&page_token=6&user[_token]=7&xsrf_token=8";
        assert_eq!(canonical_of(tokens).as_deref(), Some("http://example.com/?page_token=6&side=5"));
        assert_eq!(canonical("http://example.com/?x[]=1&y=2", "", &named(&["x[]"])).as_deref(), Some("http://example.com/?y=2"));
    }

    #[test]
    fn an_address_counts_as_the_options_say() {
        use Parameters::*;
        let two = "http://example.com/path/?par%3Dam1=val%26ue1&par%26am2=val%3Due2";
        let same = "http://example.com/path/?param1=value1.1&param1=value1.2&param2=value2";
        let many = "http://example.com/path/?param%5B%5D=value1.1&param%5B%5D=value1.2&param2=value2";
        for (parameters, odata, url, expected) in [
            (UseAll, false, "http://example.com/path/%C3%A1/?par%C3%A2m=v%C3%A3lue", "http://example.com/path/%C3%A1/?par%C3%A2m=v%C3%A3lue"),
            (IgnoreValues, false, "http://example.com/path/%C3%A1/?par%C3%A2m=v%C3%A3lue1", "http://example.com/path/%C3%A1/?par%C3%A2m"),
            (IgnoreAll, false, "http://example.com/path/%C3%A1/?par%C3%A2m=v%C3%A3lue", "http://example.com/path/%C3%A1/"),
            (UseAll, false, two, two),
            (IgnoreValues, false, two, "http://example.com/path/?par%26am2&par%3Dam1"),
            (IgnoreAll, false, two, "http://example.com/path/"),
            (UseAll, false, many, many),
            (IgnoreValues, false, same, "http://example.com/path/?param1&param2"),
            (IgnoreAll, false, same, "http://example.com/path/"),
            (UseAll, false, "http://host:9001/myservlet", "http://host:9001/myservlet"),
            (IgnoreAll, false, "http://host:9001/myservlet", "http://host:9001/myservlet"),
            (IgnoreValues, false, "http://host:9001/myservlet", "http://host:9001/myservlet"),
            (UseAll, false, "http://host:9001/myservlet?p1=2&p2=myparam", "http://host:9001/myservlet?p1=2&p2=myparam"),
            (IgnoreAll, false, "http://host:9001/myservlet?p1=2&p2=myparam", "http://host:9001/myservlet"),
            (IgnoreValues, false, "http://host:9001/myservlet?p1=2&p2=myparam", "http://host:9001/myservlet?p1&p2"),
            (UseAll, true, "http://host:9001/app.svc/Book(1)", "http://host:9001/app.svc/Book(1)"),
            (UseAll, true, "http://host:9001/app.svc/Book(1)/Author", "http://host:9001/app.svc/Book(1)/Author"),
            (IgnoreAll, true, "http://host:9001/app.svc/Book(1)", "http://host:9001/app.svc/Book()"),
            (IgnoreAll, true, "http://host:9001/app.svc/Book(1)/Author", "http://host:9001/app.svc/Book()/Author"),
            (IgnoreValues, true, "http://host:9001/app.svc/Book(1)", "http://host:9001/app.svc/Book()"),
            (IgnoreValues, true, "http://host:9001/app.svc/Book(1)/Author", "http://host:9001/app.svc/Book()/Author"),
            (UseAll, true, "http://host:9001/app.svc/Book(title='dummy',year=2012)", "http://host:9001/app.svc/Book(title='dummy',year=2012)"),
            (UseAll, true, "http://host:9001/app.svc/Book(title='dummy',year=2012)/Author", "http://host:9001/app.svc/Book(title='dummy',year=2012)/Author"),
            (IgnoreAll, true, "http://host:9001/app.svc/Book(title='dummy',year=2012)", "http://host:9001/app.svc/Book()"),
            (IgnoreAll, true, "http://host:9001/app.svc/Book(title='dummy',year=2012)/Author", "http://host:9001/app.svc/Book()/Author"),
            (IgnoreValues, true, "http://host:9001/app.svc/Book(title='dummy',year=2012)", "http://host:9001/app.svc/Book(title,year)"),
            (IgnoreValues, true, "http://host:9001/app.svc/Book(title='dummy',year=2012)/Author", "http://host:9001/app.svc/Book(title,year)/Author"),
            // Without the option, the keys count.
            (IgnoreAll, false, "http://host:9001/app.svc/Book(1)", "http://host:9001/app.svc/Book(1)"),
        ] {
            let options = CrawlOptions { parameters, odata, ..Default::default() };
            assert_eq!(relevant_address(url, &options), expected, "{parameters:?} {url}");
        }
        let options = CrawlOptions { parameters: IgnoreValues, irrelevant_parameters: vec!["name1".into(), "name3".into()], ..Default::default() };
        assert_eq!(relevant_address("http://example.com/?name1=value1&name2=value2&name3=value3", &options), "http://example.com/?name2");
    }

    /// How many of these requests, each a method, an address and a body, a crawl makes.
    fn made(requests: &[(&str, &str, &str)]) -> usize {
        let options = CrawlOptions { irrelevant_parameters: vec!["irrelevant".into()], ..Default::default() };
        requests.iter().map(|(method, url, body)| identity(method, url, body, &options)).collect::<BTreeSet<_>>().len()
    }

    #[test]
    fn a_request_is_made_once() {
        let page = "https://example.com/test.html";
        for (requests, expected) in [
            (&[("GET", page, ""), ("GET", "https://example.com/test.html/", ""), ("POST", page, ""), ("POST", page, "A=1"), ("POST", page, "A=2")][..], 5),
            (&["GET", "POST", "PUT", "DELETE", "HEAD"].map(|method| (method, "http://test.com/", "")), 5),
            (&[("GET", page, ""), ("GET", page, "")], 1),
            (&[("POST", page, "body"), ("POST", page, "body")], 1),
            (&[("POST", page, "relevant=123&irrelevant=123"), ("POST", page, "relevant=123&irrelevant=456"), ("POST", page, "relevant=456&irrelevant=789")], 2),
            (&[("POST", page, "irrelevant=123"), ("POST", page, "irrelevant=456")], 1),
            (&[("POST", page, "user_token=1&a=1"), ("POST", page, "user_token=2&a=1")], 1),
            (&[("POST", page, "irrelevant=1&a="), ("POST", page, "irrelevant=2&a")], 1),
            // Only what is a form has parameters.
            (&[("PATCH", page, "irrelevant=1"), ("PATCH", page, "irrelevant=2")], 2),
        ] {
            assert_eq!(made(requests), expected, "{requests:?}");
        }
    }
}
