use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::base::test_support::texts as drawn;
use gpui_kit::component::scroll::Scrollbar;
use gpui_kit::test::{ClickOptions, TestQueryExt, TestWindowExt};
// Not `gpui_kit::*`: its `test` would shadow `#[test]`.
use gpui_kit::{
    AnyWindowHandle, AppContext, Context, ElementId, Entity, IntoElement, Modifiers, MouseButton, Render, Role, Styled as _, TestAppContext, Window, div, point, px, size,
};
use rustsuite_core::core::{Bytes, HttpMessage, HttpService, LogEntry, Settings, SuiteContext};
use rustsuite_core::proxy::{BrowserSetup, HISTORY_COLUMNS, HistoryContextMenu as Logic, HistoryFilter, HistoryMenuEntry, HistoryModel};
use rustsuite_proxy::browser_setup::{self, NOT_RUNNING};
use rustsuite_proxy::filter_dialog::FilterDialog;
use rustsuite_proxy::history_model::{HistorySelected, HistoryTable, VIEW_ORDER};
use rustsuite_ui::testing;

/// The Repeater sink gives "Send to Repeater" its key.
fn context() -> Arc<SuiteContext> {
    let _ = Settings::in_memory();
    let ctx = SuiteContext::new();
    ctx.register_sink("repeater", Arc::new(|_: Option<&HttpService>, _: Option<&HttpMessage>, _: Option<&HttpMessage>, _: Option<&str>| {}));
    ctx
}

fn entry(host: &str, path: &str, status: Option<u16>) -> Arc<LogEntry> {
    let e = LogEntry::new("proxy", HttpService::new(host, 443, true), HttpMessage::new(Bytes::bytes(&format!("GET {path} HTTP/1.1\r\nHost: {host}\r\n\r\n"))));
    if let Some(code) = status {
        e.set_response(HttpMessage::new(Bytes::bytes(&format!("HTTP/1.1 {code} X\r\nContent-Type: text/html\r\n\r\n<title>T{code}</title>"))));
    }
    Arc::new(e)
}

fn seeded() -> (Arc<HistoryModel>, Vec<Arc<LogEntry>>) {
    let model = Arc::new(HistoryModel::new(Some("proxy")));
    let entries = vec![entry("a.example", "/one?x=1", Some(200)), entry("b.example", "/two", Some(404)), entry("c.example", "/three", None)];
    for e in &entries {
        model.add(e);
    }
    model.add(&Arc::new(LogEntry::new("repeater", HttpService::new("r.example", 80, false), HttpMessage::new(Bytes::bytes("GET / HTTP/1.1\r\n\r\n")))));
    (model, entries)
}

fn open_table(cx: &mut TestAppContext, ctx: &Arc<SuiteContext>, model: &Arc<HistoryModel>) -> (AnyWindowHandle, Entity<HistoryTable>) {
    let (ctx, model) = (ctx.clone(), model.clone());
    let opened = testing::open(cx, size(px(1000.), px(900.)), move |window, cx| cx.new(|cx| HistoryTable::new(&ctx, &model, window, cx)));
    cx.run_until_parked();
    opened
}

fn dump(cx: &mut TestAppContext, view: &Entity<HistoryTable>) -> (Vec<String>, Vec<Vec<String>>) {
    cx.read(|cx| view.read(cx).table().read(cx).dump(cx))
}

fn texts(cx: &mut TestAppContext, window: AnyWindowHandle) -> Vec<String> {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        drawn(window).iter().map(|t| t.text().to_string()).collect()
    })
    .expect("render")
}

fn press_row(cx: &mut TestAppContext, window: AnyWindowHandle, row: usize, button: MouseButton, secondary: bool) {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let modifiers = if secondary { Modifiers::secondary_key(cx) } else { Modifiers::default() };
        window.click_with_options(("history", row), ClickOptions::new().with_offset(point(px(20.), px(4.))).with_button(button).with_modifiers(modifiers), cx);
    })
    .expect("press a row");
    cx.run_until_parked();
}

fn right_click_below_rows(cx: &mut TestAppContext, window: AnyWindowHandle) {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let height = window.find("table-inner").bounds().size.height;
        window.click_with_options("table-inner", ClickOptions::new().with_offset(point(px(20.), height - px(40.))).with_button(MouseButton::Right), cx);
    })
    .expect("right click");
    cx.run_until_parked();
}

