//! Settings > Project > Scope, "Drop all out-of-scope requests".

use rustsuite_core::core::{Bytes, HttpClient, HttpClientOptions, HttpMessage, HttpService, ScopeRule, Settings, SuiteContext};
use rustsuite_core::proxy::{ProxyServer, TlsPassThrough};
use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

/// The in-memory settings are shared by the whole process, so the cases take turns.
static TURN: Mutex<()> = Mutex::new(());

fn turn() -> MutexGuard<'static, ()> {
    TURN.lock().unwrap_or_else(|e| e.into_inner())
}

/// The settings and the client's gate go even when an assertion fails.
struct Removing(Arc<Settings>, &'static [&'static str]);

impl Drop for Removing {
    fn drop(&mut self) {
        for k in self.1 {
            self.0.remove(k);
        }
        HttpClient::set_gate(None);
    }
}

fn context() -> Arc<SuiteContext> {
    let _ = Settings::in_memory();
    SuiteContext::new()
}

fn get(path: &str) -> HttpMessage {
    HttpMessage::new(Bytes::bytes(&format!("GET {path} HTTP/1.1\r\nHost: x\r\n\r\n")))
}

#[test]
fn nothing_is_sent_outside_the_scope_once_the_option_is_on() {
    let _turn = turn();
    let ctx = context();
    let s = Arc::clone(ctx.settings());
    // A port nothing listens on: a request that is let through fails to connect instead.
    let (inside, out) = (HttpService::new("127.0.0.1", 9, false), HttpService::new("127.0.0.2", 9, false));
    let _finally = Removing(Arc::clone(&s), &[SuiteContext::DROP_OUT_OF_SCOPE]);
    ctx.scope().include_mut().push(ScopeRule::prefix("http://127.0.0.1:9/app", false).unwrap());
    assert!(ctx.drop_reason(&out, Some(&get("/"))).is_none(), "off: everything may be sent");
    s.set_bool(SuiteContext::DROP_OUT_OF_SCOPE, true);
    assert!(ctx.drop_reason(&inside, Some(&get("/app/x"))).is_none(), "in scope");
    assert!(ctx.drop_reason(&inside, Some(&get("/other"))).is_some(), "same host, outside the prefix");
    assert!(ctx.drop_reason(&out, Some(&get("/app/x"))).is_some(), "another host");
    let mut opt = HttpClientOptions::new();
    opt.connect_timeout_ms = 300;
    let r = HttpClient::new().send(&out, &get("/"), &opt);
    assert!(r.error.starts_with("dropped: out of scope"), "the client refuses it: {}", r.error);
    let r = HttpClient::new().send(&inside, &get("/app/x"), &opt);
    assert!(!r.error.starts_with("dropped"), "and tries the in-scope one: {}", r.error);
}

#[test]
fn a_custom_scope_decides_instead_of_the_suites_and_is_kept_in_the_settings() {
    let _turn = turn();
    let ctx = context();
    let s = Arc::clone(ctx.settings());
    let _finally = Removing(Arc::clone(&s), &[SuiteContext::DROP_OUT_OF_SCOPE, SuiteContext::DROP_MODE, SuiteContext::DROP_CUSTOM]);
    let (a, b) = (HttpService::new("a.test", 80, false), HttpService::new("b.test", 80, false));
    ctx.scope().include_mut().push(ScopeRule::prefix("http://a.test/", false).unwrap());
    ctx.drop_scope().include_mut().push(ScopeRule::prefix("http://b.test/", false).unwrap());
    ctx.save_drop_scope();
    s.set_bool(SuiteContext::DROP_OUT_OF_SCOPE, true);
    s.set(SuiteContext::DROP_MODE, "custom");
    assert!(ctx.drop_reason(&a, Some(&get("/"))).is_some() && ctx.drop_reason(&b, Some(&get("/"))).is_none(), "the custom scope is the one used");
    let kept = s.get(SuiteContext::DROP_CUSTOM, "");
    assert!(!kept.is_empty(), "saved");
    // Another context over the same settings, as after reopening the project.
    let again = SuiteContext::new();
    again.settings().set(SuiteContext::DROP_CUSTOM, &kept);
    assert_eq!(again.drop_scope().include().len(), 1, "read back");
    again.settings().set(SuiteContext::DROP_CUSTOM, "bm90IGEgc2NvcGU=");
    assert!(again.drop_scope().include().is_empty(), "a value that is not a scope leaves it empty");
}

