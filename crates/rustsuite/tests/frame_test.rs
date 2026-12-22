//! The main window: tabs, menus, palette, hotkeys, unread dots and the bottom dock.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::base::test_support::{snapshots, texts};
use gpui_kit::test::TestWindowExt;
// Not `gpui_kit::*`: its `test` would shadow the built-in `#[test]`.
use gpui_kit::{
    AnyWindowHandle, App, AppContext, Bounds, Context, ElementId, Entity, FocusHandle, Focusable, InteractiveElement, IntoElement, ParentElement, Render, Role, Styled,
    TestAppContext, Window, div, point, px, size,
};
use rustsuite::frame::command_palette::{self, Go};
use rustsuite::frame::help;
use rustsuite::frame::hotkeys::{self, editor_action};
use rustsuite::frame::suite_frame::{EVENT_LOG, title_actions};
use rustsuite::frame::title_bar::title_x;
use rustsuite::frame::tool_row::{first_visible, plain_title};
use rustsuite::frame::{SuiteFrame, install_shell};
use rustsuite_core::core::{Os, Settings, SuiteContext, ToolModule};
use rustsuite_core::proxy::{ProxyListener, ProxyListenerBind, StartPage};
use rustsuite_core::ui::SettingsDialog;
use rustsuite_ui::{Menu, Tab, ToolUi, shell, testing};

fn menu_key(key: &str) -> String {
    format!("{}-{key}", if Os::MAC { "cmd" } else { "ctrl" })
}

struct Module(String);

impl ToolModule for Module {
    fn name(&self) -> String {
        self.0.clone()
    }
}

struct Page(&'static str, FocusHandle);

impl Render for Page {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().id(self.0).size_full().track_focus(&self.1).child(gpui_kit::SharedString::from(self.0)).test_support()
    }
}

/// The hotkey actions a tool was asked to carry out, with the inner tab it was told is shown.
type Asked = Rc<RefCell<Vec<(String, Option<usize>)>>>;

struct Fake {
    module: Arc<dyn ToolModule>,
    tabs: Vec<&'static str>,
    menu: Option<&'static str>,
    /// It carries out every hotkey action it is asked.
    asked: Asked,
}

impl ToolUi for Fake {
    fn module(&self) -> Arc<dyn ToolModule> {
        self.module.clone()
    }

    fn tabs(&mut self, _: &mut Window, cx: &mut App) -> Vec<Tab> {
        self.tabs.iter().map(|t| Tab::new(*t, cx.new(|cx| Page(t, cx.focus_handle())))).collect()
    }

    fn menus(&self) -> Vec<Menu> {
        self.menu.map(|m| Menu::new(m, |menu, _, _| menu.label("Tool item"))).into_iter().collect()
    }

    fn hotkey(&self, name: &str, shown: Option<usize>, _: &mut Window, _: &mut App) -> bool {
        self.asked.borrow_mut().push((name.to_string(), shown));
        true
    }
}

fn fake(name: &str, tabs: &[&'static str], menu: Option<&'static str>) -> Box<dyn ToolUi> {
    Box::new(Fake { module: Arc::new(Module(name.to_string())), tabs: tabs.to_vec(), menu, asked: Rc::default() })
}

fn tools() -> Vec<Box<dyn ToolUi>> {
    vec![fake("proxy", &["Proxy"], None), fake("target", &["site map", "scope"], None), fake("repeater", &["Repeater"], Some("repeater")), fake("intruder", &["Intruder"], None)]
}

struct Main {
    window: AnyWindowHandle,
    frame: Entity<SuiteFrame>,
    ctx: Arc<SuiteContext>,
}

fn open(cx: &mut TestAppContext, tools: Vec<Box<dyn ToolUi>>) -> Main {
    let _ = Settings::in_memory();
    let ctx = SuiteContext::new();
    let built = ctx.clone();
    let (window, frame) = testing::open(cx, size(px(1280.), px(860.)), move |window, cx| cx.new(|cx| SuiteFrame::new(&built, tools, Arc::new(|| None), window, cx)));
    cx.update(|cx| {
        install_shell(&frame, window, cx);
        hotkeys::bind_keys(cx);
        command_palette::bind_keys(cx);
        hotkeys::install(frame.downgrade(), cx);
    });
    cx.update_window(window, |_, window, cx| frame.update(cx, |f, cx| window.focus(&f.focus_handle(cx), cx))).expect("open");
    cx.run_until_parked();
    Main { window, frame, ctx }
}

fn drawn(cx: &mut TestAppContext, m: &Main) -> Vec<String> {
    cx.update_window(m.window, |_, window, cx| {
        window.render_frame(cx);
        texts(window).iter().map(|t| t.text().to_string()).collect()
    })
    .expect("open")
}

fn click(cx: &mut TestAppContext, m: &Main, id: impl Into<ElementId>) {
    let id = id.into();
    cx.update_window(m.window, |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
    })
    .expect("click");
    cx.run_until_parked();
}