/// A menu row: its label, the key at its right, whether it is greyed.
type MenuRow = (String, Option<String>, bool);

/// `None` when no menu is open. A row the menu draws itself carries its label as its accessible name;
/// one drawn here is read from the texts inside it.
fn menu(cx: &mut TestAppContext, window: AnyWindowHandle) -> Option<Vec<MenuRow>> {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.try_find("popup-menu")?;
        let in_menu = ElementId::from("popup-menu");
        let texts: Vec<_> = drawn(window).into_iter().filter(|t| t.path().contains(&in_menu)).collect();
        let rows = window.find_all_by_role(Role::MenuItem).into_iter().map(|item| {
            let inside: Vec<String> = texts.iter().filter(|t| item.bounds().contains(&t.bounds().center())).map(|t| t.text().to_string()).collect();
            let label = item.label().map(|l| l.to_string()).or_else(|| inside.first().cloned());
            (label.unwrap_or_default(), inside.get(1).cloned(), item.disabled() == Some(true))
        });
        Some(rows.collect())
    })
    .expect("render")
}

fn want(ctx: &SuiteContext, sel: &[Arc<LogEntry>]) -> Vec<String> {
    Logic::entries(ctx, sel, true, true)
        .into_iter()
        .filter_map(|e| match e {
            HistoryMenuEntry::Heading(t) => Some(t),
            HistoryMenuEntry::Item(i) => Some(i.label),
            HistoryMenuEntry::Submenu { label, .. } => Some(label),
            HistoryMenuEntry::Separator => None,
        })
        .collect()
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

fn same(a: &[Arc<LogEntry>], b: &[&Arc<LogEntry>]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| Arc::ptr_eq(x, y))
}

#[gpui_kit::test]
fn the_table_shows_the_seeded_entries_newest_first(cx: &mut TestAppContext) {
    let ctx = context();
    let (model, e) = seeded();
    let (window, view) = open_table(cx, &ctx, &model);

    let (headers, rows) = dump(cx, &view);
    let order: Vec<String> = VIEW_ORDER.iter().map(|&m| HISTORY_COLUMNS[m].to_string()).collect();
    assert_eq!(headers, order, "the model's columns, Cookies before Time and Listener port before Start response timer");
    assert_eq!(&headers[12..], ["TLS", "IP", "Cookies", "Time", "Listener port", "Start response timer"]);
    assert_eq!(rows.len(), 3, "the other tool's entry is not shown");
    let numbers: Vec<String> = e.iter().rev().map(|x| x.number().to_string()).collect();
    assert_eq!(rows.iter().map(|r| r[0].clone()).collect::<Vec<_>>(), numbers, "newest first");
    let a = &rows[2];
    assert_eq!((a[1].as_str(), a[2].as_str(), a[3].as_str(), a[4].as_str(), a[5].as_str()), ("https://a.example", "GET", "/one?x=1", "true", "false"));
    assert_eq!((a[6].as_str(), a[10].as_str(), a[12].as_str()), ("200", "T200", "true"));
    assert_eq!((rows[0][6].as_str(), rows[0][7].as_str()), ("", ""), "no response: status and length blank");
    let shown = texts(cx, window);
    for t in ["https://b.example", "GET", "/two", "404", "T404", "HTML"] {
        assert!(shown.iter().any(|s| s == t), "{t:?} is drawn: {shown:?}");
    }

    let d = entry("d.example", "/four", Some(302));
    model.add(&d);
    cx.run_until_parked();
    let (_, rows) = dump(cx, &view);
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[0][0], d.number().to_string());
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click(("col-header", 0usize), cx);
    })
    .expect("click #");
    cx.run_until_parked();
    let (_, rows) = dump(cx, &view);
    assert_eq!(rows[0][0], e[0].number().to_string(), "oldest first after a click on #");
}

