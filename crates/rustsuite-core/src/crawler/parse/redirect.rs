//! Where a redirect leads.

use super::{Page, decoded};
use crate::crawler::Lead;

pub(super) fn parse(page: &Page, _consumed: bool, leads: &mut Vec<Lead>) -> bool {
    if !page.exchange.is_redirect() {
        return false;
    }
    let location = page.exchange.header("Location").filter(|location| !location.is_empty());
    page.add(location.as_deref().map(decoded), page.url(), leads);
    true
}

#[cfg(test)]
mod tests {
    use super::super::testing::parsed;
    use super::*;
    use crate::crawler::CrawlOptions;
    use crate::scanner::passive::testing::exchange;

    #[test]
    fn a_redirect_leads_to_its_location_and_has_nothing_else_to_read() {
        for (status, header, expected) in [
            (100, "Location: /a", (false, None)),
            (200, "Location: /a", (false, None)),
            (299, "Location: /a", (false, None)),
            (400, "Location: /a", (false, None)),
            (404, "Location: /a", (false, None)),
            (500, "Location: /a", (false, None)),
            (300, "Location: /a", (true, Some("http://example.com/a"))),
            (399, "Location: /a", (true, Some("http://example.com/a"))),
            (302, "Location: http://example.com/redirection", (true, Some("http://example.com/redirection"))),
            (302, "Location: /rel/redirection", (true, Some("http://example.com/rel/redirection"))),
            (302, "Location: b\u{e9}", (true, Some("http://example.com/b%C3%A9"))),
            (302, "Location: ", (true, None)),
            (302, "Location: mailto:a@example.com", (true, None)),
            (302, "X: y", (true, None)),
        ] {
            let (consumed, leads) = parsed(parse, &CrawlOptions::default(), "GET http://example.com/ HTTP/1.1", &format!("HTTP/1.1 {status} Reason\n{header}\n\n"));
            assert_eq!((consumed, leads), (expected.0, expected.1.map(Lead::get).into_iter().collect()), "{status} {header}");
        }
        // Even if the page needs no more general parser.
        let exchange = exchange("GET http://example.com/ HTTP/1.1", "HTTP/1.1 302 Found\nLocation: /a");
        let mut leads = Vec::new();
        assert!(parse(&Page::new(&exchange, &CrawlOptions::default()), true, &mut leads));
        assert_eq!(leads, [Lead::get("http://example.com/a")]);
    }
}
