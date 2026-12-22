//! Settings > User interface > Hotkeys.

use std::sync::{Arc, Mutex, MutexGuard};

use gpui_kit::test::{ClickOptions, TestWindowExt};
// Not `gpui_kit::*`: its `test` would shadow the built-in `#[test]`.
use gpui_kit::{
    AnyWindowHandle, AppContext, Context, Entity, InteractiveElement, IntoElement, ParentElement, Render, Styled, TestAppContext, TestSupportExt, Window, div, point, px, size,
};
use rustsuite::settings::hotkeys_page::{self, store_hotkey};
use rustsuite_core::core::{Settings, SuiteContext};
use rustsuite_core::ui::{Hotkeys, HotkeysAction};
use rustsuite_ui::settings::settings_page::{SettingsPage, clear_prefix};
use rustsuite_ui::testing;

/// The in-memory settings are one store for the process: the cases take turns.
static TURN: Mutex<()> = Mutex::new(());

fn turn() -> MutexGuard<'static, ()> {
    TURN.lock().unwrap_or_else(|e| e.into_inner())
}

fn action(name: &str) -> &'static HotkeysAction {
    Hotkeys::ACTIONS.iter().find(|a| a.name == name).expect("an action")
}

/// The page, filling a window whose whole area can be clicked.
struct Host(Entity<SettingsPage>);

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().id("host").test_support().size_full().child(self.0.clone())
    }
}

fn page(cx: &mut TestAppContext) -> (AnyWindowHandle, Arc<Settings>, Entity<SettingsPage>) {
    let _ = Settings::in_memory();
    let ctx = SuiteContext::new();
    let s = ctx.settings().clone();
    clear_prefix(&s, "hotkey.");
    let (window, host) = testing::open(cx, size(px(1100.), px(800.)), move |window, cx| {
        let page = hotkeys_page::hotkeys(&ctx, window, cx);
        cx.new(|_| Host(page))
    });
    cx.run_until_parked();
    let page = cx.update(|cx| host.read(cx).0.clone());
    (window, s, page)
}

fn in_window<R>(cx: &mut TestAppContext, window: AnyWindowHandle, f: impl FnOnce(&mut Window, &mut gpui_kit::App) -> R) -> R {
    let r = cx.update_window(window, |_, window, cx| f(window, cx)).expect("the window is open");
    cx.run_until_parked();
    r
}

/// With its middle.
fn texts(cx: &mut TestAppContext, window: AnyWindowHandle) -> Vec<(String, f32, f32)> {
    in_window(cx, window, |window, cx| {
        window.render_frame(cx);
        gpui_kit::base::test_support::texts(window)
            .iter()
            .map(|t| {
                let b = t.bounds();
                (t.text().to_string(), b.origin.x.as_f32() + b.size.width.as_f32() / 2.0, b.origin.y.as_f32() + b.size.height.as_f32() / 2.0)
            })
            .collect()
    })
}

fn fills(cx: &mut TestAppContext, window: AnyWindowHandle) -> Vec<bool> {
    in_window(cx, window, |window, _| {
        let n = (0usize..).take_while(|&i| window.try_find(("hotkey-row", i)).is_some()).count();
        (0..n).map(|i| window.within(("hotkey-row", i)).try_find("row-fill").is_some()).collect()
    })
}

fn rows_filled(cx: &mut TestAppContext, window: AnyWindowHandle, selected: Option<usize>) -> Vec<bool> {
    let n = fills(cx, window).len();
    (0..n).map(|i| i % 2 == 1 || Some(i) == selected).collect()
}

fn has(cx: &mut TestAppContext, window: AnyWindowHandle, text: &str) -> bool {
    texts(cx, window).iter().any(|(t, ..)| t == text)
}

/// The topmost one drawn.
fn click_text(cx: &mut TestAppContext, window: AnyWindowHandle, text: &str, count: usize) {
    let (_, x, y) = texts(cx, window).into_iter().filter(|(t, ..)| t == text).min_by(|a, b| a.2.total_cmp(&b.2)).unwrap_or_else(|| panic!("no text {text}"));
    in_window(cx, window, |window, cx| window.click_with_options("host", ClickOptions::new().with_offset(point(px(x), px(y))).with_count(count), cx));
}

fn press(cx: &mut TestAppContext, window: AnyWindowHandle, key: &str) {
    in_window(cx, window, |window, cx| window.press(key, cx));
}

