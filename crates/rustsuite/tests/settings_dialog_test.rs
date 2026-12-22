//! The Settings window and its built-in pages.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard, Once};
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt;
// Not `gpui_kit::*`: its `test` would shadow the built-in `#[test]`.
use gpui_kit::{AnyWindowHandle, AppContext, Entity, TestAppContext, Window, point, px, size};
use rustsuite::settings::settings_dialog::{self, BuiltList, SettingsDialog};
use rustsuite_core::core::{Launch, Settings, SuiteContext};
use rustsuite_core::ui::MessageEditorModel;
use rustsuite_ui::{sections, testing};

/// The in-memory settings are one store for the process: tests that change them take turns.
static TURN: Mutex<()> = Mutex::new(());

fn turn() -> MutexGuard<'static, ()> {
    TURN.lock().unwrap_or_else(|e| e.into_inner())
}

const TREE: [&str; 31] = [
    "Tools",
    "Proxy",
    "Intruder",
    "Repeater",
    "Browser",
    "AI Agent",
    "Models",
    "Prompt",
    "Tools",
    "Subagents",
    "MCP",
    "Skills",
    "Project",
    "Scope",
    "Resource pools",
    "Automatic backup",
    "Logging",
    "Network",
    "Connections",
    "DNS",
    "TLS",
    "HTTP",
    "User interface",
    "Side panel",
    "Message editor",
    "Hotkeys",
    "Display",
    "Suite",
    "Temporary files location",
    "Startup behavior",
    "Shutdown behavior",
];

/// A themes folder of the run's own: the Display page never lists the user's themes.
fn themes() -> PathBuf {
    static ONCE: Once = Once::new();
    let dir = std::env::temp_dir().join(format!("rustsuite-settings-dialog-themes-{}", std::process::id()));
    ONCE.call_once(|| {
        std::fs::create_dir_all(&dir).expect("make the themes folder");
        // SAFETY: every test calls this first, through context().
        unsafe { std::env::set_var("RUSTSUITE_THEMES", &dir) };
    });
    dir
}

fn context() -> Arc<SuiteContext> {
    themes();
    let _ = Settings::in_memory();
    SuiteContext::new()
}

/// Tall enough for the whole tree and any page.
fn dialog(cx: &mut TestAppContext, ctx: &Arc<SuiteContext>, category: Option<&str>) -> (AnyWindowHandle, Entity<SettingsDialog>) {
    let built: BuiltList = Rc::default();
    let (ctx, category) = (ctx.clone(), category.map(str::to_string));
    let opened = testing::open(cx, size(px(1425.), px(2600.)), move |window, cx| cx.new(|cx| SettingsDialog::new(&ctx, built, category.as_deref(), window, cx)));
    cx.run_until_parked();
    opened
}

fn in_window<R>(cx: &mut TestAppContext, window: AnyWindowHandle, f: impl FnOnce(&mut Window, &mut gpui_kit::App) -> R) -> R {
    let r = cx.update_window(window, |_, window, cx| f(window, cx)).expect("the window is open");
    cx.run_until_parked();
    r
}

/// Text, left, top, width and height.
fn texts(cx: &mut TestAppContext, window: AnyWindowHandle) -> Vec<(String, f32, f32, f32, f32)> {
    in_window(cx, window, |window, cx| {
        window.render_frame(cx);
        gpui_kit::base::test_support::texts(window)
            .iter()
            .map(|t| {
                let b = t.bounds();
                (t.text().to_string(), b.origin.x.as_f32(), b.origin.y.as_f32(), b.size.width.as_f32(), b.size.height.as_f32())
            })
            .collect()
    })
}

fn left_width() -> f32 {
    rustsuite_core::ui::SettingsDialog::left_width(rustsuite_ui::ui::font_growth()) as f32
}

