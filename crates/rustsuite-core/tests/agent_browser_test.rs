//! The agent at work in the built-in browser, with a provider and a site on this machine. One test, because it sets
//! environment variables; it needs a browser and passes without one where there is none.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rustsuite_core::agent::chats::{Chat, Chats, Line, Reply, State};
use rustsuite_core::agent::tools;
use rustsuite_core::agent::trace::Did;
use rustsuite_core::browser::Agent;
use rustsuite_core::core::{HttpService, Settings, SuiteContext, ToolModule};
use rustsuite_core::proxy::{EmbeddedBrowser, ProxyServer};
use serde_json::{Value, json};

struct Proxy(Arc<ProxyServer>);

impl ToolModule for Proxy {
    fn name(&self) -> String {
        "proxy".into()
    }

    fn proxy_server(&self) -> Option<Arc<ProxyServer>> {
        Some(self.0.clone())
    }
}

/// A server that answers every connection on a thread of its own with what `reply` makes of the head and the body.
fn serve(reply: impl Fn(&str, &str) -> String + Send + Sync + 'static) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let reply = Arc::new(reply);
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let reply = reply.clone();
            std::thread::spawn(move || {
                let mut r = BufReader::new(&stream);
                let mut head = String::new();
                while r.read_line(&mut head).unwrap_or(0) > 2 {}
                let length = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").and_then(|v| v.trim().parse().ok()));
                let mut body = vec![0; length.unwrap_or(0)];
                let _ = r.read_exact(&mut body);
                let _ = stream.write_all(reply(&head, &String::from_utf8_lossy(&body)).as_bytes());
            });
        }
    });
    port
}

