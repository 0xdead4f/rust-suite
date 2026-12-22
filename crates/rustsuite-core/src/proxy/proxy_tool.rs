//! The proxy's place in the suite: makes and starts the [`ProxyServer`] and applies the options of Settings >
//! Tools > Proxy.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Weak};

use parking_lot::{Mutex, MutexGuard, RwLock};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{HistoryFilter, MatchReplaceRule, ProxyListener, ProxyRule, ProxyServer, WebSocketConnection};
use crate::core::{ProjectOptions, Settings, SuiteContext, ToolModule};

/// A tick box of Settings > Tools > Proxy, kept under [`ProxyTool::OPTION_PREFIX`] + `key`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProxyOption {
    pub key: &'static str,
    pub default: bool,
    pub label: &'static str,
}

const fn opt(key: &'static str, default: bool, label: &'static str) -> ProxyOption {
    ProxyOption { key, default, label }
}

/// What a project keeps of the proxy. What is missing from it stays as it is here.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct ProxyState {
    #[serde(flatten)]
    filter: HistoryFilter,
    listeners: Option<Vec<ProxyListener>>,
    request_rules: Option<Vec<ProxyRule>>,
    response_rules: Option<Vec<ProxyRule>>,
    match_replace: Option<Vec<MatchReplaceRule>>,
    ws_match_replace: Option<Vec<MatchReplaceRule>>,
    match_replace_in_scope_only: Option<bool>,
    ws_match_replace_in_scope_only: Option<bool>,
}

pub struct ProxyTool {
    me: Weak<ProxyTool>,
    ctx: RwLock<Option<Arc<SuiteContext>>>,
    server: RwLock<Option<Arc<ProxyServer>>>,
    last_include_count: AtomicUsize,
    /// Travels with the project.
    history_filter: Mutex<HistoryFilter>,
    /// Asks the out-of-scope question on the UI's thread.
    out_of_scope_prompt: RwLock<Option<Arc<dyn Fn() + Send + Sync>>>,
    /// Has the history view apply a restored filter.
    filter_restored: RwLock<Option<Arc<dyn Fn() + Send + Sync>>>,
    options_bound: AtomicBool,
    /// What the project brought while there is no server to take it, saved again as it came.
    waiting: Mutex<Option<Value>>,
}

