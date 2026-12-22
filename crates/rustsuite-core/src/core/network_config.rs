use super::http_client::{MemIo, connect_tcp, handshake};
use super::{Bytes, HttpClient, HttpMessage, HttpMode, HttpService, NetError, Settings, UpstreamProxy, UpstreamProxyType, split_rows, string_hash};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use openssl::error::ErrorStack;
use openssl::ex_data::Index;
use openssl::pkey::{PKey, Private};
use openssl::ssl::{self, ErrorCode, Ssl, SslContext, SslContextBuilder, SslMethod, SslOptions, SslRef, SslSession, SslSessionCacheMode, SslStream, SslVerifyMode, SslVersion};
use openssl::x509::X509;
use openssl::x509::verify::X509VerifyFlags;
use p12_keystore::Pkcs12Archive;
use parking_lot::{Mutex, RwLock};
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::io;
use std::net::{IpAddr, Ipv4Addr, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, LazyLock, OnceLock, mpsc};
use std::time::{Duration, Instant};
use x509_parser::asn1_rs::{Any, Class};
use x509_parser::prelude::{FromDer, X509Certificate, X509Name};
use x509_parser::x509::SubjectPublicKeyInfo;

/// Stands in for the handshake that asks a server whether it speaks HTTP/2.
pub type Http2Probe = Arc<dyn Fn(&HttpService) -> bool + Send + Sync>;
/// Whether a URL is listed under Streaming responses.
pub type StreamTest = Arc<dyn Fn(&HttpService, &str) -> bool + Send + Sync>;

const ANY_RUN: &str = r"[^\n\r\x{85}\x{2028}\x{2029}]*";

/// Settings > Network, asked by every connection the suite opens, so a change takes effect on the
/// next one. Unbound, everything is at its default.
pub struct NetworkConfig;

static SETTINGS: RwLock<Option<Arc<Settings>>> = RwLock::new(None);

fn settings() -> Option<Arc<Settings>> {
    SETTINGS.read().clone()
}

impl NetworkConfig {
    pub const DNS_MODE: &'static str = "dns.mode";
    pub const DNS_OVERRIDES: &'static str = "dns.overrides";
    pub const DNS_TIMEOUT: &'static str = "timeout.dns";
    pub const DNS_FAILED: &'static str = "timeout.dnsFailed";
    pub const SOCKS_ON: &'static str = "socks.enabled";
    pub const SOCKS_HOST: &'static str = "socks.host";
    pub const SOCKS_PORT: &'static str = "socks.port";
    pub const SOCKS_USER: &'static str = "socks.user";
    pub const SOCKS_PASSWORD: &'static str = "socks.password";
    pub const SOCKS_DNS: &'static str = "socks.dns";
    pub const SOCKS_BYPASS: &'static str = "socks.bypass";
    pub const TLS_VERIFY: &'static str = "tls.verifyUpstream";
    pub const TLS_PROTOCOLS: &'static str = "tls.protocols";
    pub const TLS_CUSTOM_PROTOCOLS: &'static str = "tls.custom.protocols";
    pub const TLS_CUSTOM_CIPHERS: &'static str = "tls.custom.ciphers";
    pub const TLS_NO_RESUME: &'static str = "tls.noSessionResume";
    pub const TLS_RENEGOTIATION: &'static str = "tls.unsafeRenegotiation";
    pub const TLS_CLIENT: &'static str = "tls.client.rows";
    pub const TLS_SERVER: &'static str = "tls.server.rows";
    pub const TLS_CA: &'static str = "tls.ca.rows";
    pub const TLS_UNBLOCK: &'static str = "tls.java.unblockAlgorithms";
    pub const TLS_NO_SNI: &'static str = "tls.java.disableSni";
    pub const HTTP2_DEFAULT: &'static str = "http.http2";

    /// The settings to follow from here on. Each call adds a listener to them.
    pub fn bind(s: Option<Arc<Settings>>) {
        *SETTINGS.write() = s.clone();
        CONTEXTS.lock().clear();
        apply_runtime(s.as_deref());
        HttpClient::set_default_keep_alive(s.as_ref().is_some_and(|s| s.get_bool("http.keepAlive", false)));
        if let Some(s) = s {
            // Weak: the listener lives inside the settings it reads.
            let weak = Arc::downgrade(&s);
            s.add_listener(Arc::new(move |key: &str| {
                let Some(s) = weak.upgrade() else { return };
                if key == "http.keepAlive" {
                    HttpClient::set_default_keep_alive(s.get_bool("http.keepAlive", false));
                }
                if key.starts_with("tls.") {
                    CONTEXTS.lock().clear();
                }
                if key == Self::DNS_FAILED {
                    apply_runtime(Some(&s));
                }
            }));
        }
    }

    /// The TLS settings read once per process ("requires restart"): call before the first connection.
    pub fn apply_startup(s: &Settings) {
        // Old servers are exactly what gets tested; the suite must still be able to talk to them.
        UNBLOCK.store(s.get_bool(Self::TLS_UNBLOCK, true), Ordering::SeqCst);
        NO_SNI.store(s.get_bool(Self::TLS_NO_SNI, false), Ordering::SeqCst);
        RENEGOTIATION.store(s.get_bool(Self::TLS_RENEGOTIATION, false), Ordering::SeqCst);
        CONTEXTS.lock().clear();
        apply_runtime(Some(s));
    }

    pub fn resolve(host: &str) -> Result<InetAddress, NetError> {
        let Some(s) = settings() else { return InetAddress::by_name(host) };
        if let Some(fixed) = Self::fixed_ip(host) {
            return Ok(InetAddress { name: Some(host.to_string()), ip: fixed? });
        }
        let all = lookup(host, s.get_int(Self::DNS_TIMEOUT, 300))?;
        Self::prefer(&all, &s.get(Self::DNS_MODE, "system")).ok_or_else(|| NetError::UnknownHost(host.to_string()))
    }

    pub(crate) fn fixed_ip(host: &str) -> Option<Result<IpAddr, NetError>> {
        Self::override_ip(&settings()?.get(Self::DNS_OVERRIDES, ""), host)
    }

    /// Rows are: enabled, hostname, IP address. The first enabled row for `host` decides, and an
    /// address that is not an IP is an error, so the request never goes to the host itself.
    pub fn override_ip(rows: &str, host: &str) -> Option<Result<IpAddr, NetError>> {
        for line in split_rows(rows, "\n") {
            let mut c = line.split('\t');
            let (on, name, address) = (c.next().unwrap_or(""), Bytes::trim(c.next().unwrap_or("")), Bytes::trim(c.next().unwrap_or("")));
            if on != "false" && !name.is_empty() && name.eq_ignore_ascii_case(host) {
                return Some(
                    Self::literal_ip(address).ok_or_else(|| NetError::Other(format!("Requests to {host} fail: its hostname override address '{address}' is not an IP address"))),
                );
            }
        }
        None
    }

    /// The address `text` spells out, whatever brackets or zone an IPv6 one has.
    pub fn literal_ip(text: &str) -> Option<IpAddr> {
        let text = Bytes::trim(text);
        let bare = text.strip_prefix('[').and_then(|t| t.strip_suffix(']')).unwrap_or(text);
        if bare.contains(':') { bare.split('%').next()?.parse().ok().map(IpAddr::V6) } else { bare.parse().ok() }
    }

    /// The first address of the preferred family, else the first of all.
    pub fn prefer(all: &[InetAddress], mode: &str) -> Option<InetAddress> {
        for a in all {
            if (mode == "ipv4" && a.ip.is_ipv4()) || (mode == "ipv6" && a.ip.is_ipv6()) {
                return Some(a.clone());
            }
        }
        all.first().cloned()
    }

    pub fn socks_for(host: &str) -> Option<UpstreamProxy> {
        let s = settings()?;
        if !s.get_bool(Self::SOCKS_ON, false) {
            return None;
        }
        let proxy_host = Bytes::trim(&s.get(Self::SOCKS_HOST, "")).to_string();
        if proxy_host.is_empty() {
            return None;
        }
        for line in split_rows(&s.get(Self::SOCKS_BYPASS, ""), "\n") {
            let pattern = Bytes::trim(line.split('\t').collect::<Vec<_>>()[0]);
            if !pattern.is_empty() && Self::host_matches(pattern, host) {
                return None;
            }
        }
        Some(UpstreamProxy {
            kind: UpstreamProxyType::Socks,
            host: proxy_host,
            port: s.get_int(Self::SOCKS_PORT, 1080),
            user: s.get(Self::SOCKS_USER, ""),
            pass: s.get(Self::SOCKS_PASSWORD, ""),
            ..UpstreamProxy::default()
        })
    }

    /// For the suite's own downloads: the http:// proxy `HTTPS_PROXY` names, unless `NO_PROXY` lists
    /// `host`, read as curl reads them.
    pub(crate) fn env_proxy(host: &str) -> Option<UpstreamProxy> {
        let var = |name: &str| std::env::var(name.to_lowercase()).or_else(|_| std::env::var(name)).ok();
        proxy_from_env(&var("HTTPS_PROXY")?, &var("NO_PROXY").unwrap_or_default(), host)
    }

    pub fn socks_resolves() -> bool {
        settings().is_none_or(|s| s.get_bool(Self::SOCKS_DNS, true))
    }

