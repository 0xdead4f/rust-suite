use rustsuite_core::core::{HttpClient, Settings, SuiteContext, ToolModule};
use rustsuite_core::ui::{SettingsDialog, StateIO};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex, MutexGuard};

/// The settings store and the file being opened are the process's: one case at a time.
fn serial() -> MutexGuard<'static, ()> {
    static SERIAL: Mutex<()> = Mutex::new(());
    SERIAL.lock().unwrap_or_else(|e| e.into_inner())
}

fn map(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

fn get<'a>(m: &'a [(String, String)], key: &str) -> Option<&'a str> {
    m.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

#[test]
fn an_untrusted_file_brings_only_what_describes_the_project() {
    let saved = map(&[
        ("project.bodyCapKb", "64"),
        ("proxy.logOutOfScope", "false"),
        ("temp.dir", "/somewhere/else"),
        ("browser.binary", "/tmp/not-a-browser"),
        ("hotkey.Send to Repeater", "Ctrl+Q"),
    ]);
    let kept = StateIO::harmless(Some(&saved));
    let keys: Vec<&str> = kept.iter().map(|(k, _)| k.as_str()).collect();
    assert!(kept.len() == 2 && get(&kept, "project.bodyCapKb").is_some() && get(&kept, "proxy.logOutOfScope").is_some(), "kept {keys:?}");
    assert!(StateIO::harmless(None).is_empty(), "nothing in, nothing out");
}

#[test]
fn a_file_is_trusted_when_saved_here_when_trust_is_the_default_or_when_the_owner_says_so() {
    let _turn = serial();
    Settings::in_memory();
    let ctx = SuiteContext::new();
    let s = ctx.settings();
    let before = s.get(StateIO::INSTALL_ID, "");
    struct Restore<'a>(&'a Settings, String);
    impl Drop for Restore<'_> {
        fn drop(&mut self) {
            self.0.remove(StateIO::ALWAYS_TRUST);
            if self.1.is_empty() {
                self.0.remove(StateIO::INSTALL_ID);
            } else {
                self.0.set(StateIO::INSTALL_ID, &self.1);
            }
            HttpClient::set_gate(None);
        }
    }
    let _restore = Restore(s, before);
    let foreign = map(&[(StateIO::INSTALL_ID, "someone-else")]);
    assert!(StateIO::trusted(&ctx, Some(&foreign)), "trusting is the default, as in the reference");
    s.set_bool(StateIO::ALWAYS_TRUST, false);
    assert!(!StateIO::trusted(&ctx, Some(&foreign)), "another installation's file");
    assert!(!StateIO::trusted(&ctx, Some(&[])), "a file with no mark at all");
    let ours = vec![(StateIO::INSTALL_ID.to_string(), StateIO::install_id(s))];
    assert!(StateIO::trusted(&ctx, Some(&ours)), "our own file");
}

#[test]
fn a_block_travels_with_the_project_only_while_its_override_switch_is_on() {
    let all = map(&[
        ("socks.host", "10.0.0.1"),
        ("socks.overrideProject", "true"),
        ("upstream.proxies", "a\tb"),
        ("auth.platform.rows", "row"),
        ("auth.overrideProject", "false"),
        ("tls.client.rows", "cert"),
        ("tls.min", "TLSv1.2"),
        ("project.name", "p"),
    ]);
    let kept = StateIO::project_settings(&all);
    assert_eq!(get(&kept, "socks.host"), Some("10.0.0.1"), "overridden block kept");
    assert!(get(&kept, "upstream.proxies").is_none(), "no switch: left out");
    assert!(get(&kept, "auth.platform.rows").is_none(), "switch off: left out");
    assert!(get(&kept, "tls.client.rows").is_none(), "client certificates left out");
    assert_eq!(get(&kept, "tls.min"), Some("TLSv1.2"), "the rest of TLS is not an overridable block");
    assert_eq!(get(&kept, "project.name"), Some("p"), "project settings kept");
}

