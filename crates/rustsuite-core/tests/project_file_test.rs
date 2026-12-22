//! The single-file project: a bound session records every exchange to the one file as it arrives, the
//! file reopens with the whole session, and a crash in the middle of a write costs at most the last
//! record. Files of the older zip format are refused and left as they are.

use rustsuite_core::core::{
    Bytes, HttpMessage, HttpService, InvalidClass, LogEntry, ProjectObjectFilter, ProjectStore, Scope, ScopeRule, Settings, SuiteContext, ToolModule, WebSocketMessage,
    WsDirection, WsOp,
};
use rustsuite_core::proxy::HistoryContextMenu;
use rustsuite_core::ui::{SaveOptions, StateIO};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

fn svc() -> HttpService {
    HttpService::new("example.com", 443, true)
}

fn entry(path: &str, body_len: usize) -> Arc<LogEntry> {
    let e = LogEntry::new("proxy", svc(), HttpMessage::new(Bytes::bytes(&format!("GET {path} HTTP/1.1\r\nHost: example.com\r\n\r\n"))));
    e.set_response(HttpMessage::new(Bytes::bytes(&format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n{}", "x".repeat(body_len)))));
    Arc::new(e)
}

/// A project file name of the test's own, not created, and removed when the case is done with it.
struct Tmp(PathBuf);

impl Tmp {
    fn new() -> Tmp {
        static N: AtomicUsize = AtomicUsize::new(0);
        let n = N.fetch_add(1, Ordering::SeqCst);
        Tmp(std::env::temp_dir().join(format!("rustsuite-projfile-{}-{n}.rsuite", std::process::id())))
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

fn bind(ctx: &SuiteContext, f: &Tmp) {
    StateIO::bind_new(ctx, &f.0, &SaveOptions::from_settings(ctx)).unwrap();
}

/// A Java serialization of an object of `class`, less the stream header.
fn java_object(class: &str) -> Vec<u8> {
    let mut b = vec![0x73, 0x72];
    b.extend_from_slice(&(class.len() as u16).to_be_bytes());
    b.extend_from_slice(class.as_bytes());
    b.extend_from_slice(&[0; 8]); // serialVersionUID
    b.extend_from_slice(&[0x02, 0x00, 0x00, 0x78, 0x70]); // serializable, no fields, end, no superclass
    b
}

/// A record as the older builds wrote it: Java serialization of an object of `class`.
fn serialize(class: &str) -> Vec<u8> {
    let mut b = vec![0xAC, 0xED, 0x00, 0x05];
    b.extend(java_object(class));
    b
}

/// A zip archive of one stored entry.
fn zip_one(name: &str, data: &[u8]) -> Vec<u8> {
    let crc = crc32fast::hash(data);
    let (n, len) = (name.len() as u32, data.len() as u32);
    let mut z = Vec::new();
    let mut put = |fields: &[(u32, usize)], tail: &[u8]| {
        for &(v, width) in fields {
            z.extend_from_slice(&v.to_le_bytes()[..width]);
        }
        z.extend_from_slice(tail);
    };
    // Local header, the data, the central directory record, its end.
    let head = [(0x0403_4b50, 4), (20, 2), (0, 2), (0, 2), (0, 2), (0, 2), (crc, 4), (len, 4), (len, 4), (n, 2), (0, 2)];
    put(&head, &[name.as_bytes(), data].concat());
    let at = 30 + n + len;
    let central = [(0x0201_4b50, 4), (20, 2), (20, 2), (0, 2), (0, 2), (0, 2), (0, 2), (crc, 4), (len, 4), (len, 4), (n, 2), (0, 2), (0, 2), (0, 2), (0, 2), (0, 4), (0, 4)];
    put(&central, name.as_bytes());
    put(&[(0x0605_4b50, 4), (0, 2), (0, 2), (1, 2), (1, 2), (46 + n, 4), (at, 4), (0, 2)], &[]);
    z
}

/// A project in the zip format from before version 7: one entry, "rustsuite", holding a Java
/// serialization stream that starts with the format version, 6.
fn write_v6(f: &Path, objects: &[Vec<u8>]) {
    let mut stream = vec![0xAC, 0xED, 0x00, 0x05, 0x77, 0x04, 0, 0, 0, 6];
    for o in objects {
        stream.extend_from_slice(o);
    }
    std::fs::write(f, zip_one("rustsuite", &stream)).unwrap();
}

fn assert_rejected<T>(r: io::Result<T>, message: &str) -> InvalidClass {
    match r {
        Err(e) => InvalidClass::of(&e).cloned().unwrap_or_else(|| panic!("{message}: not refused but {e}")),
        Ok(_) => panic!("{message}: opened"),
    }
}

/// A tool whose saved state is whatever it was last given.
struct Tool {
    name: &'static str,
    state: Mutex<Option<Value>>,
}

impl ToolModule for Tool {
    fn name(&self) -> String {
        self.name.to_string()
    }
    fn save_state(&self) -> Option<Value> {
        self.state.lock().unwrap().clone()
    }
    fn restore_state(&self, state: Value) {
        *self.state.lock().unwrap() = Some(state);
    }
    fn has_contents(&self) -> bool {
        self.state.lock().unwrap().is_some()
    }
    fn clear_state(&self) {
        *self.state.lock().unwrap() = None;
    }
}

fn register_tools(ctx: &SuiteContext) -> HashMap<&'static str, Arc<Tool>> {
    let mut by_name = HashMap::new();
    for name in ["target", "intruder", "repeater"] {
        let t = Arc::new(Tool { name, state: Mutex::new(None) });
        ctx.register_tool(Arc::clone(&t) as Arc<dyn ToolModule>);
        by_name.insert(name, t);
    }
    by_name
}

fn assert_session_state_preserved(restored: &SuiteContext, tools: &HashMap<&'static str, Arc<Tool>>, expected_excludes: usize, prefix: &str) {
    assert_eq!(restored.scope().include().len(), 1, "{prefix} scope include preserved");
    assert_eq!(restored.scope().exclude().len(), expected_excludes, "{prefix} scope exclude preserved");
    assert_eq!(restored.settings().get("filter.test.key", ""), "ok", "{prefix} settings preserved");
    assert!(tools["target"].save_state().is_some(), "{prefix} target state restored");
    let marked = tools["intruder"].save_state().and_then(|s| s.as_str().map(str::to_string)).unwrap_or_default();
    assert_eq!(marked.replace("\r\n", "\n"), "GET /?x=\u{a7}1\u{a7} HTTP/1.1\nHost: example.com\n\n", "{prefix} intruder state restored");
    assert!(tools["repeater"].save_state().is_some(), "{prefix} repeater tab state restored");
}

/// A tool that runs `act` when its state is saved: after the history was copied into a new
/// file and before the session moves over to it.
struct Midway<F>(F);

impl<F: Fn() + Send + Sync> ToolModule for Midway<F> {
    fn name(&self) -> String {
        "midway".into()
    }
    fn save_state(&self) -> Option<Value> {
        (self.0)();
        None
    }
}

fn replaced(f: &Tmp) -> PathBuf {
    let mut name = f.0.as_os_str().to_owned();
    name.push(".replaced");
    PathBuf::from(name)
}

fn paths(ctx: &SuiteContext) -> Vec<String> {
    ctx.store().all().iter().map(|e| e.path_and_query()).collect()
}

/// Wait for the frame offloader to spill every payload.
fn await_ws_offload(ctx: &SuiteContext) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while ctx.ws_store().resident_bytes() > 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_bound_session_records_to_the_file_and_reopens_with_everything() {
    let _turn = serial();
    let ctx = SuiteContext::new();
    let f = Tmp::new();
    bind(&ctx, &f);
    let (a, b, c) = (entry("/a", 1000), entry("/b/c?q=1", 2000), entry("/d.js", 500));
    let body_a = a.response().unwrap().raw().to_vec();
    let body_b = b.request().unwrap().raw().to_vec();
    ctx.store().add(&a);
    ctx.store().add(&b);
    ctx.store().add(&c);
    ctx.alert("note", "state change");
    StateIO::save(&ctx, &f.0).unwrap();
    ctx.store().close_store(); // drains the index records and fsyncs

    let back = SuiteContext::new();
    let n = StateIO::restore(&back, &f.0).unwrap();
    assert_eq!(n, 3, "all three entries reopen");
    let all = back.store().all();
    assert_eq!(all[0].path_and_query(), "/a", "order and metadata preserved");
    assert_eq!(all[1].path_and_query(), "/b/c?q=1", "second entry preserved");
    assert_eq!(all[2].file_extension(), "js", "extension from the reopened index");
    assert_eq!(all[0].response().unwrap().raw(), body_a.as_slice(), "response bytes reopen exactly");
    assert_eq!(all[1].request().unwrap().raw(), body_b.as_slice(), "request bytes reopen exactly");
}

#[test]
fn a_site_map_deletion_survives_a_reopen() {
    let _turn = serial();
    let ctx = SuiteContext::new();
    let f = Tmp::new();
    bind(&ctx, &f);
    let (a, b, c) = (entry("/same", 300), entry("/changed", 300), entry("/gone", 300));
    ctx.store().add(&a);
    ctx.store().add(&b);
    ctx.store().add(&c);
    c.set_off_site_map(true);
    ctx.store().updated(&c);
    StateIO::save(&ctx, &f.0).unwrap();
    ctx.store().close_store();

    let back = SuiteContext::new();
    assert_eq!(StateIO::restore(&back, &f.0).unwrap(), 3, "every item reopens");
    let all = back.store().all();
    assert!(all[0].response().unwrap().raw().len() > 300, "with their bodies, from the file");
    let gone = all.iter().find(|e| e.path_and_query() == "/gone");
    assert!(gone.is_some_and(|e| e.off_site_map()), "an item deleted from the site map is still marked so");
}

#[test]
fn notes_and_a_highlight_from_the_history_menu_survive_a_reopen() {
    let _turn = serial();
    let ctx = SuiteContext::new();
    let f = Tmp::new();
    bind(&ctx, &f);
    let e = entry("/marked", 300);
    ctx.store().add(&e);
    let saved = ctx.change_stamp();
    HistoryContextMenu::set_notes(&ctx, &e, "look here");
    assert_ne!(ctx.change_stamp(), saved, "autosave has something to write");
    HistoryContextMenu::highlight(&ctx, std::slice::from_ref(&e), "red");
    StateIO::save(&ctx, &f.0).unwrap();
    ctx.store().close_store();

    let back = SuiteContext::new();
    StateIO::restore(&back, &f.0).unwrap();
    let e = &back.store().all()[0];
    assert_eq!((e.notes().as_str(), e.highlight().as_str()), ("look here", "red"));
}

#[test]
fn an_update_and_a_remove_survive_a_reopen() {
    let _turn = serial();
    let ctx = SuiteContext::new();
    let f = Tmp::new();
    bind(&ctx, &f);
    let (a, b, c) = (entry("/keep", 400), entry("/edit", 400), entry("/drop", 400));
    ctx.store().add(&a);
    ctx.store().add(&b);
    ctx.store().add(&c);
    b.set_notes("look here");
    ctx.store().updated(&b);
    ctx.store().remove(&c);
    ctx.store().close_store();

    let back = SuiteContext::new();
    StateIO::restore(&back, &f.0).unwrap();
    let all = back.store().all();
    assert_eq!(all.len(), 2, "the removed entry is gone");
    let mut saw_edit = false;
    for e in &all {
        assert_ne!(e.path_and_query(), "/drop", "the dropped entry does not come back");
        if e.path_and_query() == "/edit" {
            saw_edit = true;
            assert_eq!(e.notes(), "look here", "the edit is kept");
        }
    }
    assert!(saw_edit, "the edited entry is present");
}

#[test]
fn a_rewrite_that_fails_leaves_the_project_and_the_session_as_they_were() {
    let _turn = serial();
    let ctx = SuiteContext::new();
    let f = Tmp::new();
    bind(&ctx, &f);
    let a = entry("/a", 400);
    ctx.store().add(&a);
    let broken = Arc::new(AtomicUsize::new(1));
    let b = Arc::clone(&broken);
    ctx.register_tool(Arc::new(Midway(move || assert_eq!(b.load(Ordering::SeqCst), 0, "midway"))));
    let options = SaveOptions::default();
    let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| StateIO::bind_new(&ctx, &f.0, &options)));
    assert!(failed.is_err(), "the rewrite was cut short after the history was copied");
    assert!(!replaced(&f).exists(), "the project is back under its name");
    broken.store(0, Ordering::SeqCst);

    ctx.store().add(&entry("/b", 400));
    StateIO::save(&ctx, &f.0).unwrap();
    ctx.store().close_store();
    let back = SuiteContext::new();
    assert_eq!(StateIO::restore(&back, &f.0).unwrap(), 2, "recording went on in the same file");
    assert!(back.store().all()[0].response().is_some(), "its bodies are there");

    let other = Tmp::new();
    broken.store(1, Ordering::SeqCst);
    let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| StateIO::bind_new(&ctx, &other.0, &options)));
    assert!(failed.is_err() && !other.0.exists(), "no unfinished file is left under a new name");
}

