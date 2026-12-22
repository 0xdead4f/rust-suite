//! The interception proxy: an accept loop per listener and a thread per connection. CONNECT is answered with a
//! certificate minted by the [`CertificateAuthority`], or relayed untouched for a host on the TLS pass-through
//! list.

use std::borrow::Cow;
use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, BufWriter, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock, Weak, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use openssl::ssl::{ErrorCode, HandshakeError, Ssl, SslContextRef, SslRef, SslStream, SslVersion};
use parking_lot::{Mutex, MutexGuard, ReentrantMutex, RwLock};

use super::{
    CertificateAuthority, InterceptAction, InterceptPending, InterceptQueue, LocalAddresses, MatchReplaceRule, ProxyListener, ProxyListenerBind, ProxyRule, StartPage,
    TlsPassThrough, WebSocketConnection,
};
use crate::browser::{Browser, Gate};
use crate::core::http_client::{self, MemIo, closes, direct_address, explain, is_timeout, is_whole, read_body, read_byte, read_some};
use crate::core::{
    Bytes, ClientSocket, Debug, HttpClient, HttpClientOptions, HttpMessage, HttpMode, HttpService, JavaPattern, LogEntry, NetError, NetworkConfig, Settings, StreamSink,
    SuiteContext, os, rooted, split_url,
};
use crate::ui::text::truncate;

/// With this many connection threads busy, a new connection waits a moment for one to end and is then refused.
const MAX_POOL: usize = 400;
const MAX_STAGED: usize = 16;
const CLIENT_TIMEOUT: Duration = Duration::from_millis(120_000);

/// Told of each exchange the proxy records, on the connection's thread.
pub type ProxyServerObserver = Arc<dyn Fn(&Arc<LogEntry>) + Send + Sync>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProxyOptions {
    pub intercept_requests: bool,
    pub intercept_responses: bool,
    pub intercepting_enabled: bool,
    pub fix_request_newlines: bool,
    pub update_content_length_requests: bool,
    pub update_content_length_responses: bool,
    pub unpack_gzip: bool,
    pub http10: bool,
    pub log_out_of_scope: bool,
    pub strip_proxy_headers: bool,
    pub http10_responses: bool,
    pub close_responses: bool,
    pub close_requests: bool,
    pub remove_unsupported_encodings: bool,
    pub strip_ws_extensions: bool,
    pub unpack_requests: bool,
    pub disable_web_interface: bool,
    pub suppress_errors: bool,
    pub dont_log: bool,
    pub highlight_unhidden: bool,
    pub https_links_to_http: bool,
    pub remove_secure_flag: bool,
    pub match_replace_in_scope_only: bool,
    pub ws_match_replace_in_scope_only: bool,
    pub unhide_hidden_fields: bool,
    pub enable_disabled_fields: bool,
    pub remove_length_limits: bool,
    pub remove_js_validation: bool,
    pub remove_all_java_script: bool,
    pub remove_object_tags: bool,
    /// History keeps the original.
    pub strip_security_headers: bool,
}

impl Default for ProxyOptions {
    fn default() -> Self {
        ProxyOptions {
            intercept_requests: true,
            intercept_responses: false,
            intercepting_enabled: false,
            fix_request_newlines: false,
            update_content_length_requests: true,
            update_content_length_responses: true,
            unpack_gzip: true,
            http10: false,
            log_out_of_scope: true,
            strip_proxy_headers: true,
            http10_responses: false,
            close_responses: false,
            close_requests: false,
            remove_unsupported_encodings: true,
            strip_ws_extensions: true,
            unpack_requests: false,
            disable_web_interface: false,
            suppress_errors: false,
            dont_log: false,
            highlight_unhidden: false,
            https_links_to_http: false,
            remove_secure_flag: false,
            match_replace_in_scope_only: false,
            ws_match_replace_in_scope_only: false,
            unhide_hidden_fields: false,
            enable_disabled_fields: false,
            remove_length_limits: false,
            remove_js_validation: false,
            remove_all_java_script: false,
            remove_object_tags: false,
            strip_security_headers: false,
        }
    }
}

/// The CORS headers are deliberately left alone.
const SECURITY_RESPONSE_HEADERS: [&str; 8] = [
    "Content-Security-Policy",
    "Content-Security-Policy-Report-Only",
    "X-Frame-Options",
    "X-XSS-Protection",
    "Cross-Origin-Opener-Policy",
    "Cross-Origin-Embedder-Policy",
    "Cross-Origin-Resource-Policy",
    "X-WebKit-CSP",
];

/// SSLv3 is missing: this OpenSSL is built without it.
pub const SUPPORTED_PROTOCOLS: [&str; 4] = ["TLSv1", "TLSv1.1", "TLSv1.2", "TLSv1.3"];
const VERSIONS: [SslVersion; 4] = [SslVersion::TLS1, SslVersion::TLS1_1, SslVersion::TLS1_2, SslVersion::TLS1_3];

/// Parked for "show in browser", to answer its genuine URL or, without one, the sentinel itself.
#[derive(Clone)]
struct Staged {
    url: Option<String>,
    bytes: Vec<u8>,
}

/// The accept thread owns the socket; closing wakes it and waits until it lets the port go.
struct Bound {
    local: SocketAddr,
    closed: Arc<AtomicBool>,
    /// Disconnected once the accept thread is done.
    exited: mpsc::Receiver<()>,
    /// The connections it accepted, which end with it.
    accepted: Arc<Mutex<Vec<Weak<TcpStream>>>>,
}

impl Bound {
    fn close(self) {
        self.closed.store(true, Ordering::SeqCst);
        let ip = match self.local.ip() {
            IpAddr::V4(ip) if ip.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
            IpAddr::V6(ip) if ip.is_unspecified() => IpAddr::V6(Ipv6Addr::LOCALHOST),
            ip => ip,
        };
        if TcpStream::connect_timeout(&SocketAddr::new(ip, self.local.port()), Duration::from_secs(1)).is_ok() {
            let _ = self.exited.recv_timeout(Duration::from_secs(2));
        }
        for c in self.accepted.lock().iter().filter_map(Weak::upgrade) {
            let _ = c.shutdown(Shutdown::Both);
        }
    }
}

/// A listener of the suite's own browser: on the loopback address, in no list of listeners, and closed when dropped.
pub struct PrivateListener {
    pub port: i32,
    bound: Option<Bound>,
}

impl Drop for PrivateListener {
    fn drop(&mut self) {
        if let Some(bound) = self.bound.take() {
            bound.close();
        }
    }
}

pub struct ProxyServer {
    me: Weak<ProxyServer>,
    ctx: Arc<SuiteContext>,
    ca: Arc<CertificateAuthority>,
    intercept: Arc<InterceptQueue>,
    /// Connections running on threads of their own.
    busy: Arc<AtomicUsize>,
    listeners: Mutex<Vec<ProxyListener>>,
    sockets: Mutex<HashMap<i32, Bound>>,
    /// Reentrant: whoever hears an alert may start or stop listeners in turn.
    lifecycle: ReentrantMutex<()>,
    pub options: RwLock<ProxyOptions>,
    pub request_rules: RwLock<Vec<ProxyRule>>,
    pub response_rules: RwLock<Vec<ProxyRule>>,
    pub match_replace: RwLock<Vec<MatchReplaceRule>>,
    /// Shared with each WebSocket relay, so an edit reaches open connections.
    pub ws_match_replace: Arc<RwLock<Vec<MatchReplaceRule>>>,
    observer: RwLock<Option<ProxyServerObserver>>,
    listener_hooks: Mutex<Vec<Arc<dyn Fn() -> bool + Send + Sync>>>,
    show_by_token: Mutex<Vec<(String, Staged)>>,
    pending_show_by_url: Mutex<HashMap<String, Vec<u8>>>,
    /// When each failure a client may repeat without end was last reported.
    reported: Mutex<HashMap<String, Instant>>,
    browser: Arc<Browser>,
}

impl ProxyServer {
    pub fn new(ctx: &Arc<SuiteContext>, ca_dir: &Path) -> anyhow::Result<Arc<ProxyServer>> {
        let ca = CertificateAuthority::new(ca_dir)?;
        ca.set_legacy_protocols(ctx.settings().get_bool(NetworkConfig::TLS_UNBLOCK, true));
        if let Some(aside) = ca.set_aside() {
            ctx.alert(
                "proxy",
                &format!(
                    "The CA store could not be read, so a new CA certificate was generated. Install the new certificate in any \
                     browser or tool that trusted the old one. The unreadable store was kept as {}",
                    aside.display()
                ),
            );
        }
        let request_rules = vec![
            ProxyRule::new(true, "or", "file extension", "does not match", "(^gif$|^jpg$|^png$|^css$|^js$|^ico$|^svg$|^eot$|^woff$|^woff2$|^ttf$)"),
            ProxyRule::new(false, "or", "request", "contains parameters", ""),
            ProxyRule::new(false, "or", "HTTP method", "does not match", "(get|post)"),
            ProxyRule::new(false, "and", "URL", "is in target scope", ""),
        ];
        let response_rules = vec![
            ProxyRule::new(true, "or", "content type", "matches", "text"),
            ProxyRule::new(false, "or", "request", "was modified", ""),
            ProxyRule::new(false, "or", "request", "was intercepted", ""),
            ProxyRule::new(false, "and", "response code", "does not match", "^304$"),
            ProxyRule::new(false, "and", "URL", "is in target scope", ""),
        ];
        Ok(Arc::new_cyclic(|me| ProxyServer {
            me: me.clone(),
            ctx: ctx.clone(),
            ca: Arc::new(ca),
            intercept: Arc::new(InterceptQueue::new()),
            busy: Arc::new(AtomicUsize::new(0)),
            listeners: Mutex::new(vec![ProxyListener::new(Self::default_port())]),
            sockets: Mutex::new(HashMap::new()),
            lifecycle: ReentrantMutex::new(()),
            options: RwLock::new(ProxyOptions::default()),
            request_rules: RwLock::new(request_rules),
            response_rules: RwLock::new(response_rules),
            match_replace: RwLock::new(MatchReplaceRule::defaults()),
            ws_match_replace: Arc::new(RwLock::new(Vec::new())),
            observer: RwLock::new(None),
            listener_hooks: Mutex::new(Vec::new()),
            show_by_token: Mutex::new(Vec::new()),
            pending_show_by_url: Mutex::new(HashMap::new()),
            reported: Mutex::new(HashMap::new()),
            browser: Browser::new(me.clone()),
        }))
    }

