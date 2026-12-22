//! Socket behaviours the HTTP client relies on that Winsock and BSD sockets document differently.

use rustsuite_core::core::{HttpClient, HttpService};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::mpsc;
use std::time::{Duration, Instant};

fn pair(read_timeout_ms: i32) -> (std::sync::Arc<rustsuite_core::core::ClientSocket>, std::net::TcpStream) {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let svc = HttpService::new("127.0.0.1", i32::from(server.local_addr().unwrap().port()), false);
    let sock = HttpClient::open_socket(&svc, 5000, read_timeout_ms).unwrap();
    (sock, server.accept().unwrap().0)
}

/// Winsock calls a socket's state indeterminate after a receive time-out; reads polled every 250 ms
/// must still see what comes after several of them.
#[test]
fn a_stream_is_read_on_through_its_time_outs_until_the_deadline() {
    let (sock, mut server) = pair(0);
    let writer = std::thread::spawn(move || {
        server.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\na").unwrap();
        std::thread::sleep(Duration::from_millis(800));
        server.write_all(b"b").unwrap();
        server
    });
    let began = Instant::now();
    let got = HttpClient::read_response_with(&mut &*sock, "GET", Some(&*sock), 1500, None, true, None).unwrap();
    assert!(got.ends_with(b"\r\n\r\nab"), "{}", String::from_utf8_lossy(&got));
    assert!(began.elapsed() >= Duration::from_millis(1400), "ends at the deadline, not at a time-out");
    drop(writer.join());
}

#[test]
fn closing_from_another_thread_ends_a_blocked_read() {
    let (sock, _server) = pair(0);
    let (tx, rx) = mpsc::channel();
    let reader = sock.clone();
    std::thread::spawn(move || {
        let mut buf = [0u8; 16];
        let _ = tx.send((&*reader).read(&mut buf).map_err(|e| e.kind()));
    });
    std::thread::sleep(Duration::from_millis(300));
    sock.close();
    let ended = rx.recv_timeout(Duration::from_secs(5)).expect("close woke the reader");
    assert!(matches!(ended, Ok(0) | Err(_)), "{ended:?}");
}