#[test]
fn what_changes_while_a_project_is_rewritten_is_kept() {
    let _turn = serial();
    let ctx = SuiteContext::new();
    let f = Tmp::new();
    bind(&ctx, &f);
    let frame = |text: &str| {
        let payload = text.as_bytes().to_vec();
        Arc::new(WebSocketMessage::new(7, "example.com", WsDirection::S2C, WsOp::Text, payload, false))
    };
    let (kept, marked, removed, late) = (entry("/kept", 400), entry("/marked", 400), entry("/removed", 400), entry("/late", 400));
    for e in [&kept, &marked, &removed] {
        ctx.store().add(e);
    }
    ctx.ws_store().add(&frame("early"));
    let (c, m, r, l, w) = (Arc::downgrade(&ctx), marked.clone(), removed.clone(), late.clone(), frame("late"));
    let once = AtomicUsize::new(0);
    ctx.register_tool(Arc::new(Midway(move || {
        let Some(ctx) = c.upgrade().filter(|_| once.fetch_add(1, Ordering::SeqCst) == 0) else { return };
        ctx.store().add(&l);
        ctx.ws_store().add(&w);
        m.set_notes("look");
        ctx.store().updated(&m);
        ctx.store().remove(&r);
    })));
    bind(&ctx, &f);
    assert!(!replaced(&f).exists(), "the old file is deleted");
    assert_eq!(paths(&ctx), ["/kept", "/marked", "/late"], "the history in memory");
    for e in [&kept, &marked, &late] {
        assert!(e.request().is_some() && e.response().is_some(), "an entry held elsewhere still has its bodies");
    }
    ctx.close_stores(); // both drained before either closes the file they share

    let back = SuiteContext::new();
    StateIO::restore(&back, &f.0).unwrap();
    assert_eq!(paths(&back), ["/kept", "/marked", "/late"], "the history in the file");
    let all = back.store().all();
    assert_eq!(all[1].notes(), "look");
    assert!(all.iter().all(|e| e.response().is_some_and(|r| r.length() > 400)), "with every body");
    let frames: Vec<String> = back.ws_store().all().iter().map(|m| m.text()).collect();
    assert_eq!(frames, ["early", "late"]);
}

