use super::network_config::{os_message, sni_name, tls_failure};
use super::{Bytes, Http2Client, HttpMessage, HttpMode, HttpService, InetAddress, NetworkConfig, PlatformAuth, Scope, UpstreamProxy, UpstreamProxyType, rooted, split_url};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use indexmap::IndexMap;
use openssl::ssl::{ErrorCode, Ssl, SslStream};
use parking_lot::{Mutex, RwLock};
use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::io::{self, Read, Write};
use std::net::{IpAddr, Shutdown, SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

static DEFAULT_CONNECT_TIMEOUT_MS: AtomicI32 = AtomicI32::new(15000);
static DEFAULT_READ_TIMEOUT_MS: AtomicI32 = AtomicI32::new(30000);
static DEFAULT_KEEP_ALIVE: AtomicBool = AtomicBool::new(false);
/// What is kept of a stream that a [`StreamSink`] follows, which may run for days.
const MAX_STREAM_KEPT: usize = 16 * 1024 * 1024;

/// Whether a redirect from the first service to the second is followed.
pub type RedirectFilter = Arc<dyn Fn(&HttpService, &HttpService) -> bool + Send + Sync>;

/// Given a successful streaming response as it arrives: first its head, then each piece of its body, chunk sizes
/// taken out. An empty piece says that the server is quiet. False ends the reading.
pub type StreamSink = Arc<dyn Fn(&[u8]) -> bool + Send + Sync>;

/// `Default` reads the suite's defaults as they are now.
#[derive(Clone)]
pub struct HttpClientOptions {
    pub connect_timeout_ms: i32,
    pub read_timeout_ms: i32,
    pub update_content_length: bool,
    pub unpack_gzip: bool,
    pub follow_redirects: bool,
    pub max_redirects: i32,
    pub keep_alive: bool,
    /// `None` follows all.
    pub redirect_filter: Option<RedirectFilter>,
    /// Only redirects to what is in it are followed.
    pub redirect_scope: Option<Arc<Scope>>,
    pub cookies_in_redirects: bool,
    /// Off uses HTTP/1 on another host.
    pub mode_across_hosts: bool,
    pub h2_reuse: bool,
    pub h2_strip_connection: bool,
    /// How long a streaming response is read for, in milliseconds; 0 reads until it ends, -1 uses the read timeout.
    pub stream_timeout_ms: i32,
    /// A longer answer is cut off there, and its connection closed; 0 for any length. Over HTTP/1 its head and chunk sizes
    /// count too.
    pub max_response_bytes: usize,
    /// One that still comes this long after its first byte is cut off as well, in milliseconds; 0 for any time.
    pub max_response_ms: i32,
    /// Over HTTP/1 only. With it a stream is read for as long as it runs.
    pub stream_to: Option<StreamSink>,
    pub mode: HttpMode,
}

impl Default for HttpClientOptions {
    fn default() -> Self {
        HttpClientOptions {
            connect_timeout_ms: HttpClient::default_connect_timeout_ms(),
            read_timeout_ms: HttpClient::default_read_timeout_ms(),
            update_content_length: false,
            unpack_gzip: true,
            follow_redirects: false,
            max_redirects: 5,
            keep_alive: HttpClient::default_keep_alive(),
            redirect_filter: None,
            redirect_scope: None,
            cookies_in_redirects: false,
            mode_across_hosts: true,
            h2_reuse: true,
            h2_strip_connection: true,
            stream_timeout_ms: -1,
            max_response_bytes: 0,
            max_response_ms: 0,
            stream_to: None,
            mode: HttpMode::Http1,
        }
    }
}

impl HttpClientOptions {
    pub fn new() -> Self {
        Self::default()
    }

    /// When an answer is cut off that began at `began`.
    pub(super) fn cut_at(&self, began: i64) -> i64 {
        if self.max_response_ms == 0 { i64::MAX } else { began.saturating_add(self.max_response_ms.into()) }
    }
}

#[derive(Clone, Debug)]
pub struct HttpClientResult {
    pub response: Option<HttpMessage>,
    pub remote_ip: String,
    pub millis: i64,
    /// When the request was written, in epoch milliseconds; 0 when it never was.
    pub sent_at: i64,
    /// Milliseconds from the request being written to the first byte of the response; -1 when not measured.
    pub first_byte_millis: i64,
    pub error: String,
    pub redirects_followed: i32,
    /// A 100 Continue the server sent before the response, when the settings keep it.
    pub interim: Option<Vec<u8>>,
}

impl Default for HttpClientResult {
    fn default() -> Self {
        HttpClientResult { response: None, remote_ip: String::new(), millis: 0, sent_at: 0, first_byte_millis: -1, error: String::new(), redirects_followed: 0, interim: None }
    }
}

impl HttpClientResult {
    pub fn ok(&self) -> bool {
        self.error.is_empty() && self.response.is_some()
    }
}

/// The upstream proxy per destination; `None` goes direct.
pub trait ProxyProvider: Send + Sync {
    fn proxy_for(&self, svc: &HttpService) -> Option<UpstreamProxy>;
}

impl<F: Fn(&HttpService) -> Option<UpstreamProxy> + Send + Sync> ProxyProvider for F {
    fn proxy_for(&self, svc: &HttpService) -> Option<UpstreamProxy> {
        self(svc)
    }
}

/// A reason refuses the request; `None` lets it go.
pub type HttpClientGate = Arc<dyn Fn(&HttpService, &HttpMessage) -> Option<String> + Send + Sync>;

static PROXY_PROVIDER: RwLock<Option<Arc<dyn ProxyProvider>>> = RwLock::new(None);
static GATE: RwLock<Option<HttpClientGate>> = RwLock::new(None);

/// What went wrong opening or using a connection, which decides how it is reported.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NetError {
    UnknownHost(String),
    Timeout(String),
    Connect(String),
    Tls(String),
    Other(String),
}

impl NetError {
    pub fn message(&self) -> &str {
        match self {
            NetError::UnknownHost(m) | NetError::Timeout(m) | NetError::Connect(m) | NetError::Tls(m) | NetError::Other(m) => m,
        }
    }
}

impl fmt::Display for NetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for NetError {}

impl From<io::Error> for NetError {
    fn from(e: io::Error) -> Self {
        let kind = e.kind();
        let text = os_message(&e);
        // A failure raised here and passed through an io::Error.
        if let Some(inner) = e.into_inner()
            && let Ok(n) = inner.downcast::<NetError>()
        {
            return *n;
        }
        match kind {
            io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => NetError::Timeout("Read timed out".into()),
            io::ErrorKind::ConnectionReset => NetError::Other("Connection reset".into()),
            _ => NetError::Other(text),
        }
    }
}

impl From<NetError> for io::Error {
    fn from(e: NetError) -> Self {
        let kind = match e {
            NetError::UnknownHost(_) => io::ErrorKind::NotFound,
            NetError::Timeout(_) => io::ErrorKind::TimedOut,
            NetError::Connect(_) => io::ErrorKind::ConnectionRefused,
            NetError::Tls(_) => io::ErrorKind::InvalidData,
            NetError::Other(_) => io::ErrorKind::Other,
        };
        io::Error::new(kind, e)
    }
}

/// Sends a request byte for byte as given: no header reordering, no Content-Length correction.
#[derive(Clone, Copy, Debug, Default)]
pub struct HttpClient;

impl HttpClient {
    pub fn new() -> Self {
        HttpClient
    }

    pub fn default_connect_timeout_ms() -> i32 {
        DEFAULT_CONNECT_TIMEOUT_MS.load(Ordering::SeqCst)
    }
    pub fn default_read_timeout_ms() -> i32 {
        DEFAULT_READ_TIMEOUT_MS.load(Ordering::SeqCst)
    }

    /// In seconds; zero or less waits without limit.
    pub fn set_default_timeouts(connect_seconds: i32, read_seconds: i32) {
        let ms = |s: i32| if s <= 0 { i32::MAX } else { (i64::from(s) * 1000).min(i64::from(i32::MAX)) as i32 };
        DEFAULT_CONNECT_TIMEOUT_MS.store(ms(connect_seconds), Ordering::SeqCst);
        DEFAULT_READ_TIMEOUT_MS.store(ms(read_seconds), Ordering::SeqCst);
    }

    pub fn default_keep_alive() -> bool {
        DEFAULT_KEEP_ALIVE.load(Ordering::SeqCst)
    }
    pub fn set_default_keep_alive(b: bool) {
        DEFAULT_KEEP_ALIVE.store(b, Ordering::SeqCst);
    }