#[gpui_kit::test]
fn picking_rows_tells_the_owner(cx: &mut TestAppContext) {
    let ctx = context();
    let (model, e) = seeded();
    let (window, view) = open_table(cx, &ctx, &model);
    let told: Rc<RefCell<Vec<Option<i32>>>> = Rc::default();
    let t = told.clone();
    let _sub = cx.update(|cx| cx.subscribe(&view, move |_, s: &HistorySelected, _| t.borrow_mut().push(s.0.as_ref().map(|x| x.number()))));

    press_row(cx, window, 1, MouseButton::Left, false);
    assert!(same(&cx.read(|cx| view.read(cx).selected(cx)), &[&e[1]]));
    // The owner still shows the first selected.
    press_row(cx, window, 2, MouseButton::Left, true);
    assert!(same(&cx.read(|cx| view.read(cx).selected(cx)), &[&e[1], &e[0]]));
    cx.update_window(window, |_, window, cx| window.press("up", cx)).expect("up");
    cx.run_until_parked();
    assert!(same(&cx.read(|cx| view.read(cx).selected(cx)), &[&e[1]]));
    cx.update_window(window, |_, window, cx| {
        let height = window.find("table-inner").bounds().size.height;
        window.click_at("table-inner", point(px(20.), height - px(40.)), cx);
    })
    .expect("press below the rows");
    cx.run_until_parked();
    assert!(cx.read(|cx| view.read(cx).selected(cx)).is_empty());
    assert_eq!(*told.borrow(), [Some(e[1].number()), None]);
}

#[gpui_kit::test]
fn the_menu_offers_the_logics_items_for_one_row_and_for_several(cx: &mut TestAppContext) {
    let ctx = context();
    let (model, e) = seeded();
    let (window, view) = open_table(cx, &ctx, &model);

    // A right click on a row not selected selects it alone.
    press_row(cx, window, 0, MouseButton::Left, false);
    press_row(cx, window, 1, MouseButton::Right, false);
    assert!(same(&cx.read(|cx| view.read(cx).selected(cx)), &[&e[1]]), "the row right-clicked is selected alone");
    let rows = menu(cx, window).expect("the menu is open");
    let labels: Vec<String> = rows.iter().map(|r| r.0.clone()).collect();
    assert_eq!(labels, want(&ctx, std::slice::from_ref(&e[1])));
    assert_eq!(rows[0], ("https://b.example/two".to_string(), None, true), "the title is the entry's URL, greyed");
    assert!(rows[1..].iter().all(|r| !r.2), "every item can be chosen: {rows:?}");
    for item in [
        "Add to scope",
        "Send to Repeater",
        "Open response in browser",
        "Request in browser",
        "Show new history window",
        "Add notes",
        "Highlight",
        "Delete item",
        "Clear history",
        "Copy URL",
        "Copy links in response",
        "Save item",
    ] {
        assert!(labels.iter().any(|l| l == item), "{item} offered: {labels:?}");
    }
    let repeater = rows.iter().find(|r| r.0 == "Send to Repeater").expect("Send to Repeater");
    assert!(repeater.1.as_deref().is_some_and(|k| k.ends_with('R')), "its key is shown: {repeater:?}");

    choose(cx, window, "Delete item");
    assert_eq!(model.row_count(), 2);
    assert_eq!(dump(cx, &view).1.len(), 2);
    assert!(menu(cx, window).is_none(), "the menu has closed");

    // A right click on a selected row keeps the selection.
    press_row(cx, window, 0, MouseButton::Left, false);
    press_row(cx, window, 1, MouseButton::Left, true);
    press_row(cx, window, 1, MouseButton::Right, false);
    let sel = cx.read(|cx| view.read(cx).selected(cx));
    assert!(same(&sel, &[&e[2], &e[0]]));
    let labels: Vec<String> = menu(cx, window).expect("the menu is open").into_iter().map(|r| r.0).collect();
    assert_eq!(labels, want(&ctx, &sel));
    assert_eq!(labels[0], "https://c.example/three", "the title is the first entry's URL");
    for item in ["Add selection to scope", "Delete selected items", "Copy selected URLs"] {
        assert!(labels.iter().any(|l| l == item), "{item} offered: {labels:?}");
    }
    for gone in ["Add to scope", "Open response in browser", "Copy links in response"] {
        assert!(!labels.iter().any(|l| l == gone), "{gone} not offered for several: {labels:?}");
    }
}