#[test]
fn the_folders_of_this_machine_stay_out_of_the_project() {
    let all = map(&[
        ("temp.mode", "custom"),
        ("temp.dir", r"C:\Temp"),
        ("browser.dataFolder", "/home/u/.rustsuite/browser"),
        ("browser.logFolder", "/home/u/logs"),
        ("intruder.lists.dir", "/home/u/lists"),
        ("intruder.lists", "custom"),
        ("browser.log", "true"),
    ]);
    let kept = StateIO::project_settings(&all);
    assert_eq!(kept, map(&[("intruder.lists", "custom"), ("browser.log", "true")]), "the rest travels");
}

/// What a file says of the agent and its MCP server is neither taken over, trusted as it may be, nor written.
#[test]
fn no_file_brings_or_carries_away_the_settings_of_the_agent() {
    let _turn = serial();
    Settings::in_memory();
    let ctx = SuiteContext::new();
    let s = ctx.settings();
    let states = "null\nnull\nnull\n{}\nnull\n";
    let block = format!("null\n{}\n{states}", json!({"mcp.enabled": "true", "agent.permissions": "allow", "project.name": "p"}));
    StateIO::apply_session_state(&ctx, block.as_bytes()).unwrap();
    assert!(ctx.project_trusted(), "even from a trusted file");
    assert_eq!((s.get("mcp.enabled", ""), s.get("agent.permissions", ""), s.get("project.name", "")), (String::new(), String::new(), "p".into()));

    let f = std::env::temp_dir().join(format!("ot-agent-settings-{}.properties", std::process::id()));
    std::fs::write(&f, "mcp.enabled=true\nproject.name=q\n").unwrap();
    assert_eq!(SettingsDialog::load(&ctx, &f).unwrap(), "Loaded 1 setting(s). Reopen Settings to see them.");
    assert_eq!((s.get("mcp.enabled", ""), s.get("project.name", "")), (String::new(), "q".into()));

    s.set("mcp.enabled", "true");
    SettingsDialog::save(&ctx, &f, "user").unwrap();
    let saved = std::fs::read_to_string(&f).unwrap();
    assert!(saved.contains("project.name") && !saved.contains("mcp."), "{saved}");
    let snapshot = String::from_utf8(StateIO::session_state_bytes(&ctx).unwrap()).unwrap();
    assert!(snapshot.contains("project.name") && !snapshot.contains("mcp."), "{snapshot}");
    // One set here stays through the opening of a project.
    StateIO::apply_session_state(&ctx, block.replace("\"true\"", "\"false\"").as_bytes()).unwrap();
    assert_eq!(s.get("mcp.enabled", ""), "true");
    for k in ["mcp.enabled", "project.name"] {
        s.remove(k);
    }
    HttpClient::set_gate(None);
    let _ = std::fs::remove_file(f);
}

