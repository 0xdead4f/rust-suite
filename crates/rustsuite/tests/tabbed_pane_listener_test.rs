//! A tab strip's mouse handlers live as long as the strip is drawn, whatever the theme does.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::base::test_support::texts;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::test::TestWindowExt;
// Not `gpui_kit::*`: its `test` would shadow the built-in `#[test]`.
use gpui_kit::{AnyWindowHandle, AppContext, Context, Entity, IntoElement, ParentElement, Pixels, Point, Render, Styled, TestAppContext, Window, div, px, size};
use rustsuite::frame::tool_row::ToolRow;
use rustsuite_ui::theme::flat_tabbed_pane::{FlatTab, FlatTabs};
use rustsuite_ui::{testing, theme};

struct Host {
    shown: bool,
    tools: Rc<Cell<usize>>,
    inner: Rc<Cell<usize>>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let (tools, inner) = (self.tools.clone(), self.inner.clone());
        div().size_full().flex().flex_col().when(self.shown, |d| {
            d.child(ToolRow::new("row", vec!["target".into(), "repeater".into()], Some(0), 800.0).on_select(move |_, _, _| tools.set(tools.get() + 1)))
                .child(FlatTabs::new("inner", vec![FlatTab::new("site map"), FlatTab::new("scope")], 0).on_select(move |_, _, _| inner.set(inner.get() + 1)))
        })
    }
}

struct Shown {
    window: AnyWindowHandle,
    host: Entity<Host>,
    tools: Rc<Cell<usize>>,
    inner: Rc<Cell<usize>>,
}

fn show(cx: &mut TestAppContext) -> Shown {
    let (tools, inner) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let (t, i) = (tools.clone(), inner.clone());
    let (window, host) = testing::open(cx, size(px(800.), px(200.)), move |_, cx| cx.new(|_| Host { shown: true, tools: t, inner: i }));
    Shown { window, host, tools, inner }
}

fn centre(cx: &mut TestAppContext, s: &Shown, text: &str) -> Option<Point<Pixels>> {
    cx.update_window(s.window, |_, window, cx| {
        window.render_frame(cx);
        texts(window).iter().find(|t| t.text() == text && t.visible()).map(|t| t.bounds().center())
    })
    .expect("open")
}

fn press(cx: &mut TestAppContext, s: &Shown, from: Point<Pixels>, to: Point<Pixels>) {
    cx.update_window(s.window, |_, window, cx| {
        window.render_frame(cx);
        window.drag(from, to, cx);
    })
    .expect("open");
    cx.run_until_parked();
}

fn press_both(cx: &mut TestAppContext, s: &Shown) {
    for text in ["Repeater", "Scope"] {
        let at = centre(cx, s, text).expect("the tab is drawn");
        press(cx, s, at, at);
    }
}

fn picks(s: &Shown) -> (usize, usize) {
    (s.tools.get(), s.inner.get())
}

#[gpui_kit::test]
fn replacing_the_theme_leaves_one_listener_per_tab(cx: &mut TestAppContext) {
    let s = show(cx);
    cx.update(|cx| theme::apply(false, cx));
    press_both(cx, &s);
    assert_eq!(picks(&s), (1, 1), "one choice per press with the theme installed");

    cx.update(|cx| theme::apply(true, cx));
    press_both(cx, &s);
    assert_eq!(picks(&s), (2, 2), "one choice per press after the theme is replaced once");

    for i in 0..5 {
        cx.update(|cx| theme::apply(i % 2 == 0, cx));
        let _ = centre(cx, &s, "Repeater");
    }
    press_both(cx, &s);
    assert_eq!(picks(&s), (3, 3), "one choice per press after the theme is replaced repeatedly");
    cx.update(|cx| theme::apply(false, cx));
}

#[gpui_kit::test]
fn retired_tabs_leave_nothing_to_fire_later(cx: &mut TestAppContext) {
    let s = show(cx);
    let tool = centre(cx, &s, "Repeater").expect("the tool row is drawn");
    let inner = centre(cx, &s, "Scope").expect("the inner tabs are drawn");
    press_both(cx, &s);
    assert_eq!(picks(&s), (1, 1), "the tabs answer while they are drawn");

    s.host.update(cx, |h, cx| {
        h.shown = false;
        cx.notify();
    });
    assert!(centre(cx, &s, "Repeater").is_none() && centre(cx, &s, "Scope").is_none(), "the strips are gone");
    press(cx, &s, tool, inner);
    press(cx, &s, inner, tool);
    press(cx, &s, tool, tool);
    assert_eq!(picks(&s), (1, 1), "nothing answers where the tabs were");
}
