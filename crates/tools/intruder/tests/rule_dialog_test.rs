use std::sync::Arc;

use gpui_kit::test::TestWindowExt;
// Not `gpui_kit::*`: its `test` would shadow `#[test]`.
use gpui_kit::{AnyWindowHandle, AppContext, Entity, TestAppContext, point, px, size};
use parking_lot::Mutex;
use rustsuite_core::intruder::{self as model, Rule, RuleKind};
use rustsuite_intruder::PayloadProcessor;
use rustsuite_ui::testing;

type Set = Arc<Mutex<model::PayloadSet>>;

fn open(cx: &mut TestAppContext, rules: Vec<Rule>) -> (AnyWindowHandle, Entity<PayloadProcessor>, Set) {
    let mut set = model::PayloadSet::new();
    set.processor.rules = rules;
    let set = Arc::new(Mutex::new(set));
    let shared = set.clone();
    let (window, view) = testing::open(cx, size(px(900.), px(700.)), move |window, cx| cx.new(|cx| PayloadProcessor::new(shared, window, cx)));
    (window, view, set)
}

fn texts(window: &mut gpui_kit::Window, cx: &mut gpui_kit::App) -> Vec<String> {
    window.render_frame(cx);
    gpui_kit::base::test_support::texts(window).iter().map(|t| t.text().to_string()).collect()
}

fn click_text(window: &mut gpui_kit::Window, cx: &mut gpui_kit::App, text: &str) {
    window.render_frame(cx);
    let t = gpui_kit::base::test_support::texts(window).into_iter().find(|t| t.text() == text).unwrap_or_else(|| panic!("no text {text:?}"));
    let b = t.bounds();
    let at = point(b.origin.x + b.size.width / 2., b.origin.y + b.size.height / 2.);
    window.drag(at, at, cx);
}

fn prefix(a: &str, enabled: bool) -> Rule {
    let mut r = Rule::new(RuleKind::Prefix);
    r.a = a.to_string();
    r.enabled = enabled;
    r
}

fn step<R>(cx: &mut TestAppContext, window: AnyWindowHandle, f: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App) -> R) -> R {
    cx.update_window(window, |_, window, cx| f(window, cx)).unwrap()
}

fn click(cx: &mut TestAppContext, window: AnyWindowHandle, labels: &[&str]) {
    for l in labels {
        step(cx, window, |window, cx| click_text(window, cx, l));
    }
}

fn dialog_open(cx: &mut TestAppContext, window: AnyWindowHandle) -> bool {
    step(cx, window, |window, cx| texts(window, cx).iter().any(|t| t == model::RuleDialog::GUIDANCE))
}

#[gpui_kit::test]
fn ok_waits_for_a_rule_type(cx: &mut TestAppContext) {
    let (window, _, set) = open(cx, Vec::new());
    click(cx, window, &["Add"]);
    assert!(dialog_open(cx, window), "the rule window is open");
    click(cx, window, &["OK"]);
    assert!(dialog_open(cx, window), "the window stays open while no type is chosen");
    assert!(set.lock().processor.rules.is_empty(), "no rule without a type");
    click(cx, window, &["Cancel"]);
    assert!(!dialog_open(cx, window), "cancelled");
}

#[gpui_kit::test]
fn an_edited_rule_keeps_its_place(cx: &mut TestAppContext) {
    let (window, _, set) = open(cx, vec![prefix("pre-", true), prefix("other", false)]);
    click(cx, window, &["Add prefix: pre-", "Edit"]);
    assert!(dialog_open(cx, window));
    assert!(step(cx, window, |window, cx| texts(window, cx).iter().any(|t| t == "Prefix:")), "the prefix card");
    step(cx, window, |window, cx| {
        window.click(("rule-text", 0usize), cx);
        window.press("secondary-a", cx);
        window.input("new-", cx);
    });
    click(cx, window, &["OK"]);
    assert!(!dialog_open(cx, window), "closed by OK");
    let rules = set.lock().processor.rules.clone();
    assert_eq!(rules.len(), 2);
    assert_eq!((rules[0].kind, rules[0].a.as_str(), rules[0].enabled), (RuleKind::Prefix, "new-", true));
    assert_eq!(rules[1].a, "other", "the other rule is untouched");
    assert!(step(cx, window, |window, cx| texts(window, cx).iter().any(|t| t == "Add prefix: new-")));
}

#[gpui_kit::test]
fn the_enabled_title_switches_every_rule(cx: &mut TestAppContext) {
    let (window, _, set) = open(cx, vec![prefix("a", true), prefix("b", false)]);
    click(cx, window, &["Enabled"]);
    assert!(set.lock().processor.rules.iter().all(|r| r.enabled), "all on");
    click(cx, window, &["Enabled"]);
    assert!(set.lock().processor.rules.iter().all(|r| !r.enabled), "all off");
}

#[gpui_kit::test]
fn up_down_and_remove_work_on_the_selected_rule(cx: &mut TestAppContext) {
    let (window, _, set) = open(cx, vec![prefix("a", true), prefix("b", true), prefix("c", true)]);
    let order = |set: &Set| set.lock().processor.rules.iter().map(|r| r.a.clone()).collect::<Vec<_>>();
    click(cx, window, &["Add prefix: c", "Up"]);
    assert_eq!(order(&set), ["a", "c", "b"]);
    click(cx, window, &["Up"]);
    assert_eq!(order(&set), ["c", "a", "b"], "still selected after a move");
    click(cx, window, &["Down"]);
    assert_eq!(order(&set), ["a", "c", "b"]);
    click(cx, window, &["Remove"]);
    assert_eq!(order(&set), ["a", "b"]);
    click(cx, window, &["Remove"]);
    assert_eq!(order(&set), ["a", "b"], "nothing selected after a remove");
}