#[test]
fn an_untrusted_file_names_no_payload_file_to_read() {
    struct Intruder(Mutex<Option<Value>>);
    impl ToolModule for Intruder {
        fn name(&self) -> String {
            "intruder".into()
        }
        fn save_state(&self) -> Option<Value> {
            self.0.lock().unwrap().clone()
        }
        fn restore_state(&self, state: Value) {
            *self.0.lock().unwrap() = Some(state);
        }
    }
    let _turn = serial();
    Settings::in_memory();
    let ctx = SuiteContext::new();
    ctx.settings().set(StateIO::INSTALL_ID, "someone-else");
    let config = r#"{"attackType":"SNIPER","payloads/0/file":"/etc/passwd","payloads/0/list":"1","payloads/0/list/0":"a"}"#;
    let tool = Arc::new(Intruder(Mutex::new(Some(json!([["1", "https://a", "GET / HTTP/1.1", "false", config], ["2", "", "", "true"]])))));
    ctx.register_tool(tool.clone());
    let block = StateIO::session_state_bytes(&ctx).unwrap();

    StateIO::apply_session_state(&ctx, &block).unwrap();
    assert!(tool.save_state().unwrap().to_string().contains("/etc/passwd"), "a trusted one keeps it");
    ctx.settings().set(StateIO::INSTALL_ID, "this one");
    ctx.settings().set_bool(StateIO::ALWAYS_TRUST, false);
    StateIO::apply_session_state(&ctx, &block).unwrap();
    ctx.settings().remove(StateIO::ALWAYS_TRUST);
    ctx.settings().remove(StateIO::INSTALL_ID);
    HttpClient::set_gate(None);
    let kept = r#"{"attackType":"SNIPER","payloads/0/list":"1","payloads/0/list/0":"a"}"#;
    assert_eq!(tool.save_state(), Some(json!([["1", "https://a", "GET / HTTP/1.1", "false", kept], ["2", "", "", "true"]])));
}

/// Trusting a file once covers the open that follows, and only that one.
#[test]
fn trusting_a_file_once_covers_only_the_next_open_of_it() {
    let _turn = serial();
    Settings::in_memory();
    let ctx = SuiteContext::new();
    let s = ctx.settings();
    s.set_bool(StateIO::ALWAYS_TRUST, false);
    let foreign = map(&[(StateIO::INSTALL_ID, "someone-else")]);
    let dir = std::env::temp_dir().join(format!("ot-trust-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("p.rsuite");
    // The open records the name of a file it refuses, too.
    std::fs::write(&f, "not a project").unwrap();
    assert!(StateIO::restore(&ctx, &f).is_err(), "not a project file");
    StateIO::trust_once(Some(&f));
    assert!(StateIO::trusted(&ctx, Some(&foreign)), "the owner trusted it for this open");
    assert!(!StateIO::trusted(&ctx, Some(&foreign)), "and only for this one");
    s.remove(StateIO::ALWAYS_TRUST);
    HttpClient::set_gate(None);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_tools_hear_whether_the_project_is_trusted() {
    let _turn = serial();
    Settings::in_memory();
    let ctx = SuiteContext::new();
    let s = ctx.settings();
    let f = std::env::temp_dir().join(format!("ot-trust-flag-{}.rsuite", std::process::id()));
    s.set(StateIO::INSTALL_ID, "someone-else");
    StateIO::save(&ctx, &f).unwrap();
    ctx.store().close_store();
    s.set(StateIO::INSTALL_ID, "me");
    let opened = || {
        let back = SuiteContext::new();
        StateIO::restore(&back, &f).unwrap();
        back.store().close_store();
        s.set(StateIO::INSTALL_ID, "me");
        back.project_trusted()
    };
    assert!(opened(), "trusting is the default");
    s.set_bool(StateIO::ALWAYS_TRUST, false);
    assert!(!opened());
    StateIO::trust_once(Some(&f));
    assert!(opened(), "the owner trusted it for this open");
    s.remove(StateIO::ALWAYS_TRUST);
    s.remove(StateIO::INSTALL_ID);
    HttpClient::set_gate(None);
    let _ = std::fs::remove_file(f);
}

#[test]
fn a_project_is_trusted_by_its_maker_from_the_first_save() {
    let _turn = serial();
    Settings::in_memory().set_bool(StateIO::ALWAYS_TRUST, false);
    let dir = std::env::temp_dir().join(format!("ot-maker-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("p.rsuite");
    StateIO::save(&SuiteContext::new(), &f).unwrap();
    let back = SuiteContext::new();
    StateIO::restore(&back, &f).unwrap();
    assert!(back.alerts().is_empty(), "{:?}", back.alerts());
    back.settings().remove(StateIO::ALWAYS_TRUST);
    HttpClient::set_gate(None);
    let _ = std::fs::remove_dir_all(dir);
}
