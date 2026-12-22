//! What has been recorded, and single requests.

use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;
use std::sync::Arc;

use serde::Deserialize;
use serde_json::json;

use super::{Effect, How, NO_SCOPE, Run, Tool, check_request, check_scope, intruder, object, parse, repeater, rule_text, target};
use crate::core::{Bytes, HttpClient, HttpClientOptions, HttpMessage, HttpService, LogEntry, SuiteContext, java_regex};
use crate::intruder::MARK;
use crate::proxy::history_context_menu::HIGHLIGHTS;
use crate::proxy::proxy_server::fix_content_length;
use crate::target::LinkFinder;
use crate::ui::{PrettyPrint, SearchOptions, SearchWindow};

const PAGE: usize = 20_000;
const MAX_ROWS: usize = 200;
const MAX_PATHS: usize = 500;

pub(super) fn tools() -> Vec<Tool> {
    let url = json!({"type": "string", "description": "Scheme, host and port to connect to, such as https://example.com:8443"});
    let request = json!({"type": "string", "description": "The raw HTTP/1.1 request: request line, headers (Host included), a blank line, then any body. Content-Length is corrected for you, unless there is a Transfer-Encoding."});
    let colours: Vec<&str> = HIGHLIGHTS.iter().map(|(_, name)| *name).collect();
    vec![
        Tool::new(
            "site_map",
            Effect::Reads,
            "List what has been seen of the sites in scope. Without a host: the scope rules and every host with its request count. With a host: its distinct methods and paths. Call this first.",
            object(json!({"host": {"type": "string", "description": "A host name to list the paths of"}}), &[]),
            |run, args| site_map(run, &parse(args)?),
        ),
        Tool::new(
            "list_history",
            Effect::Reads,
            "List recorded requests in scope, newest first, one per line: number, tool, method, URL, status, type, response length, notes. Use the number with get_message, send_to and annotate. Page back with before.",
            object(
                json!({
                    "host": {"type": "string"},
                    "method": {"type": "string"},
                    "status": {"type": "integer", "description": "An exact status code"},
                    "tool": {"type": "string", "description": "The tool that sent it, such as proxy, repeater, intruder or agent"},
                    "has_parameters": {"type": "boolean"},
                    "contains": {"type": "string", "description": "Text that must appear in the request or the response, ignoring case"},
                    "exclude": {"type": "string", "description": "Text that must not appear, ignoring case"},
                    "regex": {"type": "boolean", "description": "Take contains and exclude as regular expressions"},
                    "where": {
                        "type": "array",
                        "items": {"type": "string", "enum": ["request_headers", "request_body", "response_headers", "response_body"]},
                        "description": "Where to look for contains and exclude (default everywhere)",
                    },
                    "before": {"type": "integer", "description": "Only entries numbered below this"},
                    "limit": {"type": "integer", "description": "At most this many rows (default 50, maximum 200)"},
                }),
                &[],
            ),
            |run, args| list_history(run, &parse(args)?),
        ),
        Tool::new(
            "get_message",
            Effect::Reads,
            "Read one recorded request or response in full, headers and decompressed body. The original parts are what the browser or the server sent, where the proxy's rules or the user changed it. Long messages come in pages: pass the offset the previous page ended at.",
            object(
                json!({
                    "number": {"type": "integer", "description": "The number list_history or send_request gave"},
                    "part": {"type": "string", "enum": ["request", "response", "original_request", "original_response"]},
                    "pretty": {"type": "boolean", "description": "Lay out a JSON, HTML, XML, CSS or JavaScript body over indented lines"},
                    "offset": {"type": "integer", "description": "Byte to start at (default 0)"},
                }),
                &["number", "part"],
            ),
            |run, args| get_message(run, &parse(args)?),
        ),
        Tool::new(
            "find_links",
            Effect::Reads,
            "List where the href, src and action attributes of a recorded HTML response point, each marked as seen, not seen yet or out of scope. Links that only scripts build are not found.",
            object(json!({"number": {"type": "integer"}}), &["number"]),
            |run, args| find_links(run, &parse(args)?),
        ),
        Tool::new(
            "send_request",
            Effect::Sends,
            "Send a request to a host in scope over HTTP/1.1, as it is written, and read the response. Redirects are not followed. The exchange is recorded in the site map and history. Use it to check a hypothesis with a specific request.",
            object(json!({"url": url, "request": request}), &["url", "request"]),
            |run, args| send_request(run, &parse(args)?),
        )
        .checked(|run, args| sendable(run.ctx, &parse(args)?).map(|_| None)),
        Tool::new(
            "send_to",
            Effect::Changes,
            "Open a request in a new tab of Repeater or Intruder: either a recorded one, by number, or a new one, by url and request. For Intruder, attack sets the attack up too: put § before and after each part of the request that payloads replace, or leave the marks out and every parameter is marked. Sends no traffic: the user starts the attack.",
            object(
                json!({
                    "tool": {"type": "string", "enum": ["repeater", "intruder"]},
                    "number": {"type": "integer"},
                    "url": url,
                    "request": request,
                    "caption": {"type": "string", "description": "A short name for the tab"},
                    "attack": intruder::setup_schema(),
                }),
                &["tool"],
            ),
            |run, args| send_to(run, &parse(args)?),
        )
        .freely(),
        Tool::new(
            "annotate",
            Effect::Changes,
            "Add a note to a recorded request, or highlight it, so the user can find it in the history. Use it to mark evidence of a finding.",
            object(json!({"number": {"type": "integer"}, "notes": {"type": "string", "description": "Text to add below the notes it has"}, "highlight": {"type": "string", "enum": colours}}), &["number"]),
            |run, args| annotate(run, &parse(args)?),
        )
        .freely(),
    ]
}

