//! The client side of TLS against a local OpenSSL server.

use openssl::nid::Nid;
use openssl::pkcs12::Pkcs12;
use openssl::pkey::PKey;
use openssl::ssl::{AlpnError, SslAcceptor, SslAcceptorBuilder, SslMethod, SslOptions, SslStream, SslVerifyMode, SslVersion};
use openssl::x509::X509;
use parking_lot::Mutex;
use rustsuite_core::core::{Bytes, HttpClient, HttpClientOptions, HttpMessage, HttpMode, HttpService, NetworkConfig, Settings};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::thread;

/// The startup TLS settings and the bound settings are the process's own, so the cases run one at a time.
static SERIAL: Mutex<()> = Mutex::new(());

/// Runs however the case ends.
struct Finally<F: FnMut()>(F);

impl<F: FnMut()> Drop for Finally<F> {
    fn drop(&mut self) {
        (self.0)();
    }
}

fn unbound() -> Finally<impl FnMut()> {
    Finally(|| NetworkConfig::bind(None))
}

fn startup(unblock: bool) {
    let s = Settings::in_memory();
    s.set_bool(NetworkConfig::TLS_UNBLOCK, unblock);
    NetworkConfig::apply_startup(&s);
}

/// The in-memory store is the process's own, so what an earlier case set is forgotten first.
fn bound() -> Arc<Settings> {
    let s = Arc::new(Settings::in_memory());
    for k in s.keys() {
        s.remove(&k);
    }
    NetworkConfig::bind(Some(Arc::clone(&s)));
    s
}

/// A TLS server on a local port with a self-signed certificate for localhost; each connection goes
/// to `answer`. Gives the port and the certificate (PEM).
fn server(setup: impl FnOnce(&mut SslAcceptorBuilder), answer: impl Fn(&mut SslStream<TcpStream>) + Send + 'static) -> (u16, String) {
    let ck = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).expect("certificate");
    let mut b = SslAcceptor::mozilla_intermediate_v5(SslMethod::tls()).expect("acceptor");
    b.set_certificate(&X509::from_der(ck.cert.der()).expect("certificate")).expect("certificate");
    b.set_private_key(&PKey::private_key_from_der(&ck.signing_key.serialize_der()).expect("key")).expect("key");
    setup(&mut b);
    let acceptor = b.build();
    let listener = TcpListener::bind("127.0.0.1:0").expect("listen");
    let port = listener.local_addr().expect("address").port();
    thread::spawn(move || {
        for tcp in listener.incoming().flatten() {
            if let Ok(mut s) = acceptor.accept(tcp) {
                answer(&mut s);
            }
        }
    });
    (port, ck.cert.pem())
}

/// Reads each connection's first bytes before `answer` has it.
fn plain_server(answer: impl Fn(&mut TcpStream) + Send + 'static) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("listen");
    let port = listener.local_addr().expect("address").port();
    thread::spawn(move || {
        for mut tcp in listener.incoming().flatten() {
            let _ = tcp.read(&mut [0u8; 4096]);
            answer(&mut tcp);
        }
    });
    port
}

fn reply(s: &mut SslStream<TcpStream>, body: &str) {
    let mut head = Vec::new();
    let mut one = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") && matches!(s.read(&mut one), Ok(1)) {
        head.push(one[0]);
    }
    let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes());
    let _ = s.shutdown();
}

fn negotiated(s: &SslStream<TcpStream>) -> String {
    format!("{} {}", s.ssl().version_str(), s.ssl().current_cipher().map_or("", |c| c.name()))
}

fn send(host: &str, port: u16, mode: HttpMode) -> (String, String) {
    let svc = HttpService::new(host, i32::from(port), true);
    let req = HttpMessage::new(Bytes::bytes(&format!("GET / HTTP/1.1\r\nHost: {host}\r\n\r\n")));
    let opt = HttpClientOptions { mode, connect_timeout_ms: 5000, read_timeout_ms: 5000, ..HttpClientOptions::new() };
    let r = HttpClient::new().send(&svc, &req, &opt);
    match r.response {
        Some(m) if r.ok() => (m.start_line(), m.body_text()),
        _ => (String::new(), r.error),
    }
}

fn temp_file(name: &str, data: &[u8]) -> PathBuf {
    let path = std::env::temp_dir().join(format!("rustsuite-tls-{}-{name}", std::process::id()));
    std::fs::write(&path, data).expect("written");
    path
}

#[test]
fn a_tls_1_2_server_is_reached_without_verification() {
    let _serial = SERIAL.lock();
    let _unbound = unbound();
    startup(false);
    let (port, _) = server(
        |b| {
            b.set_min_proto_version(Some(SslVersion::TLS1_2)).expect("min");
            b.set_max_proto_version(Some(SslVersion::TLS1_2)).expect("max");
        },
        |s| {
            let v = s.ssl().version_str();
            reply(s, v);
        },
    );
    assert_eq!(send("localhost", port, HttpMode::Http1).1, "TLSv1.2", "a self-signed certificate taken as it is");
}

