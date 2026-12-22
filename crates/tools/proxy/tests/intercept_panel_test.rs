//! Every listener started here is on a free port; the default one on 8080 is never bound.

mod common;

use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use common::{act, bounds, click, free_port, has, redraws, shown, suite};
use gpui_kit::test::{TestQueryExt, TestWindowExt};
// Not `gpui_kit::*`: its `test` would shadow `#[test]`.
use gpui_kit::{AnyWindowHandle, App, AppContext as _, Entity, TestAppContext, Window, px, size};
use rustsuite_core::core::{HttpMessage, HttpService, SuiteContext};
use rustsuite_core::proxy::{InterceptAction, InterceptPending, ProxyListener, ProxyServer, ProxyTool};
use rustsuite_proxy::intercept_panel::{HELP_TEXT, InterceptPanel, NO_LISTENERS};
use rustsuite_ui::testing;

const GET: &[u8] = b"GET /admin/login.php?x=1 HTTP/1.1\r\nHost: example.com\r\n\r\n";

fn open(cx: &mut TestAppContext, ctx: &Arc<SuiteContext>, server: &Arc<ProxyServer>) -> (AnyWindowHandle, Entity<InterceptPanel>) {
    let (ctx, server) = (ctx.clone(), server.clone());
    let opened = testing::open(cx, size(px(1280.), px(700.)), move |window, cx| cx.new(|cx| InterceptPanel::new(&ctx, &server, window, cx)));
    cx.run_until_parked();
    opened
}

/// A connection thread holding `raw` until the user decides. The queue sets its current item before it
/// tells the presenter, so this waits for the view.
fn hold(cx: &mut TestAppContext, view: &Entity<InterceptPanel>, server: &Arc<ProxyServer>, raw: &[u8]) -> (Arc<InterceptPending>, JoinHandle<InterceptAction>) {
    let p = InterceptPending::new(HttpService::new("example.com", 80, false), HttpMessage::new(raw.to_vec()), true, None);
    let (queue, item) = (server.intercept_queue().clone(), p.clone());
    let t = thread::spawn(move || queue.submit(&item));
    let start = Instant::now();
    loop {
        cx.run_until_parked();
        if view.read_with(cx, |v, _| v.current().is_some_and(|c| Arc::ptr_eq(c, &p))) {
            return (p, t);
        }
        assert!(start.elapsed() < Duration::from_secs(10), "the view shows the message");
        thread::sleep(Duration::from_millis(5));
    }
}

/// A second connection thread, its message queued behind the one shown.
fn wait_behind(server: &Arc<ProxyServer>) -> JoinHandle<InterceptAction> {
    let p = InterceptPending::new(HttpService::new("example.com", 80, false), HttpMessage::new(GET.to_vec()), true, None);
    let queue = server.intercept_queue().clone();
    let t = thread::spawn(move || queue.submit(&p));
    while server.intercept_queue().pending_count() == 0 {
        thread::yield_now();
    }
    t
}

fn choose(window: &mut Window, cx: &mut App, label: &str) {
    window.render_frame(cx);
    let origin = window.find("popup-menu").bounds().origin;
    let item = window.find_by_label(label).bounds().center();
    window.click_at("popup-menu", item - origin, cx);
}

/// The idle card has an Open browser button besides the toolbar's.
fn idle(window: &mut Window, cx: &mut App) -> bool {
    bounds(window, cx, "Open browser").len() == 2
}

/// A paragraph wraps into lines, so this looks for a part.
fn shows(window: &mut Window, cx: &mut App, part: &str) -> bool {
    shown(window, cx).iter().any(|t| t.contains(part))
}