    pub fn socks_login(proxy_host: Option<&str>) -> Option<(String, String)> {
        let s = settings()?;
        if !s.get_bool(Self::SOCKS_ON, false) || s.get(Self::SOCKS_USER, "").is_empty() {
            return None;
        }
        if proxy_host.is_some_and(|h| !h.eq_ignore_ascii_case(Bytes::trim(&s.get(Self::SOCKS_HOST, "")))) {
            return None;
        }
        Some((s.get(Self::SOCKS_USER, ""), s.get(Self::SOCKS_PASSWORD, "")))
    }

    /// In a pattern, `*` is any run of characters.
    pub fn host_matches(pattern: &str, host: &str) -> bool {
        let p = Bytes::trim(pattern).to_lowercase();
        let h = host.to_lowercase();
        if p.is_empty() || p == "*" {
            return true;
        }
        if !p.contains('*') {
            return p == h;
        }
        let mut rx = String::new();
        for (i, piece) in p.split('*').collect::<Vec<_>>().into_iter().enumerate() {
            if i > 0 {
                rx.push_str(ANY_RUN);
            }
            rx.push_str(&regex::escape(piece));
        }
        Regex::new(&format!(r"\A(?:{rx})\z")).is_ok_and(|re| re.is_match(&h))
    }

    pub fn default_mode_with(setting: bool, secure: bool, server_speaks_http2: bool) -> HttpMode {
        if setting && secure && server_speaks_http2 { HttpMode::Http2 } else { HttpMode::Http1 }
    }

    /// The server is asked once per session.
    pub fn default_mode(svc: &HttpService) -> HttpMode {
        let on = settings().is_none_or(|s| s.get_bool(Self::HTTP2_DEFAULT, true));
        if !on || !svc.secure() {
            return HttpMode::Http1;
        }
        Self::default_mode_with(true, true, Self::speaks_http2(svc))
    }

    /// For tests: `None` puts the real handshake back. The answers kept so far are forgotten.
    pub fn set_http2_probe(probe: Option<Http2Probe>) {
        *HTTP2_PROBE.write() = probe;
        HTTP2_KNOWN.lock().clear();
    }

    pub fn speaks_http2(svc: &HttpService) -> bool {
        if !svc.secure() {
            return false;
        }
        let key = format!("{}:{}", svc.host().to_lowercase(), svc.port());
        let cell = Arc::clone(HTTP2_KNOWN.lock().entry(key).or_default());
        *cell.get_or_init(|| {
            let probe = HTTP2_PROBE.read().clone();
            super::Debug::catch(|| match probe {
                Some(p) => p(svc),
                None => probe_http2(svc),
            })
            .unwrap_or(false)
        })
    }

    pub fn set_stream_test(test: Option<StreamTest>) {
        *STREAM_TEST.write() = test;
    }

    pub fn streams(svc: &HttpService, path: &str) -> bool {
        let Some(t) = STREAM_TEST.read().clone() else { return false };
        if settings().is_none() {
            return false;
        }
        super::Debug::catch(|| t(svc, path)).unwrap_or(false)
    }

    pub fn event_streams_stream() -> bool {
        settings().is_none_or(|s| s.get_bool("http.streaming.eventStream", true))
    }
    /// Off keeps a stream's chunk sizes as the server sent them.
    pub fn strips_chunked() -> bool {
        settings().is_none_or(|s| s.get_bool("http.streaming.stripChunked", true))
    }
    pub fn stores_streams() -> bool {
        settings().is_none_or(|s| s.get_bool("http.streaming.store", true))
    }
    pub fn understands_100() -> bool {
        settings().is_none_or(|s| s.get_bool("http.100.understand", true))
    }
    pub fn removes_100() -> bool {
        settings().is_some_and(|s| s.get_bool("http.100.remove", false))
    }

    /// How long an open-ended response may go quiet before it counts as finished, in milliseconds; 0
    /// for the socket's own timeout.
    pub fn open_ended_ms() -> i32 {
        let Some(s) = settings() else { return 0 };
        let seconds = i64::from(s.get_int("timeout.openEnded", 10));
        if seconds <= 0 { 0 } else { (seconds * 1000).min(i64::from(i32::MAX)) as i32 }
    }

    /// Where a response redirects to, by the kinds of redirection the settings allow.
    pub fn redirect_target(response: &HttpMessage) -> Option<String> {
        let s = settings();
        let status = s.as_ref().is_none_or(|s| s.get_bool("http.redirect.3xx", true));
        let any = s.as_ref().is_some_and(|s| s.get_bool("http.redirect.anyLocation", false));
        let refresh = s.as_ref().is_some_and(|s| s.get_bool("http.redirect.refreshHeader", true));
        let meta = s.as_ref().is_some_and(|s| s.get_bool("http.redirect.metaRefresh", true));
        let script = s.as_ref().is_some_and(|s| s.get_bool("http.redirect.javascript", false));
        let sc = response.status_code();
        if let Some(location) = response.header("Location")
            && !location.trim().is_empty()
            && (any || (status && (300..=399).contains(&sc)))
        {
            return Some(Bytes::trim(&location).to_string());
        }
        if refresh
            && let Some(h) = response.header("Refresh")
            && let Some(m) = REFRESH.captures(&h)
        {
            return Some(Bytes::trim(&m[1]).to_string());
        }
        if !meta && !script {
            return None;
        }
        if response.header("Content-Type").is_some_and(|t| !t.to_lowercase().contains("html")) {
            return None;
        }
        let body = response.body();
        if body.is_empty() {
            return None;
        }
        let text = Bytes::str(&body[..body.len().min(64 * 1024)]);
        if meta {
            for p in [&*META, &*META_REVERSED] {
                if let Some(m) = p.captures(&text) {
                    let content = m.get(1).or_else(|| m.get(2)).map_or("", |g| g.as_str());
                    if let Some(r) = REFRESH.captures(&content.replace("&amp;", "&")) {
                        return Some(Bytes::trim(&r[1]).to_string());
                    }
                }
            }
        }
        if script && let Some(m) = SCRIPT.captures(&text) {
            return Some(Bytes::trim(m.get(1).or_else(|| m.get(2)).map_or("", |g| g.as_str())).to_string());
        }
        None
    }

    pub fn verifies() -> bool {
        settings().is_some_and(|s| s.get_bool(Self::TLS_VERIFY, false))
    }

    /// Whether connections to this host need a TLS context of their own: verified, or with a client
    /// certificate.
    pub fn special(host: &str) -> bool {
        settings().is_some_and(|s| Self::verifies() || Self::client_row(&s.get(Self::TLS_CLIENT, ""), host).is_some())
    }

    /// Trusts every certificate unless verification is on.
    pub fn context(host: &str) -> Result<Arc<TlsContext>, NetError> {
        let s = settings();
        let client = s.as_ref().and_then(|s| Self::client_row(&s.get(Self::TLS_CLIENT, ""), host));
        let verifies = Self::verifies();
        let key = format!("{}|{}", if verifies { "v" } else { "t" }, client.as_ref().map_or(String::new(), |c| c.join("\t")));
        if let Some(cached) = CONTEXTS.lock().get(&key) {
            return Ok(Arc::clone(cached));
        }
        let ca = s.as_ref().filter(|_| verifies).map(|s| s.get(Self::TLS_CA, ""));
        let mut b = context_builder(ca.as_deref()).map_err(|e| NetError::Other(e.to_string()))?;
        if let Some(c) = &client
            && let Err(e) = client_key(&c[8], &c[9]).and_then(|k| k.map_or(Ok(()), |k| k.offer(&mut b)))
        {
            // An unreadable certificate must not stop the connection being tried without it.
            super::Debug::error(&format!("client TLS certificate for {host} could not be loaded from {}", c[8]), Some(&NetError::Other(e)));
        }
        let resume = !s.as_ref().is_some_and(|s| s.get_bool(Self::TLS_NO_RESUME, false));
        let ctx = Arc::new(TlsContext::new(b, resume));
        CONTEXTS.lock().insert(key, Arc::clone(&ctx));
        Ok(ctx)
    }

    /// Rows are: enabled, host, type, alias, subject, issuer, intermediate CA, key, file, password.
    pub fn client_row(rows: &str, host: &str) -> Option<Vec<String>> {
        for line in split_rows(rows, "\n") {
            let c = line.split('\t').collect::<Vec<_>>();
            if c.len() < 10 || c[0] == "false" || c[8].trim().is_empty() {
                continue;
            }
            if Self::host_matches(c[1], host) {
                return Some(c.iter().map(|x| x.to_string()).collect());
            }
        }
        None
    }

