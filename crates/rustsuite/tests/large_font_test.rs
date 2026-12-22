//! At a large font the Display page draws nothing over its neighbour.

use gpui_kit::base::test_support::{snapshots, texts};
use gpui_kit::test::TestWindowExt;
use gpui_kit::{AppContext, TestAppContext, px, size};
use rustsuite::settings::interface_pages;
use rustsuite_core::core::{Settings, SuiteContext};
use rustsuite_ui::{testing, ui};

#[gpui_kit::test]
fn at_22px_the_display_page_draws_nothing_over_its_neighbour(cx: &mut TestAppContext) {
    // SAFETY: this is the binary's only test, and nothing has read the environment yet.
    unsafe {
        std::env::set_var("RUSTSUITE_FONT_SIZE", "22");
        std::env::set_var("RUSTSUITE_SCALE", "1");
    }
    assert_eq!(ui::font_size(), 22.0);
    let _ = Settings::in_memory();
    let ctx = SuiteContext::new();
    let (window, _) = testing::open(cx, size(px(1425.), px(2600.)), |window, cx| interface_pages::display(&ctx, window, cx));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let shapes = snapshots(window);
        let marks: Vec<_> = shapes.iter().filter(|s| s.path().last().is_some_and(|p| p.to_string().starts_with("block-"))).map(|s| s.bounds()).collect();
        let helps: Vec<_> = shapes.iter().filter(|s| s.path().last().is_some_and(|p| p.to_string() == "section-help")).map(|s| s.bounds()).collect();
        assert!(!marks.is_empty() && !helps.is_empty());
        for h in &helps {
            assert!(marks.iter().all(|m| !h.intersects(m)), "a help mark {h:?} under a section's gear {marks:?}");
        }
        let theme = texts(window).iter().find(|t| t.text() == "Theme:").expect("the theme caption").bounds();
        let light = shapes.iter().find(|s| s.path().last().is_some_and(|p| p.to_string() == "theme-light")).expect("the Light radio").bounds();
        assert!(theme.right() <= light.left(), "Theme: {theme:?} runs into Light {light:?}");
    })
    .expect("the window is open");
}