    pub fn set_proxy_provider(p: Option<Arc<dyn ProxyProvider>>) {
        *PROXY_PROVIDER.write() = p;
    }

    pub fn set_gate(g: Option<HttpClientGate>) {
        *GATE.write() = g;
    }

    /// A connected socket, its TLS trusting every certificate, for the WebSocket relay.
    pub fn open_socket(svc: &HttpService, connect_timeout_ms: i32, read_timeout_ms: i32) -> Result<Arc<ClientSocket>, NetError> {
        connect(svc, connect_timeout_ms, read_timeout_ms)
    }

    /// Send, following redirects per the options, unless the gate refuses the request. A redirect it refuses is
    /// not followed.
    pub fn send(&self, svc: &HttpService, request: &HttpMessage, opt: &HttpClientOptions) -> HttpClientResult {
        if let Some(refused) = refused(svc, request) {
            return HttpClientResult { error: refused, ..HttpClientResult::default() };
        }
        self.send_following_redirects(svc, request.copy(), opt)
    }

    fn send_following_redirects(&self, svc: &HttpService, request: HttpMessage, opt: &HttpClientOptions) -> HttpClientResult {
        let mut r = HttpClientResult::default();
        let mut cur = svc.clone();
        let mut req = request;
        let start = now_ms();

        let mut mode = opt.mode;
        let mut hop = 0;
        loop {
            if opt.update_content_length && req.is_request() && !req.body().is_empty() {
                req.update_content_length();
            }
            let mut one = self.send_once(&cur, &req, opt, mode);
            // A 401 is answered with the host's credentials.
            if one.ok() && one.response.as_ref().is_some_and(|m| m.status_code() == 401) {
                let kept = HttpClientOptions { keep_alive: true, ..opt.clone() };
                let mut sock = None; // an NTLM handshake lives on one connection, shared with no other send
                one = PlatformAuth::answer(&cur, &req, one, &mut |m| {
                    let r;
                    (r, sock) = exchange(&cur, &m, &kept, sock.take());
                    r
                });
                keep_idle(&cur, sock.filter(|_| opt.keep_alive));
            }
            r.remote_ip = one.remote_ip;
            r.sent_at = one.sent_at;
            r.first_byte_millis = one.first_byte_millis;
            r.error = one.error;
            r.response = one.response;
            if one.interim.is_some() {
                r.interim = one.interim;
            }
            if !r.ok() {
                break;
            }

            if !opt.follow_redirects || hop >= opt.max_redirects {
                break;
            }
            let Some(resp) = r.response.as_ref() else { break };
            let sc = resp.status_code();
            let Some(loc) = NetworkConfig::redirect_target(resp) else { break };
            if loc.trim().is_empty() {
                break;
            }
            let status_3xx = (300..=399).contains(&sc);

            let Some((to, target)) = redirect_to(&cur, &req.path(), Bytes::trim(&loc)) else { break };
            if let Some(filter) = &opt.redirect_filter
                && !filter(&cur, &to)
            {
                break;
            }
            if !opt.mode_across_hosts && !to.host().eq_ignore_ascii_case(cur.host()) {
                mode = HttpMode::Http1;
            }
            // Only where it leads is the server's. The rest of the request was the sender's to send.
            let asked = HttpMessage::new(Bytes::bytes(&format!("GET {target} HTTP/1.1\r\n\r\n")));
            if opt.redirect_scope.as_ref().is_some_and(|scope| !scope.is_message_in_scope(&to, &asked, mode)) {
                break;
            }
            let carried = opt.cookies_in_redirects.then(|| Self::merge_cookies(req.header("Cookie").as_deref(), resp));
            cur = to;
            let mut nr = req.copy();
            if sc == 303 || ((sc == 301 || sc == 302 || !status_3xx) && !nr.method().eq_ignore_ascii_case("GET")) {
                nr.set_method("GET");
                nr.set_body(&[]);
                nr.remove_header("Content-Length");
                nr.remove_header("Content-Type");
            }
            nr.set_request_target(&target);
            let host_header = if cur.default_port() { cur.host().to_string() } else { format!("{}:{}", cur.host(), cur.port()) };
            nr.set_header("Host", &host_header);
            if let Some(c) = carried.filter(|c| !c.is_empty()) {
                nr.set_header("Cookie", &c);
            }
            if refused(&cur, &nr).is_some() {
                break;
            }
            req = nr;
            r.redirects_followed += 1;
            hop += 1;
        }
        r.millis = now_ms() - start;
        r
    }

    /// Rewrites bare line feeds in the header lines to CRLF; the body is left as it is.
    pub fn normalise_line_endings(raw: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(raw.len() + 16);
        let (mut i, mut line_start) = (0, 0);
        while i < raw.len() {
            let b = raw[i];
            i += 1;
            if b != 10 {
                out.push(b);
                continue;
            }
            let had_cr = i > 1 && raw[i - 2] == 13;
            if !had_cr {
                out.push(13);
            }
            out.push(10);
            let len = i - 1 - line_start - usize::from(had_cr);
            line_start = i;
            if len == 0 {
                break; // the blank line: the body follows untouched
            }
        }
        out.extend_from_slice(&raw[i..]);
        out
    }

    /// The request's cookies with the ones the response sets laid over them.
    pub fn merge_cookies(existing: Option<&str>, response: &HttpMessage) -> String {
        let mut jar = IndexMap::new();
        let mut put = |pair: &str| {
            if let Some((name, value)) = pair.split_once('=').filter(|(name, _)| !name.is_empty()) {
                jar.insert(Bytes::trim(name).to_string(), Bytes::trim(value).to_string());
            }
        };
        existing.into_iter().flat_map(|e| e.split(';')).for_each(&mut put);
        for cookie in response.headers("Set-Cookie") {
            put(cookie.split(';').next().unwrap_or(""));
        }
        jar.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("; ")
    }

    fn send_once(&self, svc: &HttpService, request: &HttpMessage, opt: &HttpClientOptions, mode: HttpMode) -> HttpClientResult {
        if mode != HttpMode::Http1 {
            if mode == opt.mode {
                return Http2Client::send(svc, request, opt);
            }
            let mut other = opt.clone();
            other.mode = mode;
            return Http2Client::send(svc, request, &other);
        }
        // A kept connection gone stale means sending again, but never once the server may have acted.
        if opt.keep_alive
            && let Some(kept) = take_idle(svc)
        {
            let (r, sock) = exchange(svc, request, opt, Some(kept));
            if r.ok() || r.first_byte_millis >= 0 || r.error == TIMEOUT {
                keep_idle(svc, sock);
                return r;
            }
        }
        let (r, sock) = exchange(svc, request, opt, None);
        keep_idle(svc, sock);
        r
    }

    pub fn read_response(input: &mut dyn Read, request_method: &str) -> io::Result<Vec<u8>> {
        Self::read_response_with(input, request_method, None, -1, None, false, None)
    }

