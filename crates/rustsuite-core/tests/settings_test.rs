use rustsuite_core::core::{HttpService, Settings, SuiteContext};
use rustsuite_core::ui::Prefs;

#[test]
fn test_mode_keeps_settings_in_the_test_process() {
    let _ = Settings::in_memory();
    assert!(Settings::using_test_store(), "test store enabled");
    let key = "test.settings.isolation";
    let first = Settings::new();
    first.set(key, "value");
    let shared = Settings::new().get(key, "missing");
    first.remove(key);
    assert_eq!(shared, "value", "shared by settings instances");
}

/// `RUSTSUITE_SETTINGS` is the process's: one case at a time.
static FILE: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn a_long_value_reaches_the_settings_file() {
    let _turn = FILE.lock().unwrap_or_else(|e| e.into_inner());
    let file = std::env::temp_dir().join(format!("rustsuite-settings-test-{}.json", std::process::id()));
    // SAFETY: everything here reads the environment through std, which locks it.
    unsafe { std::env::set_var("RUSTSUITE_SETTINGS", &file) };
    let rules = "rule\n".repeat(5000);
    Prefs::put("proxy.rules", Some(&rules));
    let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    let _ = std::fs::remove_file(&file);
    assert_eq!(saved["proxy.rules"], rules);
}

#[test]
fn a_change_the_file_did_not_take_is_written_with_the_next() {
    let _turn = FILE.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("rustsuite-settings-unsaved-{}", std::process::id()));
    let file = dir.join("settings.json");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&file).unwrap(); // a folder in its place: the write fails
    // SAFETY: as above.
    unsafe { std::env::set_var("RUSTSUITE_SETTINGS", &file) };
    Prefs::put("unsaved.first", Some("1"));
    assert_eq!(Prefs::get("unsaved.first").as_deref(), Some("1"), "kept in memory");
    std::fs::remove_dir(&file).unwrap();
    std::fs::write(&file, r#"{"unsaved.other": "2"}"#).unwrap(); // another process's change
    Prefs::put("unsaved.second", Some("3"));
    let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!([&saved["unsaved.first"], &saved["unsaved.other"], &saved["unsaved.second"]], ["1", "2", "3"]);
}

#[test]
fn options_overridden_for_a_project_leave_the_users_own_alone() {
    let _ = Settings::in_memory();
    let (rules, switch) = ("upstream.proxies", "upstream.overrideProject");
    let rule = |host: &str| format!("true\tHTTP\t{host}\t8080\t\t\t*\n");
    let ctx = SuiteContext::new();
    let used = || ctx.upstream_proxies().proxy_for(&HttpService::new("x", 80, false)).map(|p| p.host);
    let (s, stored) = (ctx.settings(), || Settings::new().get(rules, ""));
    s.set(rules, &rule("mine"));
    s.set_bool(switch, true);
    assert_eq!(s.get(rules, ""), rule("mine"), "the project starts from them");
    s.set(rules, &rule("client"));
    assert_eq!(used().as_deref(), Some("client"));
    s.remove(rules);
    assert_eq!(s.get(rules, "none"), "none", "a rule removed in the project is not there");
    assert_eq!(stored(), rule("mine"));
    assert!(!Settings::new().get_bool(switch, false), "another project is not overridden");
    s.set_bool(switch, false);
    assert_eq!(s.get(rules, ""), rule("mine"));
    assert_eq!(used().as_deref(), Some("mine"));

    let project = |pairs: &[(&str, &str)]| pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<Vec<_>>();
    s.restore(&project(&[(rules, &rule("client")), (switch, "true")]));
    assert_eq!((used().as_deref(), stored()), (Some("client"), rule("mine")), "the project's, whatever comes first in its file");
    s.restore(&project(&[(switch, "true")]));
    assert_eq!(used(), None, "a project that overrides them with nothing");
    s.restore(&project(&[]));
    assert_eq!(used().as_deref(), Some("mine"), "and one that does not");
    s.remove(rules);
}
