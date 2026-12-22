//! The scope editor (ScopeEditor) and the resource pool chooser.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use rustsuite_core::core::{DelayMode, ResourcePool, ScopeRule};
use rustsuite_core::ui::{
    NewPoolForm, ScopeCell, add_url, commit_rule, create_pool, existing_pool, kept_or_typed, pool_cells, pool_intro, pool_value, prefix_dialog_ok, prefix_dialog_title, scope_cell,
    scope_cell_editable, seed_fields,
};

#[test]
fn prefix_table_cells_describe_the_rule() {
    let p = ScopeRule::prefix("Example.com/app", true).unwrap();
    assert_eq!(scope_cell(&p, false, 0), ScopeCell::Tick(true));
    assert_eq!(scope_cell(&p, false, 1), ScopeCell::Text("https://example.com/app".into()));
    assert_eq!(scope_cell(&p, false, 2), ScopeCell::Tick(true));
    assert!(scope_cell_editable(&p, false, 2));
    assert_eq!(scope_cell(&p, true, 2), ScopeCell::Text("https://example.com/app (and subdomains)".into()));
    assert_eq!(scope_cell(&p, true, 1), ScopeCell::Text(String::new()));
    let r = ScopeRule::new("https", "^\\Qexample.com\\E$", "^443$", "");
    assert_eq!(scope_cell(&r, true, 1), ScopeCell::Text("https".into()));
    assert_eq!(scope_cell(&r, true, 2), ScopeCell::Text("example.com".into()));
    assert_eq!(scope_cell(&r, true, 3), ScopeCell::Text("443".into()));
    assert_eq!(scope_cell(&r, false, 2), ScopeCell::Tick(false));
    assert!(!scope_cell_editable(&r, false, 2));
    assert!(!scope_cell_editable(&r, true, 2));
}

#[test]
fn prefix_dialog_titles_and_answers() {
    assert_eq!(prefix_dialog_title(true, false), "Add prefix for in-scope URLs");
    assert_eq!(prefix_dialog_title(false, true), "Edit prefix for out-of-scope URLs");
    assert!(prefix_dialog_ok(None, "  ", false).is_none());
    let added = prefix_dialog_ok(None, "example.com:443/a", true).unwrap();
    assert_eq!((added.prefix.as_deref(), added.subdomains, added.enabled), (Some("https://example.com/a"), true, true));
    let mut off = added.clone();
    off.enabled = false;
    let edited = prefix_dialog_ok(Some(&off), "http://example.com", false).unwrap();
    assert_eq!((edited.prefix.as_deref(), edited.subdomains, edited.enabled), (Some("http://example.com"), false, false));
}

#[test]
fn add_url_enables_a_prefix_already_listed() {
    let mut rules = vec![];
    assert!(add_url(&mut rules, "https://example.com/"));
    rules[0].enabled = false;
    assert!(add_url(&mut rules, "example.com"));
    assert_eq!(rules.len(), 1);
    assert!(rules[0].enabled);
    assert!(!add_url(&mut rules, "not a url at all"));
}

#[test]
fn commit_keeps_untouched_patterns_and_drops_the_prefix() {
    assert_eq!(kept_or_typed("example.com", "^\\Qexample.com\\E$", true), "^\\Qexample.com\\E$");
    assert_eq!(kept_or_typed("example.com", "^\\Qexample.com\\E$", false), "example.com");
    let stored = ScopeRule::new("any", "^\\Qexample.com\\E$", "", "^/app");
    let r = commit_rule(Some(&stored), "https", " example.com ", "", "/admin");
    assert_eq!((r.protocol.as_str(), r.host.as_str(), r.file.as_str()), ("https", "^\\Qexample.com\\E$", "/admin"));
    let mut prefix = ScopeRule::prefix("example.com", true).unwrap();
    prefix.enabled = false;
    let turned = commit_rule(Some(&prefix), "any", "h", "", "");
    assert_eq!((turned.prefix.clone(), turned.subdomains, turned.enabled), (None, false, false));
    let fresh = commit_rule(None, "http", "a", "80", "");
    assert!(fresh.enabled);
}

