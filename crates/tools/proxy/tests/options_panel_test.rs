//! One test: the settings keys are shared by the process.

mod common;

use std::collections::BTreeSet;

use common::{act, bounds, click, has, shown, suite};
use gpui_kit::component::scroll::Scrollbar;
// Not `gpui_kit::*`: its `test` would shadow `#[test]`.
use gpui_kit::{TestAppContext, px, size};
use rustsuite_core::core::ProjectOptions;
use rustsuite_core::proxy::ProxyTool;
use rustsuite_core::ui::sentence;
use rustsuite_proxy::options_panel::options_panel;
use rustsuite_ui::settings::settings_page::Kind;
use rustsuite_ui::testing;

const TITLES: [&str; 11] = [
    "Proxy listeners",
    "Request interception rules",
    "Response interception rules",
    "WebSocket interception rules",
    "Response modification rules",
    "HTTP match and replace rules",
    "WebSocket match and replace rules",
    "TLS pass through",
    "Proxy history logging",
    "Default Proxy interception state",
    "Miscellaneous",
];
const NOT_OUT_OF_SCOPE: &str = "Don't send items to Proxy history, if out of scope";

#[gpui_kit::test]
fn the_page_shows_and_stores_the_proxy_options(cx: &mut TestAppContext) {
    let (ctx, server) = suite();
    let s = ctx.settings().clone();
    let (c, sv) = (ctx.clone(), server.clone());
    let (w, page) = testing::open(cx, size(px(1400.), px(4600.)), move |window, cx| options_panel(&c, &sv, window, cx));

    // As wide as the Settings window's pane when it opens.
    let (c, sv) = (ctx.clone(), server.clone());
    let (narrow, _) = testing::open(cx, size(px(888.), px(4600.)), move |window, cx| options_panel(&c, &sv, window, cx));
    act(cx, narrow, |window, cx| {
        for badge in ["Project setting", "User setting"] {
            let all = bounds(window, cx, badge);
            assert!(!all.is_empty() && all.iter().all(|b| b.right() < px(888.) - Scrollbar::width()), "{badge}: {all:?}");
        }
    });

    let key = |k: &str| format!("{}{k}", ProxyTool::OPTION_PREFIX);

    act(cx, w, |window, cx| {
        assert_eq!(page.read(cx).block_titles(), TITLES);
        assert_eq!(*page.read(cx).kinds(), BTreeSet::from([Kind::User, Kind::Project]), "only the startup state is the user's");
        for t in TITLES.iter().chain(&["Enable interception at startup:", NOT_OUT_OF_SCOPE, "Unpack gzip / deflate in responses"]) {
            assert!(has(window, cx, t), "{t:?} is missing from {:?}", shown(window, cx));
        }
    });

    // Greyed until hidden fields are unhidden: a click changes nothing.
    act(cx, w, |window, cx| click(window, cx, "Prominently highlight unhidden fields", 0));
    assert_eq!(s.get(&key("highlightUnhidden"), "unset"), "unset");

    // Each switch shows its default, so a click stores the other value.
    for o in ProxyTool::OPTIONS.iter().filter(|o| o.key != "highlightUnhidden") {
        act(cx, w, |window, cx| click(window, cx, &sentence(o.label), 0));
        assert_eq!(s.get_bool(&key(o.key), o.default), !o.default, "{} starts {} and a click stores the other value", o.key, o.default);
    }
    act(cx, w, |window, cx| click(window, cx, "Prominently highlight unhidden fields", 0));
    assert!(s.get_bool(&key("highlightUnhidden"), false), "open once hidden fields are unhidden");
    act(cx, w, |window, cx| click(window, cx, "Unpack gzip / deflate in responses", 0));
    assert!(!s.get_bool("http.unpackGzip", true), "on by default");

    assert_eq!((ProjectOptions::out_of_scope_choice(&s), s.get(ProxyTool::INTERCEPT_STARTUP, "never")), ("ask".to_string(), "never".to_string()));
    act(cx, w, |window, cx| click(window, cx, "Stop logging out-of-scope items", 0));
    act(cx, w, |window, cx| click(window, cx, "Always enable", 0));
    assert_eq!((s.get(ProjectOptions::OUT_OF_SCOPE_CHOICE, ""), s.get(ProxyTool::INTERCEPT_STARTUP, "")), ("stop".to_string(), "always".to_string()));
    act(cx, w, |window, cx| page.update(cx, |p, cx| p.restore_all(window, cx)));
    assert_eq!((s.get(ProjectOptions::OUT_OF_SCOPE_CHOICE, ""), s.get(ProxyTool::INTERCEPT_STARTUP, "")), ("ask".to_string(), "never".to_string()));

    // Project > Scope sets the same choice.
    s.set(ProjectOptions::OUT_OF_SCOPE_CHOICE, "stop");
    act(cx, w, |window, cx| click(window, cx, "Ask the user what to do", 0));
    assert_eq!(s.get(ProjectOptions::OUT_OF_SCOPE_CHOICE, ""), "ask", "the page showed \"stop\", so the click chose another");

    // The out-of-scope switch is the inverse of the logging setting, and follows it.
    act(cx, w, |window, cx| click(window, cx, NOT_OUT_OF_SCOPE, 0));
    assert!(!ProjectOptions::log_out_of_scope(&s));
    s.set_bool(ProjectOptions::LOG_OUT_OF_SCOPE, true);
    act(cx, w, |_, _| {});
    act(cx, w, |window, cx| click(window, cx, NOT_OUT_OF_SCOPE, 0));
    assert!(!ProjectOptions::log_out_of_scope(&s), "it showed the setting as changed, so the click ticked it again");
}