#[test]
fn recording_goes_on_while_a_project_is_rewritten() {
    let _turn = serial();
    let ctx = SuiteContext::new();
    let f = Tmp::new();
    bind(&ctx, &f);
    let recording = {
        let ctx = Arc::clone(&ctx);
        std::thread::spawn(move || {
            for i in 0..400 {
                ctx.store().add(&entry(&format!("/{i}"), 300));
                let payload = i.to_string().into_bytes();
                ctx.ws_store().add(&Arc::new(WebSocketMessage::new(1, "h", WsDirection::C2S, WsOp::Text, payload, false)));
            }
        })
    };
    while !recording.is_finished() {
        bind(&ctx, &f);
    }
    recording.join().unwrap();
    bind(&ctx, &f);
    ctx.close_stores();

    let back = SuiteContext::new();
    assert_eq!(StateIO::restore(&back, &f.0).unwrap(), 400, "every exchange, once");
    let bodies = |ctx: &SuiteContext| ctx.store().all().iter().filter(|e| e.response().is_some_and(|r| r.length() > 300)).count();
    assert_eq!(bodies(&back), 400, "with its body");
    let frames: Vec<String> = back.ws_store().all().iter().map(|m| m.text()).collect();
    assert_eq!(frames, (0..400).map(|i| i.to_string()).collect::<Vec<_>>(), "every frame, once and in order");
}

#[test]
fn a_rewrite_cut_short_by_a_crash_is_undone_when_the_project_opens() {
    let _turn = serial();
    let ctx = SuiteContext::new();
    let f = Tmp::new();
    bind(&ctx, &f);
    ctx.store().add(&entry("/a", 400));
    StateIO::save(&ctx, &f.0).unwrap();
    ctx.store().close_store();
    std::fs::rename(&f.0, replaced(&f)).unwrap();
    drop(ProjectStore::new(&f.0, 0).unwrap()); // the new file, with nothing in it yet

    let back = SuiteContext::new();
    assert_eq!(StateIO::restore(&back, &f.0).unwrap(), 1, "the replaced file is back");
    assert!(!replaced(&f).exists());
}