    /// To be called before the handshake.
    pub fn prepare(ssl: &mut SslRef, host: &str) {
        let Some(s) = settings() else { return };
        let applied = (|| -> Result<(), ErrorStack> {
            let sup = &*SUPPORTED;
            let [protocols, ciphers] = Self::supported();
            let mode = s.get(Self::TLS_PROTOCOLS, "all");
            if mode == "all" {
                sup.enable(ssl, Some(Self::usable(&protocols, None).as_slice()), Some(Self::usable(&ciphers, None).as_slice()))?;
            } else if mode == "custom" {
                let p = Self::usable(&protocols, Some(&s.get(Self::TLS_CUSTOM_PROTOCOLS, "")));
                let c = Self::usable(&ciphers, Some(&s.get(Self::TLS_CUSTOM_CIPHERS, "")));
                if !p.is_empty() || !c.is_empty() {
                    sup.enable(ssl, Some(p.as_slice()).filter(|p| !p.is_empty()), Some(c.as_slice()).filter(|c| !c.is_empty()))?;
                }
            }
            if Self::verifies() {
                check_identity(ssl, host)?;
            }
            Ok(())
        })();
        if let Err(e) = applied {
            super::Debug::error("TLS negotiation settings could not be applied", Some(&e));
        }
    }

    /// All the supported names when nothing is chosen, never the signalling suites.
    pub fn usable<S: AsRef<str>>(supported: &[S], chosen: Option<&str>) -> Vec<String> {
        let want: Option<Vec<String>> = chosen.filter(|c| !c.trim().is_empty()).map(|c| {
            let mut w: Vec<String> = Vec::new();
            for x in split_rows(c, ",") {
                if !x.trim().is_empty() && !w.iter().any(|y| y == Bytes::trim(x)) {
                    w.push(Bytes::trim(x).to_string());
                }
            }
            w
        });
        let mut out = Vec::new();
        for name in supported.iter().map(AsRef::as_ref) {
            if name == "SSLv2Hello" || name.contains("_SCSV") {
                continue;
            }
            if chosen.is_some() && !want.as_ref().is_some_and(|w| w.iter().any(|y| y == name)) {
                continue;
            }
            out.push(name.to_string());
        }
        out
    }

    /// Notes the certificate the server showed.
    pub fn handshaken(ssl: &SslRef, host: &str) {
        let Some(s) = settings() else { return };
        if let Some(der) = ssl.peer_certificate().and_then(|c| c.to_der().ok()) {
            Self::remember(&s, host, &der);
        }
    }

    /// Add a server certificate (DER) to the list of those seen. Rows are: host, name, issuer, certificate.
    pub fn remember(s: &Settings, host: &str, der: &[u8]) {
        let Ok((_, cert)) = X509Certificate::from_der(der) else { return };
        let b64 = STANDARD.encode(der);
        if !SEEN.lock().insert(format!("{host}|{}", string_hash(&b64))) {
            return;
        }
        let _held = REMEMBERING.lock();
        let rows = s.get(Self::TLS_SERVER, "");
        if rows.contains(&format!("\t{b64}")) {
            return;
        }
        // Every change writes the settings whole, so only the newest 100 are kept.
        let lines = if rows.is_empty() { Vec::new() } else { split_rows(&rows, "\n") };
        let mut sb = String::new();
        for l in &lines[lines.len().saturating_sub(99)..] {
            sb.push_str(l);
            sb.push('\n');
        }
        sb.push_str(&format!("{}\t{}\t{}\t{b64}\n", clean(host), clean(&common_name(cert.subject())), clean(&common_name(cert.issuer()))));
        s.set(Self::TLS_SERVER, &sb);
    }

    /// A certificate's subject and issuer in RFC 2253 form.
    pub fn certificate_names(der: &[u8]) -> Option<(String, String)> {
        let (_, c) = X509Certificate::from_der(der).ok()?;
        Some((rfc2253(c.subject()), rfc2253(c.issuer())))
    }

    /// The protocols and cipher suites on offer: newest protocol first, suites in [`SUITE_ORDER`].
    pub fn supported() -> [Vec<String>; 2] {
        let s = &*SUPPORTED;
        let protocols: Vec<&str> = s.protocols.iter().map(|&i| PROTOCOLS[i].0).collect();
        let suites: Vec<&str> = s.suites.iter().map(|c| c.name.as_str()).collect();
        [Self::usable(&protocols, None), Self::usable(&suites, None)]
    }

    /// The first key entry's alias, subject, issuer, intermediate CA and key algorithm.
    pub fn describe_client_certificate(file: &str, password: Option<&str>) -> Result<[String; 5], String> {
        let entry = key_entry(file, password.unwrap_or(""))?.ok_or_else(|| "The file contains no private key with a certificate.".to_string())?;
        let (_, leaf) = X509Certificate::from_der(&entry.chain[0]).map_err(|e| e.to_string())?;
        let intermediate = entry.chain.get(1).and_then(|d| X509Certificate::from_der(d).ok()).map_or(String::new(), |(_, c)| common_name(c.subject()));
        Ok([entry.alias, common_name(leaf.subject()), common_name(leaf.issuer()), intermediate, key_algorithm(leaf.public_key())])
    }

    pub fn has(names: &[String], name: &str) -> bool {
        names.iter().any(|n| n == name)
    }

    /// The shared HTTP/2 client's context, made afresh: no client certificate, sessions kept.
    pub fn trust_all_context() -> Result<Arc<TlsContext>, NetError> {
        let b = context_builder(None).map_err(|e| NetError::Other(e.to_string()))?;
        Ok(Arc::new(TlsContext::new(b, true)))
    }

    /// The browser download's context: the OS trust store, TLS 1.2 and up. The suite's TLS settings are
    /// for testing targets and do not reach it.
    pub fn verifying_context() -> Result<Arc<TlsContext>, NetError> {
        let err = |e: ErrorStack| NetError::Other(e.to_string());
        let mut b = context_builder(Some("")).map_err(err)?;
        b.set_security_level(1);
        b.set_min_proto_version(Some(SslVersion::TLS1_2)).map_err(err)?;
        b.clear_options(SslOptions::ALLOW_UNSAFE_LEGACY_RENEGOTIATION | LEGACY_SERVER_CONNECT);
        let mut t = TlsContext::new(b, false);
        t.always_sni = true;
        Ok(Arc::new(t))
    }
}

fn proxy_from_env(proxy: &str, no_proxy: &str, host: &str) -> Option<UpstreamProxy> {
    let host = host.trim_start_matches('[').trim_end_matches(']').to_lowercase();
    let listed = |n: &str| n == "*" || (!n.is_empty() && (host == n || host.ends_with(&format!(".{n}"))));
    if no_proxy.split(',').map(|n| n.trim().trim_start_matches('.').to_lowercase()).any(|n| listed(&n)) {
        return None;
    }
    let proxy = proxy.trim();
    let url = url::Url::parse(&if proxy.contains("://") { proxy.to_string() } else { format!("http://{proxy}") }).ok()?;
    if url.scheme() != "http" {
        return None;
    }
    let decoded = |s: &str| String::from_utf8_lossy(&crate::ui::Convert::url_decode(s, crate::ui::TextCharset::UTF8)).into_owned();
    Some(UpstreamProxy {
        host: url.host_str()?.trim_start_matches('[').trim_end_matches(']').to_string(),
        port: i32::from(url.port_or_known_default()?),
        user: decoded(url.username()),
        pass: decoded(url.password().unwrap_or("")),
        ..UpstreamProxy::default()
    })
}

fn apply_runtime(s: Option<&Settings>) {
    let Some(s) = s else { return };
    // In seconds; 0 asks again every time.
    let failed = s.get_int(NetworkConfig::DNS_FAILED, 60).max(0);
    NEGATIVE_TTL_SECS.store(i64::from(failed), Ordering::SeqCst);
}

/// An address, and the name it was looked up by, if any.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct InetAddress {
    name: Option<String>,
    ip: IpAddr,
}

impl InetAddress {
    pub fn new(name: Option<&str>, ip: IpAddr) -> Self {
        InetAddress { name: name.map(str::to_string), ip }
    }

    /// A literal as it is, else the system's first answer, IPv4 before IPv6.
    pub fn by_name(host: &str) -> Result<InetAddress, NetError> {
        Self::all_by_name(host)?.into_iter().next().ok_or_else(|| NetError::UnknownHost(host.to_string()))
    }

    /// Failures are remembered for the negative cache time.
    pub fn all_by_name(host: &str) -> Result<Vec<InetAddress>, NetError> {
        if host.is_empty() {
            return Ok(vec![InetAddress::new(Some("localhost"), IpAddr::V4(Ipv4Addr::LOCALHOST))]);
        }
        let bracketed = host.starts_with('[');
        let bare = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')).filter(|h| !h.is_empty());
        if bracketed && bare.is_none() {
            return Err(NetError::UnknownHost(format!("{host}: invalid IPv6 address")));
        }
        if let Ok(ip) = bare.unwrap_or(host).parse::<IpAddr>() {
            if bracketed && ip.is_ipv4() {
                return Err(NetError::UnknownHost(format!("{host}: invalid IPv6 address")));
            }
            return Ok(vec![InetAddress::new(None, ip)]);
        }
        if bracketed {
            return Err(NetError::UnknownHost(format!("{host}: invalid IPv6 address")));
        }
        {
            let mut neg = NEGATIVE.lock();
            if let Some(until) = neg.get(host) {
                if Instant::now() < *until {
                    return Err(NetError::UnknownHost(host.to_string()));
                }
                neg.remove(host);
            }
        }
        let failed = |msg: String| {
            let ttl = NEGATIVE_TTL_SECS.load(Ordering::SeqCst);
            if ttl > 0 {
                NEGATIVE.lock().insert(host.to_string(), Instant::now() + Duration::from_secs(ttl as u64));
            }
            NetError::UnknownHost(format!("{host}: {msg}"))
        };
        let addrs = (host, 0u16).to_socket_addrs().map_err(|e| {
            let m = os_message(&e);
            failed(m.strip_prefix("failed to lookup address information: ").unwrap_or(&m).to_string())
        })?;
        let (mut v4, mut v6) = (Vec::new(), Vec::new());
        for a in addrs {
            let list = if a.ip().is_ipv4() { &mut v4 } else { &mut v6 };
            if !list.contains(&a.ip()) {
                list.push(a.ip());
            }
        }
        if v4.is_empty() && v6.is_empty() {
            return Err(failed("no addresses".to_string()));
        }
        Ok(v4.into_iter().chain(v6).map(|ip| InetAddress::new(Some(host), ip)).collect())
    }