/// The old notes are selected, so typing replaces them.
#[gpui_kit::test]
fn notes_are_typed_over_the_old_ones_and_shown(cx: &mut TestAppContext) {
    let ctx = context();
    let (model, e) = seeded();
    e[1].set_notes("old");
    let (window, view) = open_table(cx, &ctx, &model);
    press_row(cx, window, 1, MouseButton::Right, false);
    choose(cx, window, "Add notes");
    settle(cx);
    assert!(texts(cx, window).iter().any(|t| t == "Notes:"), "the question is open");
    cx.update_window(window, |_, window, cx| {
        window.input("new", cx);
        window.press("enter", cx);
    })
    .expect("type the notes");
    cx.run_until_parked();
    assert_eq!(e[1].notes(), "new");
    assert!(dump(cx, &view).1[1].iter().any(|c| c == "new"), "the table shows them");
}

#[gpui_kit::test]
fn a_highlighted_row_is_filled(cx: &mut TestAppContext) {
    let ctx = context();
    let (model, e) = seeded();
    let (window, _) = open_table(cx, &ctx, &model);
    let filled = |cx: &mut TestAppContext| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            [0usize, 2].map(|row| window.within(("history", row)).try_find("row-fill").is_some())
        })
        .expect("render")
    };
    assert_eq!(filled(cx), [false, false], "neither is a striped row");
    Logic::highlight(&ctx, &e[2..], "red");
    assert_eq!(filled(cx), [true, false]);
}

#[gpui_kit::test]
fn the_horizontal_scroll_bar_lies_below_the_last_row(cx: &mut TestAppContext) {
    let ctx = context();
    let model = Arc::new(HistoryModel::new(Some("proxy")));
    for i in 0..60 {
        model.add(&entry("a.example", &format!("/{i}"), Some(200)));
    }
    let (window, view) = open_table(cx, &ctx, &model);
    cx.update(|cx| view.read(cx).table().clone().update(cx, |t, cx| t.scroll_to_row(59, cx)));
    let (last, height) = cx
        .update_window(window, |_, window, cx| {
            window.render_frame(cx);
            (window.find(("history", 59usize)).bounds(), window.viewport_size().height)
        })
        .expect("render");
    assert!(last.bottom() <= height - Scrollbar::width(), "{last:?} in {height:?}");
}

#[gpui_kit::test]
fn no_row_gets_no_menu(cx: &mut TestAppContext) {
    let ctx = context();
    let (model, _) = seeded();
    let (window, view) = open_table(cx, &ctx, &model);
    right_click_below_rows(cx, window);
    assert!(menu(cx, window).is_none(), "nothing is selected: no menu");
    assert!(cx.read(|cx| view.read(cx).selected(cx)).is_empty());

    // Below the rows with a row selected, the menu is for that row.
    press_row(cx, window, 2, MouseButton::Left, false);
    right_click_below_rows(cx, window);
    let rows = menu(cx, window).expect("the menu is open");
    assert_eq!(rows[0].0, "https://a.example/one?x=1");

    let empty = Arc::new(HistoryModel::new(Some("proxy")));
    let (window, _) = open_table(cx, &ctx, &empty);
    right_click_below_rows(cx, window);
    assert!(menu(cx, window).is_none());
}

struct Blank;

impl Render for Blank {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full()
    }
}

type Applied = Rc<RefCell<Vec<HistoryFilter>>>;

fn open_filter(cx: &mut TestAppContext, filter: &HistoryFilter, site_map: bool) -> (AnyWindowHandle, Entity<FilterDialog>, Applied) {
    let (window, _) = testing::open(cx, size(px(1300.), px(800.)), |_, cx| cx.new(|_| Blank));
    let applied: Applied = Rc::default();
    let (got, f) = (applied.clone(), filter.clone());
    let dialog = cx
        .update_window(window, move |_, window, cx| FilterDialog::open("HTTP history filter", &f, site_map, move |f, _, _| got.borrow_mut().push(f), window, cx))
        .expect("open the dialog");
    settle(cx);
    (window, dialog, applied)
}

/// Lets a dialog's entrance finish.
fn settle(cx: &mut TestAppContext) {
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
}

/// Once a closing dialog has played out.
fn gone(cx: &mut TestAppContext, window: AnyWindowHandle, text: &str) -> bool {
    settle(cx);
    !texts(cx, window).iter().any(|s| s == text)
}

fn click_in(cx: &mut TestAppContext, window: AnyWindowHandle, root: &'static str, text: &str) {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let origin = window.find(root).bounds().origin;
        let at = drawn(window).into_iter().find(|t| t.text() == text).unwrap_or_else(|| panic!("{text:?} is drawn")).bounds().center();
        window.click_at(root, at - origin, cx);
    })
    .expect("click");
    cx.run_until_parked();
}