    /// Read the head, then a body framed by Content-Length, by chunks or by the close.
    ///
    /// `stream_timeout_ms` is how long a streaming response is read for: 0 for as long as it runs, -1
    /// for the socket's own timeout. `framed[0]` is set when the body was read to the end its framing
    /// gives, and only one can be read out of the head; `framed[1]` when it was read as a stream.
    pub fn read_response_with(
        input: &mut dyn Read,
        request_method: &str,
        sock: Option<&ClientSocket>,
        stream_timeout_ms: i32,
        framed: Option<&mut [bool; 2]>,
        stream_url: bool,
        sink: Option<&StreamSink>,
    ) -> io::Result<Vec<u8>> {
        let mut unread = [false; 2];
        let framed = framed.unwrap_or(&mut unread);
        *framed = [false; 2];
        let mut head = read_head(input, 512 * 1024)?;
        if head.is_empty() {
            return Ok(head);
        }

        let probe = HttpMessage::new(head.clone());
        let status = probe.status_code();
        let no_body = request_method.eq_ignore_ascii_case("HEAD") || status == 204 || status == 304 || (100..200).contains(&status);
        if no_body {
            framed[0] = true;
            return Ok(head);
        }

        let mut buf = [0u8; 8192];
        let te = probe.header("Transfer-Encoding");
        let cl = probe.header("Content-Length");
        let chunked = te.is_some_and(|t| t.to_lowercase().contains("chunked"));
        let content_type = probe.header("Content-Type");
        let endless = stream_url || (NetworkConfig::event_streams_stream() && content_type.is_some_and(|t| t.to_lowercase().contains("text/event-stream")));
        let streaming = endless || (!chunked && cl.is_none());
        let clear = !streaming && one_framing(&probe);
        // Any other answer may still be replaced, as a 401 is once the credentials are sent.
        let sink = sink.filter(|_| endless && (200..300).contains(&status));
        let mut until;
        let mut followed;
        let input: &mut dyn Read = match sock {
            Some(s) if let Some(sink) = sink => {
                s.set_so_timeout(1000)?;
                followed = Followed { input, sink };
                &mut followed
            }
            Some(s) if streaming && stream_timeout_ms >= 0 => {
                if stream_timeout_ms == 0 {
                    s.set_so_timeout(0)?;
                    input
                } else {
                    until = UntilDeadline::new(input, s, now_ms() + i64::from(stream_timeout_ms))?;
                    &mut until
                }
            }
            // A stream read by a tool that does not follow them is left after a moment; an open-ended
            // response ends when the server has been quiet for the open-ended timeout.
            Some(s) if streaming => {
                if endless {
                    until = UntilDeadline::new(input, s, now_ms() + 2000)?;
                    &mut until
                } else {
                    let quiet = NetworkConfig::open_ended_ms();
                    if quiet > 0 {
                        s.set_so_timeout(quiet)?;
                    }
                    input
                }
            }
            _ => input,
        };
        framed[1] = endless;
        if sink.is_some_and(|sink| !sink(&head)) {
            return Ok(head);
        }
        let room = match sink {
            None => usize::MAX,
            Some(_) if NetworkConfig::stores_streams() => MAX_STREAM_KEPT,
            Some(_) => 0,
        };
        let keep = |kept: &mut Vec<u8>, piece: &[u8]| {
            if kept.len() < room {
                kept.extend_from_slice(piece);
            }
        };
        let pass_on = |piece: &[u8]| sink.is_none_or(|sink| sink(piece));

        if chunked {
            let mut body = Vec::new();
            // Until the last chunk arrives, at least one byte is.
            let mut missing = 1;
            // A stream may keep its chunk framing, so each piece is seen as the server sent it.
            let keep_framing = endless && !NetworkConfig::strips_chunked();
            'chunks: while let Some(line) = read_line(input)? {
                if keep_framing {
                    keep(&mut body, line.strip_suffix(b"\r").unwrap_or(&line));
                    keep(&mut body, b"\r\n");
                }
                let text = Bytes::str(&line);
                let mut sz = Bytes::trim(&text);
                if let Some(semi) = sz.find(';') {
                    sz = &sz[..semi];
                }
                let Some(n) = i32::from_str_radix(Bytes::trim(sz), 16).ok() else { break };
                if n < 0 {
                    break;
                }
                if n == 0 {
                    missing = 0;
                    // A body given a Content-Length has no place for trailers, so only kept framing keeps them.
                    while let Some(line) = read_line(input)? {
                        if keep_framing {
                            keep(&mut body, line.strip_suffix(b"\r").unwrap_or(&line));
                            keep(&mut body, b"\r\n");
                        }
                        if line.is_empty() || line == b"\r" {
                            framed[0] = clear;
                            break;
                        }
                    }
                    break;
                }
                // Never allocate from the server's chunk-size claim.
                let mut remaining = n as usize;
                while remaining > 0 {
                    let want = remaining.min(buf.len());
                    let k = read_some(input, &mut buf[..want])?;
                    if k == 0 {
                        break;
                    }
                    keep(&mut body, &buf[..k]);
                    remaining -= k;
                    if !pass_on(&buf[..k]) {
                        break 'chunks;
                    }
                }
                if remaining > 0 {
                    missing = remaining;
                    break;
                }
                read_line(input)?;
                if keep_framing {
                    keep(&mut body, b"\r\n");
                }
            }
            if keep_framing {
                head.extend_from_slice(&body);
                return Ok(head);
            }
            // Only a head ending in CRLFCRLF ends where `HttpMessage` puts its end, so any other is edited
            // with the body attached.
            let alone = head.ends_with(b"\r\n\r\n");
            if !alone {
                head.extend_from_slice(&body);
            }
            let mut m = HttpMessage::new(head);
            m.remove_header("Transfer-Encoding");
            // Longer than the body when the server broke off, as it would be without chunks.
            let length = body.len() + if streaming { 0 } else { missing };
            m.set_header("Content-Length", &length.to_string());
            let mut raw = m.raw().to_vec();
            if alone {
                raw.extend_from_slice(&body);
            }
            return Ok(raw);
        }

        if let Some(cl) = &cl {
            let n = Bytes::trim(cl).parse::<i32>().unwrap_or(-1);
            if n >= 0 {
                let mut remaining = n as usize;
                while remaining > 0 {
                    let want = remaining.min(buf.len());
                    let k = read_some(input, &mut buf[..want])?;
                    if k == 0 {
                        break;
                    }
                    keep(&mut head, &buf[..k]);
                    remaining -= k;
                    if !pass_on(&buf[..k]) {
                        break;
                    }
                }
                framed[0] = clear && remaining == 0;
                return Ok(head);
            }
        }

        loop {
            match read_some(input, &mut buf) {
                Ok(0) => break,
                Ok(k) => {
                    keep(&mut head, &buf[..k]);
                    if !pass_on(&buf[..k]) {
                        break;
                    }
                }
                Err(e) if is_timeout(&e) => break,
                Err(e) => return Err(e),
            }
        }
        Ok(head)
    }

    /// Replace a compressed body with its plaintext, dropping the header.
    pub fn unpack(m: &mut HttpMessage) {
        let Some(ce) = m.header("Content-Encoding") else { return };
        let enc = Bytes::trim(&ce).to_lowercase();
        if m.body().is_empty() {
            return;
        }
        let decoded = if enc.contains("gzip") {
            gunzip(m.body())
        } else if enc.contains("deflate") {
            inflate(m.body())
        } else if enc.contains("br") {
            unbrotli(m.body())
        } else {
            return;
        };
        match decoded {
            Ok(out) => {
                m.remove_header("Content-Encoding");
                m.set_header("Content-Length", &out.len().to_string());
                m.set_body(&out);
            }
            Err(e) => super::Debug::log(&format!("could not decode {enc} body: {e}")),
        }
    }
}

fn refused(svc: &HttpService, request: &HttpMessage) -> Option<String> {
    let gate = GATE.read().clone();
    gate.and_then(|refuse| refuse(svc, request))
}

pub(crate) const TIMEOUT: &str = "timeout";

pub(crate) fn explain(e: NetError, svc: &HttpService) -> String {
    match e {
        NetError::UnknownHost(_) => format!("unknown host: {}", svc.host()),
        NetError::Timeout(_) => TIMEOUT.to_string(),
        NetError::Connect(_) => format!("failed to connect to {}:{}", svc.host(), svc.port()),
        NetError::Tls(m) => format!("TLS error: {m}"),
        NetError::Other(m) => m,
    }
}

/// One request and its response on `kept`, or on a new connection; gives the connection back when
/// it is fit for another request.
fn exchange(svc: &HttpService, request: &HttpMessage, opt: &HttpClientOptions, kept: Option<Arc<ClientSocket>>) -> (HttpClientResult, Option<Arc<ClientSocket>>) {
    let mut r = HttpClientResult::default();
    let mut sock = kept;
    let mut keep = false;
    if let Err(e) = exchange_on(svc, request, opt, &mut sock, &mut r, &mut keep) {
        r.error = explain(e, svc);
    }
    if let Some(s) = sock.take_if(|_| !keep) {
        s.close();
    }
    (r, sock)
}

