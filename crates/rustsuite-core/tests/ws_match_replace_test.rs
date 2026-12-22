//! A rule aimed at one side must never touch traffic going the other way.

use rustsuite_core::proxy::MatchReplaceRule;

#[test]
fn a_rule_for_both_directions_rewrites_either_way() {
    let rules = [MatchReplaceRule::new(true, MatchReplaceRule::WS_BOTH, "role=user", "role=admin", "")];
    assert_eq!(MatchReplaceRule::apply_all_ws(&rules, "{role=user}", true), "{role=admin}", "to server");
    assert_eq!(MatchReplaceRule::apply_all_ws(&rules, "{role=user}", false), "{role=admin}", "to client");
}

#[test]
fn a_directional_rule_leaves_the_other_direction_alone() {
    let rules = [MatchReplaceRule::new(true, MatchReplaceRule::WS_TO_SERVER, "ping", "pong", "")];
    assert_eq!(MatchReplaceRule::apply_all_ws(&rules, "ping", true), "pong", "to server rewritten");
    assert_eq!(MatchReplaceRule::apply_all_ws(&rules, "ping", false), "ping", "to client untouched");
}

#[test]
fn disabled_and_blank_rules_are_skipped() {
    let rules = [MatchReplaceRule::new(false, MatchReplaceRule::WS_BOTH, "a", "b", ""), MatchReplaceRule::new(true, MatchReplaceRule::WS_BOTH, "", "b", "")];
    assert_eq!(MatchReplaceRule::apply_all_ws(&rules, "a", true), "a", "unchanged");
}

#[test]
fn rules_apply_in_order_and_a_bad_regex_falls_back_to_a_literal_match() {
    let rules = [
        MatchReplaceRule::new(true, MatchReplaceRule::WS_BOTH, "one", "two", ""),
        MatchReplaceRule::new(true, MatchReplaceRule::WS_BOTH, "two", "three", ""),
        MatchReplaceRule::new(true, MatchReplaceRule::WS_BOTH, "(", "[", ""),
    ];
    assert_eq!(MatchReplaceRule::apply_all_ws(&rules, "one(", true), "three[", "chained");
}