    pub fn ip(&self) -> IpAddr {
        self.ip
    }

    /// IPv6 in eight uncompressed groups.
    pub fn host_address(&self) -> String {
        host_address(self.ip)
    }

    /// The address itself when it came as a literal.
    pub fn host_name(&self) -> String {
        self.name.clone().unwrap_or_else(|| self.host_address())
    }
}

impl fmt::Display for InetAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.name.as_deref().unwrap_or(""), self.host_address())
    }
}

pub(crate) fn host_address(ip: IpAddr) -> String {
    match ip {
        IpAddr::V4(a) => a.to_string(),
        IpAddr::V6(a) => a.segments().iter().map(|s| format!("{s:x}")).collect::<Vec<_>>().join(":"),
    }
}

/// An OS error's text without Rust's " (os error N)" tail.
pub(crate) fn os_message(e: &io::Error) -> String {
    let m = e.to_string();
    match m.rfind(" (os error ") {
        Some(i) if m.ends_with(')') => m[..i].to_string(),
        _ => m,
    }
}

static NEGATIVE_TTL_SECS: AtomicI64 = AtomicI64::new(10);
static NEGATIVE: LazyLock<Mutex<HashMap<String, Instant>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn lookup(host: &str, timeout_seconds: i32) -> Result<Vec<InetAddress>, NetError> {
    if timeout_seconds <= 0 {
        return InetAddress::all_by_name(host);
    }
    let (tx, rx) = mpsc::channel();
    let h = host.to_string();
    std::thread::Builder::new()
        .name("dns-lookup".into())
        .spawn(move || {
            let _ = tx.send(InetAddress::all_by_name(&h));
        })
        .map_err(|e| NetError::UnknownHost(format!("{host}: {e}")))?;
    match rx.recv_timeout(Duration::from_secs(timeout_seconds as u64)) {
        Ok(r) => r,
        Err(mpsc::RecvTimeoutError::Timeout) => Err(NetError::UnknownHost(format!("{host}: name resolution timed out after {timeout_seconds} s"))),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err(NetError::UnknownHost(format!("{host}: interrupted"))),
    }
}

static HTTP2_KNOWN: LazyLock<Mutex<HashMap<String, Arc<OnceLock<bool>>>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static HTTP2_PROBE: RwLock<Option<Http2Probe>> = RwLock::new(None);
static STREAM_TEST: RwLock<Option<StreamTest>> = RwLock::new(None);

/// A server that cannot be reached this way counts as HTTP/1.
fn probe_http2(svc: &HttpService) -> bool {
    let attempt = || -> Result<bool, NetError> {
        let ctx = NetworkConfig::context(svc.host())?;
        let (tcp, _) = connect_tcp(svc, 5000)?;
        tcp.set_read_timeout(Some(Duration::from_millis(5000)))?;
        let Some(name) = sni_name(svc.host()) else { return Ok(false) };
        let mut ssl = ctx.ssl(svc.host(), svc.port(), Some(&name)).map_err(|e| NetError::Tls(e.to_string()))?;
        ssl.set_alpn_protos(b"\x02h2\x08http/1.1").map_err(|e| NetError::Tls(e.to_string()))?;
        let stream = handshake(ssl, &tcp, svc.host())?;
        Ok(stream.ssl().selected_alpn_protocol() == Some(b"h2"))
    };
    attempt().unwrap_or(false)
}

/// The name sent as SNI, or `None` for one TLS cannot carry, such as an IPv6 literal.
pub(crate) fn sni_name(host: &str) -> Option<String> {
    let label = |l: &str| !l.is_empty() && l.len() <= 63 && !l.starts_with('-') && !l.ends_with('-') && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    (!host.is_empty() && host.split('.').all(label)).then(|| host.to_string())
}

const WS: &str = r"[ \t\n\x0B\x0C\r]";

static REFRESH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r#"(?i)\A{WS}*[0-9]+{WS}*[;,]{WS}*(?:url{WS}*={WS}*)?["']?([^"'> \t\n\x0B\x0C\r][^"'>]*)"#)).expect("refresh pattern"));
const QUOTED: &str = r#"(?:"([^"]+)"|'([^']+)')"#;
static META: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r#"(?i)<meta[^>]+http-equiv{WS}*={WS}*["']?refresh["']?[^>]*content{WS}*={WS}*{QUOTED}"#)).expect("meta pattern"));
static META_REVERSED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r#"(?i)<meta[^>]+content{WS}*={WS}*{QUOTED}[^>]*http-equiv{WS}*={WS}*["']?refresh"#)).expect("meta pattern"));
static SCRIPT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(r#"(?:window\.|document\.|top\.|self\.)?location(?:\.href)?{WS}*={WS}*["']([^"']+)["']|location\.(?:replace|assign)\({WS}*["']([^"']+)["']{WS}*\)"#))
        .expect("script pattern")
});

pub struct TlsContext {
    ctx: SslContext,
    /// The last session with each host and port; `None` when sessions are not resumed.
    sessions: Option<Arc<Mutex<HashMap<String, SslSession>>>>,
    /// The server name goes out even with SNI switched off.
    always_sni: bool,
}

impl TlsContext {
    fn new(mut b: SslContextBuilder, resume: bool) -> TlsContext {
        let sessions = resume.then(|| Arc::new(Mutex::new(HashMap::new())));
        match &sessions {
            Some(kept) => {
                b.set_session_cache_mode(SslSessionCacheMode::CLIENT | SslSessionCacheMode::NO_INTERNAL);
                let kept = Arc::clone(kept);
                b.set_new_session_callback(move |ssl, session| {
                    if let Some(key) = SESSION_KEY.and_then(|i| ssl.ex_data(i)) {
                        kept.lock().insert(key.clone(), session);
                    }
                });
            }
            None => {
                b.set_session_cache_mode(SslSessionCacheMode::OFF);
                b.set_options(SslOptions::NO_TICKET);
            }
        }
        TlsContext { ctx: b.build(), sessions, always_sni: false }
    }

    /// A connection to `host:port`, resuming the last session there.
    pub(crate) fn ssl(&self, host: &str, port: i32, sni: Option<&str>) -> Result<Ssl, ErrorStack> {
        let mut ssl = Ssl::new(&self.ctx)?;
        if let Some(name) = sni.filter(|_| self.always_sni || !NO_SNI.load(Ordering::SeqCst)) {
            // A name the library will not carry goes unsent.
            let _ = ssl.set_hostname(name);
        }
        if let (Some(kept), Some(index)) = (&self.sessions, *SESSION_KEY) {
            let key = format!("{}:{port}", host.to_lowercase());
            if let Some(session) = kept.lock().get(&key) {
                // SAFETY: every session kept was made by this context's connections (see `new`).
                let _ = unsafe { ssl.set_session(session) };
            }
            ssl.set_ex_data(index, key);
        }
        Ok(ssl)
    }
}

struct ClientKey {
    chain: Vec<X509>,
    key: PKey<Private>,
}

impl ClientKey {
    fn offer(&self, b: &mut SslContextBuilder) -> Result<(), String> {
        let offered = (|| {
            b.set_certificate(&self.chain[0])?;
            for c in &self.chain[1..] {
                b.add_extra_chain_cert(c.clone())?;
            }
            b.set_private_key(&self.key)
        })();
        offered.map_err(|e: ErrorStack| e.to_string())
    }
}

static CONTEXTS: LazyLock<Mutex<HashMap<String, Arc<TlsContext>>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
/// Off until the startup settings say otherwise.
static UNBLOCK: AtomicBool = AtomicBool::new(false);
static NO_SNI: AtomicBool = AtomicBool::new(false);
static RENEGOTIATION: AtomicBool = AtomicBool::new(false);
static SEEN: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(|| Mutex::new(HashSet::new()));
static REMEMBERING: Mutex<()> = Mutex::new(());
/// Where a connection keeps its key in `sessions`.
static SESSION_KEY: LazyLock<Option<Index<Ssl, String>>> = LazyLock::new(|| Ssl::new_ex_index().ok());
static SYSTEM_ROOTS: LazyLock<Vec<X509>> = LazyLock::new(|| {
    let found = rustls_native_certs::load_native_certs();
    let roots: Vec<X509> = found.certs.iter().filter_map(|c| X509::from_der(c).ok()).collect();
    super::Debug::log(&format!("TLS: {} trusted roots loaded from the system store", roots.len()));
    for e in &found.errors {
        super::Debug::error("TLS: part of the system trust store could not be read", Some(e));
    }
    roots
});

