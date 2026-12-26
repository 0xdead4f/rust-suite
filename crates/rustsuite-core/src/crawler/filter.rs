//! What a crawl leaves alone: addresses that it does not fetch, and pages that it fetches but does not read.

use std::collections::HashMap;

use super::address::matches_whole;
use super::{CrawlOptions, Verdict};
use crate::core::{HttpService, split_url};
use crate::scanner::Exchange;

/// In the path or the query of what signs the user out, in or up. ZAP has "accueil" too, which is French for a home page.
const SIGN_WORDS: [&str; 15] =
    ["logout", "logoff", "signout", "signoff", "log-out", "sign-out", "log-off", "sign-off", "login", "signin", "sign-in", "inloggen", "register", "signup", "sign-up"];

/// Whether `url`, which is as [`canonical`](super::address::canonical) writes it, is fetched, and if not why.
///
/// `hosts` are those the crawl started at, as [`HttpService::host`] has them: it stays on them, whatever the port. The caller
/// checks the suite's scope, and gives [`Verdict::Seed`] to a seed that this would have fetched.
pub fn verdict(url: &str, hosts: &[String], folders: &Folders, options: &CrawlOptions) -> Verdict {
    let Some((_, _, target)) = split_url(url).filter(|(scheme, ..)| ["http", "https"].iter().any(|s| scheme.eq_ignore_ascii_case(s))) else {
        return Verdict::Protocol;
    };
    if !HttpService::parse(url).is_some_and(|to| hosts.iter().any(|host| host.eq_ignore_ascii_case(to.host()))) {
        return Verdict::OutOfScope;
    }
    let target = target.to_lowercase();
    if options.avoid_logout && SIGN_WORDS.iter().any(|word| target.contains(word)) {
        return Verdict::Logout;
    }
    let excluded = options.exclude.iter().any(|pattern| matches_whole(pattern, url));
    let full = options.max_children > 0 && folders.children(url) > options.max_children;
    if excluded || full { Verdict::Excluded } else { Verdict::Fetch }
}

/// The folders that a crawl has been to and how much is in each, which [`CrawlOptions::max_children`] limits.
#[derive(Default)]
pub struct Folders {
    /// By the folder that each is in, and its name there. The sites are in 0.
    ids: HashMap<(usize, String), usize>,
    children: HashMap<usize, u32>,
}

impl Folders {
    /// Counts `url` in its folder, once however often it is added. Add an address as soon as it is to be fetched, so that a
    /// page with a thousand links does not get past the limit.
    pub fn add(&mut self, url: &str) {
        let mut folder = 0;
        for name in names(url) {
            let next = self.ids.len() + 1;
            let id = *self.ids.entry((folder, name.into())).or_insert(next);
            if id == next {
                *self.children.entry(folder).or_default() += 1;
            }
            folder = id;
        }
    }

    /// How many pages and folders are in the nearest folder above `url` that is known; 0 on a site that is not.
    fn children(&self, url: &str) -> u32 {
        let names: Vec<&str> = names(url).collect();
        // The site is above its root too.
        let above = names.len().saturating_sub(1).max(1);
        let mut folder = 0;
        for name in names.into_iter().take(above) {
            let Some(id) = self.ids.get(&(folder, name.to_string())) else { break };
            folder = *id;
        }
        if folder == 0 { 0 } else { self.children.get(&folder).copied().unwrap_or(0) }
    }
}

/// The site, then every segment of the path.
fn names(url: &str) -> impl Iterator<Item = &str> {
    let url = url.split(['?', '#']).next().unwrap_or_default();
    let rest = split_url(url).map_or("", |(_, _, rest)| rest);
    std::iter::once(&url[..url.len() - rest.len()]).chain(rest.split('/').filter(|name| !name.is_empty()))
}

