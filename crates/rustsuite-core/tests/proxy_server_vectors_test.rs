//! Golden vectors: exact bytes in, exact bytes out.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use openssl::nid::Nid;
use openssl::x509::X509;
use rustsuite_core::core::{HttpMessage, NetworkConfig, Settings, SuiteContext};
use rustsuite_core::proxy::{CertificateAuthority, ProxyListener, ProxyListenerCert, ProxyOptions, ProxyServer};
use x509_parser::prelude::{FromDer, X509Certificate};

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
    let dir = TempDir::new("ot-proxy-vectors");
    (ProxyServer::new(&SuiteContext::new(), dir.path()).expect("proxy server"), dir)
}

#[test]
fn b6_listener_labels() {
    let mut l = ProxyListener::new(8080);
    assert_eq!(l.interface_label(), "127.0.0.1:8080");
    assert_eq!(l.redirect_label(), "");
    assert_eq!(l.cert_label(), "Per-host");
    assert_eq!(l.tls_label(), "Default");
    l.redirect_host = "r.test".into();
    l.redirect_port = 81;
    l.cert = ProxyListenerCert::SpecificHostname;
    l.tls_protocols = "TLSv1.3".into();
    assert_eq!(l.redirect_label(), "r.test:81");
    assert_eq!(l.cert_label(), "Specific hostname", "the hostname is blank");
    assert_eq!(l.tls_label(), "TLSv1.3");
    l.cert_hostname = "fixed.test".into();
    assert_eq!(l.cert_label(), "fixed.test");
}

#[test]
fn b8_supported_encodings() {
    for (input, output) in [
        ("", ""),
        (" ", ""),
        ("GZIP", "GZIP"),
        ("br;q=1, X-GZIP ,deflate", "X-GZIP, deflate"),
        ("identity;q=0", "identity;q=0"),
        ("gzip, deflate, br, zstd", "gzip, deflate"),
        ("br", ""),
        ("gzip;q=0.8, identity", "gzip;q=0.8, identity"),
    ] {
        assert_eq!(ProxyServer::supported_encodings(input), output, "{input:?}");
    }
}

#[test]
fn b9_tidy_trailing_newlines() {
    let cases: [(&[u8], &[u8]); 4] = [
        (b"POST / HTTP/1.1\r\n\r\nx\n\r\n\r", b"POST / HTTP/1.1\r\n\r\nx"),
        (b"POST /x HTTP/1.1\r\nHost: h\r\n\r\na=1\r\n\r\n\r\n", b"POST /x HTTP/1.1\r\nHost: h\r\n\r\na=1"),
        (b"GET / HTTP/1.1\r\nHost: h\r\n\r\n", b"GET / HTTP/1.1\r\nHost: h\r\n\r\n"),
        (b"not a message", b"not a message"),
    ];
    for (input, output) in cases {
        assert_eq!(ProxyServer::tidy_trailing_newlines(input), output, "{:?}", String::from_utf8_lossy(input));
    }
}

const FORM: &str = "<form onsubmit=\"return v()\" action='https://x/a'><input type=hidden name=a disabled maxlength=5><input \
                    type='hidden' disabled=\"disabled\" maxlength=\"10\"><object data=x>y</object><embed src=z><script>\
                    alert(1)</script><a href=https://q onclick=\"go()\">l</a></form>";

fn modified(server: &ProxyServer, set: impl Fn(&mut ProxyOptions), raw: &str) -> HttpMessage {
    *server.options.write() = ProxyOptions::default();
    set(&mut server.options.write());
    let mut m = HttpMessage::new(raw.as_bytes().to_vec());
    server.apply_response_modification(&mut m);
    m
}

#[test]
fn b11_response_modification_one_option_at_a_time() {
    let (server, _dir) = server();
    let page = format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\r\n{FORM}", FORM.len());
    let body = |set: &dyn Fn(&mut ProxyOptions)| modified(&server, set, &page).body_text();

    assert_eq!(
        body(&|o| o.https_links_to_http = true),
        "<form onsubmit=\"return v()\" action='http://x/a'><input type=hidden name=a disabled maxlength=5><input type='hidden' \
         disabled=\"disabled\" maxlength=\"10\"><object data=x>y</object><embed src=z><script>alert(1)</script><a \
         href=http://q onclick=\"go()\">l</a></form>"
    );
    assert_eq!(
        body(&|o| o.unhide_hidden_fields = true),
        "<form onsubmit=\"return v()\" action='https://x/a'><input type=text name=a disabled maxlength=5><input type='text' \
         disabled=\"disabled\" maxlength=\"10\"><object data=x>y</object><embed src=z><script>alert(1)</script><a \
         href=https://q onclick=\"go()\">l</a></form>"
    );
    assert_eq!(
        body(&|o| {
            o.unhide_hidden_fields = true;
            o.highlight_unhidden = true;
        }),
        "<form onsubmit=\"return v()\" action='https://x/a'><input type=text style=border:2px solid \
         #e8590c;background:#fff4e6 title=hidden field name=a disabled maxlength=5><input type='text' style='border:2px solid \
         #e8590c;background:#fff4e6' title='hidden field' disabled=\"disabled\" maxlength=\"10\"><object data=x>y</object><embed \
         src=z><script>alert(1)</script><a href=https://q onclick=\"go()\">l</a></form>"
    );
    assert_eq!(
        body(&|o| o.enable_disabled_fields = true),
        "<form onsubmit=\"return v()\" action='https://x/a'><input type=hidden name=a maxlength=5><input type='hidden' \
         maxlength=\"10\"><object data=x>y</object><embed src=z><script>alert(1)</script><a href=https://q \
         onclick=\"go()\">l</a></form>"
    );
    assert_eq!(
        body(&|o| o.remove_length_limits = true),
        "<form onsubmit=\"return v()\" action='https://x/a'><input type=hidden name=a disabled><input type='hidden' \
         disabled=\"disabled\"><object data=x>y</object><embed src=z><script>alert(1)</script><a href=https://q \
         onclick=\"go()\">l</a></form>"
    );
    assert_eq!(
        body(&|o| o.remove_js_validation = true),
        "<form action='https://x/a'><input type=hidden name=a disabled maxlength=5><input type='hidden' disabled=\"disabled\" \
         maxlength=\"10\"><object data=x>y</object><embed src=z><script>alert(1)</script><a href=https://q \
         onclick=\"go()\">l</a></form>"
    );
    assert_eq!(
        body(&|o| o.remove_object_tags = true),
        "<form onsubmit=\"return v()\" action='https://x/a'><input type=hidden name=a disabled maxlength=5><input type='hidden' \
         disabled=\"disabled\" maxlength=\"10\"><script>alert(1)</script><a href=https://q onclick=\"go()\">l</a></form>"
    );
    assert_eq!(
        body(&|o| o.remove_all_java_script = true),
        "<form action='https://x/a'><input type=hidden name=a disabled maxlength=5><input type='hidden' disabled=\"disabled\" \
         maxlength=\"10\"><object data=x>y</object><embed src=z><a href=https://q>l</a></form>"
    );
    let m = modified(&server, |o| o.remove_all_java_script = true, &page);
    assert_eq!(m.header("Content-Length"), Some(m.body().len().to_string()), "the length follows the body");
}