    /// `RUSTSUITE_PORT` when it names a valid port, else [`ProxyListener::DEFAULT_PORT`].
    pub fn default_port() -> i32 {
        std::env::var("RUSTSUITE_PORT").ok().and_then(|v| Bytes::trim(&v).parse::<i32>().ok()).filter(|p| (1..=65535).contains(p)).unwrap_or(ProxyListener::DEFAULT_PORT)
    }

    /// Takes out the encodings the suite cannot unpack, so bodies stay readable.
    pub fn supported_encodings(accept_encoding: &str) -> String {
        let mut kept: Vec<&str> = Vec::new();
        for part in crate::core::split_rows(accept_encoding, ",") {
            let part = Bytes::trim(part);
            let name = Bytes::trim(part.split(';').next().unwrap_or_default()).to_lowercase();
            if matches!(name.as_str(), "gzip" | "deflate" | "identity" | "x-gzip") {
                kept.push(part);
            }
        }
        kept.join(", ")
    }

    /// Returns the sentinel URL to open. With `real_url` the sentinel redirects there and the stored response
    /// answers that one hit, so the browser shows the genuine address; without, the bytes are served at the
    /// sentinel.
    pub fn stage_show(&self, real_url: Option<&str>, response_bytes: Vec<u8>) -> String {
        // A version 4 UUID.
        let mut b: [u8; 16] = rand::random();
        b[6] = (b[6] & 0x0f) | 0x40;
        b[8] = (b[8] & 0x3f) | 0x80;
        let token: String = b.iter().map(|x| format!("{x:02x}")).collect();
        let mut staged = self.show_by_token.lock();
        staged.push((token.clone(), Staged { url: real_url.map(str::to_string), bytes: response_bytes }));
        if staged.len() > MAX_STAGED {
            staged.remove(0);
        }
        format!("http://rustsuite/show/{token}")
    }

    pub fn settings(&self) -> &Arc<Settings> {
        self.ctx.settings()
    }

    pub fn ca(&self) -> &Arc<CertificateAuthority> {
        &self.ca
    }

    /// The browser that runs inside the suite's own windows.
    pub fn browser(&self) -> &Arc<Browser> {
        &self.browser
    }

    pub fn ctx(&self) -> &Arc<SuiteContext> {
        &self.ctx
    }

    pub fn intercept_queue(&self) -> &Arc<InterceptQueue> {
        &self.intercept
    }