fn press(cx: &mut TestAppContext, m: &Main, key: &str) {
    cx.update_window(m.window, |_, window, cx| {
        window.render_frame(cx);
        window.press(key, cx);
    })
    .expect("press");
    cx.run_until_parked();
}

fn selected(cx: &mut TestAppContext, m: &Main) -> String {
    m.frame.read_with(cx, |f, _| f.selected_tool())
}

fn tab(i: usize) -> (ElementId, String) {
    (ElementId::from("tools"), i.to_string())
}

#[gpui_kit::test]
fn tools_take_their_tabs_in_order(cx: &mut TestAppContext) {
    let m = open(cx, tools());
    let titles = m.frame.read_with(cx, |f, _| f.tab_titles());
    assert_eq!(titles, ["proxy", "target", "repeater", "intruder"]);
    assert_eq!(selected(cx, &m), "proxy", "the first tab added is selected");
    let names: Vec<String> = m.ctx.tools().iter().map(|t| t.name()).collect();
    assert_eq!(names, ["proxy", "target", "repeater", "intruder"], "every tool is entered, in order");
    let t = drawn(cx, &m);
    for title in ["Proxy", "Target", "Repeater", "Intruder"] {
        assert!(t.iter().any(|x| x == title), "{title:?} is on the row: {t:?}");
    }
    let inner = m.frame.read_with(cx, |f, cx| f.tool_titles(cx));
    assert_eq!(inner[1], ("target".to_string(), vec!["site map".to_string(), "scope".to_string()]), "several tabs: an inner row");
    assert!(inner[0].1.is_empty() && inner[2].1.is_empty(), "one tab: no inner row");
}

#[gpui_kit::test]
fn clicking_a_tab_selects_its_tool(cx: &mut TestAppContext) {
    let m = open(cx, tools());
    click(cx, &m, tab(2));
    assert_eq!(selected(cx, &m), "repeater");
    assert_eq!(cx.update(|cx| shell::selected_tool(cx)), "repeater", "the shell reads it any time");
    assert!(drawn(cx, &m).iter().any(|x| x == "Repeater"), "its page shows");
    click(cx, &m, tab(1));
    assert_eq!(cx.update(|cx| shell::selected_tool(cx)), "target");
    assert!(drawn(cx, &m).iter().any(|x| x == "Site map"), "the inner row shows, capitalised");
    cx.update(|cx| shell::select_tab("target", "scope", cx));
    cx.run_until_parked();
    let inner = m.frame.read_with(cx, |f, _| f.inner_tabs(1)).expect("an inner row");
    assert_eq!(inner.read_with(cx, |t, _| t.selected()), 1);
    cx.update(|cx| shell::select_tool("Intruder", cx));
    cx.run_until_parked();
    assert_eq!(selected(cx, &m), "target", "selectTool matches the name exactly");
    cx.update(|cx| shell::select_tool("intruder", cx));
    cx.run_until_parked();
    assert_eq!(selected(cx, &m), "intruder");
}

