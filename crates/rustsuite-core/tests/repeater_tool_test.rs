//! The Repeater's model, sending against a local server.

use parking_lot::Mutex;
use rustsuite_core::core::{HttpMessage, HttpMode, HttpService, NetworkConfig, ProjectObjectFilter, Settings, SuiteContext};
use rustsuite_core::repeater::{
    RepeaterEvent, RepeaterListener, RepeaterSettingsPanel as Keys, RepeaterTab, RepeaterTabState, RepeaterTool, SendOutcome, SendRefused, TabAction, TabSettingItem, TargetDialog,
};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

/// The sends share the client's process-wide state, and each context rebinds it: tests that make a context take
/// turns.
static SERIAL: Mutex<()> = Mutex::new(());

/// With the Repeater's settings at their defaults and no real HTTP/2 handshakes for HTTPS tabs.
fn context() -> Arc<SuiteContext> {
    let _ = Settings::in_memory();
    let ctx = SuiteContext::new();
    for block in &Keys::BLOCKS {
        Keys::restore(ctx.settings(), block);
    }
    ctx.settings().set_bool(NetworkConfig::HTTP2_DEFAULT, false);
    ctx
}

/// Queues the events for the test to hand on, as the UI thread would.
fn events() -> (RepeaterListener, Receiver<RepeaterEvent>) {
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    (Arc::new(move |e| drop(tx.lock().send(e))), rx)
}

fn next_sent(rx: &Receiver<RepeaterEvent>) -> SendOutcome {
    match rx.recv_timeout(Duration::from_secs(20)) {
        Ok(RepeaterEvent::Sent(o)) => *o,
        Ok(RepeaterEvent::DefaultMode(..)) => panic!("an HTTP/2 answer, not a send"),
        Err(e) => panic!("no outcome: {e}"),
    }
}

/// Answers "/redirect" with a 302 to "/final", "/slow..." after 800 ms, and anything else with "hello <path>";
/// counts how many it answered at once.
struct Server {
    port: u16,
    seen: Arc<Mutex<Vec<String>>>,
    most_at_once: Arc<AtomicUsize>,
}

impl Server {
    fn start() -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").expect("listen");
        let port = listener.local_addr().unwrap().port();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (busy, most_at_once) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (s, b, m) = (Arc::clone(&seen), Arc::clone(&busy), Arc::clone(&most_at_once));
        thread::spawn(move || {
            for conn in listener.incoming() {
                let Ok(conn) = conn else { return };
                let (s, b, m) = (Arc::clone(&s), Arc::clone(&b), Arc::clone(&m));
                thread::spawn(move || serve(conn, &s, &b, &m));
            }
        });
        Server { port, seen, most_at_once }
    }

    fn service(&self) -> HttpService {
        HttpService::new("127.0.0.1", i32::from(self.port), false)
    }

    fn seen(&self) -> Vec<String> {
        self.seen.lock().clone()
    }
}

fn serve(mut c: TcpStream, seen: &Mutex<Vec<String>>, busy: &AtomicUsize, most: &AtomicUsize) {
    loop {
        let mut head = Vec::new();
        let mut one = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            match c.read(&mut one) {
                Ok(1) => head.push(one[0]),
                _ => return,
            }
        }
        let text = String::from_utf8_lossy(&head).into_owned();
        let length = text.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse().unwrap_or(0))).unwrap_or(0);
        let mut body = vec![0u8; length];
        if c.read_exact(&mut body).is_err() {
            return;
        }
        seen.lock().push(format!("{text}{}", String::from_utf8_lossy(&body)));
        let now = busy.fetch_add(1, Ordering::SeqCst) + 1;
        most.fetch_max(now, Ordering::SeqCst);
        let path = text.split(' ').nth(1).unwrap_or("/").to_string();
        if path.starts_with("/slow") {
            thread::sleep(Duration::from_millis(800));
        }
        let reply = if path == "/redirect" {
            "HTTP/1.1 302 Found\r\nLocation: /final\r\nContent-Length: 0\r\n\r\n".to_string()
        } else {
            let body = format!("hello {path}");
            format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}", body.len())
        };
        busy.fetch_sub(1, Ordering::SeqCst);
        if c.write_all(reply.as_bytes()).and_then(|()| c.flush()).is_err() {
            return;
        }
    }
}

