//! An MCP server over Streamable HTTP, on the loopback address only. It speaks revision
//! 2026-07-28, where every request stands alone, and the earlier ones that open with `initialize`.

use std::convert::Infallible;
use std::io;
use std::net::{Ipv4Addr, TcpListener};
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use base64::prelude::BASE64_STANDARD;
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::{Bytes, Incoming};
use hyper::header::{ALLOW, AUTHORIZATION, CONTENT_TYPE, HeaderMap, ORIGIN, WWW_AUTHENTICATE};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde_json::{Value, json};
use tokio::runtime::{Builder, Runtime};

use super::config::{self, Mode};
use super::tools::{self, Effect, Run, Tool};
use crate::core::SuiteContext;

pub const DEFAULT_PORT: u16 = 8765;
const PATH: &str = "/mcp";
const CURRENT: &str = "2026-07-28";
const EARLIER: [&str; 3] = ["2025-11-25", "2025-06-18", "2025-03-26"];
const MAX_BODY: usize = 16 << 20;

const PARSE_ERROR: i32 = -32700;
const INVALID_REQUEST: i32 = -32600;
const METHOD_NOT_FOUND: i32 = -32601;
const INVALID_PARAMS: i32 = -32602;
const INTERNAL_ERROR: i32 = -32603;
const HEADER_MISMATCH: i32 = -32020;
const UNSUPPORTED_VERSION: i32 = -32022;

/// A running server; dropping it stops it.
pub struct McpServer {
    port: u16,
    runtime: Option<Runtime>,
}

impl McpServer {
    /// Listen on `port` of 127.0.0.1 (0 picks a free one), answering clients that send `token`.
    pub fn start(ctx: Arc<SuiteContext>, port: u16, token: String) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let runtime = Builder::new_multi_thread().worker_threads(1).thread_name("mcp").enable_all().build()?;
        let listener = {
            let _inside = runtime.enter();
            tokio::net::TcpListener::from_std(listener)?
        };
        let expected: Arc<str> = format!("Bearer {token}").into();
        runtime.spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                };
                let (ctx, expected) = (ctx.clone(), expected.clone());
                let service = service_fn(move |r| answer(ctx.clone(), expected.clone(), r));
                tokio::spawn(http1::Builder::new().timer(TokioTimer::new()).header_read_timeout(Duration::from_secs(30)).serve_connection(TokioIo::new(stream), service));
            }
        });
        Ok(McpServer { port, runtime: Some(runtime) })
    }

    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}{PATH}", self.port)
    }
}

