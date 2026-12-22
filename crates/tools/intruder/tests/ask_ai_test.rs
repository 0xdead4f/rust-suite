//! "Ask AI" on the positions of an attack and on its results.

use std::sync::{Arc, Mutex};

use gpui_kit::test::{ClickOptions, TestQueryExt as _, TestWindowExt};
// Not `gpui_kit::*`: its `test` would shadow `#[test]`.
use gpui_kit::{AnyView, AnyWindowHandle, AppContext, Context, ElementId, IntoElement, MouseButton, ParentElement, Render, Styled, TestAppContext, Window, div, point, px, size};
use rustsuite_core::core::{HttpMessage, HttpService, MessageSink, Settings, SuiteContext};
use rustsuite_core::intruder::{IntruderTool, Result as AttackResult};
use rustsuite_intruder::ResultsWindow;
use rustsuite_ui::testing;

/// Each message's service, request line and whether a response came with it.
type Asked = Arc<Mutex<Vec<(String, String, bool)>>>;

struct Page(AnyView);

impl Render for Page {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.0.clone())
    }
}

fn ask(cx: &mut TestAppContext, window: AnyWindowHandle, id: impl Into<ElementId>, at: (f32, f32)) {
    choose(cx, window, id, at, "Ask AI");
}

/// Right clicks at `x`, `y` in the element `id`, and chooses `item`.
fn choose(cx: &mut TestAppContext, window: AnyWindowHandle, id: impl Into<ElementId>, (x, y): (f32, f32), item: &'static str) {
    let id = id.into();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click_with_options(id, ClickOptions::new().with_offset(point(px(x), px(y))).with_button(MouseButton::Right), cx);
    })
    .expect("right click");
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let at = window.find_by_label(item).bounds().center() - window.find("popup-menu").bounds().origin;
        window.click_at("popup-menu", at, cx);
    })
    .expect("choose");
    cx.run_until_parked();
}

#[gpui_kit::test]
fn the_request_and_every_chosen_result_go_to_the_agent(cx: &mut TestAppContext) {
    Settings::in_memory();
    let (ctx, asked) = (SuiteContext::new(), Asked::default());
    ctx.settings().set_bool(IntruderTool::INTRO_HIDDEN, true);
    let heard = asked.clone();
    let sink: Arc<dyn MessageSink> = Arc::new(move |svc: Option<&HttpService>, req: Option<&HttpMessage>, resp: Option<&HttpMessage>, _: Option<&str>| {
        heard.lock().unwrap().push((svc.unwrap().url(), req.unwrap().start_line(), resp.is_some()));
    });
    ctx.register_sink("agent", sink.clone());

    let suite = ctx.clone();
    let (window, _) = testing::open(cx, size(px(1200.), px(800.)), move |window, cx| {
        let mut tool = rustsuite_intruder::tool(&suite);
        tool.module().init(&suite);
        let page = tool.tabs(window, cx).remove(0).view;
        cx.new(|_| Page(page))
    });
    cx.run_until_parked();
    ask(cx, window, "positions-area", (200., 40.));
    let sent = std::mem::take(&mut *asked.lock().unwrap());
    assert_eq!(sent.len(), 1);
    assert_eq!((sent[0].1.as_str(), sent[0].2), ("POST /example?p1=p1val&p2=p2val HTTP/1.0", false), "without its markers");

    let suite = ctx.clone();
    let (window, view) = testing::open(cx, size(px(1200.), px(800.)), move |window, cx| {
        cx.new(|cx| ResultsWindow::new(Some(suite), "1. Intruder attack of https://example.com".into(), Vec::new(), Vec::new(), false, window, cx))
    });
    let result = |n: i32| {
        let message = |text: String| Some(HttpMessage::new(text.into_bytes()));
        let svc = HttpService::new("example.com", 443, true);
        let (request, response) = (message(format!("GET /{n} HTTP/1.1\r\n\r\n")), message("HTTP/1.1 200 X\r\n\r\n".into()));
        AttackResult::new(n, Some("x".into()), Some(svc), request, response, 200, 2, 40, None, Vec::new())
    };
    cx.update(|cx| view.update(cx, |v, cx| v.add_results((1..=3).map(result).collect(), cx)));
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click_at("table-inner", point(px(100.), px(40.)), cx);
        window.press("shift-down", cx);
    })
    .expect("choose two");
    ask(cx, window, "table-inner", (100., 40.));
    let both = |n: [i32; 2]| n.map(|n| ("https://example.com".to_string(), format!("GET /{n} HTTP/1.1"), true));
    assert_eq!(std::mem::take(&mut *asked.lock().unwrap()), both([3, 2]));
    cx.update_window(window, |_, window, cx| window.press("ctrl-shift-a", cx)).expect("press");
    cx.run_until_parked();
    assert_eq!(std::mem::take(&mut *asked.lock().unwrap()), both([3, 2]), "by its key too");

    // A finding is shown by the whole exchange, which the history has though the attack kept no responses.
    ctx.register_sink("issue", sink);
    let bare = AttackResult { response: None, ..result(4) };
    let logged = ctx.record("intruder", bare.svc.clone().unwrap(), bare.request.clone().unwrap());
    logged.set_response(HttpMessage::new(b"HTTP/1.1 200 X\r\n\r\n".to_vec()));
    cx.update(|cx| view.update(cx, |v, cx| v.add_results(vec![bare], cx)));
    cx.run_until_parked();
    // The newest is on top.
    choose(cx, window, "table-inner", (100., 40.), "Add to finding");
    assert_eq!(*asked.lock().unwrap(), [("https://example.com".to_string(), "GET /4 HTTP/1.1".to_string(), true)]);
}