/// Windows installs many roots only when a chain first needs one, so a chain with an unknown issuer
/// is put to Windows' own chain engine, which fetches them. Names and usage are still checked here.
#[cfg(windows)]
fn windows_trusts(ctx: &mut openssl::x509::X509StoreContextRef) -> bool {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Security::Cryptography::*;
    // 2, 20 and 21: no issuer for a certificate in the chain; 19: its root came along but is not in our store.
    if !matches!(ctx.error().as_raw(), 2 | 19 | 20 | 21) {
        return false;
    }
    let sent = openssl::x509::X509StoreContext::ssl_idx().ok().and_then(|i| ctx.ex_data(i)).and_then(|ssl| ssl.peer_cert_chain());
    let ders: Vec<Vec<u8>> = sent.into_iter().flatten().filter_map(|c| c.to_der().ok()).collect();
    if ders.is_empty() {
        return false;
    }
    let encoding = X509_ASN_ENCODING | PKCS_7_ASN_ENCODING;
    // SAFETY: every handle made here is released here; the buffers outlive the calls that read them.
    let trusted = unsafe {
        let store = CertOpenStore(CERT_STORE_PROV_MEMORY, 0, 0, 0, null());
        if store.is_null() {
            return false;
        }
        let mut leaf = null_mut();
        for (i, d) in ders.iter().enumerate() {
            CertAddEncodedCertificateToStore(store, encoding, d.as_ptr(), d.len() as u32, CERT_STORE_ADD_ALWAYS, if i == 0 { &raw mut leaf } else { null_mut() });
        }
        let mut ok = false;
        let para = CERT_CHAIN_PARA { cbSize: size_of::<CERT_CHAIN_PARA>() as u32, ..Default::default() };
        let mut chain = null_mut();
        if !leaf.is_null() && CertGetCertificateChain(null_mut(), leaf, null(), store, &para, 0, null(), &mut chain) != 0 {
            let mut server = HTTPSPolicyCallbackData {
                Anonymous: HTTPSPolicyCallbackData_0 { cbSize: size_of::<HTTPSPolicyCallbackData>() as u32 },
                dwAuthType: AUTHTYPE_SERVER,
                ..Default::default()
            };
            let policy = CERT_CHAIN_POLICY_PARA { cbSize: size_of::<CERT_CHAIN_POLICY_PARA>() as u32, dwFlags: 0, pvExtraPolicyPara: (&raw mut server).cast() };
            let mut status = CERT_CHAIN_POLICY_STATUS { cbSize: size_of::<CERT_CHAIN_POLICY_STATUS>() as u32, ..Default::default() };
            ok = CertVerifyCertificateChainPolicy(CERT_CHAIN_POLICY_SSL, chain, &policy, &mut status) != 0 && status.dwError == 0;
            CertFreeCertificateChain(chain);
        }
        if !leaf.is_null() {
            CertFreeCertificateContext(leaf);
        }
        CertCloseStore(store, 0);
        ok
    };
    if trusted {
        ctx.set_error(openssl::x509::X509VerifyResult::OK);
    }
    trusted
}

/// `SSL_OP_LEGACY_SERVER_CONNECT`, which the bindings do not name.
const LEGACY_SERVER_CONNECT: SslOptions = SslOptions::from_bits_retain(0x4);

/// Trusts every certificate or, given the custom authorities (`TLS_CA` rows), checks them.
fn context_builder(ca_rows: Option<&str>) -> Result<SslContextBuilder, ErrorStack> {
    let mut b = SslContextBuilder::new(SslMethod::tls_client())?;
    // Unblocked, everything there is (security level 0); otherwise no SSLv3, TLS 1.0 or 1.1, anonymous
    // or NULL suites, MD5 or short keys (level 1).
    b.set_security_level(if UNBLOCK.load(Ordering::SeqCst) { 0 } else { 1 });
    b.set_min_proto_version(Some(SslVersion::TLS1))?;
    // Old servers without secure renegotiation are still talked to, and an end without close_notify
    // ends the stream.
    let mut options = SslOptions::IGNORE_UNEXPECTED_EOF | LEGACY_SERVER_CONNECT;
    if RENEGOTIATION.load(Ordering::SeqCst) {
        options |= SslOptions::ALLOW_UNSAFE_LEGACY_RENEGOTIATION;
    }
    b.set_options(options);
    match ca_rows {
        None => b.set_verify(SslVerifyMode::NONE),
        Some(rows) => {
            b.set_verify(SslVerifyMode::PEER);
            #[cfg(windows)]
            b.set_verify_callback(SslVerifyMode::PEER, |ok, ctx| ok || windows_trusts(ctx));
            let store = b.cert_store_mut();
            for c in SYSTEM_ROOTS.iter() {
                let _ = store.add_cert(c.clone());
            }
            for line in split_rows(rows, "\n") {
                let c = line.split('\t').collect::<Vec<_>>();
                if c.len() < 2 || c[1].trim().is_empty() {
                    continue;
                }
                match read_certificates(c[1]) {
                    Ok(certs) => certs.into_iter().for_each(|x| {
                        let _ = store.add_cert(x);
                    }),
                    Err(e) => super::Debug::error(&format!("custom CA certificate could not be read from {}", c[1]), Some(&NetError::Other(e))),
                }
            }
            // Every certificate trusted is an anchor, a root or not.
            store.set_flags(X509VerifyFlags::PARTIAL_CHAIN)?;
        }
    }
    Ok(b)
}

/// PEM blocks, or one DER certificate.
fn read_certificates(file: &str) -> Result<Vec<X509>, String> {
    let data = std::fs::read(file).map_err(|e| format!("{file} ({})", os_message(&e)))?;
    if data.windows(10).any(|w| w == b"-----BEGIN") {
        return X509::stack_from_pem(&data).map_err(|e| e.to_string());
    }
    if data.is_empty() {
        return Ok(Vec::new());
    }
    X509::from_der(&data).map(|x| vec![x]).map_err(|e| e.to_string())
}

fn client_key(file: &str, password: &str) -> Result<Option<ClientKey>, String> {
    let Some(entry) = key_entry(file, password)? else { return Ok(None) };
    let chain = entry.chain.iter().map(|d| X509::from_der(d)).collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?;
    let key = PKey::private_key_from_pkcs8(&entry.key).map_err(|e| e.to_string())?;
    Ok(Some(ClientKey { chain, key }))
}

/// An address literal is checked against the certificate's IP addresses, a name against its names.
pub(crate) fn check_identity(ssl: &mut SslRef, host: &str) -> Result<(), ErrorStack> {
    let h = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')).unwrap_or(host);
    match h.parse::<IpAddr>() {
        Ok(ip) => ssl.param_mut().set_ip(ip),
        Err(_) => ssl.param_mut().set_host(h),
    }
}

/// Newest first, by the names the settings store.
const PROTOCOLS: [(&str, SslVersion); 5] =
    [("TLSv1.3", SslVersion::TLS1_3), ("TLSv1.2", SslVersion::TLS1_2), ("TLSv1.1", SslVersion::TLS1_1), ("TLSv1", SslVersion::TLS1), ("SSLv3", SslVersion::SSL3)];

/// Offered when asking the library what it speaks.
const TLS13_SUITES: &str = "TLS_AES_256_GCM_SHA384:TLS_AES_128_GCM_SHA256:TLS_CHACHA20_POLY1305_SHA256:TLS_AES_128_CCM_SHA256:TLS_AES_128_CCM_8_SHA256";

