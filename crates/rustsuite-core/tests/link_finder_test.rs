use rustsuite_core::target::LinkFinder;

fn links(base: &str, html: &str) -> Vec<String> {
    LinkFinder::links(Some(base), Some(html))
}

#[test]
fn href_src_and_action_values_are_resolved_against_the_page() {
    let l = links("http://example.com/a/page.html", "<a href=\"/x\">x</a><img src='img/y.png'><form action=../post><script src=//cdn.example.net/s.js></script>");
    assert_eq!(l, vec!["http://example.com/x", "http://example.com/a/img/y.png", "http://example.com/post", "http://cdn.example.net/s.js"], "resolved links in document order");
}

#[test]
fn fragments_are_dropped_and_repeats_collapse() {
    let l = links("https://example.com/", "<a href='/a#top'></a><a href=\"/a\"></a><a href='#here'></a>");
    assert_eq!(l, vec!["https://example.com/a"], "one link");
}

#[test]
fn non_web_schemes_are_ignored() {
    let l = links(
        "http://example.com/",
        "<a href='javascript:void(0)'></a><a href='mailto:a@example.com'></a><img src='data:image/png;base64,AAAA'><a href='ftp://example.com/f'></a>",
    );
    assert!(l.is_empty(), "nothing kept");
}

#[test]
fn queries_are_kept_entities_decoded_and_default_ports_omitted() {
    let l = links("http://example.com:80/", "<a href='/s?q=1&amp;id=2'></a><a href='http://EXAMPLE.com:8080/z'></a>");
    assert_eq!(l, vec!["http://example.com/s?q=1&id=2", "http://example.com:8080/z"], "normalised");
}

#[test]
fn an_attribute_name_inside_another_word_is_not_a_link() {
    let l = links("http://example.com/", "<div data-nosrc=\"/no\" xhref='/no2'><a href='/yes'></a></div>");
    assert_eq!(l, vec!["http://example.com/yes"], "only the real attribute");
}

#[test]
fn path_on_gives_the_path_only_for_the_same_origin() {
    assert_eq!(LinkFinder::path_on("http://example.com", "http://example.com/a?b=1").as_deref(), Some("/a?b=1"), "same site");
    assert_eq!(LinkFinder::path_on("http://example.com", "http://example.com.evil.net/a"), None, "prefix of another host");
    assert_eq!(LinkFinder::path_on("http://example.com", "https://example.com/a"), None, "other scheme");
    assert_eq!(LinkFinder::path_on("http://example.com", "http://example.com:8080/a"), None, "other port");
}

#[test]
fn bad_input_gives_no_links() {
    assert!(LinkFinder::links(None, Some("<a href='/x'>")).is_empty(), "no base");
    assert!(LinkFinder::links(Some("http://example.com/"), None).is_empty(), "no body");
    assert!(links("http://example.com/", "<a href='http://[bad'>").is_empty(), "unparseable");
}

#[test]
fn links_resolve_as_a_browser_resolves_them() {
    for (link, want) in [
        ("?q=1", "http://example.com/a/b?q=1"),
        ("../../x", "http://example.com/x"),
        ("http://my_host.example/x", "http://my_host.example/x"),
        ("http://u:p@example.com/x", "http://example.com/x"),
        ("/x|y z", "http://example.com/x|y%20z"),
        ("/\u{c3}\u{a9}", "http://example.com/%C3%A9"),
    ] {
        assert_eq!(links("http://example.com/a/b", &format!("<a href='{link}'>")), [want], "{link}");
    }
}

#[test]
fn the_link_count_is_capped() {
    let html: String = (0..600).map(|i| format!("<a href='/p{i}'>")).collect();
    let l = links("http://example.com/", &html);
    assert_eq!(l.len(), LinkFinder::MAX_LINKS);
    assert_eq!(l[0], "http://example.com/p0");
}
