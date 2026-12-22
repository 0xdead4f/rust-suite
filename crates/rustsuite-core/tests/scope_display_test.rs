use rustsuite_core::core::{HttpService, Scope, ScopeRule};

#[test]
fn a_bare_host_rule_displays_as_plain_text() {
    let scope = Scope::new();
    let mut bare = ScopeRule::default();
    bare.prefix = Some("testaspnet.vulnweb.com".to_string());
    scope.include_mut().push(bare);
    let r = scope.include().last().cloned().unwrap();
    assert_eq!(r.describe(), "testaspnet.vulnweb.com", "host reads cleanly");
    assert!(r.is_prefix(), "a target host is a prefix rule");
}

#[test]
fn a_dotted_host_keeps_its_dots_and_loses_the_quote_markers() {
    assert_eq!(Scope::display("^\\Qa.b.example.com\\E$"), "a.b.example.com", "dotted host");
}

#[test]
fn anchors_alone_are_stripped_from_a_hand_written_regex() {
    assert_eq!(Scope::display("^.*\\.example\\.com$"), ".*\\.example\\.com", "regex kept");
}

#[test]
fn null_and_empty_patterns_are_safe() {
    assert_eq!(Scope::display(None), "", "null pattern");
    assert_eq!(Scope::display(""), "", "empty pattern");
}

#[test]
fn a_host_rule_takes_an_address_or_a_range_of_them() {
    let hit = |rule: &str, host: &str| ScopeRule::new("any", rule, "", "").matches(&HttpService::new(host, 80, false), Some("/"));
    for (rule, inside, outside) in [
        ("127.0.0.1", "127.0.0.1", "127.0.0.10"),
        ("127.0.0.0/8", "127.200.3.4", "128.0.0.1"),
        ("10.1.2.3/16", "10.1.255.255", "10.2.0.0"),
        ("0.0.0.0/0", "8.8.8.8", "example.com"),
        ("127.0.0.1-255", "127.0.0.77", "127.0.1.1"),
        (" 127.0.0.1 - 127.0.0.9 ", "127.0.0.9", "127.0.0.10"),
        ("fe80::/10", "[febf::1]", "[fec0::1]"),
        ("::1", "[::1]", "[::11]"),
        ("^127\\.0\\.0\\.\\d$", "127.0.0.1", "127.0.0.10"),
        ("example", "www.example.com", "10.0.0.1"),
    ] {
        assert!(hit(rule, inside), "{rule} covers {inside}");
        assert!(!hit(rule, outside), "{rule} does not cover {outside}");
    }
    let s = Scope::new();
    s.include_mut().push(ScopeRule::new("any", "10.0.0.0/8", "", ""));
    s.exclude_mut().push(ScopeRule::new("any", "10.0.0.1-9", "", ""));
    let sees = |host: &str| s.is_in_scope(&HttpService::new(host, 80, false), "/");
    assert_eq!((sees("10.0.0.9"), sees("10.0.0.10")), (false, true));
}
