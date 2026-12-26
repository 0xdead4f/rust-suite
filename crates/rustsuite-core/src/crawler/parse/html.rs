//! Links in HTML, but for forms: in attributes, in text, in comments and in the document type.

use std::sync::LazyLock;

use fancy_regex::Regex;

use super::Page;
use crate::core::{Bytes, JavaPattern};
use crate::crawler::Lead;
use crate::scanner::Html;

/// Elements, and their attributes that hold a link. Of the elements in one line, the order in the page is kept.
const LINKS: [(&[&str], &[&str]); 21] = [
    (&["a"], &["href", "ping"]),
    (&["applet"], &["archive", "codebase", "src"]),
    (&["area"], &["href", "ping"]),
    (&["audio"], &["src"]),
    (&["blockquote"], &["cite"]),
    (&["embed"], &["src"]),
    (&["frame"], &["src"]),
    (&["iframe"], &["src"]),
    (&["input"], &["src"]),
    (&["isindex"], &["action"]),
    (&["link"], &["href"]),
    (&["object"], &["data", "codebase"]),
    (&["param"], &["value"]),
    (&["script"], &["src"]),
    (&["table"], &["background"]),
    (&["td"], &["background"]),
    (&["video", "source"], &["src", "poster"]),
    (&["img"], &["src", "longdesc", "lowsrc", "dynsrc", "srcset"]),
    (&["import"], &["implementation"]),
    (&["html"], &["manifest"]),
    (&["body"], &["background"]),
];
/// Elements whose text may name an address.
const WITH_TEXT: [&str; 10] = ["p", "title", "h1", "h2", "h3", "h4", "h5", "h6", "li", "blockquote"];

