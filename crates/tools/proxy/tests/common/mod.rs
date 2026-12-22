//! Settings in memory are one store per process, so a test binary keeps the steps that touch the same
//! keys in one test.

#![allow(dead_code)] // each test file uses some of these

use std::cell::Cell;
use std::net::TcpListener;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use gpui_kit::base::test_support::texts;
use gpui_kit::test::TestWindowExt;
// Not `gpui_kit::*`: its `test` would shadow `#[test]`.
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Bounds, Entity, InputEvent as _, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, TestAppContext,
    Window,
};
use rustsuite_core::core::{Settings, SuiteContext};
use rustsuite_core::proxy::ProxyServer;

/// The server's CA is in a fresh temporary folder, never the user's.
pub fn suite() -> (Arc<SuiteContext>, Arc<ProxyServer>) {
    static N: AtomicUsize = AtomicUsize::new(0);
    let _ = Settings::in_memory();
    let ctx = SuiteContext::new();
    let dir = std::env::temp_dir().join(format!("rustsuite-proxy-ui-test-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let server = ProxyServer::new(&ctx, &dir).expect("make a proxy server");
    (ctx, server)
}

pub fn free_port() -> i32 {
    let l = TcpListener::bind("127.0.0.1:0").expect("bind a free port");
    l.local_addr().expect("its address").port() as i32
}

/// Runs `f` in the window, then lets what it started finish.
pub fn act<R>(cx: &mut TestAppContext, w: AnyWindowHandle, f: impl FnOnce(&mut Window, &mut App) -> R) -> R {
    let r = cx.update_window(w, |_, window, cx| f(window, cx)).expect("the window is open");
    cx.run_until_parked();
    cx.update_window(w, |_, window, cx| window.render_frame(cx)).expect("the window is open");
    r
}

/// Whether `f` makes the view ask to be drawn again. The tests here draw every frame, asked to or not.
pub fn redraws<V: 'static>(cx: &mut TestAppContext, view: &Entity<V>, f: impl FnOnce()) -> bool {
    cx.run_until_parked();
    let asked = Rc::new(Cell::new(false));
    let seen = asked.clone();
    let _watch = cx.update(|cx| cx.observe(view, move |_, _| seen.set(true)));
    f();
    cx.run_until_parked();
    asked.get()
}

pub fn shown(window: &mut Window, cx: &mut App) -> Vec<String> {
    window.render_frame(cx);
    texts(window).iter().filter(|t| t.visible()).map(|t| t.text().to_string()).collect()
}

pub fn has(window: &mut Window, cx: &mut App, text: &str) -> bool {
    shown(window, cx).iter().any(|t| t == text)
}

pub fn bounds(window: &mut Window, cx: &mut App, text: &str) -> Vec<Bounds<Pixels>> {
    window.render_frame(cx);
    texts(window).iter().filter(|t| t.visible() && t.text() == text).map(|t| t.bounds()).collect()
}

pub fn click_at(window: &mut Window, p: Point<Pixels>, count: usize, cx: &mut App) {
    let modifiers = Modifiers::default();
    window.dispatch_event(MouseMoveEvent { position: p, pressed_button: None, modifiers }.to_platform_input(), cx);
    window.render_frame(cx);
    for click_count in 1..=count {
        window.dispatch_event(MouseDownEvent { button: MouseButton::Left, position: p, modifiers, click_count, first_mouse: false }.to_platform_input(), cx);
        window.render_frame(cx);
        window.dispatch_event(MouseUpEvent { button: MouseButton::Left, position: p, modifiers, click_count }.to_platform_input(), cx);
        window.render_frame(cx);
    }
}

/// `nth` is `usize::MAX` for the last one painted: a dialog paints over the page.
pub fn click(window: &mut Window, cx: &mut App, text: &str, nth: usize) {
    let all = bounds(window, cx, text);
    let b = if nth == usize::MAX { all.last() } else { all.get(nth) };
    let b = b.unwrap_or_else(|| panic!("no {nth}th \"{text}\" among {:?}", shown(window, cx)));
    click_at(window, b.center(), 1, cx);
}

pub fn double_click(window: &mut Window, cx: &mut App, text: &str) {
    let b = *bounds(window, cx, text).first().unwrap_or_else(|| panic!("no \"{text}\" among {:?}", shown(window, cx)));
    click_at(window, b.center(), 2, cx);
}

/// A point `dx` left of the first `text`: a check box in the same row.
pub fn left_of(window: &mut Window, cx: &mut App, text: &str, dx: f32) -> Point<Pixels> {
    let b = *bounds(window, cx, text).first().unwrap_or_else(|| panic!("no \"{text}\" among {:?}", shown(window, cx)));
    Point { x: b.origin.x - gpui_kit::px(dx), y: b.center().y }
}

pub fn type_into(window: &mut Window, cx: &mut App, id: &'static str, text: &str) {
    window.click(id, cx);
    window.press("secondary-a", cx);
    if text.is_empty() {
        window.press("backspace", cx);
    } else {
        window.input(text, cx);
    }
    window.render_frame(cx);
}
