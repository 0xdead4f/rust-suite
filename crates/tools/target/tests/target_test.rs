use std::sync::Arc;
use std::time::Duration;

use gpui_kit::base::test_support::texts;
use gpui_kit::test::{TestQueryExt, TestWindowExt};
// Not `gpui_kit::*`: its `test` would shadow `#[test]`.
use gpui_kit::{
    AnyWindowHandle, AppContext as _, ElementId, Entity, InputEvent as _, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Role, TestAppContext, px, size,
};
use parking_lot::Mutex;
use rustsuite_core::core::{HttpMessage, HttpService, LogEntry, ScopeRule, Settings, SuiteContext, ToolModule};
use rustsuite_core::target::TargetTool;
use rustsuite_core::ui::EditorText;
use rustsuite_proxy::history_context_menu::HistoryTableRows as _;
use rustsuite_target::{ScopeTab, SiteMapView, TargetUi};
use rustsuite_ui::{ToolUi, testing};

/// The tests share the process's in-memory settings, so they run one at a time.
static SERIAL: Mutex<()> = Mutex::new(());

fn context() -> Arc<SuiteContext> {
    let _ = Settings::in_memory();
    SuiteContext::new()
}

fn exchange(ctx: &SuiteContext, svc: &HttpService, method: &str, path: &str, status: u16, mime: &str, body: &str) -> Arc<LogEntry> {
    let req = HttpMessage::new(format!("{method} {path} HTTP/1.1\r\nHost: {}\r\n\r\n", svc.host()).into_bytes());
    let e = ctx.record("proxy", svc.clone(), req);
    e.set_response(HttpMessage::new(format!("HTTP/1.1 {status} X\r\nContent-Type: {mime}\r\nContent-Length: {}\r\n\r\n{body}", body.len()).into_bytes()));
    e
}

fn shop() -> HttpService {
    HttpService::new("shop.example", 443, true)
}

fn api() -> HttpService {
    HttpService::new("api.example", 8080, false)
}

fn traffic(ctx: &SuiteContext) -> Vec<Arc<LogEntry>> {
    vec![
        exchange(ctx, &shop(), "GET", "/", 200, "text/html", "<html><head><title>Shop</title></head></html>"),
        exchange(ctx, &shop(), "GET", "/app/login?next=1", 200, "text/html", "<html>login</html>"),
        exchange(ctx, &shop(), "POST", "/app/login", 302, "text/html", ""),
        exchange(ctx, &shop(), "GET", "/missing", 404, "text/html", "not found"),
        exchange(ctx, &shop(), "GET", "/style.css", 200, "text/css", "body{}"),
        exchange(ctx, &api(), "GET", "/v1/users", 200, "application/json", "[]"),
    ]
}

fn open(cx: &mut TestAppContext, ctx: &Arc<SuiteContext>) -> (Arc<TargetTool>, AnyWindowHandle, Entity<SiteMapView>) {
    let mut tool = TargetUi::new(ctx);
    let core = tool.core().clone();
    ctx.register_tool(tool.module());
    core.init(ctx);
    let page = tool.page();
    let (window, view) = testing::open(cx, size(px(1000.), px(700.)), move |window, cx| {
        let _ = tool.tabs(window, cx);
        page.borrow().clone().expect("tabs() made the site map page")
    });
    cx.run_until_parked();
    (core, window, view)
}

fn shown(cx: &mut TestAppContext, window: AnyWindowHandle) -> Vec<String> {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        texts(window).iter().filter(|t| t.visible()).map(|t| t.text().to_string()).collect()
    })
    .expect("the window is open")
}

fn shows(cx: &mut TestAppContext, window: AnyWindowHandle, want: &[&str]) {
    let t = shown(cx, window);
    for w in want {
        assert!(t.iter().any(|x| x == w), "{w:?} is on screen: {t:?}");
    }
}