#[test]
fn websocket_frames_round_trip_through_a_save_and_reopen() {
    let _turn = serial();
    let ctx = SuiteContext::new();
    let f = Tmp::new();
    bind(&ctx, &f);
    let frame = |dir, text: &str, edited| {
        Arc::new(WebSocketMessage::new(7, "example.com", dir, WsOp::Text, text.as_bytes().to_vec(), edited).with_url(Some("https://example.com/chat".into())))
    };
    ctx.ws_store().add(&frame(WsDirection::S2C, "server frame one", false));
    ctx.ws_store().add(&frame(WsDirection::C2S, "client frame two", true));
    await_ws_offload(&ctx); // the payloads leave the heap
    StateIO::save(&ctx, &f.0).unwrap();
    ctx.ws_store().close_store(); // drains the frame records and fsyncs
    ctx.store().close_store();

    let back = SuiteContext::new();
    StateIO::restore(&back, &f.0).unwrap();
    assert_eq!(back.ws_store().size(), 2, "both frames reopen");
    let frames = back.ws_store().all();
    assert_eq!(frames[0].text(), "server frame one", "order and payload preserved");
    assert_eq!(frames[1].text(), "client frame two", "the second frame preserved");
    assert!(frames[0].offloaded(), "the payloads reopen on disk, not in the heap");
    assert!(frames[1].edited, "frame metadata preserved");
    assert_eq!(frames[0].connection_id, 7, "the connection id preserved");

    // A saved copy (the full rewrite path) carries the frames too, payloads included.
    let copy = Tmp::new();
    StateIO::save(&back, &copy.0).unwrap();
    let third = SuiteContext::new();
    StateIO::restore(&third, &copy.0).unwrap();
    assert_eq!(third.ws_store().size(), 2, "a saved copy carries the frames");
    assert_eq!(third.ws_store().all()[0].text(), "server frame one", "payloads whole in the copy");
    assert_eq!(third.ws_store().all()[0].url.as_deref(), Some("https://example.com/chat"));
}

#[test]
fn an_old_format_project_is_refused_with_a_clear_message_and_left_as_it_was() {
    let _turn = serial();
    let f = Tmp::new();
    write_v6(&f.0, &[java_object("java.util.ArrayList"), java_object("opensuite.core.Scope")]);
    let before = std::fs::read(&f.0).unwrap();
    assert!(!ProjectStore::looks_like_store(&f.0), "starts in the old zip format");

    let back = SuiteContext::new();
    let e = StateIO::restore(&back, &f.0).unwrap_err();
    assert_eq!(InvalidClass::of(&e).map(|r| r.reason.as_str()), Some(ProjectObjectFilter::JAVA_RECORD), "refused as the Java version's");
    assert_eq!(StateIO::error_text(&e), format!("An error occurred: {}", ProjectObjectFilter::JAVA_RECORD), "the box says why");
    assert_eq!(std::fs::read(&f.0).unwrap(), before, "the file is left as it was");
    assert!(back.store().disk_store().is_none() && back.store().all().is_empty(), "nothing was opened");
}

#[test]
fn a_torn_tail_from_a_crash_is_dropped_the_rest_of_the_project_opens() {
    let _turn = serial();
    let ctx = SuiteContext::new();
    let f = Tmp::new();
    bind(&ctx, &f);
    for i in 0..5 {
        ctx.store().add(&entry(&format!("/r/{i}"), 300));
    }
    ctx.store().close_store();
    let before = std::fs::metadata(&f.0).unwrap().len();
    // A crash leaves a half-written record at the end.
    std::fs::OpenOptions::new().write(true).open(&f.0).unwrap().set_len(before - 7).unwrap();

    let back = SuiteContext::new();
    let n = StateIO::restore(&back, &f.0).unwrap();
    assert!((4..=5).contains(&n), "the intact records open; at most the last is lost ({n})");
    for e in back.store().all() {
        assert!(e.response().is_some(), "every reopened entry still has its body");
    }
}

/// A project with a response body for each of `paths`, saved and closed.
fn saved(paths: &[&str]) -> Tmp {
    let (ctx, f) = (SuiteContext::new(), Tmp::new());
    bind(&ctx, &f);
    for p in paths {
        ctx.store().add(&entry(p, 300));
    }
    StateIO::save(&ctx, &f.0).unwrap();
    ctx.close_stores();
    f
}

fn saved_paths(f: &Tmp) -> Vec<String> {
    let ctx = SuiteContext::new();
    StateIO::restore(&ctx, &f.0).unwrap();
    let paths = paths(&ctx);
    ctx.close_stores();
    paths
}

fn alerted(ctx: &SuiteContext, text: &str) -> bool {
    ctx.alerts().iter().any(|a| a.message.contains(text))
}

/// Break every place in the file where `text` stands.
fn damage(f: &Path, text: &str) {
    let mut bytes = std::fs::read(f).unwrap();
    let at: Vec<usize> = (0..bytes.len() - text.len()).filter(|&i| bytes[i..].starts_with(text.as_bytes())).collect();
    assert!(!at.is_empty(), "{text} is in the file");
    for i in at {
        bytes[i] ^= 0xFF;
    }
    std::fs::write(f, bytes).unwrap();
}

#[test]
fn a_damaged_record_costs_one_item_and_the_user_is_told() {
    let _turn = serial();
    let f = saved(&["/a", "/b", "/c"]);
    damage(&f.0, "\"path\":\"/b\"");
    let before = std::fs::metadata(&f.0).unwrap().len();
    let back = SuiteContext::new();
    assert_eq!(StateIO::restore(&back, &f.0).unwrap(), 2, "the items before and after it");
    assert_eq!(paths(&back), ["/a", "/c"]);
    assert!(alerted(&back, "1 damaged record was skipped"), "{:?}", back.alerts());
    assert!(std::fs::metadata(&f.0).unwrap().len() >= before, "nothing is cut off");
}

