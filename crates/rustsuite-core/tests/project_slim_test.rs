use rustsuite_core::core::{Bytes, HttpMessage, HttpService, LogEntry, Settings, SuiteContext};
use rustsuite_core::ui::{SaveOptions, StateIO};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

fn svc() -> HttpService {
    HttpService::new("example.com", 443, true)
}

fn other() -> HttpService {
    HttpService::new("other.example.net", 443, true)
}

fn req(path: &str) -> HttpMessage {
    HttpMessage::new(Bytes::bytes(&format!("GET {path} HTTP/1.1\r\nHost: example.com\r\n\r\n")))
}

fn resp(body_len: usize) -> HttpMessage {
    HttpMessage::new(Bytes::bytes(&format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {body_len}\r\n\r\n{}", "x".repeat(body_len))))
}

fn entry(tool: &str, svc: HttpService, path: &str, body_len: usize) -> Arc<LogEntry> {
    let e = LogEntry::new(tool, svc, req(path));
    e.set_response(resp(body_len));
    Arc::new(e)
}

/// A project file name of the test's own, removed when the case is done with it.
struct Tmp(PathBuf);

impl Tmp {
    fn new() -> Tmp {
        static N: AtomicUsize = AtomicUsize::new(0);
        let n = N.fetch_add(1, Ordering::SeqCst);
        let f = std::env::temp_dir().join(format!("rustsuite-slim-{}-{n}.rsuite", std::process::id()));
        std::fs::write(&f, b"").unwrap();
        Tmp(f)
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// History numbers, the open file and the settings are the process's: one case at a time.
fn serial() -> MutexGuard<'static, ()> {
    static SERIAL: Mutex<()> = Mutex::new(());
    let turn = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    Settings::in_memory();
    turn
}

/// Open the file in a new session.
fn reopen(f: &Tmp) -> Arc<SuiteContext> {
    let back = SuiteContext::new();
    StateIO::restore(&back, &f.0).unwrap();
    back
}

#[test]
fn a_body_cap_cuts_large_responses_and_marks_them() {
    let _turn = serial();
    let ctx = SuiteContext::new();
    ctx.store().add(&entry("proxy", svc(), "/big", 10_000));
    ctx.store().add(&entry("proxy", svc(), "/small", 100));
    let o = SaveOptions { body_cap_bytes: 1024, ..SaveOptions::default() };
    let f = Tmp::new();
    StateIO::save_with(&ctx, &f.0, &o).unwrap();
    let back = reopen(&f);
    let all = back.store().all();
    let (big, small) = (&all[0], &all[1]);
    assert!(big.body_truncated(), "large body cut");
    let br = big.response().unwrap();
    assert_eq!(br.body().len(), 1024, "cut at the cap");
    assert_eq!(big.response_len(), 10_000 + br.body_offset(), "full length remembered");
    assert!(big.body_note().is_some(), "the viewer is told");
    assert!(!small.body_truncated(), "small body untouched");
    assert_eq!(small.response().unwrap().body().len(), 100, "whole small body");
}

#[test]
fn a_saved_copy_can_keep_in_scope_items_only_and_some_tools() {
    let _turn = serial();
    let ctx = SuiteContext::new();
    ctx.scope().include_url(&svc(), Some("/"), true);
    ctx.store().add(&entry("proxy", svc(), "/in", 10));
    ctx.store().add(&entry("proxy", other(), "/out", 10));
    ctx.store().add(&entry("repeater", svc(), "/rep", 10));

    let o = SaveOptions { in_scope_only: true, tools: Some(HashSet::from(["proxy".to_string()])), ..SaveOptions::default() };
    let f = Tmp::new();
    StateIO::save_with(&ctx, &f.0, &o).unwrap();
    let back = reopen(&f);
    let all = back.store().all();
    assert_eq!(all.len(), 1, "only the in-scope proxy entry");
    assert_eq!(all[0].path_and_query(), "/in", "the right one");
}

/// A session's own project is written with what its settings ask for.
#[test]
fn the_sessions_own_project_is_written_as_its_settings_ask() {
    let _turn = serial();
    let ctx = SuiteContext::new();
    let o = SaveOptions::from_settings(&ctx);
    assert_eq!(o, SaveOptions::default(), "no cap, unless the settings say otherwise");
}