fn press_text(cx: &mut TestAppContext, window: AnyWindowHandle, text: &str, button: MouseButton) {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let b = texts(window).iter().find(|t| t.visible() && t.text() == text).map(|t| t.bounds()).unwrap_or_else(|| panic!("no {text:?} on screen"));
        let (position, modifiers) = (b.center(), Modifiers::default());
        window.dispatch_event(MouseMoveEvent { position, pressed_button: None, modifiers }.to_platform_input(), cx);
        window.dispatch_event(MouseDownEvent { button, position, modifiers, click_count: 1, first_mouse: false }.to_platform_input(), cx);
        window.dispatch_event(MouseUpEvent { button, position, modifiers, click_count: 1 }.to_platform_input(), cx);
        window.render_frame(cx);
    })
    .expect("the window is open");
    cx.run_until_parked();
}

/// `None` when no menu is open. A row the menu draws itself carries its label as its accessible name;
/// the heading drawn here is read from the text inside it.
fn menu(cx: &mut TestAppContext, window: AnyWindowHandle) -> Option<Vec<(String, bool)>> {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.try_find("popup-menu")?;
        let in_menu = ElementId::from("popup-menu");
        let drawn: Vec<_> = texts(window).into_iter().filter(|t| t.path().contains(&in_menu)).collect();
        let rows = window.find_all_by_role(Role::MenuItem).into_iter().map(|item| {
            let label = item.label().map(str::to_string).or_else(|| drawn.iter().find(|t| item.bounds().contains(&t.bounds().center())).map(|t| t.text().to_string()));
            (label.unwrap_or_default(), item.disabled() == Some(true))
        });
        Some(rows.collect())
    })
    .expect("render")
}

fn menus(cx: &mut TestAppContext, window: AnyWindowHandle) -> usize {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.find_all("popup-menu").len()
    })
    .expect("render")
}

fn choose(cx: &mut TestAppContext, window: AnyWindowHandle, label: &str) {
    cx.update_window(window, |_, window, cx| {
        let origin = window.find("popup-menu").bounds().origin;
        let item = window.find_by_label(label).bounds().center();
        window.click_at("popup-menu", item - origin, cx);
    })
    .expect("choose");
    cx.run_until_parked();
}

fn rows(cx: &mut TestAppContext, view: &Entity<SiteMapView>) -> Vec<String> {
    cx.read(|cx| {
        let t = view.read(cx).tree().read(cx);
        t.visible().filter_map(|id| t.node(id)).map(|n| n.text.to_string()).collect()
    })
}

fn expand_all(cx: &mut TestAppContext, view: &Entity<SiteMapView>) {
    let tree = cx.read(|cx| view.read(cx).tree().clone());
    cx.update(|cx| tree.update(cx, |t, cx| t.expand_all(cx)));
    cx.run_until_parked();
}

fn contents(cx: &mut TestAppContext, view: &Entity<SiteMapView>) -> Vec<[String; 4]> {
    cx.read(|cx| view.read(cx).items().read(cx).delegate().shown().iter().map(|r| [r[0].clone(), r[1].clone(), r[2].clone(), r[4].clone()]).collect())
}

fn request_shown(cx: &mut TestAppContext, view: &Entity<SiteMapView>) -> String {
    cx.read(|cx| {
        let pair = view.read(cx).pair().read(cx);
        String::from_utf8_lossy(pair.request().read(cx).bytes()).into_owned()
    })
}

fn response_shown(cx: &mut TestAppContext, view: &Entity<SiteMapView>) -> String {
    cx.read(|cx| {
        let pair = view.read(cx).pair().read(cx);
        String::from_utf8_lossy(pair.response().read(cx).bytes()).into_owned()
    })
}