/// Make `f` the same project as the first format ("OTR1", no key) holds it. Its first record, a
/// snapshot, gives way to a removal of no item, so every record after it stays where it was.
fn first_format(f: &Path) {
    let b = std::fs::read(f).unwrap();
    let len = |at: usize| i32::from_be_bytes(b[at..at + 4].try_into().unwrap()) as usize;
    let record = |payload: &[u8]| [&(payload.len() as i32).to_be_bytes()[..], &crc32fast::hash(payload).to_be_bytes(), payload].concat();
    let mut at = ProjectStore::HEADER as usize;
    at += 8 + len(at);
    let mut out = [&b"OTR1\0\0\0\x01"[..], &record(&[&[ProjectStore::TOMBSTONE][..], &i32::MIN.to_be_bytes(), &vec![0; at - 21]].concat())].concat();
    while at < b.len() {
        out.extend(record(&b[at + 8..at + 8 + len(at)]));
        at += 8 + len(at);
    }
    std::fs::write(f, out).unwrap();
}

#[test]
fn a_file_of_the_first_format_is_converted_and_the_file_as_it_was_kept_beside_it() {
    let _turn = serial();
    let f = saved(&["/a", "/b"]);
    first_format(&f.0);
    let old = std::fs::read(&f.0).unwrap();
    let ctx = SuiteContext::new();
    assert_eq!(StateIO::restore(&ctx, &f.0).unwrap(), 2);
    let told = StateIO::damage(&ctx.store().disk_store().unwrap());
    ctx.close_stores();
    let kept = PathBuf::from(format!("{}.otr1", f.0.display()));
    let was = std::fs::read(&kept);
    let _ = std::fs::remove_file(&kept);
    assert_eq!(was.unwrap(), old, "the file as it was");
    assert!(std::fs::read(&f.0).unwrap().starts_with(b"OTR2"));
    assert!(told.as_deref().is_some_and(|t| t.contains(&format!("{}.otr1", f.0.file_name().unwrap().to_string_lossy()))), "{told:?}");
    assert_eq!(saved_paths(&f), ["/a", "/b"]);
}

#[test]
fn a_conversion_cut_short_by_a_crash_is_undone_when_the_project_opens() {
    const NAME: &str = "a_conversion_cut_short_by_a_crash_is_undone_when_the_project_opens";
    if let Some(file) = std::env::var_os("RUSTSUITE_CONVERT_CRASH") {
        Settings::in_memory();
        let ctx = SuiteContext::new();
        // The process ends once the history is copied into the new file, before its snapshot.
        ctx.register_tool(Arc::new(Midway(|| {
            std::process::exit(9);
        })));
        let _ = StateIO::restore(&ctx, Path::new(&file));
        std::process::exit(1);
    }
    let _turn = serial();
    let (ctx, f) = (SuiteContext::new(), Tmp::new());
    register_tools(&ctx)["target"].restore_state(json!("the file's"));
    bind(&ctx, &f);
    ctx.store().add(&entry("/a", 300));
    StateIO::save(&ctx, &f.0).unwrap();
    ctx.close_stores();
    first_format(&f.0);
    let old = std::fs::read(&f.0).unwrap();
    let crash = std::process::Command::new(std::env::current_exe().unwrap()).args([NAME, "--exact", "--test-threads=1"]).env("RUSTSUITE_CONVERT_CRASH", &f.0).output().unwrap();
    assert_eq!(crash.status.code(), Some(9), "the crash came while the file was converted: {}", String::from_utf8_lossy(&crash.stdout));

    let back = SuiteContext::new();
    let tools = register_tools(&back);
    let opened = StateIO::restore(&back, &f.0);
    back.close_stores();
    let siblings = |suffix: &str| PathBuf::from(format!("{}{suffix}", f.0.display()));
    let kept = std::fs::read(siblings(".otr1"));
    for suffix in [".otr1", ".otr1-2", ".replaced"] {
        let _ = std::fs::remove_file(siblings(suffix));
    }
    assert_eq!(opened.unwrap(), 1);
    assert_eq!(tools["target"].save_state(), Some(json!("the file's")), "the scope, settings and tabs of the file as it was");
    assert_eq!(kept.unwrap(), old);
}

#[test]
fn an_import_that_stops_at_damage_says_how_much_was_left_out() {
    let _turn = serial();
    for first in [false, true] {
        let f = saved(&["/a", "/b", "/c"]);
        if first {
            first_format(&f.0);
        }
        let mut bytes = std::fs::read(&f.0).unwrap();
        let request = bytes.windows(6).position(|w| w == b"GET /b").unwrap() - 9;
        let next = |&at: &usize| Some(at + 8 + i32::from_be_bytes(bytes[at..at + 4].try_into().unwrap()) as usize).filter(|&n| n < bytes.len());
        let from_there_on = std::iter::successors(Some(request), next).count();
        bytes[request + 2] ^= 1; // its length now ends in a record further on
        std::fs::write(&f.0, &bytes).unwrap();
        let ctx = SuiteContext::new();
        let (items, _) = StateIO::import(&ctx, &f.0).unwrap();
        ctx.close_stores();
        let told: Vec<String> = ctx.alerts().iter().map(|a| a.message.clone()).collect();
        if first {
            // Without a key nothing past a damaged length is safe to read.
            assert_eq!(items, 1);
            let text = format!("could not be read past the damage: {from_there_on} records from there on were left out");
            assert!(told.iter().any(|t| t.contains(&text)), "{text}: {told:?}");
        } else {
            assert_eq!(items, 3);
            assert!(told.iter().any(|t| t.contains("1 damaged record was skipped")), "{told:?}");
        }
        assert!(told.iter().all(|t| !t.contains("cut off")), "an import leaves the file as it is: {told:?}");
        assert_eq!(std::fs::read(&f.0).unwrap(), bytes);
    }
}

