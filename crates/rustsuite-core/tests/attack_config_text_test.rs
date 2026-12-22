use rustsuite_core::intruder::{config_from, config_text};
use std::collections::BTreeMap;

#[test]
fn a_configuration_comes_back_as_it_went_awkward_characters_included() {
    let mut config = BTreeMap::new();
    config.insert("attackType".to_string(), "SNIPER".to_string());
    config.insert("payloads/list".to_string(), "one\ntwo\tthree".to_string());
    config.insert("settings/grep = match".to_string(), "a=b:c # not a comment".to_string());
    config.insert("settings/unicode".to_string(), "\u{A7} café".to_string());
    config.insert("pool/empty".to_string(), String::new());

    let back = config_from(Some(&config_text(&config)));
    assert_eq!(back.len(), config.len(), "every key");
    for (k, v) in &config {
        assert_eq!(back.get(k), Some(v), "{k}");
    }
}

#[test]
fn text_that_is_not_a_configuration_gives_nothing_to_apply() {
    assert!(config_from(None).is_empty(), "null");
    assert!(config_from(Some("")).is_empty(), "empty");
    assert!(config_from(Some("# only a comment\n")).is_empty(), "comment");
}