impl ProxyTool {
    /// `always`, `never` or `restore`.
    pub const INTERCEPT_STARTUP: &'static str = "proxy.intercept.startup";
    pub const INTERCEPT_LAST: &'static str = "proxy.intercept.last";
    pub const OPTION_PREFIX: &'static str = "proxy.opt.";
    pub const OPTIONS: [ProxyOption; 29] = [
        // Request interception rules
        opt("interceptRequests", true, "Intercept requests based on the following rules:"),
        opt("fixNewlines", false, "Automatically fix missing or superfluous new lines at end of request"),
        opt("clRequests", true, "Automatically update Content-Length header when the request is edited"),
        // Response interception rules
        opt("interceptResponses", false, "Intercept responses based on the following rules:"),
        opt("clResponses", true, "Automatically update Content-Length header when the response is edited"),
        // WebSocket interception rules
        opt("wsClientToServer", true, "Intercept client-to-server messages"),
        opt("wsServerToClient", true, "Intercept server-to-client messages"),
        opt("wsInScopeOnly", false, "Only intercept in-scope messages"),
        // Response modification rules
        opt("highlightUnhidden", false, "Prominently highlight unhidden fields"),
        opt("unhide", false, "Unhide hidden form fields"),
        opt("stripSecurityHeaders", false, "Strip response security headers (CSP, X-Frame-Options) for a proof of concept"),
        opt("enableDisabled", false, "Enable disabled form fields"),
        opt("removeLimits", false, "Remove input field length limits"),
        opt("removeJsValidation", false, "Remove JavaScript form validation"),
        opt("removeAllJs", false, "Remove all JavaScript"),
        opt("removeObjects", false, "Remove <object> tags"),
        opt("httpsToHttp", false, "Convert HTTPS links to HTTP"),
        opt("removeSecure", false, "Remove secure flag from cookies"),
        // Miscellaneous
        opt("http10", false, "Use HTTP/1.0 in requests to server"),
        opt("http10Responses", false, "Use HTTP/1.0 in responses to client"),
        opt("closeResponses", false, "Set response header \"Connection: close\""),
        opt("closeRequests", false, "Set \"Connection: close\" on incoming requests"),
        opt("stripProxyHeaders", true, "Strip Proxy-* headers in incoming requests"),
        opt("removeEncodings", true, "Remove unsupported encodings from Accept-Encoding headers in incoming requests"),
        opt("stripWsExtensions", true, "Strip Sec-WebSocket-Extensions headers in incoming requests"),
        opt("unpackRequests", false, "Unpack gzip / deflate in requests"),
        opt("disableWebInterface", false, "Disable web interface at http://rustsuite"),
        opt("suppressErrors", false, "Suppress RustSuite error messages in browser"),
        opt("dontLog", false, "Don't send items to Proxy history"),
    ];
    pub const OUT_OF_SCOPE_TITLE: &'static str = "Proxy history logging";
    pub const OUT_OF_SCOPE_QUESTION: &'static str = "You have added an item to the target scope. Do you want the Proxy \
                                                     to stop sending out-of-scope items to the history and the other \
                                                     tools?\n\nAnswering \"yes\" avoids accumulating project data for \
                                                     out-of-scope items.";
    pub const OUT_OF_SCOPE_ALWAYS: &'static str = "Always take the same action in future";
    pub const OUT_OF_SCOPE_BUTTONS: [&'static str; 2] = ["Yes", "No"];

    pub fn new() -> Arc<ProxyTool> {
        Arc::new_cyclic(|me| ProxyTool {
            me: me.clone(),
            ctx: RwLock::new(None),
            server: RwLock::new(None),
            last_include_count: AtomicUsize::new(0),
            history_filter: Mutex::new(HistoryFilter::proxy_defaults()),
            out_of_scope_prompt: RwLock::new(None),
            filter_restored: RwLock::new(None),
            options_bound: AtomicBool::new(false),
            waiting: Mutex::new(None),
        })
    }

    /// `None` until it could be made.
    pub fn server(&self) -> Option<Arc<ProxyServer>> {
        self.server.read().clone()
    }

    pub fn always_tabbed(&self) -> bool {
        true
    }

    pub fn intercept_at_startup(s: &Settings) -> bool {
        match s.get(Self::INTERCEPT_STARTUP, "never").as_str() {
            "always" => true,
            "restore" => s.get_bool(Self::INTERCEPT_LAST, false),
            _ => false,
        }
    }

    pub fn ca_dir() -> PathBuf {
        std::env::home_dir().unwrap_or_default().join(".rustsuite").join("ca")
    }

    fn make_server(ctx: &Arc<SuiteContext>) -> Result<Arc<ProxyServer>, String> {
        ProxyServer::new(ctx, &Self::ca_dir()).map_err(|e| {
            let msg = e.to_string();
            ctx.alert("proxy", &format!("failed to initialise proxy: {msg}"));
            msg
        })
    }

    /// Tries once more when [`init`](ToolModule::init) could not make the server; the error is the text the
    /// tabs show.
    pub fn retry_server(&self, ctx: &Arc<SuiteContext>) -> Result<Arc<ProxyServer>, String> {
        if let Some(s) = self.server() {
            return Ok(s);
        }
        match Self::make_server(ctx) {
            Ok(s) => {
                *self.server.write() = Some(s.clone());
                let waiting = self.waiting.lock().take();
                if let Some(state) = waiting {
                    self.restore_state(state);
                }
                Ok(s)
            }
            Err(msg) => Err(format!("The proxy could not start: {msg}. Resolve the problem and restart RustSuite.")),
        }
    }

    /// The UI forwards to its own thread, asks if [`should_ask_out_of_scope`](Self::should_ask_out_of_scope)
    /// still says so, and passes the answer to [`answer_out_of_scope`](Self::answer_out_of_scope).
    pub fn set_out_of_scope_prompt(&self, hook: Option<Arc<dyn Fn() + Send + Sync>>) {
        *self.out_of_scope_prompt.write() = hook;
    }

    /// Offers to stop recording out-of-scope traffic once an item joins the scope. A scope arriving with a
    /// project never asks.
    fn scope_edited(&self) {
        let Some(ctx) = self.ctx.read().clone() else { return };
        let now = ctx.scope().include().len();
        let grew = now > self.last_include_count.swap(now, Ordering::SeqCst);
        // The last include rule gone: there is no scope to restrict logging to.
        if now == 0 && !ProjectOptions::log_out_of_scope(ctx.settings()) {
            ctx.settings().set_bool(ProjectOptions::LOG_OUT_OF_SCOPE, true);
        }
        let logging = self.server().is_some_and(|s| s.options.read().log_out_of_scope);
        if !grew || ctx.restoring() || !logging {
            return;
        }
        match ProjectOptions::out_of_scope_choice(ctx.settings()).as_str() {
            "keep" => {}
            "stop" => ctx.settings().set_bool(ProjectOptions::LOG_OUT_OF_SCOPE, false),
            _ => {
                let prompt = self.out_of_scope_prompt.read().clone();
                if let Some(p) = prompt {
                    p();
                }
            }
        }
    }

    pub fn should_ask_out_of_scope(&self) -> bool {
        self.server().is_some_and(|s| s.options.read().log_out_of_scope)
    }

    /// `stop` is "Yes"; `always` remembers the answer.
    pub fn answer_out_of_scope(&self, stop: bool, always: bool) {
        let Some(ctx) = self.ctx.read().clone() else { return };
        if always {
            ctx.settings().set(ProjectOptions::OUT_OF_SCOPE_CHOICE, if stop { "stop" } else { "keep" });
        }
        if stop {
            ctx.settings().set_bool(ProjectOptions::LOG_OUT_OF_SCOPE, false);
            ctx.alert("proxy", "no longer recording out-of-scope traffic");
        }
    }

    pub fn intercept_label(on: bool) -> &'static str {
        if on { "Intercept on" } else { "Intercept off" }
    }