#[test]
fn a_response_that_imitates_a_settings_record_is_not_taken_for_one() {
    let _turn = serial();
    let (ctx, f) = (SuiteContext::new(), Tmp::new());
    bind(&ctx, &f);
    // A whole settings record as a hostile server would write it, inside noise that does not compress.
    let state = b"null\n{\"upstream.overrideProject\":\"true\",\"upstream.proxies\":\"forged\"}\nnull\nnull\nnull\nnull\nnull\n";
    let mut forged = (1 + state.len() as i32).to_be_bytes().to_vec();
    forged.extend(crc32fast::hash(&[&[ProjectStore::SNAPSHOT][..], state].concat()).to_be_bytes());
    forged.push(ProjectStore::SNAPSHOT);
    forged.extend(state);
    let noise = |n: usize| (0..n).map(|_| rand::random::<u8>()).collect::<Vec<u8>>();
    let mut response = b"HTTP/1.1 200 OK\r\n\r\n".to_vec();
    response.extend(noise(12_000));
    response.extend(&forged);
    response.extend(noise(512 - forged.len()));
    let e = LogEntry::new("proxy", svc(), HttpMessage::new(Bytes::bytes("GET /hostile HTTP/1.1\r\nHost: example.com\r\n\r\n")));
    e.set_response(HttpMessage::new(response.clone()));
    ctx.store().add(&Arc::new(e));
    ctx.close_stores(); // as a crash leaves it: no snapshot after the response
    let good = std::fs::read(&f.0).unwrap();
    let find = |b: &[u8]| good.windows(b.len()).position(|w| w == b).unwrap();
    let (record, at) = (find(&response[..64]) - 9, find(&forged));
    assert_eq!(record + 9 + response.len() - 512, at);

    let mut damaged = Vec::new();
    let mut length = good.clone();
    length[record] ^= 1; // the length now runs past the end of the file
    damaged.push(length);
    damaged.push(good[..at + forged.len() + 100].to_vec()); // torn inside the response
    let mut onto = good.clone();
    onto[record + 2] -= 2; // the length now ends where the imitation starts
    damaged.push(onto);
    for (i, bad) in damaged.into_iter().enumerate() {
        std::fs::write(&f.0, bad).unwrap();
        let back = SuiteContext::new();
        StateIO::restore(&back, &f.0).unwrap();
        back.close_stores();
        for n in ["", "-2", "-3"] {
            let _ = std::fs::remove_file(format!("{}.damaged{n}", f.0.display()));
        }
        assert_ne!(back.settings().get("upstream.proxies", ""), "forged", "damage {i}");
    }
}

#[test]
fn opening_another_project_leaves_the_first_ones_file_to_it() {
    let _turn = serial();
    let (a, b) = (saved(&["/a"]), saved(&["/b1", "/b2"]));
    let ctx = SuiteContext::new();
    StateIO::restore(&ctx, &a.0).unwrap();
    ctx.set_project_file(Some(a.0.clone())); // as the startup window did
    let late = entry("/late", 300);
    ctx.store().add(&late);
    assert_eq!(StateIO::restore(&ctx, &b.0).unwrap(), 2);
    assert_eq!(ctx.project_file(), Some(b.0.clone()), "the session is the opened project's");
    late.set_notes("of the first project");
    ctx.store().updated(&late);
    ctx.store().add(&entry("/b3", 300));
    StateIO::save(&ctx, &ctx.project_file().unwrap()).unwrap();
    ctx.close_stores();
    assert_eq!(saved_paths(&a), ["/a", "/late"], "the first keeps its history");
    assert_eq!(saved_paths(&b), ["/b1", "/b2", "/b3"]);
}

#[test]
fn the_tools_start_afresh_with_another_project_and_a_failing_one_holds_up_nobody() {
    struct Failing;
    impl ToolModule for Failing {
        fn name(&self) -> String {
            "failing".into()
        }
        fn clear_state(&self) {
            panic!("cannot");
        }
    }
    let _turn = serial();
    let with_state = Tmp::new();
    {
        let ctx = SuiteContext::new();
        register_tools(&ctx)["repeater"].restore_state(json!("saved"));
        StateIO::save(&ctx, &with_state.0).unwrap();
    }
    let without = saved(&["/b"]);
    let ctx = SuiteContext::new();
    ctx.register_tool(Arc::new(Failing));
    let tools = register_tools(&ctx);
    tools["repeater"].restore_state(json!("of the first"));
    tools["target"].restore_state(json!("of the first"));
    assert!(ctx.has_contents(), "there is something to lose, though the history is empty");
    StateIO::restore(&ctx, &with_state.0).unwrap();
    assert_eq!(tools["repeater"].save_state(), Some(json!("saved")), "cleared before the new state is applied");
    assert_eq!(tools["target"].save_state(), None);
    StateIO::restore(&ctx, &without.0).unwrap();
    assert_eq!(tools["repeater"].save_state(), None, "nothing of the project before it");
    ctx.close_stores();
}

#[test]
fn a_copy_leaves_out_the_work_of_a_tool_not_chosen() {
    let _turn = serial();
    let ctx = SuiteContext::new();
    let tools = register_tools(&ctx);
    for t in ["repeater", "target"] {
        tools[t].restore_state(json!(t));
    }
    let copy = Tmp::new();
    StateIO::save_with(&ctx, &copy.0, &SaveOptions { tools: Some(["target".to_string()].into()), ..SaveOptions::default() }).unwrap();
    let back = SuiteContext::new();
    let tools = register_tools(&back);
    StateIO::restore(&back, &copy.0).unwrap();
    assert_eq!((tools["target"].save_state(), tools["repeater"].save_state()), (Some(json!("target")), None));
    back.close_stores();
}

#[test]
fn an_imported_project_is_added_and_its_file_stays_as_it_is() {
    let _turn = serial();
    let (a, b) = (saved(&["/a"]), saved(&["/b1", "/b2"]));
    {
        let ctx = SuiteContext::new();
        StateIO::restore(&ctx, &b.0).unwrap();
        ctx.ws_store().add(&Arc::new(WebSocketMessage::new(7, "h", WsDirection::S2C, WsOp::Text, b"frame".to_vec(), false)));
        ctx.close_stores();
    }
    let theirs = std::fs::read(&b.0).unwrap();
    let ctx = SuiteContext::new();
    StateIO::restore(&ctx, &a.0).unwrap();
    assert_eq!(StateIO::import(&ctx, &b.0).unwrap(), (2, 1));
    assert!(StateIO::import(&ctx, &a.0).is_err(), "the open project is not added to itself");
    assert_eq!(ctx.project_file(), Some(a.0.clone()));
    ctx.store().add(&entry("/late", 300));
    StateIO::save(&ctx, &a.0).unwrap();
    ctx.close_stores();
    assert!(std::fs::read(&b.0).unwrap() == theirs, "the imported file is only read");

    let back = SuiteContext::new();
    StateIO::restore(&back, &a.0).unwrap();
    assert_eq!(paths(&back), ["/a", "/b1", "/b2", "/late"]);
    assert!(back.store().all().iter().all(|e| e.response().is_some_and(|r| r.length() > 300)), "with their bodies");
    assert_eq!(back.ws_store().all()[0].text(), "frame");
}

