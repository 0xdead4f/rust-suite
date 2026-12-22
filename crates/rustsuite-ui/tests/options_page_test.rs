//! `OptionsPage::set_extra_top` lowers a section and keeps its own padding.

use gpui_kit::test::TestWindowExt;
use gpui_kit::{AppContext, TestAppContext, px, size};
use rustsuite_ui::options_page::{OptionsPage, Part};
use rustsuite_ui::testing;

/// The y of `text` in a page of two sections, the second `extra` lower.
fn title_y(cx: &mut TestAppContext, extra: f32, text: &str) -> f32 {
    let (window, _) = testing::open(cx, size(px(600.), px(500.)), |_, cx| {
        cx.new(|_| {
            let mut page = OptionsPage::new("page");
            page.section_full("First", Some("One"), None, None, vec![Part::text("Body one")]);
            let second = page.section_full("Second", Some("Two"), None, None, vec![Part::text("Body two")]);
            page.set_extra_top(second, extra);
            page
        })
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        gpui_kit::base::test_support::texts(window).iter().find(|t| t.text() == text).map(|t| t.bounds().origin.y.as_f32()).expect("drawn")
    })
    .expect("the window is open")
}

#[gpui_kit::test]
fn extra_top_lowers_the_section_by_that_much(cx: &mut TestAppContext) {
    let plain = title_y(cx, 0.0, "Second");
    let lowered = title_y(cx, 4.0, "Second");
    assert_eq!(lowered - plain, 4.0, "4px lower");
    assert_eq!(title_y(cx, 4.0, "First"), title_y(cx, 0.0, "First"), "the section above stays");
}