fn get(path: &str) -> HttpMessage {
    HttpMessage::new(format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").into_bytes())
}

fn tab_for(ctx: &Arc<SuiteContext>, listener: &RepeaterListener, svc: &HttpService, req: &HttpMessage) -> RepeaterTab {
    RepeaterTab::new(Arc::clone(ctx), Arc::clone(listener), svc, req, "1".into())
}

fn finish(tab: &mut RepeaterTab, outcome: SendOutcome, ctx: &SuiteContext) {
    if tab.apply_outcome(&outcome) {
        outcome.log(ctx);
    }
}

fn send_and_finish(tab: &mut RepeaterTab, rx: &Receiver<RepeaterEvent>, ctx: &SuiteContext) {
    tab.send().expect("sent");
    assert!(!tab.can_send() && tab.can_cancel());
    assert_eq!((tab.status(), tab.length_label()), ("Waiting", ""));
    let outcome = next_sent(rx);
    assert_eq!(outcome.tab, tab.id());
    finish(tab, outcome, ctx);
    assert!(tab.can_send() && !tab.can_cancel());
}

#[test]
fn write_history_separates_exchanges_with_a_rule() {
    let mut out = Vec::new();
    RepeaterTool::write_history(&[(b"REQ1", Some(b"RESP1")), (b"REQ2", None), (b"REQ3", Some(b""))], &mut out).unwrap();
    let rule = "=".repeat(54);
    assert_eq!(String::from_utf8(out).unwrap(), format!("REQ1\n\nRESP1\n\n{rule}\nREQ2\n\n{rule}\nREQ3\n\n"));
    let mut none = Vec::new();
    RepeaterTool::write_history(&[], &mut none).unwrap();
    assert!(none.is_empty());
}

#[test]
fn settings_come_from_the_tab_then_the_project_then_the_default() {
    let _serial = SERIAL.lock();
    let ctx = context();
    for (key, want) in [
        (Keys::H1_REUSE, "false"),
        (Keys::H2_REUSE, "true"),
        (Keys::ALPN_OVERRIDE, "false"),
        (Keys::UPDATE_LENGTH, "true"),
        (Keys::UNPACK, "true"),
        (Keys::NORMALISE, "true"),
        (Keys::STRIP_CONNECTION, "true"),
        (Keys::FOLLOW, "never"),
        (Keys::REDIRECT_COOKIES, "false"),
        (Keys::REDIRECT_PROTOCOL, "false"),
        (Keys::STREAM_TIMEOUT, "600"),
        ("repeater.anythingElse", "true"),
    ] {
        assert_eq!(Keys::default_of(key), want, "{key}");
    }
    let (listener, _rx) = events();
    let mut tab = tab_for(&ctx, &listener, &HttpService::new("example.org", 80, false), &get("/"));
    for key in [Keys::H1_REUSE, Keys::H2_REUSE, Keys::FOLLOW, Keys::UNPACK, Keys::STREAM_TIMEOUT, Keys::REDIRECT_PROTOCOL] {
        ctx.settings().remove(key);
    }
    assert_eq!(tab.setting(Keys::FOLLOW), "never");
    assert!(!tab.on(Keys::H1_REUSE) && tab.on(Keys::H2_REUSE));
    ctx.settings().set(Keys::FOLLOW, "onsite");
    ctx.settings().set(Keys::H1_REUSE, "true");
    assert_eq!(tab.setting(Keys::FOLLOW), "onsite", "the project's value");
    assert!(tab.on(Keys::H1_REUSE));
    tab.set_override(Keys::FOLLOW, "always");
    tab.set_override(Keys::H1_REUSE, "false");
    tab.set_override(Keys::UNPACK, "TRUE");
    assert_eq!(tab.setting(Keys::FOLLOW), "always", "the tab's own value");
    assert!(!tab.on(Keys::H1_REUSE));
    assert!(!tab.on(Keys::UNPACK), "only \"true\" is on");
    tab.restore_global_defaults();
    assert_eq!(tab.setting(Keys::FOLLOW), "onsite");

    let redirects = Keys::BLOCKS.iter().find(|b| b.title == "Redirects").unwrap();
    ctx.settings().set(Keys::REDIRECT_PROTOCOL, "true");
    Keys::restore(ctx.settings(), redirects);
    assert_eq!(tab.setting(Keys::FOLLOW), "never");
    assert!(!tab.on(Keys::REDIRECT_PROTOCOL));
    assert!(tab.on(Keys::H1_REUSE), "another block's setting stays");
    assert_eq!(Keys::BLOCKS.iter().map(|b| b.keys.len()).sum::<usize>(), 11);
    assert_eq!(Keys::CHECKS.len(), 9);
}

#[test]
fn the_tab_menu_and_the_custom_timeout() {
    let _serial = SERIAL.lock();
    let ctx = context();
    ctx.settings().remove(Keys::STREAM_TIMEOUT);
    let (listener, _rx) = events();
    let mut tab = tab_for(&ctx, &listener, &HttpService::new("example.org", 80, false), &get("/"));
    let labels: Vec<&str> = RepeaterTab::SETTINGS_ITEMS.iter().map(|i| i.label()).collect();
    assert_eq!(labels[0], "Update Content-Length");
    assert_eq!(labels[2], "Follow redirections");
    assert_eq!(labels[10..], ["Streaming response timeout", "HTTP version"]);
    assert_eq!(RepeaterTab::SETTINGS_ITEMS[9], TabSettingItem::Toggle("Allow HTTP/2 ALPN override", Keys::ALPN_OVERRIDE));

    assert_eq!(tab.custom_timeout_item(), ("Custom...".to_string(), false), "600 is listed");
    tab.set_custom_timeout(Some(" 45 "));
    assert_eq!(tab.setting(Keys::STREAM_TIMEOUT), "45");
    assert_eq!(tab.custom_timeout_item(), ("Custom (45 seconds)...".to_string(), true));
    tab.set_custom_timeout(Some("-5"));
    assert_eq!(tab.setting(Keys::STREAM_TIMEOUT), "0");
    assert!(!tab.custom_timeout_item().1, "0 is \"Never\"");
    tab.set_custom_timeout(Some("ten "));
    assert_eq!(tab.status(), "Invalid number of seconds: ten");
    assert_eq!(tab.setting(Keys::STREAM_TIMEOUT), "0");
    tab.set_custom_timeout(None);
    assert_eq!(tab.status(), "Invalid number of seconds: ten");
}

#[test]
fn the_target_label_dialog_and_service() {
    let _serial = SERIAL.lock();
    let ctx = context();
    let (listener, _rx) = events();
    let mut tab = tab_for(&ctx, &listener, &HttpService::new("example.org", 80, false), &get("/"));
    assert_eq!(tab.target_label(), "Target: http://example.org");
    assert!(tab.target_known());
    tab.port = " 8080 ".into();
    assert_eq!(tab.target_label(), "Target: http://example.org:8080");
    tab.ssl = true;
    tab.port = "443".into();
    assert_eq!(tab.target_label(), "Target: https://example.org");
    tab.port = "80".into();
    assert_eq!(tab.target_label(), "Target: https://example.org:80");
    tab.port = "x".into();
    assert_eq!(tab.service(), HttpService::new("example.org", 443, true), "a bad port falls back to the default");
    tab.host = "  ".into();
    assert_eq!(tab.target_label(), "Target: Not specified");
    assert!(!tab.target_known());

    // With no host, the dialog offers the request's Host header without its port.
    tab.request = b"GET / HTTP/1.1\r\nHost:  shop.example:8443 \r\n\r\n".to_vec();
    tab.port = "80".into();
    tab.ssl = false;
    let mut d = tab.target_dialog();
    assert_eq!(d, TargetDialog { host: "shop.example".into(), override_sni: false, port: "80".into(), https: false });
    d.set_https(true);
    assert_eq!(d.port, "443");
    d.set_https(false);
    assert_eq!(d.port, "80");
    d.port = "8443".into();
    d.set_https(true);
    assert_eq!(d.port, "8443", "only a default port follows the scheme");
    d.host = " shop.example ".into();
    d.port = " 8443 ".into();
    d.override_sni = true;
    tab.apply_target(&d);
    assert_eq!((tab.host.as_str(), tab.port.as_str(), tab.ssl, tab.override_sni()), ("shop.example", "8443", true, true));
    assert_eq!(tab.target_label(), "Target: https://shop.example:8443");
    assert_eq!(tab.target_dialog().host, "shop.example", "a known host comes first");
    tab.request = b"GET / HTTP/1.1\r\nHost: [::1]:8080\r\n\r\n".to_vec();
    tab.host.clear();
    assert_eq!(tab.target_dialog().host, "[::1]");
    tab.use_target(&HttpService::new("pasted.example", 8000, false));
    assert_eq!((tab.host.as_str(), tab.port.as_str(), tab.ssl), ("pasted.example", "8000", false));
}

#[test]
fn a_send_needs_a_target_and_a_port() {
    let _serial = SERIAL.lock();
    let ctx = context();
    let (listener, rx) = events();
    let mut tab = tab_for(&ctx, &listener, &HttpService::new("", 80, false), &HttpMessage::default());
    assert!(tab.opened_empty());
    assert_eq!(tab.send().err(), Some(SendRefused::NoTarget));
    assert_eq!(tab.status(), "Ready");
    tab.host = "127.0.0.1".into();
    tab.port = "eighty".into();
    assert_eq!(tab.send().err(), Some(SendRefused::InvalidPort));
    assert_eq!(tab.status(), "Invalid port number");
    assert!(tab.can_send() && tab.worker().is_none());
    assert!(rx.try_recv().is_err());
}

#[test]
fn a_send_shows_the_response_and_is_logged() {
    let _serial = SERIAL.lock();
    let server = Server::start();
    let ctx = context();
    let (listener, rx) = events();
    // Bare line feeds are normalised over HTTP/1 and the length is put right.
    let typed = HttpMessage::new(b"POST /form HTTP/1.1\nHost: 127.0.0.1\nContent-Length: 1\n\nabc".to_vec());
    let mut tab = tab_for(&ctx, &listener, &server.service(), &typed);
    let before = ctx.store().size();
    send_and_finish(&mut tab, &rx, &ctx);
    assert_eq!(tab.status(), "Done");
    assert_eq!(tab.response().body(), b"hello /form");
    let length = tab.response().length();
    let label = tab.length_label().to_string();
    assert!(label.starts_with(&format!("{length} bytes | ")) && label.ends_with(" millis"), "{label}");
    assert_eq!(tab.version_chip(), "HTTP/1");
    assert_eq!(tab.request, typed.raw(), "the editor keeps what was typed");
    let seen = server.seen();
    assert!(seen[0].starts_with("POST /form HTTP/1.1\r\nHost: 127.0.0.1\r\n"), "{seen:?}");
    assert!(seen[0].contains("Content-Length: 3\r\n") && seen[0].ends_with("\r\n\r\nabc"), "{seen:?}");

    assert_eq!(tab.history().len(), 1);
    let snapshot = &tab.history()[0];
    assert_eq!((snapshot.status.as_str(), snapshot.size.as_str()), ("Done", label.as_str()));
    assert!(snapshot.request.starts_with(b"POST /form HTTP/1.1\r\n"), "the history keeps what was sent");
    assert_eq!(ctx.store().size(), before + 1);
    let entry = ctx.store().get(ctx.store().size() - 1).unwrap();
    assert_eq!(entry.tool(), "repeater");
    assert_eq!(entry.response().unwrap().body(), b"hello /form");
    assert_eq!(entry.remote_ip(), "127.0.0.1");

    // With normalising off, the line feeds go out as typed.
    tab.set_override(Keys::NORMALISE, "false");
    tab.set_override(Keys::UPDATE_LENGTH, "false");
    tab.request = b"GET /raw HTTP/1.1\nHost: 127.0.0.1\r\n\r\n".to_vec();
    tab.send().unwrap();
    finish(&mut tab, next_sent(&rx), &ctx);
    assert!(server.seen()[1].starts_with("GET /raw HTTP/1.1\nHost: 127.0.0.1\r\n"));
}

#[test]
fn redirects_followed_are_counted_in_the_status() {
    let _serial = SERIAL.lock();
    let server = Server::start();
    let ctx = context();
    let (listener, rx) = events();
    let mut tab = tab_for(&ctx, &listener, &server.service(), &get("/redirect"));
    send_and_finish(&mut tab, &rx, &ctx);
    assert_eq!(tab.status(), "Done", "never follow by default");
    assert_eq!(tab.response().status_code(), 302);
    tab.set_override(Keys::FOLLOW, "onsite");
    send_and_finish(&mut tab, &rx, &ctx);
    assert_eq!(tab.status(), "Done (followed 1 redirect)");
    assert_eq!(tab.response().body(), b"hello /final");
    assert_eq!(tab.history_label(), "2/2");
}

#[test]
fn a_failed_send_shows_the_engine_error_only() {
    let _serial = SERIAL.lock();
    let ctx = context();
    let (listener, rx) = events();
    let closed = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut tab = tab_for(&ctx, &listener, &HttpService::new("127.0.0.1", i32::from(closed), false), &get("/"));
    let before = ctx.store().size();
    send_and_finish(&mut tab, &rx, &ctx);
    assert!(!tab.status().is_empty() && tab.status() != "Waiting" && !tab.status().starts_with("Done"), "{}", tab.status());
    assert!(tab.history().len() == 1 && tab.history()[0].response.is_none());
    assert_eq!(tab.length_label(), "");
    assert_eq!(ctx.store().size(), before);
}

#[test]
fn cancel_gives_up_at_once_and_drops_the_result() {
    let _serial = SERIAL.lock();
    let server = Server::start();
    let ctx = context();
    let (listener, rx) = events();
    let mut tab = tab_for(&ctx, &listener, &server.service(), &get("/slow"));
    let before = ctx.store().size();
    let worker = tab.send().unwrap();
    let started = Instant::now();
    tab.cancel();
    assert_eq!(tab.status(), "Failed: cancelled");
    assert!(tab.can_send() && !tab.can_cancel());
    assert!(worker.is_cancelled());
    worker.join();
    assert!(started.elapsed() < Duration::from_millis(700), "Cancel does not wait for the server");
    let late = next_sent(&rx);
    finish(&mut tab, late, &ctx);
    assert_eq!(tab.status(), "Failed: cancelled", "the late result is dropped");
    assert!(tab.history().len() == 1 && tab.response().raw().is_empty());
    assert_eq!(ctx.store().size(), before);
    tab.cancel();
    assert_eq!(tab.status(), "Failed: cancelled");

    // A send that has ended cannot be cancelled.
    tab.request = get("/fast").raw().to_vec();
    let worker = tab.send().unwrap();
    let outcome = next_sent(&rx);
    worker.join();
    assert!(worker.is_finished());
    tab.cancel();
    finish(&mut tab, outcome, &ctx);
    assert_eq!(tab.status(), "Done");
}

#[test]
fn a_send_without_an_answer_shows_no_earlier_response() {
    let _serial = SERIAL.lock();
    let server = Server::start();
    let ctx = context();
    let (listener, rx) = events();
    let closed = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut tab = tab_for(&ctx, &listener, &server.service(), &get("/one"));
    send_and_finish(&mut tab, &rx, &ctx);
    let size = tab.length_label().to_string();

    tab.port = closed.to_string();
    send_and_finish(&mut tab, &rx, &ctx);
    let failed = tab.status().to_string();
    assert!(tab.response().raw().is_empty(), "the old answer does not stand beside the failed request");
    tab.port = server.port.to_string();
    tab.request = get("/slow").raw().to_vec();
    tab.send().unwrap();
    tab.request = get("/typed-since").raw().to_vec();
    tab.cancel();
    assert!(tab.response().raw().is_empty());

    assert_eq!(tab.history_label(), "3/3", "each is in the history");
    assert!(tab.history()[2].request.starts_with(b"GET /slow "), "with the request that was sent");
    tab.navigate(-1);
    assert_eq!((tab.port.as_str(), tab.status(), tab.length_label()), (closed.to_string().as_str(), failed.as_str(), ""));
    tab.navigate(-1);
    assert_eq!((tab.response().body(), tab.length_label()), (&b"hello /one"[..], size.as_str()), "so the first answer is still at hand");
    tab.navigate(1);
    assert_eq!((tab.response().raw(), tab.length_label()), (&b""[..], ""));
}

#[test]
fn history_is_pushed_navigated_and_listed() {
    let _serial = SERIAL.lock();
    let server = Server::start();
    let ctx = context();
    let (listener, rx) = events();
    let mut tab = tab_for(&ctx, &listener, &server.service(), &get("/one"));
    assert_eq!((tab.history_label(), tab.prev_enabled(), tab.next_enabled()), (String::new(), false, false));
    assert_eq!(tab.history_menu(-1), vec![(None, "No earlier requests".to_string())]);
    assert_eq!(tab.history_menu(1), vec![(None, "No later requests".to_string())]);
    send_and_finish(&mut tab, &rx, &ctx);
    assert_eq!((tab.history_label(), tab.prev_enabled(), tab.next_enabled()), ("1/1".to_string(), false, false));
    let long = format!("/{}", "x".repeat(80));
    for path in ["/two", long.as_str()] {
        tab.request = get(path).raw().to_vec();
        send_and_finish(&mut tab, &rx, &ctx);
    }
    assert_eq!((tab.history_label(), tab.prev_enabled(), tab.next_enabled()), ("3/3".to_string(), true, false));
    let back = tab.history_menu(-1);
    assert_eq!(back, vec![(Some(-1), "2. GET /two HTTP/1.1".to_string()), (Some(-2), "1. GET /one HTTP/1.1".to_string())]);

    tab.host = "elsewhere".into();
    tab.navigate(-2);
    assert_eq!((tab.history_label(), tab.prev_enabled(), tab.next_enabled()), ("1/3".to_string(), false, true));
    assert_eq!(tab.host, "127.0.0.1", "the target comes back too");
    assert_eq!(tab.request, get("/one").raw());
    assert_eq!(tab.response().body(), b"hello /one");
    assert_eq!(tab.status(), "Done");
    let forward = tab.history_menu(1);
    assert_eq!(forward[0], (Some(1), "2. GET /two HTTP/1.1".to_string()));
    assert_eq!(forward[1].1, format!("3. GET /{}...{} HTTP/1.1", "x".repeat(20), "x".repeat(21)));
    tab.navigate(-1);
    tab.navigate(5);
    assert_eq!(tab.history_pos(), 0, "out of range does nothing");

    // A send from an earlier position drops the later ones.
    tab.navigate(1);
    tab.request = get("/four").raw().to_vec();
    send_and_finish(&mut tab, &rx, &ctx);
    assert_eq!(tab.history_label(), "3/3");
    let firsts: Vec<String> = tab.history().iter().map(|h| String::from_utf8_lossy(&h.request[..12]).into_owned()).collect();
    assert_eq!(firsts, ["GET /one HTT", "GET /two HTT", "GET /four HT"]);

    let file = std::env::temp_dir().join(format!("rustsuite-repeater-{}.txt", std::process::id()));
    tab.save_entire_history(&file).unwrap();
    let written = std::fs::read_to_string(&file).unwrap();
    std::fs::remove_file(&file).unwrap();
    assert_eq!(written.matches(&"=".repeat(54)).count(), 2);
    assert!(written.starts_with("GET /one HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n\n\nHTTP/1.1 200 OK"));
    assert!(written.ends_with("hello /four"));
    let dir = std::env::temp_dir().join("rustsuite-repeater-missing-dir").join("x.txt");
    assert_eq!(tab.save_entire_history(&dir), Err(format!("Could not write the file: {}", dir.display())));
    let folder = std::env::temp_dir();
    let err = tab.save_entire_history(&folder).unwrap_err();
    assert!(err.starts_with(&format!("Could not write the file: {}: ", folder.display())), "{err}");
}

#[test]
fn tabs_are_numbered_closed_reopened_and_restored() {
    let _serial = SERIAL.lock();
    let ctx = context();
    ctx.settings().remove(RepeaterTool::INTRO_HIDDEN);
    let (listener, _rx) = events();
    let mut tool = RepeaterTool::new(Arc::clone(&ctx), listener);
    assert!(tool.tabs(), "the intro page is in front the first time");
    assert!(tool.intro_shown());
    assert_eq!(tool.request_tabs().len(), 1);
    assert_eq!(tool.tab(0).title, "1");
    assert_eq!(tool.tab(0).target_label(), "Target: Not specified");
    assert!(tool.tab(0).opened_empty());
    assert!(tool.save_state().is_some(), "the blank tab is saved");

    let i = tool.new_tab(None, None, None);
    assert!(!tool.intro_shown(), "a new tab puts the tabs in front");
    assert_eq!(tool.tab(i).title, "2");
    assert_eq!(tool.tab(i).request, b"GET / HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n");
    assert_eq!(tool.tab(i).service(), HttpService::new("127.0.0.1", 80, false));
    let j = tool.new_tab(Some(HttpService::new("a.example", 8443, true)), Some(HttpMessage::new(b"GET /a".to_vec())), Some("login"));
    assert_eq!(tool.tab(j).title, "login");
    assert_eq!(tool.new_tab(None, None, Some(" \u{2003}")), 3, "a blank caption is no title");
    assert_eq!(tool.tab(3).title, "3");
    tool.rename_tab(3, Some("  step two "));
    assert_eq!(tool.tab(3).title, "step two");
    tool.rename_tab(3, Some("   "));
    tool.rename_tab(3, None);
    assert_eq!(tool.tab(3).title, "step two");
    let d = tool.duplicate_tab(j);
    assert_eq!(tool.tab(d).title, "4");
    assert_eq!((tool.tab(d).service(), tool.tab(d).request.clone()), (tool.tab(j).service(), tool.tab(j).request.clone()));
    let titles = |t: &RepeaterTool| t.request_tabs().iter().map(|x| x.title.clone()).collect::<Vec<_>>();
    assert_eq!(titles(&tool), ["1", "2", "login", "step two", "4"]);

    let menu = tool.tab_menu(0);
    assert_eq!(menu.len(), 11);
    assert_eq!(menu[2], None);
    assert_eq!(menu[8], Some((TabAction::CloseLeft, false)));
    assert_eq!(menu[9], Some((TabAction::CloseRight, true)));
    assert_eq!(menu[10], Some((TabAction::ReopenClosed, false)));
    assert_eq!(TabAction::SendAllInSequence.label(), "Send all tabs in sequence (separate connections)");

    tool.close_tabs_to_the_right(2);
    assert_eq!(titles(&tool), ["1", "2", "login"]);
    tool.close_tabs_to_the_left(2);
    assert_eq!(titles(&tool), ["login"]);
    assert_eq!(tool.tab_menu(0)[6], Some((TabAction::Close, false)));
    tool.close_tab(0);
    tool.close_other_tabs(0);
    assert_eq!(titles(&tool), ["login"], "the last tab never closes");

    // Reopened last-closed first, each as a new number.
    assert!(tool.can_reopen());
    let r = tool.reopen_closed().unwrap();
    assert_eq!(tool.tab(r).title, "5");
    assert_eq!(tool.tab(r).request, b"GET / HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n", "tab \"2\" closed last");
    let r = tool.reopen_closed().unwrap();
    assert_eq!(tool.tab(r).target_label(), "Target: Not specified", "then tab \"1\"");
    tool.reopen_closed().unwrap();
    tool.reopen_closed().unwrap();
    assert!(!tool.can_reopen());
    assert_eq!(tool.reopen_closed(), None);
    for _ in 0..25 {
        tool.new_tab(None, None, None);
    }
    tool.close_other_tabs(0);
    assert_eq!(tool.request_tabs().len(), 1);
    let mut reopened = 0;
    while tool.reopen_closed().is_some() {
        reopened += 1;
    }
    assert_eq!(reopened, RepeaterTool::CLOSED_MAX);

    // A tab the user names "+" is a tab like any other.
    tool.close_other_tabs(0);
    let k = tool.new_tab(None, None, None);
    tool.rename_tab(k, Some("+"));
    tool.close_tab(0);
    assert_eq!(tool.request_tabs().len(), 1);
    assert_eq!(tool.tab(0).title, "+");
}

#[test]
fn the_state_round_trips_and_the_numbers_carry_on() {
    let _serial = SERIAL.lock();
    let ctx = context();
    let (listener, _rx) = events();
    let mut tool = RepeaterTool::new(Arc::clone(&ctx), Arc::clone(&listener));
    assert!(tool.save_state().is_none());
    tool.new_tab(Some(HttpService::new("a.example", 8080, false)), Some(get("/a")), Some("7"));
    tool.new_tab(Some(HttpService::new("b.example", 443, true)), Some(get("/b")), Some("named"));
    tool.tab_mut(1).port = "bad".into();
    tool.tab_mut(1).host = " b.example ".into();
    let state = tool.save_state().unwrap();
    assert_eq!(state[0].title.as_deref(), Some("7"));
    assert_eq!(state[0].port, 8080);
    assert_eq!(state[1].port, 80, "an unreadable port is saved as 80");
    assert_eq!(state[1].host.as_deref(), Some(" b.example "), "the host as typed");
    assert_eq!(state[1].resp, Some(HttpMessage::default()));

    // Through the project file's checks and back.
    let value = serde_json::to_value(&state).unwrap();
    ProjectObjectFilter::check_snapshot(&serde_json::to_vec(&value).unwrap(), 1).unwrap();
    let back: Vec<RepeaterTabState> = serde_json::from_value(value).unwrap();
    assert_eq!(back, state);

    let mut other = RepeaterTool::new(Arc::clone(&ctx), Arc::clone(&listener));
    other.tabs();
    other.new_tab(None, None, None);
    other.restore_state(Vec::new());
    assert_eq!(other.request_tabs().len(), 2, "an empty state changes nothing");
    let mut restored = back.clone();
    restored.push(RepeaterTabState {
        title: None,
        host: None,
        port: 9000,
        secure: false,
        req: None,
        resp: Some(HttpMessage::new(b"HTTP/1.1 204 No Content\r\n\r\n".to_vec())),
        ..Default::default()
    });
    other.restore_state(restored);
    let titles: Vec<&str> = other.request_tabs().iter().map(|t| t.title.as_str()).collect();
    assert_eq!(titles, ["7", "named", "3"], "a missing title takes the next number");
    assert!(!other.can_reopen(), "the replaced tabs are not reopenable");
    assert_eq!(other.tab(2).service(), HttpService::new("127.0.0.1", 9000, false));
    assert!(other.tab(2).request.is_empty());
    assert_eq!(other.tab(2).response().status_code(), 204);
    assert_eq!(other.tab(0).answered(), None);
    // What a response answers comes back with it, whatever the request is by now.
    let mut sent = back.clone();
    (sent[0].resp, sent[0].sent) = (Some(HttpMessage::new(b"HTTP/1.1 200 OK\r\n\r\n".to_vec())), Some((HttpService::new("was.example", 80, false), get("/was"))));
    let mut again = RepeaterTool::new(Arc::clone(&ctx), Arc::clone(&listener));
    again.restore_state(sent.clone());
    assert_eq!((again.tab(0).answered(), again.save_state()), (sent[0].sent.clone(), Some(sent)));
    assert!(other.tab(0).response().raw().is_empty());
    let i = other.new_tab(None, None, None);
    assert_eq!(other.tab(i).title, "8", "Q1: numbering carries on past the restored \"7\"");
}

#[test]
fn the_intro_can_be_hidden_for_good() {
    let _serial = SERIAL.lock();
    let ctx = context();
    ctx.settings().remove(RepeaterTool::INTRO_HIDDEN);
    let (listener, _rx) = events();
    let mut tool = RepeaterTool::new(Arc::clone(&ctx), Arc::clone(&listener));
    assert!(tool.tabs());
    ctx.settings().set_bool(RepeaterTool::INTRO_HIDDEN, true); // "Don't show this again"
    tool.close_intro();
    assert!(!tool.intro_shown());
    assert!(ctx.settings().get_bool(RepeaterTool::INTRO_HIDDEN, false));
    let mut again = RepeaterTool::new(Arc::clone(&ctx), Arc::clone(&listener));
    assert!(!again.tabs());
    assert_eq!(again.request_tabs().len(), 1);
    let mut busy = RepeaterTool::new(Arc::clone(&ctx), listener);
    ctx.settings().remove(RepeaterTool::INTRO_HIDDEN);
    busy.new_tab(None, None, None);
    assert!(!busy.tabs(), "a tab sent here first means no intro");
    assert_eq!(busy.request_tabs().len(), 1);
}

#[test]
fn an_https_tab_takes_http2_when_the_server_speaks_it() {
    let _serial = SERIAL.lock();
    let ctx = context();
    ctx.settings().remove(NetworkConfig::HTTP2_DEFAULT);
    // Kept for the rest of this process: a probe thread may still be asking when the test ends.
    NetworkConfig::set_http2_probe(Some(Arc::new(|svc: &HttpService| svc.host() == "h2.example")));
    let (listener, rx) = events();
    let mut tool = RepeaterTool::new(Arc::clone(&ctx), listener);
    let i = tool.new_tab(Some(HttpService::new("h2.example", 443, true)), None, None);
    assert_eq!(tool.tab(i).mode(), HttpMode::Http1);
    match rx.recv_timeout(Duration::from_secs(10)) {
        Ok(event @ RepeaterEvent::DefaultMode(id, HttpMode::Http2)) => {
            assert_eq!(id, tool.tab(i).id());
            assert!(tool.handle_unlogged(event).is_none());
        }
        _ => panic!("no HTTP/2 answer"),
    }
    assert_eq!((tool.tab(i).mode(), tool.tab(i).version_chip()), (HttpMode::Http2, "HTTP/2"));
    // A plain-HTTP tab and an HTTP/1-only server are not asked about, or keep HTTP/1.
    tool.new_tab(Some(HttpService::new("h1.example", 443, true)), None, None);
    tool.new_tab(Some(HttpService::new("h2.example", 80, false)), None, None);
    assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());

    // The answer is not taken once the tab was set by hand.
    let t = tool.tab_mut(1);
    t.set_mode(HttpMode::Auto);
    assert_eq!(t.version_chip(), "HTTP/1");
    t.apply_default_mode(HttpMode::Http2);
    assert_eq!(t.mode(), HttpMode::Auto);
    t.set_mode(HttpMode::Http2IgnoreAlpn);
    assert_eq!(t.version_chip(), "HTTP/2");
    t.set_mode(HttpMode::Http1);
    t.apply_default_mode(HttpMode::Http2);
    assert_eq!(t.mode(), HttpMode::Http2);
}