fn tree_rows(cx: &mut TestAppContext, window: AnyWindowHandle) -> Vec<(String, f32, f32)> {
    let top = 2.0 * rustsuite_ui::ui::tall(43.);
    let mut rows: Vec<(String, f32, f32)> =
        texts(cx, window).into_iter().filter(|(_, x, y, _, _)| *x < left_width() && *y > top).map(|(t, x, y, w, h)| (t, x + w / 2.0, y + h / 2.0)).collect();
    rows.sort_by(|a, b| a.2.total_cmp(&b.2));
    rows
}

fn click_row(cx: &mut TestAppContext, window: AnyWindowHandle, row: usize) {
    let (_, x, y) = tree_rows(cx, window).swap_remove(row);
    in_window(cx, window, |window, cx| window.click_at("settings-dialog", point(px(x), px(y)), cx));
}

/// On the left of the window (the tree) or on the right (the page), or anywhere.
fn click_text(cx: &mut TestAppContext, window: AnyWindowHandle, text: &str, left: Option<bool>) {
    let (_, x, y, w, h) = texts(cx, window)
        .into_iter()
        .filter(|(t, x, ..)| t == text && left.is_none_or(|l| (*x < left_width()) == l))
        .min_by(|a, b| a.2.total_cmp(&b.2))
        .unwrap_or_else(|| panic!("no text {text}"));
    in_window(cx, window, |window, cx| window.click_at("settings-dialog", point(px(x + w / 2.0), px(y + h / 2.0)), cx));
}

fn press(cx: &mut TestAppContext, window: AnyWindowHandle, key: &str) {
    in_window(cx, window, |window, cx| window.press(key, cx));
}

fn visible(cx: &mut TestAppContext, dialog: &Entity<SettingsDialog>) -> Vec<String> {
    cx.update(|cx| dialog.read(cx).tree().read(cx).visible().map(|s| s.to_string()).collect())
}

fn shown(cx: &mut TestAppContext, dialog: &Entity<SettingsDialog>) -> Option<String> {
    cx.update(|cx| dialog.read(cx).shown().map(str::to_string))
}

#[gpui_kit::test]
fn every_page_in_the_tree_builds(cx: &mut TestAppContext) {
    let ctx = context();
    let (window, _) = dialog(cx, &ctx, None);
    let failures = in_window(cx, window, |window, cx| settings_dialog::build_every_page(&ctx, window, cx));
    assert_eq!(failures.join("\n    "), "", "pages that threw on the way open");
}

#[gpui_kit::test]
fn a_page_is_built_fresh_each_time_it_is_shown(cx: &mut TestAppContext) {
    // The window releases its panes when it closes, so a second open must build them again.
    let ctx = context();
    let (window, _) = dialog(cx, &ctx, None);
    assert_eq!(in_window(cx, window, |window, cx| settings_dialog::build_every_page(&ctx, window, cx)).join("\n    "), "", "first build");
    assert_eq!(in_window(cx, window, |window, cx| settings_dialog::build_every_page(&ctx, window, cx)).join("\n    "), "", "second build");
}