fn search(cx: &mut TestAppContext, window: AnyWindowHandle, text: &str) {
    in_window(cx, window, |window, cx| {
        window.click("hotkeys-search", cx);
        window.input(text, cx);
    });
}

fn capture(cx: &mut TestAppContext, window: AnyWindowHandle) -> Option<String> {
    let field = in_window(cx, window, |window, cx| {
        window.render_frame(cx);
        window.try_find("hotkey-capture").map(|f| f.bounds())
    })?;
    let inside = |x: f32, y: f32| field.contains(&point(px(x), px(y)));
    Some(texts(cx, window).into_iter().find(|(_, x, y)| inside(*x, *y)).map(|(t, ..)| t).unwrap_or_default())
}

#[test]
fn ok_stores_one_key_for_one_action_and_the_default_as_no_setting() {
    let _turn = turn();
    let s = Settings::in_memory();
    clear_prefix(&s, "hotkey.");
    let (repeater, intruder) = (action("Send to Repeater"), action("Send to Intruder"));
    store_hotkey(&s, intruder, " Ctrl+R ");
    assert_eq!(s.get("hotkey.Send to Intruder", "unset"), "Ctrl+R", "stripped");
    assert_eq!(s.get("hotkey.Send to Repeater", "unset"), "", "the action that had it is unbound");
    assert_eq!(Hotkeys::bound(Some(&s), "ctrl+r").map(|a| a.name), Some("Send to Intruder"));
    store_hotkey(&s, repeater, "Ctrl+R");
    assert_eq!(s.get("hotkey.Send to Repeater", "unset"), "unset", "its own default is no setting at all");
    assert_eq!(s.get("hotkey.Send to Intruder", "unset"), "", "and the other gives it up");
    store_hotkey(&s, intruder, "");
    assert_eq!(s.get("hotkey.Send to Intruder", "unset"), "", "no hotkey overrides the default");
    assert_eq!(s.get("hotkey.Send to Repeater", "unset"), "unset", "an empty choice takes nothing from anyone");
    store_hotkey(&s, intruder, "Ctrl+I");
    assert_eq!(s.get("hotkey.Send to Intruder", "unset"), "unset");
    clear_prefix(&s, "hotkey.");
}

#[gpui_kit::test]
fn a_double_click_asks_for_the_hotkey_and_ok_stores_it(cx: &mut TestAppContext) {
    let _turn = turn();
    let (window, s, _) = page(cx);
    assert!(has(
        cx,
        window,
        "Select an action and double-click it to change its hotkey. All hotkeys must use the Control key (or the Command key on a Mac), and may also use modifiers such as Shift."
    ));
    search(cx, window, "send to");
    click_text(cx, window, "Send to Intruder", 2);
    assert!(has(cx, window, "Edit hotkey"), "the dialog");
    assert!(has(cx, window, "Press the new hotkey for \"Send to Intruder\":"));
    assert_eq!(capture(cx, window).as_deref(), Some("Ctrl+I"), "the field starts at the current hotkey");
    let focused = in_window(cx, window, |window, _| window.find("hotkey-capture").focused());
    assert_eq!(focused, Some(true), "the field has the focus");

    press(cx, window, "ctrl-shift-y");
    assert_eq!(capture(cx, window).as_deref(), Some("Ctrl+Shift+Y"));
    press(cx, window, "enter");
    assert!(capture(cx, window).is_none(), "Enter is OK");
    assert_eq!(s.get("hotkey.Send to Intruder", "unset"), "Ctrl+Shift+Y", "stored");
    assert!(has(cx, window, "Ctrl+Shift+Y"), "and the table shows it");

    // Escape is Cancel: nothing is stored.
    click_text(cx, window, "Send to Intruder", 2);
    press(cx, window, "ctrl-u");
    assert_eq!(capture(cx, window).as_deref(), Some("Ctrl+U"));
    press(cx, window, "escape");
    assert!(capture(cx, window).is_none());
    assert_eq!(s.get("hotkey.Send to Intruder", "unset"), "Ctrl+Shift+Y", "unchanged");
    clear_prefix(&s, "hotkey.");
}