impl Drop for McpServer {
    fn drop(&mut self) {
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}

type Reply = Response<Full<Bytes>>;

fn empty(status: StatusCode) -> Reply {
    let mut r = Response::new(Full::default());
    *r.status_mut() = status;
    r
}

fn json_reply(status: StatusCode, body: &Value) -> Reply {
    let mut r = Response::new(Full::new(body.to_string().into()));
    *r.status_mut() = status;
    r.headers_mut().insert(CONTENT_TYPE, "application/json".parse().expect("a valid header value"));
    r
}

fn authorised(headers: &HeaderMap, expected: &str) -> bool {
    headers.get(AUTHORIZATION).is_some_and(|given| given.len() == expected.len() && openssl::memcmp::eq(given.as_bytes(), expected.as_bytes()))
}

async fn answer(ctx: Arc<SuiteContext>, expected: Arc<str>, request: Request<Incoming>) -> Result<Reply, Infallible> {
    let (head, body) = request.into_parts();
    // Read the body even to refuse: a socket closed on unread bytes is reset, and the reset can beat the answer.
    let Ok(body) = Limited::new(body, MAX_BODY).collect().await else {
        return Ok(empty(StatusCode::PAYLOAD_TOO_LARGE));
    };
    let body = body.to_bytes();
    // Only a browser sends Origin, and no web page has business here.
    if head.headers.contains_key(ORIGIN) {
        return Ok(empty(StatusCode::FORBIDDEN));
    }
    if !authorised(&head.headers, &expected) {
        let mut r = empty(StatusCode::UNAUTHORIZED);
        r.headers_mut().insert(WWW_AUTHENTICATE, "Bearer".parse().expect("a valid header value"));
        return Ok(r);
    }
    if head.uri.path() != PATH {
        return Ok(empty(StatusCode::NOT_FOUND));
    }
    if head.method != Method::POST {
        let mut r = empty(StatusCode::METHOD_NOT_ALLOWED);
        r.headers_mut().insert(ALLOW, "POST".parse().expect("a valid header value"));
        return Ok(r);
    }
    // A tool may wait on the site under test, so it runs off the server's thread.
    let done = tokio::task::spawn_blocking(move || respond(&ctx, &head.headers, &body)).await;
    Ok(match done {
        Ok((status, Some(reply))) => json_reply(status, &reply),
        Ok((status, None)) => empty(status),
        Err(_) => empty(StatusCode::INTERNAL_SERVER_ERROR),
    })
}

struct Failure {
    status: StatusCode,
    code: i32,
    message: String,
    data: Option<Value>,
}

fn failure(status: StatusCode, code: i32, message: impl Into<String>) -> Failure {
    Failure { status, code, message: message.into(), data: None }
}

fn bad_request(code: i32, message: impl Into<String>) -> Failure {
    failure(StatusCode::BAD_REQUEST, code, message)
}

fn respond(ctx: &Arc<SuiteContext>, headers: &HeaderMap, body: &[u8]) -> (StatusCode, Option<Value>) {
    let message: Value = serde_json::from_slice(body).unwrap_or_default();
    let id = message.get("id").filter(|id| id.is_string() || id.is_number());
    let outcome = match message["method"].as_str() {
        _ if message.is_null() => Err(bad_request(PARSE_ERROR, "The body is not JSON")),
        Some(_) if id.is_none() => return (StatusCode::ACCEPTED, None),
        Some(method) => handle(ctx, headers, method, &message["params"]),
        None => Err(bad_request(INVALID_REQUEST, "The body is not a JSON-RPC request")),
    };
    match outcome {
        Ok(result) => (StatusCode::OK, Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))),
        Err(f) => {
            let mut error = json!({"code": f.code, "message": f.message});
            if let Some(data) = f.data {
                error["data"] = data;
            }
            (f.status, Some(json!({"jsonrpc": "2.0", "id": id, "error": error})))
        }
    }
}

fn handle(ctx: &Arc<SuiteContext>, headers: &HeaderMap, method: &str, params: &Value) -> Result<Value, Failure> {
    let header = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
    let stated = params["_meta"]["io.modelcontextprotocol/protocolVersion"].as_str();
    let version = stated.or_else(|| header("mcp-protocol-version"));
    let current = stated.is_some() || version == Some(CURRENT) || method == "server/discover";
    if current {
        check_current(params, stated, method, header)?;
    } else if method != "initialize"
        && let Some(v) = version
        && !EARLIER.contains(&v)
    {
        return Err(unsupported(v));
    }

    let info = json!({"name": "rustsuite", "version": env!("CARGO_PKG_VERSION")});
    let mut result = match method {
        "initialize" if !current => {
            let asked = params["protocolVersion"].as_str().and_then(|v| EARLIER.iter().find(|e| **e == v));
            json!({
                "protocolVersion": asked.unwrap_or(&EARLIER[0]),
                "capabilities": {"tools": {}},
                "serverInfo": info,
                "instructions": tools::INSTRUCTIONS,
            })
        }
        "ping" if !current => json!({}),
        "server/discover" => json!({
            "supportedVersions": supported(),
            "capabilities": {"tools": {}},
            "instructions": tools::INSTRUCTIONS,
            "ttlMs": 3_600_000,
            "cacheScope": "private",
        }),
        "tools/list" => json!({"tools": listed()?, "ttlMs": 0, "cacheScope": "private"}),
        "tools/call" => called(ctx, params)?,
        _ => {
            let status = if current { StatusCode::NOT_FOUND } else { StatusCode::OK };
            return Err(failure(status, METHOD_NOT_FOUND, "Method not found"));
        }
    };
    if current {
        result["resultType"] = "complete".into();
        result["_meta"] = json!({"io.modelcontextprotocol/serverInfo": info});
    }
    Ok(result)
}

