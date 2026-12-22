//! The links in an HTML response. Nothing is requested: they only tell the site map what else the
//! application has.

use std::sync::LazyLock;

use indexmap::IndexSet;
use url::Url;

use crate::core::Bytes;

pub struct LinkFinder;

/// The name must follow white space or a quote, so `data-nosrc=` and `xhref=` do not match.
static ATTR: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r#"[\t\n\x0B\x0C\r "'](?i-u:href|src|action)(?-u:\s)*=(?-u:\s)*(?:"([^"]*)"|'([^']*)'|([^\t\n\x0B\x0C\r "'>]+))"#).expect("static pattern"));

impl LinkFinder {
    /// Bodies above this size are not searched: the cost is not worth the few links at the end.
    pub const MAX_CHARS: usize = 1_000_000;

    /// So one huge index page cannot flood the site map.
    pub const MAX_LINKS: usize = 500;

    /// Absolute http(s) URLs in document order, without repeats or fragments.
    pub fn links(base_url: Option<&str>, html: Option<&str>) -> Vec<String> {
        let (Some(base_url), Some(mut html)) = (base_url, html) else {
            return Vec::new();
        };
        if html.is_empty() {
            return Vec::new();
        }
        if let Some((cut, _)) = html.char_indices().nth(Self::MAX_CHARS) {
            html = &html[..cut];
        }
        let Ok(base) = Url::parse(&Bytes::utf8(base_url)) else {
            return Vec::new();
        };
        let mut seen: IndexSet<String> = IndexSet::new();
        for m in ATTR.captures_iter(html) {
            if seen.len() >= Self::MAX_LINKS {
                break;
            }
            let v = m.get(1).or_else(|| m.get(2)).or_else(|| m.get(3));
            seen.extend(v.and_then(|v| Self::resolve(&base, v.as_str())));
        }
        seen.into_iter().collect()
    }

    /// `resolve(base, value)`: one attribute value as an absolute web link, or `None` when it is
    /// not one.
    fn resolve(base: &Url, value: &str) -> Option<String> {
        let v = Bytes::trim(value).replace("&amp;", "&");
        if v.is_empty() || v.starts_with('#') {
            return None;
        }
        let mut u = base.join(&Bytes::utf8(&v)).ok()?;
        if !matches!(u.scheme(), "http" | "https") {
            return None;
        }
        u.set_fragment(None);
        u.set_username("").ok()?;
        u.set_password(None).ok()?;
        Some(u.into())
    }

    /// The path and query of `url` when it is on the site at `origin` (scheme, host and port).
    pub fn path_on(origin: &str, url: &str) -> Option<String> {
        let o = origin.strip_suffix('/').unwrap_or(origin);
        // The origin must match ignoring case, and the next char be '/'.
        let (cut, _) = url.char_indices().nth(o.chars().count())?;
        if !url[..cut].eq_ignore_ascii_case(o) {
            return None;
        }
        url[cut..].starts_with('/').then(|| url[cut..].to_string())
    }
}
