//! The pages in a sitemap.xml, and a small reader of XML.

use std::borrow::Cow;
use std::sync::LazyLock;

use regex::{Captures, Regex};

use super::Page;
use crate::crawler::Lead;

pub(super) fn parse(page: &Page, _consumed: bool, leads: &mut Vec<Lead>) -> bool {
    let exchange = page.exchange;
    if !exchange.path().ends_with("/sitemap.xml") || !exchange.is_xml() || exchange.is_client_error() || exchange.is_server_error() {
        return false;
    }
    let (mut places, mut links) = (Vec::new(), Vec::new());
    let read = read_xml(exchange.body(), |open| {
        let Some(element) = open.last() else { return };
        if !element.text.is_empty() && open.iter().map(|e| e.name).eq(["urlset", "url", "loc"]) {
            places.push(element.text.clone());
        }
        // `xhtml:link` has the page in another language.
        links.extend(["href", "HREF"].into_iter().filter_map(|name| element.attribute(name)).map(Cow::into_owned));
    });
    if read.is_none() {
        return false;
    }
    places.append(&mut links);
    page.add(&places, page.url(), leads);
    !places.is_empty()
}

/// An element of an XML document.
pub(super) struct Element<'a> {
    /// With its prefix.
    pub name: &'a str,
    /// Names and values as they are in the document.
    attributes: Vec<(&'a str, &'a str)>,
    /// What is in it but not in an element in it.
    pub text: String,
}

impl Element<'_> {
    pub fn attribute(&self, name: &str) -> Option<Cow<'_, str>> {
        self.attributes.iter().find(|(n, _)| *n == name).map(|(_, value)| decode_xml(value))
    }
}

/// Goes through an XML document and calls `ended` at the end of each element, with the elements it is in and itself as the last.
/// `None` for one that breaks off, whose tags do not match, or that has a DTD: what that declares is never looked at.
pub(super) fn read_xml<'a>(xml: &'a str, mut ended: impl FnMut(&[Element<'a>])) -> Option<()> {
    let mut open: Vec<Element> = Vec::new();
    let mut rest = xml.trim_start_matches('\u{feff}');
    loop {
        let (text, markup) = rest.split_at(rest.find('<').unwrap_or(rest.len()));
        match open.last_mut() {
            Some(element) => element.text.push_str(&decode_xml(text)),
            None if text.trim().is_empty() => {}
            None => return None,
        }
        if markup.is_empty() {
            return open.is_empty().then_some(());
        }
        let between = |start: &str, end: &str| markup.strip_prefix(start).map(|inner| inner.split_once(end));
        if let Some(skipped) = between("<!--", "-->").or_else(|| between("<?", "?>")) {
            rest = skipped?.1;
        } else if let Some(section) = between("<![CDATA[", "]]>") {
            let (text, after) = section?;
            open.last_mut()?.text.push_str(text);
            rest = after;
        } else if let Some(tag) = between("</", ">") {
            let (name, after) = tag?;
            if open.last()?.name != name.trim_end() {
                return None;
            }
            ended(&open);
            open.pop();
            rest = after;
        } else {
            let (element, closed, after) = start_tag(&markup[1..])?;
            open.push(element);
            if closed {
                ended(&open);
                open.pop();
            }
            rest = after;
        }
    }
}

/// The element whose start tag `tag` begins with, after its `<`; whether it ends there too; and what comes after the tag.
fn start_tag(tag: &str) -> Option<(Element<'_>, bool, &str)> {
    let is_name = |name: &str| !name.is_empty() && !name.contains(|c: char| c.is_whitespace() || "<>/!=\"'".contains(c));
    let (name, mut tag) = tag.split_at(tag.find(|c: char| c.is_whitespace() || matches!(c, '/' | '>'))?);
    let mut element = Element { name, attributes: Vec::new(), text: String::new() };
    if !is_name(name) {
        return None;
    }
    loop {
        tag = tag.trim_start();
        if let Some(after) = tag.strip_prefix('>') {
            return Some((element, false, after));
        }
        if let Some(after) = tag.strip_prefix("/>") {
            return Some((element, true, after));
        }
        let (name, value) = tag.split_once('=')?;
        let value = value.trim_start();
        let quote = if value.starts_with('\'') { '\'' } else { '"' };
        let (value, after) = value.strip_prefix(quote)?.split_once(quote)?;
        let name = name.trim_end();
        if !is_name(name) || value.contains('<') {
            return None;
        }
        element.attributes.push((name, value));
        tag = after;
    }
}

/// `text` with its character references decoded: the numbers, and the five names that XML has. Others are left as they are.
pub(super) fn decode_xml(text: &str) -> Cow<'_, str> {
    static REFERENCE: LazyLock<Regex> = LazyLock::new(|| Regex::new("&(?:(amp|lt|gt|quot|apos)|#([0-9]{1,9})|#x([0-9a-fA-F]{1,8}));").expect("static pattern"));
    REFERENCE.replace_all(text, |found: &Captures| {
        let number = |group, radix| found.get(group).and_then(|digits| u32::from_str_radix(digits.as_str(), radix).ok()).and_then(char::from_u32);
        let c = match found.get(1).map(|name| name.as_str()) {
            Some("amp") => Some('&'),
            Some("lt") => Some('<'),
            Some("gt") => Some('>'),
            Some("quot") => Some('"'),
            Some(_) => Some('\''),
            None => number(2, 10).or_else(|| number(3, 16)),
        };
        c.map_or_else(|| found[0].to_string(), String::from)
    })
}

