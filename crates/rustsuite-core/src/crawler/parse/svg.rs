//! Links in SVG, in a file of its own or in an HTML page.

use std::sync::LazyLock;

use regex::Regex;

use super::Page;
use crate::crawler::Lead;
use crate::scanner::{Element, Html};

/// The next piece of a well-formed document. A document type is none, as it could give any name any meaning.
static PIECE: LazyLock<Regex> = LazyLock::new(|| {
    let name = r#"[^\s<>&/=!?"'][^\s<>&/="']*"#;
    let reference = "&(?:#[0-9]+|#x[0-9A-Fa-f]+|amp|lt|gt|quot|apos);";
    let attribute = format!(r#"\s+{name}\s*=\s*(?:"(?:[^"<&]|{reference})*"|'(?:[^'<&]|{reference})*')"#);
    let start = format!(r"<(?P<start>{name})(?:{attribute})*\s*(?P<empty>/?)>");
    Regex::new(&format!(r"(?s)\A(?:[^<&]+|{reference}|<!--.*?-->|<!\[CDATA\[.*?\]\]>|<\?.*?\?>|</(?P<end>{name})\s*>|{start})")).expect("static pattern")
});

pub(super) fn parse(page: &Page, _consumed: bool, leads: &mut Vec<Lead>) -> bool {
    let e = page.exchange;
    if e.has_type(&["svg"]) || e.path_ends(&[".svg"]) {
        let links = links_in_file(e.body()).unwrap_or_default();
        page.add(&links, page.url(), leads);
        return !links.is_empty();
    }
    if e.is_html() {
        let base = page.base();
        let mut read_to = 0;
        for svg in e.html().elements("svg") {
            // What is in one in another was read with it.
            if svg.range().start < read_to {
                continue;
            }
            read_to = svg.range().end;
            page.add(svg.descendants().filter(|e| matches!(e.name(), "image" | "script")).filter_map(link), &base, leads);
        }
    }
    // The rest of an HTML page is for the parsers after this one.
    false
}

fn link(e: Element) -> Option<String> {
    ["href", "xlink:href"].iter().filter_map(|name| e.attr(name)).find(|url| !url.is_empty())
}

/// The links of every element of `xml`. `None` when it is not well-formed, as the page that a server sends for a picture it
/// does not have: that is not SVG, whatever its address says.
fn links_in_file(xml: &str) -> Option<Vec<String>> {
    let mut links = Vec::new();
    let mut open = Vec::new();
    let mut rest = xml;
    while !rest.is_empty() {
        let piece = PIECE.captures(rest)?;
        let tag = piece.get(0)?;
        rest = &rest[tag.end()..];
        if let Some(name) = piece.name("end") {
            open.pop().filter(|open| *open == name.as_str())?;
        } else if let Some(name) = piece.name("start") {
            if piece["empty"].is_empty() {
                open.push(name.as_str());
            }
            // Read alone, as HTML has other rules on where an element such as a script ends.
            links.extend(Html::new(tag.as_str()).all().next().and_then(link));
        }
    }
    open.is_empty().then_some(links)
}

#[cfg(test)]
mod tests {
    use super::super::testing::parsed;
    use super::*;
    use crate::crawler::CrawlOptions;

    /// As the parser says of `http://www.example.com/{path}`.
    fn found(path: &str, content_type: &str, body: &str) -> (bool, Vec<String>) {
        let request = format!("GET http://www.example.com/{path} HTTP/1.1");
        let (consumed, leads) = parsed(parse, &CrawlOptions::default(), &request, &format!("HTTP/1.1 200 OK\nContent-Type: {content_type}\n\n{body}"));
        assert!(leads.iter().all(|lead| *lead == Lead::get(lead.url.clone())));
        (consumed, leads.into_iter().map(|lead| lead.url).collect())
    }

    fn file(content: &str) -> String {
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"no\"?>\n<svg width=\"5cm\" height=\"3cm\" viewBox=\"0 0 5 3\" version=\"1.1\" xmlns=\"http://www.w3.org/2000/svg\">\n\
             <rect x=\".01\" y=\".01\" width=\"4.98\" height=\"2.98\" fill=\"none\" stroke=\"blue\" stroke-width=\".03\"/>\n{content}</svg>"
        )
    }

    #[test]
    fn a_file_is_svg_by_its_type_or_its_name() {
        let svg = file("<a href=\"/a\"/>");
        for (path, content_type, expected) in [
            ("test.svg", "", true),
            ("TEST.SVG?x=y", "", true),
            ("svgimage", "image/svg+xml", true),
            ("test.test", "", false),
            ("test.xml", "text/xml", false),
            ("a.svg/b", "", false),
        ] {
            let links = if expected { vec!["http://www.example.com/a".to_string()] } else { Vec::new() };
            assert_eq!(found(path, content_type, &svg), (expected, links), "{path} {content_type}");
        }
    }

    #[test]
    fn a_file_without_links_is_left_to_others() {
        let with_type =
            file("<a HREF=\"http://www.w3.org\"/>").replace("<svg", "<!DOCTYPE svg PUBLIC \"-//W3C//DTD SVG 1.1//EN\" \"http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd\">\n<svg");
        for body in [
            "",
            "Foo Bar",
            &file(""),
            &with_type,
            // Not well-formed.
            &file("<text x=\"20\" y=\"35\" class=\"small\">Test & Text</text><a href='/a'/>"),
            &file("<a href=/a></a>"),
            &file("<a href='/a'>"),
            &file("<a href='/a'></b>"),
            &file("<a href='/a?b=1&c=2'/>"),
            &file("<a href='/a'/><!--"),
            "<html><body><a href='/a'>Not found<br></body></html>",
        ] {
            assert_eq!(found("test.svg", "", body), (false, Vec::new()), "{body}");
        }
    }

    #[test]
    fn any_element_of_a_file_may_have_a_link() {
        for (content, expected) in [
            ("<a href=\"http://www.w3.org\">\n<ellipse cx=\"2.5\" cy=\"1.5\" rx=\"2\" ry=\"1\" fill=\"red\"/>\n</a>", "http://www.w3.org/"),
            ("<a HREF=\"http://www.w3.org\"></a>", "http://www.w3.org/"),
            ("<a xlink:href=\"http://www.w3.org\"></a>", "http://www.w3.org/"),
            ("<a XLINK:HREF=\"http://www.w3.org\"></a>", "http://www.w3.org/"),
            ("<a href=\"http://www.example.org/\"/>", "http://www.example.org/"),
            ("<a href=\"test.html\"/>", "http://www.example.com/test.html"),
            ("<a href=\"test\"/>", "http://www.example.com/test"),
            ("<a href=\"/test\"/>", "http://www.example.com/test"),
            ("<a href=\"//www.example.com/foo\"/>", "http://www.example.com/foo"),
            ("<use href=\"//example.org/use_element/upload.php#x\"/>", "http://example.org/use_element/upload.php"),
            ("<a href='' xlink:href = '/b?c=1&amp;d=&#50;' /><!-- <a href='/c'/> & --><![CDATA[<a href='/d'/>]]>", "http://www.example.com/b?c=1&d=2"),
        ] {
            assert_eq!(found("test.svg", "", &file(content)), (true, vec![expected.to_string()]), "{content}");
        }
        // As text, a script would hide what is after it.
        let (_, links) = found("test.svg", "", "<svg><script href='/a.js'/><style/><title>A</title><a href='/b'/></svg>");
        assert_eq!(links, ["http://www.example.com/a.js", "http://www.example.com/b"]);
    }

    #[test]
    fn an_html_page_may_have_svg_in_it() {
        for (element, expected) in [("image", true), ("script", true), ("other", false)] {
            for attribute in ["href", "HREF", "xlink:href", "XLINK:HREF"] {
                let html = format!(
                    "<!DOCTYPE html>\n<h1>SVG Tag Test</h1>\n<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\">\n\
                     <{element} {attribute}=\"/test/html/file\"/>\n</svg>\n<p>\n The attribute points at a URL.\n</p>"
                );
                let links = if expected { vec!["http://www.example.com/test/html/file".to_string()] } else { Vec::new() };
                assert_eq!(found("test.html", "text/html", &html), (false, links), "{element} {attribute}");
            }
        }
        let html = "<base href=/x/><image href=out><svg><svg><image href='a'/></svg><image href='b'/></svg><image href=out><svg><image/></svg>";
        assert_eq!(found("", "text/html", html).1, ["http://www.example.com/x/a", "http://www.example.com/x/b"]);
    }

    #[test]
    fn a_hostile_file_takes_no_longer_than_another() {
        let started = std::time::Instant::now();
        for part in ["<a>", "<a b='", "<a href='/a'/>", "<!--", "<!---->", "<![CDATA[", "<?", "&amp;", "<svg>", "<a b='c' "] {
            found("a.svg", "", &part.repeat(20_000));
            found("a.html", "text/html", &part.repeat(20_000));
        }
        assert!(started.elapsed().as_secs() < 30, "{:?}", started.elapsed());
    }
}