fn supported() -> Vec<&'static str> {
    [CURRENT].into_iter().chain(EARLIER).collect()
}

fn unsupported(version: &str) -> Failure {
    Failure { data: Some(json!({"supported": supported(), "requested": version})), ..bad_request(UNSUPPORTED_VERSION, "Unsupported protocol version") }
}

/// What the current revision requires of every request: its metadata, and headers that agree with the body.
fn check_current<'a>(params: &Value, stated: Option<&str>, method: &str, header: impl Fn(&str) -> Option<&'a str>) -> Result<(), Failure> {
    let Some(version) = stated else {
        return Err(bad_request(INVALID_PARAMS, "_meta must carry io.modelcontextprotocol/protocolVersion"));
    };
    let agree = |name: &str, value: &str| {
        let given = header(name).map(decoded);
        if given.as_deref() == Some(value.as_bytes()) {
            return Ok(());
        }
        Err(bad_request(HEADER_MISMATCH, format!("Header mismatch: {name} does not match the body value '{value}'")))
    };
    agree("MCP-Protocol-Version", version)?;
    if version != CURRENT {
        return Err(unsupported(version));
    }
    if !params["_meta"]["io.modelcontextprotocol/clientCapabilities"].is_object() {
        return Err(bad_request(INVALID_PARAMS, "_meta must carry io.modelcontextprotocol/clientCapabilities"));
    }
    agree("Mcp-Method", method)?;
    if method == "tools/call" {
        agree("Mcp-Name", params["name"].as_str().unwrap_or_default())?;
    }
    Ok(())
}

/// A header value, out of its `=?base64?...?=` wrapping if it has one.
fn decoded(value: &str) -> Vec<u8> {
    value.strip_prefix("=?base64?").and_then(|v| v.strip_suffix("?=")).and_then(|v| BASE64_STANDARD.decode(v).ok()).unwrap_or_else(|| value.into())
}

/// What another program may call. Nobody is asked here, so what asks in a chat is left out, but for sending to the
/// sites in scope: that is what the user starts the server for.
fn offered() -> Result<impl Iterator<Item = Tool>, Failure> {
    // What the user has changed in another window of the suite holds here too.
    config::reload().map_err(|e| failure(StatusCode::OK, INTERNAL_ERROR, e.to_string()))?;
    Ok(tools::builtin().into_iter().filter(|t| match t.mode() {
        Mode::Allow => true,
        Mode::Ask => t.effect == Effect::Sends,
        Mode::Off => false,
    }))
}

fn listed() -> Result<Vec<Value>, Failure> {
    let listed = offered()?.map(|t| {
        json!({
            "name": t.name,
            "description": t.description,
            "inputSchema": t.schema,
            "annotations": {"readOnlyHint": t.effect == Effect::Reads, "openWorldHint": t.effect == Effect::Sends},
        })
    });
    Ok(listed.collect())
}

fn called(ctx: &Arc<SuiteContext>, params: &Value) -> Result<Value, Failure> {
    let name = params["name"].as_str().unwrap_or_default();
    let Some(tool) = offered()?.find(|t| t.name == name) else {
        return Err(failure(StatusCode::OK, INVALID_PARAMS, format!("Unknown tool: {name}")));
    };
    let none = json!({});
    let outcome = (tool.run)(&Run { ctx, caller: "mcp", stopped: &|| false, chat: None }, params.get("arguments").unwrap_or(&none));
    let is_error = outcome.is_err();
    let text = outcome.unwrap_or_else(|e| e);
    Ok(json!({"content": [{"type": "text", "text": text}], "isError": is_error}))
}
