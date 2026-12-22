use parking_lot::{Mutex, MutexGuard};
use rustsuite_core::core::{
    Bytes, HttpClient, HttpClientOptions, HttpClientResult, HttpMessage, HttpMode, HttpService, NetworkConfig, ProxyProvider, UpstreamProxy, UpstreamProxyType,
};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::thread;

#[test]
fn destination_host_matching_honours_globs_and_the_enabled_flag() {
    let mut p = UpstreamProxy::new();
    p.host = "127.0.0.1".into();
    p.port = 8080;
    p.host_pattern = "*.example.com".into();
    assert!(p.matches(&HttpService::new("api.example.com", 443, true)), "subdomain matches");
    for anywhere in ["*", "*example.com", "api.*"] {
        p.host_pattern = anywhere.into();
        assert!(p.matches(&HttpService::new("api.example.com", 443, true)), "{anywhere}");
    }
    assert!(!p.matches(&HttpService::new("example.org", 443, true)), "other host does not");
    p.enabled = false;
    assert!(!p.matches(&HttpService::new("api.example.com", 443, true)), "disabled never matches");
}

#[test]
fn an_http_proxy_rule_routes_the_request_through_a_connect_tunnel() {
    for mode in [HttpMode::Http1, HttpMode::Http2] {
        let proxy = Proxied::by(|s| {
            let _ = s.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n");
            read_head(s); // the tunnelled GET
            let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nhi");
        });
        let r = send("target.test", mode);
        assert!(r.ok(), "{mode}: response received through the proxy: {}", r.error);
        assert_eq!(r.response.as_ref().unwrap().body_text(), "hi", "{mode}: body came back through the tunnel");
        assert!(proxy.asked.lock().starts_with("CONNECT target.test:80"), "{mode}: proxy saw a CONNECT to the target");
    }
}

#[test]
fn a_server_is_asked_for_http2_through_the_proxy() {
    let proxy = Proxied::by(|s| {
        let _ = s.write_all(b"HTTP/1.1 502 Bad Gateway\r\n\r\n");
    });
    assert!(!NetworkConfig::speaks_http2(&HttpService::new("probed.test", 443, true)));
    assert!(proxy.asked.lock().starts_with("CONNECT probed.test:443"), "{}", proxy.asked.lock());
}

#[test]
fn a_connection_made_directly_is_not_used_once_there_is_a_proxy() {
    let direct = TcpListener::bind("127.0.0.1:0").expect("listen");
    let target = HttpService::new("127.0.0.1", i32::from(direct.local_addr().expect("address").port()), false);
    thread::spawn(move || {
        for mut s in direct.incoming().flatten() {
            thread::spawn(move || {
                while !read_head(&mut s).is_empty() {
                    let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\n\r\ndirect");
                }
            });
        }
    });
    let req = HttpMessage::new(Bytes::bytes("GET / HTTP/1.1\r\nHost: target.test\r\n\r\n"));
    for mode in [HttpMode::Http1, HttpMode::Http2] {
        let opt = HttpClientOptions { mode, keep_alive: true, ..HttpClientOptions::new() };
        {
            let _unproxied = TURN.lock();
            let r = HttpClient::new().send(&target, &req, &opt);
            assert_eq!(r.response.map(|m| m.body_text()).as_deref(), Some("direct"), "{mode}: {}", r.error);
        }
        let proxy = Proxied::by(|s| {
            let _ = s.write_all(b"HTTP/1.1 502 Bad Gateway\r\n\r\n");
        });
        assert!(!HttpClient::new().send(&target, &req, &opt).ok(), "{mode}: the proxy refused");
        assert!(proxy.asked.lock().starts_with("CONNECT 127.0.0.1:"), "{mode}");
    }
}

#[test]
fn a_proxy_that_never_answers_is_given_up_on() {
    let _proxy = Proxied::by(|s| {
        let _ = s.read(&mut [0u8; 1]); // until the client lets go
    });
    let req = HttpMessage::new(Bytes::bytes("GET / HTTP/1.1\r\nHost: target.test\r\n\r\n"));
    let opt = HttpClientOptions { connect_timeout_ms: 400, ..HttpClientOptions::new() };
    let r = HttpClient::new().send(&HttpService::new("target.test", 80, false), &req, &opt);
    assert_eq!(r.error, "timeout");
    assert!(r.millis < 5000, "took {} ms", r.millis);
}

#[test]
fn an_upstream_proxy_that_is_not_there_is_the_one_named() {
    let _turn = TURN.lock();
    let closed = TcpListener::bind("127.0.0.1:0").expect("listen").local_addr().expect("address").port();
    for (kind, host) in [(UpstreamProxyType::Http, "127.0.0.1"), (UpstreamProxyType::Socks, "127.0.0.1"), (UpstreamProxyType::Http, "[not an address]")] {
        let rule = UpstreamProxy { kind, host: host.into(), port: i32::from(closed), ..UpstreamProxy::new() };
        let provider: Arc<dyn ProxyProvider> = Arc::new(move |_: &HttpService| Some(rule.clone()));
        HttpClient::set_proxy_provider(Some(provider));
        let r = send("127.0.0.2", HttpMode::Http1);
        HttpClient::set_proxy_provider(None);
        assert_eq!(r.error, format!("failed to connect to the upstream proxy {host}:{closed}"), "{kind:?}");
    }
}

fn send(host: &str, mode: HttpMode) -> HttpClientResult {
    let req = HttpMessage::new(Bytes::bytes(&format!("GET / HTTP/1.1\r\nHost: {host}\r\n\r\n")));
    HttpClient::new().send(&HttpService::new(host, 80, false), &req, &HttpClientOptions { mode, ..HttpClientOptions::new() })
}

/// The upstream proxy is the process's own, so the cases that set one run one at a time.
static TURN: Mutex<()> = Mutex::new(());

/// While it lives, every send goes through a local proxy, which answers its one connection with
/// `answer` once it has read the CONNECT.
struct Proxied {
    asked: Arc<Mutex<String>>,
    _turn: MutexGuard<'static, ()>,
}

impl Proxied {
    fn by(answer: impl FnOnce(&mut TcpStream) + Send + 'static) -> Proxied {
        let turn = TURN.lock();
        let listener = TcpListener::bind("127.0.0.1:0").expect("listen");
        let rule =
            UpstreamProxy { kind: UpstreamProxyType::Http, host: "127.0.0.1".into(), port: i32::from(listener.local_addr().expect("address").port()), ..UpstreamProxy::new() };
        let asked = Arc::new(Mutex::new(String::new()));
        let seen = Arc::clone(&asked);
        thread::spawn(move || {
            let Ok((mut s, _)) = listener.accept() else { return };
            *seen.lock() = read_head(&mut s);
            answer(&mut s);
        });
        let provider: Arc<dyn ProxyProvider> = Arc::new(move |_: &HttpService| Some(rule.clone()));
        HttpClient::set_proxy_provider(Some(provider));
        Proxied { asked, _turn: turn }
    }
}

impl Drop for Proxied {
    fn drop(&mut self) {
        HttpClient::set_proxy_provider(None);
    }
}

fn read_head(input: &mut TcpStream) -> String {
    let mut sb = String::new();
    let mut state = 0;
    let mut one = [0u8; 1];
    while state < 4 && matches!(input.read(&mut one), Ok(1)) {
        let b = one[0];
        sb.push(char::from(b));
        if ((state == 0 || state == 2) && b == 13) || ((state == 1 || state == 3) && b == 10) {
            state += 1;
        } else {
            state = 0;
        }
    }
    sb
}