/// The cipher suites in the order the settings list them, by the names they store.
const SUITE_ORDER: [&str; 91] = [
    "TLS_AES_256_GCM_SHA384",
    "TLS_AES_128_GCM_SHA256",
    "TLS_CHACHA20_POLY1305_SHA256",
    "TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384",
    "TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256",
    "TLS_ECDHE_ECDSA_WITH_CHACHA20_POLY1305_SHA256",
    "TLS_ECDHE_RSA_WITH_AES_256_GCM_SHA384",
    "TLS_ECDHE_RSA_WITH_CHACHA20_POLY1305_SHA256",
    "TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256",
    "TLS_DHE_RSA_WITH_AES_256_GCM_SHA384",
    "TLS_DHE_RSA_WITH_CHACHA20_POLY1305_SHA256",
    "TLS_DHE_DSS_WITH_AES_256_GCM_SHA384",
    "TLS_DHE_RSA_WITH_AES_128_GCM_SHA256",
    "TLS_DHE_DSS_WITH_AES_128_GCM_SHA256",
    "TLS_ECDHE_ECDSA_WITH_AES_256_CBC_SHA384",
    "TLS_ECDHE_RSA_WITH_AES_256_CBC_SHA384",
    "TLS_ECDHE_ECDSA_WITH_AES_128_CBC_SHA256",
    "TLS_ECDHE_RSA_WITH_AES_128_CBC_SHA256",
    "TLS_DHE_RSA_WITH_AES_256_CBC_SHA256",
    "TLS_DHE_DSS_WITH_AES_256_CBC_SHA256",
    "TLS_DHE_RSA_WITH_AES_128_CBC_SHA256",
    "TLS_DHE_DSS_WITH_AES_128_CBC_SHA256",
    "TLS_ECDH_ECDSA_WITH_AES_256_GCM_SHA384",
    "TLS_ECDH_RSA_WITH_AES_256_GCM_SHA384",
    "TLS_ECDH_ECDSA_WITH_AES_128_GCM_SHA256",
    "TLS_ECDH_RSA_WITH_AES_128_GCM_SHA256",
    "TLS_ECDH_ECDSA_WITH_AES_256_CBC_SHA384",
    "TLS_ECDH_RSA_WITH_AES_256_CBC_SHA384",
    "TLS_ECDH_ECDSA_WITH_AES_128_CBC_SHA256",
    "TLS_ECDH_RSA_WITH_AES_128_CBC_SHA256",
    "TLS_ECDHE_ECDSA_WITH_AES_256_CBC_SHA",
    "TLS_ECDHE_RSA_WITH_AES_256_CBC_SHA",
    "TLS_ECDHE_ECDSA_WITH_AES_128_CBC_SHA",
    "TLS_ECDHE_RSA_WITH_AES_128_CBC_SHA",
    "TLS_DHE_RSA_WITH_AES_256_CBC_SHA",
    "TLS_DHE_DSS_WITH_AES_256_CBC_SHA",
    "TLS_DHE_RSA_WITH_AES_128_CBC_SHA",
    "TLS_DHE_DSS_WITH_AES_128_CBC_SHA",
    "TLS_ECDH_ECDSA_WITH_AES_256_CBC_SHA",
    "TLS_ECDH_RSA_WITH_AES_256_CBC_SHA",
    "TLS_ECDH_ECDSA_WITH_AES_128_CBC_SHA",
    "TLS_ECDH_RSA_WITH_AES_128_CBC_SHA",
    "TLS_RSA_WITH_AES_256_GCM_SHA384",
    "TLS_RSA_WITH_AES_128_GCM_SHA256",
    "TLS_RSA_WITH_AES_256_CBC_SHA256",
    "TLS_RSA_WITH_AES_128_CBC_SHA256",
    "TLS_RSA_WITH_AES_256_CBC_SHA",
    "TLS_RSA_WITH_AES_128_CBC_SHA",
    "TLS_ECDHE_ECDSA_WITH_3DES_EDE_CBC_SHA",
    "TLS_ECDHE_RSA_WITH_3DES_EDE_CBC_SHA",
    "SSL_DHE_RSA_WITH_3DES_EDE_CBC_SHA",
    "SSL_DHE_DSS_WITH_3DES_EDE_CBC_SHA",
    "TLS_ECDH_ECDSA_WITH_3DES_EDE_CBC_SHA",
    "TLS_ECDH_RSA_WITH_3DES_EDE_CBC_SHA",
    "SSL_RSA_WITH_3DES_EDE_CBC_SHA",
    "TLS_DH_anon_WITH_AES_256_GCM_SHA384",
    "TLS_DH_anon_WITH_AES_128_GCM_SHA256",
    "TLS_DH_anon_WITH_AES_256_CBC_SHA256",
    "TLS_ECDH_anon_WITH_AES_256_CBC_SHA",
    "TLS_DH_anon_WITH_AES_256_CBC_SHA",
    "TLS_DH_anon_WITH_AES_128_CBC_SHA256",
    "TLS_ECDH_anon_WITH_AES_128_CBC_SHA",
    "TLS_DH_anon_WITH_AES_128_CBC_SHA",
    "TLS_ECDH_anon_WITH_3DES_EDE_CBC_SHA",
    "SSL_DH_anon_WITH_3DES_EDE_CBC_SHA",
    "TLS_ECDHE_ECDSA_WITH_RC4_128_SHA",
    "TLS_ECDHE_RSA_WITH_RC4_128_SHA",
    "SSL_RSA_WITH_RC4_128_SHA",
    "TLS_ECDH_ECDSA_WITH_RC4_128_SHA",
    "TLS_ECDH_RSA_WITH_RC4_128_SHA",
    "SSL_RSA_WITH_RC4_128_MD5",
    "TLS_ECDH_anon_WITH_RC4_128_SHA",
    "SSL_DH_anon_WITH_RC4_128_MD5",
    "SSL_RSA_WITH_DES_CBC_SHA",
    "SSL_DHE_RSA_WITH_DES_CBC_SHA",
    "SSL_DHE_DSS_WITH_DES_CBC_SHA",
    "SSL_DH_anon_WITH_DES_CBC_SHA",
    "SSL_RSA_EXPORT_WITH_DES40_CBC_SHA",
    "SSL_DHE_RSA_EXPORT_WITH_DES40_CBC_SHA",
    "SSL_DHE_DSS_EXPORT_WITH_DES40_CBC_SHA",
    "SSL_DH_anon_EXPORT_WITH_DES40_CBC_SHA",
    "SSL_RSA_EXPORT_WITH_RC4_40_MD5",
    "SSL_DH_anon_EXPORT_WITH_RC4_40_MD5",
    "TLS_RSA_WITH_NULL_SHA256",
    "TLS_ECDHE_ECDSA_WITH_NULL_SHA",
    "TLS_ECDHE_RSA_WITH_NULL_SHA",
    "SSL_RSA_WITH_NULL_SHA",
    "TLS_ECDH_ECDSA_WITH_NULL_SHA",
    "TLS_ECDH_RSA_WITH_NULL_SHA",
    "TLS_ECDH_anon_WITH_NULL_SHA",
    "SSL_RSA_WITH_NULL_MD5",
];

struct Suite {
    /// The name the settings store.
    name: String,
    openssl: &'static str,
    /// The oldest protocol it runs on, an index into [`PROTOCOLS`].
    oldest: usize,
}

impl Suite {
    fn tls13(&self) -> bool {
        self.oldest == 0
    }

    /// `protocol` is an index into [`PROTOCOLS`].
    fn runs_on(&self, protocol: usize) -> bool {
        if self.tls13() { protocol == 0 } else { (1..=self.oldest).contains(&protocol) }
    }
}

/// What the library can speak, found by having it write a hello of each kind.
struct Supported {
    /// Indexes into [`PROTOCOLS`].
    protocols: Vec<usize>,
    suites: Vec<Suite>,
}

static SUPPORTED: LazyLock<Supported> = LazyLock::new(|| {
    let protocols: Vec<usize> = (0..PROTOCOLS.len())
        .filter(|&i| {
            client_hello(|b| {
                b.set_min_proto_version(Some(PROTOCOLS[i].1))?;
                b.set_max_proto_version(Some(PROTOCOLS[i].1))?;
                b.set_cipher_list("ALL:COMPLEMENTOFALL")
            })
            .is_some()
        })
        .collect();
    let oldest = protocols.last().map(|&i| PROTOCOLS[i].1);
    let mut suites = Vec::new();
    if let Some((s, hello)) = client_hello(|b| {
        b.set_min_proto_version(oldest)?;
        b.set_cipher_list("ALL:COMPLEMENTOFALL")?;
        b.set_ciphersuites(TLS13_SUITES)
    }) && let Some(list) = offered_suites(&hello).and_then(|b| s.ssl().bytes_to_cipher_list(b, false).ok())
    {
        for c in &list.suites {
            let Some(iana) = c.standard_name() else { continue };
            // The suites of SSL 3.0 keep that name.
            let name = match iana.strip_prefix("TLS_") {
                Some(rest) if u16::from_be_bytes(c.protocol_id()) <= 0x1D => format!("SSL_{rest}"),
                _ => iana.to_string(),
            };
            let oldest = match c.version() {
                "TLSv1.3" => 0,
                "TLSv1.2" => 1,
                "TLSv1.1" => 2,
                "TLSv1" | "TLSv1.0" => 3,
                _ => 4,
            };
            suites.push(Suite { name, openssl: c.name(), oldest });
        }
    }
    // Those not listed follow in the library's order.
    suites.sort_by_key(|s| SUITE_ORDER.iter().position(|n| *n == s.name).unwrap_or(SUITE_ORDER.len()));
    Supported { protocols, suites }
});

impl Supported {
    /// `None` leaves the context's own. The library takes a range of versions, from the oldest offered
    /// that an enabled suite runs on to the newest.
    fn enable(&self, ssl: &mut SslRef, protocols: Option<&[String]>, suites: Option<&[String]>) -> Result<(), ErrorStack> {
        if self.protocols.is_empty() {
            return Ok(());
        }
        let enabled = self.protocols.iter().copied().filter(|&i| match protocols {
            Some(p) => p.iter().any(|n| n == PROTOCOLS[i].0),
            // The context's own: TLSv1 and up.
            None => i <= 3,
        });
        let chosen: Option<Vec<&Suite>> = suites.map(|c| self.suites.iter().filter(|s| c.contains(&s.name)).collect());
        let offered: Vec<usize> = enabled.filter(|&i| chosen.as_ref().is_none_or(|c| c.iter().any(|s| s.runs_on(i)))).collect();
        match (offered.first(), offered.last()) {
            (Some(&newest), Some(&oldest)) => {
                ssl.set_min_proto_version(Some(PROTOCOLS[oldest].1))?;
                ssl.set_max_proto_version(Some(PROTOCOLS[newest].1))?;
            }
            // Nothing can be negotiated: let the handshake fail.
            _ => {
                ssl.set_min_proto_version(Some(SslVersion::TLS1_3))?;
                ssl.set_max_proto_version(Some(SslVersion::TLS1_2))?;
            }
        }
        if let Some(chosen) = chosen {
            let names = |tls13: bool| chosen.iter().filter(|s| s.tls13() == tls13).map(|s| s.openssl).collect::<Vec<_>>().join(":");
            let (newer, older) = (names(true), names(false));
            if !newer.is_empty() {
                ssl.set_ciphersuites(&newer)?;
            }
            if !older.is_empty() {
                ssl.set_cipher_list(&older)?;
            }
        }
        Ok(())
    }
}