#[gpui_kit::test]
fn the_tree_builds_from_seeded_traffic(cx: &mut TestAppContext) {
    let _serial = SERIAL.lock();
    let ctx = context();
    let (_core, window, view) = open(cx, &ctx);
    shows(cx, window, &["URL view", "Crawl paths view", "Contents"]);
    assert!(rows(cx, &view).is_empty(), "nothing recorded yet");

    for e in traffic(&ctx) {
        ctx.site_map_changed(&e);
    }
    cx.run_until_parked();
    assert!(rows(cx, &view).is_empty(), "not before the 120ms tick");
    cx.executor().advance_clock(Duration::from_millis(120));
    cx.run_until_parked();

    // Hosts in the order first seen; the default filter hides the not-found page and the style sheet.
    assert_eq!(rows(cx, &view), ["shop.example", "api.example:8080"]);
    expand_all(cx, &view);
    assert_eq!(rows(cx, &view), ["shop.example", "app", "login", "?next=1", "api.example:8080", "v1", "users"]);
    shows(cx, window, &["shop.example", "api.example:8080", "app", "login", "?next=1", "users"]);
    // The first host is chosen so the panes fill as the tab first shows.
    let selected = cx.read(|cx| view.read(cx).tree().read(cx).selected().cloned());
    let first = cx.read(|cx| view.read(cx).tree().read(cx).visible().next().cloned());
    assert_eq!(selected, first);
    assert_eq!(contents(cx, &view).len(), 3, "the shop's three exchanges that pass the filter");

    // Every requested item hangs off its host by its full path; the host itself stands for "/".
    press_text(cx, window, "Crawl paths view", MouseButton::Left);
    expand_all(cx, &view);
    assert_eq!(rows(cx, &view), ["shop.example", "/app/login", "/app/login?next=1", "api.example:8080", "/v1/users"]);
}

#[gpui_kit::test]
fn the_filter_hides_entries(cx: &mut TestAppContext) {
    let _serial = SERIAL.lock();
    let ctx = context();
    let (core, window, view) = open(cx, &ctx);
    let all = traffic(&ctx);
    ctx.site_map_reloaded(&all);
    cx.run_until_parked();
    let summary = "Site map filter: Hiding not found items; hiding CSS, image and general binary content; hiding 4xx responses; hiding empty folders";
    assert_eq!(cx.read(|cx| view.read(cx).filter_label().to_string()), summary);
    expand_all(cx, &view);
    assert!(!rows(cx, &view).iter().any(|r| r == "missing" || r == "style.css"), "{:?}", rows(cx, &view));
    let urls: Vec<String> = contents(cx, &view).into_iter().map(|r| r[2].clone()).collect();
    assert_eq!(urls, ["/", "/app/login?next=1", "/app/login"], "the host's items that pass");

    cx.update_window(window, |_, window, cx| window.click("target-filter", cx)).expect("click");
    cx.run_until_parked();
    shows(cx, window, &["Site map filter", "Hide empty folders"]);
    cx.update_window(window, |_, window, cx| {
        use gpui_kit::component::WindowExt as _;
        window.close_dialog(cx)
    })
    .expect("close");

    let mut f = core.filter();
    f.show_all();
    f.hide_empty_folders = false;
    core.apply_filter(&f);
    cx.run_until_parked();
    expand_all(cx, &view);
    let r = rows(cx, &view);
    assert!(r.iter().any(|r| r == "missing") && r.iter().any(|r| r == "style.css"), "{r:?}");
    assert_eq!(contents(cx, &view).len(), 5, "every exchange with the shop");
    let label = cx.read(|cx| view.read(cx).filter_label().to_string());
    assert_eq!(label, core.filter_label());
    assert_ne!(label, summary);

    let search = cx.read(|cx| view.read(cx).search().clone());
    cx.update_window(window, |_, window, cx| {
        search.update(cx, |s, cx| s.focus(window, cx));
        window.input("login", cx);
    })
    .expect("type");
    cx.run_until_parked();
    let urls: Vec<String> = contents(cx, &view).into_iter().map(|r| r[2].clone()).collect();
    assert_eq!(urls, ["/app/login?next=1", "/app/login"]);
}

