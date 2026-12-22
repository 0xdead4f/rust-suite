//! Settings > Proxy. The page only stores its switches; the server follows the settings once
//! `ProxyTool::bind_options()` has run.

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::*;
use rustsuite_core::core::{ProjectOptions, Settings, SuiteContext};
use rustsuite_core::proxy::{ProxyServer, ProxyTool};
use rustsuite_ui::bridge;
use rustsuite_ui::options_page::{self, Part, build};
use rustsuite_ui::sections;
use rustsuite_ui::settings::settings_page::{self as sp, BoundCheck, BoundRadios, Kind, SettingsPage};
use rustsuite_ui::ui::{self, Callback};

use crate::intercept_rules_panel::InterceptRulesPanel;
use crate::listeners_panel::ListenersPanel;
use crate::match_replace_panel::{self as mr, HTTP_DESCRIPTION, HTTP_TITLE, WS_DESCRIPTION, WS_TITLE};
use crate::settings_parts;
use crate::tls_pass_through_panel::TlsPassThroughPanel;

const LISTENERS: &str = "RustSuite uses listeners to receive incoming HTTP requests from your browser. You will need to configure your browser \
                         to use one of the listeners as its proxy server.";
const REQUESTS: &str = "Use these settings to control which requests are stalled for viewing and editing in the Intercept tab.";
const RESPONSES: &str = "Use these settings to control which responses are stalled for viewing and editing in the Intercept tab.";
const WEBSOCKETS: &str = "Use these settings to control which WebSocket messages are stalled for viewing and editing in the Intercept tab.";
const MODIFICATION: &str = "Use these settings to control how RustSuite automatically modifies responses.";
const STRIP_TEXT: &str = "Stripping security headers allows an injected payload to execute in the browser, so that you can build and \
                          demonstrate a working proof of concept. Only the response delivered to the browser is affected.";
const TLS: &str = "Use these settings to specify destination web servers for which RustSuite will directly pass through TLS connections. No \
                   details about requests or responses made via these connections will be available in the Proxy intercept view or history.";
const LOGGING: &str = "Use this setting to choose whether RustSuite automatically stops sending out-of-scope items to the history and other \
                       tools when you add a target to the scope.";
const STARTUP: &str = "Use this setting to choose whether interception is enabled by default when you start RustSuite.";
const MISCELLANEOUS: &str = "Use these settings to change details of how RustSuite Proxy behaves.";
const NOT_OUT_OF_SCOPE: &str = "Don't send items to Proxy history, if out of scope";
const LOG_KEYS: [&str; 1] = [ProjectOptions::LOG_OUT_OF_SCOPE];