    /// Do not hold the guard while starting or stopping any.
    pub fn listeners(&self) -> MutexGuard<'_, Vec<ProxyListener>> {
        self.listeners.lock()
    }

    /// Call it after a change to the rules or their options: they travel with the project, and the tables
    /// that show them are drawn again.
    pub fn settings_edited(&self) {
        self.ctx.touch();
        self.listeners_changed();
    }

    /// The listeners as a project keeps them, each on the port asked for.
    pub fn saved_listeners(&self) -> Vec<ProxyListener> {
        self.listeners.lock().iter().map(Self::as_saved).collect()
    }

    /// Port 0 stands for [`default_port`](Self::default_port), which is the choice of each run.
    fn as_saved(l: &ProxyListener) -> ProxyListener {
        let port = l.moved_from.unwrap_or(l.port);
        ProxyListener { port: if port == Self::default_port() { 0 } else { port }, moved_from: None, ..l.clone() }
    }

    /// Puts the listeners of a project in place of these. One that is up here already stays up. A project
    /// that is not `trusted` brings the others stopped and on the loopback address; true when it asked for more.
    pub fn restore_listeners(&self, saved: Vec<ProxyListener>, trusted: bool) -> bool {
        let _sync = self.lifecycle.lock();
        let running = self.listeners.lock().iter().filter(|l| l.running).cloned().collect::<Vec<_>>();
        let (mut kept, gone): (Vec<_>, Vec<_>) = running.into_iter().partition(|l| saved.contains(&Self::as_saved(l)));
        for mut l in gone {
            self.stop_listener(&mut l);
        }
        let mut held = false;
        let restored = saved.into_iter().filter(|l| (0..=65535).contains(&l.port)).map(|l| {
            if let Some(i) = kept.iter().position(|k| Self::as_saved(k) == l) {
                return kept.swap_remove(i);
            }
            let port = if l.port == 0 { Self::default_port() } else { l.port };
            if trusted {
                return ProxyListener { port, ..l };
            }
            held |= l.running || l.bind != ProxyListenerBind::Loopback;
            ProxyListener { running: false, port, bind: ProxyListenerBind::Loopback, ..l }
        });
        *self.listeners.lock() = restored.collect();
        self.start_all();
        self.listeners_changed();
        held
    }

    pub fn set_observer(&self, o: ProxyServerObserver) {
        *self.observer.write() = Some(o);
    }

    /// Starts every listener that is switched on. One whose port is taken moves to the next free port and says so.
    pub fn start_all(&self) {
        // The list is not held while alerting: whoever hears the alert may read it.
        let mut i = 0;
        loop {
            let at = self.listeners.lock().get(i).cloned();
            let Some(mut l) = at else { break };
            if l.running {
                let wanted = l.port;
                if !self.sockets.lock().contains_key(&wanted)
                    && let Err(e) = bind_soon(&l, wanted)
                {
                    let next = self.next_free(&self.listeners.lock(), i, &l);
                    if next > 0 {
                        l.moved_from.get_or_insert(wanted);
                        l.port = next;
                        self.write_back(i, &l);
                        let why = if reserved(&e) { "is reserved by Windows or held by another program" } else { "is in use by another service" };
                        self.ctx.alert("proxy", &format!("port {wanted} {why}, so the proxy listener moved to port {next}"));
                    }
                }
                self.start_listener(&mut l);
                self.write_back(i, &l);
                self.listeners_changed();
            }
            i += 1;
        }
    }

    fn write_back(&self, i: usize, l: &ProxyListener) {
        if let Some(x) = self.listeners.lock().get_mut(i) {
            x.port = l.port;
            x.moved_from = l.moved_from;
            x.running = l.running;
        }
    }

    /// -1 when the next 200 are all taken: Windows reserves ports in blocks of 100.
    fn next_free(&self, list: &[ProxyListener], i: usize, l: &ProxyListener) -> i32 {
        for p in l.port + 1..=65535.min(l.port + 200) {
            let ours = list.iter().enumerate().any(|(j, o)| j != i && o.port == p);
            if !ours && !self.sockets.lock().contains_key(&p) && free(l, p).is_ok() {
                return p;
            }
        }
        -1
    }

    /// False when its port or address could not be taken.
    pub fn start(&self, cfg: &mut ProxyListener) -> bool {
        let ok = self.start_listener(cfg);
        self.listed(cfg);
        ok
    }

    fn start_listener(&self, cfg: &mut ProxyListener) -> bool {
        let _sync = self.lifecycle.lock();
        if self.sockets.lock().contains_key(&cfg.port) {
            cfg.running = true;
            return true;
        }
        match self.open(cfg) {
            Ok(bound) => {
                self.sockets.lock().insert(cfg.port, bound);
                cfg.running = true;
                self.ctx.alert("proxy", &format!("proxy service started on port {}", cfg.port));
                true
            }
            Err(e) => {
                cfg.running = false;
                self.ctx.alert("proxy", &start_failed(cfg.port, &e));
                false
            }
        }
    }

    /// Listen on a free port, where only what `gate` lets through goes on.
    pub fn listen_privately(&self, gate: Arc<Gate>) -> io::Result<PrivateListener> {
        let mut cfg = ProxyListener::new(0);
        let listener = bind(&cfg, 0)?;
        cfg.port = listener.local_addr()?.port().into();
        Ok(PrivateListener { port: cfg.port, bound: Some(self.accept_on(&cfg, listener, Some(gate))?) })
    }

    fn open(&self, cfg: &ProxyListener) -> io::Result<Bound> {
        self.accept_on(cfg, bind_soon(cfg, cfg.port)?, None)
    }

    /// `gate` goes with every connection to its end: one that outlives the listener is still held to it.
    fn accept_on(&self, cfg: &ProxyListener, listener: TcpListener, gate: Option<Arc<Gate>>) -> io::Result<Bound> {
        let local = listener.local_addr()?;
        let me = self.me.upgrade().ok_or_else(|| io::Error::other("the proxy is shutting down"))?;
        let closed = Arc::new(AtomicBool::new(false));
        let accepted = Arc::new(Mutex::new(Vec::new()));
        let (done, exited) = mpsc::channel::<()>();
        let (flag, conns, snapshot) = (closed.clone(), accepted.clone(), ProxyListener { running: true, ..cfg.clone() });
        thread::Builder::new().name(format!("proxy-accept-{}", cfg.port)).spawn(move || {
            let _done = done;
            me.accept_loop(&snapshot, listener, gate.as_ref(), &flag, &conns);
        })?;
        Ok(Bound { local, closed, exited, accepted })
    }

    pub fn stop(&self, cfg: &mut ProxyListener) {
        self.stop_listener(cfg);
        self.listed(cfg);
    }

    /// The list says whether `cfg` runs, if it is in there.
    fn listed(&self, cfg: &ProxyListener) {
        if let Some(l) = self.listeners.lock().iter_mut().find(|l| l.port == cfg.port) {
            l.running = cfg.running;
        }
        self.settings_edited();
    }

    fn stop_listener(&self, cfg: &mut ProxyListener) {
        let _sync = self.lifecycle.lock();
        let bound = self.sockets.lock().remove(&cfg.port);
        cfg.running = false;
        if let Some(b) = bound {
            b.close();
            self.ctx.alert("proxy", &format!("proxy service stopped on port {}", cfg.port));
        }
    }

    pub fn stop_all(&self) {
        let all = self.listeners.lock().clone();
        for (i, mut l) in all.into_iter().enumerate() {
            self.stop_listener(&mut l);
            self.write_back(i, &l);
            self.listeners_changed();
        }
        self.intercept.release_all(InterceptAction::Forward);
    }

    pub fn any_running(&self) -> bool {
        !self.sockets.lock().is_empty()
    }

    pub fn running_port(&self) -> Option<i32> {
        self.listeners.lock().iter().find(|l| l.running).map(|l| l.port)
    }

    /// Told of each change to the listeners and the rules, on the thread that made it, maybe while it holds
    /// [`listeners`](Self::listeners): the hook must not read them there. One that returns false is dropped.
    pub fn on_listeners_changed(&self, r: Arc<dyn Fn() -> bool + Send + Sync>) {
        self.listener_hooks.lock().push(r);
    }

    fn listeners_changed(&self) {
        self.listener_hooks.lock().retain(|h| h());
    }

    /// Empty when the listener names nothing usable.
    pub fn wanted_protocols(cfg: Option<&ProxyListener>) -> Vec<&'static str> {
        let Some(cfg) = cfg.filter(|c| !c.tls_protocols.trim().is_empty()) else { return Vec::new() };
        let mut wanted = Vec::new();
        for p in cfg.tls_protocols.split([',', ' ', '\t', '\n', '\u{0B}', '\u{0C}', '\r']) {
            let name = Bytes::trim(p);
            if let Some(known) = SUPPORTED_PROTOCOLS.iter().find(|s| **s == name)
                && !wanted.contains(known)
            {
                wanted.push(*known);
            }
        }
        wanted
    }

    /// Naming nothing usable leaves the defaults alone (`None`). OpenSSL takes a range, so the lowest to the
    /// highest named is set, and returned.
    pub fn apply_protocols(ssl: &mut SslRef, cfg: Option<&ProxyListener>) -> Option<(SslVersion, SslVersion)> {
        let wanted = Self::wanted_protocols(cfg);
        let at: Vec<usize> = wanted.iter().filter_map(|w| SUPPORTED_PROTOCOLS.iter().position(|s| s == w)).collect();
        let (lo, hi) = (VERSIONS[*at.iter().min()?], VERSIONS[*at.iter().max()?]);
        ssl.set_min_proto_version(Some(lo)).ok()?;
        ssl.set_max_proto_version(Some(hi)).ok()?;
        Some((lo, hi))
    }

    /// Exactly one blank line between headers and body, and no stray new lines after it.
    pub fn tidy_trailing_newlines(raw: &[u8]) -> Vec<u8> {
        let Some(sep) = Bytes::index_of(raw, b"\r\n\r\n") else { return raw.to_vec() };
        let mut body = &raw[sep + 4..];
        while body.ends_with(b"\r\n") {
            body = &body[..body.len() - 2];
        }
        while body.ends_with(b"\n") || body.ends_with(b"\r") {
            body = &body[..body.len() - 1];
        }
        Bytes::concat(&[&raw[..sep], b"\r\n\r\n", body])
    }

    pub fn summary(list: &[ProxyListener]) -> String {
        let running: Vec<String> = list.iter().filter(|l| l.running).map(ProxyListener::interface_label).collect();
        if running.is_empty() { "no proxy listeners are running - add one on the options tab".into() } else { format!("listening on {}", running.join(", ")) }
    }

    fn accept_loop(self: &Arc<Self>, cfg: &ProxyListener, listener: TcpListener, gate: Option<&Arc<Gate>>, closed: &AtomicBool, open: &Mutex<Vec<Weak<TcpStream>>>) {
        loop {
            let accepted = listener.accept();
            if closed.load(Ordering::SeqCst) {
                return;
            }
            match accepted {
                Ok((client, remote)) => {
                    let client = Arc::new(client);
                    open.lock().retain(|c| c.strong_count() > 0);
                    open.lock().push(Arc::downgrade(&client));
                    self.execute(cfg, gate.cloned(), client, remote);
                }
                // Out of descriptors, say: the connection stays queued, so an immediate retry would spin.
                Err(e) => {
                    Debug::log(&format!("proxy accept failed: {e}"));
                    thread::sleep(Duration::from_millis(50));
                }
            }
        }
    }

    fn execute(self: &Arc<Self>, cfg: &ProxyListener, gate: Option<Arc<Gate>>, client: Arc<TcpStream>, remote: SocketAddr) {
        let (me, cfg) = (self.clone(), cfg.clone());
        // One broken exchange must not affect the listener.
        let job = move || {
            if Debug::catch(|| me.connection(&cfg, gate, client)).is_err() {
                Debug::error(&format!("proxy connection handling failed for /{remote}"), None);
            }
        };
        // Never on this thread: connections that wait for one another, as in a proxy loop, would hold it for good.
        let full = || self.busy.load(Ordering::SeqCst) >= MAX_POOL;
        for _ in 0..100 {
            if !full() {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        if full() {
            self.ctx.alert("proxy", &format!("refused a connection from {remote}: {MAX_POOL} are open already"));
            return;
        }
        self.busy.fetch_add(1, Ordering::SeqCst);
        let busy = self.busy.clone();
        let spawned = thread::Builder::new().name("proxy-conn".into()).spawn(move || {
            job();
            busy.fetch_sub(1, Ordering::SeqCst);
        });
        if spawned.is_err() {
            self.busy.fetch_sub(1, Ordering::SeqCst);
            self.ctx.alert("proxy", "failed to allocate memory - consider saving your work");
        }
    }

    fn connection(&self, cfg: &ProxyListener, gate: Option<Arc<Gate>>, client: Arc<TcpStream>) {
        let local_port = client.local_addr().map_or(0, |a| i32::from(a.port()));
        let conn = Connection { server: self, cfg, gate, client: client.clone(), local_port };
        if let Err(e) = conn.run() {
            // Routine client-side garbage lands here too, so it is traced rather than reported.
            Debug::log(&format!("proxy exchange failed: {e}"));
        }
        let _ = client.shutdown(Shutdown::Both);
    }

    fn rules_apply(&self, in_scope_only: bool, svc: &HttpService, request: &HttpMessage) -> bool {
        if !in_scope_only {
            return true;
        }
        Debug::catch(|| self.ctx.scope().is_in_scope(svc, request.path().as_str())).unwrap_or(true)
    }

    pub fn apply_response_modification(&self, response: &mut HttpMessage) {
        let o = self.options.read().clone();
        if o.remove_secure_flag {
            // Cookies the server marks Secure are sent over plain HTTP too once the flag is gone.
            let cookies = response.headers("Set-Cookie");
            let rewritten: Vec<String> = cookies.iter().map(|c| replace_all(c, r"(?i);\s*secure(?=\s*(;|$))", "")).collect();
            if rewritten != cookies {
                response.remove_header("Set-Cookie");
                let mut head = replace_all(&response.header_text(), "(\r?\n)+$", "");
                for c in &rewritten {
                    head.push_str("\r\nSet-Cookie: ");
                    head.push_str(c);
                }
                head.push_str("\r\n\r\n");
                let raw = Bytes::concat(&[&Bytes::bytes(&head), response.body()]);
                response.set_raw(raw);
            }
        }
        if !o.unhide_hidden_fields
            && !o.enable_disabled_fields
            && !o.remove_length_limits
            && !o.remove_js_validation
            && !o.remove_all_java_script
            && !o.remove_object_tags
            && !o.https_links_to_http
        {
            return;
        }
        if response.mime_type() != "HTML" {
            return;
        }
        let mut b = response.body_text();
        if o.https_links_to_http {
            b = replace_all(&b, r#"(?i)((?:href|src|action)\s*=\s*["']?)https://"#, "${1}http://");
        }
        if o.unhide_hidden_fields && o.highlight_unhidden {
            b = replace_all(&b, r#"(?i)type\s*=\s*(["']?)hidden\1"#, "type=${1}text${1} style=${1}border:2px solid #e8590c;background:#fff4e6${1} title=${1}hidden field${1}");
        } else if o.unhide_hidden_fields {
            b = replace_all(&b, r#"(?i)type\s*=\s*(["']?)hidden\1"#, "type=${1}text${1}");
        }
        if o.enable_disabled_fields {
            b = replace_all(&b, r#"(?i)\s+disabled(\s*=\s*["']?[^"'>\s]*["']?)?"#, "");
        }
        if o.remove_length_limits {
            b = replace_all(&b, r#"(?i)\s+maxlength\s*=\s*["']?\d+["']?"#, "");
        }
        if o.remove_js_validation {
            b = replace_all(&b, r#"(?i)\s+onsubmit\s*=\s*"[^"]*""#, "");
        }
        if o.remove_object_tags {
            b = replace_all(&replace_all(&b, "(?is)<object.*?</object>", ""), "(?i)<embed[^>]*>", "");
        }
        if o.remove_all_java_script {
            b = replace_all(&b, "(?is)<script.*?</script>", "");
            b = replace_all(&b, r#"(?i)\s+on[a-z]+\s*=\s*"[^"]*""#, "");
        }
        response.set_body(&Bytes::bytes(&b));
        let n = response.body().len();
        response.set_header("Content-Length", &n.to_string());
    }

    fn strip_security_response_headers(&self, response: &mut HttpMessage) {
        if !self.options.read().strip_security_headers {
            return;
        }
        for h in SECURITY_RESPONSE_HEADERS {
            response.remove_header(h);
        }
    }

    /// The response rules and the options that change a response. Returns what it was before, if they did.
    fn rewrite_response(&self, response: &mut HttpMessage, rules_on: bool) -> Option<HttpMessage> {
        let before = response.copy();
        if rules_on {
            MatchReplaceRule::apply_all(&self.match_replace.read(), response, false);
            if self.options.read().update_content_length_responses && response.body() != before.body() {
                fix_content_length(response);
            }
        }
        self.apply_response_modification(response);
        self.strip_security_response_headers(response);
        (before != *response).then_some(before)
    }

    /// What the browser gets may differ in protocol and connection handling from what is recorded.
    fn suit_browser(&self, response: &mut HttpMessage) {
        let o = self.options.read().clone();
        if o.close_responses {
            response.set_header("Connection", "close");
        }
        if o.http10_responses && response.start_line().starts_with("HTTP/1.1") {
            let raw = response.raw().to_vec();
            if let Some(eol) = Bytes::index_of(&raw, b"\n").filter(|&e| e > 0) {
                let sl = response.start_line().replacen("HTTP/1.1", "HTTP/1.0", 1);
                response.set_raw(Bytes::concat(&[&Bytes::bytes(&format!("{sl}\r\n")), &raw[eol + 1..]]));
            }
        }
    }

    /// Whether it was recorded. With no scope defined nothing is out of scope.
    fn log_entry(&self, entry: &Arc<LogEntry>, svc: &HttpService, request: &HttpMessage) -> bool {
        let (dont_log, log_out_of_scope) = {
            let o = self.options.read();
            (o.dont_log, o.log_out_of_scope)
        };
        if dont_log {
            return false;
        }
        let scope = self.ctx.scope();
        let in_scope = scope.is_empty() || scope.is_in_scope(svc, request.path().as_str());
        if !in_scope && !log_out_of_scope {
            return false;
        }
        self.ctx.store().add(entry);
        self.ctx.site_map_changed(entry);
        let observer = self.observer.read().clone();
        if let Some(o) = observer {
            o(entry);
        }
        true
    }

    pub fn unpack_request_body(request: &mut HttpMessage) {
        let Some(enc) = request.header("Content-Encoding") else { return };
        if request.body().is_empty() {
            return;
        }
        let body = request.body().to_vec();
        // Bounded, so a small packed body cannot be made to fill the memory.
        let limit = 64 * 1024 * 1024;
        let mut plain = Vec::new();
        let read = match Bytes::trim(&enc).to_lowercase().as_str() {
            "gzip" | "x-gzip" => flate2::read::MultiGzDecoder::new(&body[..]).take(limit).read_to_end(&mut plain),
            "deflate" => flate2::read::ZlibDecoder::new(&body[..]).take(limit).read_to_end(&mut plain),
            _ => return,
        };
        if read.is_err() {
            return; // not what it claimed to be: left as it arrived
        }
        request.set_body(&plain);
        request.remove_header("Content-Encoding");
        request.set_header("Content-Length", &plain.len().to_string());
    }

    /// A client that asked the proxy to keep its connection, and said nothing of the server's, is taken to want
    /// the same there.
    pub fn strip_proxy_headers(request: &mut HttpMessage) {
        let kept = request.header("Proxy-Connection");
        request.remove_header("Proxy-Connection");
        request.remove_header("Proxy-Authorization");
        if kept.is_some_and(|k| k.to_lowercase().contains("keep-alive")) && request.header("Connection").is_none() {
            request.set_header("Connection", "keep-alive");
        }
    }

    /// Once a minute for each `key` at most: a client may retry without end.
    fn report_now_and_then(&self, key: String, message: &str) {
        {
            let mut told = self.reported.lock();
            told.retain(|_, at| at.elapsed() < Duration::from_secs(60));
            if told.contains_key(&key) {
                return;
            }
            told.insert(key, Instant::now());
        }
        self.ctx.alert("proxy", message);
    }

    fn tls_failed(&self, host: &str, reason: &str) {
        // OpenSSL names the alert the client sent, such as "tlsv1 alert unknown ca".
        let message = if reason.contains("alert") && (reason.contains("certificate") || reason.contains("unknown ca")) {
            format!("the client rejected the RustSuite certificate for {host} ({reason}): install the RustSuite CA certificate in it, or add the host to the TLS pass-through list")
        } else {
            format!("TLS negotiation with the client failed for {host} ({reason})")
        };
        self.report_now_and_then(host.to_ascii_lowercase(), &message);
    }

    /// A malformed request is not sent on: the client hears why, the event log once a minute for each server.
    fn refuse(&self, out: &mut dyn Write, request: &HttpMessage, svc: Option<&HttpService>, reason: &str) {
        let url = svc.map_or_else(String::new, HttpService::url);
        let message = format!("refused {} {url}{}: {reason}", request.method(), truncate(&request.path(), 80));
        self.report_now_and_then(format!("refused {}", url.to_ascii_lowercase()), &message);
        self.write_error(out, "400 Bad Request", reason);
    }

    fn write_error(&self, out: &mut dyn Write, status: &str, message: &str) {
        if self.options.read().suppress_errors {
            return;
        }
        let body = Bytes::bytes(&format!("<html><body><h2>RustSuite proxy error</h2><p>{}</p></body></html>", message.replace('<', "&lt;")));
        let head = format!("HTTP/1.1 {status}\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
        let _ = out.write_all(&Bytes::bytes(&head)).and_then(|_| out.write_all(&body)).and_then(|_| out.flush());
    }

    fn handle_web_socket(&self, entry: &Arc<LogEntry>, request: &HttpMessage, client_in: &mut dyn Read, client: &ClientStream, svc: &HttpService) -> io::Result<()> {
        let mut to_client = client.clone();
        let (up, up_in, mut resp) = match self.ask_to_upgrade(request, svc) {
            Ok(answered) => answered,
            Err(e) => {
                let e = explain(e, svc);
                entry.set_error(e.as_str());
                self.log_entry(entry, svc, request);
                self.write_error(&mut to_client, "502 Bad Gateway", &e);
                return Ok(());
            }
        };
        entry.set_remote_ip(up.remote_ip());
        entry.set_response(resp.clone());
        self.log_entry(entry, svc, request); // same scope rule as every other exchange
        let upgraded = resp.status_code() == 101;
        if !upgraded {
            say_close(&mut resp);
        }
        to_client.write_all(resp.raw())?;
        to_client.flush()?;
        if !upgraded {
            return Ok(());
        }
        self.ctx.alert("proxy", &format!("WebSocket connected to {}", svc.host()));
        // Either end may idle between frames, so it is the server's end that must wake the browser's reader.
        up.set_so_timeout(0)?;
        client.tcp().set_read_timeout(None)?;
        let up_in = ServerEnd { input: up_in, client: client.tcp().clone() };
        let scoped = self.options.read().ws_match_replace_in_scope_only;
        let rules = self.rules_apply(scoped, svc, request).then(|| self.ws_match_replace.clone());
        WebSocketConnection::new(self.ctx.clone(), Some(svc.clone()), &request.path(), Box::new(client.clone()), Box::new(Upstream(up.clone())), rules)
            .run(client_in, Box::new(up_in));
        up.close();
        Ok(())
    }

    /// The server's whole answer to the handshake, and the connection it came on.
    fn ask_to_upgrade(&self, request: &HttpMessage, svc: &HttpService) -> Result<(Arc<ClientSocket>, BufReader<Upstream>, HttpMessage), NetError> {
        if let Some(reason) = self.ctx.drop_reason(svc, Some(request)) {
            return Err(NetError::Other(reason));
        }
        let up = HttpClient::open_socket(svc, 15000, HttpClient::default_read_timeout_ms())?;
        let mut up_in = BufReader::with_capacity(32768, Upstream(up.clone()));
        Upstream(up.clone()).write_all(request.raw())?;
        let answer = HttpClient::read_response_with(&mut up_in, &request.method(), Some(&*up), -1, None, false, None)?;
        if answer.is_empty() {
            return Err(NetError::Other("empty response".into()));
        }
        Ok((up, up_in, HttpMessage::new(answer)))
    }
}

struct Connection<'a> {
    server: &'a ProxyServer,
    cfg: &'a ProxyListener,
    /// What this lets through goes on, where it came to a [`PrivateListener`].
    gate: Option<Arc<Gate>>,
    client: Arc<TcpStream>,
    local_port: i32,
}

impl Connection<'_> {
    fn run(&self) -> anyhow::Result<()> {
        self.client.set_read_timeout(Some(CLIENT_TIMEOUT))?;
        self.serve(ClientStream::Plain(self.client.clone()), None)
    }

    /// One request after another. `tunnel` is where a CONNECT led.
    fn serve(&self, stream: ClientStream, mut tunnel: Option<HttpService>) -> anyhow::Result<()> {
        let mut input = BufReader::with_capacity(32768, stream.clone());
        let mut out = BufWriter::with_capacity(32768, stream.clone());
        loop {
            let head = read_head(&mut input)?;
            if head.is_empty() {
                return Ok(());
            }
            let head = HttpMessage::new(head);
            if tunnel.is_none() && "CONNECT".eq_ignore_ascii_case(&head.method()) {
                tunnel = self.handle_connect(&head, &mut input)?;
                if tunnel.is_none() {
                    return Ok(());
                }
            } else if !self.handle_plain(head, &mut input, &mut out, &stream, tunnel.as_ref())? {
                return Ok(());
            }
        }
    }

    /// The destination when plain HTTP comes through the tunnel, as for `ws://` or from a proxy chained to this
    /// one; else the tunnel is served to its end.
    fn handle_connect(&self, req: &HttpMessage, input: &mut BufReader<ClientStream>) -> anyhow::Result<Option<HttpService>> {
        let s = self.server;
        let target = req.request_target();
        let mut host = target.as_str();
        let mut port = 443;
        if let Some(c) = target.rfind(':').filter(|&c| c > 0) {
            host = &target[..c];
            if let Ok(p) = target[c + 1..].parse::<i32>() {
                port = p;
            }
        }
        let tunnel = HttpService::new(host, port, true);
        let settings = s.ctx.settings();
        // Relayed untouched, its requests could not be told apart at a gate.
        if self.gate.is_none() && TlsPassThrough::matches(&TlsPassThrough::entries(settings), host, port) {
            self.pass_through(&tunnel, input)?;
            return Ok(None);
        }
        (&*self.client).write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")?;
        let Some(&first) = input.fill_buf()?.first() else { return Ok(None) };
        // Only a TLS handshake record starts with 0x16.
        if first != 0x16 {
            return Ok(Some(HttpService::new(host, port, false)));
        }
        let ssl = match s.ca.context_for(host, Some(self.cfg)) {
            Ok(c) => c,
            Err(e) => {
                // Otherwise every connection would fail silently.
                s.ctx.alert("proxy", &format!("listener on port {} could not load its certificate: {e}", self.cfg.port));
                return Ok(None);
            }
        };
        let tls = match TlsSession::accept(&ssl, self.cfg, self.client.clone(), input.buffer()) {
            Ok(tls) => tls,
            // The client pins its own certificate or rejected ours: its next connection to this host is relayed
            // untouched.
            Err(_) if self.gate.is_none() && TlsPassThrough::auto_add(settings) && TlsPassThrough::add(settings, host) => {
                s.ctx.alert("proxy", &format!("TLS negotiation with the client failed for {host}; added it to the TLS pass-through list"));
                return Ok(None);
            }
            Err(e) => {
                s.tls_failed(host, &e.to_string());
                return Ok(None);
            }
        };
        self.serve(ClientStream::Tls(tls.clone()), Some(tunnel))?;
        tls.close();
        Ok(None)
    }

    /// Nothing is recorded. The upstream leg honours the upstream proxy settings.
    fn pass_through(&self, to: &HttpService, input: &mut BufReader<ClientStream>) -> anyhow::Result<()> {
        let mut out = ClientStream::Plain(self.client.clone());
        // The requests inside cannot be told apart, so the scope has to cover the site's root.
        if let Some(reason) = self.server.ctx.drop_reason(to, None) {
            self.server.write_error(&mut out, "502 Bad Gateway", &reason);
            return Ok(());
        }
        let Ok(up) = HttpClient::open_socket(&HttpService::new(to.host(), to.port(), false), 15000, 0) else {
            out.write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n")?;
            out.flush()?;
            return Ok(());
        };
        let relayed = (|| -> anyhow::Result<()> {
            out.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")?;
            out.flush()?;
            self.client.set_read_timeout(None)?;
            let (done, back_done) = mpsc::channel::<()>();
            let (from, client) = (Upstream(up.clone()), self.client.clone());
            thread::Builder::new().name("proxy-passthrough".into()).spawn(move || {
                let _done = done;
                let _ = io::copy(&mut { from }, &mut &*client);
                let _ = client.shutdown(Shutdown::Both);
            })?;
            let _ = io::copy(input, &mut Upstream(up.clone()));
            up.close();
            let _ = back_done.recv_timeout(Duration::from_millis(2000));
            Ok(())
        })();
        up.close();
        relayed
    }

    /// True when the connection may carry another request.
    fn handle_plain(&self, head_msg: HttpMessage, input: &mut dyn Read, out: &mut dyn Write, client: &ClientStream, tunnel: Option<&HttpService>) -> anyhow::Result<bool> {
        let s = self.server;
        // The browser holds the body back until it hears this. HTTP/1.0 does not know it.
        if head_msg.header("Expect").is_some_and(|e| e.eq_ignore_ascii_case("100-continue")) && !head_msg.start_line().ends_with("HTTP/1.0") {
            out.write_all(b"HTTP/1.1 100 Continue\r\n\r\n")?;
            out.flush()?;
        }
        let target = head_msg.request_target();
        let absolute = tunnel.is_none() && (target.starts_with("http://") || target.starts_with("https://"));
        let svc = match tunnel {
            Some(t) => Ok(t.clone()),
            None if absolute => HttpService::parse(&target).ok_or("could not determine target host"),
            None => head_msg.header("Host").map(|h| parse_host_header(&h)).ok_or("no Host header in request"),
        };
        let body = match read_body(input, &head_msg) {
            Err(e) if e.kind() == io::ErrorKind::InvalidData => {
                s.refuse(out, &head_msg, svc.as_ref().ok(), &e.to_string());
                return Ok(false);
            }
            body => body?,
        };
        let mut svc = match svc {
            Ok(svc) => svc,
            Err(reason) => {
                s.refuse(out, &head_msg, None, reason);
                return Ok(false);
            }
        };
        let asked = HttpMessage::new(Bytes::concat(&[head_msg.raw(), &body]));
        let mut request = asked.clone();
        // An absolute-form target becomes origin-form upstream.
        if absolute && let Some((_, _, rest)) = split_url(&target) {
            request.set_request_target(&rooted(rest));
        }

        if self.cfg.force_tls && !svc.secure() {
            let port = if svc.default_port() { 443 } else { svc.port() };
            svc = HttpService::new(svc.host(), port, true);
        }
        if !self.cfg.redirect_host.trim().is_empty() {
            let port = if self.cfg.redirect_port > 0 { self.cfg.redirect_port } else { svc.port() };
            svc = HttpService::new(self.cfg.redirect_host.clone(), port, svc.secure());
        }

        // Our own CA, served so a browser can install it, and the "show in browser" sentinel.
        if self.is_local_request(&svc) {
            if s.options.read().disable_web_interface {
                out.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")?;
                out.flush()?;
                return Ok(false);
            }
            let p = request.path();
            if p.starts_with("/show/") {
                self.serve_show(out, &p)?;
            } else {
                self.serve_certificate(out, &p)?;
            }
            return Ok(false);
        }

        // Held until the answer is out.
        let _pass = match self.gate.as_ref().map(|gate| gate.enter(&svc, &request)) {
            None => None,
            Some(Some(pass)) => Some(pass),
            Some(None) => {
                out.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Type: text/plain\r\nContent-Length: 13\r\nConnection: close\r\n\r\nNot in scope.")?;
                out.flush()?;
                return Ok(false);
            }
        };

        // A response staged for viewing answers this one hit.
        let staged = s.pending_show_by_url.lock().remove(&format!("{}{}", svc.url(), request.request_target()));
        if let Some(staged) = staged {
            out.write_all(&staged)?;
            out.flush()?;
            return Ok(false);
        }

        let o = s.options.read().clone();
        if o.strip_proxy_headers {
            ProxyServer::strip_proxy_headers(&mut request);
        }
        if o.close_requests {
            request.set_header("Connection", "close");
        }
        if o.remove_unsupported_encodings
            && let Some(accept) = request.header("Accept-Encoding")
        {
            let kept = ProxyServer::supported_encodings(&accept);
            if kept.is_empty() {
                request.remove_header("Accept-Encoding");
            } else {
                request.set_header("Accept-Encoding", &kept);
            }
        }
        if o.strip_ws_extensions && is_web_socket_upgrade(&request) {
            request.remove_header("Sec-WebSocket-Extensions");
        }
        if o.unpack_requests {
            ProxyServer::unpack_request_body(&mut request);
        }
        if o.http10 {
            let sl = request.start_line().replace("HTTP/1.1", "HTTP/1.0");
            let raw = request.raw();
            let rest = raw[Bytes::index_of(raw, b"\n").map_or(0, |i| i + 1)..].to_vec();
            request.set_raw(Bytes::concat(&[&Bytes::bytes(&format!("{sl}\r\n")), &rest]));
        }

        let original = request.copy();
        let rules_on = s.rules_apply(o.match_replace_in_scope_only, &svc, &request);
        if rules_on {
            MatchReplaceRule::apply_all(&s.match_replace.read(), &mut request, true);
            if o.update_content_length_requests && request.body() != original.body() {
                fix_content_length(&mut request);
            }
            // Rules kept to the scope must not lead out of it either.
            let led_on = || request.start_line() != original.start_line() || request.headers("Host") != original.headers("Host") || !is_whole(&request);
            if o.match_replace_in_scope_only && request != original && led_on() && !s.ctx.scope().is_message_in_scope(&svc, &request, HttpMode::Http1) {
                request = original.copy();
            }
        }

        let mut was_intercepted = false;
        let mut was_modified = original != request;
        let scope = s.ctx.scope();
        let hold =
            o.intercepting_enabled && o.intercept_requests && ProxyRule::evaluate_chain(&s.request_rules.read(), &svc, Some(&request), None, "", false, was_modified, Some(scope));
        if hold {
            was_intercepted = true;
            let p = InterceptPending::new(svc.clone(), request.clone(), true, None);
            if s.intercept.submit(&p) == InterceptAction::Drop {
                s.intercept.completed(&p);
                return Ok(false);
            }
            if let Some(edited) = p.edited_bytes() {
                request.set_raw(edited);
                was_modified = true;
                let o = s.options.read().clone();
                if o.fix_request_newlines {
                    let tidy = ProxyServer::tidy_trailing_newlines(request.raw());
                    request.set_raw(tidy);
                }
                if o.update_content_length_requests {
                    fix_content_length(&mut request);
                }
            }
            s.intercept.completed(&p);
        }

        let entry = Arc::new(LogEntry::new("proxy", svc.clone(), request.clone()));
        entry.set_listener_port(self.local_port);
        // Kept only when something changed it.
        if was_modified {
            entry.set_original_request(original);
        }
        entry.set_edited(was_modified);

        if is_web_socket_upgrade(&request) {
            s.handle_web_socket(&entry, &request, input, client, &svc)?;
            return Ok(false);
        }

        // Set once a stream began to go out, to whether it is in the history.
        let streamed = Arc::new(OnceLock::new());
        let opt = HttpClientOptions {
            update_content_length: false,
            unpack_gzip: o.unpack_gzip,
            follow_redirects: false,
            stream_to: Some(self.stream_sink(&streamed, &entry, &request, client, rules_on)),
            ..HttpClientOptions::default()
        };
        let t0 = now_millis();
        let res = HttpClient::new().send(&svc, &request, &opt);
        entry.set_duration_millis(now_millis() - t0);
        entry.set_remote_ip(res.remote_ip.as_str());

        let Some(mut response) = res.response.clone().filter(|_| res.ok()) else {
            entry.set_error(res.error.as_str());
            s.log_entry(&entry, &svc, &request);
            s.write_error(out, "502 Bad Gateway", &res.error);
            return Ok(false);
        };
        if let Some(&recorded) = streamed.get() {
            // The browser has it already. Only the head could be changed on the way.
            let body = response.body().to_vec();
            response.set_body(&[]);
            if let Some(mut original) = s.rewrite_response(&mut response, rules_on) {
                original.set_body(&body);
                entry.set_original_response(original);
            }
            response.set_body(&body);
            entry.set_response(response);
            if recorded {
                s.ctx.store().updated(&entry);
            }
            return Ok(false);
        }
        if let Some(original) = s.rewrite_response(&mut response, rules_on) {
            entry.set_original_response(original);
        }

        let o = s.options.read().clone();
        let hold = o.intercepting_enabled
            && o.intercept_responses
            && ProxyRule::evaluate_chain(&s.response_rules.read(), &svc, Some(&request), Some(&response), &res.remote_ip, was_intercepted, was_modified, Some(scope));
        if hold {
            let p = InterceptPending::new(svc.clone(), response.clone(), false, Some(request.clone()));
            if s.intercept.submit(&p) == InterceptAction::Drop {
                s.intercept.completed(&p);
                return Ok(false);
            }
            if let Some(edited) = p.edited_bytes() {
                response.set_raw(edited);
                if s.options.read().update_content_length_responses {
                    fix_content_length(&mut response);
                }
            }
            s.intercept.completed(&p);
        }

        entry.set_response(response.clone());
        s.log_entry(&entry, &svc, &request);

        s.suit_browser(&mut response);
        let keep = keeps_alive(&asked, &response);
        if !keep && !closes(&asked) && !closes(&response) {
            say_close(&mut response);
        }
        out.write_all(response.raw())?;
        out.flush()?;
        Ok(keep)
    }

    /// Sends a stream on to the browser, its head through the response rules, and records it from the start.
    fn stream_sink(&self, streamed: &Arc<OnceLock<bool>>, entry: &Arc<LogEntry>, request: &HttpMessage, client: &ClientStream, rules_on: bool) -> StreamSink {
        let (server, streamed, entry, request, client) = (self.server.me.clone(), streamed.clone(), entry.clone(), request.clone(), client.clone());
        Arc::new(move |piece: &[u8]| {
            if piece.is_empty() {
                return client.is_there();
            }
            if streamed.get().is_some() {
                return client.clone().write_all(piece).is_ok();
            }
            let Some(server) = server.upgrade() else { return false };
            let mut head = HttpMessage::new(piece.to_vec());
            server.rewrite_response(&mut head, rules_on);
            entry.set_response(head.clone());
            let _ = streamed.set(server.log_entry(&entry, entry.service(), &request));
            server.suit_browser(&mut head);
            // The pieces go out bare, and the end of the connection is the end of the stream.
            head.remove_header("Transfer-Encoding");
            head.remove_header("Content-Length");
            head.set_header("Connection", "close");
            client.clone().write_all(&head.raw()[..head.body_offset()]).is_ok()
        })
    }

    /// The suite's own names, and every name that leads back to this listener: sent on, a request would come in
    /// here again without end.
    fn is_local_request(&self, svc: &HttpService) -> bool {
        let is = |name: &str| svc.host().eq_ignore_ascii_case(name);
        if is("rustsuite") || is("rustsuite.proxy") {
            return true;
        }
        if svc.port() != self.cfg.port {
            return false;
        }
        if is("localhost") || is("127.0.0.1") {
            return true;
        }
        let Some(ip) = direct_address(svc).map(|ip| ip.to_canonical()) else { return false };
        let here = self.client.local_addr().ok();
        let everywhere = self.cfg.bind_host() == "0.0.0.0";
        // Only a listener on [::] accepts IPv6 too, and then every connection to it is IPv6.
        let reaches = |ip: IpAddr| ip.is_ipv4() || here.is_some_and(|h| h.is_ipv6());
        let own = |a: &String| a.split('%').next().and_then(|a| a.parse::<IpAddr>().ok()) == Some(ip);
        ip.is_unspecified() || here.is_some_and(|h| h.ip().to_canonical() == ip) || (everywhere && reaches(ip) && (ip.is_loopback() || LocalAddresses::all().iter().any(own)))
    }

    fn serve_show(&self, out: &mut dyn Write, path: &str) -> io::Result<()> {
        let mut token = &path["/show/".len()..];
        if let Some(slash) = token.find('/') {
            token = &token[..slash];
        }
        let staged = self.server.show_by_token.lock().iter().find(|(t, _)| t == token).map(|(_, s)| s.clone());
        match staged {
            None => {
                let b = Bytes::bytes("<html><body><h2>RustSuite</h2><p>This response is no longer staged for viewing.</p></body></html>");
                let head = format!("HTTP/1.1 404 Not Found\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", b.len());
                out.write_all(&Bytes::bytes(&head))?;
                out.write_all(&b)?;
            }
            Some(Staged { url: None, bytes }) => out.write_all(&bytes)?,
            Some(Staged { url: Some(url), bytes }) => {
                // The browser's next hit on the genuine URL is answered from the store.
                let head = format!("HTTP/1.1 302 Found\r\nLocation: {url}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                self.server.pending_show_by_url.lock().insert(url, bytes);
                out.write_all(&Bytes::bytes(&head))?;
            }
        }
        out.flush()
    }

    fn serve_certificate(&self, out: &mut dyn Write, path: &str) -> anyhow::Result<()> {
        if path == "/cert" || path.starts_with("/cert/der") || path.starts_with("/cert/download") {
            let der = self.server.ca.ca_certificate_der()?;
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/x-x509-ca-cert\r\nContent-Disposition: attachment; \
                 filename=\"rustsuite-ca.der\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                der.len()
            );
            out.write_all(head.as_bytes())?;
            out.write_all(&der)?;
        } else if path.starts_with("/cert/pem") {
            // update-ca-certificates and the other command-line stores take PEM only.
            let pem = openssl::x509::X509::from_der(&self.server.ca.ca_certificate_der()?)?.to_pem()?;
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/x-pem-file\r\nContent-Disposition: attachment; \
                 filename=\"rustsuite-ca.pem\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                pem.len()
            );
            out.write_all(head.as_bytes())?;
            out.write_all(&pem)?;
        } else {
            let b = Bytes::bytes(&StartPage::html());
            let head = format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", b.len());
            out.write_all(head.as_bytes())?;
            out.write_all(&b)?;
        }
        out.flush()?;
        Ok(())
    }
}

/// "All interfaces" is IPv6 and IPv4 together where the system has IPv6.
fn bind(cfg: &ProxyListener, port: i32) -> io::Result<TcpListener> {
    let port = u16::try_from(port).map_err(|_| io::Error::other(format!("Port value out of range: {port}")))?;
    if cfg.bind == ProxyListenerBind::All {
        return listen((Ipv6Addr::UNSPECIFIED, port).into()).or_else(|_| listen((Ipv4Addr::UNSPECIFIED, port).into()));
    }
    let mut failed = io::Error::new(io::ErrorKind::InvalidInput, "could not resolve to any addresses");
    for addr in std::net::ToSocketAddrs::to_socket_addrs(&(cfg.bind_host().as_str(), port))? {
        match listen(addr) {
            Ok(l) => return Ok(l),
            Err(e) => failed = e,
        }
    }
    Err(failed)
}

/// [`bind`], where a port this process or an earlier one just gave up may take a moment: Windows
/// frees it (WSAEACCES, WSAEADDRINUSE until then) when the connections accepted on it have closed.
fn bind_soon(cfg: &ProxyListener, port: i32) -> io::Result<TcpListener> {
    os::retry(&[10013, 10048], || bind(cfg, port))
}

/// Backlog 100, as Java's. On Windows no other socket may take the port as well.
fn listen(addr: SocketAddr) -> io::Result<TcpListener> {
    let s = socket2::Socket::new(socket2::Domain::for_address(addr), socket2::Type::STREAM, None)?;
    if addr.is_ipv6() {
        s.set_only_v6(false)?;
    }
    #[cfg(unix)]
    s.set_reuse_address(true)?;
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawSocket;
        use windows_sys::Win32::Networking::WinSock::{SO_EXCLUSIVEADDRUSE, SOL_SOCKET, setsockopt};
        let on: i32 = 1;
        // SAFETY: a live socket, and an int option of the size given.
        if unsafe { setsockopt(s.as_raw_socket() as usize, SOL_SOCKET, SO_EXCLUSIVEADDRUSE, (&raw const on).cast(), 4) } != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    s.bind(&addr.into())?;
    s.listen(100)?;
    Ok(s.into())
}

fn free(cfg: &ProxyListener, port: i32) -> io::Result<()> {
    bind(cfg, port).map(drop)
}

/// WSAEACCES: Hyper-V, WSL and Docker reserve port ranges on Windows; another user's exclusive
/// listener gives it too.
fn reserved(e: &io::Error) -> bool {
    e.raw_os_error() == Some(10013)
}

fn start_failed(port: i32, e: &io::Error) -> String {
    if reserved(e) {
        format!(
            "failed to start proxy service on port {port}: Windows reserves this port or another program holds it. Choose another; the command \
             netsh interface ipv4 show excludedportrange protocol=tcp lists the reserved ranges."
        )
    } else {
        format!("failed to start proxy service on port {port}. Check whether another service is already using this port.")
    }
}

fn now_millis() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn parse_host_header(host_header: &str) -> HttpService {
    let mut h = Bytes::trim(host_header);
    let mut port = 80;
    if let Some(c) = h.rfind(':')
        && c > 0
        && h.rfind(']').is_none_or(|b| c > b)
        && let Ok(p) = Bytes::trim(&h[c + 1..]).parse::<i32>()
    {
        port = p;
        h = &h[..c];
    }
    HttpService::new(h, port, false)
}

/// A chunked message has no Content-Length to keep, and must not get one.
pub(crate) fn fix_content_length(m: &mut HttpMessage) {
    if m.header("Transfer-Encoding").is_none() {
        m.update_content_length();
    }
}

/// Only when the ends of the request `asked` and of its response are beyond doubt, and the browser can tell the
/// latter without the connection closing.
fn keeps_alive(asked: &HttpMessage, response: &HttpMessage) -> bool {
    let framed = match response.status_code() {
        // The final response is missing, or after a 101 no HTTP follows.
        ..200 => false,
        204 | 304 => response.body().is_empty(),
        _ if asked.method() == "HEAD" => response.body().is_empty(),
        _ => (response.header("Content-Length").is_some() || response.header("Transfer-Encoding").is_some()) && is_whole(response),
    };
    framed && !closes(asked) && !closes(response) && is_whole(asked)
}

/// Tells the browser that no other response follows on this connection.
fn say_close(response: &mut HttpMessage) {
    // Any other head does not end where `HttpMessage` puts its end, and setting a header would cost the body.
    if response.raw()[..response.body_offset()].ends_with(Bytes::CRLF2) {
        response.set_header("Connection", "close");
    }
}

fn is_web_socket_upgrade(request: &HttpMessage) -> bool {
    request.header("Upgrade").is_some_and(|u| u.to_lowercase().contains("websocket")) && request.header("Connection").is_some_and(|c| c.to_lowercase().contains("upgrade"))
}

/// `replacement` names groups as `$n`. A regex that gives up leaves the text as it is.
fn replace_all(text: &str, regex: &str, replacement: &str) -> String {
    JavaPattern::cached(regex, 0).and_then(|re| re.try_replacen(text, 0, replacement).ok().map(Cow::into_owned)).unwrap_or_else(|| text.to_string())
}

/// Up to and including the header terminator; nothing when the connection ends or falls quiet before that.
fn read_head(input: &mut dyn Read) -> io::Result<Vec<u8>> {
    // RFC 9112 2.2: empty lines before a request are skipped.
    let first = loop {
        match read_byte(input) {
            Ok(Some(b'\r' | b'\n')) => {}
            Ok(Some(b)) => break [b],
            Ok(None) => return Ok(Vec::new()),
            Err(e) if is_timeout(&e) => return Ok(Vec::new()),
            Err(e) => return Err(e),
        }
    };
    match http_client::read_head(&mut first.chain(input), 1024 * 1024) {
        Err(e) if is_timeout(&e) => Ok(Vec::new()),
        Ok(head) if !head.ends_with(b"\n\n") && !head.ends_with(b"\n\r\n") => Err(io::Error::new(io::ErrorKind::UnexpectedEof, "a head without an end")),
        head => head,
    }
}

struct Upstream(Arc<ClientSocket>);

impl Read for Upstream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        (&*self.0).read(buf)
    }
}

impl Write for Upstream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        (&*self.0).write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        (&*self.0).flush()
    }
}

/// When the server's half ends, the browser's connection is closed.
struct ServerEnd {
    input: BufReader<Upstream>,
    client: Arc<TcpStream>,
}

impl Read for ServerEnd {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let r = self.input.read(buf);
        let more = match &r {
            Ok(n) => *n > 0,
            Err(e) => e.kind() == io::ErrorKind::Interrupted,
        };
        if !more {
            let _ = self.client.shutdown(Shutdown::Both);
        }
        r
    }
}

/// Clones share the connection, so one thread may read while another writes.
#[derive(Clone)]
enum ClientStream {
    Plain(Arc<TcpStream>),
    Tls(Arc<TlsSession>),
}

impl ClientStream {
    fn tcp(&self) -> &Arc<TcpStream> {
        match self {
            ClientStream::Plain(s) => s,
            ClientStream::Tls(t) => &t.tcp,
        }
    }

    /// Whether the browser still has the connection open. Loses what it has sent, so only for a connection that
    /// carries no more requests.
    fn is_there(&self) -> bool {
        let _ = self.tcp().set_read_timeout(Some(Duration::from_millis(1)));
        match self.clone().read(&mut [0; 512]) {
            Ok(n) => n > 0,
            Err(e) => is_timeout(&e),
        }
    }
}

impl Read for ClientStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            ClientStream::Plain(s) => (&**s).read(buf),
            ClientStream::Tls(t) => t.read(buf),
        }
    }
}