fn exchange_on(
    svc: &HttpService,
    request: &HttpMessage,
    opt: &HttpClientOptions,
    sock: &mut Option<Arc<ClientSocket>>,
    r: &mut HttpClientResult,
    keep: &mut bool,
) -> Result<(), NetError> {
    let s = match sock.as_ref() {
        Some(s) => {
            s.set_so_timeout(opt.read_timeout_ms)?;
            Arc::clone(s)
        }
        None => {
            let s = connect(svc, opt.connect_timeout_ms, opt.read_timeout_ms)?;
            *sock = Some(Arc::clone(&s));
            s
        }
    };
    r.remote_ip = s.remote_ip().to_string();

    let mut out: &ClientSocket = &s;
    out.write_all(request.raw())?;
    out.flush()?;
    let sent = now_ms();
    r.sent_at = sent;
    // Buffered, so the head is not read a byte per socket read; the interim and final responses share
    // the buffer.
    let mut timed = io::BufReader::with_capacity(16 * 1024, Timed { sock: &s, sent, longest: opt.cut_at(0), until: i64::MAX, first_byte: &mut r.first_byte_millis });

    let mut framed = [false; 2];
    let stream_url = NetworkConfig::streams(svc, &request.path());
    let method = request.method();
    let most = if opt.max_response_bytes == 0 { u64::MAX } else { opt.max_response_bytes as u64 };
    let mut read =
        || HttpClient::read_response_with(&mut (&mut timed).take(most), &method, Some(&*s), opt.stream_timeout_ms, Some(&mut framed), stream_url, opt.stream_to.as_ref());
    let mut raw = read()?;
    // The real response follows the interim ones. After a 101 the connection speaks another protocol.
    for _ in 0..5 {
        match status_of(&raw) {
            100 if !NetworkConfig::understands_100() => break,
            100 if !NetworkConfig::removes_100() => r.interim = Some(raw),
            100 | 102..=199 => {}
            _ => break,
        }
        raw = read()?;
    }
    // Or cut off, and then the rest of it is still to come.
    let leftover = !timed.buffer().is_empty() || now_ms() >= timed.get_ref().until;
    if raw.is_empty() {
        r.error = "empty response".to_string();
        return Ok(());
    }
    let mut resp = HttpMessage::new(raw);
    if framed[1] && !NetworkConfig::stores_streams() && !resp.body().is_empty() {
        resp.set_body(&[]);
    }
    // After an interim response the real one would be taken for the answer to the next request.
    *keep = opt.keep_alive && framed[0] && !leftover && resp.status_code() >= 200 && !closes(request) && !closes(&resp) && is_whole(request);
    unpack_within(&mut resp, opt);
    r.response = Some(resp);
    Ok(())
}

/// Unpacks `m` if the options say so, and no more of it than they let an answer have. The length in its head stays that of the
/// whole, as in any answer that was cut off.
pub(super) fn unpack_within(m: &mut HttpMessage, opt: &HttpClientOptions) {
    if opt.unpack_gzip {
        HttpClient::unpack(m);
        if opt.max_response_bytes != 0 && m.body().len() > opt.max_response_bytes {
            let kept = m.body()[..opt.max_response_bytes].to_vec();
            m.set_body(&kept);
        }
    }
}

/// Where a redirect leads and the target to ask for there: as the server wrote it, unless it is
/// relative.
fn redirect_to(from: &HttpService, path: &str, location: &str) -> Option<(HttpService, String)> {
    let url = if split_url(location).is_some() {
        location.to_string()
    } else if location.starts_with("//") {
        format!("{}:{location}", from.protocol())
    } else if location.starts_with('/') {
        format!("{}{location}", from.url())
    } else {
        url::Url::parse(&Bytes::utf8(&format!("{}{}", from.url(), rooted(path)))).ok()?.join(&Bytes::utf8(location)).ok()?.into()
    };
    let (_, _, rest) = split_url(&url)?;
    Some((HttpService::parse(&url)?, rooted(rest.split('#').next().unwrap_or(""))))
}

fn status_of(raw: &[u8]) -> i32 {
    let end = raw.iter().position(|&b| b == b'\n').map_or(raw.len(), |i| i + 1);
    HttpMessage::new(raw[..end].to_vec()).status_code()
}

/// Whether every reader finds the same end of the body in the head: a header line that some would skip or read
/// otherwise, two lengths, or a length beside chunks leave it in doubt, which is what request smuggling lives on.
fn one_framing(m: &HttpMessage) -> bool {
    let clean = |l: &[u8]| l.strip_suffix(b"\r").is_some_and(unbroken);
    let mut lines = m.raw()[..m.body_offset()].split(|&b| b == b'\n');
    let plain = lines.next().is_some_and(clean) && lines.take_while(|l| *l != b"\r").all(|l| clean(l) && named(l));
    let (coding, length) = (m.headers("Transfer-Encoding"), m.headers("Content-Length"));
    plain
        && match (&coding[..], &length[..]) {
            ([], []) => true,
            ([], [n]) => n.bytes().all(|b| b.is_ascii_digit()) && n.parse::<i32>().is_ok(),
            ([coding], []) => coding.eq_ignore_ascii_case("chunked"),
            _ => false,
        }
}

/// Whether the body ends exactly where every reader finds its end.
pub(crate) fn is_whole(m: &HttpMessage) -> bool {
    one_framing(m) && read_body(&mut m.body(), m).is_ok_and(|b| b == m.body())
}

/// The body that `head` frames, its chunk sizes and line ends written anew. A size claimed in the framing is never
/// trusted for allocation. A body that stops short is an UnexpectedEof, one whose chunks cannot be read is
/// InvalidData.
pub(crate) fn read_body(input: &mut dyn Read, head: &HttpMessage) -> io::Result<Vec<u8>> {
    fn cut_off() -> io::Error {
        io::Error::new(io::ErrorKind::UnexpectedEof, "the body stops short")
    }
    fn take(input: &mut dyn Read, n: i32, out: &mut Vec<u8>) -> io::Result<()> {
        let got = input.take(n as u64).read_to_end(out)?;
        if got == n as usize { Ok(()) } else { Err(cut_off()) }
    }
    fn line(input: &mut dyn Read) -> io::Result<Vec<u8>> {
        let mut l = read_line(input)?.ok_or_else(cut_off)?;
        if l.ends_with(b"\r") {
            l.pop();
        }
        Ok(l)
    }
    let mut out = Vec::new();
    if !head.header("Transfer-Encoding").is_some_and(|te| te.to_lowercase().contains("chunked")) {
        let length = head.header("Content-Length").and_then(|cl| cl.parse::<i32>().ok()).unwrap_or(0);
        take(input, length.max(0), &mut out)?;
        return Ok(out);
    }
    let malformed = || io::Error::new(io::ErrorKind::InvalidData, "the chunks of the request's body cannot be read");
    loop {
        let sized = line(input)?;
        let (size, extensions) = sized.split_at(sized.iter().position(|&b| b == b';').unwrap_or(sized.len()));
        let size = Bytes::str(size);
        let size = Bytes::trim(&size);
        let n = i32::from_str_radix(size, 16).ok().filter(|_| size.bytes().all(|b| b.is_ascii_hexdigit()) && unbroken(extensions)).ok_or_else(malformed)?;
        out.extend_from_slice(format!("{n:x}").as_bytes());
        out.extend_from_slice(extensions);
        out.extend_from_slice(b"\r\n");
        take(input, n, &mut out)?;
        if n == 0 {
            break;
        }
        if !line(input)?.is_empty() {
            return Err(malformed());
        }
        out.extend_from_slice(b"\r\n");
    }
    // Trailers, then an empty line.
    loop {
        let field = line(input)?;
        if !field.is_empty() && !(unbroken(&field) && named(&field)) {
            return Err(malformed());
        }
        out.extend_from_slice(&field);
        out.extend_from_slice(b"\r\n");
        if field.is_empty() {
            return Ok(out);
        }
    }
}

/// Nothing in it that a reader could take for the end of a line.
fn unbroken(l: &[u8]) -> bool {
    l.iter().all(|&b| b >= b' ' || b == b'\t')
}

/// A header field: a name, then a colon.
fn named(l: &[u8]) -> bool {
    l.iter().position(|&b| b == b':').is_some_and(|n| n > 0 && l[..n].iter().all(u8::is_ascii_graphic))
}

pub(crate) fn closes(m: &HttpMessage) -> bool {
    let c = m.header("Connection").map(|c| c.to_lowercase());
    if c.as_deref().is_some_and(|c| c.contains("close")) {
        return true;
    }
    m.start_line().contains("HTTP/1.0") && !c.is_some_and(|c| c.contains("keep-alive"))
}

pub(crate) fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

struct Idle {
    socket: Arc<ClientSocket>,
    since: i64,
}

/// By [`idle_key`], newest last.
static IDLE: LazyLock<Mutex<HashMap<String, Vec<Idle>>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
const IDLE_MILLIS: i64 = 30_000;

fn idle_key(svc: &HttpService) -> String {
    format!("{}:{}:{} {}", svc.host().to_lowercase(), svc.port(), svc.secure(), route_key(svc))
}

fn take_idle(svc: &HttpService) -> Option<Arc<ClientSocket>> {
    let kept = IDLE.lock().get_mut(&idle_key(svc))?.pop()?;
    (!kept.socket.is_closed() && now_ms() - kept.since <= IDLE_MILLIS).then_some(kept.socket)
}

fn keep_idle(svc: &HttpService, socket: Option<Arc<ClientSocket>>) {
    let Some(socket) = socket else { return };
    let (key, since) = (idle_key(svc), now_ms());
    let mut idle = IDLE.lock();
    idle.retain(|_, kept| {
        kept.retain(|i| since - i.since <= IDLE_MILLIS);
        !kept.is_empty()
    });
    idle.entry(key).or_default().push(Idle { socket, since });
}

