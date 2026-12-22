use parking_lot::Mutex;
use rustsuite_core::core::{Bytes, HttpClient, HttpClientOptions, HttpMessage, HttpMode, HttpService, InetAddress, NetworkConfig, Settings, UpstreamProxyType};
use std::io::{Cursor, Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicI32, Ordering};
use std::thread;

/// The bound network settings are the process's own, so the cases run one at a time.
static SERIAL: Mutex<()> = Mutex::new(());

/// Runs however the case ends.
struct Finally<F: FnMut()>(F);

impl<F: FnMut()> Drop for Finally<F> {
    fn drop(&mut self) {
        (self.0)();
    }
}

fn settings() -> Arc<Settings> {
    Arc::new(Settings::in_memory())
}

fn response(head: &str, body: &str) -> HttpMessage {
    HttpMessage::new(Bytes::bytes(&format!("{head}\r\nContent-Length: {}\r\n\r\n{body}", body.len())))
}

#[test]
fn a_hostname_override_gives_the_address_and_keeps_the_name() {
    let _serial = SERIAL.lock();
    let rows = "true\tapp.test\t10.1.2.3\nfalse\toff.test\t10.9.9.9\ntrue\tbad.test\tnot-an-ip.example\n";
    let ip = |rows: &str, host: &str| NetworkConfig::override_ip(rows, host).map(|r| r.map(|ip| ip.to_string()).ok());
    assert!(ip(rows, "APP.test") == Some(Some("10.1.2.3".into())), "matched whatever the case");
    assert!(ip(rows, "off.test").is_none(), "a disabled row is ignored");
    assert!(ip(rows, "bad.test") == Some(None), "only a literal address is taken");
    assert!(ip(rows, "other.test").is_none(), "no row, no override");
    let odd = "true\ta.test\t999.1.1.1\ntrue\tb.test\t10.0.0\ntrue\tc.test\t[::1]\ntrue\td.test\tfe80::1%en0\n";
    let of = |host| ip(odd, host).flatten();
    assert_eq!((of("a.test"), of("b.test")), (None, None), "digits and dots that are no address");
    assert_eq!((of("c.test").as_deref(), of("d.test").as_deref()), (Some("::1"), Some("fe80::1")), "without the brackets and the zone");
    let s = settings();
    let _finally = Finally({
        let s = Arc::clone(&s);
        move || {
            s.remove(NetworkConfig::DNS_OVERRIDES);
            NetworkConfig::bind(None);
        }
    });
    s.set(NetworkConfig::DNS_OVERRIDES, rows);
    NetworkConfig::bind(Some(Arc::clone(&s)));
    let a = NetworkConfig::resolve("app.test").expect("resolved");
    assert!("10.1.2.3" == a.host_address() && "app.test" == a.host_name(), "{a}");
}

#[test]
fn a_stored_override_that_is_not_an_ip_fails_rather_than_reach_the_host() {
    let _serial = SERIAL.lock();
    let s = settings();
    let _finally = Finally({
        let s = Arc::clone(&s);
        move || {
            s.remove(NetworkConfig::DNS_OVERRIDES);
            NetworkConfig::bind(None);
        }
    });
    NetworkConfig::bind(Some(Arc::clone(&s)));
    for address in ["staging-box", "999.1.1.1"] {
        s.set(NetworkConfig::DNS_OVERRIDES, &format!("true\tlocalhost\t{address}\n"));
        let said = format!("Requests to localhost fail: its hostname override address '{address}' is not an IP address");
        assert_eq!(NetworkConfig::resolve("localhost").map_err(|e| e.to_string()), Err(said));
    }
    s.set(NetworkConfig::DNS_OVERRIDES, "true\tlocalhost\n");
    assert!(NetworkConfig::resolve("localhost").is_err(), "nor does a row with no address");
}

