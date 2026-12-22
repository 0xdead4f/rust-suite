//! What one resource pool panel captures, another applies.

use gpui_kit::{AppContext, TestAppContext, px, size};
use rustsuite_ui::resource_pool_panel::ResourcePoolPanel;
use rustsuite_ui::testing;

#[gpui_kit::test]
fn a_new_pools_form_round_trips(cx: &mut TestAppContext) {
    let (window, from) = testing::open(cx, size(px(700.), px(600.)), |window, cx| cx.new(|cx| ResourcePoolPanel::new("attack", window, cx)));
    cx.update_window(window, |_, window, cx| {
        let to = cx.new(|cx| ResourcePoolPanel::new("attack", window, cx));
        let fresh = from.read(cx).capture(cx);
        assert_eq!(fresh["existing"], "true", "an existing pool is chosen at first");
        assert_eq!(fresh["mode"], "fixed");
        let mut state = fresh.clone();
        for (k, v) in [
            ("existing", "false"),
            ("name", "slow"),
            ("limit", "true"),
            ("concurrent", "3"),
            ("delay", "true"),
            ("delayMs", "250"),
            ("mode", "random"),
            ("other", "true"),
            ("otherCodes", "418"),
        ] {
            state.insert(k.to_string(), v.to_string());
        }
        from.update(cx, |p, cx| p.apply(&state, window, cx));
        assert_eq!(from.read(cx).capture(cx), state, "applied as captured");
        assert_eq!(from.read(cx).concurrency(cx), 3, "the new pool's limit is the one in force");
        let copied = from.read(cx).capture(cx);
        to.update(cx, |p, cx| p.apply(&copied, window, cx));
        assert_eq!(to.read(cx).capture(cx), copied, "carried to another panel");
        let mut partial = std::collections::BTreeMap::new();
        partial.insert("mode".to_string(), "increment".to_string());
        to.update(cx, |p, cx| p.apply(&partial, window, cx));
        let after = to.read(cx).capture(cx);
        assert_eq!((after["mode"].as_str(), after["name"].as_str()), ("increment", "slow"), "a key left out leaves its control alone");
    })
    .unwrap();
}