/// Why a page that was fetched is not read, to be shown as it is; `None` for one that is.
pub fn unread(page: &Exchange, options: &CrawlOptions) -> Option<&'static str> {
    // Read whatever their type and size.
    const FILES: [&str; 4] = ["/.svn/wc.db", "/.svn/entries", "/.git/index", "/.DS_Store"];
    const ANY_CASE: [&str; 2] = ["/robots.txt", "/sitemap.xml"];

    let too_large = |bytes: usize| options.max_page_bytes != 0 && bytes > options.max_page_bytes;
    let path = page.path();
    if page.request.raw().is_empty() || page.response.raw().is_empty() {
        Some("Empty Message")
    } else if FILES.iter().any(|file| path.ends_with(file)) || page.path_ends(&ANY_CASE) {
        None
    } else if too_large(page.response.body().len()) {
        Some("Max Size")
    } else if page.is_redirect() {
        None
    } else if !page.is_text() {
        Some("Not Text")
    } else if page.header("Content-Encoding").is_some() && too_large(page.body().len()) {
        // A small body may unpack to a large page.
        Some("Max Size")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scanner::passive::testing::exchange;

    fn verdict_of(url: &str, hosts: &[&str], exclude: &[&str], avoid_logout: bool) -> Verdict {
        let options = CrawlOptions { avoid_logout, exclude: exclude.iter().map(|p| p.to_string()).collect(), ..Default::default() };
        verdict(url, &hosts.iter().map(|h| h.to_string()).collect::<Vec<_>>(), &Folders::default(), &options)
    }

    #[test]
    fn an_address_is_fetched_on_the_hosts_of_the_start() {
        for (url, hosts, exclude, avoid_logout, expected) in [
            ("example.com", &["example.com"][..], &[][..], false, Verdict::Protocol),
            ("ftp://example.com", &["example.com"], &[], false, Verdict::Protocol),
            ("http://example.com", &[], &[], false, Verdict::OutOfScope),
            ("https://example.com", &[], &[], false, Verdict::OutOfScope),
            ("http://example.com", &["scope.example.com"], &[], false, Verdict::OutOfScope),
            ("https://example.com", &["scope.example.com"], &[], false, Verdict::OutOfScope),
            ("http://example.com", &["example.com"], &[], false, Verdict::Fetch),
            ("https://example.com", &["example.com"], &[], false, Verdict::Fetch),
            ("http://example.com", &["example.com"], &[r".*example\.com.*"], false, Verdict::Excluded),
            ("http://example.com", &["example.com"], &[r"subdomain\.example\.com.*"], false, Verdict::Fetch),
            ("http://example.com/logout", &["example.com"], &[], true, Verdict::Logout),
            ("http://example.com/logout", &["example.com"], &[], false, Verdict::Fetch),
            // Beside ZAP's cases.
            ("HTTPS://EXAMPLE.com:8443/", &["www.test", "Example.com"], &[], true, Verdict::Fetch),
            ("http://example.com/a?next=/Sign-In", &["example.com"], &[], true, Verdict::Logout),
            ("http://login.example.com/a", &["login.example.com"], &[], true, Verdict::Fetch),
            ("http://example.com/a", &["example.com"], &["http://example.com/", "("], true, Verdict::Fetch),
        ] {
            assert_eq!(verdict_of(url, hosts, exclude, avoid_logout), expected, "{url} {hosts:?} {exclude:?}");
        }
    }

    #[test]
    fn a_folder_takes_only_so_many_children() {
        let mut folders = Folders::default();
        let fetched =
            |folders: &Folders, url: &str, max_children: u32| verdict(url, &["a.test".into()], folders, &CrawlOptions { max_children, ..Default::default() }) == Verdict::Fetch;
        for url in ["http://a.test/", "http://a.test/f/1", "http://a.test/f/2?x=1", "http://a.test/f/2?x=2", "http://a.test/f/3/deep/er"] {
            assert!(fetched(&folders, url, 2), "{url}");
            folders.add(url);
        }
        assert!(!fetched(&folders, "http://a.test/f/4", 2));
        // The nearest folder that is known counts, so that new ones do not get around the limit.
        assert!(!fetched(&folders, "http://a.test/f/new/1", 2));
        for (url, max_children) in [("http://a.test/f/4", 3), ("http://a.test/f/4", 0), ("http://a.test/1", 2), ("http://a.test/f/3/1", 2), ("https://a.test/f/4", 2)] {
            assert!(fetched(&folders, url, max_children), "{url} {max_children}");
        }
    }

    #[test]
    fn a_page_is_read_if_it_is_text_and_not_too_large() {
        let (empty, large, binary) = (Some("Empty Message"), Some("Max Size"), Some("Not Text"));
        let (ok, plain) = ("HTTP/1.1 200 OK", "HTTP/1.1 200 OK\nContent-Type: text/plain");
        for (target, response, max_page_bytes, expected) in [
            ("/", "", 0, empty),
            ("http://example.com", ok, 0, binary),
            ("/.svn/wc.db", ok, 0, None),
            ("/.svn/entries", ok, 0, None),
            ("/.git/index", ok, 0, None),
            ("/robots.txt", "HTTP/1.1 200 OK\nContent-Type: ", 0, None),
            ("/robots.txt", plain, 0, None),
            ("/sitemap.xml", "HTTP/1.1 200 OK\nContent-Type: ", 0, None),
            ("/sitemap.xml", "HTTP/1.1 200 OK\nContent-Type: application/xml", 0, None),
            ("/.DS_Store", ok, 0, None),
            ("/foo/bar/.DS_Store", ok, 0, None),
            ("/.DS_Store?foo-bar", ok, 0, None),
            ("/", "HTTP/1.1 200 OK\nContent-Type: application/x-binary", 0, binary),
            ("/", "HTTP/1.1 200 OK\nContent-Type: text/html", 0, None),
            ("/", "HTTP/1.1 303 See Other", 0, None),
            ("/", &format!("{plain}\n\nABC"), 2, large),
            ("/", &format!("{plain}\n\nAB"), 2, None),
            ("/", &format!("{plain}\n\nA"), 2, None),
            ("/", &format!("{plain}\n\nABC"), 0, None),
            // Beside ZAP's cases.
            ("/Robots.TXT", &format!("{ok}\n\nABC"), 2, None),
            ("/robots.txt.html", ok, 0, binary),
        ] {
            let mut page = exchange(&format!("GET {target} HTTP/1.1\nHost: example.com"), response);
            if response.is_empty() {
                page.response.set_raw(Vec::new());
            }
            assert_eq!(unread(&page, &CrawlOptions { max_page_bytes, ..Default::default() }), expected, "{target} {response:?}");
        }
    }

    #[test]
    fn a_page_that_unpacks_to_too_much_is_not_read() {
        use std::io::Write;
        let mut packed = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
        packed.write_all(&[b'a'; 10_000]).unwrap();
        let mut page = exchange("GET / HTTP/1.1", "HTTP/1.1 200 OK\nContent-Type: text/html\nContent-Encoding: gzip");
        page.response.set_body(&packed.finish().unwrap());
        assert_eq!(unread(&page, &CrawlOptions { max_page_bytes: 9_999, ..Default::default() }), Some("Max Size"));
        assert_eq!(unread(&page, &CrawlOptions { max_page_bytes: 10_000, ..Default::default() }), None);
    }
}