#[gpui_kit::test]
fn choosing_a_node_fills_the_contents_and_the_editors(cx: &mut TestAppContext) {
    let _serial = SERIAL.lock();
    let ctx = context();
    let (_core, window, view) = open(cx, &ctx);
    ctx.site_map_reloaded(&traffic(&ctx));
    cx.run_until_parked();
    assert!(request_shown(cx, &view).starts_with("GET / HTTP/1.1"), "{}", request_shown(cx, &view));

    press_text(cx, window, "api.example:8080", MouseButton::Left);
    assert_eq!(contents(cx, &view), [["http://api.example:8080".to_string(), "GET".into(), "/v1/users".into(), "200".into()]]);
    assert!(request_shown(cx, &view).starts_with("GET /v1/users HTTP/1.1"), "{}", request_shown(cx, &view));
    assert!(response_shown(cx, &view).starts_with("HTTP/1.1 200 X"), "{}", response_shown(cx, &view));
    shows(cx, window, &["http://api.example:8080", "GET", "/v1/users"]);

    press_text(cx, window, "shop.example", MouseButton::Left);
    press_text(cx, window, "URL", MouseButton::Left);
    let urls: Vec<String> = contents(cx, &view).into_iter().map(|r| r[2].clone()).collect();
    assert_eq!(urls, ["/", "/app/login", "/app/login?next=1"]);

    press_text(cx, window, "/app/login?next=1", MouseButton::Left);
    let picked = cx.read(|cx| view.read(cx).items().read(cx).delegate().selected_row());
    assert_eq!(picked, Some(2));
    assert!(request_shown(cx, &view).starts_with("GET /app/login?next=1 HTTP/1.1"), "{}", request_shown(cx, &view));
}

#[gpui_kit::test]
fn a_tick_with_other_traffic_keeps_the_contents_selection_and_the_caret(cx: &mut TestAppContext) {
    let _serial = SERIAL.lock();
    let ctx = context();
    let (_core, window, view) = open(cx, &ctx);
    ctx.site_map_reloaded(&traffic(&ctx));
    cx.run_until_parked();
    press_text(cx, window, "/app/login?next=1", MouseButton::Left);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let b = texts(window).iter().find(|t| t.visible() && t.text() == "/app/login").map(|t| t.bounds()).expect("the row");
        let (position, modifiers) = (b.center(), Modifiers::shift());
        window.dispatch_event(MouseDownEvent { button: MouseButton::Left, position, modifiers, click_count: 1, first_mouse: false }.to_platform_input(), cx);
        window.dispatch_event(MouseUpEvent { button: MouseButton::Left, position, modifiers, click_count: 1 }.to_platform_input(), cx);
    })
    .expect("the window is open");
    let req = cx.read(|cx| view.read(cx).pair().read(cx).request().clone());
    cx.update(|cx| req.update(cx, |e, cx| e.text_state(EditorText::Pretty).clone().update(cx, |s, cx| s.set_selected_range(2..5, cx))));
    let picked = |cx: &mut TestAppContext| cx.read(|cx| view.read(cx).items().read(cx).delegate().selected_rows());
    let caret = |cx: &mut TestAppContext| cx.read(|cx| req.read(cx).text_state(EditorText::Pretty).read(cx).selected_range());
    assert_eq!(picked(cx), [1, 2]);

    // Traffic for the other host joins on the next tick; nothing under the shop changed.
    let e = exchange(&ctx, &api(), "GET", "/v2/other", 200, "application/json", "{}");
    ctx.site_map_changed(&e);
    cx.executor().advance_clock(Duration::from_millis(120));
    cx.run_until_parked();
    shown(cx, window);
    expand_all(cx, &view);
    assert!(rows(cx, &view).iter().any(|r| r == "v2"), "the tick ran: {:?}", rows(cx, &view));
    assert_eq!(picked(cx), [1, 2], "the Contents selection stays");
    assert_eq!(caret(cx), 2..5, "the request is not loaded again");
}

#[gpui_kit::test]
fn a_highlighted_item_is_filled_in_the_contents(cx: &mut TestAppContext) {
    let _serial = SERIAL.lock();
    let ctx = context();
    let entries = traffic(&ctx);
    let (_core, window, view) = open(cx, &ctx);
    ctx.site_map_reloaded(&entries);
    cx.run_until_parked();
    let row = 2usize;
    let filled = |cx: &mut TestAppContext| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.within(("contents", row)).try_find("row-fill").is_some()
        })
        .expect("the window is open")
    };
    assert!(contents(cx, &view).len() > row && !filled(cx), "the row is neither selected nor striped");
    entries.iter().for_each(|e| e.set_highlight("green"));
    assert!(filled(cx));
}

