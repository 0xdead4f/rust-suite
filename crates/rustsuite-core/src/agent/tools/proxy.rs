//! The intercepting proxy: its listeners, what it holds, its rules, and the browser that goes through it.

use std::fmt::Write as _;
use std::sync::Arc;

use parking_lot::RwLock;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::suite::settings_text;
use super::traffic::{page_of, typed};
use super::{Effect, Tool, check_request, check_scope, object, parse, proxy, target, web_sockets};
use crate::core::{HttpMessage, HttpService, JavaPattern, SuiteContext};
use crate::proxy::{
    BrowserFlags, EmbeddedBrowser, InterceptAction, InterceptPending, MatchReplaceRule, ProxyListener, ProxyListenerBind, ProxyRule, ProxyServer, ProxyTool, TlsPassThrough,
    WebSocketConnection,
};
use crate::ui::MessageActions;

const NO_RULE: &str = "Give the number of a rule that get_proxy lists.";

pub(super) fn tools() -> Vec<Tool> {
    let kinds: Vec<&str> = MatchReplaceRule::TYPES.into_iter().chain(MatchReplaceRule::WS_TYPES).collect();
    let tables = ["match_replace", "websocket_match_replace", "intercept_requests", "intercept_responses"];
    vec![
        Tool::new(
            "get_proxy",
            Effect::Reads,
            "Read how the proxy is set up: its listeners, whether interception is on and what it holds, the interception and the match and replace rules with their numbers, its options, and the hosts whose TLS it passes through. With held: read the message held instead, in full.",
            object(json!({"held": {"type": "boolean"}, "offset": {"type": "integer", "description": "Byte to start a long held message at (default 0)"}}), &[]),
            |run, args| get_proxy(run.ctx, &parse(args)?),
        ),
        Tool::new(
            "intercept",
            Effect::Changes,
            "Switch interception on or off, or let the message it holds go: forward it, with message to change it first, or drop it. Name the message by the number get_proxy gave; if another is held by now, nothing happens. Switching off forwards every message held, the one the user is looking at too, and what the user typed into the one held is lost when you act on it.",
            object(
                json!({
                    "action": {"type": "string", "enum": ["on", "off", "forward", "drop"]},
                    "held": {"type": "integer", "description": "To forward or drop: the number of the message held"},
                    "message": {"type": "string", "description": "To forward: the whole message to send on in its place. Content-Length is corrected for you."},
                }),
                &["action"],
            ),
            |run, args| intercept(run.ctx, &parse(args)?),
        )
        .checked(|run, args| match parse(args)? {
            InterceptArgs { action: Intercept::Forward | Intercept::Drop, held: Some(id), .. } => {
                let p = held(run.ctx, &*proxy(run.ctx)?, id)?;
                Ok(Some(format!("{}\n\n{}", held_text(&p), String::from_utf8_lossy(p.message.raw()))))
            }
            _ => Ok(None),
        }),
        Tool::new(
            "edit_proxy_rule",
            Effect::Changes,
            "Add, change or remove one rule of a proxy table; get_proxy lists them with their numbers and fields. Match and replace rules rewrite the traffic of the browser, and one can be on only while its table is limited to sites in scope. Interception rules decide which messages are held: each joins those above it with and or or.",
            object(
                json!({
                    "table": {"type": "string", "enum": tables},
                    "action": {"type": "string", "enum": ["add", "change", "remove"]},
                    "number": {"type": "integer", "description": "To change or remove: the number of the rule"},
                    "rule": {
                        "type": "object",
                        "description": "To add or change: the fields to set. The others keep their values.",
                        "properties": {
                            "enabled": {"type": "boolean", "description": "Whether the rule is on (a new one is)"},
                            "type": {"type": "string", "enum": kinds, "description": "Match and replace: what the rule applies to. The last three are for WebSocket messages."},
                            "match": {"type": "string", "description": "Match and replace: what to replace, a regular expression unless literal. Empty adds a header."},
                            "replace": {"type": "string", "description": "Match and replace: the text in its place, taken as it is. Empty removes a header."},
                            "literal": {"type": "boolean"},
                            "name": {"type": "string"},
                            "comment": {"type": "string"},
                            "boolean_op": {"type": "string", "enum": ["and", "or"]},
                            "match_item": {"type": "string", "enum": ProxyRule::RESPONSE_ITEMS, "description": "Interception: what to look at. The last three are for responses."},
                            "relationship": {"type": "string", "description": "Interception: such as matches, does not match or is in target scope"},
                            "condition": {"type": "string", "description": "Interception: a regular expression, or a range of addresses"},
                        },
                        "additionalProperties": false,
                    },
                    "in_scope_only": {"type": "boolean", "enum": [true], "description": "Limit every rule of this match and replace table to sites in scope"},
                }),
                &["table", "action"],
            ),
            |run, args| edit_proxy_rule(run.ctx, &parse(args)?),
        )
        .checked(|run, args| rule_meant(&*proxy(run.ctx)?, &parse(args)?)),
        Tool::new(
            "set_listener",
            Effect::Changes,
            "Start or stop the proxy listener on a port. If there is none, starting adds one that only this computer can reach. Stopping ends the connections through it, the user's browser included.",
            object(json!({"port": {"type": "integer"}, "on": {"type": "boolean"}}), &["port", "on"]),
            |run, args| set_listener(run.ctx, &parse(args)?),
        ),
        Tool::new(
            OPEN_BROWSER,
            Effect::Sends,
            "Over MCP only: open RustSuite's browser window, which goes through the proxy, for the user to work in, at a URL in scope or at its start page.",
            object(json!({"url": {"type": "string"}}), &[]),
            |run, args| open_browser(run.ctx, &parse(args)?),
        ),
    ]
}

