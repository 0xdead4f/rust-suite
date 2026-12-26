//! What a page leads to. Each parser knows one place where links are, and is in a file of its own.

mod ds_store;
mod form;
mod git;
mod header;
mod html;
mod odata;
mod redirect;
mod robots;
mod sitemap;
mod svg;
mod svn;
mod text;

use std::cell::Cell;

use super::{CrawlOptions, Lead, address};
use crate::core::{Bytes, Debug};
use crate::scanner::Exchange;

/// A page that was fetched, as the parsers see it.
pub struct Page<'a> {
    pub exchange: &'a Exchange,
    pub options: &'a CrawlOptions,
    /// How many bytes of addresses may still be made of its links.
    left: Cell<usize>,
}

impl<'a> Page<'a> {
    /// On a long base each short link is a long address, and takes long to work out even if it leads nowhere. It takes thousands
    /// of links on a base of many hundred bytes to get here, and those after that are left out.
    const MOST: usize = 16 << 20;

    pub fn new(exchange: &'a Exchange, options: &'a CrawlOptions) -> Self {
        Page { exchange, options, left: Cell::new(Self::MOST) }
    }

    /// The address of the page, which links in it are relative to.
    pub fn url(&self) -> &str {
        self.exchange.url()
    }

    /// `url`, found on the page and relative to `base`, as [`address::canonical`] writes it; `None` for one that leads nowhere.
    pub fn canonical(&self, url: &str, base: &str) -> Option<String> {
        // Only a link that is empty or a fragment takes over the query of its base, which may be long.
        let base = if Bytes::trim(url).starts_with(|c| c != '#') { base.split('?').next().unwrap_or(base) } else { base };
        self.left.set(self.left.get().checked_sub(url.len() + base.len())?);
        address::canonical(url, base, self.options)
    }

    /// Adds where `urls` lead from `base`, those that lead anywhere.
    fn add<Url: AsRef<str>>(&self, urls: impl IntoIterator<Item = Url>, base: &str, leads: &mut Vec<Lead>) {
        leads.extend(urls.into_iter().filter_map(|url| self.canonical(url.as_ref(), base)).map(Lead::get));
    }

    /// The base for the links in HTML: where the first `<base>` leads, or else the page's own address. It is looked for each
    /// time, so a parser asks once.
    pub fn base(&self) -> String {
        let href = self.exchange.html().elements("base").next().and_then(|base| base.attr("href")).filter(|href| !href.is_empty());
        href.and_then(|href| address::canonical(&href, self.url(), self.options)).unwrap_or_else(|| self.url().into())
    }
}

/// The value of a header: the UTF-8 that it is, or else with each byte escaped that may not be in an address, as a browser asks
/// for it.
fn decoded(value: &str) -> String {
    // Brackets are only fit to be sent around an IPv6 address.
    let keep: &[u8] = if value.contains("//[") { b"%#[]" } else { b"%#" };
    String::from_utf8(Bytes::bytes(value)).unwrap_or_else(|e| address::escape(e.as_bytes().trim_ascii(), keep))
}

/// Every parser: it adds what it finds to `leads`, and says whether the page needs no more general parser. `consumed` is whether
/// one before it said so. A page that is not its own it leaves alone, and says false.
type Parser = fn(page: &Page, consumed: bool, leads: &mut Vec<Lead>) -> bool;

/// What the page leads to, by every parser that the options let run. The same place may be in it more than once.
pub fn leads(page: &Page) -> Vec<Lead> {
    let on = page.options;
    // The order counts: those for one kind of file come before those that read any text.
    let parsers: [(bool, Parser); 12] = [
        (true, svg::parse),
        (on.robots, robots::parse),
        (on.sitemap, sitemap::parse),
        (on.svn, svn::parse),
        (on.git, git::parse),
        (on.ds_store, ds_store::parse),
        (true, redirect::parse),
        (true, header::parse),
        (true, html::parse),
        (true, form::parse),
        (true, odata::parse),
        (true, text::parse),
    ];
    let mut leads = Vec::new();
    let mut consumed = false;
    for (_, parse) in parsers.into_iter().filter(|(on, _)| *on) {
        // One that fails takes no other with it.
        consumed |= Debug::catch(|| parse(page, consumed, &mut leads)).unwrap_or_else(|_| {
            Debug::log(&format!("crawler: a parser failed at {}", page.url()));
            false
        });
    }
    leads
}

#[cfg(test)]
mod testing {
    use super::*;
    use crate::scanner::passive::testing::exchange;

    /// What `parse` says and finds when it is the first to see the page. The messages are as [`exchange`] takes them.
    pub fn parsed(parse: Parser, options: &CrawlOptions, request: &str, response: &str) -> (bool, Vec<Lead>) {
        let mut leads = Vec::new();
        let consumed = parse(&Page::new(&exchange(request, response), options), false, &mut leads);
        (consumed, leads)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scanner::passive::testing::exchange;

    #[test]
    fn a_header_that_is_no_utf8_keeps_its_bytes() {
        assert_eq!([decoded("/caf\u{c3}\u{a9}"), decoded("/caf\u{e9}")], ["/caf\u{e9}", "/caf%E9"]);
        let (options, e) = (CrawlOptions::default(), exchange("GET / HTTP/1.1", "HTTP/1.1 200 OK\n\n"));
        for (location, url) in [
            ("/caf\u{e9} b%20c", "https://example.com/caf%E9%20b%20c"),
            ("/caf\u{e9}?a=x|y#z", "https://example.com/caf%E9?a=x%7Cy"),
            ("/caf\u{e9}/a[1].html", "https://example.com/caf%E9/a%5B1%5D.html"),
            ("http://[::1]/caf\u{e9} x", "http://[::1]/caf%E9%20x"),
        ] {
            assert_eq!(Page::new(&e, &options).canonical(&decoded(location), "https://example.com/").as_deref(), Some(url));
        }
    }

    #[test]
    fn a_long_query_of_the_page_costs_no_links() {
        let html = "<a href=x>x</a>".repeat(20_000) + "<form action=save>";
        let exchange = exchange(&format!("GET /dir/?{} HTTP/1.1", "q".repeat(2_000)), &format!("HTTP/1.1 200 OK\nContent-Type: text/html\n\n{html}"));
        let leads = leads(&Page::new(&exchange, &CrawlOptions::default()));
        assert_eq!((leads.len(), leads.last().map(|lead| lead.url.as_str())), (20_001, Some("https://example.com/dir/save")));
    }

    #[test]
    fn links_are_relative_to_the_first_base() {
        let own = "https://example.com/a/b?c=1";
        for (html, expected) in [
            ("<p>", own),
            ("<base href='/x/'><base href='/y/'>", "https://example.com/x/"),
            ("<base target=_top><base href='/y/'>", own),
            ("<base href=''>", own),
            ("<base href='javascript:'>", own),
            ("<BASE HREF='//Example.org'>", "https://example.org/"),
        ] {
            let exchange = exchange("GET /a/b?c=1 HTTP/1.1", &format!("HTTP/1.1 200 OK\nContent-Type: text/html\n\n{html}"));
            let options = CrawlOptions::default();
            let page = Page::new(&exchange, &options);
            assert_eq!((page.url(), page.base().as_str()), (own, expected), "{html}");
            assert_eq!(page.canonical("d#e", page.url()).as_deref(), Some("https://example.com/a/d"));
        }
    }
}
