use rustsuite_core::core::{NetworkConfig, Settings, SuiteContext};
use rustsuite_core::intruder::{Options, OptionsPanel, PAYLOAD_KEPT, stored_payload};
use std::sync::{Mutex, MutexGuard};

/// The settings of every context share one in-memory store in a test process.
static TURN: Mutex<()> = Mutex::new(());

fn turn() -> MutexGuard<'static, ()> {
    TURN.lock().unwrap_or_else(|e| e.into_inner())
}

#[test]
fn engine_options_carry_the_reference_defaults() {
    let o = OptionsPanel::new().engine_options();
    assert!(o.update_content_length, "update Content-Length on by default");
    assert!(o.set_connection_header, "set Connection header on by default");
    assert_eq!(o.retries, 3, "three retries by default");
    assert_eq!(o.retry_pause_ms, 2000, "2000 ms pause before retry");
    assert!(o.store_requests && o.store_responses, "store requests and responses");
    assert!(o.baseline_request, "a baseline request by default, as the reference ticks it");
    assert!(!o.dos_mode, "denial-of-service mode off");
    assert!(!o.auto_pause, "auto-pause off");
}

#[test]
fn long_payloads_are_shortened_and_the_attack_is_not_saved_unless_asked() {
    let o = OptionsPanel::new().engine_options();
    assert!(!o.store_full_payloads, "full payloads off by default, as the reference leaves it");
    assert!(!o.save_to_project, "not saved to the project by default");
}

#[test]
fn a_payload_is_cut_to_its_start_only_when_full_payloads_are_off_and_it_is_long() {
    let long_one = "x".repeat(PAYLOAD_KEPT + 50);
    assert_eq!(stored_payload(Some(&long_one), true), Some(long_one.clone()), "kept whole");
    let cut = stored_payload(Some(&long_one), false).unwrap();
    assert_eq!(cut.chars().count(), PAYLOAD_KEPT + 1, "start and a mark");
    assert!(cut.ends_with('\u{2026}'), "marked as cut");
    assert_eq!(stored_payload(Some("short"), false), Some("short".to_string()), "a short payload is untouched");
    assert_eq!(stored_payload(None, false), None, "no payload");
}

#[test]
fn the_default_grep_match_list_matches_the_reference_markers() {
    let p = OptionsPanel::new();
    let grep = p.grep_expressions();
    assert!(grep.iter().any(|e| e == "error") && grep.iter().any(|e| e == "exception"), "error and exception");
    assert!(grep.iter().any(|e| e == "SQL") && grep.iter().any(|e| e == "ORA-"), "SQL and Oracle markers");
    assert!(grep.iter().any(|e| e == "not found") && grep.iter().any(|e| e == "stack"), "not found and stack");
    assert!(grep.len() >= 15, "a full default list");
}

#[test]
fn redirections_connection_reuse_and_auto_pause_start_as_the_reference_has_them() {
    let p = OptionsPanel::new();
    let o = p.engine_options();
    assert_eq!(o.redirects, "never", "redirections are not followed");
    assert!(!p.follow_redirects(), "and the engine is told so");
    assert!(!o.cookies_in_redirects, "cookies in redirections off");
    assert_eq!(o.keep_alive, Some(true), "the attack overrides the project and reuses HTTP/1 connections");
    assert!(o.pause_expressions.is_empty(), "auto-pause has a list of its own, empty to begin with");
    assert!(!(o.pause_regex || o.pause_case_sensitive), "plain, case-insensitive matching");
}

#[test]
fn the_http2_preference_is_the_projects_unless_the_attack_overrides_it() {
    let _turn = turn();
    let _ = Settings::in_memory();
    let ctx = SuiteContext::new();
    let s = ctx.settings();
    let p = OptionsPanel::new();
    s.set_bool(NetworkConfig::HTTP2_DEFAULT, false);
    assert!(!p.prefers_http2(Some(s)), "follows the project when it says no");
    s.set_bool(NetworkConfig::HTTP2_DEFAULT, true);
    assert!(p.prefers_http2(Some(s)), "and when it says yes");
    assert!(p.prefers_http2(None), "HTTP/2 preferred where there is no project to ask");
    s.remove(NetworkConfig::HTTP2_DEFAULT);
}

#[test]
fn the_grep_match_list_flags_nothing_until_it_is_switched_on() {
    let p = OptionsPanel::new();
    assert_eq!(p.response_grep().column_count(), 0, "no result columns from a fresh pane");
}

#[test]
fn a_fresh_engine_options_has_safe_defaults() {
    let o = Options::default();
    assert_eq!(o.retries, 0, "no retries unless configured");
    assert!(o.update_content_length, "content length updated");
    assert!(!o.dos_mode, "results kept");
}
