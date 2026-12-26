use std::sync::{Arc, Mutex, MutexGuard};

use rustsuite_core::core::{Bytes, HttpMessage, HttpService, LogEntry, MessageSink, Settings, SuiteContext, ToolModule};
use rustsuite_core::proxy::HistoryFilter;
use rustsuite_core::target::{TargetAction, TargetEffect, TargetEvent, TargetMenuItem, TargetNodeIcon, TargetTool, TargetTreeRow, stamp};
use rustsuite_core::ui::MessageActions;

/// The settings are the process's: one case at a time.
fn serial() -> MutexGuard<'static, ()> {
    static SERIAL: Mutex<()> = Mutex::new(());
    let turn = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    Settings::in_memory();
    turn
}

type Events = Arc<Mutex<Vec<TargetEvent>>>;

fn listen(t: &TargetTool) -> Events {
    let ev: Events = Arc::default();
    let sink = ev.clone();
    t.set_listener(Some(Arc::new(move |e| sink.lock().unwrap().push(e))));
    ev
}

fn taken(ev: &Events) -> Vec<TargetEvent> {
    std::mem::take(&mut *ev.lock().unwrap())
}

fn tool() -> (Arc<SuiteContext>, Arc<TargetTool>, Events) {
    let ctx = SuiteContext::new();
    let t = TargetTool::new();
    t.init(&ctx);
    let ev = listen(&t);
    t.build_site_map();
    taken(&ev);
    (ctx, t, ev)
}

fn shop() -> HttpService {
    HttpService::new("shop.test", 443, true)
}

fn req(svc: &HttpService, path: &str) -> HttpMessage {
    HttpMessage::new(Bytes::bytes(&format!("GET {path} HTTP/1.1\r\nHost: {}\r\n\r\n", svc.host())))
}

fn page(path: &str, status: &str, kind: &str, body: &str) -> Arc<LogEntry> {
    let e = LogEntry::new("proxy", shop(), req(&shop(), path));
    e.set_response(HttpMessage::new(Bytes::bytes(&format!("HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\r\n{body}", body.len()))));
    Arc::new(e)
}

/// As the proxy records an exchange: into the history, then to the site map.
fn record(ctx: &SuiteContext, e: &Arc<LogEntry>) {
    ctx.store().add(e);
    ctx.site_map_changed(e);
}

/// What every case starts from: a page linking to a sibling and to another site, an item with
/// a query, an image and a not-found page (the last two hidden by the site map's filter).
struct Traffic {
    home: Arc<LogEntry>,
    item: Arc<LogEntry>,
    img: Arc<LogEntry>,
}

fn traffic(ctx: &SuiteContext, t: &TargetTool) -> Traffic {
    let home = page("/", "200 OK", "text/html", "<title>Shop  home</title><a href=\"/about\">about</a> <a href=\"https://cdn.other/lib.js\">lib</a>");
    let item = page("/a/b?x=1", "200 OK", "text/html", "<p>b</p>");
    let img = page("/logo.png", "200 OK", "image/png", "PNG");
    let missing = page("/nope", "404 Not Found", "text/html", "gone");
    for e in [&home, &item, &img, &missing] {
        record(ctx, e);
    }
    while t.sync_tick() {}
    Traffic { home, item, img }
}

const SHOP: [&str; 7] = ["shop.test", "  about", "  a", "    b", "      ?x=1", "cdn.other", "  lib.js"];

/// Two spaces a level.
fn outline(rows: &[TargetTreeRow]) -> Vec<String> {
    fn walk(rows: &[TargetTreeRow], depth: usize, out: &mut Vec<String>) {
        for r in rows {
            out.push(format!("{}{}", "  ".repeat(depth), r.text));
            walk(&r.children, depth + 1, out);
        }
    }
    let mut out = Vec::new();
    walk(rows, 0, &mut out);
    out
}

fn row(rows: &[TargetTreeRow], text: &str) -> TargetTreeRow {
    fn find(rows: &[TargetTreeRow], text: &str) -> Option<TargetTreeRow> {
        rows.iter().find_map(|r| if r.text == text { Some(r.clone()) } else { find(&r.children, text) })
    }
    find(rows, text).unwrap_or_else(|| panic!("no row {text}"))
}