#[test]
fn a_project_open_elsewhere_is_refused() {
    let _turn = serial();
    let f = saved(&["/a"]);
    let first = SuiteContext::new();
    StateIO::restore(&first, &f.0).unwrap();
    let second = SuiteContext::new();
    let e = StateIO::restore(&second, &f.0).unwrap_err();
    assert!(StateIO::error_text(&e).contains("already open in another RustSuite window"), "{e}");
    let e = StateIO::save(&second, &f.0).unwrap_err();
    assert!(e.to_string().contains("already open"), "nor is it replaced: {e}");
    first.store().add(&entry("/b", 300));
    first.close_stores();
    assert_eq!(StateIO::restore(&second, &f.0).unwrap(), 2, "once it is closed it opens");
}

#[test]
fn frames_still_queued_reach_the_file_when_the_session_leaves_it() {
    let _turn = serial();
    let frames = |ctx: &SuiteContext| {
        for i in 0..2000 {
            ctx.ws_store().add(&Arc::new(WebSocketMessage::new(1, "h", WsDirection::C2S, WsOp::Text, vec![b'x'; 2000 + i], false)));
        }
    };
    let (f, other) = (saved(&["/a"]), saved(&["/b"]));
    let ctx = SuiteContext::new();
    StateIO::restore(&ctx, &f.0).unwrap();
    frames(&ctx);
    StateIO::restore(&ctx, &other.0).unwrap();
    frames(&ctx);
    ctx.close_stores();
    for file in [&f, &other] {
        let back = SuiteContext::new();
        StateIO::restore(&back, &file.0).unwrap();
        assert_eq!(back.ws_store().size(), 2000);
    }
}

#[test]
fn a_copy_keeps_the_site_map_deletions() {
    let _turn = serial();
    let (ctx, copy) = (SuiteContext::new(), Tmp::new());
    let e = entry("/gone", 300);
    ctx.store().add(&e);
    e.set_off_site_map(true);
    ctx.store().updated(&e);
    StateIO::save(&ctx, &copy.0).unwrap();
    let back = SuiteContext::new();
    StateIO::restore(&back, &copy.0).unwrap();
    assert!(back.store().all()[0].off_site_map());
}

#[test]
fn a_copy_with_messages_missing_does_not_replace_a_file() {
    let _turn = serial();
    let f = Tmp::new();
    {
        let ctx = SuiteContext::new();
        bind(&ctx, &f);
        for p in ["/a", "/b"] {
            ctx.store().add(&entry(p, 40));
        }
        ctx.close_stores();
    }
    damage(&f.0, "GET /b");
    let ctx = SuiteContext::new();
    assert_eq!(StateIO::restore(&ctx, &f.0).unwrap(), 2);

    let good = saved(&["/x"]);
    let e = StateIO::save(&ctx, &good.0).unwrap_err();
    assert!(e.to_string().contains("the messages of 1 item could not be read back"), "{e}");
    assert_eq!(saved_paths(&good), ["/x"], "the file there is kept");
    let size = std::fs::metadata(&f.0).unwrap().len();
    assert!(StateIO::bind_new(&ctx, &f.0, &SaveOptions::from_settings(&ctx)).is_err(), "nor is the project rewritten over itself");
    assert_eq!(std::fs::metadata(&f.0).unwrap().len(), size);

    let copy = Tmp::new();
    StateIO::save(&ctx, &copy.0).unwrap();
    assert!(alerted(&ctx, "the messages of 1 item could not be read back"), "a new file is written, and says so");
    assert_eq!(saved_paths(&copy), ["/a", "/b"]);
}

#[test]
fn a_rename_leaves_nothing_under_the_old_name() {
    let _turn = serial();
    let (old, new) = (saved(&["/a"]), Tmp::new());
    let ctx = SuiteContext::new();
    StateIO::restore(&ctx, &old.0).unwrap();
    ctx.set_project_file(Some(old.0.clone()));
    let (c, from, to) = (Arc::downgrade(&ctx), old.0.clone(), new.0.clone());
    let once = AtomicUsize::new(0);
    let (tx, rx) = std::sync::mpsc::channel();
    // An autosave starts and waits for the save under way; the rename comes before its turn.
    ctx.register_tool(Arc::new(Midway(move || {
        let Some(ctx) = c.upgrade().filter(|_| once.fetch_add(1, Ordering::SeqCst) == 0) else { return };
        ctx.touch();
        let tx = tx.clone();
        StateIO::autosave(&ctx, Some(Box::new(move |_| tx.send(()).unwrap())));
        std::thread::sleep(Duration::from_millis(200));
        StateIO::rename(&ctx, &from, &to).unwrap();
    })));
    StateIO::save(&ctx, &old.0).unwrap();
    let _ = rx.recv_timeout(Duration::from_secs(10));
    assert!(new.0.exists() && !old.0.exists(), "the old name stays free");
}

#[test]
fn a_file_that_cannot_be_read_is_not_called_damaged() {
    let _turn = serial();
    let (ctx, f) = (SuiteContext::new(), Tmp::new());
    assert_eq!(StateIO::restore(&ctx, &f.0).unwrap_err().kind(), io::ErrorKind::NotFound);
    assert!(!f.0.exists(), "and is not created");
    assert_ne!(StateIO::restore(&ctx, &std::env::temp_dir()).unwrap_err().kind(), io::ErrorKind::InvalidData, "a folder");
    std::fs::write(&f.0, "not a project").unwrap();
    let e = StateIO::restore(&ctx, &f.0).unwrap_err();
    assert!(e.to_string().contains("not in correct format"), "{e}");
}

