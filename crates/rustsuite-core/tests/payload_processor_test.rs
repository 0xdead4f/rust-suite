use rustsuite_core::intruder::{Config, PayloadProcessor, PayloadRules, PayloadSet, Rule, RuleKind, payload_set_config};
use std::collections::BTreeMap;

fn rule(kind: RuleKind, a: &str, b: &str, from: i32, length: i32, payload: &str) -> Option<String> {
    let mut r = Rule::new(kind);
    r.a = a.to_string();
    r.b = b.to_string();
    r.from = from;
    r.length = length;
    PayloadProcessor::apply(&r, payload, payload, "")
}

#[test]
fn skip_if_matches_flags_only_payloads_that_match_the_regex() {
    assert!(PayloadProcessor::skips("<script>", Some("[<>]")), "angle brackets matched");
    assert!(!PayloadProcessor::skips("plain", Some("[<>]")), "plain payload not skipped");
    assert!(!PayloadProcessor::skips("anything", Some("")), "empty rule never skips");
    assert!(!PayloadProcessor::skips("anything", Some("(")), "a bad regex never skips");
}

#[test]
fn every_rule_type_does_what_it_is_named_for() {
    assert_eq!(rule(RuleKind::Prefix, "pre-", "", 0, 0, "abc"), Some("pre-abc".into()), "add prefix");
    assert_eq!(rule(RuleKind::Suffix, "-end", "", 0, 0, "abc"), Some("abc-end".into()), "add suffix");
    assert_eq!(rule(RuleKind::MatchReplace, "[0-9]+", "N", 0, 0, "a1b22"), Some("aNbN".into()), "match and replace");
    assert_eq!(rule(RuleKind::Substring, "", "", 1, 3, "abcdef"), Some("bcd".into()), "substring");
    assert_eq!(rule(RuleKind::Substring, "", "", 4, 9, "abcdef"), Some("ef".into()), "substring past the end");
    assert_eq!(rule(RuleKind::Substring, "", "", 9, 2, "abcdef"), Some("".into()), "substring from beyond the end");
    assert_eq!(rule(RuleKind::ReverseSubstring, "", "", 1, 3, "abcdef"), Some("cde".into()), "reverse substring");
    assert_eq!(rule(RuleKind::ReverseSubstring, "", "", 0, 99, "abcdef"), Some("abcdef".into()), "reverse substring longer than the payload");
    assert_eq!(rule(RuleKind::Case, "To upper case", "", 0, 0, "aBc"), Some("ABC".into()), "modify case");
    assert_eq!(rule(RuleKind::Case, "To Propername", "", 0, 0, "aBc dE"), Some("Abc de".into()), "Propername");
    assert_eq!(rule(RuleKind::Hash, "MD5", "", 0, 0, "abc"), Some("900150983cd24fb0d6963f7d28e17f72".into()), "hash");
    assert_eq!(rule(RuleKind::Skip, "^a", "", 0, 0, "abc"), None, "skip if matches");
    assert_eq!(rule(RuleKind::Skip, "^z", "", 0, 0, "abc"), Some("abc".into()), "kept when it does not match");
}