pub(super) const OPEN_BROWSER: &str = "open_browser";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GetProxy {
    #[serde(default)]
    held: bool,
    #[serde(default)]
    offset: usize,
}

fn get_proxy(ctx: &SuiteContext, a: &GetProxy) -> Result<String, String> {
    let server = proxy(ctx)?;
    if a.held {
        let p = server.intercept_queue().current().filter(|p| held_in_scope(ctx, p)).ok_or_else(|| interception(ctx, &server))?;
        return Ok(format!("{}\n\n{}", held_text(&p), page_of(p.message.raw(), a.offset, "get_proxy")));
    }
    let mut out = String::from("Listeners:\n");
    for l in server.listeners().iter() {
        let state = if l.running { "running" } else { "stopped" };
        let _ = write!(out, "{} {state}, certificate: {}, TLS: {}", l.interface_label(), l.cert_label(), l.tls_label());
        let to = l.redirect_label();
        let _ = if to.is_empty() { writeln!(out) } else { writeln!(out, ", redirects to {to}") };
    }
    let _ = writeln!(out, "\n{}", interception(ctx, &server));
    table(&mut out, "intercept_requests", &server.request_rules.read());
    table(&mut out, "intercept_responses", &server.response_rules.read());
    let o = server.options.read().clone();
    let reach = |limited| if limited { "sites in scope only" } else { "every site the browser visits" };
    table(&mut out, &format!("match_replace, for {}", reach(o.match_replace_in_scope_only)), &server.match_replace.read());
    table(&mut out, &format!("websocket_match_replace, for {}", reach(o.ws_match_replace_in_scope_only)), &server.ws_match_replace.read());
    let _ = write!(out, "\nOptions:\n{}\nTLS passed through untouched:\n", settings_text(ctx, true));
    let (shown, others): (Vec<_>, Vec<_>) = TlsPassThrough::entries(ctx.settings()).into_iter().partition(|entry| {
        let host = entry.trim_start_matches("*.");
        target(&format!("https://{host}")).is_some_and(|(service, path)| ctx.scope().is_in_scope(&service, path.as_str()))
    });
    out.extend(shown.iter().map(|entry| format!("{entry}\n")));
    let _ = writeln!(out, "{} more that are not in scope", others.len());
    Ok(out)
}

fn table<T: Serialize>(out: &mut String, name: &str, rules: &[T]) {
    let _ = writeln!(out, "\nRules of {name}:");
    for (i, rule) in rules.iter().enumerate() {
        let _ = writeln!(out, "{}", numbered(i + 1, rule));
    }
}