    /// Off lets every held message go. The state is remembered for "restore" at the next start.
    pub fn set_intercepting(server: &ProxyServer, on: bool) {
        server.options.write().intercepting_enabled = on;
        server.settings().set_bool(Self::INTERCEPT_LAST, on);
        if !on {
            server.intercept_queue().release_all(super::InterceptAction::Forward);
        }
    }

    pub fn strip_security_alert(on: bool) -> &'static str {
        if on { "stripping response security headers for the browser; Proxy history keeps the server's original response" } else { "no longer stripping response security headers" }
    }

    pub fn option_value(s: &Settings, key: &str) -> bool {
        let default = Self::OPTIONS.iter().find(|o| o.key == key).is_some_and(|o| o.default);
        s.get_bool(&format!("{}{key}", Self::OPTION_PREFIX), default)
    }

    pub fn apply_option(server: &ProxyServer, key: &str, on: bool) {
        match key {
            "wsClientToServer" => return WebSocketConnection::set_intercept_client_to_server(on),
            "wsServerToClient" => return WebSocketConnection::set_intercept_server_to_client(on),
            "wsInScopeOnly" => return WebSocketConnection::set_intercept_in_scope_only(on),
            _ => {}
        }
        let mut o = server.options.write();
        let field = match key {
            "interceptRequests" => &mut o.intercept_requests,
            "fixNewlines" => &mut o.fix_request_newlines,
            "clRequests" => &mut o.update_content_length_requests,
            "interceptResponses" => &mut o.intercept_responses,
            "clResponses" => &mut o.update_content_length_responses,
            "highlightUnhidden" => &mut o.highlight_unhidden,
            "unhide" => &mut o.unhide_hidden_fields,
            "stripSecurityHeaders" => &mut o.strip_security_headers,
            "enableDisabled" => &mut o.enable_disabled_fields,
            "removeLimits" => &mut o.remove_length_limits,
            "removeJsValidation" => &mut o.remove_js_validation,
            "removeAllJs" => &mut o.remove_all_java_script,
            "removeObjects" => &mut o.remove_object_tags,
            "httpsToHttp" => &mut o.https_links_to_http,
            "removeSecure" => &mut o.remove_secure_flag,
            "http10" => &mut o.http10,
            "http10Responses" => &mut o.http10_responses,
            "closeResponses" => &mut o.close_responses,
            "closeRequests" => &mut o.close_requests,
            "stripProxyHeaders" => &mut o.strip_proxy_headers,
            "removeEncodings" => &mut o.remove_unsupported_encodings,
            "stripWsExtensions" => &mut o.strip_ws_extensions,
            "unpackRequests" => &mut o.unpack_requests,
            "disableWebInterface" => &mut o.disable_web_interface,
            "suppressErrors" => &mut o.suppress_errors,
            "dontLog" => &mut o.dont_log,
            _ => return,
        };
        *field = on;
    }

    /// Applies every option now and whenever its setting changes. Runs once.
    pub fn bind_options(&self) {
        let (Some(ctx), Some(server)) = (self.ctx.read().clone(), self.server()) else { return };
        if self.options_bound.swap(true, Ordering::SeqCst) {
            return;
        }
        for o in Self::OPTIONS {
            Self::apply_option(&server, o.key, Self::option_value(ctx.settings(), o.key));
        }
        let (weak_server, weak_settings) = (Arc::downgrade(&server), Arc::downgrade(ctx.settings()));
        ctx.settings().add_listener(Arc::new(move |key: &str| {
            let (Some(server), Some(settings)) = (weak_server.upgrade(), weak_settings.upgrade()) else { return };
            if key == "http.unpackGzip" {
                server.options.write().unpack_gzip = settings.get_bool(key, true);
            } else if let Some(name) = key.strip_prefix(ProxyTool::OPTION_PREFIX) {
                ProxyTool::apply_option(&server, name, ProxyTool::option_value(&settings, name));
            }
        }));
    }

    /// A project that is not trusted brings its listeners and replacement rules switched off.
    fn restore_server(server: &ProxyServer, ctx: &SuiteContext, state: ProxyState) {
        let trusted = ctx.project_trusted();
        let mut off = false;
        let mut rules = |saved: Option<Vec<MatchReplaceRule>>, to: &RwLock<Vec<MatchReplaceRule>>| {
            let Some(mut rules) = saved else { return };
            for r in rules.iter_mut().filter(|r| r.enabled && !trusted) {
                r.enabled = false;
                off = true;
            }
            *to.write() = rules;
        };
        rules(state.match_replace, &server.match_replace);
        rules(state.ws_match_replace, &server.ws_match_replace);
        if let Some(r) = state.request_rules {
            *server.request_rules.write() = r;
        }
        if let Some(r) = state.response_rules {
            *server.response_rules.write() = r;
        }
        {
            let mut o = server.options.write();
            o.match_replace_in_scope_only = state.match_replace_in_scope_only.unwrap_or(o.match_replace_in_scope_only);
            o.ws_match_replace_in_scope_only = state.ws_match_replace_in_scope_only.unwrap_or(o.ws_match_replace_in_scope_only);
        }
        if let Some(saved) = state.listeners {
            off |= server.restore_listeners(saved, trusted);
        }
        if off {
            ctx.alert(
                "proxy",
                "This project file is not trusted: its proxy listeners are stopped and on the loopback address, its match and replace rules off \
                 (Settings > Tools > Proxy).",
            );
        }
    }

    pub fn history_filter(&self) -> MutexGuard<'_, HistoryFilter> {
        self.history_filter.lock()
    }

    pub fn set_filter_restored(&self, hook: Option<Arc<dyn Fn() + Send + Sync>>) {
        *self.filter_restored.write() = hook;
    }
}