#[gpui_kit::test]
fn every_page_opens_from_its_row_in_the_reference_order(cx: &mut TestAppContext) {
    let ctx = context();
    let (window, dialog) = dialog(cx, &ctx, None);
    assert_eq!(shown(cx, &dialog).as_deref(), Some("Tools > Proxy"), "the window opens at Proxy");
    let first: Vec<String> = tree_rows(cx, window).into_iter().map(|(t, _, _)| t).collect();
    assert_eq!(first[..8], ["Tools", "Proxy", "Intruder", "Repeater", "Browser", "AI Agent", "Project", "Network"], "the sections after Tools are folded");

    // Expand all: the first of the two marks right of the pills.
    let (x, y) = (280.0 + 13.0 / 2.0, rustsuite_ui::ui::tall(43.) + 14.0 + 15.0 / 2.0);
    in_window(cx, window, |window, cx| window.click_at("settings-dialog", point(px(x), px(y)), cx));
    let rows: Vec<String> = tree_rows(cx, window).into_iter().map(|(t, _, _)| t).collect();
    assert_eq!(rows, TREE, "the tree, every section open");

    let (mut section, mut row) = ("", 0);
    let mut opened = Vec::new();
    for p in rustsuite_core::ui::SettingsDialog::PAGES {
        if p.section != section {
            section = p.section;
            row += 1;
        }
        let (name, path) = (p.name, p.path());
        click_row(cx, window, row);
        row += 1;
        assert_eq!(shown(cx, &dialog).as_deref(), Some(path.as_str()), "the row of {name} shows its page");
        opened.push(path.clone());
        let drawn = texts(cx, window);
        for part in path.split(" > ") {
            assert!(drawn.iter().any(|(t, x, ..)| t == part && *x > left_width()), "{path}: the breadcrumb shows {part}");
        }
        if path == "User interface > Display" {
            assert!(drawn.iter().any(|(t, ..)| t == "Custom"), "the theme row offers the custom themes");
        }
        let page = cx.update(|cx| dialog.read(cx).built().borrow().iter().find(|b| b.path == path).map(|b| b.page.clone()));
        match page.expect("the page is built") {
            Some(p) => {
                let title = cx.update(|cx| p.read(cx).block_titles()[0].clone());
                assert!(drawn.iter().any(|(t, x, ..)| t.eq_ignore_ascii_case(&title) && *x > left_width()), "{path}: the block {title} is on show");
            }
            // A tool's page, which no tool has registered here.
            None => {
                let note = rustsuite_core::ui::SettingsDialog::not_registered(p.registered.unwrap_or(name));
                assert!(drawn.iter().any(|(t, ..)| *t == note), "{path}: {note}");
            }
        }
    }
    let built: Vec<String> = cx.update(|cx| dialog.read(cx).built().borrow().iter().map(|b| b.path.clone()).collect());
    assert_eq!(built, opened, "each page is built once, when first shown");
    assert_eq!(built.len(), rustsuite_core::ui::SettingsDialog::PAGES.len());
}

#[gpui_kit::test]
fn the_search_and_the_pills_filter_the_tree(cx: &mut TestAppContext) {
    let ctx = context();
    let (window, dialog) = dialog(cx, &ctx, None);
    in_window(cx, window, |window, cx| {
        window.click("settings-search", cx);
        window.input("dns", cx);
    });
    assert_eq!(visible(cx, &dialog), ["s:Network", "p:Network > DNS"], "a page's name");
    assert_eq!(shown(cx, &dialog).as_deref(), Some("Tools > Proxy"), "the page on the right stays");
    let rows: Vec<String> = tree_rows(cx, window).into_iter().map(|(t, _, _)| t).collect();
    assert_eq!(rows, ["Network", "DNS"]);
    in_window(cx, window, |window, cx| window.input("x", cx));
    assert!(visible(cx, &dialog).is_empty(), "nothing holds dnsx");

    let (window, dialog) = self::dialog(cx, &ctx, None);
    in_window(cx, window, |window, cx| {
        window.click("settings-search", cx);
        window.input("INTERFACE", cx);
    });
    assert_eq!(
        visible(cx, &dialog),
        ["s:User interface", "p:User interface > Side panel", "p:User interface > Message editor", "p:User interface > Hotkeys", "p:User interface > Display"],
        "a section's name, without case"
    );

    let (window, dialog) = self::dialog(cx, &ctx, None);
    click_text(cx, window, "User", Some(true));
    let user = visible(cx, &dialog);
    for page in ["p:User interface > Display", "p:Suite > Startup behavior", "p:Network > TLS", "p:Tools > Proxy", "p:Project > Automatic backup"] {
        assert!(user.iter().any(|v| v == page), "User has {page}");
    }
    for page in ["p:Project > Resource pools", "p:Project > Scope", "p:Project > Logging"] {
        assert!(!user.iter().any(|v| v == page), "User has no {page}");
    }
    click_text(cx, window, "Project", Some(true));
    let project = visible(cx, &dialog);
    for page in ["p:Project > Resource pools", "p:Project > Scope", "p:Project > Logging", "p:Network > DNS", "p:Tools > Browser"] {
        assert!(project.iter().any(|v| v == page), "Project has {page}");
    }
    for page in ["p:User interface > Display", "p:Suite > Shutdown behavior"] {
        assert!(!project.iter().any(|v| v == page), "Project has no {page}");
    }
    click_text(cx, window, "All", Some(true));
    let all: Vec<String> = visible(cx, &dialog).iter().map(|v| v.rsplit([':', '>']).next().unwrap_or_default().trim().to_string()).collect();
    assert_eq!(all, TREE, "All shows every page again, every section open");
}