/// The hello a client set up by `setup` writes, at security level 0, with the connection that wrote it.
fn client_hello(setup: impl FnOnce(&mut SslContextBuilder) -> Result<(), ErrorStack>) -> Option<(SslStream<MemIo>, Vec<u8>)> {
    let mut b = SslContextBuilder::new(SslMethod::tls_client()).ok()?;
    b.set_security_level(0);
    setup(&mut b).ok()?;
    let ctx = b.build();
    let mut s = SslStream::new(Ssl::new(&ctx).ok()?, MemIo::default()).ok()?;
    match s.connect() {
        Err(e) if e.code() == ErrorCode::WANT_READ => {}
        _ => return None,
    }
    let hello = std::mem::take(&mut s.get_mut().pending);
    (!hello.is_empty()).then_some((s, hello))
}

/// The cipher suites field of a ClientHello record.
fn offered_suites(record: &[u8]) -> Option<&[u8]> {
    if record.first() != Some(&22) || record.get(5) != Some(&1) {
        return None;
    }
    // Record header 5, handshake header 4, version 2, random 32, then the session id.
    let at = 5 + 4 + 2 + 32;
    let at = at + 1 + usize::from(*record.get(at)?);
    let n = usize::from(u16::from_be_bytes([*record.get(at)?, *record.get(at + 1)?]));
    record.get(at + 2..at + 2 + n)
}

/// `eof` says the connection's end was read.
pub(crate) fn tls_failure(ssl: &SslRef, e: ssl::Error, host: &str, eof: bool) -> NetError {
    if let Some(stack) = e.ssl_error() {
        let errors = stack.errors();
        // ERR_LIB_SSL: the library's own reasons, not a system error's number.
        if let Some(m) = errors.iter().filter(|x| x.library_code() == 20).find_map(|x| reason_message(ssl, x.reason_code(), host)) {
            return NetError::Tls(m);
        }
        let m = errors.iter().find_map(|x| x.reason()).map_or_else(|| stack.to_string(), str::to_string);
        return NetError::Tls(m);
    }
    let closed = e.code() == ErrorCode::ZERO_RETURN;
    match e.into_io_error() {
        Ok(io) => NetError::from(io),
        Err(_) if closed && !eof => NetError::Tls("Received close_notify during handshake".into()),
        Err(_) => NetError::Tls("Remote host terminated the handshake".into()),
    }
}

fn reason_message(ssl: &SslRef, reason: i32, host: &str) -> Option<String> {
    Some(match reason {
        // A fatal alert from the peer (SSL_AD_REASON_OFFSET + its description).
        1000..=1255 => format!("Received fatal alert: {}", alert_name(reason - 1000)),
        // SSL_R_CERTIFICATE_VERIFY_FAILED
        134 => verify_message(ssl, host),
        // SSL_R_WRONG_VERSION_NUMBER: what came back was not TLS.
        267 => "Unsupported or unrecognized SSL message".into(),
        // SSL_R_NO_CIPHERS_AVAILABLE, SSL_R_NO_PROTOCOLS_AVAILABLE
        181 | 191 => "No appropriate protocol (protocol is disabled or cipher suites are inappropriate)".into(),
        // SSL_R_UNEXPECTED_EOF_WHILE_READING
        294 => "Remote host terminated the handshake".into(),
        _ => return None,
    })
}

fn verify_message(ssl: &SslRef, host: &str) -> String {
    let h = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')).unwrap_or(host);
    let leaf = ssl.peer_certificate().or_else(|| ssl.peer_cert_chain().and_then(|c| c.iter().next().map(|x| x.to_owned())));
    let names = leaf.as_ref().and_then(|x| x.subject_alt_names());
    let result = ssl.verify_result();
    match result.as_raw() {
        // X509_V_ERR_HOSTNAME_MISMATCH
        62 if names.as_ref().is_some_and(|n| n.iter().any(|g| g.dnsname().is_some())) => {
            format!("No subject alternative DNS name matching {h} found.")
        }
        62 => format!("No name matching {h} found"),
        // X509_V_ERR_IP_ADDRESS_MISMATCH
        64 if names.as_ref().is_some_and(|n| !n.is_empty()) => format!("No subject alternative names matching IP address {h} found"),
        64 => "No subject alternative names present".into(),
        // No path to a trusted authority.
        2 | 18 | 19 | 20 | 21 | 27 => "PKIX path building failed: unable to find valid certification path to requested target".into(),
        // X509_V_ERR_CERT_NOT_YET_VALID, X509_V_ERR_CERT_HAS_EXPIRED
        9 | 10 => "PKIX path validation failed: validity check failed".into(),
        _ => result.error_string().to_string(),
    }
}

fn alert_name(id: i32) -> String {
    let name = match id {
        0 => "close_notify",
        10 => "unexpected_message",
        20 => "bad_record_mac",
        21 => "decryption_failed",
        22 => "record_overflow",
        30 => "decompression_failure",
        40 => "handshake_failure",
        41 => "no_certificate",
        42 => "bad_certificate",
        43 => "unsupported_certificate",
        44 => "certificate_revoked",
        45 => "certificate_expired",
        46 => "certificate_unknown",
        47 => "illegal_parameter",
        48 => "unknown_ca",
        49 => "access_denied",
        50 => "decode_error",
        51 => "decrypt_error",
        60 => "export_restriction",
        70 => "protocol_version",
        71 => "insufficient_security",
        80 => "internal_error",
        86 => "inappropriate_fallback",
        90 => "user_canceled",
        100 => "no_renegotiation",
        109 => "missing_extension",
        110 => "unsupported_extension",
        111 => "certificate_unobtainable",
        112 => "unrecognized_name",
        113 => "bad_certificate_status_response",
        114 => "bad_certificate_hash_value",
        115 => "unknown_psk_identity",
        116 => "certificate_required",
        120 => "no_application_protocol",
        _ => return format!("UNKNOWN ALERT ({id})"),
    };
    name.to_string()
}

struct KeyEntry {
    alias: String,
    chain: Vec<Vec<u8>>,
    key: Vec<u8>,
}

/// Aliases are lower-cased, and the chain is ordered by issuer.
fn key_entry(file: &str, password: &str) -> Result<Option<KeyEntry>, String> {
    let data = std::fs::read(file).map_err(|e| format!("{file} ({})", os_message(&e)))?;
    let archive = Pkcs12Archive::from_pkcs12(&data, password).map_err(|e| match e {
        p12_keystore::error::Error::MacError(_) => "keystore password was incorrect".to_string(),
        e => e.to_string(),
    })?;
    let names = |der: &[u8]| -> Option<(Vec<u8>, Vec<u8>)> {
        let (_, c) = X509Certificate::from_der(der).ok()?;
        Some((c.subject().as_raw().to_vec(), c.issuer().as_raw().to_vec()))
    };
    let mut unnamed = 0;
    for k in &archive.keys {
        let alias = match &k.friendly_name {
            Some(n) => n.to_lowercase(),
            None => {
                unnamed += 1;
                unnamed.to_string()
            }
        };
        let by_id = archive.certs.iter().find(|c| k.local_key_id.as_ref().is_some_and(|id| c.local_key_id.as_deref() == Some(id.0.as_slice())));
        let by_name = || archive.certs.iter().find(|c| k.friendly_name.is_some() && c.friendly_name == k.friendly_name);
        let Some(leaf) = by_id.or_else(by_name) else { continue };
        let mut chain = vec![leaf.cert.as_der().to_vec()];
        let mut cur = leaf.cert.as_der().to_vec();
        while let Some((subject, issuer)) = names(&cur) {
            if subject == issuer {
                break;
            }
            let Some(next) = archive.certs.iter().find(|c| names(c.cert.as_der()).is_some_and(|(s, _)| s == issuer)) else {
                break;
            };
            if chain.iter().any(|d| d == next.cert.as_der()) {
                break;
            }
            chain.push(next.cert.as_der().to_vec());
            cur = next.cert.as_der().to_vec();
        }
        return Ok(Some(KeyEntry { alias, chain, key: k.key.as_der().to_vec() }));
    }
    Ok(None)
}

fn key_algorithm(spki: &SubjectPublicKeyInfo) -> String {
    let oid = spki.algorithm.algorithm.to_id_string();
    match oid.as_str() {
        "1.2.840.113549.1.1.1" => "RSA",
        "1.2.840.113549.1.1.10" => "RSASSA-PSS",
        "1.2.840.10045.2.1" => "EC",
        "1.2.840.10040.4.1" => "DSA",
        "1.3.101.112" | "1.3.101.113" => "EdDSA",
        "1.3.101.110" | "1.3.101.111" => "XDH",
        _ => return oid,
    }
    .to_string()
}