static AFTER_NAME: LazyLock<Regex> = LazyLock::new(|| pattern(r#"(?:url\s*=|report-uri)\s*["']?([^;'"]+)"#));
static IN_COMMENT: LazyLock<Regex> = LazyLock::new(|| pattern(r#"(?:http(?:s?):)?//[^\x00-\x1f"'\s<>#()\[\]{}]+"#));
static IN_TEXT: LazyLock<Regex> = LazyLock::new(|| pattern(r#"(?:http(?:s?)://|(?:\s|\B)(?:\.{0,2})//?)[^\x00-\x1f"'\s<>#()\[\]{}]+"#));
static IN_SRCSET: LazyLock<Regex> = LazyLock::new(|| pattern(r#"[^"'=\s,]+\.[^\s,]+"#));

fn pattern(re: &str) -> Regex {
    JavaPattern::compile(re, JavaPattern::CASE_INSENSITIVE).expect("static pattern")
}

/// The address in the likes of `5; url=/next`, or after the `report-uri` of a content security policy.
pub(super) fn url_after_name(text: &str) -> Option<&str> {
    Some(AFTER_NAME.captures(text).ok()??.get(1)?.as_str())
}

/// The scripts, templates and other parts of a page that are text to it, each read as HTML: a script may write links and forms.
pub(super) fn written(html: &Html) -> impl Iterator<Item = Html> {
    let parts = html.all().filter(|e| matches!(e.name(), "script" | "style" | "textarea" | "title"));
    parts.map(|e| e.content()).filter(|text| text.contains('<')).map(Html::new)
}

pub(super) fn parse(page: &Page, consumed: bool, leads: &mut Vec<Lead>) -> bool {
    if consumed || !page.exchange.is_html() {
        return false;
    }
    let html = page.exchange.html();
    let bases: Vec<Option<String>> = html.elements("base").map(|base| base.attr("href")).collect();
    for href in bases.iter().flatten() {
        page.add([href], page.url(), leads);
    }

    let base = page.base();
    let folder = if base.ends_with('/') { base.clone() } else { format!("{base}/") };
    let has_base = bases.first().and_then(Option::as_ref).is_some_and(|href| !href.is_empty() && page.canonical(href, page.url()).is_some());
    let top = has_base.then(|| base.split('/').nth(3).filter(|top| !top.is_empty()).map_or_else(String::new, |top| format!("/{top}/")));
    let mut reader = Reader { page, base, folder, top, leads };

    let parts: Vec<Html> = written(html).collect();
    let all = || std::iter::once(html).chain(&parts);
    for html in all() {
        reader.read(html);
    }
    if page.options.comments {
        for comment in all().flat_map(Html::comments) {
            let html = Html::new(comment);
            let found = reader.read(&html);
            if !written(&html).fold(found, |found, part| reader.read(&part) || found) {
                for url in matches(&IN_COMMENT, comment) {
                    reader.add(url);
                }
            }
        }
    }
    for part in html.doctypes().flat_map(|doctype| doctype.trim_end_matches('>').split(' ')) {
        if let Some(url) = part.strip_prefix('"').and_then(|part| part.strip_suffix('"')) {
            reader.add(url);
        }
    }
    false
}

fn matches<'t>(pattern: &'static Regex, text: &'t str) -> impl Iterator<Item = &'t str> {
    pattern.find_iter(text).map_while(Result::ok).map(|found| found.as_str())
}

struct Reader<'a> {
    page: &'a Page<'a>,
    /// What links are relative to.
    base: String,
    /// The same for addresses in text, as a folder.
    folder: String,
    /// If the page has a `<base>`, the first folder in its path, between slashes, or nothing.
    top: Option<String>,
    leads: &'a mut Vec<Lead>,
}

impl Reader<'_> {
    fn add(&mut self, url: &str) {
        self.page.add([url], &self.base, self.leads);
    }

    /// Whether `html` has anything that should be a link, even if it leads nowhere.
    fn read(&mut self, html: &Html) -> bool {
        let mut found = false;
        for (names, attributes) in LINKS {
            for e in html.all().filter(|e| names.contains(&e.name())) {
                for attribute in attributes {
                    let Some(value) = e.attr(attribute) else { continue };
                    found = true;
                    match *attribute {
                        "ping" => value.split_ascii_whitespace().for_each(|url| self.add(url)),
                        "srcset" => matches(&IN_SRCSET, &value).for_each(|url| self.add(url)),
                        _ => self.add(&value),
                    }
                }
            }
        }
        found |= self.read_text(html);
        for meta in html.elements("meta") {
            let Some(content) = meta.attr("content") else { continue };
            let is = |value: Option<String>, names: &[&str]| value.is_some_and(|value| names.iter().any(|name| value.eq_ignore_ascii_case(name)));
            let equiv = meta.attr("http-equiv");
            let url = if equiv.is_some() {
                url_after_name(&content).filter(|_| is(equiv, &["refresh", "location", "content-security-policy"]))
            } else {
                Some(content.as_str()).filter(|url| is(meta.attr("name"), &["msapplication-config"]) && !url.is_empty() && !url.eq_ignore_ascii_case("none"))
            };
            if let Some(url) = url {
                self.add(url);
                found = true;
            }
        }
        found
    }

    fn read_text(&mut self, html: &Html) -> bool {
        let mut found = false;
        let mut read_to = 0;
        for e in html.all().filter(|e| WITH_TEXT.contains(&e.name())) {
            // The text of one in another was read with it.
            if e.range().start < read_to {
                continue;
            }
            read_to = e.range().end;
            for url in matches(&IN_TEXT, &e.visible_text()) {
                let mut url = Bytes::trim(url);
                // With a `<base>` a path is relative to it, unless it is in the same folder: else each page would lead to a deeper one.
                if let Some(top) = &self.top
                    && let Some(relative) = url.strip_prefix('/').filter(|rest| !rest.starts_with('/'))
                    && (top.is_empty() || !url.starts_with(top.as_str()))
                {
                    url = relative;
                }
                if url.starts_with('.') {
                    url = url.find('/').map_or(url, |slash| &url[slash..]);
                }
                self.page.add([url], &self.folder, self.leads);
                found = true;
            }
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crawler::CrawlOptions;
    use crate::scanner::passive::testing::exchange;

    fn found_at(path: &str, comments: bool, html: &str) -> Vec<String> {
        let exchange = exchange(&format!("GET http://example.com{path} HTTP/1.1"), &format!("HTTP/1.1 200 OK\nContent-Type: text/html; charset=UTF-8\n\n{html}"));
        let mut leads = Vec::new();
        assert!(!parse(&Page::new(&exchange, &CrawlOptions { comments, ..Default::default() }), false, &mut leads));
        assert!(leads.iter().all(|lead| *lead == Lead::get(lead.url.clone())));
        leads.into_iter().map(|lead| lead.url).collect()
    }

    /// What a page has beside its `<base>`, which is `http://example.com/sample/`.
    fn found(body: &str) -> Vec<String> {
        let mut all = found_at("/", true, &format!("<!DOCTYPE html><html><head><base href=\"http://example.com/sample/\"><title>A - B</title></head><body>{body}</body></html>"));
        assert_eq!(all.remove(0), "http://example.com/sample/");
        all
    }

    #[test]
    fn a_slash_beside_a_word_goes_on_with_an_address_only() {
        for (html, expected) in [
            ("<p><a>GNU</a>/Linux, <code>10.0.0.0</code>/24</p>", &[][..]),
            ("<p>POST /api/v1/<code>users</code></p>", &["http://example.com/api/v1/users"]),
            ("<p><code>/api/v1</code>/users, https://<a>a.example/docs</a></p>", &["http://example.com/api/v1/users,", "https://a.example/docs"]),
            ("<li>/<a href=/d>Docs</a></li>", &["http://example.com/d"]),
            ("<p><a>Home</a> /<a>Docs</a> <a>C++</a>/<a>Java</a></p>", &[]),
        ] {
            assert_eq!(found_at("/", true, html), expected, "{html}");
        }
    }

    #[test]
    fn only_html_that_no_other_parser_knows_is_read() {
        for (consumed, content_type, expected) in [(false, "text/html", 1), (true, "text/html", 0), (false, "text/plain", 0)] {
            let exchange = exchange("GET / HTTP/1.1", &format!("HTTP/1.1 200 OK\nContent-Type: {content_type}\n\n<a href=/b>"));
            let mut leads = Vec::new();
            assert!(!parse(&Page::new(&exchange, &CrawlOptions::default()), consumed, &mut leads));
            assert_eq!(leads.len(), expected, "{consumed} {content_type}");
        }
        assert!(found("").is_empty());
    }

    #[test]
    fn many_attributes_are_links() {
        for (element, attribute) in [
            ("a", "href"),
            ("a", "ping"),
            ("applet", "archive"),
            ("applet", "codebase"),
            ("applet", "src"),
            ("area", "href"),
            ("area", "ping"),
            ("audio", "src"),
            ("blockquote", "cite"),
            ("body", "background"),
            ("embed", "src"),
            ("frame", "src"),
            ("html", "manifest"),
            ("iframe", "src"),
            ("img", "dynsrc"),
            ("img", "longdesc"),
            ("img", "lowsrc"),
            ("img", "src"),
            ("IMPORT", "implementation"),
            ("input", "src"),
            ("isindex", "action"),
            ("link", "href"),
            ("object", "codebase"),
            ("object", "data"),
            ("param", "value"),
            ("script", "src"),
            ("source", "src"),
            ("table", "background"),
            ("td", "background"),
            ("video", "poster"),
            ("video", "src"),
        ] {
            let mut expected = vec![
                "http://a.example.com/base/scheme",
                "http://a.example.com:8000/b",
                "https://a.example.com/c?a=b",
                "http://example.com/sample/a/relative",
                "http://example.com/sample/",
                "http://example.com/a/absolute",
                "ftp://a.example.com/",
            ];
            if attribute == "ping" {
                // It is a list, and this one is empty.
                expected.remove(4);
            }
            let links = [
                "//a.example.com/base/scheme",
                "http://a.example.com:8000/b",
                "https://a.example.com/c?a=b#fragment",
                "a/relative",
                "",
                "/a/absolute",
                "ftp://a.example.com/",
                "mailto:a@example.com",
                "javascript:hello();",
                "scheme://a.example.com/invalid",
            ];
            let body: String = links.iter().map(|link| format!("<{element} x {attribute}=\"{link}\">text</{element}>\n")).collect();
            assert_eq!(found(&format!("{body}<{element}></{element}>")), expected, "{element} {attribute}");
        }
    }

    #[test]
    fn some_attributes_are_lists_of_links() {
        let cases: [(&str, &[&str]); 11] = [
            // The order of the attributes does not count.
            (r#"<a ping="https://ping.first.com/" href="http://b.example.com/">"#, &["http://b.example.com/", "https://ping.first.com/"]),
            (r#"<a href="mailto:a@example.com" ping="http://ping.example.com/mailping">"#, &["http://ping.example.com/mailping"]),
            (r#"<a href="javascript:hello();" ping="javascript:function("ping.com")">"#, &[]),
            (r#"<a ping="http://ping.example.com/  http://pong.example.com/">"#, &["http://ping.example.com/", "http://pong.example.com/"]),
            ("<area ping=\"http://ping.example.com/ \t http://pong.example.com/\"/>", &["http://ping.example.com/", "http://pong.example.com/"]),
            (r#"<img srcset="/img/1x.found 1x, /img/2x.found 2x">"#, &["http://example.com/img/1x.found", "http://example.com/img/2x.found"]),
            (r#"<img srcset="/img/one.found">"#, &["http://example.com/img/one.found"]),
            (r#"<img srcset="/img/1.found, /img/2.found, /img/3.found">"#, &["http://example.com/img/1.found", "http://example.com/img/2.found", "http://example.com/img/3.found"]),
            (r#"<img srcset="/img/1.found,/img/2.found,/img/3.found">"#, &["http://example.com/img/1.found", "http://example.com/img/2.found", "http://example.com/img/3.found"]),
            (r#"<img srcset="/img/1.found 1x,/img/2.found">"#, &["http://example.com/img/1.found", "http://example.com/img/2.found"]),
            (r#"<img srcset="1.png 200w, 2.png 400w"><img srcset="">"#, &["http://example.com/sample/1.png", "http://example.com/sample/2.png"]),
        ];
        for (html, expected) in cases {
            assert_eq!(found(html), expected, "{html}");
        }
    }

    #[test]
    fn a_video_has_sources() {
        let html = r#"<video src="http://poster.example.com/" poster="poster/relative">
            <video><source src="/flower.webm" type="video/webm"><source src="/flower.mp4" type="video/mp4"></video>
            <video src="ftp://src.precedence.example.com/"><source src="/still.webm"><source src="/still.mp4"></video><video>"#;
        let expected = [
            "http://poster.example.com/",
            "http://example.com/sample/poster/relative",
            "http://example.com/flower.webm",
            "http://example.com/flower.mp4",
            "ftp://src.precedence.example.com/",
            "http://example.com/still.webm",
            "http://example.com/still.mp4",
        ];
        assert_eq!(found(html), expected);
    }

    #[test]
    fn links_are_relative_to_the_base_and_bases_to_the_page() {
        let cases: [(&str, &str, &[&str]); 6] = [
            ("/", "<a href=relative/no/base>", &["http://example.com/relative/no/base"]),
            ("/", "<base><a href=relative/no/base>", &["http://example.com/relative/no/base"]),
            ("/", "<base href=''><a href=relative/no/base>", &["http://example.com/", "http://example.com/relative/no/base"]),
            ("/a/b", "<base href=/base/><a href=relative><a href=/absolute>", &["http://example.com/base/", "http://example.com/base/relative", "http://example.com/absolute"]),
            ("/a/b", "<base href=base/><a href=relative><a href=/absolute>", &["http://example.com/a/base/", "http://example.com/a/base/relative", "http://example.com/absolute"]),
            (
                "/",
                "<base href=//base.example.com/base/scheme><base href=http://base.example.com:8000/b><base href='https://base.example.com/c?a=b#fragment'><base href=base/relative>\
                 <base href=''><base href=/base/absolute><base href=ftp://base.example.com/><base href=http://example.com/sample/>\
                 <base href=mailto:base@example.com><base href=javascript:hello();><base href=scheme://base.example.com/invalid>",
                &[
                    "http://base.example.com/base/scheme",
                    "http://base.example.com:8000/b",
                    "https://base.example.com/c?a=b",
                    "http://example.com/base/relative",
                    "http://example.com/",
                    "http://example.com/base/absolute",
                    "ftp://base.example.com/",
                    "http://example.com/sample/",
                ],
            ),
        ];
        for (path, html, expected) in cases {
            assert_eq!(found_at(path, true, html), expected, "{html}");
        }
    }

    #[test]
    fn a_meta_element_may_name_an_address() {
        for (attributes, expected) in [
            (r#"http-equiv="refresh" content="0;URL=//meta.example.com:8443/refresh""#, Some("http://meta.example.com:8443/refresh")),
            (r#"http-equiv="refresh" content="0;URL=https://meta.example.com/refresh""#, Some("https://meta.example.com/refresh")),
            (r#"http-equiv="refresh" content="0;URL=meta/relative""#, Some("http://example.com/sample/meta/relative")),
            (r#"http-equiv="refresh" content="0;URL=/meta/absolute""#, Some("http://example.com/meta/absolute")),
            (r#"http-equiv="refresh" content="0;URL='http://meta.example.com/single'""#, Some("http://meta.example.com/single")),
            (r#"http-equiv="refresh" content='0;URL="http://meta.example.com/double"'"#, Some("http://meta.example.com/double")),
            (r#"http-equiv="refresh" content="0;URL=ftp://meta.example.com/refresh""#, Some("ftp://meta.example.com/refresh")),
            (r#"http-equiv="location" content="url=//meta.example.com:8080/location""#, Some("http://meta.example.com:8080/location")),
            (r#"http-equiv="location" content="url=https://meta.example.com/location""#, Some("https://meta.example.com/location")),
            (r#"http-equiv="location" content="url=meta/relative""#, Some("http://example.com/sample/meta/relative")),
            (r#"http-equiv="location" content="url=/meta/absolute""#, Some("http://example.com/meta/absolute")),
            (r#"http-equiv="location" content="url=ftp://meta.example.com/location""#, Some("ftp://meta.example.com/location")),
            (r#"http-equiv="Content-Security-Policy" content="script-src 'self'; report-uri /meta/csp""#, Some("http://example.com/meta/csp")),
            (r#"http-equiv="Content-Security-Policy" content="script-src 'self'; report-uri //meta.example.com:4444/csp""#, Some("http://meta.example.com:4444/csp")),
            (r#"http-equiv="Content-Security-Policy" content="script-src 'self'; report-uri https://meta.example.com/csp""#, Some("https://meta.example.com/csp")),
            (r#"http-equiv="Content-Security-Policy" content="script-src 'self'; report-uri meta/csp""#, Some("http://example.com/sample/meta/csp")),
            (r#"http-equiv="Content-Security-Policy" content="script-src 'self'; report-uri ftp://meta.example.com/csp/""#, Some("ftp://meta.example.com/csp/")),
            (r#"name="msapplication-config" content="/meta/ms""#, Some("http://example.com/meta/ms")),
            (r#"name="msapplication-config" content="//meta.example.com:1337/ms""#, Some("http://meta.example.com:1337/ms")),
            (r#"name="msapplication-config" content="https://meta.example.com/ms""#, Some("https://meta.example.com/ms")),
            (r#"name="msapplication-config" content="meta/ms""#, Some("http://example.com/sample/meta/ms")),
            (r#"name="msapplication-config" content="ftp://meta.example.com/ms""#, Some("ftp://meta.example.com/ms")),
            (r#"http-equiv="refresh" content="0;URL=scheme://meta.example.com/refresh/ignored""#, None),
            (r#"http-equiv="refresh" content="0;URL=""#, None),
            (r#"http-equiv="refresh" content="""#, None),
            (r#"http-equiv="refresh""#, None),
            (r#"http-equiv="location" content="url=scheme://meta.example.com/location/ignored""#, None),
            (r#"http-equiv="location" content="url=""#, None),
            (r#"http-equiv="location" content="""#, None),
            (r#"http-equiv="location""#, None),
            (r#"http-equiv="ignored" content="0;URL=http://meta.example.com/ignored/1""#, None),
            (r#"http-equiv="ignored" content="url=http://meta.example.com/ignored/2""#, None),
            (r#"name="" content="ftp://meta.example.com/name/empty""#, None),
            (r#"name="not-msapplication" content="http://meta.example.com/notms""#, None),
            (r#"name="msapplication-config" content="""#, None),
            (r#"name="msapplication-config""#, None),
            (r#"name="msapplication-config" content=none"#, None),
        ] {
            assert_eq!(found(&format!("<meta {attributes}>")), expected.into_iter().collect::<Vec<_>>(), "{attributes}");
        }
    }

    #[test]
    fn text_may_name_addresses() {
        let sample = "<base href='http://example.com/sample'>";
        let cases: [(&str, &str, &[&str]); 12] = [
            (sample, "<p>an inline string (http) - http://example2.com/test/p/string/fullUrl</p></br>", &["http://example2.com/test/p/string/fullUrl"]),
            (sample, "<p>an inline string (absolute) - /with/base/tag</p>", &["http://example.com/sample/with/base/tag"]),
            (sample, "<p>an inline string (absolute dotted) - /.absolute-dotted</p>", &["http://example.com/sample/.absolute-dotted"]),
            (sample, "<p>an inline string (sub-domain using base scheme) - //string.example.com:8443/inline</p>", &["http://string.example.com:8443/inline"]),
            (sample, "<p>an inline string (dot prefix) - ./dot-prefix/inline</p>", &["http://example.com/dot-prefix/inline"]),
            (sample, "<p>an inline string (dot dot prefix) - ../dot-dot-prefix/inline</p>", &["http://example.com/dot-dot-prefix/inline"]),
            (sample, "<p>No URLs <strong>here</strong> and/or there.</p>/not/in/an/element", &[]),
            (
                "<base href=/base/absolute>",
                "<p>\nhttp://example.com/sample/\n/base/still/absolute\n/relative\n</p>",
                &["http://example.com/sample/", "http://example.com/base/still/absolute", "http://example.com/base/absolute/relative"],
            ),
            // Without a `<base>` a path is one.
            (
                "",
                "<title>/a</title><h1>/b</h1><h6>/c</h6><blockquote>/d</blockquote>",
                &["http://example.com/a", "http://example.com/b", "http://example.com/c", "http://example.com/d"],
            ),
            ("<base href=/>", "<p>/a", &["http://example.com/a"]),
            // Once, though both elements have it.
            ("", "<ul><li><p>/a</p></li></ul>", &["http://example.com/a"]),
            ("", "<p><script>'/a'</script><b title=/b>", &[]),
        ];
        for (base, html, expected) in cases {
            let found = found_at("/", true, &format!("{base}{html}"));
            assert_eq!(found[usize::from(!base.is_empty())..], *expected, "{base}{html}");
        }
        // A base that leads nowhere is none.
        assert_eq!(found_at("/b/c", true, "<base href=javascript:><p>/a"), ["http://example.com/a"]);
    }

    #[test]
    fn comments_are_read_as_html_or_else_as_text() {
        let cases: [(&str, &[&str]); 12] = [
            ("<!--\n<a href=\"http://a.example.com/\">http://not.example.com</a><br />\n-->", &["http://a.example.com/"]),
            ("<!--<map>\n<area href=\"http://area.example.com/\" /></map>-->", &["http://area.example.com/"]),
            ("<!--<frameset><frame src=\"http://frame.example.com/\" /></frameset>-->", &["http://frame.example.com/"]),
            ("<!--<iframe src=\"http://iframe.example.com/\"></iframe>-->", &["http://iframe.example.com/"]),
            ("<!--<img src=\"http://img.example.com/\">-->", &["http://img.example.com/"]),
            ("<!--<link href=\"http://link.example.com/\">-->", &["http://link.example.com/"]),
            ("<!--<meta http-equiv=\"refresh\" content=\"0;URL=//meta.example.com/refresh/\">-->", &["http://meta.example.com/refresh/"]),
            ("<!--<meta http-equiv=\"location\" content=\"url=//meta.example.com/location/\">-->", &["http://meta.example.com/location/"]),
            ("<!--<script src=\"http://script.example.com/\"></script>-->", &["http://script.example.com/"]),
            ("<!--<script>document.write('<a href=\"/a\">//b</a>');</script>-->", &["http://example.com/a"]),
            (
                "<!-- Following valid HTTP URLs in HTML comments:
                 - //plaincomment.example.com some text not part of URL
                 - \"//plaincomment.example.com/z.php?x=y\" more text not part of URL
                 - 'http://plaincomment.example.com/c.pl?x=y' even more text not part of URL
                 - <https://plaincomment.example.com/d.asp?x=y> ...
                 - https://plaincomment.example.com/e/e1/e2.html?x=y#stop fragment should be ignored
                 - (https://plaincomment.example.com/surrounded/with/parenthesis) parenthesis should not be included
                 - [https://plaincomment.example.com/surrounded/with/brackets] brackets should not be included
                 - {https://plaincomment.example.com/surrounded/with/curly/brackets} curly brackets should not be included -->",
                &[
                    "http://plaincomment.example.com/",
                    "http://plaincomment.example.com/z.php?x=y",
                    "http://plaincomment.example.com/c.pl?x=y",
                    "https://plaincomment.example.com/d.asp?x=y",
                    "https://plaincomment.example.com/e/e1/e2.html?x=y",
                    "https://plaincomment.example.com/surrounded/with/parenthesis",
                    "https://plaincomment.example.com/surrounded/with/brackets",
                    "https://plaincomment.example.com/surrounded/with/curly/brackets",
                ],
            ),
            (
                "<!-- - ://plaincomment.example.com/variant1\n - ftp://plaincomment.example.com/variant2 -->",
                &["http://plaincomment.example.com/variant1", "http://plaincomment.example.com/variant2"],
            ),
        ];
        for (html, expected) in cases {
            assert_eq!(found(html), expected, "{html}");
            assert!(found_at("/", false, html).is_empty(), "{html}");
        }
    }

    #[test]
    fn a_document_has_links_around_its_body() {
        for html in [
            "<!DOCTYPE html \"http://example.com/found\"><html>",
            "<!DOCTYPE html \"/found\"><html>",
            "<html xmlns=\"http://www.w3.org/1999/xhtml\" manifest=\"http://example.com/found\">",
            "<html xmlns=\"http://www.w3.org/1999/xhtml\" manifest=\"/found\">",
            "<body background=\"http://example.com/found\">",
            "<body background=\"/found\">",
        ] {
            assert_eq!(found_at("/", false, html), ["http://example.com/found"], "{html}");
        }
        assert!(found_at("/", false, "<!DOCTYPE html PUBLIC \"-//W3C//DTD HTML 4.01//EN\" \">").is_empty());
    }

    #[test]
    fn a_script_may_write_links() {
        assert_eq!(found("<script>if (a < b) document.write('<a href=\"/a\">');</script>"), ["http://example.com/a"]);
        assert_eq!(found("<script><!--\n// See http://example.com/b\n--></script>"), ["http://example.com/b"]);
    }

    #[test]
    fn a_hostile_page_takes_no_longer_than_another() {
        let started = std::time::Instant::now();
        for part in [
            "<li>",
            "<ul><li>/a",
            "<video><source src=a>",
            "<title><p>",
            "<!--//a-->",
            "<!--",
            "<!---->",
            "<p>/",
            "<p>.",
            "<p>http:",
            "<img srcset=a",
            "a",
            "/",
            " //a",
            "<meta http-equiv=refresh content=url",
        ] {
            found(&part.repeat(10_000));
        }
        // Each link would be as long as the base.
        let long = found_at("/", true, &format!("<base href=/{}/>{}", "a".repeat(16_000), "<a href=b>".repeat(3_000)));
        assert!(long.iter().map(String::len).sum::<usize>() < Page::MOST);
        assert!(started.elapsed().as_secs() < 30, "{:?}", started.elapsed());
    }
}