#[gpui_kit::test]
fn the_agent_is_the_first_tab_and_the_window_opens_on_the_one_after_it(cx: &mut TestAppContext) {
    let mut all = tools();
    all.insert(0, fake("agent", &["agent"], None));
    let m = open(cx, all);
    assert_eq!(selected(cx, &m), "proxy");
    let t = drawn(cx, &m);
    assert!(t.iter().any(|x| x == "AI Agent") && !t.iter().any(|x| x == "Agent"), "{t:?}");
    assert_eq!(outline(cx, &m).iter().find(|(t, _)| t == "View").expect("View").1[2], "AI Agent");

    press(cx, &m, &menu_key("k"));
    let palette = m.frame.read_with(cx, |f, _| f.command_palette()).expect("the palette");
    assert_eq!(palette.read_with(cx, |p, _| p.shown()[0].to_string()), "Go to AI Agent");
    press(cx, &m, "enter");
    assert_eq!(selected(cx, &m), "agent");
    m.frame.update(cx, |f, cx| f.restore_default_layout(cx));
    assert_eq!(selected(cx, &m), "proxy");
    m.ctx.settings().set("hotkey.Go to AI Agent", "Ctrl+Shift+Y");
    press(cx, &m, "ctrl-shift-y");
    m.ctx.settings().remove("hotkey.Go to AI Agent");
    assert_eq!(selected(cx, &m), "agent");

    cx.update(|cx| shell::badge_tool("agent", cx));
    cx.run_until_parked();
    assert!(!drawn(cx, &m).iter().any(|x| x == "AI Agent \u{2022}"), "no dot on the tab in front");
    click(cx, &m, tab(1));
    cx.update(|cx| shell::badge_tool("agent", cx));
    cx.run_until_parked();
    assert!(drawn(cx, &m).iter().any(|x| x == "AI Agent \u{2022}"));
    click(cx, &m, tab(0));
    assert!(drawn(cx, &m).iter().any(|x| x == "AI Agent"), "shown, the dot goes");
}

fn outline(cx: &mut TestAppContext, m: &Main) -> Vec<(String, Vec<String>)> {
    m.frame.read_with(cx, |f, _| f.menus().iter().map(|t| (t.title.to_string(), t.outline())).collect())
}

#[gpui_kit::test]
fn menus_hold_their_items(cx: &mut TestAppContext) {
    let m = open(cx, tools());
    let menus = outline(cx, &m);
    let titles: Vec<&str> = menus.iter().map(|(t, _)| t.as_str()).collect();
    assert_eq!(titles, ["RustSuite", "Project", "Repeater", "View", "Help"], "a tool's menu is capitalised, between Project and View");
    let items = |i: usize| menus[i].1.iter().map(String::as_str).collect::<Vec<_>>();
    assert_eq!(items(0), ["Search", "-", "Settings", "*", "-", "Save state", "Restore state", "-", "Exit"]);
    assert_eq!(items(1), ["*", "Rename", "Save copy", "Import project file", "-", "Project size"]);
    assert_eq!(items(2), ["*"]);
    assert_eq!(
        items(3),
        [
            "Restore default tab layout",
            "-",
            "Intruder",
            "Proxy",
            "Repeater",
            "Target",
            "-",
            "Text size",
            "  Increase text size",
            "  Decrease text size",
            "  Reset text size",
            "  -",
            "  100%",
            "  125%",
            "  150%",
            "  200%"
        ],
        "the tools by name, alphabetically"
    );
    assert_eq!(
        items(4),
        [
            "RustSuite documentation",
            "Getting started",
            "-",
            "Support Center",
            "Release notes",
            "Report bug",
            "Diagnostics",
            "Health check for RustSuite's browser",
            "-",
            "About",
            "Check for updates",
            "Clean RustSuite from computer"
        ]
    );
    let t = drawn(cx, &m);
    for title in titles {
        assert!(t.iter().any(|x| x == title), "{title:?} is on the bar");
    }
    click(cx, &m, ("menu", 1usize));
    let labels = cx
        .update_window(m.window, |_, window, cx| {
            window.render_frame(cx);
            snapshots(window).into_iter().filter(|s| s.role() == Some(Role::MenuItem)).filter_map(|s| s.label().map(str::to_string)).collect::<Vec<_>>()
        })
        .expect("open");
    for item in ["Project settings", "Rename", "Save copy", "Import project file", "Project size"] {
        assert!(labels.iter().any(|l| l == item), "{item:?} is in the open Project menu: {labels:?}");
    }
}

fn menu_items(cx: &mut TestAppContext, m: &Main) -> Vec<String> {
    cx.update_window(m.window, |_, window, cx| {
        window.render_frame(cx);
        snapshots(window).into_iter().filter(|s| s.role() == Some(Role::MenuItem)).filter_map(|s| s.label().map(str::to_string)).collect()
    })
    .expect("open")
}

#[gpui_kit::test]
fn f10_opens_the_first_menu(cx: &mut TestAppContext) {
    let m = open(cx, tools());
    assert!(menu_items(cx, &m).is_empty());
    press(cx, &m, "f10");
    let items = menu_items(cx, &m);
    assert!(["Search", "Settings", "Exit"].iter().all(|i| items.iter().any(|l| l == i)), "the RustSuite menu is open: {items:?}");
    press(cx, &m, "f10");
    assert!(menu_items(cx, &m).is_empty(), "F10 again closes it");
}

