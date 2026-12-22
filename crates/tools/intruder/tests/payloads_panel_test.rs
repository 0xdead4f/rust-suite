use std::collections::BTreeMap;

use gpui_kit::test::TestWindowExt;
// Not `gpui_kit::*`: its `test` would shadow `#[test]`.
use gpui_kit::{AnyWindowHandle, AppContext, Entity, TestAppContext, Window, px, size};
use rustsuite_core::intruder::AttackType;
use rustsuite_intruder::PayloadsPanel;
use rustsuite_ui::testing;

fn open(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<PayloadsPanel>) {
    testing::open(cx, size(px(600.), px(900.)), |window, cx| cx.new(|cx| PayloadsPanel::new(window, cx)))
}

fn texts(window: &mut Window, cx: &mut gpui_kit::App) -> Vec<String> {
    window.render_frame(cx);
    gpui_kit::base::test_support::texts(window).iter().map(|t| t.text().to_string()).collect()
}

fn list(set: usize, items: &[&str]) -> BTreeMap<String, String> {
    let mut m = BTreeMap::new();
    m.insert(format!("{set}/list"), items.len().to_string());
    for (i, s) in items.iter().enumerate() {
        m.insert(format!("{set}/list/{i}"), s.to_string());
    }
    m
}

#[gpui_kit::test]
fn the_sets_follow_the_attack_type_and_positions(cx: &mut TestAppContext) {
    let (window, view) = open(cx);
    cx.update_window(window, |_, window, cx| {
        assert_eq!(view.read(cx).active_sets().len(), 1);
        let shown = texts(window, cx);
        assert!(["Payload position:", "Payload type:", "Payload count:", "Request count:"].iter().all(|l| shown.iter().any(|t| t == l)), "{shown:?}");
        view.update(cx, |v, cx| v.set_attack(AttackType::ClusterBomb, 3, window, cx));
        assert_eq!(view.read(cx).active_sets().len(), 3, "a set per position");
        view.update(cx, |v, cx| v.select_set(2, window, cx));
        assert_eq!(view.read(cx).capture(cx)["set"], "2");
        view.update(cx, |v, cx| v.set_attack(AttackType::Pitchfork, 2, window, cx));
        assert_eq!(view.read(cx).active_sets().len(), 2);
        assert_eq!(view.read(cx).capture(cx)["set"], "1", "the choice is kept within the new range");
        view.update(cx, |v, cx| v.set_attack(AttackType::Sniper, 3, window, cx));
        assert_eq!(view.read(cx).active_sets().len(), 1, "one set for every position");
        assert_eq!(view.read(cx).capture(cx)["set"], "0");
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_counts_are_the_set_on_screens(cx: &mut TestAppContext) {
    let (window, view) = open(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |v, cx| {
            v.set_attack(AttackType::Sniper, 2, window, cx);
            v.apply(&list(0, &["a", "b", "c"]), window, cx);
        });
        let shown = texts(window, cx);
        assert!(shown.iter().any(|t| t == "3") && shown.iter().any(|t| t == "6"), "{shown:?}");

        view.update(cx, |v, cx| {
            v.set_attack(AttackType::ClusterBomb, 2, window, cx);
            v.apply(&list(1, &["x", "y"]), window, cx);
            v.select_set(1, window, cx);
        });
        assert_eq!(view.read(cx).capture(cx)["set"], "1", "the second set is chosen");
        let shown = texts(window, cx);
        assert!(shown.iter().any(|t| t == "2") && shown.iter().any(|t| t == "6"), "{shown:?}");
        assert!(view.read(cx).active_sets()[1].read(cx).payloads("") == vec!["x".to_string(), "y".to_string()]);

        view.update(cx, |v, cx| v.set_attack(AttackType::ClusterBomb, 0, window, cx));
        let shown = texts(window, cx);
        assert!(shown.windows(2).any(|w| w == ["Payload count:", "2"]), "{shown:?}");
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_configuration_round_trips(cx: &mut TestAppContext) {
    let (window, view) = open(cx);
    let (window2, other) = open(cx);
    let taken = cx
        .update_window(window, |_, window, cx| {
            view.update(cx, |v, cx| {
                v.set_attack(AttackType::Pitchfork, 2, window, cx);
                let mut m = list(0, &["one", "two"]);
                m.insert("1/type".into(), "2".into());
                m.insert("1/numbers/to".into(), "5".into());
                m.insert("0/rule".into(), "1".into());
                m.insert("0/rule/0/kind".into(), "Add suffix".into());
                m.insert("0/rule/0/a".into(), "!".into());
                v.apply(&m, window, cx);
            });
            let sets = view.read(cx).active_sets();
            assert_eq!(sets[0].read(cx).payloads(""), vec!["one!".to_string(), "two!".to_string()], "the rule is applied");
            assert_eq!(sets[1].read(cx).count(), 5, "numbers 1 to 5");
            view.read(cx).capture(cx)
        })
        .unwrap();
    cx.update_window(window2, |_, window, cx| {
        other.update(cx, |v, cx| {
            v.set_attack(AttackType::Pitchfork, 2, window, cx);
            v.apply(&taken, window, cx);
        });
        assert_eq!(other.read(cx).capture(cx), taken);
    })
    .unwrap();
}
