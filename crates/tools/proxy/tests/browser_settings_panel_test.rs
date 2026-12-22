mod common;

use common::{act, click, has, shown, suite};
// Not `gpui_kit::*`: its `test` would shadow `#[test]`.
use gpui_kit::{TestAppContext, px, size};
use rustsuite_core::proxy::BrowserFlags;
use rustsuite_proxy::browser_settings_panel::browser_settings_panel;
use rustsuite_ui::testing;

#[gpui_kit::test]
fn the_relax_switch_starts_on_and_is_stored(cx: &mut TestAppContext) {
    let (ctx, _server) = suite();
    let s = ctx.settings().clone();
    let c = ctx.clone();
    let (w, _) = testing::open(cx, size(px(1000.), px(700.)), move |_, cx| browser_settings_panel(&c, cx));
    act(cx, w, |window, cx| {
        for t in ["Testing browser", "Launching", "Relax browser security while testing"] {
            assert!(has(window, cx, t), "{t:?} is missing from {:?}", shown(window, cx));
        }
    });
    act(cx, w, |window, cx| click(window, cx, "Relax browser security while testing", 0));
    assert!(!s.get_bool(BrowserFlags::RELAX_KEY, true), "it was on, so the click turned it off");
    act(cx, w, |window, cx| click(window, cx, "Relax browser security while testing", 0));
    assert!(s.get_bool(BrowserFlags::RELAX_KEY, false));
}