#[gpui_kit::test]
fn restore_defaults_restores_the_pages_viewed(cx: &mut TestAppContext) {
    let _turn = turn();
    let ctx = context();
    let s = ctx.settings().clone();
    s.remove("dns.mode");
    s.set("dns.overrides", "true\tapp.test\t192.0.2.7\n");
    let (window, dialog) = dialog(cx, &ctx, Some("Network > DNS"));
    let built = cx.update(|cx| dialog.read(cx).built().clone());
    in_window(cx, window, |window, cx| settings_dialog::restore_defaults(&built, &["Suite"], window, cx));
    assert!(texts(cx, window).iter().any(|(t, ..)| t == "Open a page first. Only pages viewed in this window can be restored here."), "no Suite page was viewed");
    press(cx, window, "enter");
    assert!(!texts(cx, window).iter().any(|(t, ..)| t.starts_with("Open a page first")), "OK closes the box");

    click_text(cx, window, "Prefer IPv4", Some(false));
    assert_eq!(s.get("dns.mode", "system"), "ipv4", "Prefer IPv4 is stored");
    s.set_bool("http.redirect.3xx", false);
    for path in ["Network > Connections", "Network > TLS", "Network > HTTP"] {
        in_window(cx, window, |window, cx| dialog.update(cx, |d, cx| d.show(path, window, cx)));
    }
    in_window(cx, window, |window, cx| settings_dialog::restore_defaults(&built, &["Network"], window, cx));
    assert_eq!(s.get("dns.mode", "unset"), "system", "the DNS page is back to the system's behaviour");
    assert!(s.get_bool("http.redirect.3xx", true), "the HTTP page's redirect types are back to theirs");
    let said = texts(cx, window);
    assert!(said.iter().any(|(t, ..)| t == "Restored defaults for 4 page(s)."), "the four Network pages");
    assert!(said.iter().any(|(t, ..)| t.starts_with("Left as they are: ") && t.contains("Custom CA certificates")), "and what has no defaults: {said:?}");
    press(cx, window, "enter");
    assert_eq!(s.get("dns.overrides", ""), "", "no override is left in force");
    assert!(!texts(cx, window).iter().any(|(t, ..)| t == "app.test"), "nor shown");
    // The radios follow: Prefer IPv4 is off again, so choosing it stores it again.
    in_window(cx, window, |window, cx| dialog.update(cx, |d, cx| d.show("Network > DNS", window, cx)));
    click_text(cx, window, "Prefer IPv4", Some(false));
    assert_eq!(s.get("dns.mode", "system"), "ipv4", "the radio was put back");
    s.remove("dns.mode");
    s.remove("http.redirect.3xx");
}

#[gpui_kit::test]
fn a_blank_timeout_takes_its_default_and_only_digits_are_taken(cx: &mut TestAppContext) {
    let _turn = turn();
    let ctx = context();
    let s = ctx.settings().clone();
    s.set_int("timeout.read", 1);
    let (window, _) = dialog(cx, &ctx, Some("Network > Connections"));
    let label = |cx: &mut TestAppContext, text: &str| texts(cx, window).into_iter().find(|(t, ..)| t == text).expect("a field's label");
    let (normal, longest) = (label(cx, "Normal:"), label(cx, "Failed domain name resolution:"));
    let field = point(px(longest.1 + longest.3 + 25.0), px(normal.2 + normal.4 / 2.0));
    in_window(cx, window, |window, cx| window.click_at("settings-dialog", field, cx));
    press(cx, window, "end");
    in_window(cx, window, |window, cx| window.input("abc", cx));
    in_window(cx, window, |window, cx| window.input("5", cx));
    assert_eq!(s.get("timeout.read", ""), "15", "the letters are not taken");
    press(cx, window, "backspace");
    press(cx, window, "backspace");
    assert_eq!(s.get("timeout.read", ""), "120", "blank is the default");
    s.remove("timeout.read");
}