#[test]
fn all_session_state_types_round_trip_through_the_object_input_filter() {
    let _turn = serial();
    let ctx = SuiteContext::new();
    ctx.scope().include_url(&svc(), Some("/api"), true);
    ctx.scope().exclude_mut().push(ScopeRule::new("https", "example\\.com", "443", "^/logout$"));
    ctx.settings().set("filter.test.key", "ok");

    ctx.store().add(&entry("/a", 100));
    ctx.ws_store().add(&Arc::new(WebSocketMessage::new(1, "example.com", WsDirection::C2S, WsOp::Text, b"hi".to_vec(), false)));

    let tools = register_tools(&ctx);
    tools["target"].restore_state(json!({"expanded": ["https://example.com/"]}));
    tools["repeater"].restore_state(json!([["1", "https://example.com", "GET / HTTP/1.1\r\n\r\n"]]));
    tools["intruder"].restore_state(json!("GET /?x=\u{a7}1\u{a7} HTTP/1.1\r\nHost: example.com\r\n\r\n"));

    let expected_excludes = ctx.scope().exclude().len();

    let v7 = Tmp::new();
    StateIO::save(&ctx, &v7.0).unwrap();
    let back = SuiteContext::new();
    let back_tools = register_tools(&back);
    let count = StateIO::restore(&back, &v7.0).unwrap();
    assert_eq!(count, 1, "v7 history entry reopened");
    assert_eq!(back.ws_store().size(), 1, "v7 websocket frame preserved");
    assert_session_state_preserved(&back, &back_tools, expected_excludes, "v7");

    let v6 = Tmp::new();
    write_v6(&v6.0, &["java.util.ArrayList", "opensuite.core.Scope", "java.util.LinkedHashMap"].map(java_object));
    let back_v6 = SuiteContext::new();
    let back_v6_tools = register_tools(&back_v6);
    let refused = assert_rejected(StateIO::restore(&back_v6, &v6.0), "v6 archive");
    assert_eq!(refused.reason, ProjectObjectFilter::JAVA_RECORD);
    assert!(back_v6.store().all().is_empty(), "v6: nothing restored");
    assert!(back_v6_tools.values().all(|t| t.save_state().is_none()), "v6: no tool state restored");
}

#[test]
fn project_deserialization_rejects_what_a_project_file_may_not_hold() {
    let _turn = serial();
    let bad_obj = serialize("java.util.Properties");

    let r = assert_rejected(StateIO::apply_session_state(&SuiteContext::new(), &bad_obj), "applySessionState rejects a record the Java build wrote");
    assert_eq!(r.reason, ProjectObjectFilter::JAVA_RECORD);
    // A value nested past what the parser takes is an error, not a crash.
    let deep = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
    assert!(StateIO::apply_session_state(&SuiteContext::new(), deep.as_bytes()).is_err());

    let bad_zip = Tmp::new();
    write_v6(&bad_zip.0, &[java_object("java.util.ArrayList"), java_object("java.util.Properties")]);
    assert_rejected(StateIO::restore_v6(&bad_zip.0), "restoreV6 rejects the Java build's format");

    let scratch = Tmp::new();
    let store = Arc::new(ProjectStore::new(&scratch.0, 1024 * 1024).unwrap());
    assert_rejected(LogEntry::from_index(&bad_obj, &store), "LogEntry.fromIndex rejects a Java record");
    let scope = serde_json::to_vec(&Scope::new()).unwrap();
    assert!(LogEntry::from_index(&scope, &store).is_err(), "LogEntry.fromIndex cannot read a Scope");
    assert_rejected(WebSocketMessage::from_index(&bad_obj, &store), "WebSocketMessage.fromIndex rejects a Java record");
    let entry_index = entry("/x", 1).index_bytes().unwrap();
    assert!(WebSocketMessage::from_index(&entry_index, &store).is_err(), "WebSocketMessage.fromIndex cannot read an entry");
    store.close().unwrap();

    let bad_v7 = Tmp::new();
    {
        let ps = ProjectStore::new(&bad_v7.0, 1024 * 1024).unwrap();
        ps.append(ProjectStore::ENTRY, &bad_obj).unwrap();
        ps.sync().unwrap();
        ps.close().unwrap();
    }
    // One refused history record is left out and reported; the good one beside it still opens.
    {
        let ps = ProjectStore::new(&bad_v7.0, 1024 * 1024).unwrap();
        ps.append(ProjectStore::ENTRY, &entry("/kept", 3).index_bytes().unwrap()).unwrap();
        ps.sync().unwrap();
        ps.close().unwrap();
    }
    let opened = SuiteContext::new();
    assert_eq!(StateIO::restore(&opened, &bad_v7.0).unwrap(), 1, "the good record opens beside a refused one");
    assert!(opened.alerts().iter().any(|a| a.message.contains("excluded")), "the refused record is reported");
    assert!(opened.alerts().iter().any(|a| a.message == "1 record in this project file contained data that is not allowed in project files and was excluded."), "in so many words");

    // A refused record in the settings block stops the whole file from opening.
    let bad_block = Tmp::new();
    {
        let ps = ProjectStore::new(&bad_block.0, 1024 * 1024).unwrap();
        ps.append(ProjectStore::SNAPSHOT, &bad_obj).unwrap();
        ps.sync().unwrap();
        ps.close().unwrap();
    }
    assert_rejected(StateIO::restore(&SuiteContext::new(), &bad_block.0), "a project whose settings block holds a refused record does not open");

    assert!(StateIO::is_project_name("a.rsuite") && StateIO::is_project_name("OLD.OTRAP") && !StateIO::is_project_name("a.txt"), "both extensions are project files");
    assert!(StateIO::default_project_file_name().ends_with(".rsuite"), "new projects take the new extension");
}