fn numbered(n: usize, rule: &impl Serialize) -> String {
    format!("{n} {}", serde_json::to_string(rule).unwrap_or_default())
}

/// The path of the request held, or of the one the response held is to.
fn held_path(p: &InterceptPending) -> String {
    let request = if p.is_request { Some(&p.message) } else { p.related_request.as_ref() };
    request.map_or_else(|| "/".into(), HttpMessage::path)
}

fn held_in_scope(ctx: &SuiteContext, p: &InterceptPending) -> bool {
    ctx.scope().is_in_scope(&p.service, held_path(p).as_str())
}

fn held_text(p: &InterceptPending) -> String {
    format!("Message {}: the {} {}{}", p.id, if p.is_request { "request to" } else { "response from" }, p.service.url(), held_path(p))
}

/// Whether interception is on and what it holds. Of a message out of scope no more than that it is there.
pub(super) fn interception(ctx: &SuiteContext, server: &ProxyServer) -> String {
    let on = if server.options.read().intercepting_enabled { "on" } else { "off" };
    let queue = server.intercept_queue();
    match queue.current() {
        None => format!("Interception is {on}. It holds no message."),
        Some(p) => {
            let held = if held_in_scope(ctx, &p) { held_text(&p) } else { "A message that is not in scope, which is for the user to decide on".into() };
            format!("Interception is {on}. It holds {} messages, one at a time. {held}.", queue.pending_count() + 1)
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Intercept {
    On,
    Off,
    Forward,
    Drop,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InterceptArgs {
    action: Intercept,
    held: Option<u64>,
    message: Option<String>,
}

fn held(ctx: &SuiteContext, server: &ProxyServer, id: u64) -> Result<Arc<InterceptPending>, String> {
    let current = server.intercept_queue().current();
    current.filter(|p| p.id == id && held_in_scope(ctx, p)).ok_or_else(|| format!("Message {id} is not held any more. {}", interception(ctx, server)))
}

fn intercept(ctx: &SuiteContext, a: &InterceptArgs) -> Result<String, String> {
    let server = proxy(ctx)?;
    let action = match (&a.action, &a.message) {
        (Intercept::Forward, _) => InterceptAction::Forward,
        (_, Some(_)) => return Err("message goes with the action forward only.".into()),
        (Intercept::Drop, _) => InterceptAction::Drop,
        (on, _) => {
            ProxyTool::set_intercepting(&server, matches!(on, Intercept::On));
            return Ok(interception(ctx, &server));
        }
    };
    let id = a.held.ok_or("Give held, the number get_proxy shows for the message held.")?;
    let p = held(ctx, &server, id)?;
    let edited = a.message.as_ref().map(|text| typed(text.as_bytes()));
    if let Some(m) = &edited {
        if m.is_request() != p.is_request {
            return Err(format!("message must be a whole {}.", if p.is_request { "request" } else { "response" }));
        }
        if p.is_request {
            check_request(ctx, &p.service, m)?;
        }
    }
    p.resolve(action, edited.map(|m| m.raw().to_vec()));
    server.intercept_queue().completed(&p);
    Ok(format!("{} {id}. {}", if action == InterceptAction::Drop { "Dropped" } else { "Forwarded" }, interception(ctx, &server)))
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Table {
    MatchReplace,
    WebsocketMatchReplace,
    InterceptRequests,
    InterceptResponses,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Edit {
    Add,
    Change,
    Remove,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EditProxyRule {
    table: Table,
    action: Edit,
    number: Option<usize>,
    #[serde(default)]
    rule: Map<String, Value>,
    in_scope_only: Option<bool>,
}

/// The rule to change or remove, as it is now.
fn rule_meant(server: &ProxyServer, a: &EditProxyRule) -> Result<Option<String>, String> {
    fn at<T: Serialize>(rules: &RwLock<Vec<T>>, n: usize) -> Option<String> {
        rules.read().get(n.checked_sub(1)?).map(|rule| numbered(n, rule))
    }
    let (false, Some(n)) = (matches!(a.action, Edit::Add), a.number) else { return Ok(None) };
    let rule = match a.table {
        Table::InterceptRequests => at(&server.request_rules, n),
        Table::InterceptResponses => at(&server.response_rules, n),
        Table::MatchReplace => at(&server.match_replace, n),
        Table::WebsocketMatchReplace => at(&server.ws_match_replace, n),
    };
    rule.map(Some).ok_or_else(|| NO_RULE.into())
}

fn edit_proxy_rule(ctx: &SuiteContext, a: &EditProxyRule) -> Result<String, String> {
    let server = proxy(ctx)?;
    let done = match a.table {
        Table::InterceptRequests => edit_rules(&server.request_rules, a, ProxyRule::default(), |r| check_interception(r, false))?,
        Table::InterceptResponses => edit_rules(&server.response_rules, a, ProxyRule::default(), |r| check_interception(r, true))?,
        Table::MatchReplace | Table::WebsocketMatchReplace => edit_replacement(ctx, &server, a)?,
    };
    server.settings_edited();
    Ok(done)
}

fn edit_rules<T: Clone + Serialize + DeserializeOwned>(rules: &RwLock<Vec<T>>, a: &EditProxyRule, new: T, check: impl Fn(&mut T) -> Result<(), String>) -> Result<String, String> {
    let edited = |from: &T| {
        let mut fields = serde_json::to_value(from).map_err(|e| e.to_string())?;
        for (name, value) in &a.rule {
            *fields.get_mut(name).ok_or_else(|| format!("A rule of this table has no field {name}."))? = value.clone();
        }
        let mut rule = T::deserialize(fields).map_err(|e| format!("Invalid rule: {e}"))?;
        check(&mut rule).map(|()| rule)
    };
    let mut rules = rules.write();
    let at = a.number.and_then(|n| n.checked_sub(1)).filter(|i| *i < rules.len()).ok_or(NO_RULE);
    Ok(match a.action {
        Edit::Add => {
            rules.push(edited(&new)?);
            format!("Added {}", numbered(rules.len(), &rules[rules.len() - 1]))
        }
        Edit::Change => {
            let i = at?;
            rules[i] = edited(&rules[i])?;
            format!("Now {}", numbered(i + 1, &rules[i]))
        }
        Edit::Remove => {
            let i = at?;
            format!("Removed {}", numbered(i + 1, &rules.remove(i)))
        }
    })
}

fn one_of(what: &str, value: &str, allowed: &[&str]) -> Result<(), String> {
    if allowed.contains(&value) { Ok(()) } else { Err(format!("{what} must be one of: {}", allowed.join(", "))) }
}

fn check_pattern(pattern: &str, flags: u32) -> Result<(), String> {
    JavaPattern::cached(pattern, JavaPattern::CASE_INSENSITIVE | flags).map(drop).ok_or_else(|| format!("{pattern} is not a valid regular expression."))
}

fn check_interception(r: &mut ProxyRule, response: bool) -> Result<(), String> {
    one_of("boolean_op", &r.boolean_op, &["and", "or"])?;
    one_of("match_item", &r.match_item, if response { &ProxyRule::RESPONSE_ITEMS } else { &ProxyRule::REQUEST_ITEMS })?;
    one_of(&format!("relationship of {}", r.match_item), &r.relationship, ProxyRule::relationships_for(&r.match_item, response))?;
    if !ProxyRule::takes_condition(&r.match_item) {
        r.condition.clear();
    }
    if r.match_item == "ip address" { Ok(()) } else { check_pattern(&r.condition, 0) }
}

/// A rule that is on must not reach beyond the scope, so its table has to be limited to it.
fn edit_replacement(ctx: &SuiteContext, server: &ProxyServer, a: &EditProxyRule) -> Result<String, String> {
    let ws = matches!(a.table, Table::WebsocketMatchReplace);
    let was_limited = {
        let o = server.options.read();
        if ws { o.ws_match_replace_in_scope_only } else { o.match_replace_in_scope_only }
    };
    let limit = match a.in_scope_only {
        Some(false) => return Err("Only the user can lift the limit to sites in scope.".into()),
        limit => limit.is_some() && !was_limited,
    };
    let check_open = || {
        if ws && WebSocketConnection::live().iter().any(|c| c.takes_rules() && !web_sockets::in_scope(ctx, c)) {
            return Err("A WebSocket that is not in scope is open, and the limit does not reach it before it closes. Ask the user to close that page.".to_string());
        }
        Ok(())
    };
    if limit {
        check_open()?;
    }
    let (rules, kinds) = if ws { (&*server.ws_match_replace, &MatchReplaceRule::WS_TYPES[..]) } else { (&server.match_replace, &MatchReplaceRule::TYPES[..]) };
    let new = MatchReplaceRule { kind: kinds[0].into(), ..Default::default() };
    let set_limit = |on| {
        let mut o = server.options.write();
        *(if ws { &mut o.ws_match_replace_in_scope_only } else { &mut o.match_replace_in_scope_only }) = on;
    };
    // Before the rule is there: traffic passes meanwhile.
    if limit {
        set_limit(true);
    }
    let done = edit_rules(rules, a, new, |r| {
        one_of("type", &r.kind, kinds)?;
        if r.r#match.trim().is_empty() && (!r.is_header_rule() || r.replace.trim().is_empty()) {
            return Err("match must not be empty, except to add the header in replace.".into());
        }
        if !r.literal {
            check_pattern(&r.r#match, if r.is_header_rule() { JavaPattern::MULTILINE } else { 0 })?;
        }
        if r.enabled && !was_limited && !limit {
            return Err("This rule would rewrite the traffic of every site the browser visits. Pass in_scope_only to limit this table to sites in scope, or enabled false to leave the rule off.".into());
        }
        if r.enabled { check_open() } else { Ok(()) }
    })
    .inspect_err(|_| set_limit(was_limited))?;
    Ok(format!("{done}\nThe rules of this table apply to {}.", if was_limited || limit { "sites in scope only" } else { "every site the browser visits, in scope or not" }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SetListener {
    port: u16,
    on: bool,
}

fn set_listener(ctx: &SuiteContext, a: &SetListener) -> Result<String, String> {
    let server = proxy(ctx)?;
    let port = i32::from(a.port);
    let found = server.listeners().iter().find(|l| l.port == port).cloned();
    let mut listener = match found {
        Some(l) if a.on && l.bind != ProxyListenerBind::Loopback => {
            return Err(format!("Other computers can reach the listener on {}, so only the user can start it.", l.interface_label()));
        }
        Some(l) if a.on && !l.redirect_label().is_empty() => {
            return Err(format!("The listener on {} sends everything to {}, so only the user can start it.", l.interface_label(), l.redirect_label()));
        }
        Some(l) => l,
        None if a.on && port > 0 => {
            let l = ProxyListener { running: false, ..ProxyListener::new(port) };
            server.listeners().push(l.clone());
            l
        }
        None => return Err(format!("There is no listener on port {port}.")),
    };
    if !a.on {
        server.stop(&mut listener);
        return Ok(format!("The listener on {} is stopped.", listener.interface_label()));
    }
    if !server.start(&mut listener) {
        return Err(format!("The listener could not start: port {port} may be in use by another program. It stays in the list, stopped."));
    }
    Ok(format!("The proxy listens on {}.", listener.interface_label()))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OpenBrowser {
    url: Option<String>,
}

fn open_browser(ctx: &SuiteContext, a: &OpenBrowser) -> Result<String, String> {
    let url = match &a.url {
        None => "http://rustsuite/".into(),
        Some(url) => {
            // As the browser is going to read it, which is not always how the suite would.
            let read = MessageActions::browsable(url).filter(|u| u.starts_with("https://") || u.starts_with("http://"));
            let (service, path): (HttpService, String) = read.as_deref().and_then(target).ok_or_else(|| format!("{url} is not a URL such as https://example.com/login"))?;
            check_scope(ctx, &service, &path)?;
            read.unwrap_or_default()
        }
    };
    let server = proxy(ctx)?;
    match EmbeddedBrowser::launch(&server, Some(&url), ctx.settings().get_bool(BrowserFlags::RELAX_KEY, true)) {
        None => Ok("The browser is open.".into()),
        Some(e) if e == EmbeddedBrowser::NO_BROWSER => {
            Err("There is no browser yet. Ask the user to press Open browser in Proxy > Intercept, which offers to download one.".into())
        }
        Some(e) => Err(e),
    }
}