#[gpui_kit::test]
fn the_resource_pools_show_their_names_and_the_unit(cx: &mut TestAppContext) {
    let ctx = context();
    let (window, _) = dialog(cx, &ctx, Some("Project > Resource pools"));
    let drawn = texts(cx, window);
    let name = drawn.iter().find(|(t, ..)| t == "Default resource pool").expect("the built-in pool");
    let next = drawn.iter().find(|(t, x, ..)| t == "Concurrent requests" && *x > name.1).expect("the next column");
    let width = in_window(cx, window, |_, cx| rustsuite_ui::ui::text_width(&name.0, rustsuite_ui::ui::font_size(), false, cx));
    assert!(width <= name.3 && name.1 + width < next.1, "{width} in {name:?}");
    click_text(cx, window, "New...", Some(false));
    assert_eq!(texts(cx, window).iter().filter(|(t, ..)| t == "ms").count(), 2, "both delays are in ms");
}

#[gpui_kit::test]
fn a_hostname_override_takes_only_an_ip_address(cx: &mut TestAppContext) {
    let _turn = turn();
    let ctx = context();
    let s = ctx.settings().clone();
    s.remove("dns.overrides");
    let (window, _) = dialog(cx, &ctx, Some("Network > DNS"));
    let typed = |cx: &mut TestAppContext, text: &str| in_window(cx, window, |window, cx| window.input(text, cx));
    let says = |cx: &mut TestAppContext| texts(cx, window).iter().any(|(t, ..)| t == "Enter an IP address, for example 192.0.2.10.");
    click_text(cx, window, "Add", Some(false));
    typed(cx, "app.test");
    press(cx, window, "tab");
    typed(cx, "staging-box");
    press(cx, window, "enter");
    assert!(says(cx), "a name is refused: {:?}", texts(cx, window));
    assert_eq!(s.get("dns.overrides", ""), "", "and not stored");
    press(cx, window, "enter");
    assert!(!says(cx));
    assert!(texts(cx, window).iter().any(|(t, ..)| t == "Add entry"), "the form is back");
    press(cx, window, "tab");
    press(cx, window, &format!("{}-a", if cfg!(target_os = "macos") { "cmd" } else { "ctrl" }));
    typed(cx, "192.0.2.7");
    press(cx, window, "enter");
    assert_eq!(s.get("dns.overrides", ""), "true\tapp.test\t192.0.2.7\n");
    s.remove("dns.overrides");
}

#[gpui_kit::test]
fn a_stored_override_that_is_not_an_ip_is_shown_as_failing(cx: &mut TestAppContext) {
    let _turn = turn();
    let ctx = context();
    let s = ctx.settings().clone();
    s.set("dns.overrides", "true\tlocalhost\tstaging-box\nfalse\toff.test\tbox\n");
    let (window, _) = dialog(cx, &ctx, Some("Network > DNS"));
    let drawn: Vec<String> = texts(cx, window).into_iter().map(|(t, ..)| t).collect();
    s.remove("dns.overrides");
    assert!(drawn.iter().any(|t| t == "Requests to localhost fail: its hostname override address 'staging-box' is not an IP address"), "{drawn:?}");
    assert!(!drawn.iter().any(|t| t.contains("'box'")), "a row that is off is not in force");
}

