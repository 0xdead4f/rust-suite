use super::http_client::{TIMEOUT, connect_at, connect_tcp_or, explain, now_ms, route_key, unpack_within};
use super::network_config::{check_identity, os_message, sni_name, tls_failure};
use super::{Bytes, HttpClientOptions, HttpClientResult, HttpMessage, HttpMode, HttpService, InetAddress, NetworkConfig, TlsContext, rooted};
use http_body_util::{BodyExt, Full};
use hyper::Uri;
use hyper::header::{CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue};
use hyper::http::uri::Scheme;
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::{Connected, Connection};
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::error::Error as StdError;
use std::future::Future;
use std::io;
use std::net::IpAddr;
use std::pin::Pin;
use std::sync::{Arc, LazyLock, mpsc};
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tower_service::Service;

pub(crate) type SharedClient = Client<Connector, Full<bytes::Bytes>>;
type BoxError = Box<dyn StdError + Send + Sync>;

/// The HTTP/2 send path, over hyper: HTTP/2 by ALPN, else HTTP/1.1. Not byte-exact, unlike the
/// HTTP/1 socket path, because the library writes the header block.
pub struct Http2Client;

static RUNTIME: LazyLock<Result<tokio::runtime::Runtime, String>> =
    LazyLock::new(|| tokio::runtime::Builder::new_multi_thread().worker_threads(2).thread_name("http2-client").enable_all().build().map_err(|e| e.to_string()));

/// One client keeps to one connect timeout, one set of protocols and one route (see [`route_key`]).
static SHARED: LazyLock<Mutex<HashMap<String, SharedClient>>> = LazyLock::new(Mutex::default);

impl Http2Client {
    pub fn send(svc: &HttpService, req: &HttpMessage, opt: &HttpClientOptions) -> HttpClientResult {
        let mut r = HttpClientResult::default();
        let t0 = now_ms();
        match exchange(svc, req, opt) {
            Ok((out, remote_ip)) => {
                r.response = Some(out);
                r.remote_ip = remote_ip;
            }
            Err(e) => r.error = e,
        }
        r.millis = now_ms() - t0;
        r
    }
}

fn client(opt: &HttpClientOptions, svc: &HttpService) -> Result<SharedClient, String> {
    let host = svc.host();
    let http1_only = opt.mode == HttpMode::Http1;
    let connect_timeout_ms = opt.connect_timeout_ms.max(1000);
    let build = |tls, verifies| {
        Client::builder(TokioExecutor::new()).pool_timer(TokioTimer::new()).http1_title_case_headers(true).build(Connector {
            connect_timeout_ms,
            tls,
            verifies,
            http1_only,
            env_proxy: false,
        })
    };
    // A host whose TLS is verified, or that is shown a client certificate, gets a client of its own.
    if !opt.h2_reuse || NetworkConfig::special(host) {
        let ctx = NetworkConfig::context(host).map_err(|e| e.message().to_string())?;
        return Ok(build(ctx, NetworkConfig::verifies()));
    }
    let key = format!("{http1_only} {connect_timeout_ms} {}", route_key(svc));
    if let Some(c) = SHARED.lock().get(&key) {
        return Ok(c.clone());
    }
    let ctx = NetworkConfig::trust_all_context().map_err(|e| e.message().to_string())?;
    Ok(SHARED.lock().entry(key).or_insert_with(|| build(ctx, false)).clone())
}

/// The client of the suite's own requests, checking certificates against the OS trust store and
/// going through `HTTPS_PROXY` where the suite names no proxy.
pub(crate) fn download_client(connect: Duration) -> Result<SharedClient, String> {
    let tls = NetworkConfig::verifying_context().map_err(|e| e.message().to_string())?;
    let connect_timeout_ms = connect.as_millis() as i32;
    // An answer that takes minutes to come must not hang on a connection that has died meanwhile.
    Ok(Client::builder(TokioExecutor::new()).timer(TokioTimer::new()).pool_timer(TokioTimer::new()).http2_keep_alive_interval(Duration::from_secs(30)).build(Connector {
        connect_timeout_ms,
        tls,
        verifies: true,
        http1_only: false,
        env_proxy: true,
    }))
}

#[derive(Clone)]
pub(crate) struct Connector {
    connect_timeout_ms: i32,
    tls: Arc<TlsContext>,
    verifies: bool,
    http1_only: bool,
    env_proxy: bool,
}