#[gpui_kit::test]
fn unread_dots(cx: &mut TestAppContext) {
    let m = open(cx, tools());
    let title = |cx: &mut TestAppContext, i: usize| m.frame.read_with(cx, |f, _| f.tab_titles()[i].clone());
    m.ctx.send_to("repeater", None, None, None, None);
    cx.run_until_parked();
    assert_eq!(title(cx, 2), "repeater \u{2022}", "a dot after the name");
    m.ctx.send_to("proxy", None, None, None, None);
    cx.run_until_parked();
    assert_eq!(title(cx, 0), "proxy", "no dot on the tool on screen");
    assert!(drawn(cx, &m).iter().any(|x| x == "Repeater \u{2022}"));
    click(cx, &m, tab(2));
    assert_eq!(title(cx, 2), "repeater", "shown, the dot goes");
    assert_eq!(selected(cx, &m), "repeater", "the name without the dot");
}

#[gpui_kit::test]
fn the_palette_filters_and_goes(cx: &mut TestAppContext) {
    let m = open(cx, tools());
    press(cx, &m, &menu_key("k"));
    let palette = m.frame.read_with(cx, |f, _| f.command_palette()).expect("<menu>+K opens the palette");
    let shown = palette.read_with(cx, |p, _| p.shown().iter().map(|s| s.to_string()).collect::<Vec<_>>());
    assert_eq!(&shown[..5], ["Go to Proxy", "Go to Target", "Go to Target > site map", "Go to Target > scope", "Go to Repeater"]);
    assert_eq!(shown.len(), 6 + SettingsDialog::PAGES.len(), "every tool, inner tab and Settings page");
    cx.update_window(m.window, |_, window, cx| window.input("sco", cx)).expect("type");
    cx.run_until_parked();
    let shown = palette.read_with(cx, |p, _| p.shown().iter().map(|s| s.to_string()).collect::<Vec<_>>());
    assert!(shown.iter().all(|s| s.to_lowercase().contains("sco")), "only rows holding the text: {shown:?}");
    assert_eq!(shown[0], "Go to Target > scope");
    press(cx, &m, "enter");
    assert!(m.frame.read_with(cx, |f, _| f.command_palette()).is_none(), "the palette goes");
    assert_eq!(selected(cx, &m), "target");
    let inner = m.frame.read_with(cx, |f, _| f.inner_tabs(1)).expect("an inner row");
    assert_eq!(inner.read_with(cx, |t, _| t.selected()), 1, "on its inner tab");
    // Escape closes it with nothing done; a click on a row runs that row.
    press(cx, &m, &menu_key("k"));
    press(cx, &m, "escape");
    assert!(m.frame.read_with(cx, |f, _| f.command_palette()).is_none());
    assert_eq!(selected(cx, &m), "target");
    press(cx, &m, &menu_key("k"));
    click(cx, &m, ("palette-row", 5usize));
    assert_eq!(selected(cx, &m), "intruder", "the row clicked ran");
}

#[gpui_kit::test]
fn hotkeys_follow_their_bindings(cx: &mut TestAppContext) {
    // The tests share their settings: no other one may use this action.
    let m = open(cx, tools());
    m.ctx.settings().remove("hotkey.Go to Intruder");
    press(cx, &m, "ctrl-shift-1");
    assert_eq!(selected(cx, &m), "intruder", "Ctrl+Shift+1 is Go to Intruder by default");
    click(cx, &m, tab(0));
    m.ctx.settings().set("hotkey.Go to Intruder", "Ctrl+Shift+U");
    press(cx, &m, "ctrl-shift-1");
    assert_eq!(selected(cx, &m), "proxy", "the old key does nothing once rebound");
    press(cx, &m, "ctrl-shift-u");
    assert_eq!(selected(cx, &m), "intruder", "the new key works at once");
    m.ctx.settings().remove("hotkey.Go to Intruder");
}

#[gpui_kit::test]
fn the_window_keys_work_after_a_hotkey_hid_the_page_with_the_focus(cx: &mut TestAppContext) {
    let m = open(cx, tools());
    click(cx, &m, "Proxy");
    press(cx, &m, "ctrl-shift-r");
    assert_eq!(selected(cx, &m), "repeater");
    press(cx, &m, "f10");
    assert!(!menu_items(cx, &m).is_empty());
}