#[test]
fn each_encoding_and_each_decoding_back() {
    assert_eq!(PayloadRules::encode("a b&<", "URL-encode key characters"), "a%20b%26%3c", "URL key");
    assert_eq!(PayloadRules::encode("ab", "URL-encode all characters"), "%61%62", "URL all");
    assert_eq!(PayloadRules::encode("ab", "URL-encode all characters (Unicode)"), "%u0061%u0062", "URL Unicode");
    assert_eq!(PayloadRules::encode("a<b>&\"", "HTML-encode key characters"), "a&lt;b&gt;&amp;&quot;", "HTML key");
    assert_eq!(PayloadRules::encode("a<", "HTML-encode all characters"), "&#x61;&lt;", "HTML all");
    assert_eq!(PayloadRules::encode("a<", "HTML-encode all characters (numeric entities)"), "&#97;&#60;", "HTML numeric");
    assert_eq!(PayloadRules::encode("a<", "HTML-encode all characters (hex entities)"), "&#x61;&#x3c;", "HTML hex");
    assert_eq!(PayloadRules::encode("hello", "Base64-encode"), "aGVsbG8=", "Base64");
    assert_eq!(PayloadRules::encode("ab", "Encode as ASCII hex"), "6162", "ASCII hex");
    assert_eq!(PayloadRules::encode("ab", "Convert to JavaScript constructed string"), "String.fromCharCode(97,98)", "JavaScript");
    assert_eq!(PayloadRules::encode("ab", "Convert to Microsoft SQL Server constructed string"), "CHAR(97)+CHAR(98)", "SQL Server");
    assert_eq!(PayloadRules::encode("ab", "Convert to Oracle constructed string"), "CHR(97)||CHR(98)", "Oracle");
    assert_eq!(PayloadRules::encode("ab", "Convert to MySQL constructed string"), "CHAR(97,98)", "MySQL");
    assert_eq!(PayloadRules::decode("a%20b%26", "URL-decode"), "a b&", "URL-decode");
    assert_eq!(PayloadRules::decode("&lt;a&#x62;&#99;&amp;", "HTML-decode"), "<abc&", "HTML-decode");
    assert_eq!(PayloadRules::decode("aGVsbG8=", "Base64-decode"), "hello", "Base64-decode");
    assert_eq!(PayloadRules::decode("6162", "Decode as ASCII hex"), "ab", "hex decode");
    assert_eq!(PayloadRules::decode("xyz", "Decode as ASCII hex"), "xyz", "not hex is left alone");
    for e in PayloadRules::ENCODINGS {
        assert!(PayloadRules::encode("a<", e) != "a<" || (e.contains("key characters") && !e.starts_with("HTML")), "{e} changes the payload");
    }
}

#[test]
fn the_raw_payload_and_the_base_value_are_put_in() {
    let mut up = Rule::new(RuleKind::Case);
    up.a = "To upper case".into();
    let mut append = Rule::new(RuleKind::Raw);
    append.a = "Append preprocessed payload".into();
    let mut prepend = Rule::new(RuleKind::Raw);
    prepend.a = "Prepend preprocessed payload".into();
    let s = PayloadProcessor::apply(&up, "abc", "abc", "").unwrap();
    assert_eq!(PayloadProcessor::apply(&append, &s, "abc", ""), Some("ABCabc".into()), "appended as it was before the rules");
    assert_eq!(PayloadProcessor::apply(&prepend, &s, "abc", ""), Some("abcABC".into()), "prepended");

    let mut base = Rule::new(RuleKind::Base);
    base.a = "{base}".into();
    assert_eq!(PayloadProcessor::apply(&base, "x{base}y{base}", "", "42"), Some("x42y42".into()), "base value");
}

#[test]
fn the_rule_window_has_a_box_for_every_type_that_needs_one() {
    for k in RuleKind::VALUES {
        assert!(!k.label().trim().is_empty(), "labelled");
    }
    assert_eq!(RuleKind::VALUES.len(), 12, "the reference's types this build keeps");
    assert_eq!(RuleKind::VALUES[0].label(), "Add prefix", "first in its order");
}

#[test]
fn a_saved_rule_of_a_kind_this_build_lacks_is_skipped() {
    let mut m = BTreeMap::new();
    for (k, v) in [("rule", "2"), ("rule/0/kind", "Invoke extension"), ("rule/0/a", "pre-"), ("rule/1/kind", "Add suffix"), ("rule/1/a", "!")] {
        m.insert(k.to_string(), v.to_string());
    }
    let mut set = PayloadSet::new();
    payload_set_config(&mut set, &mut Config::In(&m), "");
    let kinds: Vec<RuleKind> = set.processor.rules.iter().map(|r| r.kind).collect();
    assert_eq!(kinds, [RuleKind::Suffix], "dropped, not loaded as an Add prefix rule");
    assert_eq!(set.processor.rules[0].a, "!", "the rule after it keeps its own settings");
}

#[test]
fn case_transforms_behave_as_named() {
    assert_eq!(PayloadProcessor::apply_case("AbC", 1), "abc", "to lower");
    assert_eq!(PayloadProcessor::apply_case("AbC", 2), "ABC", "to upper");
    assert_eq!(PayloadProcessor::apply_case("hello world", 4), "Hello World", "proper case");
}