impl ToolModule for ProxyTool {
    fn name(&self) -> String {
        "proxy".into()
    }

    fn proxy_server(&self) -> Option<Arc<ProxyServer>> {
        self.server()
    }

    fn init(&self, ctx: &Arc<SuiteContext>) {
        *self.ctx.write() = Some(ctx.clone());
        let Ok(server) = Self::make_server(ctx) else { return };
        *self.server.write() = Some(server.clone());
        server.options.write().unpack_gzip = ctx.settings().get_bool("http.unpackGzip", true);
        // With no scope defined, a flag left off by an earlier session would record nothing, so it is cleared.
        if ctx.scope().is_empty() && !ProjectOptions::log_out_of_scope(ctx.settings()) {
            ctx.settings().set_bool(ProjectOptions::LOG_OUT_OF_SCOPE, true);
        }
        server.options.write().log_out_of_scope = ProjectOptions::log_out_of_scope(ctx.settings());
        let (weak_server, weak_settings) = (Arc::downgrade(&server), Arc::downgrade(ctx.settings()));
        ctx.settings().add_listener(Arc::new(move |key: &str| {
            if key == ProjectOptions::LOG_OUT_OF_SCOPE
                && let (Some(server), Some(settings)) = (weak_server.upgrade(), weak_settings.upgrade())
            {
                server.options.write().log_out_of_scope = ProjectOptions::log_out_of_scope(&settings);
            }
        }));
        self.last_include_count.store(ctx.scope().include().len(), Ordering::SeqCst);
        let me = self.me.clone();
        ctx.add_scope_listener(Arc::new(move || {
            if let Some(tool) = me.upgrade() {
                tool.scope_edited();
            }
        }));
        server.start_all();
    }