#[gpui_kit::test]
fn the_menus_of_the_tree_and_the_contents(cx: &mut TestAppContext) {
    let _serial = SERIAL.lock();
    let ctx = context();
    let (_core, window, _view) = open(cx, &ctx);
    ctx.site_map_reloaded(&traffic(&ctx));
    cx.run_until_parked();

    press_text(cx, window, "api.example:8080", MouseButton::Right);
    shows(cx, window, &["http://api.example:8080/"]);
    let items = menu(cx, window).expect("the host's menu");
    for want in ["Add to scope", "Expand branch", "Expand requested items", "Delete host", "Copy URLs in this host", "View", "Show new site map window", "Site map documentation"] {
        assert!(items.iter().any(|(l, _)| l == want), "{want:?} in {items:?}");
    }
    assert!(items.iter().any(|(l, off)| l == "Save items" && !off), "something to save: {items:?}");
    choose(cx, window, "Add to scope");
    assert!(ctx.scope().is_in_scope(&api(), Some("/")), "the host is in scope");
    assert!(menu(cx, window).is_none(), "the menu closed");

    // A Contents row a node stands for gives that node's menu, never the history's too.
    press_text(cx, window, "api.example:8080", MouseButton::Left);
    press_text(cx, window, "http://api.example:8080", MouseButton::Right);
    shows(cx, window, &["http://api.example:8080/v1/users"]);
    let items = menu(cx, window).expect("the item's menu");
    for want in ["Remove from scope", "Request in browser", "Delete item", "Copy URL", "Copy as curl command (bash)", "Save item"] {
        assert!(items.iter().any(|(l, _)| l == want), "{want:?} in {items:?}");
    }
    assert!(!items.iter().any(|(l, _)| l == "Add notes" || l.starts_with("Add comment")), "not the history's: {items:?}");
    assert_eq!(menus(cx, window), 1, "one menu");
}

#[gpui_kit::test]
fn the_scope_tab_restores_defaults(cx: &mut TestAppContext) {
    let _serial = SERIAL.lock();
    let ctx = context();
    let core = TargetTool::new();
    core.init(&ctx);
    ctx.scope().include_mut().push(ScopeRule::prefix("https://shop.example/", false).expect("a rule"));
    let c = ctx.clone();
    let (window, _tab) = testing::open(cx, size(px(1000.), px(700.)), move |window, cx| cx.new(|cx| ScopeTab::new(&c, &core, window, cx)));
    cx.run_until_parked();
    shows(cx, window, &["Target scope", TargetTool::SCOPE_TEXT]);
    cx.update_window(window, |_, window, cx| window.click("scope-gear", cx)).expect("click the gear");
    cx.run_until_parked();
    assert_eq!(menu(cx, window).expect("the gear's menu"), [("Restore defaults".to_string(), false)]);
    choose(cx, window, "Restore defaults");
    assert!(ctx.scope().is_empty(), "both rule lists emptied, with no confirmation");
}

#[gpui_kit::test]
fn a_click_on_a_heading_sorts_the_contents_and_selects_no_column(cx: &mut TestAppContext) {
    let _serial = SERIAL.lock();
    let ctx = context();
    let (_core, window, view) = open(cx, &ctx);
    ctx.site_map_reloaded(&traffic(&ctx));
    cx.run_until_parked();
    let before = contents(cx, &view);
    press_text(cx, window, "Method", MouseButton::Left);
    press_text(cx, window, "Method", MouseButton::Left);
    assert_ne!(contents(cx, &view), before, "sorted by method");
    assert_eq!(cx.read(|cx| view.read(cx).items().read(cx).selected_col()), None);
}

#[gpui_kit::test]
fn folders_stay_open_through_the_crawl_paths_view(cx: &mut TestAppContext) {
    let _serial = SERIAL.lock();
    let ctx = context();
    let (_core, window, view) = open(cx, &ctx);
    ctx.site_map_reloaded(&traffic(&ctx));
    cx.run_until_parked();
    expand_all(cx, &view);
    let open_rows = rows(cx, &view);
    let [urls, crawl] = TargetTool::VIEWS;
    press_text(cx, window, crawl, MouseButton::Left);
    assert_ne!(rows(cx, &view), open_rows, "another tree");
    press_text(cx, window, urls, MouseButton::Left);
    assert_eq!(rows(cx, &view), open_rows);
}