/// Notes when the first byte arrives, and ends `longest` after it, at `until`.
struct Timed<'a> {
    sock: &'a ClientSocket,
    sent: i64,
    longest: i64,
    until: i64,
    first_byte: &'a mut i64,
}

impl Read for Timed<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if now_ms() >= self.until {
            return Ok(0);
        }
        let mut s = self.sock;
        let n = s.read(buf)?;
        if n > 0 && *self.first_byte < 0 {
            let now = now_ms();
            *self.first_byte = now - self.sent;
            self.until = now.saturating_add(self.longest);
        }
        Ok(n)
    }
}

/// Ends at a deadline, so a response that never finishes is returned as far as it got.
struct UntilDeadline<'a> {
    input: &'a mut dyn Read,
    deadline: i64,
}

impl<'a> UntilDeadline<'a> {
    fn new(input: &'a mut dyn Read, sock: &ClientSocket, deadline: i64) -> io::Result<Self> {
        sock.set_so_timeout(250)?;
        Ok(UntilDeadline { input, deadline })
    }
}

impl Read for UntilDeadline<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        // Looked at before every read: a stream that never falls quiet must end too.
        while now_ms() < self.deadline {
            match self.input.read(buf) {
                Err(e) if is_timeout(&e) => {}
                other => return other,
            }
        }
        Ok(0)
    }
}

/// Reads on through a server's silences while the sink is there. A stream that fails ends there: what came of it
/// is with the sink already.
struct Followed<'a> {
    input: &'a mut dyn Read,
    sink: &'a StreamSink,
}

impl Read for Followed<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            match read_some(self.input, buf) {
                Err(e) if is_timeout(&e) && (self.sink)(&[]) => {}
                got => return Ok(got.unwrap_or(0)),
            }
        }
    }
}

pub(crate) fn is_timeout(e: &io::Error) -> bool {
    matches!(e.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock)
}

/// `None` at the end.
pub(crate) fn read_byte(input: &mut dyn Read) -> io::Result<Option<u8>> {
    let mut one = [0u8; 1];
    Ok((read_some(input, &mut one)? == 1).then_some(one[0]))
}

/// 0 at the end.
pub(crate) fn read_some(input: &mut dyn Read, buf: &mut [u8]) -> io::Result<usize> {
    loop {
        match input.read(buf) {
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            other => return other,
        }
    }
}

/// Without its line feed; a carriage return before it stays. `None` at the end.
pub(crate) fn read_line(input: &mut dyn Read) -> io::Result<Option<Vec<u8>>> {
    let mut b = Vec::new();
    loop {
        match read_byte(input)? {
            None => return Ok((!b.is_empty()).then_some(b)),
            Some(10) => return Ok(Some(b)),
            Some(c) => b.push(c),
        }
    }
}

/// A message's head with the blank line that ends it, or what came before the end or `limit`.
pub(crate) fn read_head(input: &mut dyn Read, limit: usize) -> io::Result<Vec<u8>> {
    let mut head = Vec::new();
    while head.len() <= limit && !head.ends_with(b"\n\n") && !head.ends_with(b"\n\r\n") {
        let Some(b) = read_byte(input)? else { break };
        head.push(b);
    }
    Ok(head)
}

/// A few megabytes can be made to unpack to all the memory there is.
const MAX_UNPACKED: usize = 64 * 1024 * 1024;

fn read_unpacked(from: impl Read, out: &mut Vec<u8>) -> io::Result<()> {
    from.take((MAX_UNPACKED + 1 - out.len()) as u64).read_to_end(out)?;
    if out.len() > MAX_UNPACKED {
        return Err(io::Error::other("it unpacks to more than 64 MB"));
    }
    Ok(())
}

/// Member after member; what follows the last is ignored.
fn gunzip(body: &[u8]) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut rest = body;
    loop {
        read_unpacked(flate2::bufread::GzDecoder::new(&mut rest), &mut out)?;
        if !rest.starts_with(&[0x1f, 0x8b, 8]) {
            return Ok(out);
        }
    }
}

fn inflate(body: &[u8]) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    read_unpacked(flate2::bufread::ZlibDecoder::new(body), &mut out)?;
    Ok(out)
}

fn unbrotli(body: &[u8]) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    read_unpacked(brotli_decompressor::Decompressor::new(body, 4096), &mut out)?;
    Ok(out)
}

fn upstream_for(svc: &HttpService) -> Option<UpstreamProxy> {
    let provider = PROXY_PROVIDER.read().clone();
    provider.and_then(|p| p.proxy_for(svc))
}

/// The address a connection to `svc` goes to; `None` through a proxy, where the name may be the proxy's to resolve.
pub(crate) fn direct_address(svc: &HttpService) -> Option<IpAddr> {
    let proxied = upstream_for(svc).or_else(|| NetworkConfig::socks_for(svc.host())).is_some();
    if proxied { None } else { NetworkConfig::resolve(svc.host()).ok().map(|a| a.ip()) }
}

/// A connection is reused only while this is the same, so one made directly is not used once a
/// proxy or a DNS override is set.
pub(crate) fn route_key(svc: &HttpService) -> String {
    let up = upstream_for(svc).or_else(|| NetworkConfig::socks_for(svc.host()));
    format!("{up:?} {:?}", NetworkConfig::fixed_ip(svc.host()))
}

/// Every connection to a target, HTTP/1 or HTTP/2, is opened here, so none goes around the upstream
/// proxy, the SOCKS proxy or the DNS overrides.
pub(crate) fn connect_tcp(svc: &HttpService, timeout_ms: i32) -> Result<(TcpStream, String), NetError> {
    connect_tcp_or(svc, timeout_ms, None)
}

/// Through `fallback` where the suite's settings name no proxy for `svc`.
pub(crate) fn connect_tcp_or(svc: &HttpService, timeout_ms: i32, fallback: Option<UpstreamProxy>) -> Result<(TcpStream, String), NetError> {
    let up = upstream_for(svc);
    let fallback = fallback.filter(|_| up.is_none() && NetworkConfig::socks_for(svc.host()).is_none());
    connect_through(svc, timeout_ms, up.or(fallback))
}

fn connect_direct(svc: &HttpService, timeout_ms: i32) -> Result<(TcpStream, String), NetError> {
    connect_at(&NetworkConfig::resolve(svc.host())?, svc, timeout_ms)
}

pub(crate) fn connect_at(addr: &InetAddress, svc: &HttpService, timeout_ms: i32) -> Result<(TcpStream, String), NetError> {
    let port = check_port(svc.port())?;
    Ok((tcp_connect(SocketAddr::new(addr.ip(), port), timeout_ms)?, addr.host_address()))
}

fn connect_through(svc: &HttpService, connect_timeout_ms: i32, up: Option<UpstreamProxy>) -> Result<(TcpStream, String), NetError> {
    let via_settings = up.is_none();
    Ok(match up.or_else(|| NetworkConfig::socks_for(svc.host())) {
        None => connect_direct(svc, connect_timeout_ms)?,
        Some(p) if p.kind == UpstreamProxyType::Socks => {
            let remote_dns = !via_settings || NetworkConfig::socks_resolves();
            socks_connect(svc, &p, connect_timeout_ms, remote_dns)?
        }
        Some(p) => {
            let (addr, tcp) = connect_proxy(&p, connect_timeout_ms)?;
            // A proxy that takes the connection and never answers must not hold the sender for good.
            tcp.set_read_timeout((connect_timeout_ms > 0).then(|| Duration::from_millis(connect_timeout_ms as u64)))?;
            http_connect_tunnel(&tcp, svc, &p)?;
            (tcp, addr.host_address())
        }
    })
}

fn connect(svc: &HttpService, connect_timeout_ms: i32, read_timeout_ms: i32) -> Result<Arc<ClientSocket>, NetError> {
    let (tcp, remote_ip) = connect_tcp(svc, connect_timeout_ms)?;
    let base = ClientSocket::new(tcp, None, remote_ip);
    base.set_so_timeout(read_timeout_ms)?;
    if !svc.secure() {
        return Ok(Arc::new(base));
    }
    let ctx = NetworkConfig::context(svc.host())?;
    let mut ssl = ctx.ssl(svc.host(), svc.port(), sni_name(svc.host()).as_deref()).map_err(|e| NetError::Tls(e.to_string()))?;
    NetworkConfig::prepare(&mut ssl, svc.host());
    let conn = match handshake(ssl, &base.tcp, svc.host()) {
        Ok(c) => c,
        Err(e) => {
            let _ = base.tcp.shutdown(Shutdown::Both);
            return Err(e);
        }
    };
    NetworkConfig::handshaken(conn.ssl(), svc.host());
    Ok(Arc::new(ClientSocket::new(base.tcp, Some((conn, svc.host().to_string())), base.remote_ip)))
}

