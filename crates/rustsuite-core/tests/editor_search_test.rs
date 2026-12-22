use rustsuite_core::ui::{TextRange, find_all, hover_decode};

fn spans(found: &[TextRange]) -> String {
    found.iter().map(|(s, e)| format!("{s}-{e}")).collect::<Vec<_>>().join(" ")
}

#[test]
fn a_plain_term_is_found_with_or_without_regard_to_case() {
    assert_eq!(spans(&find_all("Host: host HOST", "host", false, false)), "0-4 6-10 11-15", "any case");
    assert_eq!(spans(&find_all("Host: host HOST", "host", true, false)), "6-10", "exact case");
    assert_eq!(spans(&find_all("aaa", "aa", true, false)), "0-2 1-3", "overlapping");
    assert!(find_all("abc", "", false, false).is_empty(), "no term");
}

#[test]
fn a_regex_finds_its_matches_and_a_broken_one_finds_nothing() {
    assert_eq!(spans(&find_all("id=12&uid=345", r"\d+", false, true)), "3-5 10-13", "digits");
    assert_eq!(spans(&find_all("a.b", "a.b", false, false)), "0-3", "a plain dot is a dot");
    assert!(find_all("abc", "(", false, true).is_empty(), "will not compile");
    assert!(find_all("abc", "x*", false, true).is_empty(), "matches nothing at all, and ends");
}

#[test]
fn a_selection_decodes_from_url_entity_and_base64_forms() {
    assert_eq!(hover_decode(Some("a%20b%3Dc")).as_deref(), Some("a b=c"), "URL");
    assert_eq!(hover_decode(Some("&lt;b&gt;")).as_deref(), Some("<b>"), "entities");
    assert_eq!(hover_decode(Some("aGVsbG8gd29ybGQ=")).as_deref(), Some("hello world"), "Base64");
    assert_eq!(hover_decode(Some("plain words")), None, "already plain");
    assert_eq!(hover_decode(Some("ab")), None, "too short to mean anything");
    assert_eq!(hover_decode(None), None, "nothing selected");
}

// Offsets are UTF-8 bytes of the original text, whatever case folding does.
#[test]
fn offsets_are_bytes_of_the_text_searched() {
    assert_eq!(spans(&find_all("ÉCOLE école", "école", false, false)), "0-6 7-13", "any case, multibyte");
    assert_eq!(spans(&find_all("ÉCOLE école", "école", true, false)), "7-13", "exact case");
    assert_eq!(spans(&find_all("aéa", "a", false, true)), "0-1 3-4", "regex");
}

#[test]
fn an_empty_regex_match_moves_the_region_on_one_char() {
    assert_eq!(spans(&find_all("ab", "^", false, true)), "", "empty matches are never found");
    assert_eq!(spans(&find_all("xab", "^a|q*", false, true)), "1-2", "the moved region's start anchors `^`");
    assert_eq!(spans(&find_all("aB", "b", false, true)), "1-2", "case-insensitive regex");
}