impl Write for ClientStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            ClientStream::Plain(s) => (&**s).write(buf),
            ClientStream::Tls(t) => t.write(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            ClientStream::Plain(s) => (&**s).flush(),
            ClientStream::Tls(_) => Ok(()),
        }
    }
}

/// An OpenSSL session whose records pass through a [`MemIo`] that this type fills from and empties to the
/// socket: it is locked only while records are made or taken apart, so one thread may read while another
/// writes.
struct TlsSession {
    tcp: Arc<TcpStream>,
    ssl: Mutex<SslStream<MemIo>>,
    read_lock: Mutex<()>,
    write_lock: Mutex<()>,
}

impl TlsSession {
    /// `begun` is what was read of the handshake already.
    fn accept(ctx: &SslContextRef, cfg: &ProxyListener, tcp: Arc<TcpStream>, begun: &[u8]) -> io::Result<Arc<TlsSession>> {
        let mut ssl = Ssl::new(ctx).map_err(io::Error::other)?;
        ProxyServer::apply_protocols(&mut ssl, Some(cfg));
        let mut records = MemIo::default();
        records.put(begun);
        let mut step = ssl.accept(records);
        loop {
            match step {
                Ok(mut s) => {
                    let out = std::mem::take(&mut s.get_mut().pending);
                    (&*tcp).write_all(&out)?;
                    return Ok(Arc::new(TlsSession { tcp, ssl: Mutex::new(s), read_lock: Mutex::new(()), write_lock: Mutex::new(()) }));
                }
                Err(HandshakeError::WouldBlock(mut mid)) => {
                    let out = std::mem::take(&mut mid.get_mut().pending);
                    (&*tcp).write_all(&out)?;
                    let mut chunk = [0u8; 16 * 1024];
                    let n = read_some(&mut &*tcp, &mut chunk)?;
                    mid.get_mut().put(&chunk[..n]);
                    step = mid.handshake();
                }
                Err(HandshakeError::Failure(mut mid)) => {
                    // The alert OpenSSL made goes out.
                    let _ = (&*tcp).write_all(&mid.get_mut().pending);
                    let reason = mid.error().ssl_error().and_then(|s| s.errors().first()).and_then(|e| e.reason());
                    return Err(io::Error::other(reason.map_or_else(|| mid.error().to_string(), str::to_string)));
                }
                Err(HandshakeError::SetupFailure(e)) => return Err(io::Error::other(e)),
            }
        }
    }