#[test]
fn the_preferred_address_family_comes_first_when_there_is_one() {
    let _serial = SERIAL.lock();
    let v4 = InetAddress::by_name("192.0.2.1").expect("v4");
    let v6 = InetAddress::by_name("2001:db8::1").expect("v6");
    let both = [v6.clone(), v4.clone()];
    assert!(NetworkConfig::prefer(&both, "ipv4") == Some(v4.clone()), "IPv4 preferred");
    assert!(NetworkConfig::prefer(&both, "ipv6") == Some(v6.clone()), "IPv6 preferred");
    assert!(NetworkConfig::prefer(&both, "system") == Some(v6.clone()), "the system's order otherwise");
    assert!(NetworkConfig::prefer(std::slice::from_ref(&v6), "ipv4") == Some(v6.clone()), "none of the family: the first there is");
}

#[test]
fn the_socks_proxy_is_used_unless_switched_off_or_the_host_bypasses_it() {
    let _serial = SERIAL.lock();
    let s = settings();
    let _finally = Finally({
        let s = Arc::clone(&s);
        move || {
            for k in [
                NetworkConfig::SOCKS_HOST,
                NetworkConfig::SOCKS_PORT,
                NetworkConfig::SOCKS_ON,
                NetworkConfig::SOCKS_BYPASS,
                NetworkConfig::SOCKS_USER,
                NetworkConfig::SOCKS_PASSWORD,
            ] {
                s.remove(k);
            }
            NetworkConfig::bind(None);
        }
    });
    NetworkConfig::bind(Some(Arc::clone(&s)));
    s.set(NetworkConfig::SOCKS_HOST, "127.0.0.1");
    s.set(NetworkConfig::SOCKS_PORT, "9050");
    assert!(NetworkConfig::socks_for("a.test").is_none(), "off");
    s.set_bool(NetworkConfig::SOCKS_ON, true);
    let p = NetworkConfig::socks_for("a.test");
    assert!(p.is_some_and(|p| p.kind == UpstreamProxyType::Socks && p.port == 9050), "on");
    s.set(NetworkConfig::SOCKS_BYPASS, "*.internal.test\nlocalhost\n");
    assert!(NetworkConfig::socks_for("db.internal.test").is_none() && NetworkConfig::socks_for("localhost").is_none(), "bypassed");
    assert!(NetworkConfig::socks_for("a.test").is_some(), "others still go through it");
    assert!(NetworkConfig::socks_login(Some("127.0.0.1")).is_none(), "no login without a username");
    s.set(NetworkConfig::SOCKS_USER, "u");
    s.set(NetworkConfig::SOCKS_PASSWORD, "p");
    assert!(NetworkConfig::socks_login(Some("127.0.0.1")).is_some() && NetworkConfig::socks_login(Some("elsewhere.test")).is_none(), "the login goes to the configured proxy only");
}

#[test]
fn custom_protocols_and_ciphers_are_the_chosen_ones_that_the_runtime_supports() {
    let _serial = SERIAL.lock();
    let supported = ["SSLv2Hello", "TLSv1.2", "TLSv1.3", "TLS_EMPTY_RENEGOTIATION_INFO_SCSV"];
    let all = NetworkConfig::usable(&supported, None);
    assert!(all.len() == 2 && NetworkConfig::has(&all, "TLSv1.2") && NetworkConfig::has(&all, "TLSv1.3"), "all usable ones");
    let one = NetworkConfig::usable(&supported, Some("TLSv1.3, TLSv9"));
    assert!(one.len() == 1 && one[0] == "TLSv1.3", "only what is both chosen and supported");
}

#[test]
fn a_client_certificate_row_is_picked_by_host_first_match_first() {
    let _serial = SERIAL.lock();
    let rows = "true\t*.corp.test\tPKCS12\ta\ts\ti\t\tRSA\t/x/one.p12\tpw\n".to_string()
        + "false\t*\tPKCS12\ta\ts\ti\t\tRSA\t/x/off.p12\tpw\n"
        + "true\t\tPKCS12\ta\ts\ti\t\tRSA\t/x/any.p12\tpw\n";
    assert!(NetworkConfig::client_row(&rows, "app.corp.test").is_some_and(|r| r[8] == "/x/one.p12"), "the host's own row");
    assert!(NetworkConfig::client_row(&rows, "other.test").is_some_and(|r| r[8] == "/x/any.p12"), "a row with no host serves every host");
    assert!(NetworkConfig::client_row("", "other.test").is_none(), "no rows");
}