#[cfg(test)]
mod tests {
    use super::super::testing::parsed;
    use super::*;
    use crate::crawler::CrawlOptions;

    const NONE: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n</urlset>";

    /// What is found at `/sitemap.xml`, or `None` if it is left to other parsers.
    fn found(status: &str, kind: &str, body: &str) -> Option<Vec<String>> {
        let response = format!("HTTP/1.1 {status}\nContent-Type: {kind}; charset=UTF-8\n\n{body}");
        let (consumed, leads) = parsed(parse, &CrawlOptions::default(), "GET http://example.com/sitemap.xml HTTP/1.1\nHost: example.com", &response);
        assert!(consumed || leads.is_empty());
        consumed.then(|| leads.into_iter().map(|lead| lead.url).collect())
    }

    #[test]
    fn a_sitemap_leads_to_its_places_and_links() {
        let several = NONE.replace(
            "</urlset>",
            "<url>\n<loc>https://example.org/</loc>\n</url><url><loc>http://subdomain.example.com/</loc></url><url><loc>relative</loc></url>
             <url><loc>ftp://example.com</loc></url><url><loc>http://www.example.com/%C7</loc></url></urlset>",
        );
        let several_found = &["https://example.org/", "http://subdomain.example.com/", "http://example.com/relative", "ftp://example.com/", "http://www.example.com/%C7"];
        let without_declaration = several.split_once('\n').unwrap().1;
        let place = "<urlset><url><loc>https://example.com/app/en/details?data=101920&amp;lang=gen</loc><lastmod>2018-05-16</lastmod>";
        let links = r#"<xhtml:link href="https://example.com/app/tw/details?data=101920&amp;lang=gen" rel="alternate" hreflang="zh-TW"/>
            <xhtml:link rel="alternate" hreflang="zh-CN" href="https://example.com.cn/app/zh/details?data=101920&amp;lang=gen"/>
            <xhtml:link href="https://example.com/app/tr/details?data=101920&amp;lang=gen" rel="alternate" hreflang="tr"/>
            <xhtml:link HREF="https://example.com/app/sv/details?data=101920&amp;lang=gen" rel="alternate" hreflang="sv"/>"#;
        let details =
            [("", "en"), ("", "tw"), (".cn", "zh"), ("", "tr"), ("", "sv")].map(|(tld, language)| format!("https://example.com{tld}/app/{language}/details?data=101920&lang=gen"));
        let details: Vec<&str> = details.iter().map(String::as_str).collect();
        for (body, expected) in [
            (several.as_str(), &several_found[..]),
            (without_declaration, several_found),
            (&format!("{place}</url></urlset>"), &details[..1]),
            (&format!("{place}{links}</url></urlset>"), &details),
            // Beside ZAP's cases.
            ("\u{feff}<urlset><!-- <url> --><url><loc\n><![CDATA[/a?b&c]]></loc ><x><loc>/no</loc></x></url></urlset>\n", &["http://example.com/a?b&c"]),
            ("<urlset><url><loc>mailto:a</loc></url></urlset>", &[]),
            ("<a href = '&#47;&#x62;&apos;' b='/>'><c href='/c'></c></a>", &["http://example.com/c", "http://example.com/b'"]),
        ] {
            assert_eq!(found("200 OK", "text/xml", body).as_deref(), Some(expected.iter().map(|url| url.to_string()).collect::<Vec<_>>().as_slice()), "{body}");
        }
    }