fn tls10_server() -> u16 {
    server(
        |b| {
            b.set_security_level(0);
            b.clear_options(SslOptions::NO_TLSV1 | SslOptions::NO_TLSV1_1);
            b.set_min_proto_version(Some(SslVersion::TLS1)).expect("min");
            b.set_max_proto_version(Some(SslVersion::TLS1)).expect("max");
            b.set_cipher_list("DEFAULT:@SECLEVEL=0").expect("ciphers");
        },
        |s| {
            let v = s.ssl().version_str();
            reply(s, v);
        },
    )
    .0
}

#[test]
fn tls_1_0_is_spoken_once_the_blocked_algorithms_are_unblocked() {
    let _serial = SERIAL.lock();
    let _unbound = unbound();
    startup(true);
    assert_eq!(send("localhost", tls10_server(), HttpMode::Http1).1, "TLSv1");
}

#[test]
fn tls_1_0_is_refused_while_the_algorithms_stay_blocked() {
    let _serial = SERIAL.lock();
    let _unbound = unbound();
    startup(false);
    assert_eq!(send("localhost", tls10_server(), HttpMode::Http1).1, "TLS error: Received fatal alert: protocol_version");
}

#[test]
fn a_pkcs12_client_certificate_is_shown_to_a_server_that_asks_for_one() {
    let _serial = SERIAL.lock();
    let _unbound = unbound();
    startup(true);
    let key = rcgen::KeyPair::generate().expect("key");
    let mut params = rcgen::CertificateParams::new(Vec::<String>::new()).expect("params");
    params.distinguished_name.push(rcgen::DnType::CommonName, "suite client");
    let cert = params.self_signed(&key).expect("certificate");
    let p12 = Pkcs12::builder()
        .name("Client")
        .pkey(&PKey::private_key_from_der(&key.serialize_der()).expect("key"))
        .cert(&X509::from_der(cert.der()).expect("certificate"))
        .build2("secret")
        .expect("pkcs12");
    let file = temp_file("client.p12", &p12.to_der().expect("der"));
    let _gone = Finally({
        let file = file.clone();
        move || {
            let _ = std::fs::remove_file(&file);
        }
    });
    let path = file.to_string_lossy().to_string();
    assert_eq!(
        NetworkConfig::describe_client_certificate(&path, Some("secret")).expect("read"),
        ["client", "suite client", "suite client", "", "EC"].map(String::from),
        "the file reads as the settings page shows it"
    );

    let (port, _) = server(
        |b| b.set_verify_callback(SslVerifyMode::PEER | SslVerifyMode::FAIL_IF_NO_PEER_CERT, |_, _| true),
        |s| {
            let cn = s
                .ssl()
                .peer_certificate()
                .and_then(|c| c.subject_name().entries_by_nid(Nid::COMMONNAME).next().map(|e| String::from_utf8_lossy(e.data().as_slice()).to_string()))
                .unwrap_or_else(|| "none".to_string());
            reply(s, &cn);
        },
    );
    let s = bound();
    assert!(send("localhost", port, HttpMode::Http1).0.is_empty(), "no certificate, no exchange");
    s.set(NetworkConfig::TLS_CLIENT, &format!("true\tlocalhost\tPKCS12\tclient\tsuite client\tsuite client\t\tEC\t{path}\tsecret\n"));
    assert_eq!(send("localhost", port, HttpMode::Http1).1, "suite client", "the host's certificate was shown");
}

/// A minimal HTTP/2 answer on stream 1: the server's SETTINGS, an ACK of the
/// client's, then a 200 carrying `body` once the request's headers are in.
fn h2_answer(s: &mut SslStream<TcpStream>, body: &[u8]) {
    let mut preface = [0u8; 24];
    if s.read_exact(&mut preface).is_err() || &preface != b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n" {
        return;
    }
    let _ = s.write_all(&[0, 0, 0, 4, 0, 0, 0, 0, 0]);
    loop {
        let mut h = [0u8; 9];
        if s.read_exact(&mut h).is_err() {
            return;
        }
        let mut payload = vec![0u8; (usize::from(h[0]) << 16) | (usize::from(h[1]) << 8) | usize::from(h[2])];
        if s.read_exact(&mut payload).is_err() {
            return;
        }
        let (kind, flags) = (h[3], h[4]);
        if kind == 4 && flags & 1 == 0 {
            let _ = s.write_all(&[0, 0, 0, 4, 1, 0, 0, 0, 0]);
        }
        if kind == 1 && flags & 4 != 0 {
            break;
        }
    }
    // HEADERS with ":status: 200" (static table entry 8), then the body's DATA, which ends the stream.
    let mut out = vec![0, 0, 1, 1, 4, 0, 0, 0, 1, 0x88, 0, 0, body.len() as u8, 0, 1, 0, 0, 0, 1];
    out.extend_from_slice(body);
    let _ = s.write_all(&out);
    let _ = s.flush();
    // Kept open until the client lets go.
    let _ = s.read(&mut [0u8; 64]);
}

