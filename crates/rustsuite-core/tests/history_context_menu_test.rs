//! The history's right-click menu, its copy formats, and the actions that need no window.

use std::sync::{Arc, Mutex};

use rustsuite_core::core::{Bytes, HttpMessage, HttpService, LogEntry, MessageSink, Settings, SuiteContext};
use rustsuite_core::proxy::{HistoryChange, HistoryContextMenu as Menu, HistoryMenuAction as A, HistoryMenuEntry as E, HistoryModel, Swatch};
use rustsuite_core::ui::MessageActions;

/// The tool, the request's first line, whether a response came, the caption.
type Sent = Arc<Mutex<Vec<(String, Option<String>, bool, Option<String>)>>>;

struct Sink {
    tool: &'static str,
    sent: Sent,
}

impl MessageSink for Sink {
    fn receive(&self, _: Option<&HttpService>, req: Option<&HttpMessage>, resp: Option<&HttpMessage>, caption: Option<&str>) {
        let line = req.map(|r| Bytes::str(r.raw()).lines().next().unwrap_or_default().to_string());
        self.sent.lock().unwrap().push((self.tool.to_string(), line, resp.is_some(), caption.map(str::to_string)));
    }
}

/// The reference tools out of their order, and one tool only RustSuite has.
fn context() -> (Arc<SuiteContext>, Sent) {
    let _ = Settings::in_memory();
    let ctx = SuiteContext::new();
    let sent: Sent = Arc::default();
    for tool in ["repeater", "notes", "intruder"] {
        ctx.register_sink(tool, Arc::new(Sink { tool, sent: sent.clone() }));
    }
    (ctx, sent)
}

