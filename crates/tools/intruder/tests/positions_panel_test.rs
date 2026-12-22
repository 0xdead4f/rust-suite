use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::test::TestWindowExt;
// Not `gpui_kit::*`: its `test` would shadow `#[test]`.
use gpui_kit::{AnyWindowHandle, AppContext, Entity, TestAppContext, Window, point, px, size};
use rustsuite_core::intruder::{AttackType, MARK};
use rustsuite_intruder::positions_panel::DEFAULT_REQUEST;
use rustsuite_intruder::{Changed, PositionsPanel};
use rustsuite_ui::testing;

fn open(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<PositionsPanel>, Rc<Cell<usize>>) {
    let changes = Rc::new(Cell::new(0));
    let heard = changes.clone();
    let (window, view) = testing::open(cx, size(px(900.), px(600.)), move |window, cx| {
        let view = cx.new(|cx| PositionsPanel::new(window, cx));
        cx.subscribe(&view, move |_, _: &Changed, _| heard.set(heard.get() + 1)).detach();
        view
    });
    (window, view, changes)
}

fn texts(window: &Window) -> Vec<String> {
    gpui_kit::base::test_support::texts(window).iter().map(|t| t.text().to_string()).collect()
}

fn click_text(window: &mut Window, cx: &mut gpui_kit::App, text: &str) {
    window.render_frame(cx);
    let t = gpui_kit::base::test_support::texts(window).into_iter().find(|t| t.text() == text).unwrap_or_else(|| panic!("no text {text:?}"));
    let b = t.bounds();
    let at = point(b.origin.x + b.size.width / 2., b.origin.y + b.size.height / 2.);
    window.drag(at, at, cx);
}

#[gpui_kit::test]
fn the_default_request_has_five_positions(cx: &mut TestAppContext) {
    let (window, view, _) = open(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(view.read(cx).marked_text(cx), DEFAULT_REQUEST);
        assert_eq!(view.read(cx).position_count(cx), 5);
        let shown = texts(window);
        assert!(shown.iter().any(|t| t == "5 payload positions"), "{shown:?}");
        assert!(shown.iter().any(|t| t == "Start attack"), "{shown:?}");
    })
    .unwrap();
}

#[gpui_kit::test]
fn clear_takes_out_every_marker(cx: &mut TestAppContext) {
    let (window, view, changes) = open(cx);
    let before = cx.update_window(window, |_, window, cx| {
        let before = changes.get();
        click_text(window, cx, "Clear §");
        before
    });
    cx.update_window(window, |_, window, cx| {
        let text = view.read(cx).marked_text(cx);
        assert!(!text.contains(MARK), "{text:?}");
        assert_eq!(view.read(cx).position_count(cx), 0);
        assert!(changes.get() > before.unwrap(), "the change is announced");
        window.render_frame(cx);
        assert!(texts(window).iter().any(|t| t == "0 payload positions"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn add_puts_an_empty_position_at_the_caret(cx: &mut TestAppContext) {
    let (window, view, _) = open(cx);
    cx.update_window(window, |_, window, cx| {
        click_text(window, cx, "Clear §");
        click_text(window, cx, "Add §");
        let text = view.read(cx).marked_text(cx);
        assert_eq!(text.matches(MARK).count(), 2, "{text:?}");
        assert!(text.contains("§§"), "an empty pair: {text:?}");
        assert_eq!(view.read(cx).position_count(cx), 1);
    })
    .unwrap();
}

#[gpui_kit::test]
fn auto_marks_each_url_cookie_and_body_parameter(cx: &mut TestAppContext) {
    let (window, view, _) = open(cx);
    cx.update_window(window, |_, window, cx| {
        let request = "POST /a?x=1 HTTP/1.1\r\nHost: h\r\nCookie: c=2\r\nContent-Length: 3\r\n\r\nb=3";
        view.update(cx, |v, cx| v.set_marked_text(request, window, cx));
        assert_eq!(view.read(cx).position_count(cx), 0);
        click_text(window, cx, "Auto §");
        assert_eq!(view.read(cx).marked_text(cx), "POST /a?x=§1§ HTTP/1.1\r\nHost: h\r\nCookie: c=§2§\r\nContent-Length: 3\r\n\r\nb=§3§");
        assert_eq!(view.read(cx).position_count(cx), 3);
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_attack_type_is_announced_when_it_changes(cx: &mut TestAppContext) {
    let (window, view, changes) = open(cx);
    let before = cx
        .update_window(window, |_, window, cx| {
            assert_eq!(view.read(cx).attack_type(), AttackType::Sniper);
            let before = changes.get();
            view.update(cx, |v, cx| v.set_attack_type(AttackType::ClusterBomb, window, cx));
            before
        })
        .unwrap();
    cx.update_window(window, |_, _, cx| {
        assert_eq!(view.read(cx).attack_type(), AttackType::ClusterBomb);
        assert!(changes.get() > before);
    })
    .unwrap();
}
