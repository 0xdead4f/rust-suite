//! End to end through a running `ProxyServer` on a free port, with a CA of its own and local origins.

use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::Receiver;
use std::thread;
use std::time::Duration;

use openssl::pkey::PKey;
use openssl::ssl::{HandshakeError, SslAcceptor, SslConnector, SslMethod, SslStream, SslVerifyMode};
use openssl::x509::X509;
use rustsuite_core::core::{HttpService, LogEntry, Settings, SuiteContext, WsDirection};
use rustsuite_core::proxy::{InterceptAction, InterceptPending, InterceptPresenter, MatchReplaceRule, ProxyListener, ProxyServer, WebSocketFrame};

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

/// Stopped when dropped.
struct Proxy {
    ctx: Arc<SuiteContext>,
    server: Arc<ProxyServer>,
    port: u16,
    _dir: TempDir,
}

impl Proxy {
    fn start() -> Proxy {
        Proxy::start_with(|_| ())
    }

    fn start_with(configure: impl FnOnce(&mut ProxyListener)) -> Proxy {
        let _ = Settings::in_memory();
        let dir = TempDir::new("rustsuite-e2e-ca");
        let ctx = SuiteContext::new();
        let server = ProxyServer::new(&ctx, dir.path()).expect("proxy server");
        let port = free_port();
        server.listeners()[0].port = i32::from(port);
        configure(&mut server.listeners()[0]);
        server.start_all();
        assert!(server.listeners()[0].running, "the listener runs");
        Proxy { ctx, server, port, _dir: dir }
    }

    fn connect(&self) -> TcpStream {
        let c = TcpStream::connect((Ipv4Addr::LOCALHOST, self.port)).expect("connect to the proxy");
        c.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        c
    }

    fn entries(&self) -> Vec<Arc<LogEntry>> {
        self.ctx.store().all()
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.server.stop_all();
    }
}

fn free_port() -> u16 {
    TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap().local_addr().unwrap().port()
}

fn read_head(input: &mut impl Read) -> io::Result<String> {
    let mut head = Vec::new();
    let mut b = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if input.read(&mut b)? == 0 {
            break;
        }
        head.push(b[0]);
    }
    Ok(String::from_utf8_lossy(&head).into_owned())
}

fn read_all(input: &mut impl Read) -> Vec<u8> {
    let mut out = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        match input.read(&mut buf) {
            Ok(0) | Err(_) => return out,
            Ok(n) => out.extend_from_slice(&buf[..n]),
        }
    }
}

const ORIGIN_RESPONSE: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nX-Origin: yes\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello";

fn read_request(input: &mut impl Read) -> String {
    let mut all = read_head(input).unwrap_or_default();
    let mut body = Vec::new();
    if all.contains("Transfer-Encoding: chunked") {
        let mut b = [0u8; 1];
        while !body.ends_with(b"\r\n\r\n") && input.read(&mut b).is_ok_and(|n| n > 0) {
            body.push(b[0]);
        }
    } else if let Some(length) = all.split("Content-Length: ").nth(1).and_then(|l| l.lines().next()) {
        let _ = input.take(length.parse().unwrap()).read_to_end(&mut body);
    }
    all.push_str(&String::from_utf8_lossy(&body));
    all
}