#[test]
fn a_redirect_is_followed_only_if_its_kind_is_allowed() {
    let _serial = SERIAL.lock();
    let s = settings();
    let keys = ["http.redirect.3xx", "http.redirect.anyLocation", "http.redirect.refreshHeader", "http.redirect.metaRefresh", "http.redirect.javascript"];
    let found = response("HTTP/1.1 302 Found\r\nLocation: /next", "");
    let created = response("HTTP/1.1 201 Created\r\nLocation: /made", "");
    let header = response("HTTP/1.1 200 OK\r\nRefresh: 0; url=/by-header", "");
    let meta = response("HTTP/1.1 200 OK\r\nContent-Type: text/html", "<html><head><meta http-equiv=\"refresh\" content=\"0;URL='/by-meta?a=1&amp;b=2'\"></head></html>");
    let script = response("HTTP/1.1 200 OK\r\nContent-Type: text/html", "<script>window.location.href = '/by-script';</script>");
    let json = response("HTTP/1.1 200 OK\r\nContent-Type: application/json", "{\"x\":\"location = '/not-a-page'\"}");
    let _finally = Finally({
        let s = Arc::clone(&s);
        move || {
            for k in keys {
                s.remove(k);
            }
            NetworkConfig::bind(None);
        }
    });
    NetworkConfig::bind(Some(Arc::clone(&s)));
    let target = NetworkConfig::redirect_target;
    assert!(target(&found).as_deref() == Some("/next"), "3xx with Location, on by default");
    assert!(target(&created).is_none(), "any status with Location, off by default");
    assert!(target(&header).as_deref() == Some("/by-header"), "Refresh header, on by default");
    assert!(target(&meta).as_deref() == Some("/by-meta?a=1&b=2"), "meta refresh, on by default: {:?}", target(&meta));
    assert!(target(&script).is_none(), "JavaScript-driven, off by default");
    s.set_bool("http.redirect.javascript", true);
    s.set_bool("http.redirect.anyLocation", true);
    assert!(target(&script).as_deref() == Some("/by-script"), "JavaScript-driven once allowed");
    assert!(target(&json).is_none(), "but only in a page");
    assert!(target(&created).as_deref() == Some("/made"), "any status once allowed");
    s.set_bool("http.redirect.3xx", false);
    s.set_bool("http.redirect.anyLocation", false);
    s.set_bool("http.redirect.refreshHeader", false);
    s.set_bool("http.redirect.metaRefresh", false);
    assert!(target(&found).is_none() && target(&header).is_none() && target(&meta).is_none(), "each kind can be switched off");
}

