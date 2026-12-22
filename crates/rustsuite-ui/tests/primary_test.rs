//! Linux's PRIMARY selection: what a field selects goes there, a middle click pastes it.
#![cfg(target_os = "linux")]

use std::time::Duration;

use gpui_kit::component::input::InputState;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Context, Entity, IntoElement, Modifiers, MouseButton, MouseDownEvent, ParentElement as _, PlatformInput, Render, Styled as _, TestAppContext,
    Window, div, px, size,
};
use rustsuite_ui::{testing, ui};

struct Form([Entity<InputState>; 3]);

impl Render for Form {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().flex().flex_col().children(self.0.iter().map(ui::field))
    }
}

fn primary(cx: &mut TestAppContext) -> Option<String> {
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    cx.read(|cx| cx.read_from_primary()).and_then(|c| c.text())
}

fn select(cx: &mut TestAppContext, window: AnyWindowHandle, field: &Entity<InputState>, range: std::ops::Range<usize>) {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        field.update(cx, |s, cx| {
            s.focus(window, cx);
            s.set_selected_range(range, cx);
        });
    })
    .expect("open");
}

#[gpui_kit::test]
fn a_selection_goes_to_primary_and_a_middle_click_pastes_it(cx: &mut TestAppContext) {
    let (window, form) = testing::open(cx, size(px(400.), px(200.)), |window, cx| {
        let fields = [cx.new(|cx| ui::field_state("alpha beta", window, cx)), cx.new(|cx| ui::field_state("x", window, cx)), cx.new(|cx| ui::password_state("secret", window, cx))];
        cx.new(|_| Form(fields))
    });
    let [a, b, password] = form.read_with(cx, |f, _| f.0.clone());
    select(cx, window, &a, 6..10);
    assert_eq!(primary(cx).as_deref(), Some("beta"));
    select(cx, window, &password, 0..6);
    assert_eq!(primary(cx).as_deref(), Some("beta"), "a password stays out of PRIMARY");

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let position = b.read(cx).input_bounds().center();
        window.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent { button: MouseButton::Middle, position, modifiers: Modifiers::default(), click_count: 1, first_mouse: false }),
            cx,
        );
    })
    .expect("open");
    cx.run_until_parked();
    assert_eq!(b.read_with(cx, |s, _| s.value()), "xbeta", "pasted where pressed, past the text");
    assert_eq!(a.read_with(cx, |s, _| s.value()), "alpha beta");
}