#[test]
fn http2_is_spoken_when_the_server_chooses_it_over_alpn() {
    let _serial = SERIAL.lock();
    let _unbound = unbound();
    startup(true);
    let (port, _) = server(
        |b| b.set_alpn_select_callback(|_, offered| openssl::ssl::select_next_proto(b"\x02h2", offered).ok_or(AlpnError::NOACK)),
        |s| {
            if s.ssl().selected_alpn_protocol() == Some(b"h2") {
                h2_answer(s, b"over h2");
            }
        },
    );
    let (start, body) = send("localhost", port, HttpMode::Http2);
    assert_eq!((start.as_str(), body.as_str()), ("HTTP/2 200", "over h2"), "{body}");
}

#[test]
fn verification_trusts_the_custom_authorities_and_checks_the_name() {
    let _serial = SERIAL.lock();
    let _unbound = unbound();
    startup(true);
    let (port, pem) = server(|_| {}, |s| reply(s, "trusted"));
    let ca = temp_file("ca.pem", pem.as_bytes());
    let _gone = Finally({
        let ca = ca.clone();
        move || {
            let _ = std::fs::remove_file(&ca);
        }
    });
    let s = bound();
    s.set_bool(NetworkConfig::TLS_VERIFY, true);
    assert_eq!(
        send("localhost", port, HttpMode::Http1).1,
        "TLS error: PKIX path building failed: unable to find valid certification path to requested target",
        "an authority nobody trusts"
    );
    s.set(NetworkConfig::TLS_CA, &format!("server\t{}\n", ca.to_string_lossy()));
    assert_eq!(send("localhost", port, HttpMode::Http1).1, "trusted", "the custom authority is trusted");
    assert_eq!(send("127.0.0.1", port, HttpMode::Http1).1, "TLS error: No subject alternative names matching IP address 127.0.0.1 found", "the certificate names localhost alone");
}

#[test]
fn custom_protocols_and_ciphers_are_the_ones_offered() {
    let _serial = SERIAL.lock();
    let _unbound = unbound();
    startup(true);
    let (port, _) = server(
        |b| b.set_cipher_list("DEFAULT").expect("ciphers"),
        |s| {
            let n = negotiated(s);
            reply(s, &n);
        },
    );
    let s = bound();
    assert!(send("localhost", port, HttpMode::Http1).1.starts_with("TLSv1.3 "), "all of them: the newest is chosen");
    s.set(NetworkConfig::TLS_PROTOCOLS, "custom");
    s.set(NetworkConfig::TLS_CUSTOM_PROTOCOLS, "TLSv1.2");
    s.set(NetworkConfig::TLS_CUSTOM_CIPHERS, "TLS_ECDHE_ECDSA_WITH_AES_128_CBC_SHA, TLS_AES_128_GCM_SHA256");
    assert_eq!(send("localhost", port, HttpMode::Http1).1, "TLSv1.2 ECDHE-ECDSA-AES128-SHA");
    s.set(NetworkConfig::TLS_CUSTOM_PROTOCOLS, "TLSv1.2,TLSv1.3");
    s.set(NetworkConfig::TLS_CUSTOM_CIPHERS, "TLS_ECDHE_ECDSA_WITH_AES_128_CBC_SHA");
    assert_eq!(send("localhost", port, HttpMode::Http1).1, "TLSv1.2 ECDHE-ECDSA-AES128-SHA", "no TLS 1.3 suite chosen, so TLS 1.3 is not offered");
}

#[test]
fn a_server_that_hangs_up_or_does_not_speak_tls_is_reported_as_such() {
    let _serial = SERIAL.lock();
    let _unbound = unbound();
    let hangs_up = plain_server(|_| {});
    assert_eq!(send("localhost", hangs_up, HttpMode::Http1).1, "TLS error: Remote host terminated the handshake");
    let plain = plain_server(|tcp| {
        let _ = tcp.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n");
    });
    assert_eq!(send("localhost", plain, HttpMode::Http1).1, "TLS error: Unsupported or unrecognized SSL message");
}

#[test]
fn what_the_library_speaks_is_listed_newest_first() {
    let [protocols, ciphers] = NetworkConfig::supported();
    assert_eq!(&protocols[..2], ["TLSv1.3", "TLSv1.2"]);
    assert!(NetworkConfig::has(&protocols, "TLSv1"), "TLS 1.0 is there to unblock");
    assert_eq!(&ciphers[..3], ["TLS_AES_256_GCM_SHA384", "TLS_AES_128_GCM_SHA256", "TLS_CHACHA20_POLY1305_SHA256"]);
    assert!(NetworkConfig::has(&ciphers, "TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256") && NetworkConfig::has(&ciphers, "SSL_RSA_WITH_NULL_SHA"));
    assert!(!ciphers.iter().any(|c| c.contains("_SCSV")), "never a signalling suite");
}
