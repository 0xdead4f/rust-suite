//! The request and response actions shared by the right-click menus.

use super::message_editor::capitalise;
use crate::core::{Bytes, HttpMessage, HttpService, LogEntry, SuiteContext};
use crate::crawler;
use crate::issues::Issues;
use std::sync::{Arc, LazyLock};
use url::Url;

pub struct MessageActions;

static LINK: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r#"(?i)(?:href|src|action)(?-u:\s)*=(?-u:\s)*["']([^"'#>\t\n\x0B\x0C\r ]+)"#).expect("static pattern"));

impl MessageActions {
    /// The tool that "Ask AI" hands messages to.
    pub const AGENT: &'static str = "agent";
    pub const ASK_AI: &'static str = "Ask AI";
    /// What "AI scan" hands messages to: the agent as well, under a name of its own.
    pub const SCANNER: &'static str = "ai-scan";
    pub const AI_SCAN: &'static str = "AI scan";
    /// The agent under both names. Its rows come first in a menu.
    pub const AI: [&'static str; 2] = [Self::AGENT, Self::SCANNER];
    /// The tool that "Add to finding" hands messages to.
    pub const FINDINGS: &'static str = Issues::TOOL;
    pub const ADD_TO_FINDING: &'static str = "Add to finding";
    /// The tool that "Crawl from here" hands messages to.
    pub const CRAWLER: &'static str = crawler::TOOL;
    pub const CRAWL: &'static str = "Crawl from here";
    /// The tool that "Active scan" hands messages to: the rule-based active scanner.
    pub const ACTIVE_SCANNER: &'static str = "active-scan";
    pub const ACTIVE_SCAN: &'static str = "Active scan";
    /// Those that take a whole exchange, from where in the history it is, and not a request to send again.
    pub const EXCHANGE: [&'static str; 4] = [Self::AGENT, Self::SCANNER, Self::FINDINGS, Self::ACTIVE_SCANNER];
    /// A model's context holds no more than this many anyway, and each is read whole.
    pub const MAX_ASKED: usize = 50;

    /// The menu item that hands messages to `tool`.
    pub fn send_label(tool: &str) -> String {
        match tool {
            Self::AGENT => Self::ASK_AI.into(),
            Self::SCANNER => Self::AI_SCAN.into(),
            Self::FINDINGS => Self::ADD_TO_FINDING.into(),
            Self::CRAWLER => Self::CRAWL.into(),
            Self::ACTIVE_SCANNER => Self::ACTIVE_SCAN.into(),
            _ => format!("Send to {}", capitalise(tool)),
        }
    }

    pub fn is_ai(tool: &str) -> bool {
        Self::AI.contains(&tool)
    }

    pub fn send_entries(ctx: &SuiteContext, tool: &str, entries: &[Arc<LogEntry>]) {
        Self::send_each(ctx, tool, entries, |e| ctx.send_entry(tool, e));
    }

    /// `send` hands one message to `tool`. When that is the agent, those past [`MAX_ASKED`](Self::MAX_ASKED) are left out,
    /// and the user is told.
    pub fn send_each<T>(ctx: &SuiteContext, tool: &str, messages: &[T], send: impl Fn(&T)) {
        let most = if Self::is_ai(tool) { Self::MAX_ASKED } else { usize::MAX };
        messages.iter().take(most).for_each(send);
        if messages.len() > most {
            ctx.alert(Self::AGENT, &format!("Only the first {} of {} messages were taken", Self::MAX_ASKED, messages.len()));
        }
    }

    pub const NO_LISTENER_TITLE: &'static str = "Open response in browser";
    pub const NO_LISTENER_TEXT: &'static str = "Start a proxy listener, then open the RustSuite browser. A response\n\
        can only be displayed through the proxy, which preserves the original URL and page.";
    pub const SHOW_RESPONSE_TITLE: &'static str = "Show response in browser";
    pub const SHOW_RESPONSE_TEXT: &'static str = "<html>To show this response in your browser, copy the URL below and \
        paste it into a browser that is proxied through RustSuite (the RustSuite browser, opened from the Proxy tab).</html>";
    pub const REQUEST_IN_BROWSER_TITLE: &'static str = "request in browser";

    /// Content-Length is left to curl.
    pub fn curl(service: Option<&HttpService>, request: &HttpMessage) -> String {
        // Everything here came off the network, so each argument is quoted: nothing in it may reach the shell.
        let quoted = |s: &str| shell_word(&Bytes::bytes(s));
        let mut b = format!("curl -i -s -k -X {} ", quoted(&request.method()));
        for line in request.header_lines() {
            let Some(c) = line.find(':') else { continue };
            if Bytes::trim(&line[..c]).eq_ignore_ascii_case("content-length") {
                continue;
            }
            b.push_str(&format!("-H {} ", quoted(&line)));
        }
        let body = request.body();
        if body.contains(&0) {
            // No argument can hold a NUL.
            b.push_str(&format!("--data-binary @<(printf '{}') ", shell_escapes(body)));
        } else if !body.is_empty() {
            b.push_str(&format!("--data-raw {} ", shell_word(body)));
        }
        let url = service.map(HttpService::url).unwrap_or_default();
        b.push_str(&shell_word(&[url.as_bytes(), &Bytes::bytes(&request.request_target())].concat()));
        b
    }

    /// The links a response body points at, resolved against `base`, without javascript:, data:, mailto:
    /// and tel: targets or repeats, one to a line.
    pub fn links_in(response: &HttpMessage, base: &str) -> String {
        let body = response.body_text();
        let mut out: Vec<String> = Vec::new();
        for m in LINK.captures_iter(&body) {
            let raw = Bytes::trim(&m[1]);
            if raw.is_empty() {
                continue;
            }
            let low = raw.to_lowercase();
            if ["javascript:", "data:", "mailto:", "tel:"].iter().any(|p| low.starts_with(p)) {
                continue;
            }
            let link = Self::resolve(base, raw);
            if !out.contains(&link) {
                out.push(link);
            }
        }
        out.join("\n")
    }

    /// `reference` as it is when either does not parse.
    pub fn resolve(base: &str, reference: &str) -> String {
        Url::parse(&Bytes::utf8(base)).and_then(|base| base.join(&Bytes::utf8(reference))).map_or_else(|_| reference.to_string(), String::from)
    }

    /// The address as a browser takes it, or `None` when it is not one.
    pub fn browsable(url: &str) -> Option<String> {
        Url::parse(&Bytes::utf8(url)).ok().map(String::from)
    }

    /// `Ok(None)` with no request or an address that does not parse, `Err(text)` for a request that is
    /// not a GET.
    pub fn request_in_browser(svc: Option<&HttpService>, req: Option<&HttpMessage>) -> Result<Option<String>, String> {
        let Some(req) = req else { return Ok(None) };
        if !"GET".eq_ignore_ascii_case(&req.method()) {
            return Err(format!("Only GET requests can be opened in a browser. This request uses {}.", req.method()));
        }
        let url = format!("{}{}", svc.map(HttpService::url).unwrap_or_default(), req.request_target());
        Ok(Self::browsable(&url))
    }

    /// The address "Open response in browser" stages a response under.
    pub fn response_real_url(svc: Option<&HttpService>, request: Option<&HttpMessage>) -> Option<String> {
        Some(format!("{}{}", svc?.url(), request?.request_target()))
    }

    /// Records a copy.
    pub fn add_to_site_map(ctx: Option<&SuiteContext>, svc: Option<&HttpService>, req: Option<&HttpMessage>, resp: Option<&HttpMessage>) {
        let (Some(ctx), Some(svc), Some(req)) = (ctx, svc, req) else { return };
        let e = Arc::new(LogEntry::new("proxy", svc.clone(), req.copy()));
        if let Some(resp) = resp {
            e.set_response(resp.copy());
        }
        ctx.store().add(&e);
        ctx.site_map_changed(&e);
    }
}

/// One argument for bash: as text, unless the bytes are not UTF-8 or hold a control char, which a terminal
/// may act on when the command is pasted.
fn shell_word(b: &[u8]) -> String {
    match std::str::from_utf8(b) {
        Ok(s) if s.chars().all(|c| c == '\n' || !c.is_control()) => format!("'{}'", s.replace('\'', "'\\''")),
        _ => format!("$'{}'", shell_escapes(b)),
    }
}

/// For `$'..'` and for a `printf` format.
fn shell_escapes(b: &[u8]) -> String {
    b.iter().map(|&c| if matches!(c, b' '..=b'~') && !b"'\\%".contains(&c) { char::from(c).to_string() } else { format!("\\x{c:02x}") }).collect()
}