pub fn options_panel(ctx: &Arc<SuiteContext>, server: &Arc<ProxyServer>, window: &mut Window, cx: &mut App) -> Entity<SettingsPage> {
    cx.new(|cx| {
        let s = ctx.settings().clone();
        let mut page = SettingsPage::new("proxy-settings");

        let listeners = cx.new(|cx| ListenersPanel::new(ctx, server, window, cx));
        page.block("Proxy listeners", Kind::Project, Some(LISTENERS), None, vec![Part::element(listeners)]);

        let on = option(&s, "interceptRequests", cx);
        let requests = cx.new(|cx| InterceptRulesPanel::new(server, false, on, window, cx));
        page.block(
            "Request interception rules",
            Kind::Project,
            Some(REQUESTS),
            None,
            vec![Part::element(requests), Part::Gap(5.0), Part::toggle(option(&s, "fixNewlines", cx)), Part::toggle(option(&s, "clRequests", cx)), tail()],
        );
        let on = option(&s, "interceptResponses", cx);
        let responses = cx.new(|cx| InterceptRulesPanel::new(server, true, on, window, cx));
        page.block(
            "Response interception rules",
            Kind::Project,
            Some(RESPONSES),
            None,
            vec![Part::element(responses), Part::Gap(5.0), Part::toggle(option(&s, "clResponses", cx)), tail()],
        );

        page.block("WebSocket interception rules", Kind::Project, Some(WEBSOCKETS), None, toggles(&s, &["wsClientToServer", "wsServerToClient", "wsInScopeOnly"], cx));

        let (unhide, highlight) = (option(&s, "unhide", cx), option(&s, "highlightUnhidden", cx));
        let mut modification = vec![Part::toggle(unhide.clone())];
        modification.push(Part::with(move |_, _| {
            highlight.set_enabled(unhide.is_selected());
            options_page::indent(highlight.element(), 19.0)
        }));
        modification.extend(toggles(&s, &["enableDisabled", "removeLimits", "removeJsValidation", "removeAllJs", "removeObjects", "httpsToHttp", "removeSecure"], cx));
        modification.push(strip_security_headers(ctx, option(&s, "stripSecurityHeaders", cx)));
        modification.push(Part::text(STRIP_TEXT));
        page.block("Response modification rules", Kind::Project, Some(MODIFICATION), None, modification);

        let http = mr::block(server, false, window, cx);
        page.block(HTTP_TITLE, Kind::Project, Some(HTTP_DESCRIPTION), None, vec![Part::element(http)]);
        let ws = mr::block(server, true, window, cx);
        page.block(WS_TITLE, Kind::Project, Some(WS_DESCRIPTION), None, vec![Part::element(ws)]);

        let tls = cx.new(|cx| TlsPassThroughPanel::new(ctx, window, cx));
        page.block("TLS pass through", Kind::Project, Some(TLS), None, vec![Part::element(tls)]);

        let on_scope =
            sp::radios(&s, ProjectOptions::OUT_OF_SCOPE_CHOICE, "ask", &["stop", "ask", "keep"], &["Stop logging out-of-scope items", "Ask the user what to do", "Do nothing"]);
        let restore = restorer(&s, ProjectOptions::OUT_OF_SCOPE_CHOICE, "ask", &on_scope, 1);
        page.block("Proxy history logging", Kind::Project, Some(LOGGING), Some(restore), on_scope.parts());

        let startup = sp::radios(
            &s,
            ProxyTool::INTERCEPT_STARTUP,
            "never",
            &["always", "never", "restore"],
            &["Always enable", "Always disable", "Restore setting from when RustSuite was last closed"],
        );
        let restore = restorer(&s, ProxyTool::INTERCEPT_STARTUP, "never", &startup, 1);
        let mut parts = vec![Part::with(|_, _| sections::caption("Enable interception at startup:"))];
        parts.extend(startup.parts());
        page.block("Default Proxy interception state", Kind::User, Some(STARTUP), Some(restore), parts);

        let mut misc =
            toggles(&s, &["http10", "http10Responses", "closeResponses", "closeRequests", "stripProxyHeaders", "removeEncodings", "stripWsExtensions", "unpackRequests"], cx);
        misc.push(Part::toggle(sp::check(&s, "http.unpackGzip", true, "Unpack gzip / deflate in responses", cx)));
        misc.extend(toggles(&s, &["disableWebInterface", "suppressErrors", "dontLog"], cx));
        misc.push(not_out_of_scope(&s, cx));
        page.block("Miscellaneous", Kind::Project, Some(MISCELLANEOUS), None, misc);
        page
    })
}

fn spec(key: &str) -> rustsuite_core::proxy::ProxyOption {
    *ProxyTool::OPTIONS.iter().find(|o| o.key == key).expect("a ProxyTool option")
}

fn option(s: &Arc<Settings>, key: &str, cx: &App) -> BoundCheck {
    let o = spec(key);
    sp::check(s, &format!("{}{key}", ProxyTool::OPTION_PREFIX), o.default, o.label, cx)
}

fn toggles(s: &Arc<Settings>, keys: &[&str], cx: &App) -> Vec<Part> {
    keys.iter().map(|k| Part::toggle(option(s, k, cx))).collect()
}

fn tail() -> Part {
    Part::with(|_, _| div().w(px(1.)).h(px(0.)))
}

fn restorer(s: &Arc<Settings>, key: &'static str, def: &'static str, radios: &BoundRadios, i: usize) -> Callback {
    let (s, radios) = (s.clone(), radios.clone());
    Rc::new(move |window, _| {
        s.set(key, def);
        radios.select(i);
        window.refresh();
    })
}

fn strip_security_headers(ctx: &Arc<SuiteContext>, bound: BoundCheck) -> Part {
    let ctx = ctx.clone();
    Part::Toggle(build(move |_, _| {
        let (b, ctx) = (bound.clone(), ctx.clone());
        ui::check("check:proxy.opt.stripSecurityHeaders", spec("stripSecurityHeaders").label, bound.is_selected()).on_change(move |on, window, _| {
            b.set_selected(on);
            ctx.alert("proxy", ProxyTool::strip_security_alert(on));
            window.refresh();
        })
    }))
}

/// The scope prompt also sets this switch, so it shows the setting as it is now.
fn not_out_of_scope(s: &Arc<Settings>, cx: &mut Context<SettingsPage>) -> Part {
    let poster = bridge::connect(cx, |_: &mut SettingsPage, _: Vec<&'static str>, cx| cx.notify());
    let watch = settings_parts::watch(s, &LOG_KEYS, poster);
    let s = s.clone();
    Part::Toggle(build(move |_, _| {
        // The page keeps the listener as long as it keeps this part.
        let _alive = &watch;
        let s = s.clone();
        ui::check("proxy-not-out-of-scope", NOT_OUT_OF_SCOPE, !ProjectOptions::log_out_of_scope(&s)).on_change(move |on, window, _| {
            s.set_bool(ProjectOptions::LOG_OUT_OF_SCOPE, !on);
            window.refresh();
        })
    }))
}
