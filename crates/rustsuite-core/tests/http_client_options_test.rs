//! Redirects, cookies, connection reuse and streaming.

use parking_lot::Mutex;
use rustsuite_core::core::{Bytes, HttpClient, HttpClientOptions, HttpMessage, HttpMode, HttpService, Scope};
use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Kept connections are shared by the whole process, so the cases run one at a time.
static SERIAL: Mutex<()> = Mutex::new(());

type Reply = dyn Fn(&str, &mut TcpStream) -> io::Result<()> + Send + Sync;

/// A small server: each request is answered by `reply`, on a connection kept open between requests.
/// A reply that fails drops the connection.
struct Server {
    port: u16,
    connections: Arc<AtomicUsize>,
    requests: Arc<Mutex<Vec<String>>>,
    closed: Arc<AtomicBool>,
}

impl Server {
    fn new(reply: impl Fn(&str, &mut TcpStream) -> io::Result<()> + Send + Sync + 'static) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").expect("listen");
        let port = listener.local_addr().expect("address").port();
        let connections = Arc::new(AtomicUsize::new(0));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let closed = Arc::new(AtomicBool::new(false));
        let reply: Arc<Reply> = Arc::new(reply);
        let (c, r, x) = (Arc::clone(&connections), Arc::clone(&requests), Arc::clone(&closed));
        thread::spawn(move || {
            for conn in listener.incoming() {
                if x.load(Ordering::SeqCst) {
                    return;
                }
                let Ok(conn) = conn else { return };
                c.fetch_add(1, Ordering::SeqCst);
                let (reply, requests) = (Arc::clone(&reply), Arc::clone(&r));
                thread::spawn(move || serve(conn, &*reply, &requests));
            }
        });
        Server { port, connections, requests, closed }
    }

    fn service(&self) -> HttpService {
        HttpService::new("127.0.0.1", i32::from(self.port), false)
    }

    fn requests(&self) -> Vec<String> {
        self.requests.lock().clone()
    }
}

