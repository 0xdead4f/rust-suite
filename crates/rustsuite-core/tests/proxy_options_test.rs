//! Settings > Tools > Proxy: the miscellaneous options, the response modification rules and the default rules.

use std::io::Write;
use std::net::{Ipv4Addr, TcpListener};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use rustsuite_core::core::{HttpMessage, HttpService, Settings, SuiteContext, WsDirection};
use rustsuite_core::proxy::{ProxyListener, ProxyServer, ProxyTool, WebSocketConnection};

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> TempDir {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("{prefix}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        std::fs::create_dir_all(&dir).expect("temp dir");
        TempDir(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn server() -> (Arc<ProxyServer>, TempDir) {
    let _ = Settings::in_memory();
    let dir = TempDir::new("ot-proxy-options");
    let server = ProxyServer::new(&SuiteContext::new(), dir.path()).expect("proxy server");
    (server, dir)
}

fn html(headers: &str, body: &str) -> HttpMessage {
    HttpMessage::new(format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n{headers}Content-Length: {}\r\n\r\n{body}", body.len()).into_bytes())
}

fn loopback_listener() -> TcpListener {
    TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind")
}

#[test]
fn a_listener_whose_port_is_taken_at_start_moves_to_the_next_free_port() {
    let held = loopback_listener();
    let taken = i32::from(held.local_addr().unwrap().port());
    let (server, _dir) = server();
    {
        let mut list = server.listeners();
        list.clear();
        list.push(ProxyListener::new(taken));
    }
    server.start_all();
    let l = server.listeners()[0].clone();
    server.stop_all();
    assert!(l.running, "the listener is running");
    assert!(l.port > taken && l.port <= taken + 50, "on a port just above the taken one, was {}", l.port);
}

#[test]
fn a_listener_whose_port_is_free_at_start_keeps_it() {
    let port = i32::from(loopback_listener().local_addr().unwrap().port());
    let (server, _dir) = server();
    {
        let mut list = server.listeners();
        list.clear();
        list.push(ProxyListener::new(port));
    }
    server.start_all();
    let l = server.listeners()[0].clone();
    server.stop_all();
    assert!(l.running && l.port == port, "kept port {port}, was {}", l.port);
}

#[test]
fn a_kept_alive_proxy_connection_goes_on_as_connection_keep_alive() {
    let mut m = HttpMessage::new(
        b"GET http://example.test/ HTTP/1.1\r\nHost: example.test\r\nProxy-Connection: Keep-Alive\r\nProxy-Authorization: Basic eDp5\r\nAccept: */*\r\n\r\n".to_vec(),
    );
    ProxyServer::strip_proxy_headers(&mut m);
    assert!(m.header("Proxy-Connection").is_none(), "Proxy-Connection removed");
    assert!(m.header("Proxy-Authorization").is_none(), "Proxy-Authorization removed");
    assert_eq!(m.header("Connection").as_deref(), Some("keep-alive"), "Connection: keep-alive added");

    let mut own = HttpMessage::new(b"GET / HTTP/1.1\r\nHost: example.test\r\nProxy-Connection: Keep-Alive\r\nConnection: close\r\n\r\n".to_vec());
    ProxyServer::strip_proxy_headers(&mut own);
    assert_eq!(own.header("Connection").as_deref(), Some("close"), "the client's own Connection header is left alone");

    let mut none = HttpMessage::new(b"GET / HTTP/1.1\r\nHost: example.test\r\n\r\n".to_vec());
    ProxyServer::strip_proxy_headers(&mut none);
    assert!(none.header("Connection").is_none(), "nothing added when the client did not ask");
}

#[test]
fn encodings_the_suite_cannot_unpack_are_taken_out_of_accept_encoding() {
    assert_eq!(ProxyServer::supported_encodings("gzip, deflate, br, zstd"), "gzip, deflate", "br and zstd removed");
    assert_eq!(ProxyServer::supported_encodings("br"), "", "nothing left");
    assert_eq!(ProxyServer::supported_encodings("gzip;q=0.8, identity"), "gzip;q=0.8, identity", "weights kept");
}

#[test]
fn a_gzip_request_body_is_unpacked_and_its_headers_put_right() {
    let mut z = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    z.write_all(b"a=1&b=2").unwrap();
    let packed = z.finish().unwrap();
    let mut raw = format!("POST /x HTTP/1.1\r\nHost: h\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\n\r\n", packed.len()).into_bytes();
    raw.extend_from_slice(&packed);
    let mut request = HttpMessage::new(raw);
    ProxyServer::unpack_request_body(&mut request);
    assert_eq!(request.body(), b"a=1&b=2", "body");
    assert!(request.header("Content-Encoding").is_none(), "encoding header gone");
    assert_eq!(request.header("Content-Length").as_deref(), Some("7"), "length");
}

#[test]
fn a_body_that_is_not_what_it_claims_is_left_alone() {
    let mut request = HttpMessage::new(b"POST /x HTTP/1.1\r\nHost: h\r\nContent-Encoding: gzip\r\nContent-Length: 5\r\n\r\nplain".to_vec());
    ProxyServer::unpack_request_body(&mut request);
    assert_eq!(request.body(), b"plain", "body");
    assert_eq!(request.header("Content-Encoding").as_deref(), Some("gzip"), "header kept");
}

#[test]
fn the_secure_flag_comes_off_every_cookie_and_nothing_else_changes() {
    let (server, _dir) = server();
    server.options.write().remove_secure_flag = true;
    let mut response = html("Set-Cookie: a=1; Path=/; Secure; HttpOnly\r\nSet-Cookie: b=2; secure\r\nSet-Cookie: c=secure\r\n", "<p>hi</p>");
    server.apply_response_modification(&mut response);
    assert_eq!(response.headers("Set-Cookie").join("|"), "a=1; Path=/; HttpOnly|b=2|c=secure", "cookies");
    assert_eq!(response.body_text(), "<p>hi</p>", "body");
}

#[test]
fn https_links_become_http_links() {
    let (server, _dir) = server();
    server.options.write().https_links_to_http = true;
    let mut response = html("", "<a href=\"https://x.test/a\">https://x.test</a><form action='https://x.test/f'>");
    server.apply_response_modification(&mut response);
    assert_eq!(response.body_text(), "<a href=\"http://x.test/a\">https://x.test</a><form action='http://x.test/f'>", "body");
    assert_eq!(response.header("Content-Length"), Some(response.body().len().to_string()), "length follows");
}

#[test]
fn unhidden_fields_are_marked_only_when_highlighting_is_on() {
    let (server, _dir) = server();
    server.options.write().unhide_hidden_fields = true;
    let mut plain = html("", "<input type=\"hidden\" name=\"t\">");
    server.apply_response_modification(&mut plain);
    assert_eq!(plain.body_text(), "<input type=\"text\" name=\"t\">", "plain");
    server.options.write().highlight_unhidden = true;
    let mut marked = html("", "<input type=\"hidden\" name=\"t\">");
    server.apply_response_modification(&mut marked);
    assert!(marked.body_text().contains("type=\"text\" style=\"border:"), "marked: {}", marked.body_text());
}

#[test]
fn the_default_rules_are_the_references_in_its_order() {
    let (server, _dir) = server();
    let request_rules = server.request_rules.read();
    assert_eq!(request_rules.len(), 4, "request rules");
    let method = &request_rules[2];
    assert_eq!(
        format!("{}/{}/{}/{}", method.match_item, method.relationship, method.condition, method.enabled),
        "HTTP method/does not match/(get|post)/false",
        "third request rule"
    );
    let response_rules = server.response_rules.read();
    assert_eq!(response_rules.len(), 5, "response rules");
    assert_eq!(response_rules[2].relationship, "was intercepted", "third response rule");
}

#[test]
fn interception_at_startup_follows_the_setting() {
    let s = Settings::in_memory();
    s.remove(ProxyTool::INTERCEPT_STARTUP);
    s.remove(ProxyTool::INTERCEPT_LAST);
    assert!(!ProxyTool::intercept_at_startup(&s), "off by default");
    s.set(ProxyTool::INTERCEPT_STARTUP, "always");
    assert!(ProxyTool::intercept_at_startup(&s), "always");
    s.set(ProxyTool::INTERCEPT_STARTUP, "restore");
    assert!(!ProxyTool::intercept_at_startup(&s), "restore, last off");
    s.set_bool(ProxyTool::INTERCEPT_LAST, true);
    let restored = ProxyTool::intercept_at_startup(&s);
    s.remove(ProxyTool::INTERCEPT_STARTUP);
    s.remove(ProxyTool::INTERCEPT_LAST);
    assert!(restored, "restore, last on");
}

#[test]
fn web_socket_messages_are_held_by_direction_and_by_scope() {
    let (c2s, s2c, scoped) = (WebSocketConnection::intercept_client_to_server(), WebSocketConnection::intercept_server_to_client(), WebSocketConnection::intercept_in_scope_only());
    WebSocketConnection::set_intercept_client_to_server(false);
    WebSocketConnection::set_intercept_server_to_client(true);
    WebSocketConnection::set_intercept_in_scope_only(false);
    let ctx = SuiteContext::new();
    ctx.scope().include_url(&HttpService::new("a.test", 8443, true), None, false);
    ctx.scope().include_url(&HttpService::new("c.test", 443, true), Some("/app"), false);
    let opened = |host: &str, port: i32, path: &str| {
        let svc = HttpService::new(host, port, true);
        WebSocketConnection::new(ctx.clone(), Some(svc), path, Box::new(std::io::sink()), Box::new(std::io::sink()), None)
    };
    let to = |host: &str, port: i32| opened(host, port, "/");
    let c2s_off = to("a.test", 8443).holds(WsDirection::C2S);
    let s2c_on = to("a.test", 443).holds(WsDirection::S2C);
    WebSocketConnection::set_intercept_in_scope_only(true);
    let in_scope = to("a.test", 8443).holds(WsDirection::S2C);
    let out_of_scope = [("a.test", 443), ("b.test", 8443)].map(|(host, port)| to(host, port).holds(WsDirection::S2C));
    let by_path = ["/app/chat", "/other"].map(|path| opened("c.test", 443, path).holds(WsDirection::S2C));
    WebSocketConnection::set_intercept_client_to_server(c2s);
    WebSocketConnection::set_intercept_server_to_client(s2c);
    WebSocketConnection::set_intercept_in_scope_only(scoped);
    assert!(!c2s_off, "client to server off");
    assert!(s2c_on, "server to client on");
    assert!(in_scope, "in scope");
    assert_eq!(out_of_scope, [false, false], "another port, another host");
    assert_eq!(by_path, [true, false], "a scope limited to a path");
}

#[test]
fn a_listener_whose_port_is_taken_reports_that_it_did_not_start_and_starts_once_moved() {
    let taken = loopback_listener();
    let (server, _dir) = server();
    let mut l = ProxyListener { port: i32::from(taken.local_addr().unwrap().port()), ..ProxyListener::default() };
    assert!(!server.start(&mut l), "start says no when the port is in use");
    assert!(!l.running, "and the listener is not marked running");
    l.port = i32::from(loopback_listener().local_addr().unwrap().port());
    assert!(server.start(&mut l), "it starts on a free port");
    assert!(l.running, "and is then running");
    server.stop(&mut l);
}