#[gpui_kit::test]
fn a_long_override_table_is_drawn_and_redrawn_quickly(cx: &mut TestAppContext) {
    let _turn = turn();
    let ctx = context();
    let s = ctx.settings().clone();
    let mut rows: String = (0..10_000).map(|i| format!("true\thost{i}.test\t10.0.{}.{}\n", i / 250, i % 250)).collect();
    // The first row in force for a host decides.
    rows += "false\tbad.test\t10.0.0.1\ntrue\tBAD.test\tstaging-box\ntrue\tbad.test\t10.0.0.2\ntrue\thost7.test\tnot-an-ip\n";
    s.set("dns.overrides", &rows);
    let started = Instant::now();
    let (window, _) = dialog(cx, &ctx, Some("Network > DNS"));
    for _ in 0..20 {
        in_window(cx, window, |window, cx| {
            window.refresh();
            window.render_frame(cx);
        });
    }
    let took = started.elapsed();
    let failing: Vec<String> = texts(cx, window).into_iter().map(|(t, ..)| t).filter(|t| t.starts_with("Requests to ")).collect();
    s.remove("dns.overrides");
    assert!(took < Duration::from_secs(10), "{took:?}");
    assert_eq!(failing, ["Requests to BAD.test fail: its hostname override address 'staging-box' is not an IP address"]);
}

#[gpui_kit::test]
fn a_socks_port_must_be_a_port_and_left_blank_is_1080(cx: &mut TestAppContext) {
    let _turn = turn();
    let ctx = context();
    let s = ctx.settings().clone();
    let (window, _) = dialog(cx, &ctx, Some("Network > Connections"));
    let typed = |cx: &mut TestAppContext, text: &str| in_window(cx, window, |window, cx| window.input(text, cx));
    let says = |cx: &mut TestAppContext| texts(cx, window).iter().any(|(t, ..)| t == "The port must be a number from 1 to 65535.");
    let all = format!("{}-a", if cfg!(target_os = "macos") { "cmd" } else { "ctrl" });
    click_text(cx, window, "Configure", Some(false));
    typed(cx, "127.0.0.1");
    for port in ["abc", "0", "70000", ""] {
        press(cx, window, "tab");
        press(cx, window, &all);
        press(cx, window, "backspace");
        typed(cx, port);
        press(cx, window, "enter");
        if port.is_empty() {
            break;
        }
        assert!(says(cx), "{port:?} is refused: {:?}", texts(cx, window));
        assert_eq!(s.get("socks.port", "unset"), "unset", "{port:?} is not stored");
        // The form comes back as typed.
        press(cx, window, "enter");
        assert!(!says(cx));
    }
    let (host, port) = (s.get("socks.host", ""), s.get("socks.port", ""));
    let shown = texts(cx, window).iter().any(|(t, ..)| t == "SOCKS proxy: 127.0.0.1:1080");
    for key in ["socks.host", "socks.port", "socks.user", "socks.password", "socks.dns"] {
        s.remove(key);
    }
    assert_eq!((host.as_str(), port.as_str()), ("127.0.0.1", "1080"));
    assert!(shown, "the port in use is shown");
}

