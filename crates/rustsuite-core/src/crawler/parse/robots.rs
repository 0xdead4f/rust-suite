//! The paths that robots.txt allows or forbids.

use std::sync::LazyLock;

use regex::Regex;

use super::Page;
use crate::core::Bytes;
use crate::crawler::Lead;

/// Some sites serve the file as a page.
static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new("<[^>]+>").expect("static pattern"));

pub(super) fn parse(page: &Page, _consumed: bool, leads: &mut Vec<Lead>) -> bool {
    if !page.exchange.path().eq_ignore_ascii_case("/robots.txt") {
        return false;
    }
    let paths = page.exchange.body().split(['\n', '\r']).filter_map(|line| {
        let line = TAG.replace_all(line.split('#').next()?, "");
        let (field, path) = Bytes::trim(&line).split_once(':')?;
        let path = Bytes::trim(path);
        let path = Bytes::trim(path.strip_suffix('*').unwrap_or(path));
        let counts = !path.is_empty() && ["allow", "disallow"].iter().any(|name| field.eq_ignore_ascii_case(name));
        counts.then(|| path.to_string())
    });
    page.add(paths, page.url(), leads);
    true
}

#[cfg(test)]
mod tests {
    use super::super::{Parser, ds_store, git, leads, sitemap, svn, testing::parsed};
    use super::*;
    use crate::crawler::CrawlOptions;
    use crate::scanner::passive::testing::exchange;

    #[test]
    fn robots_txt_leads_to_what_it_allows_and_forbids() {
        let nothing = "# Just Comments & User-Agents...\nUser-Agent: *\n# Disallow: /x/y/z\nUser-Agent: bot\n<pre>\n# Allow: /a/b/c\n\n# ...\nAllow:   # no path";
        let several = "User-Agent: *\nDisallow: /x/y/z    # Comment\n User-Agent: bot     # Comment\nAllow: /a/b/c.html\n<pre> Allow: /nohtmltags/\n  Allow:    /%  \nAllow: /%20file.txt\nAllow: /abc/*";
        let found = ["/x/y/z", "/a/b/c.html", "/nohtmltags/", "/%25", "/%20file.txt", "/abc/"];
        for (path, body, consumed, expected) in [
            ("/robots.txt", "", true, &[][..]),
            ("/", several, false, &[]),
            ("/a/robots.txt", several, false, &[]),
            ("/robots.txt", nothing, true, &[]),
            ("/robots.txt", several, true, &found),
            ("/RoBoTs.TxT", several, true, &found),
            // Beside ZAP's cases.
            ("/robots.txt", "dISALLOW:/a\r\nALLOW: *\rAllow: /b\r\nAllow : /c\nNoDisallow: /d\nAllow: é*", true, &["/a", "/b", "/%C3%A9"]),
        ] {
            let request = format!("GET http://example.com{path} HTTP/1.1\nHost: example.com");
            let (read, leads) = parsed(parse, &CrawlOptions::default(), &request, &format!("HTTP/1.1 200 OK\n\n{body}"));
            let urls: Vec<_> = leads.iter().filter_map(|lead| lead.url.strip_prefix("http://example.com")).collect();
            assert_eq!((read, urls.as_slice(), leads.len()), (consumed, expected, expected.len()), "{path} {body}");
        }
    }

    #[test]
    fn a_file_is_read_where_the_options_say_so_even_if_it_was_read_before() {
        let all = CrawlOptions { svn: true, git: true, ds_store: true, ..Default::default() };
        let index = format!("DIRC\0\0\0\x02\0\0\0\x01{:60}\0\x01a\0", "");
        // Its blocks are at 0x20, 0x40 and 0x60: the one that says where the root is, the root, and the list of the two.
        let store = format!(
            "{:\0<36}{:\0<32}{:\0<32}{:\0<1032}\0\0\0\x01\0\0\0\0\0",
            "\0\0\0\x01Bud1\0\0\0\x60", "\0\0\0\x01", "\0\0\0\0\0\0\0\x01\0\0\0\x01\0adsclbool\x01", "\0\0\0\x02\0\0\0\0\0\0\0\x25\0\0\0\x45"
        );
        for (path, body, parse, off) in [
            ("/robots.txt", "Allow: /a", parse as Parser, CrawlOptions { robots: false, ..all.clone() }),
            ("/sitemap.xml", "<urlset><url><loc>/a</loc></url></urlset>", sitemap::parse, CrawlOptions { sitemap: false, ..all.clone() }),
            ("/.svn/entries", "a\nfile", svn::parse, CrawlOptions { svn: false, ..all.clone() }),
            ("/.git/index", &index, git::parse, CrawlOptions { git: false, ..all.clone() }),
            ("/.DS_Store", &store, ds_store::parse, CrawlOptions { ds_store: false, ..all.clone() }),
        ] {
            let exchange = exchange(&format!("GET {path} HTTP/1.1"), &format!("HTTP/1.1 200 OK\nContent-Type: text/xml\n\n{body}"));
            let found = |options| leads(&Page::new(&exchange, options)).iter().any(|lead| lead.url == "https://example.com/a");
            assert_eq!((found(&all), found(&off)), (true, false), "{path}");
            let mut again = Vec::new();
            assert!(parse(&Page::new(&exchange, &all), true, &mut again) && !again.is_empty(), "{path}");
        }
    }
}