/// A menu as lines: `# heading`, `(label)`, `-`, `item [off]`, `submenu > a
/// b`.
fn labels(menu: &[TargetMenuItem]) -> Vec<String> {
    menu.iter()
        .map(|i| match i {
            TargetMenuItem::Heading { text, .. } => format!("# {text}"),
            TargetMenuItem::Label(s) => format!("({s})"),
            TargetMenuItem::Separator => "-".into(),
            TargetMenuItem::Item { label, enabled: true, .. } => label.clone(),
            TargetMenuItem::Item { label, .. } => format!("{label} [off]"),
            TargetMenuItem::Submenu { label, items } => format!("{label} > {}", labels(items).join(" | ")),
        })
        .collect()
}

fn action(menu: &[TargetMenuItem], label: &str) -> TargetAction {
    menu.iter()
        .find_map(|i| match i {
            TargetMenuItem::Item { label: l, action, .. } if l == label => Some(action.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no item {label}"))
}

fn clip(e: Option<TargetEffect>) -> String {
    match e {
        Some(TargetEffect::Clip(s)) => s,
        other => panic!("not a clip: {other:?}"),
    }
}

#[test]
fn traffic_joins_the_tree_on_the_sync_tick_and_the_first_host_is_selected() {
    let _turn = serial();
    let (ctx, t, ev) = tool();
    assert_eq!(t.name(), "target");
    let home = page("/", "200 OK", "text/html", "<title>Shop  home</title><a href=\"/about\">about</a> <a href=\"https://cdn.other/lib.js\">lib</a>");
    record(&ctx, &home);
    assert_eq!(taken(&ev), [TargetEvent::SyncPending], "an arrival asks for the timer");
    assert!(t.tree().is_empty(), "nothing joins before the tick");
    assert!(!t.sync_tick(), "one tick drains the queue");
    let s = traffic(&ctx, &t);

    let rows = t.tree();
    assert_eq!(outline(&rows), SHOP, "the image and the not-found page are filtered out");
    assert_eq!(rows[0].icon, TargetNodeIcon::Host { secure: true });
    assert!(!rows[0].muted && !rows[0].unrequested, "no scope is set: nothing is muted");
    assert!(row(&rows, "about").unrequested, "known only from a link");
    assert_eq!(row(&rows, "about").icon, TargetNodeIcon::Page);
    assert_eq!(row(&rows, "a").icon, TargetNodeIcon::Folder);
    assert_eq!(row(&rows, "b").icon, TargetNodeIcon::Parameters, "a request that takes parameters");
    assert!(rows[1].unrequested, "a site seen only in links");
    assert_eq!(t.selection(), [rows[0].key], "the first host is selected");

    let items = t.items();
    let urls: Vec<String> = items.iter().map(|i| i.entry.url()).collect();
    assert_eq!(urls, ["https://shop.test/", "https://shop.test/about", "https://shop.test/a/b?x=1"]);
    assert_eq!(items.iter().map(|i| i.linked).collect::<Vec<_>>(), [false, true, false]);
    let link = &items[1].entry;
    let v = TargetTool::value_at;
    assert_eq!(v(&home, 0), "https://shop.test");
    assert_eq!(v(&home, 1), "GET");
    assert_eq!(v(&s.item, 2), "/a/b?x=1");
    assert_eq!((v(&s.item, 3), v(&home, 3)), ("true".to_string(), "false".to_string()));
    assert_eq!(v(&home, 4), "200");
    assert_eq!(v(&home, 6), "HTML");
    assert_eq!(v(&home, 7), "Shop home");
    assert_eq!(v(&home, 9), stamp(home.time()));
    assert_eq!([v(link, 1), v(link, 4), v(link, 5), v(link, 9)], ["", "", "", ""], "a link was never requested");
}

#[test]
fn the_crawl_paths_view_hangs_every_requested_item_off_its_host() {
    let _turn = serial();
    let (ctx, t, _ev) = tool();
    traffic(&ctx, &t);
    let host = t.tree()[0].key;
    t.set_crawl_paths_view(true);
    assert!(t.crawl_paths_view());
    assert_eq!(outline(&t.tree()), ["shop.test", "  /a/b", "  /a/b?x=1", "cdn.other"]);
    assert!(t.tree()[0].children.iter().all(|r| r.icon == TargetNodeIcon::Page));
    assert_eq!(t.selection(), [host], "the selection is kept");
    // New traffic rebuilds the view: the folder sync knows only the hierarchy.
    record(&ctx, &page("/a/c", "200 OK", "text/html", "<p>c</p>"));
    t.sync_tick();
    assert_eq!(outline(&t.tree()), ["shop.test", "  /a/b", "  /a/b?x=1", "  /a/c", "cdn.other"]);
    t.set_crawl_paths_view(false);
    assert_eq!(outline(&t.tree()), ["shop.test", "  about", "  a", "    b", "      ?x=1", "    c", "cdn.other", "  lib.js"]);
}

#[test]
fn the_filter_hides_rows_and_travels_with_the_project() {
    let _turn = serial();
    let (ctx, t, ev) = tool();
    traffic(&ctx, &t);
    assert_eq!(t.filter_label(), format!("Site map filter: {}", HistoryFilter::site_map_defaults().summary()));
    assert!(t.filter_label().starts_with("Site map filter: Hiding not found items; "));
    taken(&ev);
    let mut f = t.filter();
    f.show_html = false;
    t.apply_filter(&f);
    let events = taken(&ev);
    assert_eq!(events[0], TargetEvent::Filter, "the button is relabelled");
    assert!(events.contains(&TargetEvent::Items { first: true }));
    assert_eq!(outline(&t.tree()), ["shop.test", "  about", "cdn.other", "  lib.js"], "links have no response, so no content type to hide");
    assert_eq!(t.items().len(), 1);
    assert!(t.filter_label().contains("hiding HTML, "));

    let state = t.save_state().expect("the filter is saved");
    let (_other, t2, ev2) = tool();
    t2.restore_state(state);
    assert!(!t2.filter().show_html);
    assert_eq!(t2.filter_label(), t.filter_label());
    assert!(taken(&ev2).contains(&TargetEvent::Filter));
    t2.restore_state(serde_json::json!("not a filter"));
    assert!(!t2.filter().show_html, "anything else is ignored");
}

#[test]
fn scope_mutes_rows_outside_it_and_the_menu_toggles_it() {
    let _turn = serial();
    let (ctx, t, ev) = tool();
    traffic(&ctx, &t);
    taken(&ev);
    let host = t.tree()[0].key;
    let menu = t.node_menu(host);
    assert!(labels(&menu).contains(&"Add to scope".to_string()), "reads as the opposite of the node's state");
    assert!(t.perform(action(&menu, "Add to scope")).is_none());
    assert!(taken(&ev).contains(&TargetEvent::Tree), "a scope edit repaints the tree");
    let rows = t.tree();
    assert!(!rows[0].muted, "in scope");
    assert!(rows[1].muted && rows[1].children[0].muted, "the other site is outside the scope");
    assert!(labels(&t.node_menu(host)).contains(&"Remove from scope".to_string()));

    let mut f = t.filter();
    f.in_scope_only = true;
    t.apply_filter(&f);
    assert_eq!(outline(&t.tree()), SHOP[..5], "only what is in scope");
    taken(&ev);
    // With only in-scope items shown, a scope edit filters again: an empty scope holds nothing.
    t.restore_scope_defaults();
    assert!(ctx.scope().is_empty());
    assert!(taken(&ev).contains(&TargetEvent::Filter));
    assert!(t.tree().is_empty() && t.selection().is_empty() && t.items().is_empty());

    f.in_scope_only = false;
    t.apply_filter(&f);
    assert!(t.perform(action(&t.node_menu(t.tree()[0].key), "Add to scope")).is_none());
    assert!(t.perform(action(&t.node_menu(t.tree()[0].key), "Remove from scope")).is_none());
    assert!(ctx.scope().is_empty(), "the include rule for exactly that host is removed");
}

/// The sink the menus list, recording what it was sent: the request line and the caption.
type Sent = Arc<Mutex<Vec<(String, String, Option<String>)>>>;

fn sinks(ctx: &SuiteContext) -> Sent {
    let sent: Sent = Arc::default();
    let s = sent.clone();
    let sink: Arc<dyn MessageSink> = Arc::new(move |_: Option<&HttpService>, r: Option<&HttpMessage>, _: Option<&HttpMessage>, c: Option<&str>| {
        let line = r.map(HttpMessage::start_line).unwrap_or_default();
        s.lock().unwrap().push(("repeater".to_string(), line, c.map(String::from)));
    });
    ctx.register_sink("repeater", sink);
    sent
}

#[test]
fn the_node_menus_read_as_the_reference() {
    let _turn = serial();
    let (ctx, t, _ev) = tool();
    let s = traffic(&ctx, &t);
    sinks(&ctx);
    let rows = t.tree();
    let tail = ["-", "View > Left/right split | Top/bottom split | Tabs", "Show new site map window", "-", "Site map documentation"];
    let mut host = vec![
        "# https://shop.test/",
        "-",
        "Add to scope",
        "-",
        "Expand branch",
        "Expand requested items",
        "-",
        "Delete host",
        "Copy URLs in this host",
        "Copy links in this host",
        "Save items",
    ];
    host.extend(tail);
    assert_eq!(labels(&t.node_menu(rows[0].key)), host, "a tool that needs one request is left out");

    let mut item = vec![
        "# https://shop.test/a/b?x=1",
        "-",
        "Add to scope",
        "-",
        "Expand branch",
        "Expand requested items",
        "-",
        "Send to Repeater",
        "Show response in browser",
        "Request in browser",
        "-",
        "Delete item",
        "Copy URL",
        "Copy as curl command (bash)",
        "Copy links",
        "Save item",
    ];
    item.extend(tail);
    assert_eq!(labels(&t.node_menu(row(&rows, "?x=1").key)), item);

    let folder = labels(&t.node_menu(row(&rows, "a").key));
    assert_eq!(folder[0], "# /a");
    for l in ["Delete branch", "Copy URLs in this branch", "Copy links in this branch"] {
        assert!(folder.contains(&l.to_string()), "{l}");
    }
    let link = labels(&t.node_menu(row(&rows, "about").key));
    for l in ["Copy links [off]", "Request in browser"] {
        assert!(link.contains(&l.to_string()), "{l}");
    }
    assert!(!link.contains(&"Show response in browser".to_string()), "a link has no response");

    let two = [row(&rows, "about").key, row(&rows, "a").key];
    assert_eq!(
        labels(&t.tree_menu(two[0], &two)),
        ["(2 items selected)", "-", "Add to scope", "Remove from scope", "-", "Delete selected items", "Copy URLs in selected items", "Save selected items",]
    );
    assert_eq!(labels(&t.tree_menu(two[0], &two[..1]))[0], "# https://shop.test/about");
    assert_eq!(labels(&t.contents_menu(&s.home, &[]).expect("the host stands for it"))[0], "# https://shop.test/");
    assert_eq!(labels(&t.contents_menu(&s.img, &[]).expect("hidden, but in the map"))[0], "# https://shop.test/logo.png");
    assert!(t.contents_menu(&page("/", "200 OK", "text/html", ""), &[]).is_none(), "the proxy history's menu instead");
}

#[test]
fn menu_items_do_their_part_and_leave_the_rest_to_the_view() {
    let _turn = serial();
    let (ctx, t, ev) = tool();
    let s = traffic(&ctx, &t);
    let sent = sinks(&ctx);
    let rows = t.tree();
    let host = t.node_menu(rows[0].key);
    let q = t.node_menu(row(&rows, "?x=1").key);

    assert_eq!(
        clip(t.perform(action(&host, "Copy URLs in this host"))),
        "https://shop.test/\nhttps://shop.test/about\nhttps://shop.test/a/b?x=1\nhttps://shop.test/logo.png\nhttps://shop.test/nope"
    );
    assert_eq!(clip(t.perform(action(&q, "Copy URL"))), "https://shop.test/a/b?x=1");
    assert!(clip(t.perform(action(&q, "Copy as curl command (bash)"))).starts_with("curl -i -s -k -X 'GET' "));
    assert!(clip(t.perform(action(&host, "Copy links in this host"))).contains("https://shop.test/about"));

    assert!(t.perform(action(&q, "Send to Repeater")).is_none());
    assert_eq!(*sent.lock().unwrap(), [("repeater".to_string(), "GET /a/b?x=1 HTTP/1.1".to_string(), None)]);

    let (b, a) = (row(&rows, "b").key, row(&rows, "a").key);
    assert!(matches!(t.perform(action(&host, "Expand requested items")), Some(TargetEffect::Expand(k)) if k == [b, a, rows[0].key]));
    assert!(matches!(t.perform(action(&host, "Expand branch")), Some(TargetEffect::ExpandBranch)));
    assert_eq!(t.tree_branch(rows[0].key), [rows[0].key, row(&rows, "about").key, a, b, row(&rows, "?x=1").key]);
    assert!(matches!(t.perform(action(&q, "Save item")), Some(TargetEffect::SaveItemsDialog(v)) if Arc::ptr_eq(&v[0], &s.item)));
    assert!(matches!(t.perform(TargetAction::View(1)), Some(TargetEffect::ViewMode(1))));
    assert!(matches!(t.perform(action(&q, "Show new site map window")), Some(TargetEffect::NewWindow)));
    assert!(matches!(t.perform(action(&q, "Site map documentation")), Some(TargetEffect::OpenUrl(u)) if u.ends_with("#readme")));

    // Deleting a branch takes it out of the map, and marks its items so they stay out.
    taken(&ev);
    assert!(t.perform(action(&t.node_menu(a), "Delete branch")).is_none());
    assert!(s.item.off_site_map());
    assert!(!s.home.off_site_map());
    assert!(taken(&ev).contains(&TargetEvent::Tree));
    assert_eq!(outline(&t.tree()), ["shop.test", "  about", "cdn.other", "  lib.js"]);
    assert_eq!(t.items().len(), 2, "the selected host's rows lost the item");
    // The same address requested again is a new item, and returns.
    record(&ctx, &page("/a/b?x=1", "200 OK", "text/html", "<p>again</p>"));
    t.sync_tick();
    assert_eq!(outline(&t.tree()), SHOP);
}

#[test]
fn ask_ai_comes_first_and_takes_the_requested_items_of_every_chosen_node_once() {
    let _turn = serial();
    let (ctx, t, _ev) = tool();
    traffic(&ctx, &t);
    let sent = sinks(&ctx);
    let for_agent = sent.clone();
    let sink: Arc<dyn MessageSink> = Arc::new(move |_: Option<&HttpService>, r: Option<&HttpMessage>, _: Option<&HttpMessage>, _: Option<&str>| {
        for_agent.lock().unwrap().push(("agent".to_string(), r.map(HttpMessage::start_line).unwrap_or_default(), None));
    });
    ctx.register_sink("agent", sink.clone());
    let rows = t.tree();
    let asked = |menu: &[TargetMenuItem]| {
        assert_eq!(labels(menu)[2..4], ["Ask AI", "-"]);
        assert!(!labels(menu).contains(&"Send to Agent".to_string()));
        assert!(t.perform(action(menu, "Ask AI")).is_none());
        std::mem::take(&mut *sent.lock().unwrap()).into_iter().map(|(tool, line, _)| format!("{tool} {line}")).collect::<Vec<_>>()
    };
    let (host, about, a, q) = (rows[0].key, row(&rows, "about").key, row(&rows, "a").key, row(&rows, "?x=1").key);
    assert_eq!(asked(&t.node_menu(q)), ["agent GET /a/b?x=1 HTTP/1.1"]);
    // The item is under both of the chosen branches, and the link was never requested.
    assert_eq!(asked(&t.tree_menu(a, &[about, a, q])), ["agent GET /a/b?x=1 HTTP/1.1"]);
    let all = asked(&t.node_menu(host));
    assert!(all.len() > 1 && all.contains(&"agent GET / HTTP/1.1".to_string()) && !all.iter().any(|l| l.contains("/about")), "{all:?}");
    let links = [about, row(&rows, "lib.js").key];
    assert!(labels(&t.tree_menu(about, &links)).contains(&"Ask AI [off]".to_string()), "nothing of these was requested");
    // A link alone can be asked about; there is no exchange of it to scan.
    ctx.register_sink(MessageActions::SCANNER, sink.clone());
    ctx.register_sink(MessageActions::FINDINGS, sink);
    assert_eq!(labels(&t.node_menu(about))[2..5], ["Ask AI", "AI scan [off]", "Add to finding [off]"]);
    assert_eq!(labels(&t.node_menu(q))[2..5], ["Ask AI", "AI scan", "Add to finding"]);
}

#[test]
fn a_crawl_starts_from_a_host_a_folder_or_a_page() {
    let _turn = serial();
    let (ctx, t, _ev) = tool();
    traffic(&ctx, &t);
    let rows = t.tree();
    let (host, a, q) = (rows[0].key, row(&rows, "a").key, row(&rows, "?x=1").key);
    assert!(!labels(&t.node_menu(host)).contains(&MessageActions::CRAWL.to_string()), "nothing crawls");
    let lines: Arc<Mutex<Vec<String>>> = Arc::default();
    let heard = lines.clone();
    let sink = move |s: Option<&HttpService>, r: Option<&HttpMessage>, _: Option<&HttpMessage>, _: Option<&str>| {
        heard.lock().unwrap().push(format!("{} {}", s.map(HttpService::url).unwrap_or_default(), r.map(HttpMessage::start_line).unwrap_or_default()));
    };
    ctx.register_sink(MessageActions::CRAWLER, Arc::new(sink));
    for node in [host, a, q] {
        assert!(t.perform(action(&t.node_menu(node), MessageActions::CRAWL)).is_none());
    }
    let expected = ["GET / HTTP/1.1", "GET /a HTTP/1.1", "GET /a/b?x=1 HTTP/1.1"].map(|line| format!("{} {line}", page("/", "200 OK", "text/html", "").service().url()));
    assert_eq!(*lines.lock().unwrap(), expected);
}

#[test]
fn a_second_window_mirrors_the_map_until_it_is_closed() {
    let _turn = serial();
    let (ctx, t, _ev) = tool();
    traffic(&ctx, &t);
    let w = TargetTool::new_window(&ctx);
    assert!(w.secondary() && !t.secondary());
    // Replayed from the history: every exchange first, then the links found in them.
    assert_eq!(outline(&w.tree()), ["shop.test", "  a", "    b", "      ?x=1", "  about", "cdn.other", "  lib.js"]);
    let wev = listen(&w);
    record(&ctx, &page("/next", "200 OK", "text/html", "<a href='/deeper'>d</a>"));
    assert_eq!(taken(&wev), [TargetEvent::SyncPending]);
    w.sync_tick();
    assert!(outline(&w.tree()).contains(&"  deeper".to_string()), "the window follows the links");
    taken(&wev);
    w.close();
    record(&ctx, &page("/later", "200 OK", "text/html", ""));
    assert!(taken(&wev).is_empty(), "a closed window hears nothing");
}

#[test]
fn a_reload_replaces_the_map() {
    let _turn = serial();
    let (ctx, t, _ev) = tool();
    traffic(&ctx, &t);
    ctx.site_map_changed(&page("/queued", "200 OK", "text/html", ""));
    let fresh = page("/fresh", "200 OK", "text/html", "<a href='/linked'>l</a>");
    let old = t.tree()[0].key;
    ctx.site_map_reloaded(&[fresh]);
    assert!(!t.sync_tick(), "the reload dropped what was queued");
    let rows = t.tree();
    assert_ne!(rows[0].key, old, "a view still holding the old map's key reaches nothing with it");
    assert_eq!(outline(&rows), ["shop.test", "  fresh", "  linked"]);
    assert_eq!(t.selection(), [rows[0].key]);
}

#[test]
fn traffic_from_before_the_page_is_built_is_announced_to_it() {
    let _turn = serial();
    let ctx = SuiteContext::new();
    let t = TargetTool::new();
    t.init(&ctx);
    record(&ctx, &page("/early", "200 OK", "text/html", ""));
    let ev = listen(&t);
    t.build_site_map();
    assert!(taken(&ev).contains(&TargetEvent::SyncPending), "the page starts its ticks");
    t.sync_tick();
    assert_eq!(outline(&t.tree()), ["shop.test", "  early"]);
}

#[test]
fn a_stamp_reads_as_time_then_date() {
    let s = stamp(40 * 86_400_000 + 12 * 3_600_000);
    let parts: Vec<&str> = s.split(' ').collect();
    assert_eq!(parts.len(), 4, "{s}");
    assert_eq!(parts[0].len(), 8);
    assert_eq!(&parts[2..], ["Feb", "1970"]);
}

#[test]
fn a_tick_runs_the_contents_filter_again_and_tells_the_table_only_when_rows_change() {
    let _turn = serial();
    let (ctx, t, ev) = tool();
    let s = traffic(&ctx, &t);
    s.home.set_notes("start here");
    let mut f = t.filter();
    f.notes_only = true;
    t.apply_filter(&f);
    let urls = |t: &TargetTool| t.items().iter().map(|i| i.entry.url()).collect::<Vec<_>>();
    assert_eq!(urls(&t), ["https://shop.test/"]);
    taken(&ev);

    // Unrelated traffic, nothing under the selection changed: the table is left alone.
    let other = HttpService::new("other.test", 443, true);
    record(&ctx, &Arc::new(LogEntry::new("proxy", other.clone(), req(&other, "/x"))));
    while t.sync_tick() {}
    assert!(!taken(&ev).iter().any(|e| matches!(e, TargetEvent::Items { .. })));

    // A note added elsewhere (Proxy history) shows on the next tick, whatever traffic caused it.
    s.item.set_notes("and here");
    record(&ctx, &Arc::new(LogEntry::new("proxy", other.clone(), req(&other, "/y"))));
    while t.sync_tick() {}
    assert!(taken(&ev).contains(&TargetEvent::Items { first: false }));
    assert_eq!(urls(&t), ["https://shop.test/", "https://shop.test/a/b?x=1"]);
}

#[test]
fn a_host_deleted_from_the_map_is_not_rebuilt_from_the_links_on_its_own_pages() {
    let _turn = serial();
    let (ctx, t, _ev) = tool();
    let home = page("/", "200 OK", "text/html", "<a href='/about'>a</a><a href='https://cdn.other/lib.js'>b</a>");
    home.set_off_site_map(true);
    ctx.site_map_reloaded(&[home]);
    assert!(t.tree().is_empty(), "{:?}", outline(&t.tree()));
}

#[test]
fn a_deleted_host_stays_out_on_reopen_when_a_url_was_requested_twice() {
    let _turn = serial();
    let (ctx, t, _ev) = tool();
    record(&ctx, &page("/dup", "200 OK", "text/html", ""));
    record(&ctx, &page("/dup", "200 OK", "text/html", ""));
    while t.sync_tick() {}
    t.perform(TargetAction::DeleteNode(t.tree()[0].key));
    ctx.site_map_reloaded(&ctx.store().all());
    assert!(t.tree().is_empty(), "{:?}", outline(&t.tree()));
}

#[test]
fn links_found_on_a_page_take_no_history_numbers_and_are_not_recorded() {
    let _turn = serial();
    let (ctx, t, _ev) = tool();
    let home = page("/", "200 OK", "text/html", "<a href='/about'>a</a><a href='https://cdn.other/lib.js'>b</a>");
    record(&ctx, &home);
    t.sync_tick();
    assert_eq!(page("/next", "200 OK", "text/html", "").number(), home.number() + 1);

    let link = t.items().into_iter().find(|i| i.linked).expect("the link").entry;
    let saved = ctx.change_stamp();
    ctx.store().updated(&link);
    assert_eq!(ctx.change_stamp(), saved, "nothing to save: a link was never recorded");
}