impl Service<Uri> for Connector {
    type Response = TokioIo<Conn>;
    type Error = BoxError;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send>>;

    fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, uri: Uri) -> Self::Future {
        let this = self.clone();
        Box::pin(async move {
            let secure = uri.scheme() == Some(&Scheme::HTTPS);
            let host = uri.host().unwrap_or("").to_string();
            let port = uri.port_u16().unwrap_or(if secure { 443 } else { 80 });
            let svc = HttpService::new(&host, i32::from(port), secure);
            let fallback = if this.env_proxy && secure { NetworkConfig::env_proxy(&host) } else { None };
            // The settings may come from somebody else's project. Where no certificate shows who answers, such as a model
            // on this computer, neither their host names nor their proxies say where the suite's own requests go.
            let direct = this.env_proxy && (!secure || host == "localhost" || NetworkConfig::literal_ip(&host).is_some_and(|ip| ip.is_loopback()));
            let connecting = move || {
                let connected = if direct {
                    InetAddress::by_name(svc.host()).and_then(|at| connect_at(&at, &svc, this.connect_timeout_ms))
                } else {
                    connect_tcp_or(&svc, this.connect_timeout_ms, fallback)
                };
                connected.map_err(|e| explain(e, &svc))
            };
            let (tcp, remote_ip) = tokio::task::spawn_blocking(connecting).await??;
            tcp.set_nonblocking(true)?;
            let tcp = TcpStream::from_std(tcp)?;
            if !secure {
                return Ok(TokioIo::new(Conn { io: Box::new(tcp), h2: false, remote_ip }));
            }
            // An address is never sent as the server name.
            let literal = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')).unwrap_or(&host).parse::<IpAddr>().is_ok();
            let sni = if literal { None } else { sni_name(&host) };
            let mut ssl = this.tls.ssl(&host, i32::from(port), sni.as_deref())?;
            if !this.http1_only {
                ssl.set_alpn_protos(b"\x02h2\x08http/1.1")?;
            }
            if this.verifies {
                check_identity(&mut ssl, &host)?;
            }
            let mut s = tokio_openssl::SslStream::new(ssl, tcp)?;
            if let Err(e) = Pin::new(&mut s).connect().await {
                return Err(tls_failure(s.ssl(), e, &host, true).into());
            }
            let h2 = s.ssl().selected_alpn_protocol() == Some(b"h2");
            Ok(TokioIo::new(Conn { io: Box::new(s), h2, remote_ip }))
        })
    }
}

trait Io: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Io for T {}

pub(crate) struct Conn {
    io: Box<dyn Io>,
    h2: bool,
    remote_ip: String,
}

/// The address a response came from, carried on it by its connection.
#[derive(Clone)]
struct RemoteIp(String);

impl Connection for Conn {
    fn connected(&self) -> Connected {
        let c = Connected::new().extra(RemoteIp(self.remote_ip.clone()));
        if self.h2 { c.negotiated_h2() } else { c }
    }
}

impl AsyncRead for Conn {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_read(cx, buf)
    }
}

impl AsyncWrite for Conn {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.io).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_shutdown(cx)
    }
}

