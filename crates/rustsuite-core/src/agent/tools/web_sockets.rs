//! Recorded WebSocket messages, and text sent on a connection that is open.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::Arc;

use serde::Deserialize;
use serde_json::json;

use super::traffic::page_of;
use super::{Effect, NO_SCOPE, Tool, object, parse, target};
use crate::core::{SuiteContext, WebSocketMessage, WsDirection};
use crate::proxy::WebSocketConnection;

const MAX_ROWS: usize = 200;

pub(super) fn tools() -> Vec<Tool> {
    vec![
        Tool::new(
            "list_websocket_messages",
            Effect::Reads,
            "List recorded WebSocket messages of hosts in scope, newest first, one per line: number, connection, host, direction, kind, length and how it starts. With a number: that one in full, as hex if it is not text. Page back with before.",
            object(
                json!({
                    "number": {"type": "integer", "description": "Read this message in full"},
                    "offset": {"type": "integer", "description": "Byte to start a long message at (default 0)"},
                    "connection": {"type": "integer"},
                    "contains": {"type": "string", "description": "Text that must appear in the message, ignoring case"},
                    "before": {"type": "integer", "description": "Only messages numbered below this"},
                    "limit": {"type": "integer", "description": "At most this many rows (default 50, maximum 200)"},
                }),
                &[],
            ),
            |run, args| list_messages(run.ctx, &parse(args)?),
        ),
        Tool::new(
            "send_websocket_message",
            Effect::Sends,
            "Send a text message to the server on an open WebSocket in scope; suite_status lists them. What the server answers is recorded and also reaches the page that opened the connection: read it with list_websocket_messages.",
            object(json!({"connection": {"type": "integer"}, "text": {"type": "string"}}), &["connection", "text"]),
            |run, args| send(run.ctx, &parse(args)?),
        ),
    ]
}

/// The open connections in scope.
pub(super) fn open(ctx: &SuiteContext) -> impl Iterator<Item = Arc<WebSocketConnection>> {
    WebSocketConnection::live().into_iter().filter(|c| in_scope(ctx, c))
}

pub(super) fn in_scope(ctx: &SuiteContext, c: &WebSocketConnection) -> bool {
    c.service.as_ref().is_some_and(|s| ctx.scope().is_in_scope(s, c.path.as_str()))
}

/// The messages that may be read. One from an older project names no more than its host, which counts as in scope
/// while every WebSocket known to it is: those that are open, and those whose handshake is in the history.
fn readable(ctx: &SuiteContext) -> Result<impl Fn(&WebSocketMessage) -> bool, String> {
    if ctx.scope().is_empty() {
        return Err(NO_SCOPE.into());
    }
    let mut hosts = HashMap::new();
    let mut count = |host: &str, in_scope: bool| *hosts.entry(host.to_lowercase()).or_insert(true) &= in_scope;
    for e in ctx.store().all().iter().filter(|e| e.status() == 101) {
        count(e.service().host(), ctx.scope().is_entry_in_scope(e));
    }
    for c in WebSocketConnection::live() {
        if let Some(s) = &c.service {
            count(s.host(), in_scope(ctx, &c));
        }
    }
    Ok(move |m: &WebSocketMessage| match m.url.as_deref().and_then(target) {
        Some((service, path)) => ctx.scope().is_in_scope(&service, path.as_str()),
        None => hosts.get(&m.host.to_lowercase()) == Some(&true),
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListMessages {
    number: Option<usize>,
    #[serde(default)]
    offset: usize,
    connection: Option<i32>,
    contains: Option<String>,
    before: Option<usize>,
    limit: Option<usize>,
}

fn list_messages(ctx: &SuiteContext, a: &ListMessages) -> Result<String, String> {
    let readable = readable(ctx)?;
    if let Some(n) = a.number {
        let m = n.checked_sub(1).and_then(|i| ctx.ws_store().get(i)).filter(|m| readable(m)).ok_or_else(|| format!("No message numbered {n} is in scope."))?;
        return Ok(page_of(m.text().as_bytes(), a.offset, "list_websocket_messages"));
    }
    let contains = a.contains.as_ref().map(|t| t.to_lowercase());
    let mut found = (1..).zip(ctx.ws_store().all()).collect::<Vec<_>>().into_iter().rev().filter(|(n, m)| {
        a.before.is_none_or(|before| *n < before)
            && a.connection.is_none_or(|id| m.connection_id == id)
            && readable(m)
            && contains.as_ref().is_none_or(|t| m.text().to_lowercase().contains(t))
    });
    let mut out = String::new();
    for (n, m) in found.by_ref().take(a.limit.unwrap_or(50).min(MAX_ROWS)) {
        let way = if m.direction == WsDirection::C2S { "to" } else { "from" };
        let edited = if m.edited { " edited" } else { "" };
        let _ = writeln!(out, "#{n} connection {} {way} {} {} {} bytes{edited}: {}", m.connection_id, m.host, m.op, m.length(), m.preview());
    }
    if found.next().is_some() {
        out.push_str("[more: pass the last number as before]\n");
    }
    Ok(if out.is_empty() { "No recorded WebSocket message matches.".into() } else { out })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Send {
    connection: i32,
    text: String,
}

fn send(ctx: &SuiteContext, a: &Send) -> Result<String, String> {
    let c = open(ctx).find(|c| c.id == a.connection).ok_or_else(|| format!("No open WebSocket in scope has the number {}.", a.connection))?;
    c.send_text_to_server(&a.text).map_err(|e| format!("The message could not be sent: {e}"))?;
    Ok("Sent.".into())
}
