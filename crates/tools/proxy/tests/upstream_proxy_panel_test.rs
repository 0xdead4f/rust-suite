//! One test: the settings key is shared by the process.

mod common;

use common::{act, click, click_at, has, left_of, shown, suite, type_into};
// Not `gpui_kit::*`: its `test` would shadow `#[test]`.
use gpui_kit::{AppContext as _, TestAppContext, px, size};
use rustsuite_core::core::{UpstreamProxy, UpstreamProxyManager};
use rustsuite_proxy::upstream_proxy_panel::UpstreamProxyPanel;
use rustsuite_ui::testing;

#[gpui_kit::test]
fn rules_are_added_edited_moved_and_removed_and_saved(cx: &mut TestAppContext) {
    let (ctx, _server) = suite();
    let mgr = ctx.upstream_proxies().clone();
    mgr.rules_mut().clear();
    mgr.save();
    // A manager reading the settings afresh.
    let saved = || UpstreamProxyManager::new(ctx.settings().clone()).rules();
    let c = ctx.clone();
    let (w, _) = testing::open(cx, size(px(1280.), px(700.)), move |window, cx| cx.new(|cx| UpstreamProxyPanel::new(&c, window, cx)));
    act(cx, w, |window, cx| {
        for s in ["Enabled", "Destination host", "Proxy host", "Proxy port", "Auth type", "Username", "Add", "Edit", "Remove", "Up", "Down"] {
            assert!(has(window, cx, s), "{s:?} is missing from {:?}", shown(window, cx));
        }
    });

    act(cx, w, |window, cx| click(window, cx, "Add", 0));
    act(cx, w, |window, cx| {
        for s in ["upstream proxy", "Type", "Proxy host", "Proxy port", "Username (HTTP only)", "Password", "Destination host (blank = all, *.example.com allowed)", "Enabled"] {
            assert!(has(window, cx, s), "{s:?} is missing from {:?}", shown(window, cx));
        }
        type_into(window, cx, "upstream-host", " 127.0.0.1 ");
        type_into(window, cx, "upstream-port", "8081");
        type_into(window, cx, "upstream-pattern", "*.example.com");
    });
    act(cx, w, |window, cx| click(window, cx, "OK", usize::MAX));
    let first = UpstreamProxy { host: "127.0.0.1".into(), port: 8081, host_pattern: "*.example.com".into(), ..UpstreamProxy::default() };
    assert_eq!(mgr.rules(), std::slice::from_ref(&first));
    assert_eq!(saved(), std::slice::from_ref(&first), "saved");
    act(cx, w, |window, cx| {
        for s in ["*.example.com", "127.0.0.1", "8081", "None"] {
            assert!(has(window, cx, s), "{s:?} is missing from {:?}", shown(window, cx));
        }
    });

    // A port that is not a number keeps the one it had; a user name makes it Basic.
    act(cx, w, |window, cx| {
        click(window, cx, "127.0.0.1", 0);
        click(window, cx, "Edit", 0);
    });
    act(cx, w, |window, cx| {
        type_into(window, cx, "upstream-port", "proxy");
        type_into(window, cx, "upstream-user", "tester");
        type_into(window, cx, "upstream-password", "test-pass");
    });
    act(cx, w, |window, cx| click(window, cx, "OK", usize::MAX));
    let first = UpstreamProxy { user: "tester".into(), pass: "test-pass".into(), ..first };
    assert_eq!(saved(), std::slice::from_ref(&first));
    act(cx, w, |window, cx| assert!(has(window, cx, "Basic") && has(window, cx, "tester")));

    // "*" stands for the blank pattern.
    act(cx, w, |window, cx| click(window, cx, "Add", 0));
    act(cx, w, |window, cx| {
        type_into(window, cx, "upstream-host", "10.0.0.1");
        click(window, cx, "Enabled", usize::MAX);
    });
    act(cx, w, |window, cx| click(window, cx, "OK", usize::MAX));
    let second = UpstreamProxy { host: "10.0.0.1".into(), enabled: false, ..UpstreamProxy::default() };
    assert_eq!(saved(), [first.clone(), second.clone()]);
    act(cx, w, |window, cx| assert!(has(window, cx, "*"), "{:?}", shown(window, cx)));

    act(cx, w, |window, cx| {
        let p = left_of(window, cx, "*", 40.);
        click_at(window, p, 1, cx);
    });
    let second = UpstreamProxy { enabled: true, ..second };
    assert_eq!(saved(), [first.clone(), second.clone()]);

    act(cx, w, |window, cx| {
        click(window, cx, "10.0.0.1", 0);
        click(window, cx, "Up", 0);
    });
    assert_eq!(saved(), [second.clone(), first.clone()]);
    act(cx, w, |window, cx| click(window, cx, "Down", 0));
    assert_eq!(saved(), [first.clone(), second.clone()], "the moved rule stayed selected");

    act(cx, w, |window, cx| click(window, cx, "Remove", 0));
    assert_eq!(saved(), [first], "the selected rule went");
}