fn clean(s: &str) -> String {
    s.replace(['\t', '\n'], " ")
}

/// The first CN, or the whole name when it has none.
fn common_name(name: &X509Name) -> String {
    name.iter_common_name().next().map_or_else(|| rfc2253(name), |cn| String::from_utf8_lossy(cn.attr_value().data).into_owned())
}

/// RFC 2253, the last RDN first.
fn rfc2253(name: &X509Name) -> String {
    let rdns: Vec<String> = name.iter_rdn().map(|rdn| rdn.iter().map(|a| ava_rfc2253(a.attr_type().to_id_string(), a.attr_value())).collect::<Vec<_>>().join("+")).collect();
    rdns.into_iter().rev().collect::<Vec<_>>().join(",")
}

fn ava_rfc2253(oid: String, value: &Any) -> String {
    let keyword = match oid.as_str() {
        "2.5.4.3" => "CN",
        "2.5.4.6" => "C",
        "2.5.4.7" => "L",
        "2.5.4.8" => "ST",
        "2.5.4.10" => "O",
        "2.5.4.11" => "OU",
        "2.5.4.9" => "STREET",
        "0.9.2342.19200300.100.1.25" => "DC",
        "0.9.2342.19200300.100.1.1" => "UID",
        _ => "",
    };
    // PrintableString, T61String, IA5String, GeneralString, BMPString, UTF8String, UniversalString.
    let string = value.header.class() == Class::Universal && matches!(value.header.tag().0, 19 | 20 | 22 | 27 | 30 | 12 | 28);
    if keyword.is_empty() || !string {
        // The value's whole DER encoding, in hex.
        let mut der: Vec<u8> = match value.header.raw_tag() {
            Some(t) => t.to_vec(),
            None => vec![((value.header.class() as u8) << 6) | if value.header.is_constructed() { 0x20 } else { 0 } | (value.header.tag().0 as u8 & 0x1f)],
        };
        let len = value.data.len();
        if len < 128 {
            der.push(len as u8);
        } else {
            let b = len.to_be_bytes();
            let skip = b.iter().take_while(|x| **x == 0).count();
            der.push(0x80 | (b.len() - skip) as u8);
            der.extend_from_slice(&b[skip..]);
        }
        der.extend_from_slice(value.data);
        let key = if keyword.is_empty() { oid.as_str() } else { keyword };
        return format!("{key}=#{}", Bytes::to_hex(&der));
    }
    let mut escaped: Vec<char> = Vec::new();
    for c in String::from_utf8_lossy(value.data).chars() {
        if ",=+<>#;\"\\".contains(c) {
            escaped.extend(['\\', c]);
        } else if c == '\0' {
            escaped.extend(['\\', '0', '0']);
        } else {
            escaped.push(c);
        }
    }
    // Leading and trailing spaces (and carriage returns) are escaped too.
    let lead = escaped.iter().position(|&c| c != ' ' && c != '\r').unwrap_or(escaped.len());
    let trail = escaped.iter().rposition(|&c| c != ' ' && c != '\r');
    let mut out = format!("{keyword}=");
    for (i, c) in escaped.iter().enumerate() {
        if i < lead || trail.is_none_or(|t| i > t) {
            out.push('\\');
        }
        out.push(*c);
    }
    out
}

impl NetworkConfig {
    /// The subject CN of the (first) certificate in a PEM or DER file.
    pub fn ca_certificate_name(file: &str) -> Result<String, String> {
        let first = read_certificates(file)?.into_iter().next().ok_or_else(|| "Empty input".to_string())?;
        let der = first.to_der().map_err(|e| e.to_string())?;
        let (_, cert) = X509Certificate::from_der(&der).map_err(|e| e.to_string())?;
        Ok(common_name(cert.subject()))
    }

    /// The text of the Server TLS certificate dialog, for a certificate in base64.
    pub fn certificate_details(base64: &str) -> Result<String, String> {
        use sha2::{Digest, Sha256};
        use x509_parser::extensions::GeneralName;
        let der = STANDARD.decode(base64).map_err(|e| e.to_string())?;
        let (_, x) = X509Certificate::from_der(&der).map_err(|e| e.to_string())?;
        let date = |t: &x509_parser::time::ASN1Time| super::date_text(t.timestamp() * 1000);
        let mut sb = String::new();
        sb += &format!("Subject:      {}\n", rfc2253(x.subject()));
        sb += &format!("Issuer:       {}\n", rfc2253(x.issuer()));
        sb += &format!("Serial:       {}\n", x.tbs_certificate.serial.to_str_radix(16));
        sb += &format!("Valid from:   {}\n", date(&x.validity().not_before));
        sb += &format!("Valid to:     {}\n", date(&x.validity().not_after));
        sb += &format!("Signature:    {}\n", signature_algorithm(&x.signature_algorithm.algorithm.to_id_string()));
        sb += &format!("Public key:   {}\n", key_algorithm(x.public_key()));
        if let Ok(Some(san)) = x.subject_alternative_name() {
            let names: Vec<String> = san
                .value
                .general_names
                .iter()
                .filter_map(|n| match n {
                    GeneralName::RFC822Name(v) => Some(format!("[1, {v}]")),
                    GeneralName::DNSName(v) => Some(format!("[2, {v}]")),
                    GeneralName::DirectoryName(v) => Some(format!("[4, {}]", rfc2253(v))),
                    GeneralName::URI(v) => Some(format!("[6, {v}]")),
                    GeneralName::IPAddress(b) => ip_text(b).map(|ip| format!("[7, {ip}]")),
                    GeneralName::RegisteredID(oid) => Some(format!("[8, {}]", oid.to_id_string())),
                    _ => None,
                })
                .collect();
            sb += &format!("Alt names:    [{}]\n", names.join(", "));
        }
        let fp: Vec<String> = Sha256::digest(&der).iter().map(|b| format!("{b:02X}")).collect();
        sb += &format!("SHA-256:      {}\n", fp.join(":"));
        Ok(sb)
    }
}

/// The OID itself when it has no name here.
fn signature_algorithm(oid: &str) -> String {
    match oid {
        "1.2.840.113549.1.1.4" => "MD5withRSA",
        "1.2.840.113549.1.1.5" => "SHA1withRSA",
        "1.2.840.113549.1.1.10" => "RSASSA-PSS",
        "1.2.840.113549.1.1.11" => "SHA256withRSA",
        "1.2.840.113549.1.1.12" => "SHA384withRSA",
        "1.2.840.113549.1.1.13" => "SHA512withRSA",
        "1.2.840.113549.1.1.14" => "SHA224withRSA",
        "1.2.840.10045.4.1" => "SHA1withECDSA",
        "1.2.840.10045.4.3.1" => "SHA224withECDSA",
        "1.2.840.10045.4.3.2" => "SHA256withECDSA",
        "1.2.840.10045.4.3.3" => "SHA384withECDSA",
        "1.2.840.10045.4.3.4" => "SHA512withECDSA",
        "1.2.840.10040.4.3" => "SHA1withDSA",
        "2.16.840.1.101.3.4.3.2" => "SHA256withDSA",
        "1.3.101.112" => "Ed25519",
        "1.3.101.113" => "Ed448",
        _ => return oid.to_string(),
    }
    .to_string()
}

fn ip_text(b: &[u8]) -> Option<String> {
    let v4 = <[u8; 4]>::try_from(b).map(IpAddr::from);
    v4.or_else(|_| <[u8; 16]>::try_from(b).map(IpAddr::from)).ok().map(host_address)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_download_context_ignores_the_suite_tls_knobs() {
        let was = UNBLOCK.swap(true, Ordering::SeqCst);
        let t = NetworkConfig::verifying_context().unwrap();
        UNBLOCK.store(was, Ordering::SeqCst);
        assert!(t.always_sni);
        let ssl = t.ssl("example.com", 443, Some("example.com")).unwrap();
        assert_eq!(ssl.ssl_context().security_level(), 1);
        assert_eq!(ssl.servername(openssl::ssl::NameType::HOST_NAME), Some("example.com"));
    }

    #[test]
    fn downloads_follow_https_proxy_unless_no_proxy_lists_the_host() {
        let p = proxy_from_env("http://us%40er:p+ss@proxy.corp:3128/", "", "storage.example").unwrap();
        assert_eq!((p.host.as_str(), p.port, p.user.as_str(), p.pass.as_str(), p.kind), ("proxy.corp", 3128, "us@er", "p+ss", UpstreamProxyType::Http));
        let p = proxy_from_env("[::1]:8080", "", "h").unwrap();
        assert_eq!((p.host.as_str(), p.port), ("::1", 8080), "no scheme is http");
        assert_eq!(proxy_from_env("http://proxy", "", "h").unwrap().port, 80);
        for (no, host) in [("example", "example"), (" .example ", "a.example"), ("x,EXAMPLE", "b.Example"), ("*", "any"), ("::1", "[::1]")] {
            assert!(proxy_from_env("proxy:1", no, host).is_none(), "{no:?} lists {host}");
        }
        assert!(proxy_from_env("proxy:1", "example", "notexample").is_some());
        assert!(proxy_from_env("socks5://proxy:1080", "", "h").is_none(), "only an HTTP proxy");
        assert!(proxy_from_env("", "", "h").is_none());
    }
}