fn entry(path: &str, body: Option<&str>) -> Arc<LogEntry> {
    let e = LogEntry::new("proxy", HttpService::new("example.com", 443, true), HttpMessage::new(Bytes::bytes(&format!("GET {path} HTTP/1.1\r\nHost: example.com\r\n\r\n"))));
    if let Some(body) = body {
        e.set_response(HttpMessage::new(Bytes::bytes(&format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n{body}"))));
    }
    Arc::new(e)
}

/// The menu as text: "-" for a separator, "label [key]" for an item with a key, a submenu as
/// "label > a | b".
fn texts(entries: &[E]) -> Vec<String> {
    entries
        .iter()
        .map(|e| match e {
            E::Heading(t) => format!("# {t}"),
            E::Separator => "-".into(),
            E::Item(i) => match &i.accel {
                Some(k) => format!("{} [{k}]", i.label),
                None => i.label.clone(),
            },
            E::Submenu { label, entries } => format!("{label} > {}", texts(entries).join(" | ")),
        })
        .collect()
}

const HIGHLIGHT_ROWS: &str =
    "Highlight > example.com | example.com | example.com | example.com | example.com | example.com | example.com | example.com | example.com | example.com";

#[test]
fn one_entry_gets_every_item_in_the_reference_order() {
    let (ctx, _) = context();
    let e = entry("/a?x=1", Some("<a href='/next'>"));
    let got = texts(&Menu::entries(&ctx, &[e], true, true));
    let want = [
        "# https://example.com/a?x=1",
        "-",
        "Add to scope",
        "-",
        "Send to Intruder [Ctrl+I]",
        "Send to Repeater [Ctrl+R]",
        // The browser rows come after the reference tools, before the tools only RustSuite has.
        "Open response in browser",
        "Request in browser > In original session | In current browser session",
        "Send to Notes",
        "-",
        "Show new history window",
        "-",
        "Add notes",
        HIGHLIGHT_ROWS,
        "Delete item",
        "Clear history",
        "Copy URL",
        "Copy as curl command (bash)",
        "Copy links in response",
        "Save item",
        "Add to site map",
        "-",
        "Proxy history documentation",
    ];
    assert_eq!(got, want);
}

#[test]
fn several_entries_speak_of_the_selection_and_a_table_without_the_model_drops_its_items() {
    let (ctx, _) = context();
    // The first entry has no response: nothing that needs one is offered.
    let sel = [entry("/one", None), entry("/two", Some(""))];
    let got = texts(&Menu::entries(&ctx, &sel, false, false));
    assert!(got.contains(&"Add selection to scope".to_string()), "{got:?}");
    assert!(got.contains(&"Copy selected URLs".to_string()), "{got:?}");
    for gone in ["Open response in browser", "Copy links in response", "Show new history window", "Clear history", "Delete item", "Delete selected items"] {
        assert!(!got.contains(&gone.to_string()), "{gone} offered: {got:?}");
    }
    // With a remover, deleting speaks of the selection too.
    let with_remover = texts(&Menu::entries(&ctx, &sel, false, true));
    assert!(with_remover.contains(&"Delete selected items".to_string()), "{with_remover:?}");
    // No tool beyond the reference ones: the browser rows close the "Send to" items.
    let bare = SuiteContext::new();
    let rows = texts(&Menu::entries(&bare, &sel[..1], true, true));
    let at = rows.iter().position(|t| t.starts_with("Request in browser")).expect("browser rows");
    assert_eq!(&rows[at - 1], "-", "nothing to send to: the browser rows follow the scope item's separator");
    assert_eq!(&rows[at + 1], "-");
}

#[test]
fn no_entry_gets_no_menu_and_an_entry_in_scope_offers_its_removal() {
    let (ctx, _) = context();
    assert!(Menu::entries(&ctx, &[], true, true).is_empty());
    let e = entry("/in", None);
    Menu::add_to_scope(&ctx, std::slice::from_ref(&e));
    assert!(ctx.scope().is_entry_in_scope(&e));
    let got = texts(&Menu::entries(&ctx, std::slice::from_ref(&e), true, true));
    assert_eq!(got[2], "Remove from scope");
    // Several entries never offer the removal, even in scope.
    let two = texts(&Menu::entries(&ctx, &[e.clone(), e.clone()], true, true));
    assert_eq!(two[2], "Add selection to scope");
    Menu::remove_from_scope(&ctx, &e);
    assert!(!ctx.scope().is_entry_in_scope(&e));
}

#[test]
fn a_key_is_shown_only_where_the_action_is_bound_or_its_default_is_free() {
    assert_eq!(Menu::accelerator(None, "Send to Repeater", Some("Ctrl+R")).as_deref(), Some("Ctrl+R"));
    // A label that is no action takes its default only while no action has that key.
    assert_eq!(Menu::accelerator(None, "Send to Repeater (request)", Some("Ctrl+R")), None);
    assert_eq!(Menu::accelerator(None, "Unnamed", Some("Ctrl+Shift+F12")).as_deref(), Some("Ctrl+Shift+F12"));
    assert_eq!(Menu::accelerator(None, "Copy URL", None), None);
}

#[test]
fn the_highlight_rows_carry_their_colours_and_set_every_entry() {
    let (ctx, _) = context();
    let sel = [entry("/a", None), entry("/b", None)];
    let menu = Menu::entries(&ctx, &sel, true, true);
    let rows = menu
        .iter()
        .find_map(|e| match e {
            E::Submenu { label, entries } if label == "Highlight" => Some(entries.clone()),
            _ => None,
        })
        .expect("the Highlight submenu");
    let swatches: Vec<_> = rows
        .iter()
        .map(|r| match r {
            E::Item(i) => (i.swatch, i.action.clone()),
            other => panic!("not an item: {other:?}"),
        })
        .collect();
    assert_eq!(swatches[0], (Some(Swatch::Dashed), A::Highlight("none")));
    assert_eq!(swatches[1], (Some(Swatch::Colour("#ff6b6b")), A::Highlight("red")));
    assert_eq!(swatches[9], (Some(Swatch::Colour("#ced4da")), A::Highlight("grey")));
    Menu::highlight(&ctx, &sel, "cyan");
    assert!(sel.iter().all(|e| e.highlight() == "cyan"));
    Menu::highlight(&ctx, &sel, "none");
    assert!(sel.iter().all(|e| e.highlight().is_empty()));
}

#[test]
fn sending_reaches_the_sinks() {
    let (ctx, sent) = context();
    let sel = [entry("/a", Some("x")), entry("/b", None)];
    MessageActions::send_entries(&ctx, "repeater", &sel);
    let got = sent.lock().unwrap().clone();
    assert_eq!(got, vec![("repeater".into(), Some("GET /a HTTP/1.1".into()), true, None), ("repeater".into(), Some("GET /b HTTP/1.1".into()), false, None),]);
}

#[test]
fn ask_ai_comes_first_and_takes_every_chosen_entry_up_to_what_a_model_can_read() {
    let (ctx, sent) = context();
    let sel: Vec<_> = (0..MessageActions::MAX_ASKED + 2).map(|i| entry(&format!("/{i}"), None)).collect();
    assert!(!texts(&Menu::entries(&ctx, &sel, true, true)).iter().any(|t| t.contains("Ask AI")), "there is no agent to ask");
    ctx.register_sink("agent", Arc::new(Sink { tool: "agent", sent: sent.clone() }));
    ctx.register_sink(MessageActions::SCANNER, Arc::new(Sink { tool: MessageActions::SCANNER, sent: sent.clone() }));
    let menu = Menu::entries(&ctx, &sel[..2], true, true);
    let got = texts(&menu);
    assert_eq!(got[2..6], ["Ask AI [Ctrl+Shift+A]", "AI scan", "-", "Add selection to scope"]);
    assert_eq!(got.iter().filter(|t| ["AI", "gent", "Ai-"].iter().any(|s| t.contains(s))).count(), 2, "and not again below: {got:?}");
    for (at, tool) in [(2, "agent"), (3, MessageActions::SCANNER)] {
        let E::Item(item) = &menu[at] else { panic!("not an item") };
        assert_eq!(item.action, A::SendTo { tool: tool.into() });
    }

    MessageActions::send_entries(&ctx, "agent", &sel[..2]);
    let lines: Vec<_> = std::mem::take(&mut *sent.lock().unwrap()).into_iter().map(|s| s.1.unwrap()).collect();
    assert_eq!(lines, ["GET /0 HTTP/1.1", "GET /1 HTTP/1.1"]);
    assert!(ctx.alerts().is_empty());

    // A finding may be about more than a model can read.
    ctx.register_sink(MessageActions::FINDINGS, Arc::new(Sink { tool: MessageActions::FINDINGS, sent: sent.clone() }));
    let menu = Menu::entries(&ctx, &sel, true, true);
    assert_eq!(texts(&menu)[2..6], ["Ask AI [Ctrl+Shift+A]", "AI scan", "Add to finding", "-"]);
    let E::Item(item) = &menu[4] else { panic!("not an item") };
    assert_eq!(item.action, A::SendTo { tool: MessageActions::FINDINGS.into() });
    MessageActions::send_entries(&ctx, MessageActions::FINDINGS, &sel);
    assert_eq!(std::mem::take(&mut *sent.lock().unwrap()).len(), sel.len());
    assert!(ctx.alerts().is_empty());
    MessageActions::send_entries(&ctx, "agent", &sel);
    assert_eq!(sent.lock().unwrap().len(), MessageActions::MAX_ASKED);
    assert_eq!(ctx.alerts()[0].message, "Only the first 50 of 52 messages were taken");
}

#[test]
fn adding_an_item_deleted_from_the_site_map_brings_it_back() {
    let (ctx, _) = context();
    let e = entry("/gone", Some("x"));
    e.set_off_site_map(true);
    Menu::add_to_site_map(&ctx, std::slice::from_ref(&e));
    let mut map = rustsuite_core::target::SiteMap::new();
    map.add(&e);
    assert_eq!(map.node(map.root()).unwrap().children.len(), 1, "its host is in the map");
}

#[test]
fn the_copy_formats_are_the_references() {
    let e = LogEntry::new(
        "proxy",
        HttpService::new("example.com", 443, true),
        HttpMessage::new(Bytes::bytes("POST /';id;' HTTP/1.1\r\nHost: example.com\r\nX-Note: it\\'s\r\n\r\n{\"a\":\"x\\ny\"}")),
    );
    e.set_response(HttpMessage::new(Bytes::bytes("HTTP/1.1 200 OK\r\n\r\n<a HREF = \"/a\"><img src='/b.png'><form action=\"/a\"><a href=\"#top\"><a href='/c#frag'>")));
    assert_eq!(Menu::curl(&e), r#"curl -i -s -k -X 'POST' -H 'Host: example.com' -H 'X-Note: it\'\''s' --data-raw '{"a":"x\ny"}' 'https://example.com/'\'';id;'\'''"#);
    assert_eq!(Menu::links(&e), "/a\n/b.png\n/c");
    let sel = [Arc::new(e), entry("/x", None)];
    assert_eq!(Menu::urls(&sel), "https://example.com/';id;'\nhttps://example.com/x");
    let bytes = Menu::item_bytes(&sel[1]);
    assert_eq!(Bytes::str(&bytes), "GET /x HTTP/1.1\r\nHost: example.com\r\n\r\n\n\n");
    let none = LogEntry::new("proxy", HttpService::new("example.com", 80, false), None::<HttpMessage>);
    assert_eq!(Menu::curl(&none), "");
}

#[test]
fn saving_an_item_says_why_when_it_cannot() {
    let dir = std::env::temp_dir().join(format!("history-menu-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let e = entry("/a", Some("body"));
    let path = dir.join("item.txt");
    Menu::save_item(&e, &path).expect("saved");
    assert!(std::fs::read(&path).unwrap().ends_with(b"\n\nHTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\nbody"));
    let missing = dir.join("no-such-folder").join("item.txt");
    let os = std::fs::File::create(&missing).unwrap_err().to_string();
    let reason = &os[..os.find(" (os error").unwrap()];
    assert_eq!(Menu::save_item(&e, &missing), Err(format!("{} ({reason})", missing.display())));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn the_model_tells_its_listeners_of_a_change_without_filtering_again() {
    let model = HistoryModel::new(None);
    let heard = Arc::new(Mutex::new(Vec::new()));
    let h = heard.clone();
    model.add_listener(Arc::new(move |c| h.lock().unwrap().push(c)));
    model.add(&entry("/a", None));
    model.fire_data_changed();
    assert_eq!(*heard.lock().unwrap(), vec![HistoryChange::RowsInserted(0, 0), HistoryChange::DataChanged]);
}
