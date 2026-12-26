//! The links of an OData feed, which is Atom.

use std::sync::LazyLock;

use regex::Regex;

use super::Page;
use super::sitemap::decode_xml;
use crate::crawler::Lead;

static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"href="([0-9A-Za-z_();&'/,=\-]*)""#).expect("static pattern"));
static BASE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"base="(https?://[^\x00-\x20"'<>#]+)""#).expect("static pattern"));

/// Only for XML that no other parser has read.
pub(super) fn parse(page: &Page, consumed: bool, leads: &mut Vec<Lead>) -> bool {
    if consumed || !page.exchange.is_xml() {
        return false;
    }
    let body = page.exchange.body();
    let base = BASE.captures(body).map_or(page.url().into(), |found| decode_xml(found.get(1).map_or("", |base| base.as_str())));
    page.add(LINK.captures_iter(body).map(|link| decode_xml(link.extract::<1>().1[0])), &base, leads);
    LINK.is_match(body)
}

#[cfg(test)]
mod tests {
    use super::super::testing::parsed;
    use super::*;
    use crate::crawler::CrawlOptions;
    use crate::scanner::passive::testing::exchange;

    #[test]
    fn a_feed_leads_to_its_links() {
        let links = r#"<link href="Books(1)"/><link href="Books(a='b',c='d&amp;e')/Author" /><a href="/x?y"/><b href=""/>"#;
        let based = format!(r#"<feed xml:base="http://example.org/my.svc/">{links}</feed>"#);
        let xml = "application/atom+xml";
        for (kind, body, consumed, expected) in [
            (xml, based.as_str(), true, &["http://example.org/my.svc/Books(1)", "http://example.org/my.svc/Books(a='b',c='d&e')/Author", "http://example.org/my.svc/"][..]),
            (xml, links, true, &["https://example.com/a/Books(1)", "https://example.com/a/Books(a='b',c='d&e')/Author", "https://example.com/a/b?c"]),
            (xml, "<a href='b'/><a href=\"http://example.org/\"/>", false, &[]),
            ("text/html", links, false, &[]),
        ] {
            let (read, leads) = parsed(parse, &CrawlOptions::default(), "GET /a/b?c HTTP/1.1", &format!("HTTP/1.1 200 OK\nContent-Type: {kind}\n\n{body}"));
            assert_eq!((read, leads.iter().map(|lead| lead.url.as_str()).collect::<Vec<_>>().as_slice()), (consumed, expected), "{kind} {body}");
        }
        let exchange = exchange("GET / HTTP/1.1", &format!("HTTP/1.1 200 OK\nContent-Type: {xml}\n\n{links}"));
        let mut leads = Vec::new();
        assert!(!parse(&Page::new(&exchange, &CrawlOptions::default()), true, &mut leads) && leads.is_empty());
        // A small feed with a long base does not become a huge list.
        let bomb = format!("base=\"http://a/{}/\"{}", "b".repeat(15_000), "href=\"c\" ".repeat(5_000));
        let (_, leads) = parsed(parse, &CrawlOptions::default(), "GET / HTTP/1.1", &format!("HTTP/1.1 200 OK\nContent-Type: {xml}\n\n{bomb}"));
        assert!(!leads.is_empty() && leads.iter().map(|lead| lead.url.len()).sum::<usize>() < Page::MOST);
    }
}
