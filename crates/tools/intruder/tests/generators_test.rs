use gpui_kit::test::TestWindowExt;
// Not `gpui_kit::*`: its `test` would shadow `#[test]`.
use gpui_kit::{AnyWindowHandle, AppContext, Entity, TestAppContext, point, px, size};
use rustsuite_intruder::PayloadSet;
use rustsuite_ui::testing;

fn open(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<PayloadSet>) {
    testing::open(cx, size(px(600.), px(900.)), |window, cx| cx.new(|cx| PayloadSet::new(0, window, cx)))
}

fn click_text(window: &mut gpui_kit::Window, cx: &mut gpui_kit::App, text: &str) {
    window.render_frame(cx);
    let t = gpui_kit::base::test_support::texts(window).into_iter().find(|t| t.text() == text).unwrap_or_else(|| panic!("no text {text:?}"));
    let b = t.bounds();
    let at = point(b.origin.x + b.size.width / 2., b.origin.y + b.size.height / 2.);
    window.drag(at, at, cx);
}

fn show(view: &Entity<PayloadSet>, index: usize, window: &mut gpui_kit::Window, cx: &mut gpui_kit::App) {
    let m = [("type".to_string(), index.to_string())].into_iter().collect();
    view.update(cx, |s, cx| s.apply("", &m, window, cx));
    window.render_frame(cx);
}

fn step<R>(cx: &mut TestAppContext, window: AnyWindowHandle, f: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App) -> R) -> R {
    cx.update_window(window, |_, window, cx| f(window, cx)).unwrap()
}

#[gpui_kit::test]
fn an_item_typed_into_the_simple_list_is_a_payload(cx: &mut TestAppContext) {
    let (window, view) = open(cx);
    step(cx, window, |window, cx| {
        window.render_frame(cx);
        assert_eq!(view.read(cx).count(), 0);
        window.click("list-entry", cx);
        window.input("admin", cx);
        window.press("enter", cx);
    });
    step(cx, window, |window, cx| {
        assert_eq!(view.read(cx).payloads(""), vec!["admin".to_string()]);
        window.input("root", cx);
        click_text(window, cx, "Add");
    });
    step(cx, window, |window, cx| {
        assert_eq!(view.read(cx).payloads(""), vec!["admin".to_string(), "root".to_string()]);
        click_text(window, cx, "Clear");
    });
    step(cx, window, |_, cx| assert_eq!(view.read(cx).count(), 0));
}

#[gpui_kit::test]
fn the_numbers_panel_edits_its_range(cx: &mut TestAppContext) {
    let (window, view) = open(cx);
    step(cx, window, |window, cx| show(&view, 2, window, cx));
    step(cx, window, |window, cx| {
        assert_eq!(view.read(cx).count(), 100, "1 to 100 by default");
        window.click("numbers-to", cx);
        window.press("secondary-a", cx);
        window.input("10", cx);
    });
    step(cx, window, |window, cx| {
        assert_eq!(view.read(cx).count(), 10);
        click_text(window, cx, "Hex");
    });
    step(cx, window, |_, cx| assert_eq!(view.read(cx).payloads("").last().map(String::as_str), Some("a"), "ten in hex"));
}

#[gpui_kit::test]
fn case_substitution_follows_its_ticks(cx: &mut TestAppContext) {
    let (window, view) = open(cx);
    step(cx, window, |window, cx| {
        show(&view, 7, window, cx);
        view.read(cx).set_base(vec!["Admin".to_string()]);
    });
    let before = step(cx, window, |window, cx| {
        let before = view.read(cx).payloads("");
        click_text(window, cx, "To upper case");
        before
    });
    step(cx, window, |_, cx| {
        let after = view.read(cx).payloads("");
        assert!(!before.contains(&"ADMIN".to_string()) && after.contains(&"ADMIN".to_string()), "{before:?} then {after:?}");
    });
}