#[gpui_kit::test]
fn a_theme_that_cannot_be_used_is_still_listed(cx: &mut TestAppContext) {
    let _turn = turn();
    let ctx = context();
    std::fs::write(themes().join("test-broken.json"), r##"{"name": "Test Broken", "colors": {"nosuchkey": "#ff0000"}}"##).expect("a theme file");
    let (window, _) = dialog(cx, &ctx, Some("User interface > Display"));
    let find = |cx: &mut TestAppContext, f: &dyn Fn(&gpui_kit::base::test_support::ElementSnapshot) -> bool| {
        in_window(cx, window, |window, cx| {
            window.render_frame(cx);
            gpui_kit::base::test_support::snapshots(window).into_iter().find(|s| f(s)).expect("the theme chooser")
        })
    };
    // With no custom theme chosen, the chooser shows the first usable one.
    let id = find(cx, &|s| s.value() == Some("High Contrast")).path().last().expect("an id").clone();
    in_window(cx, window, |window, cx| window.click(id.clone(), cx));
    press(cx, window, "up");
    press(cx, window, "enter");
    let chosen = find(cx, &|s| s.path().last() == Some(&id)).value().map(str::to_string);
    let said: Vec<String> = texts(cx, window).into_iter().map(|(t, ..)| t).collect();
    cx.update(|cx| rustsuite_ui::theme::choose(&rustsuite_ui::theme::ThemeChoice::Light, cx)).expect("back to light");
    assert_eq!(chosen.as_deref(), Some("Test Broken"), "listed last");
    assert!(said.iter().any(|t| t.contains("test-broken.json: colors.nosuchkey")), "and choosing it says why it cannot be used: {said:?}");
}

#[gpui_kit::test]
fn a_page_restored_from_the_menu_shows_the_defaults(cx: &mut TestAppContext) {
    let _turn = turn();
    let ctx = context();
    let s = ctx.settings().clone();
    s.set("socks.bypass", "a.com\n");
    let (window, dialog) = dialog(cx, &ctx, Some("Network > Connections"));
    let built = cx.update(|cx| dialog.read(cx).built().clone());
    in_window(cx, window, |window, cx| settings_dialog::restore_defaults(&built, &["Network"], window, cx));
    press(cx, window, "enter");
    in_window(cx, window, |window, cx| {
        window.render_frame(cx);
        window.click("host-list-entry", cx);
        window.input("b.com", cx);
        window.press("enter", cx);
    });
    assert_eq!(s.get("socks.bypass", ""), "b.com\n", "the hosts cleared do not come back");
    s.remove("socks.bypass");
}

#[gpui_kit::test]
fn a_block_restored_from_its_gear_shows_the_defaults(cx: &mut TestAppContext) {
    let _turn = turn();
    let ctx = context();
    let s = ctx.settings().clone();
    s.set(Launch::TEMP_MODE, "custom");
    let (window, _) = dialog(cx, &ctx, Some("Suite > Temporary files location"));
    // The gear stands in the gutter, 28px under the block's title.
    let title = texts(cx, window).into_iter().filter(|(t, x, ..)| t == "Temporary files location" && *x > left_width()).max_by(|a, b| a.2.total_cmp(&b.2)).expect("the title");
    let gear = point(px(title.1 - sections::gutter() + 10.0), px(title.2 + 28.0 + 10.0));
    in_window(cx, window, |window, cx| window.click_at("settings-dialog", gear, cx));
    press(cx, window, "down");
    press(cx, window, "enter");
    assert_eq!(s.get(Launch::TEMP_MODE, ""), "default", "Restore defaults, the menu's one item");
    click_text(cx, window, "Use custom location:", Some(false));
    assert_eq!(s.get(Launch::TEMP_MODE, ""), "custom", "the radio was off again, so it can be chosen");
    s.remove(Launch::TEMP_MODE);
    s.remove(Launch::TEMP_DIR);
}

#[gpui_kit::test]
fn a_header_list_with_nothing_stored_holds_the_defaults(cx: &mut TestAppContext) {
    let _turn = turn();
    let ctx = context();
    let s = ctx.settings().clone();
    s.set("editor.hideResponseHeaders.list", "X-Own\n");
    let (window, _) = dialog(cx, &ctx, Some("User interface > Message editor"));
    let drawn: Vec<String> = texts(cx, window).into_iter().map(|(t, ..)| t).collect();
    for name in MessageEditorModel::HIDDEN_REQUEST_HEADERS {
        assert!(drawn.iter().any(|t| t == name), "{name} in {drawn:?}");
    }
    assert!(drawn.iter().any(|t| t == "X-Own"), "the names stored");
    assert!(!drawn.iter().any(|t| t == MessageEditorModel::HIDDEN_RESPONSE_HEADERS[0]), "in place of the defaults");
    s.remove("editor.hideResponseHeaders.list");
}

#[gpui_kit::test]
fn a_chooser_holds_its_widest_choice_while_a_short_one_is_chosen(cx: &mut TestAppContext) {
    let _turn = turn();
    let (window, _) = dialog(cx, &context(), Some("Project > Scope"));
    let (width, widest) = in_window(cx, window, |window, cx| {
        window.render_frame(cx);
        let widest = rustsuite_ui::ui::text_width("Stop logging out-of-scope traffic", rustsuite_ui::ui::font_size(), false, cx);
        (window.find("input").bounds().size.width.as_f32(), widest)
    });
    assert!(width >= widest, "{width} for {widest}");
}

#[gpui_kit::test]
fn escape_closes_the_window(cx: &mut TestAppContext) {
    let ctx = context();
    let (window, _) = dialog(cx, &ctx, Some("Network > DNS"));
    in_window(cx, window, |window, cx| window.press("escape", cx));
    assert!(cx.update_window(window, |_, _, _| ()).is_err(), "the window is gone");
}

#[gpui_kit::test]
fn the_window_opens_at_a_category_and_a_second_open_raises_it(cx: &mut TestAppContext) {
    let ctx = context();
    // The suite's UI layer, which `testing::open` sets up.
    let (_host, _) = dialog(cx, &ctx, None);
    cx.update(|cx| rustsuite::settings::install(&ctx, cx));
    let before = cx.update(|cx| cx.windows().len());
    cx.update(|cx| rustsuite_ui::settings_dialog::open(None, Some("Tasks"), cx));
    cx.run_until_parked();
    let (handle, dialog) = cx.update(|cx| rustsuite::settings::settings_dialog::current(cx)).expect("the Settings window is open");
    assert_eq!(cx.update(|cx| cx.windows().len()), before + 1);
    assert_eq!(shown(cx, &dialog).as_deref(), Some("Project > Resource pools"), "a legacy category lands on its page");
    cx.update(|cx| rustsuite_ui::settings_dialog::open(None, Some("Network > TLS"), cx));
    cx.run_until_parked();
    assert_eq!(cx.update(|cx| cx.windows().len()), before + 1, "the window open is raised, not another opened");
    assert_eq!(shown(cx, &dialog).as_deref(), Some("Network > TLS"));
    cx.update(|cx| rustsuite_ui::settings_dialog::open(None, Some("No such page"), cx));
    cx.run_until_parked();
    assert_eq!(shown(cx, &dialog).as_deref(), Some("Tools > Proxy"), "an unknown category is Proxy");
    in_window(cx, handle, |window, cx| window.press("escape", cx));
    cx.update(|cx| rustsuite_ui::settings_dialog::open(None, Some("Network > DNS"), cx));
    cx.run_until_parked();
    let (again, dialog) = cx.update(|cx| rustsuite::settings::settings_dialog::current(cx)).expect("opened again");
    assert_ne!(again, handle, "a closed window is opened afresh");
    assert_eq!(shown(cx, &dialog).as_deref(), Some("Network > DNS"));
}

#[gpui_kit::test]
fn the_lists_follow_the_override_for_the_project(cx: &mut TestAppContext) {
    let _turn = turn();
    let ctx = context();
    let s = ctx.settings().clone();
    s.set("socks.bypass", "mine.example\n");
    s.set("auth.platform.rows", "true\tmine.host\tBasic\tme\tsecret\t\t\n");
    let (window, _) = dialog(cx, &ctx, Some("Network > Connections"));
    let drawn = |cx: &mut TestAppContext| -> Vec<String> {
        texts(cx, window).into_iter().map(|(t, ..)| t).filter(|t| t.contains("mine.") || t.contains("client.") || t.starts_with("SOCKS proxy:")).collect()
    };
    assert_eq!(drawn(cx), ["mine.host", "mine.example"]);
    s.set_bool("socks.overrideProject", true);
    s.set_bool("auth.overrideProject", true);
    s.set("socks.host", "client.proxy");
    s.set("socks.bypass", "client.example\n");
    s.set("auth.platform.rows", "true\tclient.host\tBasic\tme\tsecret\t\t\n");
    cx.run_until_parked();
    assert_eq!(drawn(cx), ["client.host", "SOCKS proxy: client.proxy:1080", "client.example"]);
    s.set_bool("socks.overrideProject", false);
    s.set_bool("auth.overrideProject", false);
    cx.run_until_parked();
    assert_eq!(drawn(cx), ["mine.host", "mine.example"], "or the next edit would store the project's rows as the user's");
    s.remove("socks.bypass");
    s.remove("auth.platform.rows");
}