#[gpui_kit::test]
fn a_key_another_action_holds_is_named_and_taken_from_it(cx: &mut TestAppContext) {
    let _turn = turn();
    let (window, s, _) = page(cx);
    search(cx, window, "send to");
    click_text(cx, window, "Send to Intruder", 2);
    press(cx, window, "ctrl-r");
    assert_eq!(capture(cx, window).as_deref(), Some("Ctrl+R"));
    assert!(has(cx, window, "Already assigned to \"Send to Repeater\", which will be unassigned."));
    press(cx, window, "r");
    assert!(has(cx, window, "A hotkey must use the Control key."), "a key without Control");
    assert_eq!(capture(cx, window).as_deref(), Some("Ctrl+R"), "and the field keeps its hotkey");
    press(cx, window, "enter");
    assert_eq!(s.get("hotkey.Send to Intruder", "unset"), "Ctrl+R");
    assert_eq!(s.get("hotkey.Send to Repeater", "unset"), "", "Send to Repeater has no hotkey now");
    assert_eq!(texts(cx, window).iter().filter(|(t, ..)| t == "Ctrl+R").count(), 1, "one row shows Ctrl+R");
    clear_prefix(&s, "hotkey.");
}

#[gpui_kit::test]
fn clear_unbinds_and_reset_to_default_forgets_the_setting(cx: &mut TestAppContext) {
    let _turn = turn();
    let (window, s, _) = page(cx);
    search(cx, window, "send to");
    click_text(cx, window, "Send to Repeater", 2);
    click_text(cx, window, "Clear", 1);
    assert_eq!(capture(cx, window).as_deref(), Some(""));
    let focused = in_window(cx, window, |window, _| window.find("hotkey-capture").focused());
    assert_eq!(focused, Some(true), "the focus goes back to the field");
    press(cx, window, "enter");
    assert_eq!(s.get("hotkey.Send to Repeater", "unset"), "", "no hotkey, over the default");
    assert!(!has(cx, window, "Ctrl+R"));

    click_text(cx, window, "Send to Repeater", 2);
    click_text(cx, window, "Reset to default", 1);
    assert_eq!(capture(cx, window).as_deref(), Some("Ctrl+R"));
    press(cx, window, "enter");
    assert_eq!(s.get("hotkey.Send to Repeater", "unset"), "unset", "the default is no setting");
    assert!(has(cx, window, "Ctrl+R"));
    clear_prefix(&s, "hotkey.");
}

#[gpui_kit::test]
fn enter_on_the_table_edits_the_action_selected(cx: &mut TestAppContext) {
    let _turn = turn();
    let (window, s, _) = page(cx);
    search(cx, window, "send to");
    click_text(cx, window, "Send to Intruder", 1);
    assert!(!has(cx, window, "Edit hotkey"), "one click only selects");
    // The fill is a layer of its own, so the pointer's hover shade cannot hide it.
    in_window(cx, window, |window, cx| window.click(("hotkey-row", 0usize), cx));
    assert_eq!(fills(cx, window), rows_filled(cx, window, Some(0)));
    press(cx, window, "escape");
    assert_eq!(fills(cx, window), rows_filled(cx, window, None));
    click_text(cx, window, "Send to Intruder", 1);
    press(cx, window, "enter");
    assert!(has(cx, window, "Press the new hotkey for \"Send to Intruder\":"));
    press(cx, window, "ctrl-shift-o");
    press(cx, window, "enter");
    assert_eq!(s.get("hotkey.Send to Intruder", "unset"), "Ctrl+Shift+O");
    clear_prefix(&s, "hotkey.");
}

#[gpui_kit::test]
fn the_search_filters_by_name_category_or_hotkey_and_restore_brings_back_the_defaults(cx: &mut TestAppContext) {
    let _turn = turn();
    let (window, _, _) = page(cx);
    search(cx, window, "SCOPE");
    let drawn = texts(cx, window);
    for a in Hotkeys::ACTIONS.iter().filter(|a| a.category == "Scope") {
        assert!(drawn.iter().any(|(t, ..)| t == a.name), "{} is listed", a.name);
    }
    assert!(!drawn.iter().any(|(t, ..)| t == "Send to Repeater"), "an action of another category is not");

    let (window, s, page) = self::page(cx);
    s.set("hotkey.Send to Repeater", "Ctrl+Shift+D");
    search(cx, window, "shift+d");
    assert!(has(cx, window, "Send to Repeater"), "by its hotkey");
    in_window(cx, window, |window, cx| page.update(cx, |p, cx| p.restore_all(window, cx)));
    assert_eq!(s.get("hotkey.Send to Repeater", "unset"), "unset", "Restore defaults forgets every hotkey set");
    clear_prefix(&s, "hotkey.");
}