    fn read(&self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let _reader = self.read_lock.lock();
        loop {
            let (r, answer, eof) = {
                let mut s = self.ssl.lock();
                let r = s.ssl_read(buf);
                (r, !s.get_ref().pending.is_empty(), s.get_ref().eof)
            };
            if answer {
                self.flush_pending();
            }
            match r {
                Ok(n) => return Ok(n),
                Err(e) if e.code() == ErrorCode::WANT_READ && !eof => {}
                // close_notify, or the peer gone without one.
                Err(e) if e.code() == ErrorCode::ZERO_RETURN || eof => return Ok(0),
                Err(e) => return Err(io::Error::other(e)),
            }
            let mut chunk = [0u8; 16 * 1024];
            let n = read_some(&mut &*self.tcp, &mut chunk)?;
            self.ssl.lock().get_mut().put(&chunk[..n]);
        }
    }

    fn write(&self, buf: &[u8]) -> io::Result<usize> {
        {
            let _writer = self.write_lock.lock();
            {
                let mut s = self.ssl.lock();
                let mut done = 0;
                while done < buf.len() {
                    done += s.ssl_write(&buf[done..]).map_err(io::Error::other)?;
                }
            }
            self.drain()?;
        }
        // A record a reader made while this one was writing goes out now.
        self.flush_pending();
        Ok(buf.len())
    }