fn click_text(cx: &mut TestAppContext, window: AnyWindowHandle, text: &str) {
    click_in(cx, window, "filter-dialog", text);
}

fn type_at_end(cx: &mut TestAppContext, window: AnyWindowHandle, id: &'static str, text: &str) {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
        window.press("end", cx);
        window.input(text, cx);
    })
    .expect("type");
    cx.run_until_parked();
}

fn fields(f: &HistoryFilter) -> (Vec<bool>, Vec<String>) {
    (
        vec![
            f.in_scope_only,
            f.hide_without_responses,
            f.hide_not_found,
            f.parameterised_only,
            f.show_html,
            f.show_script,
            f.show_xml,
            f.show_json,
            f.show_css,
            f.show_images,
            f.show_other_text,
            f.show_other_binary,
            f.show2xx,
            f.show3xx,
            f.show4xx,
            f.show5xx,
            f.ext_show_only_on,
            f.ext_hide_on,
            f.notes_only,
            f.highlighted_only,
            f.hide_empty_folders,
            f.search_regex,
            f.search_case_sensitive,
            f.search_negative,
        ],
        vec![f.ext_show_only.clone(), f.ext_hide.clone(), f.url_search.clone(), f.search_term.clone()],
    )
}

fn edited(cx: &mut TestAppContext, dialog: &Entity<FilterDialog>) -> HistoryFilter {
    cx.read(|cx| dialog.read(cx).edited(cx))
}

fn changed_filter() -> HistoryFilter {
    let mut f = HistoryFilter::proxy_defaults();
    f.in_scope_only = true;
    f.show4xx = false;
    f.ext_hide = "js,gif".into();
    f.search_term = "token".into();
    f.search_regex = true;
    f.notes_only = true;
    f.url_search = "kept".into();
    f
}

#[gpui_kit::test]
fn the_filter_dialog_hands_back_the_filter_then_the_edited_one(cx: &mut TestAppContext) {
    let f0 = changed_filter();
    let (window, dialog, applied) = open_filter(cx, &f0, false);
    let shown = texts(cx, window);
    for t in [
        "HTTP history filter",
        "Filter by request type",
        "Filter by MIME type",
        "Filter by status code",
        "Filter by search term",
        "Filter by file extension",
        "Filter by annotation",
        "Show only in-scope items",
        "Hide items without responses",
        "Show only parameterised requests",
        "Other binary",
        "2xx  [success]",
        "5xx  [server error]",
        "Regex",
        "Negative search",
        "Show only:",
        "Hide:",
        "Show only items with notes",
        "Show only highlighted items",
        "Show all",
        "Hide all",
        "Revert changes",
        "Cancel",
        "Apply",
        "Apply & close",
    ] {
        assert!(shown.iter().any(|s| s == t), "{t:?} is drawn: {shown:?}");
    }
    assert!(!shown.iter().any(|s| s == "Hide not-found items" || s == "Hide empty folders"), "the site map's boxes are not offered");
    assert_eq!(fields(&edited(cx, &dialog)), fields(&f0), "the controls start from the filter");

    click_text(cx, window, "Apply");
    assert_eq!(applied.borrow().len(), 1);
    assert_eq!(fields(&applied.borrow()[0]), fields(&f0));
    assert!(texts(cx, window).iter().any(|s| s == "Apply & close"), "still open");

    click_text(cx, window, "HTML");
    click_text(cx, window, "Case sensitive");
    type_at_end(cx, window, "filter-term", " more");
    type_at_end(cx, window, "filter-ext-only", ",cgi  ");
    let mut f1 = f0.clone();
    f1.show_html = false;
    f1.search_case_sensitive = true;
    f1.search_term = "token more".into();
    f1.ext_show_only = "asp,aspx,jsp,php,cgi".into();
    assert_eq!(fields(&edited(cx, &dialog)), fields(&f1), "the extension list trimmed");
    click_text(cx, window, "Apply & close");
    assert_eq!(applied.borrow().len(), 2);
    assert_eq!(fields(&applied.borrow()[1]), fields(&f1));
    assert!(gone(cx, window, "Apply & close"), "closed");
}

