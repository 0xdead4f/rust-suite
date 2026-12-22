//! What each certificate mode of a listener actually presents.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use openssl::ssl::{Ssl, SslContext, SslMethod, SslVersion};
use openssl::stack::Stack;
use openssl::x509::{GeneralName, X509};
use rustsuite_core::proxy::{CertificateAuthority, ProxyListener, ProxyListenerCert, ProxyServer};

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

fn with_ca(body: impl FnOnce(&CertificateAuthority)) {
    let dir = TempDir::new("rustsuite-ca-test");
    body(&CertificateAuthority::new(dir.path()).expect("certificate authority"));
}

fn listener(cert: ProxyListenerCert) -> ProxyListener {
    let mut l = ProxyListener::new(8080);
    l.cert = cert;
    l
}

fn names(ctx: &SslContext) -> Stack<GeneralName> {
    ctx.certificate().expect("the context presents a certificate").subject_alt_names().expect("it names its host")
}

#[test]
fn the_cache_is_keyed_by_what_will_be_presented_not_the_host_alone() {
    let per_host = listener(ProxyListenerCert::PerHost);
    let self_signed = listener(ProxyListenerCert::SelfSigned);
    assert_ne!(
        CertificateAuthority::cache_key("example.com", Some(&per_host)),
        CertificateAuthority::cache_key("example.com", Some(&self_signed)),
        "two modes on the same host share a cache entry"
    );

    let mut named = listener(ProxyListenerCert::SpecificHostname);
    named.cert_hostname = "fixed.example.com".into();
    assert_eq!(
        CertificateAuthority::cache_key("a.example.com", Some(&named)),
        CertificateAuthority::cache_key("b.example.com", Some(&named)),
        "a fixed hostname presents one certificate whatever host is asked for"
    );

    assert_eq!(CertificateAuthority::cache_key("example.com", None), CertificateAuthority::cache_key("example.com", Some(&per_host)), "no listener means per-host, as before");
}

#[test]
fn a_per_host_listener_presents_a_certificate_the_ca_signed() {
    with_ca(|ca| {
        let l = listener(ProxyListenerCert::PerHost);
        let ctx = ca.context_for("example.com", Some(&l)).expect("a context is built");
        let leaf = ctx.certificate().expect("the context presents a certificate");
        let issuer = X509::from_der(&ca.ca_certificate_der().unwrap()).unwrap();
        assert!(leaf.verify(&issuer.public_key().unwrap()).unwrap(), "signed by the CA");
        assert_eq!(leaf.issuer_name().to_der().unwrap(), issuer.subject_name().to_der().unwrap(), "issued by the CA");
    });
}

#[test]
fn a_self_signed_listener_still_serves_without_the_ca() {
    with_ca(|ca| {
        let l = listener(ProxyListenerCert::SelfSigned);
        assert!(ca.context_for("example.com", Some(&l)).is_ok(), "a context is built");
    });
}

#[test]
fn a_named_listener_serves_the_same_certificate_for_every_host() {
    with_ca(|ca| {
        let mut l = listener(ProxyListenerCert::SpecificHostname);
        l.cert_hostname = "fixed.example.com".into();
        let a = ca.context_for("a.example.com", Some(&l)).unwrap();
        let b = ca.context_for("b.example.com", Some(&l)).unwrap();
        assert!(Arc::ptr_eq(&a, &b), "two hosts are served the same context");

        // Each host is then named in a certificate of its own.
        l.cert_hostname = " ".into();
        for host in ["a.example.com", "b.example.com"] {
            let names = names(&ca.context_for(host, Some(&l)).unwrap());
            assert_eq!(names[0].dnsname(), Some(host));
        }
    });
}

#[test]
fn an_ipv6_literal_is_named_by_its_address() {
    with_ca(|ca| {
        for host in ["[::1]", "::1", "[::1%25lo0]"] {
            let names = names(&ca.context_for(host, None).expect("a context is built"));
            assert_eq!(names[0].ipaddress(), Some(&std::net::Ipv6Addr::LOCALHOST.octets()[..]), "{host}");
        }
    });
}

#[test]
fn a_custom_store_that_is_not_set_is_reported_not_ignored() {
    with_ca(|ca| {
        let mut l = listener(ProxyListenerCert::Custom);
        l.cert_file = String::new();
        assert!(ca.context_for("example.com", Some(&l)).is_err(), "an unset custom certificate is reported");
    });
}

#[test]
fn only_protocols_the_runtime_knows_are_asked_for() {
    // An unknown name must not be requested, or every connection through the listener would fail.
    let ctx = SslContext::builder(SslMethod::tls()).unwrap().build();
    let mut s = Ssl::new(&ctx).unwrap();
    let mut l = ProxyListener::new(8080);
    l.tls_protocols = "TLSv1.3, NOT-A-PROTOCOL".into();
    let on = ProxyServer::wanted_protocols(Some(&l));
    assert!(!on.contains(&"NOT-A-PROTOCOL"), "an unknown name is requested");
    assert!(on.contains(&"TLSv1.3"), "the known name is requested");
    assert_eq!(ProxyServer::apply_protocols(&mut s, Some(&l)), Some((SslVersion::TLS1_3, SslVersion::TLS1_3)));

    // Naming nothing usable leaves the library's defaults alone.
    let mut junk = ProxyListener::new(8080);
    junk.tls_protocols = "NONSENSE".into();
    assert!(ProxyServer::wanted_protocols(Some(&junk)).is_empty());
    assert_eq!(ProxyServer::apply_protocols(&mut s, Some(&junk)), None, "a configuration naming nothing usable changes nothing");
}