fn http(content_type: &str, body: &str) -> String {
    format!("HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
}

/// An answer of the provider: some text, or a call.
fn answer(text: &str, call: Option<(&str, Value)>) -> String {
    let (block, delta, why) = match call {
        Some((name, input)) => {
            (json!({"type": "tool_use", "id": "t", "name": name, "input": {}}), json!({"type": "input_json_delta", "partial_json": input.to_string()}), "tool_use")
        }
        None => (json!({"type": "text", "text": ""}), json!({"type": "text_delta", "text": text}), "end_turn"),
    };
    let events = [
        json!({"type": "message_start", "message": {"id": "m", "type": "message", "role": "assistant", "model": "claude-opus-5-5", "content": [], "usage": {"input_tokens": 1000, "output_tokens": 1}}}),
        json!({"type": "content_block_start", "index": 0, "content_block": block}),
        json!({"type": "content_block_delta", "index": 0, "delta": delta}),
        json!({"type": "content_block_stop", "index": 0}),
        json!({"type": "message_delta", "delta": {"stop_reason": why}, "usage": {"output_tokens": 10}}),
        json!({"type": "message_stop"}),
    ];
    http("text/event-stream", &events.iter().map(|e| format!("event: {}\ndata: {e}\n\n", e["type"].as_str().unwrap())).collect::<String>())
}

/// The number of the user's tab, in a list of them.
fn theirs(text: &str) -> u64 {
    let line = text.lines().find(|l| l.contains("opened by the user")).unwrap_or_else(|| panic!("none of the user's in\n{text}"));
    line[4..line.find(':').unwrap()].parse().unwrap()
}

/// The number before the element with this text, in what the agent last read.
fn number(text: &str, of: &str) -> u64 {
    let line = text.lines().find(|l| l.starts_with('[') && l.contains(of)).unwrap_or_else(|| panic!("no {of} in\n{text}"));
    line[1..line.find(']').unwrap()].parse().unwrap()
}

fn wait(what: &str, done: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn the_agent_browses_as_the_user_allows() {
    if EmbeddedBrowser::find_binary().is_none() {
        return eprintln!("skipped: no browser is installed");
    }
    let home = std::env::temp_dir().join(format!("rustsuite-agent-browser-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    let partner = serve(|_, _| http("text/html", "<title>Partner</title><p>Not in scope</p>"));
    let site = serve(move |head, body| {
        let page = match head.split(' ').nth(1).unwrap_or_default() {
            "/" => format!(
                "<title>Shop</title><h1>Shop</h1><form method=post action=/login><input name=user placeholder=Name><button>Sign in</button></form><a href='http://localhost:{partner}/'>Out</a><a href=/more target=_blank>More</a>"
            ),
            "/broken" => return "HTTP/1.1 500 Oops\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into(),
            "/export" => return "HTTP/1.1 200 OK\r\nContent-Disposition: attachment; filename=export.csv\r\nContent-Length: 3\r\nConnection: close\r\n\r\na;b".into(),
            "/login" => format!("<title>Hello</title><p>You sent {body}</p>"),
            _ => String::new(),
        };
        http("text/html", &page)
    });
    let service = HttpService::new("127.0.0.1", site.into(), false);
    let url = format!("{}/", service.url());
    // Each step is a call made of what the last one gave.
    type Step = Box<dyn Fn(&str) -> Option<(&'static str, Value)> + Send + Sync>;
    let (at, again, export, broken) = (url.clone(), url.clone(), format!("{url}export"), format!("{url}broken"));
    // The first tab it is told of.
    let tab = |text: &str| text.split("Tab ").nth(1).and_then(|t| t.split(|c: char| !c.is_ascii_digit()).next()).unwrap().parse::<u64>().unwrap();
    let steps: Vec<Step> = vec![
        Box::new(|_| Some(("new_browser_tab", json!({})))),
        Box::new(move |t| Some(("navigate", json!({"tab": tab(t), "url": "http://elsewhere.test/"})))),
        Box::new(|_| Some(("list_browser_tabs", json!({})))),
        Box::new(move |t| Some(("navigate", json!({"tab": tab(t), "url": at})))),
        Box::new(move |t| Some(("use_page", json!({"tab": tab(t), "action": "fill", "element": number(t, "Name"), "text": "eve"})))),
        Box::new(move |t| Some(("hand_over_page", json!({"tab": tab(t), "why": "Type  your name"})))),
        Box::new(move |t| Some(("use_page", json!({"tab": tab(t), "action": "click", "element": number(t, "Sign in")})))),
        Box::new(move |t| Some(("read_page", json!({"tab": tab(t)})))),
        Box::new(|_| None),
        // The second question, about a page of the user's.
        Box::new(|_| Some(("list_browser_tabs", json!({})))),
        Box::new(|t| Some(("read_page", json!({"tab": theirs(t)})))),
        Box::new(move |t| Some(("hand_over_page", json!({"tab": tab(t), "why": "Sign in"})))),
        Box::new(move |t| Some(("use_page", json!({"tab": tab(t), "action": "click", "element": number(t, "Sign in")})))),
        Box::new(|_| None),
        // The third, which it works on by itself, in the tab it has.
        Box::new(|_| Some(("list_browser_tabs", json!({})))),
        Box::new(move |t| Some(("navigate", json!({"tab": tab(t), "url": again})))),
        Box::new(move |t| Some(("use_page", json!({"tab": tab(t), "action": "click", "element": number(t, "Out")})))),
        Box::new(move |t| Some(("hand_over_page", json!({"tab": tab(t), "why": "Sign in"})))),
        Box::new(|_| Some(("edit_scope", json!({"action": "add", "list": "include", "prefix": "http://localhost"})))),
        Box::new(|_| Some(("list_browser_tabs", json!({})))),
        Box::new(move |t| Some(("navigate", json!({"tab": tab(t), "url": format!("http://localhost:{partner}/")})))),
        Box::new(|_| None),
        // And the fourth, when it is to ask again: all the tabs it may have, and no more.
        Box::new(|_| Some(("list_browser_tabs", json!({})))),
        Box::new(move |t| Some(("read_page", json!({"tab": tab(t)})))),
        Box::new(|_| Some(("new_browser_tab", json!({})))),
        Box::new(|_| Some(("new_browser_tab", json!({})))),
        Box::new(|_| Some(("new_browser_tab", json!({})))),
        Box::new(|_| Some(("new_browser_tab", json!({})))),
        Box::new(|_| Some(("new_browser_tab", json!({})))),
        Box::new(move |t| Some(("close_browser_tab", json!({"tab": theirs(t)})))),
        Box::new(|_| Some(("list_browser_tabs", json!({})))),
        Box::new(move |t| Some(("close_browser_tab", json!({"tab": tab(t)})))),
        Box::new(|_| None),
        // The fifth, by itself again: an address that leaves its tab empty, and a tab that opens from one of the user's.
        Box::new(|_| Some(("new_browser_tab", json!({})))),
        Box::new(move |t| Some(("navigate", json!({"tab": tab(t), "url": "back"})))),
        Box::new(move |t| Some(("navigate", json!({"tab": tab(t), "url": export})))),
        Box::new(move |t| Some(("navigate", json!({"tab": tab(t), "url": broken})))),
        Box::new(|_| Some(("list_browser_tabs", json!({})))),
        Box::new(|t| Some(("read_page", json!({"tab": theirs(t)})))),
        Box::new(move |t| Some(("use_page", json!({"tab": tab(t), "action": "click", "element": number(t, "More")})))),
        Box::new(move |t| Some(("close_browser_tab", json!({"tab": tab(t)})))),
        Box::new(|_| None),
    ];
    let told = Arc::new(Mutex::new(Vec::<String>::new()));
    let hears = told.clone();
    let provider = serve(move |_, body| {
        let body: Value = serde_json::from_str(body).unwrap();
        let mut told = hears.lock().unwrap();
        let last = &body["messages"].as_array().unwrap().last().unwrap()["content"];
        let text = last.as_array().and_then(|parts| parts.iter().find(|p| p["type"] == "tool_result")).map(|p| match &p["content"] {
            Value::String(text) => text.clone(),
            parts => parts[0]["text"].as_str().unwrap_or_default().to_string(),
        });
        let step = told.len();
        told.push(text.unwrap_or_default());
        match steps.get(step).and_then(|s| s(&told[step])) {
            Some(call) => answer("", Some(call)),
            None => answer("Done.", None),
        }
    });
    // SAFETY: this binary has one test, and the servers' threads do not touch the environment.
    unsafe {
        std::env::set_var("HOME", &home);
        std::env::set_var("USERPROFILE", &home);
        std::env::set_var("RUSTSUITE_SETTINGS", home.join("settings.json"));
        std::env::set_var("ANTHROPIC_API_KEY", "test-key");
        std::env::set_var("ANTHROPIC_BASE_URL", format!("http://127.0.0.1:{provider}"));
    }
    Settings::in_memory();
    let ctx = SuiteContext::new();
    let server = ProxyServer::new(&ctx, &home.join("ca")).unwrap();
    ctx.register_tool(Arc::new(Proxy(server.clone())));
    ctx.scope().include_url(&service, None, true);

    // Other programs do not get at the user's pages.
    assert!(!tools::builtin().iter().any(|t| t.name.ends_with("_page") || t.name.ends_with("_browser_tab")));
    let mut names: Vec<String> = tools::all().into_iter().map(|t| t.name).collect();
    names.sort();
    assert!(names.windows(2).all(|two| two[0] != two[1]), "each has a name of its own: {names:?}");
    assert_eq!(tools::all().iter().filter(|t| t.group == "Browser").count(), 7);
    assert!(tools::offered().iter().all(|t| t.name != "open_browser"), "it works in its tabs, not in a window of the user's");

    let chats = Chats::new(&ctx);
    let id = chats.send(None, "anthropic/claude-opus-5-5", &[], "Sign in");
    let state = || chats.with(&id, Chat::state).unwrap();
    // The text it is asked with, and the answer to it.
    let mut asked = Vec::new();
    let answers = |reply: Reply, asked: &mut Vec<String>| {
        wait("a question", || chats.question(&id).is_some());
        let (_, _, question) = chats.question(&id).unwrap();
        asked.push(question.meant.clone().unwrap_or_default());
        chats.answer(&id, question.asked, reply);
    };
    answers(Reply::Once, &mut asked);
    answers(Reply::Once, &mut asked);
    let pages = server.browser().chat(&id);
    let page = pages.shown().unwrap();
    assert_eq!(page.now().agent, Some(Agent { chat: id.clone(), name: None }));

    // It asks for the user, who types in the page and gives it back.
    wait("the page is handed over", || page.now().taken);
    assert_eq!(page.now().asked.as_deref(), Some("Type your name"));
    assert_eq!(state(), State::Working);
    page.insert("+me");
    page.hand_back(false);
    answers(Reply::Once, &mut asked);
    wait("the end", || state() == State::Idle);

    // What the user types in a page they have is not read until they are done.
    let mine = pages.open(&url, None).unwrap();
    assert!(mine.settle(&|| false));
    mine.take(None);
    chats.send(Some(&id), "anthropic/claude-opus-5-5", &[], "Look at my page");
    let steps = || told.lock().unwrap().len();
    wait("it wants to read", || steps() == 11);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!((steps(), state()), (11, State::Working));
    mine.hand_back(false);
    // It asks for them in it, and what they refuse is not shown as if it were done.
    wait("the page is handed over", || mine.now().asked.is_some());
    assert!(mine.now().agent.is_some_and(|a| a.chat == id), "it is waited for");
    mine.hand_back(true);
    wait("a question", || chats.question(&id).is_some());
    assert!(mine.now().doing.is_some_and(|d| d.asks));
    answers(Reply::No, &mut asked);
    wait("the end", || state() == State::Idle);
    assert_eq!(mine.now().doing, None);

    // A chat that bypasses permission waits for nobody, and goes where a page leads; the scope stays the user's.
    chats.set_bypass(Some(&id), true);
    chats.send(Some(&id), "anthropic/claude-opus-5-5", &[], "Go on by yourself");
    wait("the end", || state() == State::Idle);
    assert!(pages.is_free() && ctx.scope().include().len() == 1);
    chats.set_bypass(Some(&id), false);
    chats.send(Some(&id), "anthropic/claude-opus-5-5", &[], "What is there?");
    wait("the end", || state() == State::Idle);

    let left = pages.pages().len();
    chats.set_bypass(Some(&id), true);
    chats.send(Some(&id), "anthropic/claude-opus-5-5", &[], "Export it, and look at what more there is");
    wait("the end", || state() == State::Idle);
    let told = told.lock().unwrap();
    assert!(told[1].contains("is open, and empty") && told[2].contains("elsewhere.test/ is not in scope"), "{:?}", &told[1..3]);
    assert!(told[3].ends_with(": empty, in front") && told[3].lines().count() == 1, "{}", told[3]);
    assert!(told[4].contains("Recorded: ") && told[4].contains("# Shop") && told[4].contains("text box"), "{}", told[4]);
    assert!(asked[1].starts_with("Fill in text box “Name” with “eve”\non http://127.0.0.1"), "{asked:?}");
    assert!(told[5].contains("= \"eve\""), "{}", told[5]);
    assert!(told[6].starts_with("The user has given the page back.") && told[6].contains("= \"eve+me\""), "{}", told[6]);
    assert!(asked[2].starts_with("Click button “Sign in”"), "{asked:?}");
    assert!(told[7].contains("Title: Hello") && told[7].contains("You sent user=eve%2Bme"), "{}", told[7]);
    assert!(told[8].contains("Title: Hello"), "{}", told[8]);
    assert!(told[10].contains("“Hello”\n") && told[10].ends_with(", opened by the user, which the user has now, in front"), "{}", told[10]);
    assert!(told[11].contains("text box") && told[12].starts_with("The user did not do this") && told[13].contains("did not allow"), "{:?}", &told[11..14]);
    assert!(told[16].contains("# Shop") && told[17].contains("Title: Partner") && told[17].contains("Not in scope"), "{:?}", &told[16..18]);
    assert!(told[18].contains("as it is set to Bypass Permission") && told[19].contains("as it is set to Bypass Permission"), "{:?}", &told[18..20]);
    assert!(told[21].contains("is not in scope"), "{}", told[21]);
    // It went on in the one tab it had all the while, and hears no more of where that is than the scope lets it.
    assert!(told[23].starts_with("Tab ") && told[23].contains(": a site that is not in scope\n") && told[23].lines().count() == 2, "{}", told[23]);
    assert!(told[24].contains("is not in scope") && !told[24].contains("Partner"), "{}", told[24]);
    assert!(told[28].contains("is open, and empty") && told[29].starts_with("You have 5 tabs open") && told[30].contains("is the user's to close"), "{:?}", &told[25..31]);
    assert!(told[31].lines().count() == 6 && told[32].contains("is closed"), "{:?}", &told[31..]);
    assert_eq!(left, 5);
    assert!(told[35].contains("has no page to go back to"), "{}", told[35]);
    assert!(
        told[36].contains("Recorded by all tabs of this chat: request #") && told[36].contains("export.csv was not saved") && told[36].ends_with("It shows no site so far."),
        "{}",
        told[36]
    );
    assert!(told[37].contains("It did not load: ") && !told[37].contains("not in scope"), "{}", told[37]);
    assert!(told[40].starts_with("This opened tab ") && told[40].contains("/more") && told[41].ends_with(" is closed."), "{:?}", &told[39..]);
    let lines = chats.with(&id, |c| c.history.lines()).unwrap();
    assert!(matches!(lines.last(), Some(Line::Agent(text)) if text == "Done."), "the chat ends with its answer");
    assert!(chats.trace(&id).iter().any(|e| matches!(&e.step.did, Did::Called { visits, .. } if visits.iter().any(|v| v.url.ends_with("/login")))), "the trace says where it went");

    // With the chat go its pages.
    chats.delete(&id);
    assert!(server.browser().find(&id).is_none());
    server.browser().close();
    server.stop_all();
    std::fs::remove_dir_all(&home).unwrap();
}