#[test]
fn b11_secure_flag_moves_the_cookies_to_the_end_of_the_head() {
    let (server, _dir) = server();
    let m =
        modified(&server, |o| o.remove_secure_flag = true, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nSet-Cookie: a=1; Secure\r\nX-A: 1\r\nContent-Length: 8\r\n\r\n<p>x</p>");
    assert_eq!(m.raw(), b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nX-A: 1\r\nContent-Length: 8\r\nSet-Cookie: a=1\r\n\r\n<p>x</p>");
}

#[test]
fn b11_only_html_is_modified() {
    let (server, _dir) = server();
    let script = "var a='<input type=hidden>'";
    let raw = format!("HTTP/1.1 200 OK\r\nContent-Type: application/javascript\r\nContent-Length: {}\r\n\r\n{script}", script.len());
    let m = modified(&server, |o| o.unhide_hidden_fields = true, &raw);
    assert_eq!(m.raw(), raw.as_bytes(), "a script is unchanged");
    assert_eq!(m.mime_type(), "script");

    let html = "<html><input type=hidden></html>";
    let raw = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{html}", html.len());
    let m = modified(&server, |o| o.unhide_hidden_fields = true, &raw);
    assert_eq!(m.raw(), raw.as_bytes(), "no content type: unchanged");
    assert_eq!(m.mime_type(), "other text");
}

#[test]
fn b12_a_fresh_certificate_authority() {
    let dir = TempDir::new("ot-ca-vectors");
    let ca = CertificateAuthority::new(dir.path()).unwrap();
    let names: Vec<String> = std::fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(names, ["ca.p12"], "the directory holds the store alone");

    let der = ca.ca_certificate_der().unwrap();
    let (subject, issuer) = NetworkConfig::certificate_names(&der).unwrap();
    assert_eq!(subject, "OU=Certificate Authority,O=RustSuite,CN=RustSuite Proxy CA");
    assert_eq!(issuer, subject, "self-signed");

    let cert = X509::from_der(&der).unwrap();
    let validity = cert.not_before().diff(cert.not_after()).unwrap();
    assert_eq!((validity.days, validity.secs), (3651, 0), "3651 days");
    let leaf = ca.context_for("example.test", None).unwrap();
    let leaf = leaf.certificate().unwrap();
    let validity = leaf.not_before().diff(leaf.not_after()).unwrap();
    assert_eq!((validity.days, validity.secs), (825, 0), "the longest Apple's verifier accepts");
    assert_eq!(cert.signature_algorithm().object().nid(), Nid::SHA256WITHRSAENCRYPTION, "SHA256withRSA");

    let (_, parsed) = X509Certificate::from_der(&der).unwrap();
    let bc = parsed.basic_constraints().unwrap().expect("basic constraints");
    assert!(bc.value.ca && bc.value.path_len_constraint.is_none(), "a CA with no path length limit");
    let ku = parsed.key_usage().unwrap().expect("key usage").value;
    assert_eq!(
        [
            ku.digital_signature(),
            ku.non_repudiation(),
            ku.key_encipherment(),
            ku.data_encipherment(),
            ku.key_agreement(),
            ku.key_cert_sign(),
            ku.crl_sign(),
            ku.encipher_only(),
            ku.decipher_only(),
        ],
        [true, false, false, false, false, true, true, false, false]
    );
    assert_eq!(ca.spki_fingerprint().unwrap().len(), 44, "base64 of a SHA-256, padded");
}

#[test]
fn b17_a_fresh_server_listens_on_the_default_listener() {
    let (server, _dir) = server();
    assert_eq!(ProxyServer::summary(&server.listeners()), "listening on 127.0.0.1:8080");
}