#[test]
fn all_tabs_go_in_sequence_or_in_parallel() {
    let _serial = SERIAL.lock();
    let server = Server::start();
    let ctx = context();
    let (listener, rx) = events();
    let tool = Arc::new(Mutex::new(RepeaterTool::new(Arc::clone(&ctx), listener)));
    {
        let mut t = tool.lock();
        for path in ["/slow1", "/slow2", "/slow3"] {
            t.new_tab(Some(server.service()), Some(get(path)), None);
        }
        t.new_blank_tab();
    }
    let handled = Arc::new(AtomicUsize::new(0));
    // The UI thread: hands each event to the tool.
    let (ui_tool, ui_handled, ui_ctx) = (Arc::clone(&tool), Arc::clone(&handled), Arc::clone(&ctx));
    let ui = thread::spawn(move || {
        while let Ok(e) = rx.recv_timeout(Duration::from_secs(2)) {
            let unlogged = ui_tool.lock().handle_unlogged(e);
            if let Some(outcome) = unlogged {
                outcome.log(&ui_ctx);
            }
            ui_handled.fetch_add(1, Ordering::SeqCst);
        }
    });
    let refused = Arc::new(Mutex::new(Vec::new()));
    let (seq_tool, seq_refused) = (Arc::clone(&tool), Arc::clone(&refused));
    let sequence = tool
        .lock()
        .send_all_in_sequence(move |id| {
            let mut t = seq_tool.lock();
            let i = t.index_of(id)?;
            if let Err(e) = t.send(i) {
                seq_refused.lock().push(e);
            }
            t.tab(i).worker()
        })
        .unwrap();
    sequence.join().unwrap();
    let paths: Vec<String> = server.seen().iter().map(|r| r.split(' ').nth(1).unwrap().to_string()).collect();
    assert_eq!(paths, ["/slow1", "/slow2", "/slow3"]);
    assert_eq!(server.most_at_once.load(Ordering::SeqCst), 1, "one at a time");
    assert_eq!(*refused.lock(), [SendRefused::NoTarget], "the blank tab has no target");

    let outcomes = tool.lock().send_all_in_parallel();
    assert_eq!(outcomes.len(), 4);
    assert_eq!(outcomes[3].1.as_ref().err(), Some(&SendRefused::NoTarget));
    for (_, w) in &outcomes[..3] {
        w.as_ref().unwrap().join();
    }
    assert!(server.most_at_once.load(Ordering::SeqCst) >= 2, "together");
    let start = Instant::now();
    while handled.load(Ordering::SeqCst) < 6 && start.elapsed() < Duration::from_secs(10) {
        thread::sleep(Duration::from_millis(5));
    }
    let t = tool.lock();
    for i in 0..3 {
        assert_eq!(t.tab(i).history_label(), "2/2");
        assert_eq!(t.tab(i).status(), "Done");
    }
    drop(t);
    ui.join().unwrap();
}

