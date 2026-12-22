use rustsuite_core::core::{Bytes, HttpMessage, HttpService, MessageSink, Settings, SuiteContext};
use rustsuite_core::ui::{EditorMenuEntry, EditorMenuEnv, EditorMenuIcon, MessageEditorModel};
use std::sync::{Arc, Mutex};

fn labels(menu: &[EditorMenuEntry]) -> Vec<String> {
    menu.iter().map(|e| e.label().unwrap_or("-").to_string()).collect()
}

fn message(text: &str) -> Option<HttpMessage> {
    Some(HttpMessage::new(Bytes::bytes(text)))
}

#[test]
fn a_request_shown_beside_a_response_offers_what_is_done_with_the_response_and_the_marked_items_carry_icons() {
    let svc = HttpService::new("a.test", 443, true);
    let mut req = MessageEditorModel::new(None, MessageEditorModel::REQUEST, true);
    let mut resp = MessageEditorModel::new(None, MessageEditorModel::RESPONSE, false);
    let paired = |resp: &MessageEditorModel| EditorMenuEnv { related_response: Some(resp.message().clone()), ..Default::default() };
    req.set_message(Some(svc.clone()), message("GET /p HTTP/1.1\r\nHost: a.test\r\n\r\n"), None);
    let before = labels(&req.build_menu(&paired(&resp)));
    resp.set_message(Some(svc), message("HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n"), None);
    let menu = req.build_menu(&paired(&resp));
    let after = labels(&menu);
    let icon_of = |label: &str| menu.iter().find(|e| e.label() == Some(label)).and_then(EditorMenuEntry::icon);

    let has = |got: &[String], l: &str| got.iter().any(|g| g == l);
    assert!(!has(&before, "Open response in browser") && !has(&before, "Copy links in response"), "nothing for a response before there is one");
    assert!(has(&after, "Open response in browser") && has(&after, "Copy links in response"), "the response items once there is one");
    assert!(icon_of("Save item").is_some(), "Save item carries an icon");
    assert!(icon_of("Request in browser").is_none(), "Request in browser carries none");
}