#[test]
fn the_scope_an_editor_is_given_is_the_one_the_context_uses_and_saves() {
    let _turn = turn();
    let ctx = context();
    let s = Arc::clone(ctx.settings());
    let _finally = Removing(Arc::clone(&s), &[SuiteContext::DROP_OUT_OF_SCOPE, SuiteContext::DROP_MODE, SuiteContext::DROP_CUSTOM, "http.streaming.scope"]);
    let handed: Arc<rustsuite_core::core::Scope> = Arc::clone(ctx.drop_scope());
    handed.include_mut().push(ScopeRule::prefix("http://c.test/", false).unwrap());
    ctx.save_drop_scope();
    s.set_bool(SuiteContext::DROP_OUT_OF_SCOPE, true);
    s.set(SuiteContext::DROP_MODE, "custom");
    let c = HttpService::new("c.test", 80, false);
    assert!(ctx.drop_reason(&c, Some(&get("/"))).is_none(), "the context drops by the scope handed out");
    assert!(!s.get(SuiteContext::DROP_CUSTOM, "").is_empty(), "and saved it");
    let streaming = Arc::clone(ctx.streaming_scope());
    streaming.include_mut().push(ScopeRule::prefix("http://c.test/events", false).unwrap());
    ctx.save_drop_scope();
    assert!(!s.get("http.streaming.scope", "").is_empty(), "the streaming scope is saved too");
}

fn listen() -> (TcpListener, i32) {
    let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = l.local_addr().unwrap().port();
    (l, port.into())
}

fn untouched(origin: &TcpListener) -> bool {
    origin.set_nonblocking(true).unwrap();
    origin.accept().is_err_and(|e| e.kind() == ErrorKind::WouldBlock)
}

#[test]
fn a_redirect_out_of_the_scope_is_not_followed() {
    let _turn = turn();
    let ctx = context();
    let s = Arc::clone(ctx.settings());
    let _finally = Removing(Arc::clone(&s), &[SuiteContext::DROP_OUT_OF_SCOPE]);
    let ((near, near_port), (far, far_port)) = (listen(), listen());
    ctx.scope().include_mut().push(ScopeRule::prefix(&format!("http://127.0.0.1:{near_port}/"), false).unwrap());
    s.set_bool(SuiteContext::DROP_OUT_OF_SCOPE, true);
    let server = std::thread::spawn(move || {
        let (mut c, _) = near.accept().unwrap();
        let _ = c.read(&mut [0u8; 1024]);
        c.write_all(format!("HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{far_port}/\r\nContent-Length: 0\r\n\r\n").as_bytes()).unwrap();
    });
    let opt = HttpClientOptions { follow_redirects: true, ..HttpClientOptions::new() };
    let r = HttpClient::new().send(&HttpService::new("127.0.0.1", near_port, false), &get("/"), &opt);
    server.join().unwrap();
    assert_eq!(r.response.as_ref().map(HttpMessage::status_code), Some(302), "the last answer in scope: {}", r.error);
    assert_eq!(r.redirects_followed, 0);
    assert!(untouched(&far));
}

#[test]
fn neither_a_web_socket_nor_a_passed_through_tunnel_leaves_the_scope() {
    let _turn = turn();
    let ctx = context();
    let s = Arc::clone(ctx.settings());
    let _finally = Removing(Arc::clone(&s), &[SuiteContext::DROP_OUT_OF_SCOPE, TlsPassThrough::LIST_KEY]);
    let (origin, port) = listen();
    TlsPassThrough::set_entries(&s, &[format!("127.0.0.1:{port}")]);
    ctx.scope().include_mut().push(ScopeRule::prefix("http://only.test/", false).unwrap());
    s.set_bool(SuiteContext::DROP_OUT_OF_SCOPE, true);
    let dir = std::env::temp_dir().join(format!("rustsuite-drop-{}", std::process::id()));
    let server = ProxyServer::new(&ctx, &dir).expect("proxy server");
    let listener = listen().1;
    server.listeners()[0].port = listener;
    server.start_all();
    for head in [format!("GET http://127.0.0.1:{port}/ HTTP/1.1\r\nConnection: Upgrade\r\nUpgrade: websocket"), format!("CONNECT 127.0.0.1:{port} HTTP/1.1")] {
        let mut c = TcpStream::connect((Ipv4Addr::LOCALHOST, listener as u16)).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        c.write_all(format!("{head}\r\nHost: h\r\n\r\n").as_bytes()).unwrap();
        let mut got = String::new();
        let _ = c.read_to_string(&mut got);
        assert!(got.starts_with("HTTP/1.1 502 ") && got.contains("dropped: out of scope"), "{head}: {got}");
    }
    server.stop_all();
    let _ = std::fs::remove_dir_all(dir);
    assert!(untouched(&origin));
    let entries = ctx.store().all();
    assert_eq!(entries.len(), 1, "the WebSocket is recorded");
    assert!(entries[0].error().starts_with("dropped: out of scope"));
}
