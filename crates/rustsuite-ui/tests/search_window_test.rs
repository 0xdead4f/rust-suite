use std::sync::{Arc, Mutex};

use gpui_kit::base::test_support::texts;
use gpui_kit::test::{ClickOptions, TestQueryExt as _, TestWindowExt};
// Not `gpui_kit::*`: its `test` would shadow `#[test]`.
use gpui_kit::{AppContext, MouseButton, TestAppContext, point, px, size};
use rustsuite_core::core::{HttpMessage, HttpService, LogEntry, MessageSink, Settings, SuiteContext};
use rustsuite_ui::search_window::SearchWindow;
use rustsuite_ui::testing;

/// Records the numbers of the entries it was handed.
struct Agent(Arc<Mutex<Vec<i32>>>);

impl MessageSink for Agent {
    fn receive(&self, _: Option<&HttpService>, _: Option<&HttpMessage>, _: Option<&HttpMessage>, _: Option<&str>) {
        panic!("not as an entry");
    }

    fn receive_entry(&self, e: &Arc<LogEntry>) {
        self.0.lock().unwrap().push(e.number());
    }
}

#[gpui_kit::test]
fn a_result_goes_to_the_agent_from_its_menu_and_by_the_key(cx: &mut TestAppContext) {
    Settings::in_memory();
    let (ctx, asked) = (SuiteContext::new(), Arc::new(Mutex::new(Vec::new())));
    ctx.register_sink("agent", Arc::new(Agent(asked.clone())));
    let get = |path: &str| HttpMessage::new(format!("GET /{path} HTTP/1.1\r\n\r\n").into_bytes());
    let found = ctx.record("proxy", HttpService::new("a.test", 443, true), get("needle"));
    ctx.record("proxy", HttpService::new("a.test", 443, true), get("other"));
    let (window, _) = testing::open(cx, size(px(1000.), px(700.)), |window, cx| cx.new(|cx| SearchWindow::new(&ctx, window, cx)));
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.input("needle", cx);
        window.press("enter", cx);
    })
    .expect("search");
    cx.run_until_parked();

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let row = texts(window).into_iter().find(|t| t.text() == "/needle").expect("the result").bounds().center();
        let at = row - window.find("table-inner").bounds().origin;
        window.click_with_options("table-inner", ClickOptions::new().with_offset(at).with_button(MouseButton::Right), cx);
    })
    .expect("right click");
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let at = window.find_by_label("Ask AI").bounds().center() - window.find("popup-menu").bounds().origin;
        window.click_at("popup-menu", at, cx);
    })
    .expect("choose");
    cx.run_until_parked();
    assert_eq!(*asked.lock().unwrap(), [found.number()]);

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click_at("table-inner", point(px(40.), px(40.)), cx);
        window.press("ctrl-shift-a", cx);
    })
    .expect("press");
    cx.run_until_parked();
    assert_eq!(*asked.lock().unwrap(), [found.number(), found.number()]);
}