/// A client handshake, its records passing through memory; reads wait as long as the socket's timeout.
pub(crate) fn handshake(ssl: Ssl, tcp: &TcpStream, host: &str) -> Result<SslStream<MemIo>, NetError> {
    let mut conn = SslStream::new(ssl, MemIo::default()).map_err(|e| NetError::Tls(e.to_string()))?;
    loop {
        let r = conn.connect();
        // A fatal alert goes out too.
        let out = std::mem::take(&mut conn.get_mut().pending);
        let sent = if out.is_empty() { Ok(()) } else { (&*tcp).write_all(&out) };
        match r {
            Ok(()) => {
                sent?;
                return Ok(conn);
            }
            Err(e) if e.code() == ErrorCode::WANT_READ => {
                sent?;
                pull(tcp, conn.get_mut())?;
            }
            Err(e) => {
                let eof = conn.get_ref().eof;
                return Err(tls_failure(conn.ssl(), e, host, eof));
            }
        }
    }
}

fn pull(tcp: &TcpStream, io: &mut MemIo) -> io::Result<()> {
    let mut chunk = [0u8; 16 * 1024];
    let n = read_some(&mut &*tcp, &mut chunk)?;
    io.put(&chunk[..n]);
    Ok(())
}

fn check_port(port: i32) -> Result<u16, NetError> {
    u16::try_from(port).map_err(|_| NetError::Other(format!("port out of range:{port}")))
}

/// 0 waits without limit.
fn tcp_connect(addr: SocketAddr, timeout_ms: i32) -> Result<TcpStream, NetError> {
    if timeout_ms < 0 {
        return Err(NetError::Other("connect: timeout can't be negative".into()));
    }
    let r = if timeout_ms == 0 { TcpStream::connect(addr) } else { TcpStream::connect_timeout(&addr, Duration::from_millis(timeout_ms as u64)) };
    r.map_err(|e| match e.kind() {
        // No OS error: the wait ran out.
        io::ErrorKind::TimedOut if e.raw_os_error().is_none() => NetError::Timeout("Connect timed out".into()),
        io::ErrorKind::ConnectionRefused | io::ErrorKind::TimedOut | io::ErrorKind::NotConnected => NetError::Connect(os_message(&e)),
        _ => NetError::Other(os_message(&e)),
    })
}

/// A failure names the proxy: the caller words the others after the destination, which was never asked.
fn connect_proxy(p: &UpstreamProxy, timeout_ms: i32) -> Result<(InetAddress, TcpStream), NetError> {
    let port = check_port(p.port)?;
    InetAddress::by_name(&p.host)
        .and_then(|addr| tcp_connect(SocketAddr::new(addr.ip(), port), timeout_ms).map(|tcp| (addr, tcp)))
        .map_err(|_| NetError::Other(format!("failed to connect to the upstream proxy {}:{}", p.host, p.port)))
}

fn http_connect_tunnel(tcp: &TcpStream, target: &HttpService, up: &UpstreamProxy) -> Result<(), NetError> {
    let hp = format!("{}:{}", target.host(), target.port());
    let mut sb = format!("CONNECT {hp} HTTP/1.1\r\nHost: {hp}\r\n");
    if !up.user.is_empty() {
        let cred = STANDARD.encode(Bytes::bytes(&format!("{}:{}", up.user, up.pass)));
        sb.push_str(&format!("Proxy-Authorization: Basic {cred}\r\n"));
    }
    sb.push_str("\r\n");
    let mut s = tcp;
    s.write_all(&Bytes::bytes(&sb))?;
    s.flush()?;
    let resp = HttpMessage::new(read_head(&mut s, 64 * 1024)?);
    if resp.status_code() / 100 != 2 {
        return Err(NetError::Other(format!("upstream proxy refused CONNECT: {}", resp.start_line())));
    }
    Ok(())
}

/// SOCKS 5, falling back to SOCKS 4 when the proxy does not answer as version 5, all within the
/// connect timeout. With `remote_dns` the proxy resolves the name.
fn socks_connect(svc: &HttpService, up: &UpstreamProxy, ct: i32, remote_dns: bool) -> Result<(TcpStream, String), NetError> {
    let target = if remote_dns { None } else { Some(NetworkConfig::resolve(svc.host())?) };
    let port = check_port(svc.port())?;
    if ct < 0 {
        return Err(NetError::Other("connect: timeout can't be negative".into()));
    }
    let deadline = (ct > 0).then(|| Instant::now() + Duration::from_millis(ct as u64));
    let (_, tcp) = connect_proxy(up, ct)?;
    // The wildcard address when the proxy resolved the name.
    let remote_ip = target.as_ref().map_or_else(|| "0.0.0.0".to_string(), |a| a.host_address());
    let mut out = &tcp;
    out.write_all(&[5, 2, 0, 2])?;
    let mut data = [0u8; 2];
    socks_reply(&tcp, &mut data, deadline)?;
    if data[0] != 5 {
        let Some(addr) = &target else {
            return Err(NetError::UnknownHost(format!("{}/<unresolved>:{port}", svc.host())));
        };
        socks_v4(&tcp, addr, port, deadline)?;
        return Ok((tcp, remote_ip));
    }
    if data[1] == 0xFF {
        return Err(NetError::Other("SOCKS : No acceptable methods".into()));
    }
    if !socks_authenticate(&tcp, data[1], &up.host, deadline)? {
        return Err(NetError::Other("SOCKS : authentication failed".into()));
    }
    let mut req = vec![5, 1, 0];
    match target.as_ref().map(InetAddress::ip) {
        None => {
            req.push(3);
            req.push(svc.host().encode_utf16().count() as u8);
            req.extend(Bytes::bytes(svc.host()));
        }
        Some(IpAddr::V6(a)) => {
            req.push(4);
            req.extend(a.octets());
        }
        Some(IpAddr::V4(a)) => {
            req.push(1);
            req.extend(a.octets());
        }
    }
    req.extend((port).to_be_bytes());
    out.write_all(&req)?;
    let mut data = [0u8; 4];
    socks_reply(&tcp, &mut data, deadline)?;
    let failure = match data[1] {
        0 => {
            let bound = match data[3] {
                1 => Some(4),
                3 => {
                    let mut len = [0u8; 1];
                    socks_reply(&tcp, &mut len, deadline)?;
                    Some(usize::from(len[0]))
                }
                4 => Some(16),
                _ => None,
            };
            match bound {
                Some(n) => {
                    let mut addr = vec![0u8; n];
                    socks_reply(&tcp, &mut addr, deadline)?;
                    let mut port = [0u8; 2];
                    socks_reply(&tcp, &mut port, deadline)?;
                    None
                }
                None => Some("Reply from SOCKS server contains wrong code"),
            }
        }
        1 => Some("SOCKS server general failure"),
        2 => Some("SOCKS: Connection not allowed by ruleset"),
        3 => Some("SOCKS: Network unreachable"),
        4 => Some("SOCKS: Host unreachable"),
        5 => Some("SOCKS: Connection refused"),
        6 => Some("SOCKS: TTL expired"),
        7 => Some("SOCKS: Command not supported"),
        8 => Some("SOCKS: address type not supported"),
        _ => None,
    };
    if let Some(m) = failure {
        return Err(NetError::Other(m.into()));
    }
    let _ = tcp.set_read_timeout(None);
    Ok((tcp, remote_ip))
}

fn socks_v4(tcp: &TcpStream, addr: &InetAddress, port: u16, deadline: Option<Instant>) -> Result<(), NetError> {
    let IpAddr::V4(ip) = addr.ip() else {
        return Err(NetError::Other("SOCKS V4 requires IPv4 only addresses".into()));
    };
    let mut req = vec![4, 1];
    req.extend(port.to_be_bytes());
    req.extend(ip.octets());
    req.extend(Bytes::bytes(&user_name().unwrap_or_default()));
    req.push(0);
    let mut out = tcp;
    out.write_all(&req)?;
    let mut data = [0u8; 8];
    socks_reply(tcp, &mut data, deadline)?;
    if data[0] != 0 && data[0] != 4 {
        return Err(NetError::Other("Reply from SOCKS server has bad version".into()));
    }
    let failure = match data[1] {
        90 => None,
        91 => Some("SOCKS request rejected"),
        92 => Some("SOCKS server couldn't reach destination"),
        93 => Some("SOCKS authentication failed"),
        _ => Some("Reply from SOCKS server contains bad status"),
    };
    if let Some(m) = failure {
        return Err(NetError::Other(m.into()));
    }
    let _ = tcp.set_read_timeout(None);
    Ok(())
}