/// Answers one connection with each reply; the requests it saw come back on the channel.
fn plain_origin(replies: &[&'static [u8]]) -> (u16, Receiver<String>) {
    origin(replies, |c| c, |_| ())
}

/// The same over TLS, self-signed.
fn tls_origin(replies: &[&'static [u8]]) -> (u16, Receiver<String>) {
    let acceptor = acceptor();
    origin(replies, move |c| acceptor.accept(c).unwrap(), |tls| drop(tls.shutdown()))
}

fn acceptor() -> SslAcceptor {
    let ck = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
    let mut b = SslAcceptor::mozilla_intermediate_v5(SslMethod::tls()).unwrap();
    b.set_certificate(&X509::from_der(ck.cert.der()).unwrap()).unwrap();
    b.set_private_key(&PKey::private_key_from_der(&ck.signing_key.serialize_der()).unwrap()).unwrap();
    b.build()
}

fn origin<S: Read + Write>(replies: &[&'static [u8]], open: impl Fn(TcpStream) -> S + Send + 'static, close: impl Fn(&mut S) + Send + 'static) -> (u16, Receiver<String>) {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = std::sync::mpsc::channel();
    let replies = replies.to_vec();
    thread::spawn(move || {
        for reply in replies {
            let Ok((c, _)) = listener.accept() else { return };
            c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut c = open(c);
            let asked = read_request(&mut c);
            let _ = c.write_all(reply);
            let _ = tx.send(asked);
            close(&mut c);
        }
    });
    (port, rx)
}

/// Opened as a browser does that trusts the suite's CA and checks the name it asked for.
fn tunnel(proxy: &Proxy, origin: u16) -> SslStream<TcpStream> {
    let mut tcp = proxy.connect();
    let target = format!("127.0.0.1:{origin}");
    tcp.write_all(format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n\r\n").as_bytes()).unwrap();
    assert_eq!(read_head(&mut tcp).unwrap(), "HTTP/1.1 200 Connection established\r\n\r\n");
    let mut b = SslConnector::builder(SslMethod::tls()).unwrap();
    b.cert_store_mut().add_cert(X509::from_der(&proxy.server.ca().ca_certificate_der().unwrap()).unwrap()).unwrap();
    b.set_verify(SslVerifyMode::PEER);
    b.build().connect("127.0.0.1", tcp).expect("the minted certificate is trusted for 127.0.0.1")
}

#[test]
fn plain_http_is_forwarded_in_origin_form_and_recorded() {
    let proxy = Proxy::start();
    let (origin, seen) = plain_origin(&[ORIGIN_RESPONSE]);
    let mut c = proxy.connect();
    c.write_all(format!("GET http://127.0.0.1:{origin}/hello[1]\\?x={{\"a\":1}}|b&c=%zz HTTP/1.1\r\nHost: 127.0.0.1:{origin}\r\nProxy-Connection: keep-alive\r\n\r\n").as_bytes())
        .unwrap();
    let got = read_all(&mut c);
    assert_eq!(got, ORIGIN_RESPONSE, "the browser gets the origin's bytes");

    let head = seen.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(head.starts_with("GET /hello[1]\\?x={\"a\":1}|b&c=%zz HTTP/1.1\r\n"), "origin-form upstream: {head}");
    assert!(!head.contains("Proxy-Connection"), "the proxy's own header is not sent on: {head}");
    assert!(head.contains("Connection: keep-alive"), "a kept-alive proxy connection goes on as keep-alive: {head}");

    let entries = proxy.entries();
    assert_eq!(entries.len(), 1, "one exchange recorded");
    let e = &entries[0];
    assert_eq!(e.tool(), "proxy");
    assert_eq!(e.service().url(), format!("http://127.0.0.1:{origin}"));
    assert_eq!(e.path_and_query(), "/hello[1]\\?x={\"a\":1}|b&c=%zz");
    assert_eq!(e.status(), 200);
    assert_eq!(e.listener_port(), i32::from(proxy.port));
    assert_eq!(e.response().unwrap().raw(), ORIGIN_RESPONSE, "the response as it was handed on");
    assert!(!e.edited(), "nothing changed the request");
}

#[test]
fn a_connect_tunnel_is_intercepted_with_a_certificate_the_ca_signed_and_recorded() {
    let proxy = Proxy::start();
    let (origin, seen) = tls_origin(&[ORIGIN_RESPONSE]);
    let mut tls = tunnel(&proxy, origin);
    tls.write_all(format!("GET /secure HTTP/1.1\r\nHost: 127.0.0.1:{origin}\r\n\r\n").as_bytes()).unwrap();
    let got = read_all(&mut tls);
    assert_eq!(got, ORIGIN_RESPONSE, "the browser gets the origin's bytes through the tunnel");

    let head = seen.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(head.starts_with("GET /secure HTTP/1.1\r\n"), "the decrypted request went on: {head}");

    let entries = proxy.entries();
    assert_eq!(entries.len(), 1, "one exchange recorded");
    let e = &entries[0];
    assert_eq!(e.service().url(), format!("https://127.0.0.1:{origin}"));
    assert!(e.service().secure());
    assert_eq!(e.path_and_query(), "/secure");
    assert_eq!(e.status(), 200);
    assert_eq!(e.response().unwrap().body(), b"hello");
}

#[test]
fn a_chunked_request_leaves_the_next_one_on_its_tunnel_whole() {
    let proxy = Proxy::start();
    let first = b"HTTP/1.1 200 OK\r\nContent-Length: 1\r\n\r\na";
    let (origin, seen) = tls_origin(&[first, ORIGIN_RESPONSE]);
    let mut tls = tunnel(&proxy, origin);
    tls.write_all(b"POST /a HTTP/1.1\r\nHost: h\r\nTransfer-Encoding: chunked\r\n\r\n1\r\nx\r\n0\r\n\r\n").unwrap();
    let mut got = vec![0; first.len()];
    tls.read_exact(&mut got).unwrap();
    tls.write_all(b"GET /b HTTP/1.1\r\nHost: h\r\n\r\n").unwrap();
    assert_eq!(read_all(&mut tls), ORIGIN_RESPONSE);
    assert!(seen.recv_timeout(Duration::from_secs(5)).unwrap().ends_with("\r\n\r\n1\r\nx\r\n0\r\n\r\n"));
    let second = seen.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(second.starts_with("GET /b HTTP/1.1\r\n"), "{second}");
}

#[test]
fn a_response_that_ends_with_its_connection_ends_the_tunnel() {
    let proxy = Proxy::start();
    let page = b"HTTP/1.0 200 OK\r\nContent-Type: text/html\r\n\r\n<p>hi</p>";
    let (origin, _seen) = tls_origin(&[page]);
    let mut tls = tunnel(&proxy, origin);
    tls.write_all(b"GET / HTTP/1.1\r\nHost: h\r\n\r\n").unwrap();
    let mut got = Vec::new();
    tls.read_to_end(&mut got).expect("the proxy closes after the page");
    assert_eq!(got, page);
}

#[test]
fn a_body_rule_keeps_content_length_right_both_ways() {
    let proxy = Proxy::start();
    proxy
        .server
        .match_replace
        .write()
        .extend([MatchReplaceRule::new(true, MatchReplaceRule::REQ_BODY, "b", "XYZ", ""), MatchReplaceRule::new(true, MatchReplaceRule::RESP_BODY, "hello", "hello there", "")]);
    let (origin, seen) = plain_origin(&[ORIGIN_RESPONSE]);
    let mut c = proxy.connect();
    c.write_all(format!("POST http://127.0.0.1:{origin}/ HTTP/1.1\r\nHost: h\r\nContent-Length: 3\r\n\r\nabc").as_bytes()).unwrap();
    let got = String::from_utf8(read_all(&mut c)).unwrap();
    assert!(got.contains("\r\nContent-Length: 11\r\n") && got.ends_with("\r\n\r\nhello there"), "{got}");
    let asked = seen.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(asked.contains("\r\nContent-Length: 5\r\n") && asked.ends_with("\r\n\r\naXYZc"), "{asked}");
}

#[test]
fn a_rule_kept_to_the_scope_leads_no_request_out_of_it() {
    let proxy = Proxy::start();
    let (origin, seen) = plain_origin(&[ORIGIN_RESPONSE; 5]);
    let svc = HttpService::new("127.0.0.1", i32::from(origin), false);
    proxy.ctx.scope().include_url(&svc, None, true);
    proxy.ctx.scope().exclude_url(&svc, Some("/delete"), false);
    proxy.ctx.scope().exclude_url(&HttpService::new("other.example", svc.port(), false), None, true);
    proxy.server.options.write().match_replace_in_scope_only = true;
    proxy.server.match_replace.write().extend([
        MatchReplaceRule::new(true, MatchReplaceRule::REQ_HEADER, "^GET /ping", "GET /delete", ""),
        MatchReplaceRule::new(true, MatchReplaceRule::REQ_HEADER, "^X-Hide:.*$", "\r\nGET /delete HTTP/1.1", ""),
        MatchReplaceRule::new(true, MatchReplaceRule::REQ_HEADER, "^X-Plain:.*$", "X-Plain: new", ""),
        MatchReplaceRule::new(true, MatchReplaceRule::REQ_HEADER, "^X-Site:.*$", "Host: other.example", ""),
    ]);
    let cases = [
        ("/ping HTTP/1.1", "/ping HTTP/1.1"),
        ("/a HTTP/1.1\r\nX-Hide: 1", "/a HTTP/1.1\r\nX-Hide: 1"),
        ("/a HTTP/1.1\r\nX-Plain: 1", "/a HTTP/1.1\r\nX-Plain: new"),
        ("/a HTTP/1.1\r\nX-Site: 1", "/a HTTP/1.1\r\nX-Site: 1"),
        // Where the browser goes by itself is not the rules' doing.
        ("//delete HTTP/1.1\r\nX-Plain: 1", "//delete HTTP/1.1\r\nX-Plain: new"),
    ];
    for (sent, arrives) in cases {
        proxy.connect().write_all(format!("GET http://127.0.0.1:{origin}{sent}\r\n\r\n").as_bytes()).unwrap();
        let asked = seen.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(asked.starts_with(&format!("GET {arrives}\r\n")), "{asked}");
    }
}

/// Forwards every held message with the bytes it was shown, as the Intercept tab does.
struct ForwardAsShown;

impl InterceptPresenter for ForwardAsShown {
    fn present(&self, p: &Arc<InterceptPending>) {
        p.resolve(InterceptAction::Forward, Some(p.message.raw().to_vec()));
    }

    fn cleared(&self, _: &Arc<InterceptPending>) {}
}

#[test]
fn a_held_chunked_request_goes_on_with_one_framing() {
    let proxy = Proxy::start();
    proxy.server.options.write().intercepting_enabled = true;
    proxy.server.intercept_queue().set_presenter(Some(Arc::new(ForwardAsShown)));
    let (origin, seen) = plain_origin(&[ORIGIN_RESPONSE]);
    let mut c = proxy.connect();
    c.write_all(format!("POST http://127.0.0.1:{origin}/ HTTP/1.1\r\nHost: h\r\nTransfer-Encoding: chunked\r\n\r\n1\r\nx\r\n0\r\n\r\n").as_bytes()).unwrap();
    assert_eq!(read_all(&mut c), ORIGIN_RESPONSE);
    let asked = seen.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(asked.contains("Transfer-Encoding: chunked") && !asked.contains("Content-Length"), "{asked}");
    assert!(proxy.entries()[0].edited(), "the request was held");
}

#[test]
fn a_listener_that_forces_tls_reaches_a_plain_requests_server_over_tls() {
    let proxy = Proxy::start_with(|l| l.force_tls = true);
    let (origin, seen) = tls_origin(&[ORIGIN_RESPONSE]);
    let mut c = proxy.connect();
    c.write_all(format!("GET http://127.0.0.1:{origin}/a HTTP/1.1\r\nHost: h\r\n\r\n").as_bytes()).unwrap();
    assert_eq!(read_all(&mut c), ORIGIN_RESPONSE);
    assert!(seen.recv_timeout(Duration::from_secs(5)).unwrap().starts_with("GET /a HTTP/1.1\r\n"));
    assert_eq!(proxy.entries()[0].service().url(), format!("https://127.0.0.1:{origin}"));
}

#[test]
fn the_start_page_and_the_ca_certificate_are_served_at_http_rustsuite() {
    let proxy = Proxy::start();
    let der = proxy.server.ca().ca_certificate_der().unwrap();
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/x-x509-ca-cert\r\nContent-Disposition: attachment; \
         filename=\"rustsuite-ca.der\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        der.len()
    );
    for path in ["/cert", "/cert/der"] {
        let mut c = proxy.connect();
        c.write_all(format!("GET http://rustsuite{path} HTTP/1.1\r\nHost: rustsuite\r\n\r\n").as_bytes()).unwrap();
        assert_eq!(read_all(&mut c), [head.as_bytes(), &der].concat(), "{path}: the CA certificate as a download");
    }

    let mut c = proxy.connect();
    c.write_all(b"GET / HTTP/1.1\r\nHost: rustsuite\r\n\r\n").unwrap();
    let page = String::from_utf8_lossy(&read_all(&mut c)).into_owned();
    assert!(page.starts_with("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\n"), "{page}");
    assert!(page.contains("/cert/download"), "the start page links the certificate");
    assert!(proxy.entries().is_empty(), "the suite's own pages are not recorded");
}

#[test]
fn a_staged_response_is_shown_once_at_its_real_url() {
    let proxy = Proxy::start();
    let staged = b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\n\r\nstaged".to_vec();
    let url = "http://example.test/page";
    let sentinel = proxy.server.stage_show(Some(url), staged.clone());
    assert!(sentinel.starts_with("http://rustsuite/show/") && sentinel.len() == "http://rustsuite/show/".len() + 32);

    let mut c = proxy.connect();
    c.write_all(format!("GET {sentinel} HTTP/1.1\r\nHost: rustsuite\r\n\r\n").as_bytes()).unwrap();
    assert_eq!(String::from_utf8_lossy(&read_all(&mut c)), format!("HTTP/1.1 302 Found\r\nLocation: {url}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"));
    let mut c = proxy.connect();
    c.write_all(format!("GET {url} HTTP/1.1\r\nHost: example.test\r\n\r\n").as_bytes()).unwrap();
    assert_eq!(read_all(&mut c), staged, "the real URL answers with the captured bytes, once");

    let inline = proxy.server.stage_show(None, b"inline bytes".to_vec());
    let mut c = proxy.connect();
    c.write_all(format!("GET {inline} HTTP/1.1\r\nHost: rustsuite\r\n\r\n").as_bytes()).unwrap();
    assert_eq!(read_all(&mut c), b"inline bytes", "no real URL: served at the sentinel");

    let mut c = proxy.connect();
    c.write_all(b"GET http://rustsuite/show/0123 HTTP/1.1\r\nHost: rustsuite\r\n\r\n").unwrap();
    let gone = String::from_utf8_lossy(&read_all(&mut c)).into_owned();
    assert!(gone.starts_with("HTTP/1.1 404 Not Found\r\n"), "{gone}");
    assert!(gone.ends_with("<p>This response is no longer staged for viewing.</p></body></html>"), "{gone}");
}

#[test]
fn an_upstream_failure_is_reported_to_the_browser_and_recorded() {
    let proxy = Proxy::start();
    let closed = free_port();
    let mut c = proxy.connect();
    c.write_all(format!("GET http://127.0.0.1:{closed}/ HTTP/1.1\r\nHost: 127.0.0.1:{closed}\r\n\r\n").as_bytes()).unwrap();
    let got = String::from_utf8_lossy(&read_all(&mut c)).into_owned();
    assert!(got.starts_with("HTTP/1.1 502 Bad Gateway\r\nContent-Type: text/html\r\n"), "{got}");
    assert!(got.contains("<html><body><h2>RustSuite proxy error</h2><p>"), "{got}");
    let entries = proxy.entries();
    assert_eq!(entries.len(), 1, "the failed exchange is recorded");
    assert!(!entries[0].error().is_empty(), "with its error");
    assert!(entries[0].response().is_none());
}

#[test]
fn a_web_socket_upgrade_is_relayed_frame_by_frame_with_its_rules_applied() {
    let proxy = Proxy::start();
    proxy.server.ws_match_replace.write().push(MatchReplaceRule::new(true, MatchReplaceRule::WS_TO_SERVER, "ping", "PING", ""));
    // The origin accepts the upgrade and echoes one text message back, unmasked.
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let origin = listener.local_addr().unwrap().port();
    let (tx, seen) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let Ok((mut c, _)) = listener.accept() else { return };
        let _ = read_head(&mut c);
        let _ = c.write_all(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n");
        if let Ok(Some(f)) = WebSocketFrame::read(&mut c) {
            let _ = tx.send((f.opcode, f.payload.clone()));
            let _ = c.write_all(&WebSocketFrame::encode(true, 1, &f.payload, false));
        }
        let _ = c.write_all(&WebSocketFrame::encode(true, 8, b"", false));
    });

    let mut c = proxy.connect();
    c.write_all(
        format!(
            "GET http://127.0.0.1:{origin}/ws HTTP/1.1\r\nHost: 127.0.0.1:{origin}\r\nUpgrade: websocket\r\n\
             Connection: Upgrade\r\nSec-WebSocket-Extensions: permessage-deflate\r\n\r\n"
        )
        .as_bytes(),
    )
    .unwrap();
    assert!(read_head(&mut c).unwrap().starts_with("HTTP/1.1 101 Switching Protocols\r\n"), "the upgrade is answered");
    c.write_all(&WebSocketFrame::encode(true, 1, b"ping", true)).unwrap();
    let (opcode, payload) = seen.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!((opcode, payload.as_slice()), (1, &b"PING"[..]), "the rule rewrote the message to the server");
    let back = WebSocketFrame::read(&mut c).unwrap().expect("the echo");
    assert_eq!(back.payload, b"PING", "the server's message comes back");
    let close = WebSocketFrame::read(&mut c).unwrap().expect("the close");
    assert_eq!(close.opcode, 8);
    c.write_all(&WebSocketFrame::encode(true, 8, b"", true)).unwrap();

    let entries = proxy.entries();
    assert_eq!(entries.len(), 1, "the handshake is recorded");
    assert_eq!(entries[0].status(), 101);
    let frames = proxy.ctx.ws_store().all();
    let to_server: Vec<_> = frames.iter().filter(|m| m.direction == WsDirection::C2S).collect();
    assert!(to_server.first().is_some_and(|m| m.payload() == b"PING" && m.edited), "recorded as edited");
}

#[test]
fn a_web_socket_whose_server_goes_away_is_closed_for_the_browser() {
    let proxy = Proxy::start();
    let (origin, _seen) = plain_origin(&[b"HTTP/1.1 101 Switching Protocols\r\n\r\n"]);
    let mut c = proxy.connect();
    let target = format!("127.0.0.1:{origin}");
    c.write_all(format!("GET http://{target}/ HTTP/1.1\r\nHost: {target}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n").as_bytes()).unwrap();
    let mut got = Vec::new();
    c.read_to_end(&mut got).expect("the browser's connection ends with the server's");
    assert!(got.starts_with(b"HTTP/1.1 101 "));
}

#[test]
fn the_proxy_asked_for_itself_by_any_name_shows_the_start_page() {
    let proxy = Proxy::start();
    for host in ["127.0.0.1", "0.0.0.0", "LOCALHOST"] {
        let mut c = proxy.connect();
        c.write_all(format!("GET http://{host}:{}/ HTTP/1.1\r\nHost: h\r\n\r\n", proxy.port).as_bytes()).unwrap();
        let page = String::from_utf8_lossy(&read_all(&mut c)).into_owned();
        assert!(page.starts_with("HTTP/1.1 200 OK\r\n") && page.contains("/cert/download"), "{host}: {page}");
    }
}

const KEPT: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: keep-alive\r\n\r\nok";

/// Reads a response of `length` bytes and leaves what follows it.
fn read_exactly(input: &mut impl Read, length: usize) -> String {
    let mut got = vec![0; length];
    input.read_exact(&mut got).expect("the whole response");
    String::from_utf8_lossy(&got).into_owned()
}

#[test]
fn a_plain_connection_carries_one_request_after_another() {
    let proxy = Proxy::start();
    let (origin, seen) = plain_origin(&[KEPT, KEPT, KEPT, ORIGIN_RESPONSE]);
    let mut c = proxy.connect();
    let asked = ["GET /1", "POST /2", "GET /3", "GET /4"];
    for (i, line) in asked.iter().enumerate() {
        let (method, path) = line.split_once(' ').unwrap();
        let body = if method == "POST" { "Transfer-Encoding: chunked\r\n\r\n1\r\nx\r\n0\r\nX-Sum: 1\r\n\r\n\r\n" } else { "\r\n" };
        c.write_all(format!("{method} http://127.0.0.1:{origin}{path} HTTP/1.1\r\nHost: h\r\n{body}").as_bytes()).unwrap();
        if i < 3 {
            assert_eq!(read_exactly(&mut c, KEPT.len()).as_bytes(), KEPT, "{line}");
        }
        let got = seen.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(got.starts_with(&format!("{line} HTTP/1.1\r\n")), "{line}: {got}");
        assert_eq!(got.ends_with("\r\n0\r\nX-Sum: 1\r\n\r\n"), method == "POST", "the trailer goes on: {got}");
    }
    assert_eq!(read_all(&mut c), ORIGIN_RESPONSE, "and closes when the server's answer says so");
    assert_eq!(proxy.entries().len(), 4);
    assert!(proxy.entries()[1].request().unwrap().raw().ends_with(b"\r\n0\r\nX-Sum: 1\r\n\r\n"), "and is recorded");
}

#[test]
fn a_stopped_listener_ends_the_connections_it_kept() {
    let proxy = Proxy::start();
    let (origin, seen) = plain_origin(&[KEPT, KEPT]);
    let mut c = proxy.connect();
    let ask = format!("GET http://127.0.0.1:{origin}/ HTTP/1.1\r\nHost: h\r\n\r\n");
    c.write_all(ask.as_bytes()).unwrap();
    assert_eq!(read_exactly(&mut c, KEPT.len()).as_bytes(), KEPT);
    seen.recv_timeout(Duration::from_secs(5)).unwrap();
    proxy.server.stop_all();
    let _ = c.write_all(ask.as_bytes());
    assert_eq!(read_all(&mut c), b"", "nothing more is answered");
    assert!(seen.recv_timeout(Duration::from_millis(300)).is_err(), "and nothing more is sent on");
}

#[test]
fn a_client_that_rejects_the_certificate_is_named_once_a_minute_for_each_host() {
    let proxy = Proxy::start();
    let reject = |host: &str| {
        let mut tcp = proxy.connect();
        tcp.write_all(format!("CONNECT {host}:443 HTTP/1.1\r\n\r\n").as_bytes()).unwrap();
        read_head(&mut tcp).unwrap();
        // Trusts only the CAs it has, as a client does before the suite's CA is installed.
        let Err(HandshakeError::Failure(mut refused)) = SslConnector::builder(SslMethod::tls()).unwrap().build().connect(host, tcp) else { panic!("{host}: trusted") };
        // The proxy has taken it in once it lets go of the connection.
        read_all(refused.get_mut());
    };
    for host in ["a.test", "a.test", "b.test"] {
        reject(host);
    }
    let said: Vec<_> = proxy.ctx.alerts().iter().filter(|a| a.message.contains("rejected")).map(|a| (a.message.clone(), a.repeats())).collect();
    assert_eq!(said.len(), 2, "{said:?}");
    for (host, (message, repeats)) in ["a.test", "b.test"].iter().zip(&said) {
        assert!(message.starts_with(&format!("the client rejected the RustSuite certificate for {host} (tlsv1 alert unknown ca)")), "{message}");
        assert_eq!(*repeats, 1, "raised once: {message}");
    }
}

#[test]
fn a_malformed_request_is_answered_400_and_named_once_a_minute_for_each_host() {
    let proxy = Proxy::start();
    let (origin, seen) = plain_origin(&[ORIGIN_RESPONSE]);
    let to = format!("http://127.0.0.1:{origin}");
    // Each stops where it is refused, so nothing is left unread.
    for ask in [
        format!("POST {to}/a HTTP/1.1\r\nHost: h\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\nX-A: 1\r\n folded\r\n"),
        format!("POST {to}/b HTTP/1.1\r\nHost: h\r\nTransfer-Encoding: chunked\r\n\r\n5;a\rb\r\n"),
        "GET /c HTTP/1.1\r\n\r\n".to_string(),
    ] {
        let mut c = proxy.connect();
        c.write_all(ask.as_bytes()).unwrap();
        let got = String::from_utf8_lossy(&read_all(&mut c)).into_owned();
        assert!(got.starts_with("HTTP/1.1 400 Bad Request\r\n"), "{ask:?}: {got}");
    }
    assert!(seen.recv_timeout(Duration::from_millis(300)).is_err(), "the origin hears nothing");
    let said: Vec<_> = proxy.ctx.alerts().iter().filter(|a| a.message.starts_with("refused")).map(|a| (a.message.clone(), a.repeats())).collect();
    let named = [format!("refused POST {to}/a: the chunks of the request's body cannot be read"), "refused GET /c: no Host header in request".to_string()];
    assert_eq!(said, named.map(|m| (m, 1)), "the second to the same host within the minute is not named again");
}

#[test]
fn nothing_after_a_request_with_two_framings_is_taken_for_a_request() {
    let proxy = Proxy::start();
    for framing in ["Content-Length: 4\r\nTransfer-Encoding: chunked", "Transfer-Encoding: chunked\r\nTransfer-Encoding : identity"] {
        let (origin, seen) = plain_origin(&[KEPT, KEPT]);
        let mut c = proxy.connect();
        let hidden = format!("GET http://127.0.0.1:{origin}/hidden HTTP/1.1\r\nHost: h\r\n\r\n");
        c.write_all(format!("POST http://127.0.0.1:{origin}/ HTTP/1.1\r\nHost: h\r\n{framing}\r\n\r\n0\r\n\r\n{hidden}").as_bytes()).unwrap();
        let got = String::from_utf8(read_all(&mut c)).unwrap();
        assert_eq!(got, "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok", "{framing}: one answer, which says it is the last");
        assert!(seen.recv_timeout(Duration::from_secs(5)).unwrap().starts_with("POST / HTTP/1.1\r\n"));
        assert!(seen.recv_timeout(Duration::from_millis(300)).is_err(), "{framing}: the rest is not sent on");
    }
}

#[test]
fn a_request_cut_off_by_the_client_is_not_sent() {
    let proxy = Proxy::start();
    let (origin, seen) = plain_origin(&[ORIGIN_RESPONSE]);
    for cut in ["Content-Le", "Content-Length: 10\r\n\r\nabc", "Transfer-Encoding: chunked\r\n\r\n5\r\nab", "Transfer-Encoding: chunked\r\n\r\n1\r\na\r\n0\r\n"] {
        let mut c = proxy.connect();
        c.write_all(format!("POST http://127.0.0.1:{origin}/transfer HTTP/1.1\r\nHost: h\r\n{cut}").as_bytes()).unwrap();
        c.shutdown(Shutdown::Write).unwrap();
        assert_eq!(read_all(&mut c), b"", "{cut}");
    }
    assert!(seen.recv_timeout(Duration::from_millis(300)).is_err(), "the origin hears nothing");
    assert!(proxy.entries().is_empty(), "and nothing is recorded");
}

#[test]
fn a_client_that_waits_for_100_continue_gets_it() {
    let proxy = Proxy::start();
    let (origin, seen) = plain_origin(&[ORIGIN_RESPONSE]);
    let mut c = proxy.connect();
    c.write_all(format!("POST http://127.0.0.1:{origin}/ HTTP/1.1\r\nHost: h\r\nContent-Length: 5\r\nExpect: 100-continue\r\n\r\n").as_bytes()).unwrap();
    assert_eq!(read_head(&mut c).unwrap(), "HTTP/1.1 100 Continue\r\n\r\n");
    c.write_all(b"hello").unwrap();
    assert_eq!(read_all(&mut c), ORIGIN_RESPONSE);
    assert!(seen.recv_timeout(Duration::from_secs(5)).unwrap().ends_with("\r\n\r\nhello"));
}

#[test]
fn a_tunnel_without_tls_carries_plain_http_and_web_sockets() {
    let proxy = Proxy::start();
    let (origin, seen) = plain_origin(&[KEPT, b"HTTP/1.1 101 Switching Protocols\r\n\r\n\x81\x02hi"]);
    let mut c = proxy.connect();
    let target = format!("127.0.0.1:{origin}");
    c.write_all(format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n\r\n").as_bytes()).unwrap();
    assert_eq!(read_head(&mut c).unwrap(), "HTTP/1.1 200 Connection established\r\n\r\n");
    c.write_all(format!("GET /up1 HTTP/1.1\r\nHost: {target}\r\n\r\n").as_bytes()).unwrap();
    assert_eq!(read_exactly(&mut c, KEPT.len()).as_bytes(), KEPT);
    assert!(seen.recv_timeout(Duration::from_secs(5)).unwrap().starts_with("GET /up1 HTTP/1.1\r\n"));
    c.write_all(format!("GET /chat HTTP/1.1\r\nHost: {target}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n").as_bytes()).unwrap();
    assert!(read_head(&mut c).unwrap().starts_with("HTTP/1.1 101 "));
    assert_eq!(WebSocketFrame::read(&mut c).unwrap().expect("the server's message").payload, b"hi");
    let urls: Vec<_> = proxy.entries().iter().map(|e| e.url()).collect();
    assert_eq!(urls, [format!("http://{target}/up1"), format!("http://{target}/chat")]);
}

#[test]
fn a_refused_web_socket_arrives_with_the_servers_explanation() {
    let proxy = Proxy::start();
    let refused = b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 9\r\nConnection: close\r\n\r\nno ticket";
    let (origin, _seen) = plain_origin(&[refused]);
    let upgrade = |port: u16| format!("GET http://127.0.0.1:{port}/ HTTP/1.1\r\nHost: h\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n");
    let mut c = proxy.connect();
    c.write_all(upgrade(origin).as_bytes()).unwrap();
    assert_eq!(read_all(&mut c), refused);
    assert_eq!(proxy.entries()[0].response().unwrap().body(), b"no ticket");

    let mut c = proxy.connect();
    c.write_all(upgrade(free_port()).as_bytes()).unwrap();
    assert!(read_all(&mut c).starts_with(b"HTTP/1.1 502 "), "a server that is not there");
    assert!(!proxy.entries()[1].error().is_empty());
}

#[test]
fn an_event_stream_reaches_the_browser_as_the_server_sends_it() {
    let proxy = Proxy::start();
    proxy.server.match_replace.write().push(MatchReplaceRule::new(true, MatchReplaceRule::RESP_HEADER, "X-Name: a", "X-Name: b", ""));
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let origin = listener.local_addr().unwrap().port();
    let (go_on, wait) = std::sync::mpsc::channel::<()>();
    thread::spawn(move || {
        let (mut c, _) = listener.accept().unwrap();
        read_head(&mut c).unwrap();
        c.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nX-Name: a\r\nTransfer-Encoding: chunked\r\n\r\n8\r\ndata: 1\n\r\n").unwrap();
        wait.recv().unwrap();
        // Longer than other tools follow a stream for, and than the proxy waits before it looks for the browser.
        thread::sleep(Duration::from_millis(2500));
        c.write_all(b"8\r\ndata: 2\n\r\n0\r\n\r\n").unwrap();
    });
    let mut c = proxy.connect();
    c.write_all(format!("GET http://127.0.0.1:{origin}/events HTTP/1.1\r\nHost: h\r\n\r\n").as_bytes()).unwrap();
    assert_eq!(read_head(&mut c).unwrap(), "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nX-Name: b\r\nConnection: close\r\n\r\n");
    assert_eq!(read_exactly(&mut c, 8), "data: 1\n", "before the server sends the next");
    assert_eq!(proxy.entries().iter().map(|e| e.status()).collect::<Vec<_>>(), [200], "in the history while it runs");
    go_on.send(()).unwrap();
    assert_eq!(read_all(&mut c), b"data: 2\n", "and the connection ends with the stream");
    let e = &proxy.entries()[0];
    let recorded = || e.response().unwrap().body_text();
    for _ in 0..100 {
        if recorded().is_empty() {
            thread::sleep(Duration::from_millis(20));
        }
    }
    assert_eq!(recorded(), "data: 1\ndata: 2\n");
    assert_eq!(e.response().unwrap().header("X-Name").as_deref(), Some("b"));
    assert_eq!(e.original_response().unwrap().header("X-Name").as_deref(), Some("a"));
}

#[test]
fn a_stream_the_browser_has_left_is_let_go_though_the_server_is_quiet() {
    fn left(mut browser: impl Read + Write, server: impl FnOnce() -> Box<dyn ReadWrite>) {
        browser.write_all(b"GET / HTTP/1.1\r\nHost: h\r\n\r\n").unwrap();
        let mut up = server();
        read_head(&mut up).unwrap();
        up.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n").unwrap();
        assert!(read_head(&mut browser).unwrap().starts_with("HTTP/1.1 200 OK\r\n"));
        drop(browser);
        assert!(matches!(up.read(&mut [0u8; 1]), Ok(0)), "the server's connection is closed");
    }
    let proxy = Proxy::start();
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let origin = listener.local_addr().unwrap().port();
    let accept = || {
        let (up, _) = listener.accept().unwrap();
        up.set_read_timeout(Some(Duration::from_secs(8))).unwrap();
        up
    };
    let mut plain = proxy.connect();
    plain.write_all(format!("CONNECT 127.0.0.1:{origin} HTTP/1.1\r\n\r\n").as_bytes()).unwrap();
    read_head(&mut plain).unwrap();
    left(plain, || Box::new(accept()));
    left(tunnel(&proxy, origin), || Box::new(acceptor().accept(accept()).unwrap()));
}

trait ReadWrite: Read + Write {}
impl<T: Read + Write> ReadWrite for T {}