    fn shutdown(&self) {
        if let Some(s) = self.server() {
            s.browser().close();
            s.stop_all();
        }
    }

    fn save_state(&self) -> Option<Value> {
        let Some(server) = self.server() else {
            let waiting = self.waiting.lock().clone();
            return waiting.or_else(|| serde_json::to_value(&*self.history_filter.lock()).ok());
        };
        let options = server.options.read().clone();
        let state = ProxyState {
            filter: self.history_filter.lock().clone(),
            listeners: Some(server.saved_listeners()),
            request_rules: Some(server.request_rules.read().clone()),
            response_rules: Some(server.response_rules.read().clone()),
            match_replace: Some(server.match_replace.read().clone()),
            ws_match_replace: Some(server.ws_match_replace.read().clone()),
            match_replace_in_scope_only: Some(options.match_replace_in_scope_only),
            ws_match_replace_in_scope_only: Some(options.ws_match_replace_in_scope_only),
        };
        serde_json::to_value(state).ok()
    }

    fn restore_state(&self, value: Value) {
        let Ok(mut state) = serde_json::from_value::<ProxyState>(value.clone()) else { return };
        let ctx = self.ctx.read().clone();
        let mut filter = std::mem::take(&mut state.filter);
        filter.scope = ctx.as_ref().map(|c| c.scope().clone());
        *self.history_filter.lock() = filter;
        match (self.server(), ctx) {
            (Some(server), Some(ctx)) => Self::restore_server(&server, &ctx, state),
            _ => *self.waiting.lock() = Some(value),
        }
        let hook = self.filter_restored.read().clone();
        if let Some(h) = hook {
            h();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proxy::{MatchReplaceRule, ProxyListener, ProxyListenerBind};

    #[test]
    fn each_option_drives_its_switch_and_the_answers_reach_the_settings() {
        let _ = Settings::in_memory();
        let dir = std::env::temp_dir().join(format!("ot-proxy-tool-{}", std::process::id()));
        let ctx = SuiteContext::new();
        let server = ProxyServer::new(&ctx, &dir).expect("proxy server");

        // The options page's defaults are the server's own.
        for o in ProxyTool::OPTIONS {
            ProxyTool::apply_option(&server, o.key, o.default);
        }
        assert_eq!(*server.options.read(), crate::proxy::ProxyOptions::default());
        let ws = (WebSocketConnection::intercept_client_to_server(), WebSocketConnection::intercept_server_to_client(), WebSocketConnection::intercept_in_scope_only());
        for o in ProxyTool::OPTIONS {
            ProxyTool::apply_option(&server, o.key, !o.default);
        }
        let o = server.options.read().clone();
        let flipped = (WebSocketConnection::intercept_client_to_server(), WebSocketConnection::intercept_server_to_client(), WebSocketConnection::intercept_in_scope_only());
        WebSocketConnection::set_intercept_client_to_server(ws.0);
        WebSocketConnection::set_intercept_server_to_client(ws.1);
        WebSocketConnection::set_intercept_in_scope_only(ws.2);
        assert_eq!(flipped, (false, false, true), "the WebSocket rules");
        assert!(
            !o.intercept_requests
                && o.fix_request_newlines
                && !o.update_content_length_requests
                && o.intercept_responses
                && !o.update_content_length_responses
                && o.highlight_unhidden
                && o.unhide_hidden_fields
                && o.strip_security_headers
                && o.enable_disabled_fields
                && o.remove_length_limits
                && o.remove_js_validation
                && o.remove_all_java_script
                && o.remove_object_tags
                && o.https_links_to_http
                && o.remove_secure_flag
                && o.http10
                && o.http10_responses
                && o.close_responses
                && o.close_requests
                && !o.strip_proxy_headers
                && !o.remove_unsupported_encodings
                && !o.strip_ws_extensions
                && o.unpack_requests
                && o.disable_web_interface
                && o.suppress_errors
                && o.dont_log,
            "every option reaches its switch: {o:?}"
        );
        assert!(!o.intercepting_enabled && o.unpack_gzip && o.log_out_of_scope, "and nothing else");
        ctx.settings().set_bool("proxy.opt.dontLog", false);
        assert!(!ProxyTool::option_value(ctx.settings(), "dontLog"));
        ctx.settings().remove("proxy.opt.dontLog");
        assert!(ProxyTool::option_value(ctx.settings(), "stripProxyHeaders"), "an unset option reads its default");

        let tool = ProxyTool::new();
        *tool.ctx.write() = Some(ctx.clone());
        *tool.server.write() = Some(server.clone());
        assert!(tool.should_ask_out_of_scope());
        tool.bind_options();
        ctx.settings().set_bool("http.unpackGzip", false);
        let unpacks = server.options.read().unpack_gzip;
        ctx.settings().remove("http.unpackGzip");
        assert_eq!((unpacks, server.options.read().unpack_gzip), (false, true), "unpacking follows its setting at once");
        tool.answer_out_of_scope(false, false);
        assert!(ProjectOptions::log_out_of_scope(ctx.settings()), "\"No\" keeps recording");
        tool.answer_out_of_scope(true, false);
        let (choice, logging) = (ProjectOptions::out_of_scope_choice(ctx.settings()), ProjectOptions::log_out_of_scope(ctx.settings()));
        ctx.settings().remove(ProjectOptions::LOG_OUT_OF_SCOPE);
        assert_eq!((choice.as_str(), logging), ("ask", false), "\"Yes\" stops recording, and is not remembered");
        assert!(ctx.alerts().iter().any(|a| a.message == "no longer recording out-of-scope traffic"));

        ProxyTool::set_intercepting(&server, true);
        let on = (server.options.read().intercepting_enabled, ctx.settings().get_bool(ProxyTool::INTERCEPT_LAST, false));
        ProxyTool::set_intercepting(&server, false);
        ctx.settings().remove(ProxyTool::INTERCEPT_LAST);
        assert_eq!(on, (true, true), "the toggle drives the server and is remembered");
        assert!(!server.options.read().intercepting_enabled);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn on_ports(dir: &std::path::Path, ports: &[i32]) -> (Arc<SuiteContext>, Arc<ProxyServer>, Arc<ProxyTool>) {
        let ctx = SuiteContext::new();
        let server = ProxyServer::new(&ctx, dir).expect("proxy server");
        *server.listeners() = ports.iter().map(|&p| ProxyListener::new(p)).collect();
        server.start_all();
        let tool = ProxyTool::new();
        *tool.ctx.write() = Some(ctx.clone());
        *tool.server.write() = Some(server.clone());
        (ctx, server, tool)
    }

    fn free_port() -> i32 {
        i32::from(std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port())
    }

    fn up(server: &ProxyServer) -> Vec<(i32, bool)> {
        server.listeners().iter().map(|l| (l.port, l.running)).collect()
    }

    #[test]
    fn listeners_and_rules_travel_with_the_project_but_act_only_for_a_trusted_one() {
        let _ = Settings::in_memory();
        let dir = std::env::temp_dir().join(format!("ot-proxy-state-{}", std::process::id()));
        let (a, b, c) = (free_port(), free_port(), free_port());
        let (ctx, server, tool) = on_ports(&dir, &[a, b]);
        let open = ProxyListener { bind: ProxyListenerBind::All, ..ProxyListener::new(c) };
        server.listeners().push(open.clone());
        server.listeners()[1].redirect_host = "example.com".into();
        server.match_replace.write().push(MatchReplaceRule::new(true, MatchReplaceRule::REQ_BODY, "a", "b", ""));
        server.ws_match_replace.write().push(MatchReplaceRule::new(true, MatchReplaceRule::WS_BOTH, "a", "b", ""));
        server.request_rules.write().pop();
        server.response_rules.write().clear();
        server.options.write().match_replace_in_scope_only = true;
        let saved = tool.save_state().expect("a state");
        server.stop_all();
        let rules = |s: &ProxyServer| (s.match_replace.read().clone(), s.ws_match_replace.read().clone(), s.request_rules.read().clone(), s.response_rules.read().clone());
        let (mut http, mut ws, requests, responses) = rules(&server);

        // The listener of this run goes, except where the project has the same one.
        let (other, kept, tool) = on_ports(&dir, &[a, free_port()]);
        tool.restore_state(saved.clone());
        assert!(!other.project_trusted());
        assert_eq!(up(&kept), [(a, true), (b, false), (c, false)], "only the one already up here is up");
        assert_eq!(kept.listeners()[2], ProxyListener { running: false, bind: ProxyListenerBind::Loopback, ..open }, "never on all addresses");
        http.iter_mut().chain(&mut ws).for_each(|r| r.enabled = false);
        assert_eq!(rules(&kept), (http, ws, requests, responses), "nothing rewrites traffic");
        assert!(other.alerts().iter().any(|x| x.message.contains("not trusted")));
        kept.stop_all();

        let mut loopback = saved;
        loopback["listeners"].as_array_mut().unwrap().pop();
        let (back, on, tool) = on_ports(&dir, &[free_port()]);
        back.set_project_trusted(true);
        tool.restore_state(loopback);
        assert_eq!(up(&on), [(a, true), (b, true)]);
        assert_eq!(on.listeners()[1].redirect_host, "example.com");
        assert_eq!(rules(&on), rules(&server));
        assert!(on.options.read().match_replace_in_scope_only && !on.options.read().ws_match_replace_in_scope_only);

        // A project from before these were saved.
        tool.restore_state(serde_json::to_value(HistoryFilter::proxy_defaults()).unwrap());
        assert_eq!(up(&on), [(a, true), (b, true)]);
        assert_eq!(rules(&on), rules(&server));
        on.stop_all();
        drop(ctx);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_project_keeps_the_port_asked_for_and_no_port_that_cannot_be() {
        let _ = Settings::in_memory();
        let dir = std::env::temp_dir().join(format!("ot-proxy-ports-{}", std::process::id()));
        let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let wanted = i32::from(taken.local_addr().unwrap().port());
        let (ctx, server, _) = on_ports(&dir, &[wanted]);
        assert_ne!(server.listeners()[0].port, wanted, "it moved");
        assert_eq!(server.saved_listeners(), [ProxyListener::new(wanted)]);
        server.restore_listeners(vec![ProxyListener::new(70000), ProxyListener::new(i32::MAX), ProxyListener::new(-1)], true);
        assert!(server.listeners().is_empty());
        server.listeners().push(ProxyListener { running: false, ..ProxyListener::new(ProxyServer::default_port()) });
        let saved = server.saved_listeners();
        assert_eq!(saved[0].port, 0, "the default port of the run that opens it");
        server.restore_listeners(saved, true);
        assert_eq!(up(&server), [(ProxyServer::default_port(), false)]);
        drop(ctx);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
