//! Subagents, background scans and findings, against a provider and a site on this machine. One test, because it sets
//! environment variables.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Barrier, Mutex};
use std::time::{Duration, Instant};

use rustsuite_core::agent::chats::{Attachment, Chats, Line, Reply, State};
use rustsuite_core::agent::scan::{Confidence, Scan, Severity};
use rustsuite_core::agent::{config, subagents, trace};
use rustsuite_core::core::{HttpMessage, HttpService, Settings, SuiteContext};
use serde_json::{Value, json};

const MODEL: &str = "anthropic/claude-opus-5-5";

/// A server that answers every connection on a thread of its own with what `reply` makes of the body.
fn serve(reply: impl Fn(Vec<u8>) -> String + Send + Sync + 'static) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let reply = Arc::new(reply);
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let reply = reply.clone();
            std::thread::spawn(move || {
                let mut r = BufReader::new(&stream);
                let mut head = String::new();
                while r.read_line(&mut head).unwrap() > 2 {}
                let length = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").and_then(|v| v.trim().parse().ok()));
                let mut body = vec![0; length.unwrap_or(0)];
                r.read_exact(&mut body).unwrap();
                stream.write_all(reply(body).as_bytes()).unwrap();
            });
        }
    });
    port
}

fn http(content_type: &str, body: &str) -> String {
    format!("HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
}

/// An answer of the provider: some text, or calls.
fn answer(text: &str, calls: &[(&str, Value)]) -> String {
    let mut events = vec![
        json!({"type": "message_start", "message": {"id": "m", "type": "message", "role": "assistant", "model": "claude-opus-5-5", "content": [], "usage": {"input_tokens": 1000, "output_tokens": 1}}}),
    ];
    let mut block = |start: Value, delta: Value| {
        let index = events.len() / 3;
        events.push(json!({"type": "content_block_start", "index": index, "content_block": start}));
        events.push(json!({"type": "content_block_delta", "index": index, "delta": delta}));
        events.push(json!({"type": "content_block_stop", "index": index}));
    };
    if !text.is_empty() {
        block(json!({"type": "text", "text": ""}), json!({"type": "text_delta", "text": text}));
    }
    for (i, (name, input)) in calls.iter().enumerate() {
        block(json!({"type": "tool_use", "id": format!("t{i}"), "name": name, "input": {}}), json!({"type": "input_json_delta", "partial_json": input.to_string()}));
    }
    events.push(json!({"type": "message_delta", "delta": {"stop_reason": if calls.is_empty() { "end_turn" } else { "tool_use" }}, "usage": {"output_tokens": 10}}));
    events.push(json!({"type": "message_stop"}));
    http("text/event-stream", &events.iter().map(|e| format!("event: {}\ndata: {e}\n\n", e["type"].as_str().unwrap())).collect::<String>())
}

/// What the provider was asked: the text the last question ends with, and how many answers it has given to it.
fn asked(body: &Value) -> (String, usize) {
    let messages = body["messages"].as_array().unwrap();
    let texts = |m: &Value| match &m["content"] {
        Value::String(text) => vec![text.clone()],
        parts => parts.as_array().unwrap().iter().filter_map(|p| p["text"].as_str().map(str::to_string)).collect(),
    };
    let at = messages.iter().rposition(|m| m["role"] == "user" && !texts(m).is_empty()).unwrap();
    (texts(&messages[at]).pop().unwrap(), messages[at..].iter().filter(|m| m["role"] == "assistant").count())
}

fn wait(what: &str, done: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn state(chats: &Chats, id: &str) -> State {
    chats.list().into_iter().find(|c| c.id == id).expect("the chat is listed").state
}

#[test]
fn helpers_scans_and_findings() {
    let home = std::env::temp_dir().join(format!("rustsuite-subagents-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    let site = HttpService::new("127.0.0.1", i32::from(serve(|_| http("text/html", "a page"))), false);
    let other = HttpService::new("127.0.0.1", i32::from(serve(|_| http("text/html", "another"))), false);
    let send = |to: &HttpService| ("send_request", json!({"url": to.url(), "request": "GET /a?id=1 HTTP/1.1\nHost: 127.0.0.1\n\n"}));
    let found = |number: i32, confidence: &str| {
        ("report_finding", json!({"title": "Hole in id", "severity": "high", "confidence": confidence, "requests": [number], "detail": "It leaks.", "fix": "Close it."}))
    };

    let heard = Arc::new(Mutex::new(Vec::<(String, Value)>::new()));
    // Neither subagent is answered before both have asked: they have to run side by side.
    let (seen, together) = (heard.clone(), Barrier::new(2));
    let raw = |request: &str| ("send_request", json!({"url": site.url(), "request": request}));
    let elsewhere = [
        send(&other),
        raw("GET /a HTTP/1.1\nHost: bank.example\n\n"),
        raw("GET http://bank.example/a HTTP/1.1\nHost: 127.0.0.1\n\n"),
        raw("GET  /a HTTP/1.1\nHost: 127.0.0.1\n\n"),
    ];
    let looks = [("list_history", json!({})), ("site_map", json!({})), ("get_message", json!({"number": 3, "part": "request"}))];
    let to_site = send(&site);
    let scanned = [vec![to_site.clone()], elsewhere.to_vec(), looks.to_vec()].concat();
    let read_only = [vec![to_site.clone()], looks.to_vec()].concat();
    let provider = serve(move |body| {
        let body: Value = serde_json::from_slice(&body).unwrap();
        let (question, turn) = asked(&body);
        seen.lock().unwrap().push((question.clone(), body));
        match (question.as_str(), turn) {
            ("Split it", 0) => answer(
                "In two.",
                &[
                    ("subagent", json!({"agent": "tester", "title": "First half", "task": "Do the first half"})),
                    ("list_history", json!({})),
                    ("subagent", json!({"agent": "tester", "title": "Second half", "task": "Do the second half"})),
                ],
            ),
            ("Split it", _) => answer("Both are done.", &[]),
            ("Do the first half" | "Do the second half", 0) => {
                together.wait();
                answer("", std::slice::from_ref(&to_site))
            }
            ("Do the first half", _) => answer("The first half is fine.", &[]),
            ("Do the second half", _) => answer("The second half is fine.", &[]),
            ("Look around", 0) => {
                answer("", &[("subagent", json!({"agent": "scout", "title": "A look", "task": "Look"})), ("subagent", json!({"agent": "nobody", "title": "x", "task": "x"}))])
            }
            ("Look", 0) => answer("", std::slice::from_ref(&to_site)),
            (scan, 0) if scan.contains("You may send test requests") => answer("", &scanned),
            (scan, 1) if scan.starts_with("Scan what") => {
                let mut page = found(4, "certain");
                page.1["severity"] = "critical".into();
                answer("", &[found(1, "firm"), found(2, "tentative"), found(1, "certain"), page, found(999, "firm"), ("edit_scope", json!({})), ("annotate", json!({"number": 1}))])
            }
            (scan, 0) if scan.contains("Only read") => answer("", &read_only),
            ("Ask too many", 0) => {
                let quiet = ("subagent", json!({"agent": "scout", "title": "Quiet", "task": "Say nothing"}));
                answer("", &vec![quiet; subagents::MAX_HELPERS + 1])
            }
            ("Say nothing", 0) => answer("I will look.", &[("list_history", json!({}))]),
            ("Say nothing", _) => answer("", &[]),
            _ => answer("Done.", &[]),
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
    ctx.scope().include_url(&site, None, true);
    ctx.scope().include_url(&other, None, true);
    let chats = Chats::new(&ctx);
    let tools = |question: &str| {
        let heard = heard.lock().unwrap();
        let (_, body) = heard.iter().find(|(q, _)| q == question || (question == "Scan what" && q.starts_with(question))).expect("the provider was asked");
        body["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect::<Vec<_>>()
    };
    let has = |question: &str, tool: &str| tools(question).iter().any(|t| t == tool);
    let calls = |id: &str| {
        let lines = chats.with(id, |c| c.history.lines()).unwrap();
        lines.into_iter().filter_map(|l| if let Line::Call { tool, answer, place, .. } = l { Some((tool, answer.unwrap(), place)) } else { None }).collect::<Vec<_>>()
    };

    // Two subagents of one answer, both of which have to ask: one yes for the chat is enough for them.
    let id = chats.send(None, MODEL, &[], "Split it");
    wait("both to ask", || chats.helpers(&id).iter().filter(|h| h.state == State::Waiting).count() == 2);
    assert_eq!(state(&chats, &id), State::Waiting);
    let (asker, title, question) = chats.question(&id).unwrap();
    assert!(asker != id && title.unwrap().ends_with("half") && question.tool == "send_request");
    chats.answer(&asker, question.asked, Reply::Always);
    wait("the answer", || state(&chats, &id) == State::Idle);
    let made = calls(&id);
    assert_eq!(made.iter().map(|(tool, ..)| tool.as_str()).collect::<Vec<_>>(), ["subagent", "list_history", "subagent"]);
    assert_eq!((made[0].1.text.as_str(), made[2].1.text.as_str()), ("The first half is fine.", "The second half is fine."));
    let helpers = chats.helpers(&id);
    let places: Vec<_> = helpers.iter().map(|h| h.place).collect();
    assert!(places.contains(&made[0].2) && places.contains(&made[2].2), "each is found at its call: {places:?}");
    assert!(helpers.iter().all(|h| h.state == State::Idle && h.calls == 1));
    let done = |id: &str| chats.with(id, |c| c.error.is_none() && c.errand.as_ref().is_some_and(|e| e.agent == "tester")) == Some(true);
    assert!(helpers.iter().all(|h| done(&h.id)));
    assert_eq!(chats.list().len(), 1, "a subagent is not a chat of the list");
    let cost = |id: &str| chats.with(id, |c| c.cost).unwrap();
    assert!(cost(&id) > cost(&helpers[0].id) + cost(&helpers[1].id) && cost(&helpers[0].id) > 0., "its cost is in that of the chat");
    let steps = chats.trace(&id);
    let all = trace::totals(&steps);
    assert_eq!((all.asked, all.calls, all.sent), (6, 5, 2), "the trace has what they did: {steps:?}");
    assert!((all.cost - cost(&id)).abs() < 1e-9 && steps.is_sorted_by_key(|e| e.step.at));
    assert_eq!(steps.iter().filter(|e| e.agent.as_deref() == Some("tester")).count(), 6);
    assert_eq!(chats.trace(&helpers[0].id).len(), 3, "and each has its own");
    assert!(has("Split it", "subagent") && !has("Do the first half", "subagent") && has("Do the first half", "send_request"));
    let system = |question: &str| heard.lock().unwrap().iter().find(|(q, _)| q.starts_with(question)).unwrap().1["system"].to_string();
    assert!(system("Do the first half").contains("You are a subagent") && !system("Split it").contains("You are a subagent"));

    // One that only reads has nothing to send with, and one there is not is no reason to stop.
    let looked = chats.send(None, MODEL, &[], "Look around");
    wait("the answer", || state(&chats, &looked) == State::Idle);
    let made = calls(&looked);
    assert!(made[0].1.ok && made[0].1.text == "Done." && !made[1].1.ok && made[1].1.text.contains("no subagent called nobody"), "{made:?}");
    assert!(has("Look", "get_message") && !has("Look", "send_request") && !has("Look", "report_finding"));
    let scout = &calls(&chats.helpers(&looked)[0].id)[0];
    assert!(scout.1.text.contains("There is no tool called send_request"), "{scout:?}");

    // There is an end to how many one question starts, and an answer without words is no report.
    let many = chats.send(None, MODEL, &[], "Ask too many");
    wait("the answer", || state(&chats, &many) == State::Idle);
    let made = calls(&many);
    let told = |what: &str| made.iter().filter(|(_, answer, _)| !answer.ok && answer.text.contains(what)).count();
    assert_eq!((told("ended without a report"), told("more than 20 subagents")), (subagents::MAX_HELPERS, 1), "{made:?}");
    chats.delete(&many);

    // They are kept with the project, and go with their chat.
    let saved = chats.save().unwrap();
    chats.restore(saved.clone());
    assert_eq!((chats.list().len(), chats.helpers(&id).len()), (2, 2));
    let gone = Arc::new(Mutex::new(Vec::new()));
    let hears = gone.clone();
    chats.listen(move |id| hears.lock().unwrap().push(id.to_string()));
    chats.delete(&id);
    assert!(helpers.iter().all(|h| gone.lock().unwrap().contains(&h.id)), "whoever shows one of them has to know");
    assert!(chats.helpers(&id).is_empty() && chats.with(&helpers[0].id, |_| ()).is_none());
    // Without its chat, one is not kept out of sight.
    let mut alone = saved;
    alone["chats"].as_array_mut().unwrap().retain(|c| !c.as_str().unwrap().contains(&format!("{{\"id\":\"{id}\"")));
    chats.restore(alone);
    assert_eq!(chats.list().len(), 3);
    chats.clear();

    // A scan asks nothing, and sends only to what it scans. It sees no more than that either: what another host sent
    // could go out with a request nobody looks at.
    let private = ctx.record("proxy", other.clone(), HttpMessage::new(b"GET /private HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n".to_vec()));
    let page = ctx.record("proxy", site.clone(), HttpMessage::new(b"GET /a?id=2 HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n".to_vec()));
    assert_eq!((private.number(), page.number()), (3, 4));
    let entry = ctx.store().all().into_iter().next().unwrap();
    let attached = Attachment::exchange(Some(&site), entry.request().as_deref(), entry.response().as_deref(), Some(entry.number()), None);
    let before = ctx.store().size();
    let scan = |active| chats.scan(MODEL, Scan { active, targets: vec![site.clone()], ..Scan::default() }, std::slice::from_ref(&attached));
    let active = scan(true);
    wait("the scan", || state(&chats, &active) == State::Idle);
    let made = calls(&active);
    assert!(made[0].1.ok && made[1..5].iter().all(|(_, answer, _)| !answer.ok && answer.text.contains("may only send to")), "{made:?}");
    assert_eq!(ctx.store().size(), before + 1);
    assert!(made[5].1.ok && made[6].1.ok && !made[5].1.text.contains("/private") && !made[6].1.text.contains(&other.url()) && !made[7].1.ok, "{made:?}");
    let reported = &made[8..];
    assert!(reported[0].1.ok && !reported[1].1.ok && reported[1].1.text.contains("already"), "a weaker one adds nothing: {made:?}");
    assert!(
        reported[2].1.ok
            && reported[3].1.ok
            && !reported[4].1.ok
            && reported[5].1.text.contains("no tool called edit_scope")
            && reported[6].1.text.contains("no tool called annotate"),
        "{made:?}"
    );
    let findings = ctx.issues().all();
    let listed: Vec<_> = findings.iter().map(|i| (i.finding.severity, i.finding.confidence, i.finding.url.strip_prefix(&site.url()).unwrap())).collect();
    let want = [(Severity::High, Confidence::Certain, "/a?id=1"), (Severity::Critical, Confidence::Certain, "/a?id=2")];
    assert_eq!(listed, want, "it takes the place of what was less sure there, and of nothing else");
    assert!(findings[0].markdown().contains("## Hole in id") && findings[0].chat.as_ref() == Some(&active));
    let listed = chats.list().remove(0);
    assert!(
        listed.scan
            && listed.title.starts_with("GET /")
            && listed.title.ends_with(&format!(" on {}", site.url()))
            && (listed.findings, listed.worst) == (2, Some(Severity::Critical))
    );
    assert!(system("Scan what").contains("scanning in the background") && has("Scan what", "subagent") && !has("Scan what", "set_setting"));

    let passive = scan(false);
    wait("the scan", || state(&chats, &passive) == State::Idle);
    let made = calls(&passive);
    assert!(
        made[0].1.text.contains("There is no tool called send_request")
            && made[1].1.text.contains("/private")
            && made[2].1.text.contains(&format!("{} (", other.url()))
            && made[3].1.ok,
        "{made:?}"
    );
    assert_eq!(ctx.store().size(), before + 1);

    // What is said to it later is a question like any other, and so is one tried again from a file.
    assert!(chats.list().iter().all(|c| c.scanning));
    chats.send(Some(&active), MODEL, &[], "Look");
    assert!(chats.list().iter().any(|c| c.id == active && c.scan && !c.scanning));
    wait("the question", || state(&chats, &active) == State::Waiting);
    chats.stop(&active);
    wait("the stop", || state(&chats, &active) == State::Idle);
    ctx.issues().remove(&[findings[1].finding.id.clone()]);
    assert_eq!(chats.list().iter().find(|c| c.id == active).map(|c| (c.findings, c.worst)), Some((1, Some(Severity::High))));
    ctx.issues().clear();
    let mut again = chats.save().unwrap();
    let again = again["chats"].as_array_mut().unwrap().iter_mut().find(|c| c.as_str().unwrap().contains("You may send test requests")).unwrap().take();
    let mut half: Value = serde_json::from_str(again.as_str().unwrap()).unwrap();
    half["history"]["messages"].as_array_mut().unwrap().truncate(1);
    // Where an earlier release kept them.
    assert!(half.get("findings").is_none());
    half["findings"] = json!([{"id": "7", "title": "Old", "severity": "low", "confidence": "firm", "url": "http://x/", "requests": [1], "detail": "d", "fix": "f"}]);
    chats.restore(json!({"v": 1, "chats": [half.to_string()]}));
    let adopted = ctx.issues().all();
    assert!(adopted.len() == 1 && adopted[0].finding.title == "Old" && adopted[0].chat.as_ref() == Some(&active));
    chats.retry(&active, MODEL);
    wait("the question", || state(&chats, &active) == State::Waiting);
    chats.stop(&active);
    wait("the stop", || state(&chats, &active) == State::Idle);

    // The user's own, in place of a built-in one, with what it may use.
    let file = subagents::create("sql-tester").unwrap();
    assert!(subagents::create("sql-tester").is_err() && subagents::create("../x").is_err());
    let names = || subagents::usable().into_iter().map(|a| a.name).collect::<Vec<_>>();
    assert_eq!(names(), ["general", "scout", "sql-tester", "tester", "verifier"]);
    std::fs::write(&file, "---\nname: scout\ndescription: Mine\nmodel: groq/x\ntools: [site_map, \"get_message\"]\n---\nLook.").unwrap();
    let mine = subagents::all().into_iter().find(|a| a.name == "scout").unwrap();
    assert_eq!((mine.prompt.as_str(), mine.model.as_deref(), mine.tools.unwrap()), ("Look.", Some("groq/x"), vec!["site_map".to_string(), "get_message".to_string()]));
    for (tools, want) in [
        ("tools:\n- site_map\n- get_message", vec!["site_map", "get_message"]),
        ("tools:\n  - site_map\n  - skill", vec!["site_map", "skill"]),
        ("tools: # only reads\n- site_map # what is there\n# and\n- get_message", vec!["site_map", "get_message"]),
        ("tools:", vec![]),
    ] {
        std::fs::write(&file, format!("---\nname: scout\n{tools}\ndescription: Mine\n---\nLook.")).unwrap();
        let mine = subagents::all().into_iter().find(|a| a.name == "scout").unwrap();
        assert_eq!((mine.tools.unwrap(), mine.description.as_str()), (want.into_iter().map(str::to_string).collect::<Vec<_>>(), "Mine"));
    }
    config::change(|c| c.subagents_off = ["scout", "tester"].map(str::to_string).into()).unwrap();
    assert_eq!(names(), ["general", "verifier"]);

    std::fs::remove_dir_all(&home).unwrap();
}