    /// The caller holds the write lock.
    fn drain(&self) -> io::Result<()> {
        loop {
            let data = std::mem::take(&mut self.ssl.lock().get_mut().pending);
            if data.is_empty() {
                return Ok(());
            }
            (&*self.tcp).write_all(&data)?;
        }
    }

    /// A writer already at it looks again once done.
    fn flush_pending(&self) {
        loop {
            let Some(w) = self.write_lock.try_lock() else { return };
            let r = self.drain();
            drop(w);
            if r.is_err() || self.ssl.lock().get_ref().pending.is_empty() {
                return;
            }
        }
    }

    /// Sends close_notify first.
    fn close(&self) {
        if let Some(_w) = self.write_lock.try_lock() {
            let _ = self.ssl.lock().shutdown();
            let _ = self.drain();
        }
        let _ = self.tcp.shutdown(Shutdown::Both);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_headers_give_host_and_port() {
        let s = parse_host_header(" example.com:8443 ");
        assert_eq!((s.host(), s.port(), s.secure()), ("example.com", 8443, false));
        let s = parse_host_header("[::1]");
        assert_eq!((s.host(), s.port()), ("[::1]", 80), "an IPv6 literal's colons are not a port");
        let s = parse_host_header("[::1]:8080");
        assert_eq!((s.host(), s.port()), ("[::1]", 8080));
        let s = parse_host_header("h:x");
        assert_eq!((s.host(), s.port()), ("h:x", 80), "a port that does not parse leaves the whole");
    }

    #[test]
    fn heads_end_at_the_blank_line_and_cr_does_not_count() {
        let mut input: &[u8] = b"GET / HTTP/1.1\r\nHost: a\r\n\r\nBODY";
        assert_eq!(read_head(&mut input).unwrap(), b"GET / HTTP/1.1\r\nHost: a\r\n\r\n");
        assert_eq!(input, b"BODY", "nothing past the head is read");
        let mut bare: &[u8] = b"A\n\nB";
        assert_eq!(read_head(&mut bare).unwrap(), b"A\n\n");
    }

    #[test]
    fn chunked_bodies_are_reframed_and_lengths_bound_the_read() {
        let chunked = HttpMessage::new(b"POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec());
        for trailers in ["", "X-Sum: 1\r\n", "X-Sum: 1\nX-B:\r\n"] {
            let sent = format!("A;ext=1\r\n0123456789\r\n000; last\r\n{trailers}\r\nNEXT");
            let mut input = sent.as_bytes();
            let kept = format!("a;ext=1\r\n0123456789\r\n0; last\r\n{}\r\n", trailers.replace("1\n", "1\r\n"));
            assert_eq!(Bytes::str(&read_body(&mut input, &chunked).unwrap()), kept, "extensions and trailers stay");
            assert_eq!(input, b"NEXT", "the next request is whole");
        }
        for bad in ["zz\r\n", "+1\r\na\r\n0\r\n\r\n", "1\r\nab\r\n0\r\n\r\n", "\r\n", "1;a\x0bb\r\na\r\n0\r\n\r\n", "0\r\nno colon\r\n\r\n", "0\r\n folded: x\r\n\r\n"] {
            assert_eq!(read_body(&mut bad.as_bytes(), &chunked).unwrap_err().kind(), io::ErrorKind::InvalidData, "{bad:?}");
        }
        let head = HttpMessage::new(b"POST / HTTP/1.1\r\nContent-Length: 3\r\n\r\n".to_vec());
        let mut input: &[u8] = b"abcdef";
        assert_eq!(read_body(&mut input, &head).unwrap(), b"abc");
        assert_eq!(read_body(&mut &b"ab"[..], &head).unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
        let head = HttpMessage::new(b"POST / HTTP/1.1\r\nContent-Length: x\r\n\r\n".to_vec());
        let mut input: &[u8] = b"abcdef";
        assert_eq!(read_body(&mut input, &head).unwrap(), b"", "an unreadable length reads nothing");
    }

    #[test]
    fn a_connection_is_kept_only_after_messages_whose_end_shows() {
        let asked = |s: &str| HttpMessage::new(format!("{s}\r\nHost: a\r\n\r\n").into_bytes());
        let get = asked("GET / HTTP/1.1");
        let kept = |asked: &HttpMessage, response: &str| keeps_alive(asked, &HttpMessage::new(response.as_bytes().to_vec()));
        assert!(kept(&get, "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok"));
        assert!(kept(&get, "HTTP/1.1 304 Not Modified\r\n\r\n"));
        assert!(kept(&asked("HEAD / HTTP/1.1"), "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n"));
        assert!(kept(&get, "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n1\r\nx\r\n0\r\n\r\n"));
        assert!(!kept(&get, "HTTP/1.1 200 OK\r\n\r\nok"), "ends with the connection");
        assert!(!kept(&get, "HTTP/1.1 200 OK\r\n\r\n"), "so does an empty one");
        assert!(!kept(&get, "HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nok"), "cut short by the server");
        assert!(!kept(&get, "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nContent-Length: 1\r\n\r\nok"));
        assert!(!kept(&get, "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n folded\r\n\r\nok"));
        assert!(!kept(&get, "HTTP/1.1 101 Switching Protocols\r\n\r\n"), "no HTTP follows");
        assert!(!kept(&get, "HTTP/1.0 200 OK\r\nContent-Length: 2\r\n\r\nok"));
        let ok = "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";
        for doubtful in ["GET / HTTP/1.0", "GET / HTTP/1.1\r\nContent-Length : 0", "GET / HTTP/1.1\r\nTransfer-Encoding: \x0bchunked", "GET / HTTP/1.1\nX: y"] {
            assert!(!kept(&asked(doubtful), ok), "{doubtful:?}");
        }
    }

    fn server(name: &str) -> (Arc<ProxyServer>, std::path::PathBuf) {
        let _ = Settings::in_memory();
        let dir = std::env::temp_dir().join(format!("rustsuite-{name}-{}", std::process::id()));
        (ProxyServer::new(&SuiteContext::new(), &dir).expect("proxy server"), dir)
    }

    #[test]
    fn a_listener_knows_itself_by_every_address_it_answers_on() {
        let (server, dir) = server("itself");
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let client = Arc::new(TcpStream::connect(listener.local_addr().unwrap()).unwrap());
        let local = |bind: ProxyListenerBind, host: &str, port: i32| {
            let cfg = ProxyListener { bind, ..ProxyListener::new(8080) };
            Connection { server: &server, cfg: &cfg, gate: None, client: client.clone(), local_port: 8080 }.is_local_request(&HttpService::new(host, port, false))
        };
        use ProxyListenerBind::{All, Loopback};
        for host in ["localhost", "LocalHost", "127.0.0.1", "0.0.0.0", "[::]", "[::ffff:127.0.0.1]"] {
            assert!(local(Loopback, host, 8080), "{host}");
            assert!(!local(Loopback, host, 8081), "{host}: another port");
        }
        assert!(!local(Loopback, "[::1]", 8080), "not where this one listens");
        for own in LocalAddresses::all().iter().filter(|a| !a.contains(':')) {
            assert!(local(All, own, 8080), "{own}");
            assert_eq!(local(Loopback, own, 8080), own == "127.0.0.1", "{own}");
        }
        assert!(!local(All, "192.0.2.1", 8080), "another machine");
        assert_eq!((local(All, "127.0.0.2", 8080), local(Loopback, "127.0.0.2", 8080)), (true, false), "all of 127/8 reaches a wildcard listener");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn all_interfaces_take_ipv6_and_ipv4_on_one_port() {
        let (server, dir) = server("dual");
        let all = ProxyListener { bind: ProxyListenerBind::All, ..ProxyListener::new(0) };
        let listener = bind(&all, 0).unwrap();
        let port = listener.local_addr().unwrap().port();
        let _v4 = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).expect("IPv4");
        let client = Arc::new(listener.accept().unwrap().0);
        let cfg = ProxyListener { port: i32::from(port), ..all };
        let local = |host: &str| {
            Connection { server: &server, cfg: &cfg, gate: None, client: client.clone(), local_port: i32::from(port) }.is_local_request(&HttpService::new(
                host,
                i32::from(port),
                false,
            ))
        };
        assert!(local("127.0.0.1") && local("localhost"));
        // Where the system has IPv6 at all.
        if TcpListener::bind((Ipv6Addr::LOCALHOST, 0)).is_ok() {
            assert!(listener.local_addr().unwrap().is_ipv6(), "the wildcard is [::]");
            let _v6 = TcpStream::connect((Ipv6Addr::LOCALHOST, port)).expect("IPv6");
            assert!(local("[::1]"), "::1 leads back here too");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_port_windows_reserves_is_named_as_such() {
        let said = start_failed(8080, &io::Error::from_raw_os_error(10013));
        assert!(said.contains("Windows reserves this port or another program holds it") && said.contains("netsh interface ipv4 show excludedportrange protocol=tcp"), "{said}");
        let said = start_failed(8080, &io::Error::from(io::ErrorKind::AddrInUse));
        assert_eq!(said, "failed to start proxy service on port 8080. Check whether another service is already using this port.");
    }

    #[test]
    fn the_ca_certificate_is_also_served_as_pem() {
        let (server, dir) = server("pem");
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let client = Arc::new(TcpStream::connect(listener.local_addr().unwrap()).unwrap());
        let mut out = Vec::new();
        Connection { server: &server, cfg: &ProxyListener::default(), gate: None, client, local_port: 0 }.serve_certificate(&mut out, "/cert/pem").unwrap();
        let pem = openssl::x509::X509::from_der(&server.ca().ca_certificate_der().unwrap()).unwrap().to_pem().unwrap();
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/x-pem-file\r\nContent-Disposition: attachment; filename=\"rustsuite-ca.pem\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            pem.len()
        );
        assert_eq!(out, [head.as_bytes(), &pem].concat());
        assert!(pem.starts_with(b"-----BEGIN CERTIFICATE-----\n"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_full_pool_refuses_a_connection_and_goes_on_accepting() {
        let (server, dir) = server("full");
        server.listeners()[0].port = i32::from(TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap().local_addr().unwrap().port());
        server.start_all();
        let port = server.running_port().unwrap() as u16;
        let ask = || {
            let mut c = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
            c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut got = Vec::new();
            let _ = c.write_all(b"GET http://rustsuite/cert HTTP/1.1\r\n\r\n").and_then(|_| c.read_to_end(&mut got));
            got.len()
        };
        server.busy.store(MAX_POOL, Ordering::SeqCst);
        assert_eq!(ask(), 0);
        server.busy.store(0, Ordering::SeqCst);
        assert!(ask() > 0);
        server.stop_all();
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A browser that says nothing for longer than CLIENT_TIMEOUT keeps its WebSocket.
    #[test]
    fn an_upgraded_connection_has_no_read_timeout() {
        let (server, dir) = server("ws-idle");
        let origin = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let mut browser = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let client = Arc::new(listener.accept().unwrap().0);
        let upgrade = format!("GET / HTTP/1.1\r\nHost: {}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\r\n", origin.local_addr().unwrap());
        browser.write_all(upgrade.as_bytes()).unwrap();
        thread::scope(|s| {
            s.spawn(|| Connection { server: &server, cfg: &ProxyListener::default(), gate: None, client: client.clone(), local_port: 0 }.run());
            let (mut up, _) = origin.accept().unwrap();
            read_head(&mut up).unwrap();
            up.write_all(b"HTTP/1.1 101 Switching Protocols\r\n\r\n\x81\x02hi").unwrap();
            let mut got = [0u8; 40];
            browser.read_exact(&mut got).unwrap();
            assert!(got.ends_with(b"\x81\x02hi"), "the relay is running: {got:?}");
            assert_eq!(client.read_timeout().unwrap(), None);
            browser.shutdown(Shutdown::Both).unwrap();
        });
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn replacements_expand_groups() {
        assert_eq!(replace_all("type='hidden' x", r#"(?i)type\s*=\s*(["']?)hidden\1"#, "type=${1}text${1}"), "type='text' x");
        assert_eq!(replace_all("A\r\n\r\n", "(\r?\n)+$", ""), "A");
        assert_eq!(replace_all("a=1; Secure; b", r"(?i);\s*secure(?=\s*(;|$))", ""), "a=1; b");
    }
}