#[gpui_kit::test]
fn show_all_hide_all_revert_and_cancel_change_only_the_controls(cx: &mut TestAppContext) {
    let f0 = changed_filter();
    let (window, dialog, applied) = open_filter(cx, &f0, false);

    click_text(cx, window, "Hide all");
    let mut hidden = f0.clone();
    (hidden.show_html, hidden.show_other_text, hidden.show_script, hidden.show_images) = (false, false, false, false);
    (hidden.show_xml, hidden.show_json, hidden.show_css, hidden.show_other_binary) = (false, false, false, false);
    assert_eq!(fields(&edited(cx, &dialog)), fields(&hidden), "the eight content types unticked");

    click_text(cx, window, "Show all");
    let mut all = f0.clone();
    all.show_all();
    assert_eq!(fields(&edited(cx, &dialog)), fields(&all), "every filter cleared, the lists and options kept");
    assert_eq!(edited(cx, &dialog).search_term, "", "the search term cleared");

    click_text(cx, window, "Revert changes");
    assert_eq!(fields(&edited(cx, &dialog)), fields(&f0), "as on opening");

    click_text(cx, window, "Cancel");
    assert!(applied.borrow().is_empty(), "nothing applied");
    assert!(gone(cx, window, "Apply & close"), "closed");
}

#[gpui_kit::test]
fn enter_applies_and_closes(cx: &mut TestAppContext) {
    let (window, _, applied) = open_filter(cx, &HistoryFilter::proxy_defaults(), false);
    cx.update_window(window, |_, window, cx| window.press("enter", cx)).expect("Enter");
    cx.run_until_parked();
    assert_eq!(applied.borrow().len(), 1, "Enter is Apply & close");
    assert!(gone(cx, window, "Apply & close"), "closed");
}

#[gpui_kit::test]
fn the_site_map_filter_offers_its_own_boxes(cx: &mut TestAppContext) {
    let (window, dialog, _) = open_filter(cx, &HistoryFilter::site_map_defaults(), true);
    let shown = texts(cx, window);
    for t in ["Show only requested items", "Hide not-found items", "Folders", "Hide empty folders"] {
        assert!(shown.iter().any(|s| s == t), "{t:?} is drawn");
    }
    assert!(!shown.iter().any(|s| s == "Hide items without responses"));
    click_text(cx, window, "Hide empty folders");
    let want = !HistoryFilter::site_map_defaults().hide_empty_folders;
    assert_eq!(edited(cx, &dialog).hide_empty_folders, want);
}

#[gpui_kit::test]
fn the_browser_warns_without_a_proxy_and_asks_before_a_download(cx: &mut TestAppContext) {
    let ctx = context();
    let (window, _) = testing::open(cx, size(px(900.), px(600.)), |_, cx| cx.new(|_| Blank));
    let c = ctx.clone();
    cx.update_window(window, move |_, window, cx| browser_setup::launch_browser(&c, None, window, cx)).expect("launch");
    settle(cx);
    let shown = texts(cx, window);
    assert_eq!(shown, [BrowserSetup::OPEN_TITLE, NOT_RUNNING, "OK"], "the warning");

    let (window, _) = testing::open(cx, size(px(900.), px(600.)), |_, cx| cx.new(|_| Blank));
    let ran = Rc::new(RefCell::new(false));
    let r = ran.clone();
    cx.update_window(window, move |_, window, cx| {
        browser_setup::fetch_then(ctx, BrowserSetup::OPEN_TITLE, BrowserSetup::OPEN_QUESTION, Box::new(move |_, _| *r.borrow_mut() = true), window, cx);
    })
    .expect("ask");
    settle(cx);
    let shown = texts(cx, window);
    for t in [BrowserSetup::OPEN_TITLE].into_iter().chain(BrowserSetup::OPEN_QUESTION.split('\n')).chain(["Cancel", "Download"]) {
        assert!(shown.iter().any(|s| s == t), "{t:?} is drawn: {shown:?}");
    }
    let at = |cx: &mut TestAppContext, t: &str| {
        cx.update_window(window, |_, window, _| drawn(window).into_iter().find(|x| x.text() == t).expect("drawn").bounds().origin.x).expect("read")
    };
    assert!(at(cx, "Cancel") < at(cx, "Download"));
    click_in(cx, window, "surface", "Cancel");
    assert!(!*ran.borrow());
    assert!(gone(cx, window, "Download"), "the question has closed");
}
