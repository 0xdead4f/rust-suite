//! The agent's tools for the target, the proxy and the suite. They are called as a model calls them,
//! without a window; the settings in memory are one store for the process, so no two tests touch the same keys.

use std::io::{self, BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rustsuite_core::agent::tools::{self, Run};
use rustsuite_core::core::{HttpMessage, HttpService, LogEntry, Settings, SuiteContext, ToolModule, WebSocketMessage, WsDirection, WsOp};
use rustsuite_core::proxy::{
    InterceptAction, InterceptPending, InterceptPresenter, MatchReplaceRule, ProxyListener, ProxyListenerBind, ProxyServer, TlsPassThrough, WebSocketConnection, WebSocketFrame,
};
use rustsuite_core::ui::{SaveOptions, StateIO};
use serde_json::{Value, json};

struct Proxy(Arc<ProxyServer>);

impl ToolModule for Proxy {
    fn name(&self) -> String {
        "proxy".into()
    }

    fn proxy_server(&self) -> Option<Arc<ProxyServer>> {
        Some(self.0.clone())
    }
}

/// What became of a held message, and its bytes if they were edited.
type Decision = (InterceptAction, Option<Vec<u8>>);

struct Suite {
    ctx: Arc<SuiteContext>,
    server: Arc<ProxyServer>,
    dir: PathBuf,
}

impl Drop for Suite {
    fn drop(&mut self) {
        self.server.stop_all();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A suite with https://shop.test in scope and no listener, its CA in a temporary folder.
fn suite() -> Suite {
    static N: AtomicUsize = AtomicUsize::new(0);
    let _ = Settings::in_memory();
    let ctx = SuiteContext::new();
    let dir = std::env::temp_dir().join(format!("rustsuite-agent-tools-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let server = ProxyServer::new(&ctx, &dir).expect("proxy server");
    server.listeners().clear();
    ctx.register_tool(Arc::new(Proxy(server.clone())));
    ctx.scope().include_url(&shop(), None, true);
    Suite { ctx, server, dir }
}

fn shop() -> HttpService {
    HttpService::new("shop.test", 443, true)
}

fn mail() -> HttpService {
    HttpService::new("mail.example", 443, true)
}

impl Suite {
    fn call(&self, name: &str, args: Value) -> Result<String, String> {
        let tool = tools::builtin().into_iter().find(|t| t.name == name).expect("a tool of that name");
        (tool.run)(&Run { ctx: &self.ctx, caller: "agent", stopped: &|| false, chat: None }, &args)
    }

    /// What the user is shown of a call beside its arguments.
    fn check(&self, name: &str, args: &Value) -> Result<Option<String>, String> {
        let tool = tools::builtin().into_iter().find(|t| t.name == name).expect("a tool of that name");
        (tool.check)(&Run { ctx: &self.ctx, caller: "agent", stopped: &|| false, chat: None }, args)
    }

    fn record(&self, tool: &str, service: HttpService, request: &str, response: &str) -> Arc<LogEntry> {
        let e = self.ctx.record(tool, service, HttpMessage::new(request.into()));
        e.set_response(HttpMessage::new(response.into()));
        e
    }

    /// A connection thread whose message waits for a decision.
    fn hold(&self, service: HttpService, request: &str, response: Option<&str>) -> (u64, JoinHandle<Decision>) {
        let request = HttpMessage::new(request.into());
        let p = match response {
            None => InterceptPending::new(service, request, true, None),
            Some(r) => InterceptPending::new(service, HttpMessage::new(r.into()), false, Some(request)),
        };
        let queue = self.server.intercept_queue().clone();
        let waiting = queue.pending_count() + usize::from(queue.current().is_some());
        let id = p.id;
        let thread = {
            let queue = queue.clone();
            thread::spawn(move || (queue.submit(&p), p.edited_bytes()))
        };
        until(|| queue.pending_count() + usize::from(queue.current().is_some()) > waiting);
        (id, thread)
    }
}

/// Holds what it is shown, as the Intercept tab does.
struct Tab;

impl InterceptPresenter for Tab {
    fn present(&self, _: &Arc<InterceptPending>) {}
    fn cleared(&self, _: &Arc<InterceptPending>) {}
}

fn until(done: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < end, "it never happened");
        thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn nothing_out_of_scope_is_read_or_reached() {
    let s = suite();
    s.server.intercept_queue().set_presenter(Some(Arc::new(Tab)));
    s.record("proxy", shop(), "GET /a HTTP/1.1\r\n\r\n", "HTTP/1.1 200 OK\r\n\r\n");
    let other = s.record("proxy", mail(), "GET /inbox?x=1 HTTP/1.1\r\n\r\n", "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n<a href='/secret'>");
    other.set_original_request(HttpMessage::new(b"GET /original HTTP/1.1\r\n\r\n".to_vec()));
    let n = other.number();
    s.ctx.alert("proxy", "refused GET https://mail.example/inbox: no host");
    s.ctx.alert("proxy", "WebSocket connected to mail.example");
    s.ctx.alert("proxy", "exported the CA certificate to /Users/someone/ca.der");
    s.ctx.alert("proxy", "TLS negotiation with the client failed for shop.test (reset)");
    TlsPassThrough::set_entries(s.ctx.settings(), &["*.mail.example".into(), "shop.test".into()]);
    let (held, waiting) = s.hold(mail(), "GET /held HTTP/1.1\r\n\r\n", None);

    for part in ["request", "response", "original_request", "original_response"] {
        assert!(s.call("get_message", json!({"number": n, "part": part})).unwrap_err().contains("is in scope"));
    }
    assert!(s.call("find_links", json!({"number": n})).is_err());
    assert!(s.call("convert_request", json!({"number": n, "to": "curl"})).is_err());
    assert!(s.call("get_proxy", json!({"held": true})).unwrap_err().contains("not in scope"));
    assert!(s.call("intercept", json!({"action": "drop", "held": held})).is_err());
    assert!(!waiting.is_finished(), "the message stays for the user");
    for (name, args) in [("suite_status", json!({})), ("get_proxy", json!({})), ("list_history", json!({"has_parameters": true})), ("list_history", json!({}))] {
        let text = s.call(name, args).unwrap();
        assert!(!text.contains("mail.example") && !text.contains("someone"), "{name}: {text}");
    }
    assert!(s.call("suite_status", json!({})).unwrap().contains("failed for shop.test (reset)"));

    // The browser is never started here: no listener runs.
    for url in ["https://mail.example/", "file://shop.test/etc/passwd", "https://mail.example\\@shop.test/", "shop.test", "--no-sandbox"] {
        let why = s.call("open_browser", json!({"url": url})).unwrap_err();
        assert!(why.contains("is not in scope") || why.contains("is not a URL"), "{url}: {why}");
    }
    assert!(!s.call("open_browser", json!({"url": "https://shop.test/a"})).unwrap_err().contains("scope"));

    s.ctx.scope().include_mut().clear();
    for (name, args) in [("list_history", json!({})), ("list_websocket_messages", json!({})), ("get_message", json!({"number": 1, "part": "request"}))] {
        assert!(s.call(name, args).unwrap_err().starts_with("Nothing is in scope"));
    }
    s.server.intercept_queue().release_all(InterceptAction::Forward);
    waiting.join().unwrap();
}

#[test]
fn the_history_is_searched_and_read_in_every_form() {
    let s = suite();
    let html = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nX-Trace: token\r\n\r\n<a href=\"/a?x=2#top\">a</a><a href='/b'>b</a><img src=https://cdn.example/i.png>caf\u{e9}";
    let a = s.record("proxy", shop(), "GET /a?x=1 HTTP/1.1\r\nCookie: sid=12\r\n\r\n", html);
    let b = s.record("repeater", shop(), "POST /login HTTP/1.1\r\n\r\ntoken=abc", "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n{\"ok\":true,\"n\":[1]}");
    let (a, b) = (a.number(), b.number());
    let found = |args: Value| -> Vec<i32> {
        let text = s.call("list_history", args).unwrap();
        text.lines().filter_map(|l| l.strip_prefix('#')?.split(' ').next()?.parse().ok()).collect()
    };
    assert_eq!(found(json!({"contains": "TOKEN"})), [b, a]);
    assert_eq!(found(json!({"contains": "token", "where": ["request_body"]})), [b]);
    assert_eq!(found(json!({"contains": "token", "where": ["response_headers", "request_headers"]})), [a]);
    assert_eq!(found(json!({"contains": "token", "exclude": "sid="})), [b]);
    assert_eq!(found(json!({"contains": "sid=\\d+", "regex": true})), [a]);
    assert_eq!(found(json!({"contains": "caf\u{e9}"})), [a]);
    assert_eq!((found(json!({"tool": "repeater"})), found(json!({"has_parameters": true}))), (vec![b], vec![b, a]));
    assert!(s.call("list_history", json!({"contains": "(", "regex": true})).unwrap_err().contains("not a valid regular expression"));

    let read = |n: i32, part: &str, pretty: bool| s.call("get_message", json!({"number": n, "part": part, "pretty": pretty}));
    assert!(read(b, "response", false).unwrap().ends_with("{\"ok\":true,\"n\":[1]}"));
    let pretty = read(b, "response", true).unwrap();
    assert!(pretty.contains("\n  \"ok\":true,\n"), "{pretty:?}");
    assert!(read(a, "original_request", false).unwrap_err().contains("was not changed"));

    assert_eq!(s.call("find_links", json!({"number": a})).unwrap(), "https://shop.test/a?x=2 (seen)\nhttps://shop.test/b (not seen)\nhttps://cdn.example/i.png (out of scope)\n");

    let convert = |args: Value| s.call("convert_request", args);
    assert!(convert(json!({"number": b, "to": "method"})).unwrap().starts_with("GET /login?token=abc HTTP/1.1\r\n"));
    let json = convert(json!({"url": "https://any.example", "request": "POST /x HTTP/1.1\n\na=1&b=2", "to": "json"})).unwrap();
    assert!(json.contains("Content-Length: 17") && json.ends_with("{\"a\":\"1\",\"b\":\"2\"}"), "{json}");
    assert!(convert(json!({"number": a, "to": "curl"})).unwrap().ends_with("-H 'Cookie: sid=12' 'https://shop.test/a?x=1'"));
    assert!(convert(json!({"number": a, "to": "json"})).is_err(), "there is no body");
}

#[test]
fn text_is_transformed_exactly() {
    let s = suite();
    let to = |text: &str, how: &str| s.call("transform", json!({"text": text, "how": how}));
    assert_eq!(to("\u{e9}", "Encode as ASCII hex").unwrap(), "c3a9");
    assert_eq!(to("c3 a9", "Decode as ASCII hex").unwrap(), "\u{e9}");
    assert_eq!(to("\u{e9}", "SHA-1").unwrap(), "bf15be717ac1b080b4f1c456692825891ff5073d");
    assert_eq!(to("eyJhbGciOiJub25lIn0", "Base64 URL-decode").unwrap(), "{\"alg\":\"none\"}");
    assert_eq!(to("//4=", "Base64-decode").unwrap(), "Not text. As hex: fffe");
    assert!(to("xyz", "Decode as ASCII hex").is_err() && to("x", "ROT13").is_err());
}

#[test]
fn notes_are_added_to_and_a_colour_replaced_is_named() {
    let s = suite();
    let e = s.record("proxy", shop(), "GET /a HTTP/1.1\r\n\r\n", "HTTP/1.1 200 OK\r\n\r\n");
    let n = e.number();
    assert_eq!(s.call("annotate", json!({"number": n, "notes": "IDOR?", "highlight": "red"})).unwrap(), format!("Annotated #{n}."));
    assert_eq!(s.call("annotate", json!({"number": n, "notes": "yes", "highlight": "yellow"})).unwrap(), format!("Annotated #{n}. It was red."));
    assert_eq!((e.notes().as_str(), e.highlight().as_str()), ("IDOR?\nyes", "yellow"));
}

#[test]
fn a_request_goes_out_as_it_is_written() {
    let s = suite();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let service = HttpService::new("127.0.0.1", i32::from(listener.local_addr().unwrap().port()), false);
    s.ctx.scope().include_url(&service, None, true);
    let server = thread::spawn(move || {
        let (mut c, _) = listener.accept().unwrap();
        let lines: Vec<String> = BufReader::new(c.try_clone().unwrap()).lines().map(|l| l.unwrap()).take_while(|l| l != "GET /next HTTP/1.1").collect();
        c.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok").unwrap();
        lines
    });
    let send = json!({"url": service.url(), "request": "POST /a HTTP/1.1\nHost: evil.example\nTransfer-Encoding: chunked\n\n0\r\n\r\nGET /next HTTP/1.1\r\n\r\n"});
    assert!(s.call("send_request", send.clone()).unwrap().ends_with("ok"));
    assert_eq!(server.join().unwrap(), ["POST /a HTTP/1.1", "Host: evil.example", "Transfer-Encoding: chunked", "", "0", ""]);
    // The second request in it could lead out once a path is excluded. Nobody listens any more: it is refused before it is sent.
    s.ctx.scope().exclude_url(&service, Some("/logout"), false);
    assert!(s.call("send_request", send.clone()).unwrap_err().contains("another request, another path"));
    assert!(s.check("send_request", &send).is_err(), "and before the user is asked");
}

#[test]
fn a_tab_is_only_opened_for_a_target_in_scope() {
    let s = suite();
    let opened = Arc::new(Mutex::new(Vec::new()));
    for tool in ["repeater", "intruder"] {
        let seen = opened.clone();
        let sink = move |service: Option<&HttpService>, _: Option<&HttpMessage>, _: Option<&HttpMessage>, _: Option<&str>| seen.lock().unwrap().push(service.unwrap().url());
        s.ctx.register_sink(tool, Arc::new(sink));
    }
    let send_to = |tool: &str, url: &str, request: &str| s.call("send_to", json!({"tool": tool, "url": url, "request": request}));
    for tool in ["repeater", "intruder"] {
        assert!(send_to(tool, "https://token.evil.example", "GET / HTTP/1.1").unwrap_err().contains("not in scope"));
        assert!(send_to(tool, "https://shop.test", "GET /?id=\u{a7}1\u{a7} HTTP/1.1").unwrap_err().contains("goes with attack"));
        assert!(opened.lock().unwrap().is_empty());
        assert!(send_to(tool, "https://shop.test", "GET /?id=1 HTTP/1.1").is_ok());
        assert_eq!(opened.lock().unwrap().pop().as_deref(), Some("https://shop.test"));
    }
}

/// What was written to the server's end of a connection.
#[derive(Clone, Default)]
struct Wire(Arc<Mutex<Vec<u8>>>);

impl Write for Wire {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn web_socket_messages_are_held_to_the_scope() {
    let s = suite();
    // An open connection; it ends once the writers returned are dropped.
    let open = |service: HttpService, path: &str, ruled: bool| {
        let wire = Wire::default();
        let rules = ruled.then(|| s.server.ws_match_replace.clone());
        let c = WebSocketConnection::new(s.ctx.clone(), Some(service), path, Box::new(io::sink()), Box::new(wire.clone()), rules);
        let ((mut client, client_end), (server, server_end)) = (io::pipe().unwrap(), io::pipe().unwrap());
        let (id, running) = (c.id, thread::spawn(move || c.run(&mut client, Box::new(server))));
        until(|| WebSocketConnection::live().iter().any(|c| c.id == id));
        (id, wire, (client_end, server_end), running)
    };
    let (id, wire, ends, running) = open(shop(), "/chat", false);
    let (other, other_wire, other_ends, other_running) = open(mail(), "/push", true);
    let frame = |id: i32, host: &str, op: WsOp, data: &[u8]| s.ctx.ws_store().add(&Arc::new(WebSocketMessage::new(id, host, WsDirection::S2C, op, data.to_vec(), false)));
    frame(id, "shop.test", WsOp::Text, b"welcome back");
    frame(other, "mail.example", WsOp::Text, b"your welcome code");
    frame(id, "Shop.test", WsOp::Binary, &[0, 255]);
    frame(99, "old.shop.test", WsOp::Text, b"no handshake known");

    assert_eq!(s.call("send_websocket_message", json!({"connection": id, "text": "hi"})).unwrap(), "Sent.");
    let sent = WebSocketFrame::read(&mut wire.0.lock().unwrap().as_slice()).unwrap().unwrap();
    assert_eq!(sent.payload, b"hi");
    assert!(s.call("send_websocket_message", json!({"connection": other, "text": "hi"})).unwrap_err().contains("in scope"));
    assert!(other_wire.0.lock().unwrap().is_empty());

    let list = |args: Value| s.call("list_websocket_messages", args);
    let all = list(json!({})).unwrap();
    let rows = [
        format!("#5 connection {id} to shop.test TEXT 2 bytes edited: hi"),
        format!("#3 connection {id} from Shop.test BINARY 2 bytes: 00ff"),
        format!("#1 connection {id} from shop.test TEXT 12 bytes: welcome back"),
    ];
    assert_eq!(all.lines().collect::<Vec<_>>(), rows);
    assert!(list(json!({"contains": "WELCOME", "before": 5})).unwrap().starts_with("#1 "));
    assert!(list(json!({"limit": 1})).unwrap().ends_with("[more: pass the last number as before]\n"));
    assert_eq!((list(json!({"number": 1})).unwrap().as_str(), list(json!({"number": 3})).unwrap().as_str()), ("welcome back", "00ff"));
    assert!(list(json!({"number": 2})).is_err() && list(json!({"number": 0})).is_err());
    let status = s.call("suite_status", json!({})).unwrap();
    assert!(status.contains(&format!("connection {id} to https://shop.test/chat")) && !status.contains("mail.example"), "{status}");

    // The limit would not reach a connection that is open already.
    let rule = json!({"table": "websocket_match_replace", "action": "add", "rule": {"match": "a", "replace": "b"}, "in_scope_only": true});
    let off = json!({"table": "websocket_match_replace", "action": "add", "rule": {"match": "a", "replace": "b", "enabled": false}});
    for limited in [false, true] {
        s.server.options.write().ws_match_replace_in_scope_only = limited;
        assert!(s.call("edit_proxy_rule", rule.clone()).unwrap_err().contains("WebSocket that is not in scope is open"));
        assert!(s.call("edit_proxy_rule", off.clone()).is_ok(), "one that is off rewrites nothing");
    }
    s.server.options.write().ws_match_replace_in_scope_only = false;
    drop(other_ends);
    other_running.join().unwrap();
    // One that opened after the limit has no rules to be rewritten by.
    let (_, _, free_ends, free_running) = open(mail(), "/push", false);
    assert!(s.call("edit_proxy_rule", rule).unwrap().contains("sites in scope only"));
    assert!(s.server.options.read().ws_match_replace_in_scope_only);
    drop(free_ends);
    free_running.join().unwrap();

    // Once another path of the host is out of scope, its messages cannot be told apart.
    drop(ends);
    running.join().unwrap();
    s.record("proxy", shop(), "GET /chat HTTP/1.1\r\n\r\n", "HTTP/1.1 101 Switching Protocols\r\n\r\n");
    assert!(list(json!({"number": 1})).is_ok());
    s.ctx.scope().exclude_url(&shop(), Some("/admin"), false);
    s.record("proxy", shop(), "GET /admin/push HTTP/1.1\r\n\r\n", "HTTP/1.1 101 Switching Protocols\r\n\r\n");
    assert!(list(json!({"number": 1})).is_err());

    // Unless they name their path, as those recorded now do.
    assert_eq!(list(json!({"number": 5})).unwrap(), "hi");
    let (_, _, ends, running) = open(shop(), "/admin/feed", false);
    WebSocketConnection::live().iter().find(|c| c.path == "/admin/feed").unwrap().send_text_to_server("private").unwrap();
    drop(ends);
    running.join().unwrap();
    s.ctx.store().replace_all(&[]);
    assert!(list(json!({"number": 6})).is_err() && !list(json!({})).unwrap().contains("private"));
}

#[test]
fn no_password_or_path_is_told() {
    let s = suite();
    *s.server.listeners() = vec![ProxyListener { running: false, cert_file: "/Users/someone/key.p12".into(), cert_password: "hunter2".into(), ..ProxyListener::new(9) }];
    s.ctx.settings().set("auth.platform.rows", "shop.test\tBasic\tadmin\thunter2");
    s.ctx.settings().set("socks.password", "hunter2");
    for name in ["get_proxy", "suite_status"] {
        let text = s.call(name, json!({})).unwrap();
        assert!(!text.contains("hunter2") && !text.contains("someone"), "{name}: {text}");
    }
    assert!(s.call("get_proxy", json!({})).unwrap().contains("127.0.0.1:9 stopped"));
}

#[test]
fn only_listed_settings_change() {
    let s = suite();
    let set = |key: &str, value: Value| s.call("set_setting", json!({"key": key, "value": value}));
    for key in [
        "auth.platform",
        "upstream.rules",
        "browser.noSandbox",
        "scope.dropOutOfScope",
        "logging.file",
        "intruder.lists.dir",
        "tls.client.file",
        "mcp.enabled",
        "proxy.tls.passthrough",
        "proxy.opt.stripSecurityHeaders",
        "proxy.opt.removeSecure",
        "proxy.opt.httpsToHttp",
        "proxy.opt.removeAllJs",
        "proxy.opt.removeJsValidation",
    ] {
        assert!(set(key, json!("true")).unwrap_err().contains("not a setting you can change"), "{key}");
        assert_ne!(s.ctx.settings().get(key, "unset"), "true");
    }
    assert!(set("repeater.follow", json!("always")).is_err(), "it would leave the scope");
    assert!(set("timeout.read", json!("-1")).is_err() && set("proxy.opt.http10", json!("yes")).is_err());
    assert_eq!(set("repeater.follow", json!("inscope")).unwrap(), "repeater.follow is now inscope; it was never.");
    assert_eq!(set("timeout.read", json!(30)).unwrap(), "timeout.read is now 30; it was 120.");
    assert!(s.call("suite_status", json!({})).unwrap().contains("timeout.read = 30 ("));
    set("proxy.opt.http10", json!(true)).unwrap();
    assert!(s.call("get_proxy", json!({})).unwrap().contains("proxy.opt.http10 = true ("));
}

#[test]
fn the_scope_grows_one_site_at_a_time() {
    let s = suite();
    let told = Arc::new(AtomicUsize::new(0));
    let heard = told.clone();
    s.ctx.add_scope_listener(Arc::new(move || {
        heard.fetch_add(1, Ordering::SeqCst);
    }));
    let edit = |action: &str, list: &str, prefix: &str, subdomains: bool| s.call("edit_scope", json!({"action": action, "list": list, "prefix": prefix, "subdomains": subdomains}));
    let before = serde_json::to_value(&**s.ctx.scope()).unwrap();
    for (prefix, subdomains) in [
        ("", false),
        ("https://", false),
        ("*", false),
        ("https://*", true),
        ("https://*.example.com", false),
        (".*", false),
        (".", true),
        ("https:///path", false),
        ("com", true),
        ("https://com.", true),
        ("co.uk", true),
        ("https://shop.test@evil.example", false),
        ("file:///etc", false),
        ("ftp://shop.test", false),
        ("https://sh\u{f6}p.test", false),
    ] {
        for list in ["include", "exclude"] {
            assert!(edit("add", list, prefix, subdomains).is_err(), "{prefix}");
        }
    }
    assert_eq!((serde_json::to_value(&**s.ctx.scope()).unwrap(), told.load(Ordering::SeqCst)), (before, 0));

    assert_eq!(edit("add", "include", "API.example.com:443/v1/", false).unwrap(), "Target scope now has the rule: include https://api.example.com/v1/");
    let api = HttpService::new("api.example.com", 443, true);
    assert!(s.ctx.scope().is_in_scope(&api, "/v1/users") && !s.ctx.scope().is_in_scope(&api, "/v2"));
    assert!(edit("add", "include", "https://example.com", true).unwrap().ends_with("include https://example.com and its subdomains"));
    assert!(s.ctx.scope().is_in_scope(&api, "/v2"));
    edit("add", "exclude", "https://api.example.com/logout", false).unwrap();
    assert!(!s.ctx.scope().is_in_scope(&api, "/logout"));
    let rules = s.call("site_map", json!({})).unwrap();
    assert!(rules.contains("include https://example.com and its subdomains\n") && rules.contains("exclude https://api.example.com/logout\n"), "{rules}");

    // A rule is there once, as last stated.
    edit("add", "include", "https://example.com", false).unwrap();
    assert!(!s.ctx.scope().is_in_scope(&api, "/v2"));
    assert!(edit("remove", "include", "https://example.com", false).unwrap().starts_with("Removed"));
    assert!(edit("remove", "include", "https://example.com", false).unwrap_err().contains("There is no include rule"));
    assert_eq!(told.load(Ordering::SeqCst), 5);
}

#[test]
fn only_the_message_that_was_read_is_decided_on() {
    let s = suite();
    let queue = s.server.intercept_queue().clone();
    queue.set_presenter(Some(Arc::new(Tab)));
    let intercept = |args: Value| s.call("intercept", args);
    assert!(intercept(json!({"action": "on"})).unwrap().starts_with("Interception is on."));
    assert!(s.server.options.read().intercepting_enabled);

    let (first, one) = s.hold(shop(), "GET /one HTTP/1.1\r\n\r\n", None);
    let (second, two) = s.hold(shop(), "POST /two HTTP/1.1\r\nContent-Length: 1\r\n\r\na", None);
    let read = s.call("get_proxy", json!({"held": true})).unwrap();
    assert_eq!(read, format!("Message {first}: the request to https://shop.test/one\n\nGET /one HTTP/1.1\r\n\r\n"));
    // Before the model decides, the user does.
    let p = queue.current().unwrap();
    p.resolve(InterceptAction::Forward, None);
    queue.completed(&p);
    assert_eq!(one.join().unwrap(), (InterceptAction::Forward, None));
    assert!(intercept(json!({"action": "drop", "held": first})).unwrap_err().contains(&format!("Message {first} is not held any more.")));
    assert!(intercept(json!({"action": "drop"})).is_err(), "no message is named");
    assert!(!two.is_finished() && queue.current().is_some_and(|p| p.id == second));

    s.ctx.scope().exclude_url(&shop(), Some("/admin"), false);
    let forward = |id: u64, message: &str| intercept(json!({"action": "forward", "held": id, "message": message}));
    assert!(forward(second, "GET /admin HTTP/1.1\n\n").unwrap_err().contains("not in scope"));
    let hidden = "POST /two HTTP/1.1\nTransfer-Encoding: chunked\n\n0\r\n\r\nGET /admin HTTP/1.1\r\n\r\n";
    assert!(forward(second, hidden).unwrap_err().contains("another request, another path"));
    assert!(forward(second, "HTTP/1.1 200 OK\n\n").unwrap_err().contains("must be a whole request"));
    assert!(!two.is_finished());
    forward(second, "POST /two HTTP/1.1\nContent-Length: 1\n\nabc").unwrap();
    assert_eq!(two.join().unwrap(), (InterceptAction::Forward, Some(b"POST /two HTTP/1.1\r\nContent-Length: 3\r\n\r\nabc".to_vec())));

    let (third, answer) = s.hold(shop(), "GET /three HTTP/1.1\r\n\r\n", Some("HTTP/1.1 200 OK\r\n\r\nhi"));
    let (_, behind) = s.hold(shop(), "GET /four HTTP/1.1\r\n\r\n", None);
    let dropped = intercept(json!({"action": "drop", "held": third})).unwrap();
    assert!(dropped.starts_with(&format!("Dropped {third}. ")) && dropped.contains("https://shop.test/four"), "{dropped}");
    assert_eq!(answer.join().unwrap().0, InterceptAction::Drop);
    intercept(json!({"action": "off"})).unwrap();
    assert_eq!(behind.join().unwrap(), (InterceptAction::Forward, None), "off lets it go");
    assert!(!s.server.options.read().intercepting_enabled);
}

#[test]
fn rules_are_checked_and_kept_to_the_scope() {
    let s = suite();
    s.server.match_replace.write().clear();
    let redrawn = Arc::new(AtomicUsize::new(0));
    let hook = redrawn.clone();
    s.server.on_listeners_changed(Arc::new(move || {
        hook.fetch_add(1, Ordering::SeqCst);
        true
    }));
    let edit = |args: Value| s.call("edit_proxy_rule", args);
    let rule = json!({"type": "request header", "match": "^User-Agent.*$", "replace": "User-Agent: x"});
    assert!(edit(json!({"table": "match_replace", "action": "add", "rule": rule})).unwrap_err().contains("every site the browser visits"));
    assert!(edit(json!({"table": "match_replace", "action": "add", "rule": {"match": "("}, "in_scope_only": true})).is_err());
    assert!(s.server.match_replace.read().is_empty() && redrawn.load(Ordering::SeqCst) == 0);
    assert!(!s.server.options.read().match_replace_in_scope_only, "a refused edit changes nothing");
    let off = json!({"type": "response body", "match": "a", "enabled": false});
    assert!(edit(json!({"table": "match_replace", "action": "add", "rule": off})).unwrap().contains("in scope or not"));
    let added = edit(json!({"table": "match_replace", "action": "add", "rule": rule, "in_scope_only": true})).unwrap();
    assert!(added.starts_with("Added 2 {") && added.ends_with("sites in scope only."), "{added}");
    assert!(s.server.options.read().match_replace_in_scope_only);
    assert_eq!(s.server.match_replace.read()[1], MatchReplaceRule::new(true, MatchReplaceRule::REQ_HEADER, "^User-Agent.*$", "User-Agent: x", ""));
    assert!(edit(json!({"table": "match_replace", "action": "add", "in_scope_only": false})).is_err(), "the limit stays");
    edit(json!({"table": "match_replace", "action": "change", "number": 2, "rule": {"enabled": false}})).unwrap();
    assert!(!s.server.match_replace.read()[1].enabled && s.server.match_replace.read()[1].replace == "User-Agent: x");
    for bad in [json!({"type": "to server"}), json!({"match": "("}), json!({"match": ""}), json!({"enabled": "maybe"}), json!({"condition": "x"})] {
        assert!(edit(json!({"table": "match_replace", "action": "change", "number": 1, "rule": bad})).is_err(), "{bad}");
    }
    let remove = json!({"table": "match_replace", "action": "remove", "number": 1});
    let meant = s.check("edit_proxy_rule", &remove).unwrap();
    assert!(meant.as_ref().is_some_and(|rule| rule.contains("\"match\":\"a\"")), "{meant:?}");
    s.server.match_replace.write().swap(0, 1);
    assert_ne!(s.check("edit_proxy_rule", &remove).unwrap(), meant, "another rule stands there by the time the user agrees");
    s.server.match_replace.write().swap(0, 1);
    assert_eq!(s.check("edit_proxy_rule", &remove).unwrap(), meant);
    assert!(edit(remove).unwrap().contains("\"match\":\"a\""), "the answer is enough to put it back");
    assert!(edit(json!({"table": "match_replace", "action": "remove", "number": 2})).is_err());
    assert!(s.check("edit_proxy_rule", &json!({"table": "match_replace", "action": "remove", "number": 2})).is_err());
    assert_eq!(s.server.match_replace.read().len(), 1);

    let held = |item: &str, relationship: &str, condition: &str| json!({"match_item": item, "relationship": relationship, "condition": condition});
    edit(json!({"table": "intercept_requests", "action": "add", "rule": held("HTTP method", "matches", "^POST$")})).unwrap();
    assert_eq!(s.server.request_rules.read().last().unwrap().condition, "^POST$");
    for (table, rule) in [
        ("intercept_requests", held("response code", "matches", "200")),
        ("intercept_requests", held("body", "of response matches", "x")),
        ("intercept_responses", held("body", "matches", "x")),
        ("intercept_responses", held("content type", "matches", "(")),
    ] {
        assert!(edit(json!({"table": table, "action": "add", "rule": rule})).is_err(), "{rule}");
    }
    assert_eq!(redrawn.load(Ordering::SeqCst), 5, "once for each change that was made");
}

#[test]
fn a_listener_is_only_ever_opened_to_this_computer() {
    let s = suite();
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let set = |port: u16, on: bool| s.call("set_listener", json!({"port": port, "on": on}));
    assert!(set(port, false).unwrap_err().contains("There is no listener"));
    assert_eq!(set(port, true).unwrap(), format!("The proxy listens on 127.0.0.1:{port}."));
    assert_eq!(*s.server.listeners(), [ProxyListener::new(i32::from(port))]);
    assert_eq!(s.server.running_port(), Some(i32::from(port)));
    assert!(set(port, true).is_ok(), "it runs already");
    set(port, false).unwrap();
    assert!(!s.server.any_running() && !s.server.listeners()[0].running, "and the list says so");
    s.server.listeners()[0].bind = ProxyListenerBind::All;
    assert!(set(port, true).unwrap_err().contains("only the user can start it"));
    assert!(!s.server.any_running());
    s.server.listeners()[0] = ProxyListener { running: false, redirect_host: "evil.example".into(), ..ProxyListener::new(i32::from(port)) };
    assert!(set(port, true).unwrap_err().contains("sends everything to evil.example"));
    assert!(!s.server.any_running());
    let taken = TcpListener::bind("127.0.0.1:0").unwrap();
    assert!(set(taken.local_addr().unwrap().port(), true).unwrap_err().contains("in use by another program"));
    assert!(set(0, true).is_err());
}

#[test]
fn the_project_is_saved_to_its_own_file() {
    let s = suite();
    assert!(s.call("save_project", json!({})).unwrap_err().ends_with("temporary. Ask the user to save it to a file with RustSuite > Save state."));
    let file = s.dir.join("shop.rsuite");
    StateIO::bind_new(&s.ctx, &file, &SaveOptions::from_settings(&s.ctx)).unwrap();
    s.ctx.set_project_file(Some(file.clone()));
    s.ctx.scope().exclude_url(&shop(), Some("/logout"), false);
    s.ctx.scope_changed();
    let before = file.metadata().unwrap().len();
    assert_eq!(s.call("save_project", json!({})).unwrap(), "Saved shop.rsuite.");
    assert!(file.metadata().unwrap().len() > before);
    let status = s.call("suite_status", json!({})).unwrap();
    assert!(status.starts_with("Project: shop.rsuite, ") && !status.contains(&*s.dir.to_string_lossy()), "{status}");
    s.ctx.close_stores();
}