/// Without a name of its own, the proxy gets the user's and no password.
fn socks_authenticate(tcp: &TcpStream, method: u8, server: &str, deadline: Option<Instant>) -> Result<bool, NetError> {
    if method == 0 {
        return Ok(true);
    }
    if method != 2 {
        return Ok(false);
    }
    let (user, password) = match NetworkConfig::socks_login(Some(server)) {
        Some((u, p)) => (Some(u), Some(p)),
        None => (user_name(), None),
    };
    let Some(user) = user else { return Ok(false) };
    let mut msg = vec![1, user.encode_utf16().count() as u8];
    msg.extend(Bytes::bytes(&user));
    match password {
        Some(p) => {
            msg.push(p.encode_utf16().count() as u8);
            msg.extend(Bytes::bytes(&p));
        }
        None => msg.push(0),
    }
    let mut out = tcp;
    out.write_all(&msg)?;
    let mut data = [0u8; 2];
    socks_reply(tcp, &mut data, deadline)?;
    if data[1] != 0 {
        // RFC 1929: the connection is closed when authentication fails.
        let _ = tcp.shutdown(Shutdown::Both);
        return Ok(false);
    }
    Ok(true)
}

fn socks_reply(tcp: &TcpStream, data: &mut [u8], deadline: Option<Instant>) -> Result<(), NetError> {
    let mut received = 0;
    while received < data.len() {
        let wait = remaining_ms(deadline)?;
        tcp.set_read_timeout((wait > 0).then(|| Duration::from_millis(wait as u64)))?;
        let mut input = tcp;
        match input.read(&mut data[received..]) {
            Ok(0) => return Err(NetError::Other("Malformed reply from SOCKS server".into())),
            Ok(n) => received += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) if is_timeout(&e) => return Err(NetError::Timeout("Connect timed out".into())),
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

/// 0 for no deadline; past it, a timeout.
fn remaining_ms(deadline: Option<Instant>) -> Result<i32, NetError> {
    let Some(d) = deadline else { return Ok(0) };
    let left = d.saturating_duration_since(Instant::now()).as_millis();
    if left == 0 {
        return Err(NetError::Timeout("Connect timed out".into()));
    }
    Ok(left.min(i32::MAX as u128) as i32)
}

fn user_name() -> Option<String> {
    std::env::var("USER").or_else(|_| std::env::var("USERNAME")).ok()
}

/// One thread may read while another writes, and [`close`](Self::close) from any thread ends a
/// blocked read. Read and write through `&ClientSocket`.
pub struct ClientSocket {
    tcp: TcpStream,
    tls: Option<Tls>,
    remote_ip: String,
    closed: AtomicBool,
}

struct Tls {
    state: Mutex<SslStream<MemIo>>,
    host: String,
    /// Held while records go out, so they leave in the order they were made.
    write_lock: Mutex<()>,
    /// Held by the one reader; the state is not held while it waits, so writes go on meanwhile.
    read_lock: Mutex<()>,
}

/// Where a TLS connection's records pass. Reading never blocks: with nothing there it gives
/// WouldBlock, or the end once that was read.
#[derive(Default)]
pub(crate) struct MemIo {
    incoming: VecDeque<u8>,
    pub(crate) pending: Vec<u8>,
    pub(crate) eof: bool,
}

impl MemIo {
    /// Nothing means the end.
    pub(crate) fn put(&mut self, data: &[u8]) {
        if data.is_empty() {
            self.eof = true;
        } else {
            self.incoming.extend(data);
        }
    }
}

impl Read for MemIo {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.incoming.is_empty() && !self.eof {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        self.incoming.read(buf)
    }
}

impl Write for MemIo {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.pending.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl ClientSocket {
    fn new(tcp: TcpStream, conn: Option<(SslStream<MemIo>, String)>, remote_ip: String) -> ClientSocket {
        ClientSocket {
            tcp,
            tls: conn.map(|(conn, host)| Tls { state: Mutex::new(conn), host, write_lock: Mutex::new(()), read_lock: Mutex::new(()) }),
            remote_ip,
            closed: AtomicBool::new(false),
        }
    }

    pub fn remote_ip(&self) -> &str {
        &self.remote_ip
    }

    /// How long a read waits, in milliseconds; 0 waits without limit.
    pub fn set_so_timeout(&self, ms: i32) -> io::Result<()> {
        if ms < 0 {
            return Err(NetError::Other("timeout can't be negative".into()).into());
        }
        self.tcp.set_read_timeout((ms > 0).then(|| Duration::from_millis(ms as u64)))
    }

    /// TLS says goodbye first, as far as it can without waiting on a writer.
    pub fn close(&self) {
        if self.closed.swap(true, Ordering::SeqCst) {
            return;
        }
        if let Some(t) = &self.tls
            && let Some(_w) = t.write_lock.try_lock()
        {
            let data = {
                let mut st = t.state.lock();
                let _ = st.shutdown();
                std::mem::take(&mut st.get_mut().pending)
            };
            let _ = (&self.tcp).write_all(&data);
        }
        let _ = self.tcp.shutdown(Shutdown::Both);
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    fn read_tls(&self, t: &Tls, buf: &mut [u8]) -> io::Result<usize> {
        let _reader = t.read_lock.lock();
        loop {
            let (got, answer) = {
                let mut st = t.state.lock();
                let got = st.ssl_read(buf);
                (got, !st.get_ref().pending.is_empty())
            };
            if answer {
                self.flush_pending(t);
            }
            match got {
                Ok(n) => return Ok(n),
                Err(e) if e.code() == ErrorCode::WANT_READ => {}
                Err(e) if e.code() == ErrorCode::ZERO_RETURN => return Ok(0),
                Err(e) if e.code() == ErrorCode::SYSCALL && e.io_error().is_none() => return Ok(0),
                Err(e) => return Err(self.failure(t, e)),
            }
            self.pull(t)?;
        }
    }

    /// The state is not held while waiting.
    fn pull(&self, t: &Tls) -> io::Result<()> {
        let mut chunk = [0u8; 16 * 1024];
        let n = read_some(&mut &self.tcp, &mut chunk)?;
        t.state.lock().get_mut().put(&chunk[..n]);
        Ok(())
    }

    fn write_tls(&self, t: &Tls, buf: &[u8]) -> io::Result<usize> {
        {
            let _w = t.write_lock.lock();
            for part in buf.chunks(64 * 1024) {
                let mut done = 0;
                while done < part.len() {
                    let wrote = t.state.lock().ssl_write(&part[done..]);
                    self.drain(t)?;
                    match wrote {
                        Ok(n) => done += n,
                        // Renegotiating: the peer's answer is read by the reader if one is at it, else here.
                        Err(e) if e.code() == ErrorCode::WANT_READ => match t.read_lock.try_lock() {
                            Some(_reader) => self.pull(t)?,
                            None => std::thread::sleep(Duration::from_millis(10)),
                        },
                        Err(e) => return Err(self.failure(t, e)),
                    }
                }
            }
        }
        // A record a reader made while this one was writing.
        self.flush_pending(t);
        Ok(buf.len())
    }

    fn failure(&self, t: &Tls, e: openssl::ssl::Error) -> io::Error {
        let st = t.state.lock();
        tls_failure(st.ssl(), e, &t.host, st.get_ref().eof).into()
    }

    /// The caller holds the write lock.
    fn drain(&self, t: &Tls) -> io::Result<()> {
        loop {
            let data = std::mem::take(&mut t.state.lock().get_mut().pending);
            if data.is_empty() {
                return Ok(());
            }
            (&self.tcp).write_all(&data)?;
        }
    }

    /// Unless a writer is already at it: it looks again once done.
    fn flush_pending(&self, t: &Tls) {
        loop {
            let Some(w) = t.write_lock.try_lock() else { return };
            let r = self.drain(t);
            drop(w);
            if r.is_err() || t.state.lock().get_ref().pending.is_empty() {
                return;
            }
        }
    }
}

fn socket_closed() -> io::Error {
    io::Error::new(io::ErrorKind::NotConnected, NetError::Other("Socket closed".into()))
}

impl Read for &ClientSocket {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let s: &ClientSocket = self;
        if s.is_closed() {
            return Err(socket_closed());
        }
        if buf.is_empty() {
            return Ok(0);
        }
        let r = match &s.tls {
            None => (&s.tcp).read(buf),
            Some(t) => s.read_tls(t, buf),
        };
        match r {
            Ok(0) | Err(_) if s.is_closed() => Err(socket_closed()),
            // The read waited out its timeout.
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => Err(io::Error::new(io::ErrorKind::TimedOut, NetError::Timeout("Read timed out".into()))),
            r => r,
        }
    }
}

impl Write for &ClientSocket {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let s: &ClientSocket = self;
        if s.is_closed() {
            return Err(socket_closed());
        }
        match &s.tls {
            None => (&s.tcp).write(buf),
            Some(t) => s.write_tls(t, buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        if let Some(t) = &self.tls {
            let _w = t.write_lock.lock();
            self.drain(t)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openssl::pkey::PKey;
    use openssl::ssl::{AlpnError, SslAcceptor, SslMethod};
    use openssl::x509::X509;
    use std::net::TcpListener;
    use std::thread;

    /// A TLS server on a local port, choosing from `alpn` (wire format); each connection goes to `answer`.
    fn tls_server(alpn: &'static [u8], answer: impl Fn(&mut SslStream<TcpStream>) + Send + 'static) -> u16 {
        let ck = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).expect("certificate");
        let mut b = SslAcceptor::mozilla_intermediate_v5(SslMethod::tls()).expect("acceptor");
        b.set_certificate(&X509::from_der(ck.cert.der()).expect("certificate")).expect("certificate");
        b.set_private_key(&PKey::private_key_from_der(&ck.signing_key.serialize_der()).expect("key")).expect("key");
        b.set_alpn_select_callback(move |_, offered| openssl::ssl::select_next_proto(alpn, offered).ok_or(AlpnError::NOACK));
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
        port
    }

    fn head(input: &mut impl Read) -> String {
        let mut sb = Vec::new();
        let mut one = [0u8; 1];
        while !sb.ends_with(b"\r\n\r\n") && matches!(input.read(&mut one), Ok(1)) {
            sb.push(one[0]);
        }
        Bytes::str(&sb)
    }

    fn get(host: &str) -> HttpMessage {
        HttpMessage::new(Bytes::bytes(&format!("GET /x HTTP/1.1\r\nHost: {host}\r\nAccept-Encoding: gzip\r\n\r\n")))
    }

    fn gzip(data: &[u8]) -> Vec<u8> {
        let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        e.write_all(data).expect("gzip");
        e.finish().expect("gzip")
    }

    #[test]
    fn a_tls_exchange_runs_over_the_suites_own_socket_and_the_http2_path_falls_back_to_http1() {
        let port = tls_server(b"\x08http/1.1", |s| {
            let h = head(s);
            let body = gzip(h.lines().next().unwrap_or("").as_bytes());
            let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\n\r\n", body.len()).as_bytes());
            let _ = s.write_all(&body);
            let _ = s.shutdown();
        });
        let svc = HttpService::new("localhost", i32::from(port), true);
        let r = HttpClient::new().send(&svc, &get("localhost"), &HttpClientOptions::new());
        assert!(r.ok(), "{}", r.error);
        let resp = r.response.expect("response");
        assert_eq!(resp.body_text(), "GET /x HTTP/1.1", "decrypted and unpacked");
        assert_eq!(r.remote_ip, "127.0.0.1");

        let opt = HttpClientOptions { mode: HttpMode::Http2, ..HttpClientOptions::new() };
        let r = HttpClient::new().send(&svc, &get("localhost"), &opt);
        assert!(r.ok(), "{}", r.error);
        let resp = r.response.expect("response");
        assert_eq!(resp.start_line(), "HTTP/1.1 200", "the server offered HTTP/1.1 alone");
        assert_eq!(resp.body_text(), "GET /x HTTP/1.1", "the library's request, unpacked");
        assert!(resp.header("Content-Encoding").is_none());
    }

    #[test]
    fn a_tls_socket_writes_while_a_read_waits_and_closing_it_ends_the_read() {
        let port = tls_server(b"", |s| {
            let mut buf = [0u8; 64];
            while let Ok(n) = s.read(&mut buf) {
                if n == 0 || s.write_all(&buf[..n]).and_then(|_| s.flush()).is_err() {
                    return;
                }
            }
        });
        let svc = HttpService::new("localhost", i32::from(port), true);
        let sock = HttpClient::open_socket(&svc, 5000, 0).expect("connected");
        let reader = {
            let sock = Arc::clone(&sock);
            thread::spawn(move || {
                let mut got = [0u8; 4];
                let mut r: &ClientSocket = &sock;
                r.read_exact(&mut got).map(|_| got)
            })
        };
        thread::sleep(Duration::from_millis(150));
        let mut w: &ClientSocket = &sock;
        w.write_all(b"ping").expect("written while the read waits");
        assert_eq!(&reader.join().expect("reader").expect("echo"), b"ping");

        let blocked = {
            let sock = Arc::clone(&sock);
            thread::spawn(move || {
                let mut r: &ClientSocket = &sock;
                r.read(&mut [0u8; 8])
            })
        };
        thread::sleep(Duration::from_millis(150));
        sock.close();
        let ended = blocked.join().expect("reader");
        assert!(ended.is_err_and(|e| NetError::from(e).message() == "Socket closed"), "a close ends the read");
    }

    #[test]
    fn a_socks5_proxy_is_given_the_name_to_resolve() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("listen");
        let port = listener.local_addr().expect("address").port();
        let asked = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&asked);
        thread::spawn(move || {
            let Ok((mut c, _)) = listener.accept() else { return };
            let mut greeting = [0u8; 4];
            let _ = c.read_exact(&mut greeting);
            seen.lock().extend_from_slice(&greeting);
            let _ = c.write_all(&[5, 0]);
            let mut req = [0u8; 5];
            let _ = c.read_exact(&mut req);
            let mut rest = vec![0u8; usize::from(req[4]) + 2];
            let _ = c.read_exact(&mut rest);
            seen.lock().extend_from_slice(&req);
            seen.lock().extend_from_slice(&rest);
            let _ = c.write_all(&[5, 0, 0, 1, 10, 0, 0, 1, 0, 80]);
            head(&mut c);
            let _ = c.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok");
        });
        let rule = UpstreamProxy { kind: UpstreamProxyType::Socks, host: "127.0.0.1".into(), port: i32::from(port), ..UpstreamProxy::default() };
        let svc = HttpService::new("far.test", 80, false);
        let (mut s, remote_ip) = connect_through(&svc, 5000, Some(rule)).expect("connected through the proxy");
        assert_eq!(remote_ip, "0.0.0.0", "the proxy resolved the name");
        s.write_all(get("far.test").raw()).expect("sent");
        let raw = HttpClient::read_response(&mut s, "GET").expect("read");
        assert_eq!(HttpMessage::new(raw).body_text(), "ok");
        let mut expected = vec![5, 2, 0, 2, 5, 1, 0, 3, 8];
        expected.extend_from_slice(b"far.test");
        expected.extend_from_slice(&[0, 80]);
        assert_eq!(*asked.lock(), expected, "greeting, then CONNECT by name");
    }

    #[test]
    fn packed_bodies_are_unpacked_up_to_a_limit() {
        let unpacked = |enc: &str, body: &[u8]| {
            let mut m = HttpMessage::new(Bytes::concat(&[&Bytes::bytes(&format!("HTTP/1.1 200 OK\r\nContent-Encoding: {enc}\r\n\r\n")), body]));
            HttpClient::unpack(&mut m);
            m
        };
        let two = Bytes::concat(&[&gzip(b"one "), &gzip(b"two"), b"junk"]);
        let m = unpacked("gzip", &two);
        assert_eq!(m.body_text(), "one two", "member after member, the junk ignored");
        assert_eq!(m.header("Content-Length").as_deref(), Some("7"));
        assert!(m.header("Content-Encoding").is_none());

        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(b"deflated").expect("zlib");
        let z = z.finish().expect("zlib");
        assert_eq!(unpacked("deflate", &z).body_text(), "deflated");
        let cut = unpacked("deflate", &z[..z.len() - 6]);
        assert_eq!(cut.body(), &z[..z.len() - 6], "a stream that stops short is left as it came");
        assert_eq!(cut.header("Content-Encoding").as_deref(), Some("deflate"));

        let bomb = gzip(&vec![0; MAX_UNPACKED + 1]);
        assert_eq!(unpacked("gzip", &bomb).body(), bomb, "one that unpacks past the limit too");
    }
}