#[test]
fn seeding_from_a_prefix_writes_the_equivalent_regexes() {
    let p = ScopeRule::prefix("https://example.com:8443/app.v1", true).unwrap();
    let s = seed_fields(&p);
    assert_eq!(s.protocol.as_deref(), Some("https"));
    assert_eq!(s.host.as_deref(), Some("(^|\\.)\\Qexample.com\\E$"));
    assert_eq!(s.port.as_deref(), Some("^8443$"));
    assert_eq!(s.file.as_deref(), Some("^\\Q/app.v1\\E"));
    let plain = ScopeRule::prefix("example.com", false).unwrap();
    let s = seed_fields(&plain);
    assert_eq!((s.host.as_deref(), s.port.as_deref(), s.file.as_deref()), (Some("^\\Qexample.com\\E$"), Some(""), Some("")));
    let adv = ScopeRule::new("ftp", "^\\Qa.b\\E$", "", "x");
    let s = seed_fields(&adv);
    assert_eq!(s.protocol, None, "a protocol the chooser lacks leaves it alone");
    assert_eq!(s.host.as_deref(), Some("a.b"));
}

#[test]
fn a_pool_listener_that_has_gone_is_not_called_again() {
    let calls = Arc::new(AtomicUsize::new(0));
    let seen = calls.clone();
    ResourcePool::add_listener(Arc::new(move || {
        seen.fetch_add(1, Ordering::SeqCst);
        false
    }));
    ResourcePool::changed();
    ResourcePool::changed();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[test]
fn resource_pool_panel_values_cells_and_new_pools() {
    assert_eq!(pool_value(" 12 ", 10), 12);
    assert_eq!(pool_value("-5", 10), 0);
    assert_eq!(pool_value("lots", 10), 10);
    assert_eq!(
        pool_intro("attack"),
        "Specify the resource pool in which the attack will be run. Resource pools are used to manage the usage of system resources across multiple tasks."
    );
    let default = existing_pool(None);
    assert_eq!(default.name(), ResourcePool::DEFAULT_NAME);
    let cells = pool_cells(&default);
    assert_eq!(cells[0], ResourcePool::DEFAULT_NAME);
    assert_eq!(cells[1], "10");

    let form = NewPoolForm {
        name: "  Panel test pool  ".into(),
        limit_concurrent: false,
        concurrent: "0".into(),
        delay_on: true,
        delay_ms: "250".into(),
        delay_mode: DelayMode::Increment,
        increment_ms: "x".into(),
        throttle_on: true,
        throttle_429: false,
        throttle_503: true,
        throttle_other: false,
        other_codes: "504".into(),
    };
    assert_eq!(form.concurrency(), 50);
    let built = form.build();
    assert_eq!((built.name(), built.concurrent(), built.delay_ms(), built.increment_ms()), ("Panel test pool".to_string(), 1, 250, 0));
    assert_eq!(built.delay_mode(), DelayMode::Increment);
    assert_eq!(built.throttle_other(), "");
    assert_eq!(pool_cells(&built)[1], "Unlimited");
    let (made, row) = create_pool(&form);
    assert_eq!(row, ResourcePool::all().iter().position(|p| p.name() == made.name()));
    let (again, _) = create_pool(&form);
    assert_eq!(again.name(), format!("{} 2", made.name()));
    ResourcePool::remove(&made);
    ResourcePool::remove(&again);
    let limited = NewPoolForm { limit_concurrent: true, concurrent: "".into(), ..NewPoolForm::default() };
    assert_eq!(limited.concurrency(), 10);
}

#[test]
fn a_pool_listener_that_returns_false_is_dropped() {
    static TOLD: AtomicUsize = AtomicUsize::new(0);
    ResourcePool::add_listener(Arc::new(|| {
        TOLD.fetch_add(1, Ordering::Relaxed);
        false
    }));
    ResourcePool::changed();
    ResourcePool::changed();
    assert_eq!(TOLD.load(Ordering::Relaxed), 1);
}