fn serve(mut c: TcpStream, reply: &Reply, requests: &Mutex<Vec<String>>) {
    loop {
        let mut sb = String::new();
        let mut one = [0u8; 1];
        loop {
            match c.read(&mut one) {
                Ok(1) => {
                    sb.push(char::from(one[0]));
                    if sb.ends_with("\r\n\r\n") {
                        break;
                    }
                }
                _ => return,
            }
        }
        requests.lock().push(sb.clone());
        if reply(&sb, &mut c).and_then(|_| c.flush()).is_err() {
            return;
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(("127.0.0.1", self.port));
    }
}

fn send(out: &mut TcpStream, text: &str) -> io::Result<()> {
    out.write_all(&Bytes::bytes(text))
}

fn get(path: &str) -> HttpMessage {
    HttpMessage::new(Bytes::bytes(&format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")))
}

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

const OK: &str = "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";

#[test]
fn line_endings_are_made_crlf_in_the_headers_and_the_body_is_left_alone() {
    let out = HttpClient::normalise_line_endings(&Bytes::bytes("POST / HTTP/1.1\nHost: a\r\nX: y\n\na\nb"));
    assert!("POST / HTTP/1.1\r\nHost: a\r\nX: y\r\n\r\na\nb" == Bytes::str(&out), "got {}", Bytes::str(&out).replace('\r', "<CR>").replace('\n', "<LF>"));
}

#[test]
fn a_redirects_cookies_are_carried_forward_over_the_requests_own() {
    let resp = HttpMessage::new(Bytes::bytes("HTTP/1.1 302 Found\r\nSet-Cookie: b=2; Path=/\r\nSet-Cookie: a=9\r\n\r\n"));
    assert!("a=9; c=3; b=2" == HttpClient::merge_cookies(Some("a=1; c=3"), &resp), "got {}", HttpClient::merge_cookies(Some("a=1; c=3"), &resp));
}

#[test]
fn the_redirect_filter_decides_which_redirects_are_followed() {
    let _serial = SERIAL.lock();
    let far = Server::new(|_, out| send(out, OK));
    let far_port = far.port;
    let near = Server::new(move |req, out| {
        if req.starts_with("GET /away") {
            send(out, &format!("HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{far_port}/\r\nContent-Length: 0\r\n\r\n"))
        } else if req.starts_with("GET /here") {
            send(out, "HTTP/1.1 302 Found\r\nLocation: /done\r\nSet-Cookie: sid=7\r\nContent-Length: 0\r\n\r\n")
        } else {
            send(out, OK)
        }
    });
    let mut opt = HttpClientOptions::new();
    opt.follow_redirects = true;
    opt.cookies_in_redirects = true;
    opt.redirect_filter = Some(Arc::new(|from: &HttpService, to: &HttpService| from.port() == to.port()));
    let away = HttpClient::new().send(&near.service(), &get("/away"), &opt);
    assert!(away.ok() && away.response.as_ref().unwrap().status_code() == 302 && away.redirects_followed == 0, "the off-site redirect is not followed");
    assert!(far.requests().is_empty(), "and the other server hears nothing");
    let here = HttpClient::new().send(&near.service(), &get("/here"), &opt);
    assert!(here.ok() && here.response.as_ref().unwrap().status_code() == 200 && here.redirects_followed == 1, "the on-site redirect is followed");
    let requests = near.requests();
    let last = &requests[requests.len() - 1];
    assert!(last.starts_with("GET /done") && last.contains("Cookie: sid=7"), "with the cookie it set: {last}");

    let scope = Scope::new();
    scope.include_url(&near.service(), None, true);
    scope.include_url(&far.service(), None, true);
    scope.exclude_url(&far.service(), Some("/"), false);
    scope.exclude_url(&near.service(), Some("/logout"), false);
    opt.redirect_filter = None;
    opt.redirect_scope = Some(Arc::new(scope));
    let typed = HttpMessage::new(b"GET /here HTTP/1.1\r\nX-A: 1\nHost: h\r\n\r\n".to_vec());
    assert_eq!(HttpClient::new().send(&near.service(), &typed, &opt).redirects_followed, 1, "however its lines end");
    assert_eq!(HttpClient::new().send(&near.service(), &get("/away"), &opt).redirects_followed, 0);
    assert!(far.requests().is_empty());
}

#[test]
fn a_redirect_is_judged_as_it_is_sent() {
    let _serial = SERIAL.lock();
    let far = Server::new(|_, out| send(out, OK));
    let to = format!("http://localhost:{}/ok /../logout", far.port);
    let near = Server::new(move |req, out| {
        let to = if req.contains("/away") { to.as_str() } else { "next" };
        if req.contains("/next") { send(out, OK) } else { send(out, &format!("HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\n\r\n")) }
    });
    let scope = Scope::new();
    let there = HttpService::new("localhost", i32::from(far.port), false);
    scope.include_url(&near.service(), None, true);
    scope.include_url(&there, None, true);
    scope.exclude_url(&there, Some("/logout"), false);
    let opt = HttpClientOptions { mode: HttpMode::Http2, mode_across_hosts: false, follow_redirects: true, redirect_scope: Some(Arc::new(scope)), ..HttpClientOptions::new() };
    assert_eq!(HttpClient::new().send(&near.service(), &get("/away"), &opt).redirects_followed, 0, "over HTTP/1, which another host gets");

    // Nor does a target without a slash make another host of a relative one.
    let target = format!("@127.0.0.1:{}/x", far.port);
    for mode in [HttpMode::Http1, HttpMode::Http2] {
        let opt = HttpClientOptions { mode, follow_redirects: true, ..HttpClientOptions::new() };
        assert_eq!(HttpClient::new().send(&near.service(), &get(&target), &opt).redirects_followed, 1);
    }
    assert!(far.requests().is_empty(), "{:?}", far.requests());
}

#[test]
fn connection_reuse_sends_a_second_request_down_the_first_connection() {
    let _serial = SERIAL.lock();
    let s = Server::new(|_, out| send(out, OK));
    let mut opt = HttpClientOptions::new();
    HttpClient::new().send(&s.service(), &get("/1"), &opt);
    HttpClient::new().send(&s.service(), &get("/2"), &opt);
    let n = s.connections.load(Ordering::SeqCst);
    assert!(n == 2, "without reuse each send connects, got {n}");
    opt.keep_alive = true;
    let a = HttpClient::new().send(&s.service(), &get("/3"), &opt);
    let b = HttpClient::new().send(&s.service(), &get("/4"), &opt);
    assert!(a.ok() && b.ok() && "ok" == Bytes::str(b.response.as_ref().unwrap().body()), "both answered");
    let n = s.connections.load(Ordering::SeqCst);
    assert!(n == 3, "with reuse the two share one, got {n}");
}

#[test]
fn a_kept_connection_the_server_has_dropped_is_replaced_not_reported() {
    let _serial = SERIAL.lock();
    let served = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&served);
    let s = Server::new(move |_, out| {
        send(out, OK)?;
        out.flush()?;
        if count.fetch_add(1, Ordering::SeqCst) + 1 == 1 {
            return Err(io::Error::other("drop the connection after the first reply"));
        }
        Ok(())
    });
    let mut opt = HttpClientOptions::new();
    opt.keep_alive = true;
    HttpClient::new().send(&s.service(), &get("/1"), &opt);
    thread::sleep(Duration::from_millis(150));
    let again = HttpClient::new().send(&s.service(), &get("/2"), &opt);
    assert!(again.ok(), "the second send succeeds: {}", again.error);
}

#[test]
fn a_streaming_response_is_returned_as_far_as_it_got_when_its_timeout_passes() {
    let _serial = SERIAL.lock();
    let s = Server::new(|_, out| {
        send(out, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\ndata: one\n\n")?;
        out.flush()?;
        thread::sleep(Duration::from_millis(5000));
        Ok(())
    });
    let mut opt = HttpClientOptions::new();
    opt.read_timeout_ms = 20_000;
    opt.stream_timeout_ms = 600;
    let t0 = now_ms();
    let r = HttpClient::new().send(&s.service(), &get("/events"), &opt);
    let took = now_ms() - t0;
    assert!(r.ok() && Bytes::str(r.response.as_ref().unwrap().body()).contains("data: one"), "the part that arrived is kept: {}", r.error);
    assert!((500..3000).contains(&took), "and it stopped at the timeout, took {took} ms");
}

#[test]
fn the_time_to_the_first_byte_is_told_apart_from_the_time_to_the_whole_response() {
    let _serial = SERIAL.lock();
    let s = Server::new(|_, out| {
        out.write_all(&Bytes::bytes("HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\n"))?;
        out.flush()?;
        thread::sleep(Duration::from_millis(400));
        out.write_all(&Bytes::bytes("body"))?;
        out.flush()
    });
    let before = now_ms();
    let r = HttpClient::new().send(&s.service(), &get("/slow"), &HttpClientOptions::new());
    assert!(r.ok() && "body" == Bytes::str(r.response.as_ref().unwrap().body()), "the response arrives whole: {}", r.error);
    assert!(r.sent_at >= before && r.sent_at <= now_ms(), "the sending time is noted");
    assert!(r.first_byte_millis >= 0 && r.first_byte_millis < 300, "the first byte came at once, after {} ms", r.first_byte_millis);
    assert!(r.millis >= 350, "and the whole took the server's pause, {} ms", r.millis);
}

/// A server of events that never end and never fall quiet.
fn endless_events() -> Server {
    Server::new(|_, out| {
        send(out, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n")?;
        loop {
            send(out, "data: one\n\n")?;
            thread::sleep(Duration::from_millis(20));
        }
    })
}

#[test]
fn a_stream_that_never_falls_quiet_stops_at_its_timeout_in_both_modes() {
    let _serial = SERIAL.lock();
    let s = endless_events();
    for mode in [HttpMode::Http1, HttpMode::Http2] {
        let opt = HttpClientOptions { mode, stream_timeout_ms: 600, ..HttpClientOptions::new() };
        let r = HttpClient::new().send(&s.service(), &get("/events"), &opt);
        assert!(r.ok() && r.response.as_ref().unwrap().body_text().contains("data: one"), "{mode}: {}", r.error);
        assert!((500..3000).contains(&r.millis), "{mode}: took {} ms", r.millis);
    }
}

#[test]
fn a_response_without_end_is_cut_where_the_options_say() {
    let _serial = SERIAL.lock();
    for head in ["Content-Length: 1000000000", "Transfer-Encoding: chunked", "X: y"] {
        let s = Server::new(move |_, out| {
            send(out, &format!("HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\n{head}\r\n\r\n"))?;
            loop {
                send(out, &format!("400\r\n{}\r\n", "a".repeat(0x400)))?;
            }
        });
        for mode in [HttpMode::Http1, HttpMode::Http2] {
            let opt = HttpClientOptions { mode, max_response_bytes: 100_000, ..HttpClientOptions::new() };
            let r = HttpClient::new().send(&s.service(), &get("/"), &opt);
            let length = r.response.as_ref().unwrap().body().len();
            assert!(r.ok() && (90_000..=100_000).contains(&length), "{mode} {head}: {length} {}", r.error);
        }
        assert_eq!(s.connections.load(Ordering::SeqCst), 2, "none is used again");
    }
}

#[test]
fn a_body_that_stalls_over_the_http2_client_is_a_timeout() {
    let _serial = SERIAL.lock();
    let s = Server::new(|_, out| {
        send(out, "HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\npart")?;
        out.flush()?;
        thread::sleep(Duration::from_secs(6));
        Ok(())
    });
    let opt = HttpClientOptions { mode: HttpMode::Http2, read_timeout_ms: 1000, ..HttpClientOptions::new() };
    let r = HttpClient::new().send(&s.service(), &get("/"), &opt);
    assert_eq!(r.error, "timeout");
    assert!(r.millis < 5000, "took {} ms", r.millis);
}

#[test]
fn the_http2_client_sends_template_characters_as_typed() {
    let _serial = SERIAL.lock();
    let s = Server::new(|_, out| send(out, OK));
    let opt = HttpClientOptions { mode: HttpMode::Http2, ..HttpClientOptions::new() };
    let r = HttpClient::new().send(&s.service(), &get("/a|b?q={{7*7}}"), &opt);
    assert!(r.ok(), "{}", r.error);
    assert_eq!(r.remote_ip, "127.0.0.1", "the address of the connection used");
    assert!(s.requests()[0].starts_with("GET /a|b?q={{7*7}} HTTP/1.1\r\n"), "{:?}", s.requests());

    // Nor does a target without a slash go on the host's name, where it would lead to another.
    let other = Server::new(|_, out| send(out, OK));
    let target = format!("@127.0.0.1:{}/x", other.port);
    assert!(HttpClient::new().send(&s.service(), &get(&target), &opt).ok());
    assert!(s.requests()[1].starts_with(&format!("GET /{target} HTTP/1.1\r\n")) && other.requests().is_empty(), "{:?}", s.requests());
}

#[test]
fn sends_at_the_same_time_keep_a_connection_each() {
    let _serial = SERIAL.lock();
    let both = Barrier::new(2);
    let s = Server::new(move |_, out| {
        both.wait(); // a reply goes out only once both requests are in
        send(out, OK)
    });
    let opt = HttpClientOptions { keep_alive: true, ..HttpClientOptions::new() };
    for _ in 0..2 {
        thread::scope(|t| {
            for _ in 0..2 {
                t.spawn(|| assert!(HttpClient::new().send(&s.service(), &get("/"), &opt).ok()));
            }
        });
    }
    assert_eq!(s.connections.load(Ordering::SeqCst), 2, "each round reuses the two connections of the first");
}

#[test]
fn a_request_the_server_is_slow_to_answer_is_not_sent_twice() {
    let _serial = SERIAL.lock();
    let s = Server::new(|req, out| {
        if req.starts_with("GET /slow") {
            thread::sleep(Duration::from_millis(1500));
        }
        send(out, OK)
    });
    let opt = HttpClientOptions { keep_alive: true, read_timeout_ms: 300, ..HttpClientOptions::new() };
    assert!(HttpClient::new().send(&s.service(), &get("/"), &opt).ok());
    assert_eq!(HttpClient::new().send(&s.service(), &get("/slow"), &opt).error, "timeout");
    assert_eq!(s.requests().len(), 2);
}

#[test]
fn a_connection_with_bytes_left_on_it_is_not_used_again() {
    let _serial = SERIAL.lock();
    for reply in [
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nok\r\nzz\r\nrest\r\n0\r\n\r\n", // not a chunk size
        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok, and more",
        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nContent-Length: 3\r\n\r\nok",
        "HTTP/1.1 200 OK\r\nContent-Length: 7\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nok\r\n0\r\n\r\n",
        "HTTP/1.1 200 OK\r\nContent-Length: 9\r\nTransfer-Encoding : chunked\r\n\r\n2\r\nok\r\n0\r\n",
    ] {
        let s = Server::new(move |_, out| send(out, reply));
        let opt = HttpClientOptions { keep_alive: true, ..HttpClientOptions::new() };
        for _ in 0..2 {
            let r = HttpClient::new().send(&s.service(), &get("/"), &opt);
            assert_eq!(r.response.map(|m| m.start_line()).as_deref(), Some("HTTP/1.1 200 OK"), "{reply}");
        }
        assert_eq!(s.connections.load(Ordering::SeqCst), 2, "{reply}");
    }
    let s = Server::new(|_, out| send(out, "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nok\r\n0\r\nX-Sum: 1\r\n\r\n"));
    let opt = HttpClientOptions { keep_alive: true, ..HttpClientOptions::new() };
    for _ in 0..2 {
        assert!(HttpClient::new().send(&s.service(), &get("/"), &opt).ok());
    }
    assert_eq!(s.connections.load(Ordering::SeqCst), 1, "trailers are part of the response");
}

#[test]
fn a_redirect_is_followed_to_the_target_as_the_server_wrote_it() {
    let _serial = SERIAL.lock();
    let s = Server::new(|req, out| match req.split(' ').nth(1) {
        Some("/dir/rooted") => send(out, "HTTP/1.1 302 Found\r\nLocation: /%7e/../a|b?q={{7*7}}#top\r\nContent-Length: 0\r\n\r\n"),
        Some("/dir/relative") => send(out, "HTTP/1.1 302 Found\r\nLocation: ../up?next=1\r\nContent-Length: 0\r\n\r\n"),
        Some("/dir/query") => send(out, "HTTP/1.1 302 Found\r\nLocation: ?page=2\r\nContent-Length: 0\r\n\r\n"),
        _ => send(out, OK),
    });
    let opt = HttpClientOptions { follow_redirects: true, ..HttpClientOptions::new() };
    for (from, to) in [("/dir/rooted", "/%7e/../a|b?q={{7*7}}"), ("/dir/relative", "/up?next=1"), ("/dir/query", "/dir/query?page=2")] {
        assert_eq!(HttpClient::new().send(&s.service(), &get(from), &opt).redirects_followed, 1, "{from}");
        let requests = s.requests();
        assert!(requests[requests.len() - 1].starts_with(&format!("GET {to} HTTP/1.1\r\n")), "{from}: {requests:?}");
    }
}

#[test]
fn a_connection_is_not_used_again_after_a_request_whose_end_is_in_doubt() {
    let _serial = SERIAL.lock();
    let s = Server::new(|_, out| send(out, OK));
    let opt = HttpClientOptions { keep_alive: true, ..HttpClientOptions::new() };
    let ends = ["Content-Length: 0\r\nContent-Length: 1\r\n\r\n", "Content-Length: 0\r\n\r\nGET /hidden", "Transfer-Encoding: chunked\r\n\r\n0\r\n\r\nGET /hidden"];
    for end in ends {
        let m = HttpMessage::new(Bytes::bytes(&format!("POST / HTTP/1.1\r\nHost: h\r\n{end}")));
        assert!(HttpClient::new().send(&s.service(), &m, &opt).ok(), "{end}");
    }
    assert!(HttpClient::new().send(&s.service(), &get("/"), &opt).ok());
    assert_eq!(s.connections.load(Ordering::SeqCst), ends.len() + 1);
}

#[test]
fn a_connection_that_changed_its_protocol_is_not_used_again() {
    let _serial = SERIAL.lock();
    let s = Server::new(|_, out| send(out, "HTTP/1.1 101 Switching Protocols\r\n\r\n"));
    let opt = HttpClientOptions { keep_alive: true, ..HttpClientOptions::new() };
    for _ in 0..2 {
        assert_eq!(HttpClient::new().send(&s.service(), &get("/"), &opt).response.map(|m| m.status_code()), Some(101));
    }
    assert_eq!(s.connections.load(Ordering::SeqCst), 2);
}

#[test]
fn the_response_after_an_interim_one_is_the_answer() {
    let _serial = SERIAL.lock();
    for interim in ["100 Continue", "102 Processing", "103 Early Hints"] {
        let s = Server::new(move |_, out| send(out, &format!("HTTP/1.1 {interim}\r\nLink: </a.css>\r\n\r\n{OK}")));
        let r = HttpClient::new().send(&s.service(), &get("/"), &HttpClientOptions::new());
        assert_eq!(r.response.map(|m| (m.status_code(), m.body_text())), Some((200, "ok".to_string())), "{interim}");
    }
}

#[test]
fn a_chunked_response_cut_short_shows_it_in_its_length() {
    let _serial = SERIAL.lock();
    for (cut, length) in [("5\r\nhello\r\n7\r\nwor", "12"), ("5\r\nhello\r\n", "6"), ("5\r\nhello\r\n0\r\n", "5")] {
        let s = Server::new(move |_, out| {
            send(out, &format!("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{cut}"))?;
            Err(io::Error::other("gone"))
        });
        let r = HttpClient::new().send(&s.service(), &get("/"), &HttpClientOptions::new());
        assert_eq!(r.response.and_then(|m| m.header("Content-Length")).as_deref(), Some(length), "{cut:?}");
    }
}

#[test]
fn a_response_that_goes_on_is_cut_after_the_time_the_options_give() {
    let _serial = SERIAL.lock();
    let s = Server::new(|_, out| {
        // The time before it begins does not count.
        thread::sleep(Duration::from_millis(800));
        send(out, "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n")?;
        loop {
            send(out, "1\r\na\r\n")?;
            thread::sleep(Duration::from_millis(20));
        }
    });
    for mode in [HttpMode::Http1, HttpMode::Http2] {
        let opt = HttpClientOptions { mode, max_response_ms: 600, ..HttpClientOptions::new() };
        let r = HttpClient::new().send(&s.service(), &get("/"), &opt);
        assert!(r.ok() && r.response.as_ref().unwrap().body_text().starts_with("aa"), "{mode}: {}", r.error);
        assert!((1300..4000).contains(&r.millis), "{mode}: took {} ms", r.millis);
    }
}
