//! Links in the headers of a response, but for the one of a redirect.

use super::html::url_after_name;
use super::{Page, decoded};
use crate::crawler::Lead;

pub(super) fn parse(page: &Page, _consumed: bool, leads: &mut Vec<Lead>) -> bool {
    let mut add = |url: &str| page.add([decoded(url)], page.url(), leads);
    if let Some(location) = page.exchange.header("Content-Location").filter(|location| !location.is_empty()) {
        add(&location);
    }
    if let Some(url) = page.exchange.header("Refresh").as_deref().and_then(url_after_name) {
        add(url);
    }
    for link in page.exchange.headers("Link") {
        let mut rest = link.as_str();
        while let Some((url, after)) = rest.split_once('<').and_then(|(_, from)| from.split_once('>')) {
            add(url);
            rest = after;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::super::testing::parsed;
    use super::*;
    use crate::crawler::CrawlOptions;
    use crate::scanner::passive::testing::exchange;

    #[test]
    fn some_headers_have_links() {
        let cases: [(&str, &[&str]); 18] = [
            ("X: y", &[]),
            ("Content-Location: ", &[]),
            ("Refresh: ", &[]),
            ("Link: ", &[]),
            ("Link:", &[]),
            (
                "Link: <https://www.example.info/wp-json/>; rel=\"https://api.w.org/\"\n\
                 Link: <https://www.example.info/wp-json/wp/v2/pages/2>; rel=\"alternate\"; type=\"application/json\"\n\
                 Link: <https://www.example.info/>; rel=shortlink\n\
                 Link: </foo>; rel=rellink\n\
                 FLink: <https://foo.bar>; rel=\"alt\"",
                &["https://www.example.info/wp-json/", "https://www.example.info/wp-json/wp/v2/pages/2", "https://www.example.info/", "http://example.com/foo"],
            ),
            ("Content-Location: http://example.com/contentlocation", &["http://example.com/contentlocation"]),
            ("Content-Location: /rel/redirection", &["http://example.com/rel/redirection"]),
            ("Link: <http://example.com/link1>; param1=value1; param2=\"value2\";</link2>", &["http://example.com/link1", "http://example.com/link2"]),
            ("Link: <http://example.com", &[]),
            ("Link: http://example.com>", &[]),
            ("Link: more>bad<stuff", &[]),
            ("Link: https://www.example.com", &[]),
            ("Refresh: 999; url=http://example.com/refresh", &["http://example.com/refresh"]),
            ("Refresh: 999; url=/rel/refresh", &["http://example.com/rel/refresh"]),
            ("Refresh: 5; URL = '/quoted'", &["http://example.com/quoted"]),
            ("Refresh: 5", &[]),
            ("Link: </\u{e9}>", &["http://example.com/%C3%A9"]),
        ];
        for (headers, expected) in cases {
            let (consumed, leads) = parsed(parse, &CrawlOptions::default(), "GET http://example.com/ HTTP/1.1", &format!("HTTP/1.1 200 OK\n{headers}\n\n"));
            assert_eq!((consumed, leads), (false, expected.iter().map(|url| Lead::get(*url)).collect()), "{headers}");
        }
        // Even if the page needs no more general parser.
        let exchange = exchange("GET http://example.com/ HTTP/1.1", "HTTP/1.1 200 OK\nLink: </a>");
        let mut leads = Vec::new();
        assert!(!parse(&Page::new(&exchange, &CrawlOptions::default()), true, &mut leads));
        assert_eq!(leads, [Lead::get("http://example.com/a")]);
    }
}
