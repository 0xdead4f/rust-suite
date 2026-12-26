//! Addresses in text that is not HTML, such as a script or a style sheet.

use std::sync::LazyLock;

use super::Page;
use crate::core::JavaPattern;
use crate::crawler::Lead;

static URL: LazyLock<fancy_regex::Regex> =
    LazyLock::new(|| JavaPattern::compile(r#"\W(http(s?)://[^\x00-\x1f"'\s<>#()\[\]{}]+)"#, JavaPattern::CASE_INSENSITIVE).expect("static pattern"));

pub(super) fn parse(page: &Page, consumed: bool, leads: &mut Vec<Lead>) -> bool {
    if !consumed && page.exchange.is_text() && !page.exchange.is_html() {
        let found = URL.captures_iter(page.exchange.body()).map_while(Result::ok).filter_map(|found| found.get(1));
        page.add(found.map(|url| url.as_str()), page.url(), leads);
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crawler::CrawlOptions;
    use crate::scanner::passive::testing::exchange;

    fn found(consumed: bool, content_type: &str, body: &str) -> Vec<String> {
        let exchange = exchange("GET http://example.com/ HTTP/1.1", &format!("HTTP/1.1 200 OK\nContent-Type: {content_type}; charset=UTF-8\n\n{body}"));
        let mut leads = Vec::new();
        assert!(!parse(&Page::new(&exchange, &CrawlOptions::default()), consumed, &mut leads));
        assert!(leads.iter().all(|lead| *lead == Lead::get(lead.url.clone())));
        leads.into_iter().map(|lead| lead.url).collect()
    }

    #[test]
    fn only_text_that_no_other_parser_knows_is_searched() {
        for (consumed, content_type, expected) in
            [(false, "text/xyz", 1), (true, "text/xyz", 0), (false, "application/xyz", 0), (false, "text/html", 0), (false, "application/javascript", 1)]
        {
            assert_eq!(found(consumed, content_type, " http://example.com/").len(), expected, "{consumed} {content_type}");
        }
        assert!(found(false, "text/xyz", "").is_empty());
    }

    #[test]
    fn text_has_whole_addresses() {
        let none = "Body with no HTTP/S URLs\n ://example.com/ \nMore text...  ftp://ftp.example.com/ \nEven more text... //noscheme.example.com ";
        assert!(found(false, "text/xyz", none).is_empty());
        let some = "Body with HTTP/S URLs\n - http://plaincomment.example.com some text not part of URL\n\
            - \"https://plaincomment.example.com/z.php?x=y\" more text not part of URL\n\
            - 'http://plaincomment.example.com/c.pl?x=y' even more text not part of URL\n\
            - <https://plaincomment.example.com/d.asp?x=y> ...\n\
            - http://plaincomment.example.com/e/e1/e2.html?x=y#stop fragment should be ignored\n\
            - (https://plaincomment.example.com/surrounded/with/parenthesis) parenthesis should not be included\n\
            - [https://plaincomment.example.com/surrounded/with/brackets] brackets should not be included\n\
            - {https://plaincomment.example.com/surrounded/with/curly/brackets} curly brackets should not be included\n\
            - mixed case URLs HtTpS://ExAmPlE.CoM/path/ should also be found";
        let expected = [
            "http://plaincomment.example.com/",
            "https://plaincomment.example.com/z.php?x=y",
            "http://plaincomment.example.com/c.pl?x=y",
            "https://plaincomment.example.com/d.asp?x=y",
            "http://plaincomment.example.com/e/e1/e2.html?x=y",
            "https://plaincomment.example.com/surrounded/with/parenthesis",
            "https://plaincomment.example.com/surrounded/with/brackets",
            "https://plaincomment.example.com/surrounded/with/curly/brackets",
            "https://example.com/path/",
        ];
        assert_eq!(found(false, "text/xyz", some), expected);
    }
}