#[test]
fn ask_ai_comes_first_and_hands_over_the_exchange_and_the_selected_text() {
    type Got = Arc<Mutex<Vec<[Option<String>; 3]>>>;
    Settings::in_memory();
    let (ctx, got) = (SuiteContext::new(), Got::default());
    let g = got.clone();
    let sink: Arc<dyn MessageSink> = Arc::new(move |_: Option<&HttpService>, req: Option<&HttpMessage>, resp: Option<&HttpMessage>, caption: Option<&str>| {
        let text = |m: Option<&HttpMessage>| m.map(|m| Bytes::str(m.raw()));
        g.lock().unwrap().push([text(req), text(resp), caption.map(str::to_string)]);
    });
    ctx.register_sink("agent", sink.clone());
    ctx.register_sink("ai-scan", sink.clone());
    let (req, resp) = ("GET /p HTTP/1.1\r\n\r\n", "HTTP/1.1 200 OK\r\n\r\nhi");
    let mut ed = MessageEditorModel::new(Some(ctx.clone()), MessageEditorModel::REQUEST, false);
    let env = EditorMenuEnv { selection: "/p".into(), related_response: message(resp), ..Default::default() };
    assert!(!labels(&ed.build_menu(&env)).contains(&"Ask AI".to_string()), "there is no message yet");
    // Without a service there is nothing to send to another tool, but it can be asked about.
    ed.set_message(None, message(req), None);
    let menu = ed.build_menu(&env);
    assert_eq!(labels(&menu)[..2], ["Ask AI", "-"]);
    assert_eq!(menu[0].icon(), Some(EditorMenuIcon::Sparkle));
    let own = |s: &str| Some(s.to_string());
    ed.perform_label("Ask AI", &env);
    assert_eq!(std::mem::take(&mut *got.lock().unwrap()), [[own(req), own(resp), None], [None, own("/p"), own("Selected text")]]);

    // A scan takes the exchange alone, and only of a request that says where it goes.
    ed.set_message(Some(HttpService::new("", 443, true)), message(req), None);
    assert!(!labels(&ed.build_menu(&env)).contains(&"AI scan".to_string()));
    ed.set_message(Some(HttpService::new("a.test", 443, true)), message(req), None);
    assert_eq!(labels(&ed.build_menu(&env))[..3], ["Ask AI", "AI scan", "-"]);
    ed.perform_label("AI scan", &env);
    assert_eq!(std::mem::take(&mut *got.lock().unwrap()), [[own(req), own(resp), None]]);

    // So does a finding, which has its response with it.
    ctx.register_sink("issue", sink);
    assert_eq!(labels(&ed.build_menu(&env))[..4], ["Ask AI", "AI scan", "Add to finding", "-"]);
    ed.perform_label("Add to finding", &env);
    assert_eq!(std::mem::take(&mut *got.lock().unwrap()), [[own(req), own(resp), None]]);

    // Of a request edited since, what was sent goes, wherever the editor points now.
    let mut edited = MessageEditorModel::new(Some(ctx.clone()), MessageEditorModel::REQUEST, true);
    edited.set_message(None, message("GET /later HTTP/1.1\r\n\r\n"), None);
    let after = EditorMenuEnv { answered: Some((HttpService::new("a.test", 443, true), message(req).unwrap())), ..env.clone() };
    assert!(!labels(&edited.build_menu(&env)).contains(&"Add to finding".to_string()));
    assert_eq!(labels(&edited.build_menu(&after))[..2], ["Ask AI", "Add to finding"]);
    edited.perform_label("Add to finding", &after);
    edited.perform_label("Add to finding", &EditorMenuEnv { related_response: Some(HttpMessage::default()), ..after.clone() });
    assert_eq!(std::mem::take(&mut *got.lock().unwrap()), [[own(req), own(resp), None], [own(req), None, None]], "no answer came to the second");
    assert!(!labels(&ed.build_menu(&EditorMenuEnv { link: true, ..Default::default() })).contains(&"Add to finding".to_string()), "nobody sent it");

    // A history entry goes as one, with its number.
    let entry = ctx.record("proxy", HttpService::new("a.test", 443, true), message("GET /entry HTTP/1.1\r\n\r\n"));
    ed.perform_label("Ask AI", &EditorMenuEnv { entry: Some(entry), ..Default::default() });
    assert_eq!(*got.lock().unwrap(), [[own("GET /entry HTTP/1.1\r\n\r\n"), None, None]]);
}

#[test]
fn an_editable_request_has_the_references_editing_and_saving_items_in_its_order() {
    let mut ed = MessageEditorModel::new(None, MessageEditorModel::REQUEST, true);
    ed.set_message(Some(HttpService::new("a.test", 443, true)), message("GET /p?x=1 HTTP/1.1\r\nHost: a.test\r\n\r\n"), None);
    ed.set_tool_docs(Some("Repeater"));
    ed.set_history_saver(true);
    assert_eq!(
        labels(&ed.build_menu(&EditorMenuEnv::default())),
        [
            "Request in browser",
            "-",
            "Change request method",
            "Cut",
            "Paste host / URL as request",
            "Copy",
            "Copy prettified",
            "Save selected text to file",
            "Paste",
            "Paste text from file",
            "URL-encode as you type",
            "Convert selection",
            "Change body encoding",
            "-",
            "Save entire history",
            "Copy URL",
            "Copy as curl command (bash)",
            "Save item",
            "-",
            "Message editor documentation",
            "Repeater documentation",
        ],
        "items"
    );
}

#[test]
fn a_host_or_a_url_becomes_a_get_for_it_other_text_does_not() {
    let raw = |t: &str| MessageEditorModel::request_for(Some(t)).map(|m| Bytes::str(m.raw()));
    assert_eq!(raw("https://a.test/x/y?q=1").as_deref(), Some("GET /x/y?q=1 HTTP/1.1\r\nHost: a.test\r\n\r\n"), "url");
    assert_eq!(raw("a.test:8080").as_deref(), Some("GET / HTTP/1.1\r\nHost: a.test:8080\r\n\r\n"), "host and port");
    assert!(raw("two words").is_none(), "not an address");
    assert!(raw("ftp://a.test/").is_none(), "not http");
}