    #[test]
    fn what_is_not_a_sitemap_with_pages_is_left_to_others() {
        let page = "<urlset><url><loc>/a</loc></url></urlset>";
        for (status, kind, body) in [
            ("200 OK", "text/html", page),
            ("404 Not Found", "text/xml", page),
            ("500 Internal Server Error", "text/xml", page),
            ("200 OK", "text/xml", ""),
            ("200 OK", "text/xml", "<urlset>\n<url>\n<loc>https://malformed.example.org/</loc>\n</urlset>"),
            ("200 OK", "text/xml", &format!("<!DOCTYPE html PUBLIC \"-//W3C//DTD XHTML 1.0 Strict//EN\"\n\"http://www.w3.org/TR/xhtml1/DTD/xhtml1-strict.dtd\">{page}")),
            ("200 OK", "text/xml", NONE),
            ("200 OK", "text/xml", "<urlset><url></url></urlset>"),
            ("200 OK", "text/xml", "<urlset><url><loc></loc></url></urlset>"),
            // Beside ZAP's cases.
            ("200 OK", "text/xml", &page[..page.len() - 1]),
            ("200 OK", "text/xml", &format!("{page}</urlset>")),
            ("200 OK", "text/xml", &format!("{page} é")),
            ("200 OK", "text/xml", "<a href='/a"),
            ("200 OK", "text/xml", "<a href=/a></a>"),
            ("200 OK", "text/xml", "<a href></a>"),
            ("200 OK", "text/xml", "<"),
            ("200 OK", "text/xml", "<é"),
            ("200 OK", "text/xml", "<a><!-- "),
        ] {
            assert_eq!(found(status, kind, body), None, "{status} {kind} {body}");
        }
        let request = |path: &str| format!("GET {path} HTTP/1.1\nHost: example.com");
        for (path, consumed) in [("/sitemap.xml", true), ("/a/sitemap.xml?b", true), ("/sitemap.xml.gz", false), ("/", false)] {
            let response = format!("HTTP/1.1 200 OK\nContent-Type: application/xml\n\n{page}");
            assert_eq!(parsed(parse, &CrawlOptions::default(), &request(path), &response).0, consumed, "{path}");
        }
    }

    #[test]
    fn references_are_decoded_once() {
        for (text, expected) in
            [("&amp;lt;&lt;&gt;&quot;&apos;", "&lt;<>\"'"), ("&#38;#38;&#x1F600;", "&#38;\u{1f600}"), ("&nbsp;&#xD800;&#99999999999;&#;& ;", "&nbsp;&#xD800;&#99999999999;&#;& ;")]
        {
            assert_eq!(decode_xml(text), expected);
        }
    }
}
