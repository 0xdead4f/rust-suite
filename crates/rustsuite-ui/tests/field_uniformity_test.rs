//! Text inputs keep one shape, so the fields of a page start and end at the same places.

use gpui_kit::component::input::InputState;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{AnyElement, App, AppContext, Bounds, Context, Entity, IntoElement, ParentElement, Pixels, Render, Styled, TestAppContext, Window, div, px, size};
use rustsuite_ui::testing;
use rustsuite_ui::ui::{self, FormRow};

type Layout = fn(&[Entity<InputState>], &App) -> AnyElement;

struct Page {
    fields: Vec<Entity<InputState>>,
    layout: Layout,
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().w(px(600.)).h(px(200.)).child((self.layout)(&self.fields, cx))
    }
}

/// The bounds of the inputs "a", "b" and "c", and every text drawn.
fn lay_out(cx: &mut TestAppContext, layout: Layout) -> (Vec<Bounds<Pixels>>, Vec<String>) {
    let (window, _) = testing::open(cx, size(px(600.), px(200.)), |window, cx| {
        let fields = vec![cx.new(|cx| ui::field_state("", window, cx)), cx.new(|cx| ui::password_state("", window, cx)), cx.new(|cx| ui::field_state("8080", window, cx))];
        cx.new(|_| Page { fields, layout })
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let bounds = ["a", "b", "c"].iter().filter_map(|id| window.try_find(*id)).map(|s| s.bounds()).collect();
        let texts = gpui_kit::base::test_support::texts(window).iter().map(|t| t.text().to_string()).collect();
        (bounds, texts)
    })
    .expect("lay out the page")
}

#[gpui_kit::test]
fn a_plain_field_is_the_standard_width(cx: &mut TestAppContext) {
    assert_eq!(ui::FIELD_COLUMNS, 24, "the standard width");
    let (b, _) = lay_out(cx, |f, cx| {
        let w = px(ui::columns_width(ui::FIELD_COLUMNS, cx));
        div().flex().flex_col().child(div().w(w).child(ui::field(&f[0]).id("a"))).child(div().w(w).child(ui::field(&f[1]).id("b"))).into_any_element()
    });
    assert_eq!(b.len(), 2);
    assert_eq!(b[0].size, b[1].size, "a password field matches a text field");
}

#[gpui_kit::test]
fn a_number_field_is_narrow_and_keeps_its_own_width(cx: &mut TestAppContext) {
    let (b, texts) = lay_out(cx, |f, cx| ui::form(vec![FormRow::natural("Port:", ui::short_field(&f[2], cx).id("c"))], cx).into_any_element());
    assert_eq!(b.len(), 1);
    assert_eq!(b[0].size.width, px(64.), "the narrow width");
    assert!(texts.iter().any(|t| t == "Port:"), "the row has a label and a field: {texts:?}");
}

#[gpui_kit::test]
fn every_field_in_a_form_starts_at_the_same_place(cx: &mut TestAppContext) {
    let (b, _) = lay_out(cx, |f, cx| {
        let rows =
            vec![FormRow::new("Short:", ui::field(&f[0]).id("a")), FormRow::new("A much longer label:", ui::field(&f[1]).id("b")), FormRow::new("Mid:", ui::field(&f[2]).id("c"))];
        ui::form(rows, cx).into_any_element()
    });
    assert_eq!(b.len(), 3);
    assert_eq!(b[0].origin.x, b[1].origin.x, "two fields start at different places");
    assert_eq!(b[1].origin.x, b[2].origin.x, "two fields start at different places");
}

#[gpui_kit::test]
fn every_stretched_field_in_a_form_ends_at_the_same_place(cx: &mut TestAppContext) {
    let (b, _) = lay_out(cx, |f, cx| {
        let rows = vec![FormRow::new("Short:", ui::field(&f[0]).id("a")), FormRow::new("A much longer label:", ui::field(&f[1]).id("b"))];
        ui::form(rows, cx).into_any_element()
    });
    assert_eq!(b.len(), 2);
    assert_eq!(b[0].right(), b[1].right(), "two fields end at different places");
}

#[gpui_kit::test]
fn a_full_width_row_does_not_disturb_the_field_column(cx: &mut TestAppContext) {
    let (b, _) = lay_out(cx, |f, cx| {
        let rows =
            vec![FormRow::spanning(ui::label("A choice that owns its row")), FormRow::new("File:", ui::field(&f[0]).id("a")), FormRow::new("Password:", ui::field(&f[1]).id("b"))];
        ui::form(rows, cx).into_any_element()
    });
    assert_eq!(b.len(), 2);
    assert_eq!(b[0].origin.x, b[1].origin.x, "the fields drifted apart");
    assert_eq!(b[0].size.width, b[1].size.width, "the fields are different widths");
}