pub(super) fn in_scope(run: &Run) -> Result<impl DoubleEndedIterator<Item = Arc<LogEntry>>, String> {
    if run.ctx.scope().is_empty() {
        return Err(NO_SCOPE.into());
    }
    Ok(run.ctx.store().all().into_iter().filter(|e| run.ctx.scope().is_entry_in_scope(e) && run.sees(e.service())))
}

pub(super) fn entry(run: &Run, number: i32) -> Result<Arc<LogEntry>, String> {
    in_scope(run)?.find(|e| e.number() == number).ok_or_else(|| format!("No request numbered {number} is in scope."))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SiteMap {
    host: Option<String>,
}

fn site_map(run: &Run, a: &SiteMap) -> Result<String, String> {
    let (ctx, entries) = (run.ctx, in_scope(run)?);
    let mut out = String::new();
    let Some(host) = &a.host else {
        for (verb, rules) in [("include", ctx.scope().include()), ("exclude", ctx.scope().exclude())] {
            // They name other hosts.
            for r in rules.iter().filter(|r| r.enabled && run.targets().is_none()) {
                let _ = writeln!(out, "{verb} {}", rule_text(r));
            }
        }
        let mut hosts = BTreeMap::<String, usize>::new();
        for e in entries {
            *hosts.entry(e.service().url()).or_default() += 1;
        }
        for (url, n) in hosts {
            let _ = writeln!(out, "{url} ({n} requests)");
        }
        return Ok(out);
    };
    let mut paths = BTreeMap::new();
    for e in entries.filter(|e| e.service().host().eq_ignore_ascii_case(host)) {
        paths.insert((format!("{}{}", e.service().url(), e.request_path()), e.method()), (e.status(), e.has_parameters()));
    }
    for ((url, method), (status, parameters)) in paths.iter().take(MAX_PATHS) {
        let _ = writeln!(out, "{method} {url} {status}{}", if *parameters { " has parameters" } else { "" });
    }
    if paths.len() > MAX_PATHS {
        let _ = writeln!(out, "[{} more paths; use list_history to filter]", paths.len() - MAX_PATHS);
    }
    Ok(if out.is_empty() { format!("Nothing recorded for {host}.") } else { out })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListHistory {
    host: Option<String>,
    method: Option<String>,
    status: Option<i32>,
    tool: Option<String>,
    has_parameters: Option<bool>,
    contains: Option<String>,
    exclude: Option<String>,
    #[serde(default)]
    regex: bool,
    r#where: Option<Vec<Place>>,
    before: Option<i32>,
    limit: Option<usize>,
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Place {
    RequestHeaders,
    RequestBody,
    ResponseHeaders,
    ResponseBody,
}

fn list_history(run: &Run, a: &ListHistory) -> Result<String, String> {
    let looks_in = |place| a.r#where.as_ref().is_none_or(|places| places.contains(&place));
    let options = SearchOptions {
        regex: a.regex,
        request_headers: looks_in(Place::RequestHeaders),
        request_body: looks_in(Place::RequestBody),
        response_headers: looks_in(Place::ResponseHeaders),
        response_body: looks_in(Place::ResponseBody),
        ..Default::default()
    };
    // Messages are searched as the bytes they are, one character each.
    let term = |text: &Option<String>| {
        let Some(text) = text.as_ref().map(|t| Bytes::str(t.as_bytes())) else { return Ok(None) };
        let pattern = if a.regex { Some(java_regex(&text, true, false).ok_or_else(|| format!("{text} is not a valid regular expression."))?) } else { None };
        Ok::<_, String>(Some((text, pattern)))
    };
    let (contains, exclude) = (term(&a.contains)?, term(&a.exclude)?);
    let holds = |e: &LogEntry, (text, pattern): &(String, _)| SearchWindow::matches(e, text, Option::as_ref(pattern), &options);
    let mut found = in_scope(run)?.rev().take_while(|_| !(run.stopped)()).filter(|e| {
        a.before.is_none_or(|n| e.number() < n)
            && a.host.as_ref().is_none_or(|h| e.service().host().eq_ignore_ascii_case(h))
            && a.method.as_ref().is_none_or(|m| e.method().eq_ignore_ascii_case(m))
            && a.status.is_none_or(|s| e.status() == s)
            && a.tool.as_ref().is_none_or(|t| e.tool().eq_ignore_ascii_case(t))
            && a.has_parameters.is_none_or(|p| e.has_parameters() == p)
            && contains.as_ref().is_none_or(|t| holds(e, t))
            && exclude.as_ref().is_none_or(|t| !holds(e, t))
    });
    let mut out = String::new();
    for e in found.by_ref().take(a.limit.unwrap_or(50).min(MAX_ROWS)) {
        let _ = write!(out, "#{} {} {} {} {} {} {} bytes", e.number(), e.tool(), e.method(), e.url(), e.status(), e.mime_type(), e.response_len());
        if !e.notes().is_empty() {
            let _ = write!(out, " notes: {}", e.notes());
        }
        out.push('\n');
    }
    if found.next().is_some() {
        out.push_str("[more: pass the last number as before]\n");
    }
    Ok(if out.is_empty() { "No recorded request matches.".into() } else { out })
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Part {
    Request,
    Response,
    OriginalRequest,
    OriginalResponse,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GetMessage {
    number: i32,
    part: Part,
    #[serde(default)]
    pretty: bool,
    #[serde(default)]
    offset: usize,
}

fn get_message(run: &Run, a: &GetMessage) -> Result<String, String> {
    let e = entry(run, a.number)?;
    let (message, missing) = match a.part {
        Part::Request => (e.request(), "That message was not recorded."),
        Part::Response => (e.response(), "That message was not recorded."),
        Part::OriginalRequest => (e.original_request(), "The request was not changed on its way: read the part request."),
        Part::OriginalResponse => (e.original_response(), "The response was not changed on its way: read the part response."),
    };
    let message = message.ok_or(missing)?.copy();
    run.visited(&e, How::Read, 1, vec![e.number()]);
    if !a.pretty {
        return Ok(page(message, a.offset, "get_message"));
    }
    let message = unpacked(message);
    let text = PrettyPrint::message(&String::from_utf8_lossy(message.raw()), &message.content_type());
    Ok(page_of(text.as_bytes(), a.offset, "get_message"))
}

fn unpacked(mut message: HttpMessage) -> HttpMessage {
    if !message.is_request() {
        HttpClient::unpack(&mut message);
    }
    message
}

/// One page of a message as text, saying where the next one starts for the tool that gives it.
pub(super) fn page(message: HttpMessage, offset: usize, tool: &str) -> String {
    page_of(unpacked(message).raw(), offset, tool)
}

pub(super) fn page_of(raw: &[u8], offset: usize, tool: &str) -> String {
    let start = offset.min(raw.len());
    let end = raw.len().min(start + PAGE);
    let mut text = String::from_utf8_lossy(&raw[start..end]).into_owned();
    if end < raw.len() {
        let _ = write!(text, "\n[bytes {start} to {end} of {}; continue with {tool}, offset {end}]", raw.len());
    }
    text
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FindLinks {
    number: i32,
}

fn find_links(run: &Run, a: &FindLinks) -> Result<String, String> {
    let (ctx, e) = (run.ctx, entry(run, a.number)?);
    let response = unpacked(e.response().ok_or("That response was not recorded.")?.copy());
    run.visited(&e, How::Read, 1, vec![e.number()]);
    let seen: HashSet<_> = in_scope(run)?.map(|e| (e.service().clone(), e.request_path())).collect();
    let mut out = String::new();
    for link in LinkFinder::links(Some(&e.url()), Some(&response.body_text())) {
        let Some(to) = target(&link) else { continue };
        let mark = match &to {
            (service, path) if !ctx.scope().is_in_scope(service, path.as_str()) => "out of scope",
            _ if seen.contains(&to) => "seen",
            _ => "not seen",
        };
        let _ = writeln!(out, "{link} ({mark})");
    }
    Ok(if out.is_empty() { "The response has no links.".into() } else { out })
}

/// A message as a model writes one: bare line feeds, perhaps no blank line, a guessed Content-Length.
pub(super) fn typed(text: &[u8]) -> HttpMessage {
    let mut raw = HttpClient::normalise_line_endings(text.trim_ascii_start());
    if Bytes::index_of(&raw, b"\r\n\r\n").is_none() {
        raw.extend_from_slice(if raw.ends_with(b"\r\n") { b"\r\n" } else { b"\r\n\r\n" });
    }
    let mut message = HttpMessage::new(raw);
    fix_content_length(&mut message);
    message
}

pub(super) fn service(url: &str) -> Result<HttpService, String> {
    HttpService::parse(url).ok_or_else(|| format!("{url} is not a URL such as https://example.com"))
}

pub(in crate::agent) fn written(url: &str, request: &[u8]) -> Result<(HttpService, HttpMessage), String> {
    let service = service(url)?;
    let request = typed(request);
    if !request.is_request() {
        return Err("request must start with a request line, such as GET / HTTP/1.1".into());
    }
    Ok((service, request))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SendRequest {
    url: String,
    request: String,
}

fn sendable(ctx: &SuiteContext, a: &SendRequest) -> Result<(HttpService, HttpMessage), String> {
    let (service, request) = written(&a.url, a.request.as_bytes())?;
    check_request(ctx, &service, &request)?;
    Ok((service, request))
}

fn send_request(run: &Run, a: &SendRequest) -> Result<String, String> {
    let ctx = run.ctx;
    let (service, request) = sendable(ctx, a)?;
    let r = HttpClient::new().send(&service, &request, &HttpClientOptions::default());
    let Some(response) = r.response.filter(|_| r.error.is_empty()) else {
        run.visited(&LogEntry::link(service, request), How::Sent, 1, Vec::new());
        return Err(format!("The request failed: {}", r.error));
    };
    let e = Arc::new(LogEntry::new(run.caller, service, request));
    e.set_response(response.copy());
    e.set_remote_ip(r.remote_ip.as_str());
    e.set_duration_millis(r.millis);
    ctx.store().add(&e);
    ctx.site_map_changed(&e);
    run.visited(&e, How::Sent, 1, vec![e.number()]);
    Ok(format!("Recorded as #{} in {} ms.\n\n{}", e.number(), r.millis, page(response, 0, "get_message")))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SendTo {
    tool: String,
    number: Option<i32>,
    url: Option<String>,
    request: Option<String>,
    caption: Option<String>,
    attack: Option<intruder::Setup>,
}

fn send_to(run: &Run, a: &SendTo) -> Result<String, String> {
    let ctx = run.ctx;
    if !["repeater", "intruder"].contains(&a.tool.as_str()) || !ctx.sink_names().contains(&a.tool) {
        return Err(format!("Nothing can be sent to {}.", a.tool));
    }
    let (service, request, response) = match (a.number, &a.url, &a.request) {
        (Some(n), None, None) => {
            let e = entry(run, n)?;
            (e.service().clone(), e.request().ok_or("That request was not recorded.")?, e.response())
        }
        (None, Some(_), Some(request)) if a.attack.is_none() && request.contains(MARK) => {
            return Err("§ marks a part that an attack replaces, so it goes with attack. Encode the character if the request is to hold it.".into());
        }
        (None, Some(url), Some(request)) => {
            let request = if a.attack.is_some() { Bytes::bytes(&intruder::marked(request)?) } else { request.as_bytes().to_vec() };
            let (service, request) = written(url, &request)?;
            // Repeater asks a tab's host for HTTP/2 at once.
            check_scope(ctx, &service, &if a.attack.is_some() { intruder::base(&Bytes::str(request.raw())).path() } else { request.path() })?;
            (service, Arc::new(request), None)
        }
        _ => return Err("Give either number, or url and request.".into()),
    };
    if let Some(setup) = &a.attack {
        return if a.tool == "intruder" { setup.open(ctx, &service, &request, a.number.is_some(), a.caption.as_deref()) } else { Err("Only Intruder takes an attack.".into()) };
    }
    ctx.send_to(&a.tool, Some(&service), Some(&request), response.as_deref(), a.caption.as_deref());
    let tab = repeater::newest_tab(ctx).filter(|_| a.tool == "repeater");
    Ok(tab.map_or_else(|| format!("Opened in {}.", a.tool), |id| format!("Opened in repeater as tab {id}.")))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Annotate {
    number: i32,
    notes: Option<String>,
    highlight: Option<String>,
}

fn annotate(run: &Run, a: &Annotate) -> Result<String, String> {
    let (ctx, e) = (run.ctx, entry(run, a.number)?);
    let mut done = format!("Annotated #{}.", a.number);
    if let Some(colour) = &a.highlight {
        if !HIGHLIGHTS.iter().any(|(_, name)| name == colour) {
            return Err(format!("{colour} is not a highlight colour."));
        }
        let was = e.highlight();
        if !was.is_empty() && was != *colour {
            let _ = write!(done, " It was {was}.");
        }
        e.set_highlight(if colour == "none" { "" } else { colour });
    }
    if let Some(notes) = a.notes.as_ref().filter(|n| !n.is_empty()) {
        let old = e.notes();
        e.set_notes(if old.is_empty() { notes.clone() } else { format!("{old}\n{notes}") }.as_str());
    }
    ctx.store().updated(&e);
    Ok(done)
}