fn exchange(svc: &HttpService, req: &HttpMessage, opt: &HttpClientOptions) -> Result<(HttpMessage, String), String> {
    let scheme = if svc.secure() { "https" } else { "http" };
    let authority = if svc.default_port() { svc.host().to_string() } else { format!("{}:{}", svc.host(), svc.port()) };
    let query = req.query();
    // Without the slash it would go on the host's name.
    let mut pq = rooted(&req.path());
    if !query.is_empty() {
        pq.push('?');
        pq.push_str(&query);
    }
    let url = format!("{scheme}://{authority}{pq}");
    let uri: hyper::Uri = url.parse().map_err(|e: hyper::http::uri::InvalidUri| e.to_string())?;

    let method_name = match req.method() {
        m if m.is_empty() => "GET".to_string(),
        m => m,
    };
    if method_name == "CONNECT" {
        return Err("method CONNECT is not supported".to_string());
    }
    let method = hyper::Method::from_bytes(&Bytes::bytes(&method_name))
        .map_err(|_| format!("illegal method \"{}\"", method_name.replace('\n', "\\n").replace('\r', "\\r").replace('\t', "\\t")))?;

    let mut request = hyper::Request::builder().method(method).uri(uri).body(Full::new(bytes::Bytes::from(req.body().to_vec()))).map_err(|e| e.to_string())?;
    for line in req.header_lines() {
        let Some(c) = line.find(':') else { continue };
        let n = Bytes::trim(&line[..c]);
        let v = Bytes::trim(&line[c + 1..]);
        let nl = n.to_lowercase();
        // The library owns these.
        let passed = if nl == "connection" {
            !opt.h2_strip_connection
        } else {
            !(nl.is_empty() || nl.starts_with(':') || ["content-length", "transfer-encoding", "upgrade", "keep-alive", "host", "expect"].contains(&nl.as_str()))
        };
        if !passed {
            continue;
        }
        // A name or value the library will not carry is left out.
        if let (Ok(name), Ok(value)) = (HeaderName::from_bytes(&Bytes::bytes(n)), HeaderValue::from_bytes(&Bytes::bytes(v))) {
            request.headers_mut().append(name, value);
        }
    }

    let client = client(opt, svc)?;
    let read_timeout = Duration::from_millis(opt.read_timeout_ms.max(1000) as u64);
    let listed_stream = NetworkConfig::streams(svc, &req.path());
    // An event stream is followed for this long, as over HTTP/1; 0 is without end.
    let follow_ms = match opt.stream_timeout_ms {
        0 => i64::MAX,
        ms if ms < 0 => 2000,
        ms => i64::from(ms),
    };
    let most = if opt.max_response_bytes == 0 { usize::MAX } else { opt.max_response_bytes };
    let longest = opt.cut_at(0);
    let rt = RUNTIME.as_ref().map_err(Clone::clone)?;
    let (tx, rx) = mpsc::channel();
    rt.spawn(async move {
        let outcome = async {
            let resp = match tokio::time::timeout(read_timeout, client.request(request)).await {
                Err(_) => return Err(TIMEOUT.to_string()),
                Ok(Err(e)) => return Err(describe(&e)),
                Ok(Ok(r)) => r,
            };
            let cut_at = now_ms().saturating_add(longest);
            let (head, mut incoming) = resp.into_parts();
            let streaming = listed_stream || (NetworkConfig::event_streams_stream() && is_event_stream(&head.headers));
            let until = streaming.then(|| now_ms().saturating_add(follow_ms));
            let mut body = Vec::new();
            while body.len() < most && now_ms() < cut_at && until.is_none_or(|t| now_ms() < t) {
                let wait = until.map_or(read_timeout, |t| Duration::from_millis((t - now_ms()).max(0) as u64));
                match tokio::time::timeout(wait, incoming.frame()).await {
                    Err(_) if streaming => break,
                    Err(_) => return Err(TIMEOUT.to_string()),
                    Ok(None) => break,
                    Ok(Some(frame)) => {
                        if let Ok(data) = frame.map_err(|e| describe(&e))?.into_data() {
                            body.extend_from_slice(&data);
                        }
                    }
                }
            }
            body.truncate(most);
            Ok((head, body))
        }
        .await;
        let _ = tx.send(outcome);
    });
    let (head, body) = rx.recv().map_err(|_| "interrupted".to_string())??;

    let ver = if head.version == hyper::Version::HTTP_2 { "HTTP/2" } else { "HTTP/1.1" };
    let mut raw = format!("{ver} {}\r\n", head.status.as_u16()).into_bytes();
    for (name, value) in &head.headers {
        raw.extend_from_slice(name.as_str().as_bytes());
        raw.extend_from_slice(b": ");
        raw.extend_from_slice(value.as_bytes());
        raw.extend_from_slice(b"\r\n");
    }
    raw.extend_from_slice(b"\r\n");
    raw.extend_from_slice(&body);
    let mut out = HttpMessage::new(raw);
    unpack_within(&mut out, opt);
    let remote_ip = head.extensions.get::<RemoteIp>().map_or(String::new(), |ip| ip.0.clone());
    Ok((out, remote_ip))
}

fn is_event_stream(headers: &HeaderMap) -> bool {
    headers.get(CONTENT_TYPE).is_some_and(|t| String::from_utf8_lossy(t.as_bytes()).to_lowercase().contains("text/event-stream"))
}

/// The deepest cause's message.
fn describe(e: &(dyn StdError + 'static)) -> String {
    let mut cur = e;
    while let Some(next) = cur.source() {
        cur = next;
    }
    match cur.downcast_ref::<std::io::Error>() {
        Some(io) => os_message(io),
        None => cur.to_string(),
    }
}