#[gpui_kit::test]
fn the_default_hotkeys_reach_what_is_in_front(cx: &mut TestAppContext) {
    let asked: Asked = Rc::default();
    let tool = Fake { module: Arc::new(Module("repeater".into())), tabs: vec!["Repeater"], menu: None, asked: asked.clone() };
    let m = open(cx, vec![Box::new(tool), fake("target", &["site map", "scope"], None)]);
    let (next, previous) = ("ctrl-=", "ctrl--");
    press(cx, &m, "ctrl-space");
    press(cx, &m, next);
    assert_eq!(*asked.borrow(), [("Send Repeater request".to_string(), Some(0)), ("Go to next tab".to_string(), Some(0))], "a tool with one page has its own tabs");

    click(cx, &m, tab(1));
    let inner = m.frame.read_with(cx, |f, _| f.inner_tabs(1)).expect("an inner row");
    let at = |cx: &mut TestAppContext| inner.read_with(cx, |t, _| t.selected());
    let mut seen = Vec::new();
    for key in [next, next, previous] {
        press(cx, &m, key);
        seen.push(at(cx));
    }
    assert_eq!(seen, [1, 0, 1], "on, round to the first, and back round to the last");
    asked.borrow_mut().clear();
    press(cx, &m, "ctrl-t");
    assert_eq!(*asked.borrow(), [("Toggle interception on/off".to_string(), None)], "a tool behind is asked too, and told so");

    press(cx, &m, "ctrl-k");
    assert!(m.frame.read_with(cx, |f, _| f.command_palette()).is_some());
}

#[gpui_kit::test]
fn the_status_link_opens_the_bottom_dock(cx: &mut TestAppContext) {
    let m = open(cx, tools());
    click(cx, &m, "status-event-log");
    assert_eq!(m.frame.read_with(cx, |f, _| f.bottom_showing()), Some(EVENT_LOG));
    let head = cx.update_window(m.window, |_, window, cx| {
        window.render_frame(cx);
        window.find("dock-head").bounds()
    });
    assert!(head.expect("open").size.height > px(0.), "the dock's header is drawn");
    click(cx, &m, "dock-close");
    assert_eq!(m.frame.read_with(cx, |f, _| f.bottom_showing()), None, "the cross closes it");
    click(cx, &m, "status-event-log");
    click(cx, &m, tab(3));
    m.frame.update(cx, |f, cx| f.restore_default_layout(cx));
    assert_eq!(m.frame.read_with(cx, |f, _| f.bottom_showing()), None, "Restore default tab layout closes it");
    assert_eq!(selected(cx, &m), "proxy", "and opens the first tab");
}

#[test]
fn getting_started_names_the_listener_in_use() {
    let says = |l: Option<&ProxyListener>| help::proxy_help_text(l).lines().next().unwrap_or_default().to_string();
    assert_eq!(says(None), "1. Set your browser's HTTP and HTTPS proxy to 127.0.0.1 port 8080.");
    let mut l = ProxyListener::new(18106);
    assert!(says(Some(&l)).ends_with("127.0.0.1 port 18106."));
    l.bind = ProxyListenerBind::All;
    assert!(says(Some(&l)).ends_with("127.0.0.1 port 18106."), "0.0.0.0 is no address to send to");
    (l.bind, l.bind_address) = (ProxyListenerBind::Specific, "192.0.2.4".to_string());
    assert!(says(Some(&l)).ends_with("192.0.2.4 port 18106."));
    assert!(help::proxy_help_text(None).ends_with(&StartPage::trust_steps(std::env::consts::OS)), "then the steps for this OS");
}

#[test]
fn titles_carry_dots() {
    assert_eq!(plain_title("repeater \u{2022}"), "repeater");
    assert_eq!(plain_title("repeater"), "repeater");
}

#[test]
fn the_title_is_centred_and_gives_way() {
    assert_eq!(title_x(1280.0, 300.0, 200.0), (540.0, 200.0));
    assert_eq!(title_x(700.0, 300.0, 200.0), (308.0, 200.0));
    let (x, w) = title_x(500.0, 300.0, 200.0);
    assert_eq!((x, w), (308.0, 79.0));
}