#[test]
fn a_100_continue_is_passed_over_for_the_response_that_follows_it() {
    let _serial = SERIAL.lock();
    let server = TcpListener::bind("127.0.0.1:0").expect("listen");
    let port = server.local_addr().expect("address").port();
    thread::spawn(move || {
        if let Ok((mut c, _)) = server.accept() {
            let _ = c.read(&mut [0u8; 2048]);
            let _ = c.write_all(b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok");
            let _ = c.flush();
        }
    });
    let req = HttpMessage::new(b"POST / HTTP/1.1\r\nHost: x\r\nExpect: 100-continue\r\nContent-Length: 1\r\n\r\na".to_vec());
    let r = HttpClient::new().send(&HttpService::new("127.0.0.1", i32::from(port), false), &req, &HttpClientOptions::new());
    assert!(r.ok() && r.response.as_ref().unwrap().status_code() == 200, "the real response: {}", r.error);
    assert!(r.interim.as_ref().is_some_and(|i| Bytes::str(i).starts_with("HTTP/1.1 100")), "and the interim one is kept beside it");
}

#[test]
fn verification_is_off_unless_asked_for_and_then_uses_a_checking_context() {
    let _serial = SERIAL.lock();
    let s = settings();
    let _finally = Finally({
        let s = Arc::clone(&s);
        move || {
            s.remove(NetworkConfig::TLS_VERIFY);
            NetworkConfig::bind(None);
        }
    });
    NetworkConfig::bind(Some(Arc::clone(&s)));
    assert!(!NetworkConfig::verifies() && !NetworkConfig::special("a.test"), "off by default, as the reference");
    let open = NetworkConfig::context("a.test").expect("context");
    s.set_bool(NetworkConfig::TLS_VERIFY, true);
    let checking = NetworkConfig::context("a.test").expect("context");
    assert!(NetworkConfig::verifies() && NetworkConfig::special("a.test") && !Arc::ptr_eq(&checking, &open), "a context of its own when verifying");
}

#[test]
fn a_streaming_response_loses_its_chunk_sizes_unless_asked_to_keep_them() {
    let _serial = SERIAL.lock();
    let wire = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n3\r\nabc\r\n0\r\nX-Sum: 1\r\n\r\n";
    let s = settings();
    NetworkConfig::bind(Some(Arc::clone(&s)));
    let _finally = Finally({
        let s = Arc::clone(&s);
        // The shared store would keep a stream's sizes for the next case.
        move || {
            s.remove("http.streaming.stripChunked");
            NetworkConfig::bind(None);
        }
    });
    let read = || HttpClient::read_response_with(&mut Cursor::new(Bytes::bytes(wire)), "GET", None, -1, Some(&mut [false; 2]), true, None).expect("read");
    let plain = HttpMessage::new(read());
    assert_eq!(plain.body_text(), "helloabc", "sizes gone");
    assert!(plain.header("Transfer-Encoding").is_none(), "no longer chunked");
    s.set_bool("http.streaming.stripChunked", false);
    let framed = HttpMessage::new(read());
    assert_eq!(framed.body_text(), "5\r\nhello\r\n3\r\nabc\r\n0\r\nX-Sum: 1\r\n\r\n", "as the server sent it");
    assert_eq!(framed.header("Transfer-Encoding").as_deref(), Some("chunked"), "still chunked");
}

#[test]
fn a_new_request_starts_on_http2_only_when_asked_over_tls_to_a_server_that_speaks_it() {
    let _serial = SERIAL.lock();
    assert_eq!(NetworkConfig::default_mode_with(true, true, true), HttpMode::Http2, "all three");
    assert_eq!(NetworkConfig::default_mode_with(false, true, true), HttpMode::Http1, "setting off");
    assert_eq!(NetworkConfig::default_mode_with(true, false, true), HttpMode::Http1, "plain HTTP");
    assert_eq!(NetworkConfig::default_mode_with(true, true, false), HttpMode::Http1, "server is HTTP/1 only");
}

#[test]
fn the_server_is_asked_once_and_the_answer_kept() {
    let _serial = SERIAL.lock();
    let asked = Arc::new(AtomicI32::new(0));
    let counter = Arc::clone(&asked);
    NetworkConfig::set_http2_probe(Some(Arc::new(move |svc: &HttpService| {
        counter.fetch_add(1, Ordering::SeqCst);
        svc.host() == "h2.test"
    })));
    let _finally = Finally(|| NetworkConfig::set_http2_probe(None));
    let two = HttpService::new("h2.test", 443, true);
    let one = HttpService::new("h1.test", 443, true);
    assert!(NetworkConfig::speaks_http2(&two) && NetworkConfig::speaks_http2(&two), "speaks it");
    assert!(!NetworkConfig::speaks_http2(&one), "does not");
    assert_eq!(asked.load(Ordering::SeqCst), 2, "one handshake a server");
    assert!(!NetworkConfig::speaks_http2(&HttpService::new("h2.test", 80, false)), "plain HTTP is never asked");
    assert_eq!(asked.load(Ordering::SeqCst), 2, "still two");
}