#[test]
fn a_closed_tab_still_logs_its_send() {
    let _serial = SERIAL.lock();
    let server = Server::start();
    let ctx = context();
    let (listener, rx) = events();
    let mut tool = RepeaterTool::new(Arc::clone(&ctx), listener);
    tool.new_tab(Some(server.service()), Some(get("/kept")), None);
    let i = tool.new_tab(Some(server.service()), Some(get("/gone")), None);
    tool.send(i).unwrap();
    tool.close_tab(i);
    let before = ctx.store().size();
    tool.handle_unlogged(RepeaterEvent::Sent(Box::new(next_sent(&rx)))).expect("a closed tab's send is still left to log").log(&ctx);
    assert_eq!(ctx.store().size(), before + 1);
    assert_eq!(ctx.store().get(before).unwrap().response().unwrap().body(), b"hello /gone");
    assert!(tool.tab(0).history().is_empty());
}

#[test]
fn an_unlogged_send_is_left_for_the_caller_to_log() {
    let _serial = SERIAL.lock();
    let server = Server::start();
    let ctx = context();
    let (listener, rx) = events();
    let mut tool = RepeaterTool::new(Arc::clone(&ctx), listener);
    let i = tool.new_tab(Some(server.service()), Some(get("/later")), None);
    tool.send(i).unwrap();
    let before = ctx.store().size();
    let outcome = tool.handle_unlogged(RepeaterEvent::Sent(Box::new(next_sent(&rx)))).expect("a send that worked is left to log");
    assert_eq!(tool.tab(i).status(), "Done");
    assert_eq!(tool.tab(i).history().len(), 1);
    assert_eq!(ctx.store().size(), before, "nothing logged under the caller's lock");
    outcome.log(&ctx);
    assert_eq!(ctx.store().size(), before + 1);

    // A cancelled send leaves nothing to log, and a copied history saves as the tab's does.
    tool.send(i).unwrap();
    tool.tab_mut(i).cancel();
    assert!(tool.handle_unlogged(RepeaterEvent::Sent(Box::new(next_sent(&rx)))).is_none());
    let file = std::env::temp_dir().join(format!("repeater-history-{}.txt", std::process::id()));
    RepeaterTab::save_history(tool.tab(i).history(), &file).unwrap();
    let saved = std::fs::read(&file).unwrap();
    std::fs::remove_file(&file).ok();
    let saved = String::from_utf8_lossy(&saved);
    assert!(saved.contains("hello /later\n\n===") && saved.ends_with("Host: 127.0.0.1\r\n\r\n"), "the cancelled request has no response: {saved}");
}