#[test]
fn the_row_scrolls_to_the_selected_tab() {
    let widths = [100.0, 100.0, 100.0, 100.0];
    assert_eq!(first_visible(&widths, 250.0, 3, 0), 2);
    assert_eq!(first_visible(&widths, 250.0, 0, 2), 0, "back to a tab before the first shown");
    assert_eq!(first_visible(&widths, 250.0, 2, 1), 1, "already in view");
}

#[test]
fn the_icon_strip_follows_its_setting() {
    assert_eq!(title_actions(""), ["Open browser", "Open command palette"]);
    assert_eq!(title_actions("Open search window|bogus|Open browser"), ["Open search window", "Open browser"]);
    assert_eq!(title_actions("Open browser|Open search window|Open browser"), ["Open search window", "Open browser"], "a name twice takes its last place");
}

#[gpui_kit::test]
fn the_icon_strip_follows_its_setting_while_open(cx: &mut TestAppContext) {
    let m = open(cx, tools());
    let left = |cx: &mut TestAppContext, id: &'static str| {
        let at = cx.update_window(m.window, |_, window, cx| {
            window.render_frame(cx);
            window.find(id).bounds().origin.x
        });
        at.expect("open")
    };
    assert!(left(cx, "title-browser") < left(cx, "title-palette"));
    m.ctx.settings().set("ui.titleActions", "Open search window|Open browser");
    assert!(left(cx, "title-search") < left(cx, "title-browser"), "the new actions in their order");
    m.ctx.settings().remove("ui.titleActions");
}

#[gpui_kit::test]
fn the_clean_question_is_readable_to_its_end(cx: &mut TestAppContext) {
    let m = open(cx, tools());
    let lines = cx
        .update_window(m.window, |_, window, cx| {
            help::clean_from_computer(&m.ctx, window, cx);
            window.render_frame(cx);
            texts(window).iter().map(|t| (t.text().to_string(), t.bounds().size.height)).collect::<Vec<_>>()
        })
        .expect("open");
    let height = |part: &str| lines.iter().find(|(t, _)| t.starts_with(part)).unwrap_or_else(|| panic!("no {part}: {lines:?}")).1;
    for long in ["This removes", "  - the CA certificate", "  - the configuration library", "Project files saved elsewhere"] {
        assert!(height(long) > height("  - all user settings"), "{long} goes on over the dialog's edge: {lines:?}");
    }
    press(cx, &m, "escape");
}

#[test]
fn the_palette_lists_and_filters() {
    let tools = vec![("proxy".to_string(), vec!["HTTP history".to_string(), "Intercept".to_string()]), ("repeater".to_string(), Vec::new())];
    let entries = command_palette::entries(&tools, None);
    let text: Vec<&str> = entries.iter().map(|e| e.text.as_str()).collect();
    assert_eq!(&text[..4], ["Go to Proxy", "Go to Proxy > HTTP history", "Go to Proxy > Intercept", "Go to Repeater"]);
    assert_eq!(entries.len(), 4 + SettingsDialog::PAGES.len());
    assert_eq!(entries[1].go, Go::Tool { tool: "proxy".to_string(), sub: Some("HTTP history".to_string()) });
    assert_eq!(entries[0].hotkey.as_deref(), Some("Ctrl+Shift+P"), "the hint is the binding");
    assert!(entries[4..].iter().all(|e| matches!(&e.go, Go::Settings(p) if p == &e.text)));
    let hits: Vec<&str> = command_palette::filter(&entries, "  HTTP ").iter().map(|&i| entries[i].text.as_str()).collect();
    assert!(hits.contains(&"Go to Proxy > HTTP history"));
    assert!(hits.iter().all(|h| h.to_lowercase().contains("http")));
    assert_eq!(command_palette::filter(&entries, "").len(), entries.len());
    let anchor = Bounds::new(point(px(1200.), px(40.)), size(px(27.), px(22.)));
    let at = command_palette::position(anchor, size(px(1280.), px(860.)), 300.0);
    assert_eq!(at, point(px(1227.0 - command_palette::WIDTH), px(66.)));
}

#[test]
fn editing_hotkeys_map_to_the_fields_actions() {
    for kit in ["copy-to-clipboard", "cut-to-clipboard", "paste-from-clipboard", "select-all", "caret-next-word", "delete-previous-word"] {
        assert!(editor_action(kit).is_some(), "{kit}");
    }
    assert!(editor_action("rustsuite-send-to-repeater").is_none(), "the message editor's own");
    assert!(editor_action("rustsuite-undo").is_none(), "the message editor's own");
}