#[gpui_kit::test]
fn messages_are_held_shown_and_released(cx: &mut TestAppContext) {
    // Connection threads reach the view from outside the test executor.
    cx.executor().allow_parking();
    let (ctx, server) = suite();
    let (w, view) = open(cx, &ctx, &server);

    // The card's title and paragraph are plain text, which the test support does not list.
    act(cx, w, |window, cx| {
        let t = shown(window, cx);
        for s in [NO_LISTENERS, "Enable", "Intercept off", "Forward", "Drop", "Open browser"] {
            assert!(t.iter().any(|x| x == s), "{s:?} is missing from {t:?}");
        }
        assert_eq!(bounds(window, cx, "Open browser").len(), 2, "the toolbar's and the card's");
        click(window, cx, "Forward", 0);
        click(window, cx, "Drop", 0);
    });
    assert!(view.read_with(cx, |v, _| v.current().is_none()));

    *server.listeners() = vec![ProxyListener::new(free_port())];
    act(cx, w, |window, cx| click(window, cx, "Enable", 0));
    let start = Instant::now();
    while !server.any_running() || cx.update_window(w, |_, window, cx| has(window, cx, NO_LISTENERS)).unwrap() {
        assert!(start.elapsed() < Duration::from_secs(10), "the listener starts and the band goes");
        thread::sleep(Duration::from_millis(10));
        cx.run_until_parked();
    }
    assert!(server.listeners()[0].running, "the list says so too");

    act(cx, w, |window, cx| click(window, cx, "Intercept off", 0));
    assert!(server.options.read().intercepting_enabled);
    assert!(ctx.settings().get_bool(ProxyTool::INTERCEPT_LAST, false));
    assert!(view.read_with(cx, |v, _| v.is_on()));
    act(cx, w, |window, cx| assert!(has(window, cx, "Intercept on") && idle(window, cx), "{:?}", shown(window, cx)));

    // An untouched Forward is no edit.
    let (p, t) = hold(cx, &view, &server, GET);
    act(cx, w, |window, cx| {
        assert!(has(window, cx, "Request to http://example.com"), "{:?}", shown(window, cx));
        assert!(!idle(window, cx), "the editor, not the card");
    });
    act(cx, w, |window, cx| click(window, cx, "Forward", 0));
    assert_eq!(t.join().unwrap(), InterceptAction::Forward);
    assert_eq!(p.edited_bytes(), None);
    act(cx, w, |window, cx| assert!(idle(window, cx), "idle again: {:?}", shown(window, cx)));
    assert!(server.intercept_queue().current().is_none());

    let (_, t) = hold(cx, &view, &server, GET);
    let hotkey = |cx: &mut TestAppContext, name: &str, shown: bool| view.update(cx, |v, cx| v.hotkey(name, shown, cx));
    assert!(!hotkey(cx, "Forward intercepted message", false) && !t.is_finished(), "a message out of sight stays");
    assert!(hotkey(cx, "Forward intercepted message", true));
    assert_eq!(t.join().unwrap(), InterceptAction::Forward);
    cx.run_until_parked();
    assert!(hotkey(cx, "Toggle interception on/off", false) && !server.options.read().intercepting_enabled);
    assert!(hotkey(cx, "Toggle interception on/off", true) && server.options.read().intercepting_enabled);

    let (p, t) = hold(cx, &view, &server, GET);
    act(cx, w, |window, cx| click(window, cx, "Drop", 0));
    assert_eq!(t.join().unwrap(), InterceptAction::Drop);
    assert_eq!(p.edited_bytes(), None);

    let (p, t) = hold(cx, &view, &server, GET);
    let waiting = wait_behind(&server);
    act(cx, w, |window, cx| window.click("intercept-forward-options", cx));
    act(cx, w, |window, cx| choose(window, cx, "Forward all"));
    assert_eq!((t.join().unwrap(), waiting.join().unwrap()), (InterceptAction::Forward, InterceptAction::Forward));
    assert_eq!(p.edited_bytes(), None);
    act(cx, w, |window, cx| assert!(idle(window, cx), "idle again: {:?}", shown(window, cx)));

    // The message shown and those behind it.
    let (_, t) = hold(cx, &view, &server, GET);
    let waiting = wait_behind(&server);
    act(cx, w, |window, cx| window.click("intercept-drop-options", cx));
    act(cx, w, |window, cx| choose(window, cx, "Drop all"));
    assert_eq!((t.join().unwrap(), waiting.join().unwrap()), (InterceptAction::Drop, InterceptAction::Drop));

    let (_, t) = hold(cx, &view, &server, GET);
    act(cx, w, |window, cx| window.click("intercept-more-menu", cx));
    act(cx, w, |window, cx| {
        let items: Vec<String> = window.find_all_by_role(gpui_kit::Role::MenuItem).iter().filter_map(|i| i.label().map(str::to_string)).collect();
        assert_eq!(items.last().map(String::as_str), Some("Proxy settings"), "{items:?}");
        assert!(items.len() > 1, "the editor's items first: {items:?}");
        // No Settings window is installed here: the item only closes the menu.
        choose(window, cx, "Proxy settings");
    });

    // Whatever is held goes on when the toggle is switched off.
    act(cx, w, |window, cx| click(window, cx, "Intercept on", 0));
    assert_eq!(t.join().unwrap(), InterceptAction::Forward);
    assert!(!server.options.read().intercepting_enabled);
    assert!(!ctx.settings().get_bool(ProxyTool::INTERCEPT_LAST, true));
    act(cx, w, |window, cx| assert!(has(window, cx, "Intercept off") && idle(window, cx), "{:?}", shown(window, cx)));

    // Switched from outside the tab, as the agent does.
    for on in [true, false] {
        assert!(redraws(cx, &view, || ProxyTool::set_intercepting(&server, on)));
        act(cx, w, |window, cx| assert!(has(window, cx, ProxyTool::intercept_label(on)), "{:?}", shown(window, cx)));
    }

    act(cx, w, |window, cx| window.click("intercept-about", cx));
    act(cx, w, |window, cx| {
        assert!(has(window, cx, "Intercept"), "the dialog's title");
        assert!(shows(window, cx, &HELP_TEXT[..40]), "{:?}", shown(window, cx));
    });
    server.stop_all();

    ctx.settings().set(ProxyTool::INTERCEPT_STARTUP, "always");
    let (ctx2, server2) = suite();
    let (w2, view2) = open(cx, &ctx2, &server2);
    assert!(view2.read_with(cx, |v, _| v.is_on()));
    assert!(server2.options.read().intercepting_enabled);
    act(cx, w2, |window, cx| assert!(has(window, cx, "Intercept on"), "{:?}", shown(window, cx)));
    ctx.settings().set(ProxyTool::INTERCEPT_STARTUP, "never");
}
