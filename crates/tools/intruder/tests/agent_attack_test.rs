//! The agent's attacks against servers on this machine, in the windows the user sees.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

// Not `gpui_kit::*`: its `test` would shadow `#[test]`.
use gpui_kit::test::TestWindowExt;
use gpui_kit::{AnyWindowHandle, AppContext, TestAppContext, px, size};
use parking_lot::Mutex;
use rustsuite_core::agent::tools::{self, Run};
use rustsuite_core::core::{HttpMessage, HttpService, Settings, SuiteContext, ToolModule};
use rustsuite_core::intruder::{IntruderTool, LiveIntruder as _, attacks};
use rustsuite_intruder::Intruder;
use rustsuite_intruder::intruder_tool::IntruderView;
use rustsuite_ui::testing;
use serde_json::{Value, json};

/// The attacks of a process are in one list.
static SERIAL: Mutex<()> = Mutex::new(());

/// Answers "hello <path>", but redirects /app/out to /admin and /app/on to /app/end; keeps the paths it is asked for.
fn origin() -> (HttpService, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("listen");
    let svc = HttpService::new("127.0.0.1", i32::from(listener.local_addr().expect("a port").port()), false);
    let asked = Arc::new(Mutex::new(Vec::new()));
    let log = asked.clone();
    thread::spawn(move || {
        for mut c in listener.incoming().flatten() {
            let log = log.clone();
            thread::spawn(move || {
                let mut head = Vec::new();
                let mut one = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") {
                    match c.read(&mut one) {
                        Ok(1) => head.push(one[0]),
                        _ => return,
                    }
                }
                let path = String::from_utf8_lossy(&head).split(' ').nth(1).unwrap_or_default().to_string();
                let (status, body) = match path.as_str() {
                    "/app/out" => ("302 Found\r\nLocation: /admin", String::new()),
                    "/app/on" => ("302 Found\r\nLocation: /app/end", String::new()),
                    _ => ("200 OK", format!("hello {path}")),
                };
                log.lock().push(path);
                let _ = c.write_all(format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes());
            });
        }
    });
    (svc, asked)
}

fn open(cx: &mut TestAppContext) -> (Arc<SuiteContext>, Arc<Intruder>) {
    cx.executor().allow_parking();
    let _ = Settings::in_memory();
    let ctx = SuiteContext::new();
    let core = Intruder::new(&ctx);
    core.init(&ctx);
    ctx.register_tool(core.clone());
    let page = core.clone();
    testing::open(cx, size(px(1200.), px(800.)), |window, cx| cx.new(|cx| IntruderView::new(page, window, cx)));
    cx.run_until_parked();
    (ctx, core)
}

/// Runs the UI until `done`, in real time: the requests are on their own threads.
fn wait(cx: &mut TestAppContext, what: &str, done: impl Fn(&mut TestAppContext) -> bool) {
    let start = Instant::now();
    loop {
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(10));
    }
}

/// Runs one of the agent's tools as the agent does, off the UI thread.
fn call(cx: &mut TestAppContext, ctx: &Arc<SuiteContext>, name: &'static str, args: Value) -> Result<String, String> {
    call_until(cx, ctx, false, name, args)
}

fn call_until(cx: &mut TestAppContext, ctx: &Arc<SuiteContext>, stop: bool, name: &'static str, args: Value) -> Result<String, String> {
    let ctx = ctx.clone();
    let running = thread::spawn(move || {
        let tool = tools::builtin().into_iter().find(|t| t.name == name).expect("a tool of that name");
        (tool.run)(&Run { ctx: &ctx, caller: "agent", stopped: &|| stop, chat: None }, &args)
    });
    wait(cx, name, |_| running.is_finished());
    running.join().expect("the tool runs")
}

fn showing(cx: &mut TestAppContext, window: AnyWindowHandle, text: &str) -> bool {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        gpui_kit::base::test_support::texts(window).iter().any(|t| t.text() == text)
    })
    .expect("render")
}

/// The number at the start of what start_attack says.
fn number(started: &str) -> i32 {
    started.split(' ').nth(1).and_then(|n| n.parse().ok()).unwrap_or_else(|| panic!("no number in {started}"))
}

#[gpui_kit::test]
fn an_attack_stays_in_scope_and_its_results_are_read_back(cx: &mut TestAppContext) {
    let _serial = SERIAL.lock();
    let (svc, asked) = origin();
    let (ctx, _) = open(cx);
    let start = |attack: Value| json!({"url": svc.url(), "request": "GET /app/§x§ HTTP/1.1\nHost: x\n\n", "attack": attack});
    assert!(call(cx, &ctx, "start_attack", start(json!({"payloads": [{"list": ["a"]}]}))).unwrap_err().starts_with("Nothing is in scope"));
    ctx.scope().include_url(&svc, Some("/app"), false);

    // What is asked for wrongly is said before anything is sent.
    for (attack, says) in [
        (json!({"payloads": []}), "takes 1 payload sets"),
        (json!({"payloads": [{"numbers": {"from": 1, "to": 2000}}]}), "2001 requests"),
        (json!({"payloads": [{"list": ["a"], "repeat": 2}]}), "one of list"),
        (json!({"payloads": [{"list": ["a"], "rules": [{"rule": "Hash", "value": "CRC"}]}]}), "no rule Hash"),
        (json!({"payloads": [{"list": ["a"]}], "extract": [{"regex": "("}]}), "not a regular expression"),
        (json!({"payloads": [{"list": ["a"]}], "dos": true}), "Invalid arguments"),
    ] {
        let refused = call(cx, &ctx, "start_attack", start(attack)).unwrap_err();
        assert!(refused.contains(says), "{refused}");
    }
    assert!(asked.lock().is_empty());

    let attack = json!({
        "payloads": [{"list": ["a b", "../admin", "on", "out", "é"]}],
        "grep": ["hello"],
        "extract": [{"name": "path", "regex": "hello (.*)"}],
        "follow_redirects": true,
        "concurrency": 1,
    });
    let n = number(&call(cx, &ctx, "start_attack", start(attack)).expect("started"));
    let results = call(cx, &ctx, "attack_results", json!({"attack": n, "wait_seconds": 20})).expect("results");
    let rows: Vec<String> = results.lines().map(|l| l.split(" | ").enumerate().filter(|(i, _)| !matches!(i, 3 | 4)).map(|(_, c)| c).collect::<Vec<_>>().join("|")).collect();
    assert_eq!(
        rows,
        [
            &format!("Attack {n} of {}, Sniper attack: finished, 6 of 6 requests done.", svc.url()),
            "number|payload|status|\"hello\"|\"path\"|error",
            "0|\"\"|200|true|\"/app/x\"|",
            "1|\"a%20b\"|200|true|\"/app/a%20b\"|",
            "2|\"%2E%2E/admin\"|0|false|\"\"|Not sent: out of scope",
            "3|\"on\"|200|true|\"/app/end\"|",
            "4|\"out\"|302|false|\"\"|",
            "5|\"é\"|200|true|\"/app/é\"|",
        ]
    );
    assert_eq!(*asked.lock(), ["/app/x", "/app/a%20b", "/app/on", "/app/end", "/app/out", "/app/é"], "neither /admin was asked for");

    let sorted =
        call(cx, &ctx, "attack_results", json!({"attack": n, "status": 200, "contains": "APP", "sort": "number", "descending": true, "limit": 1, "offset": 1})).expect("results");
    assert!(sorted.contains("\n3 | \"on\" | 200 | ") && sorted.ends_with("[1 of 4 results; continue with offset 2]\n"), "{sorted}");
    let one = call(cx, &ctx, "attack_results", json!({"attack": n, "result": 1, "part": "request"})).expect("a request");
    assert!(one.starts_with("GET /app/a%20b HTTP/1.1\r\n"), "{one}");
    assert!(call(cx, &ctx, "attack_results", json!({"attack": n, "result": 1})).expect("a response").ends_with("hello /app/a%20b"));
    assert_eq!(call(cx, &ctx, "attack_results", json!({"attack": n, "result": 2})), Err("Not sent: out of scope".into()));

    // It has a window of its own, with the attack as the user would have set it up, and goes with it.
    let window = cx.windows().pop().expect("the attack's window");
    assert!(showing(cx, window, "Finished") && showing(cx, window, "Positions"));
    ctx.scope().exclude_url(&svc, None, true);
    assert!(call(cx, &ctx, "attack_results", json!({"attack": n})).is_err(), "nor is it there for a model once its target has left the scope");
    cx.update_window(window, |_, window, _| window.remove_window()).expect("close");
    cx.run_until_parked();
    assert!(attacks().is_empty());
}

#[gpui_kit::test]
fn the_user_and_the_agent_steer_the_same_attack(cx: &mut TestAppContext) {
    let _serial = SERIAL.lock();
    let (svc, asked) = origin();
    let (ctx, core) = open(cx);
    ctx.scope().include_url(&svc, None, true);
    let windows = cx.windows().len();
    let start = |attack: Value| json!({"url": svc.url(), "request": "GET /§x§ HTTP/1.1\n\n", "attack": attack});
    let slow = json!({"payloads": [{"repeat": 1000}], "concurrency": 1, "delay_ms": 20});
    assert_eq!(call_until(cx, &ctx, true, "start_attack", start(slow.clone())), Err("Stopped.".into()));
    assert!(cx.windows().len() == windows && attacks().is_empty(), "none starts after Stop");
    let n = number(&call(cx, &ctx, "start_attack", start(slow)).expect("started"));
    let window = cx.windows().pop().expect("the attack's window");
    let attack = attacks().pop().expect("the attack");
    let control = |cx: &mut TestAppContext, action: &str| call(cx, &ctx, "control_attack", json!({"attack": n, "action": action}));

    let waited = call_until(cx, &ctx, true, "attack_results", json!({"attack": n, "wait_seconds": 60})).expect("results");
    assert!(waited.contains(": running, "), "Stop ends the wait, not the attack: {waited}");
    assert!(control(cx, "pause").expect("paused").contains(": paused, "));
    cx.run_until_parked();
    assert!(showing(cx, window, "Paused"), "the window shows what the agent did");
    control(cx, "resume").expect("resumed");
    cx.run_until_parked();
    assert!(showing(cx, window, "Running"));

    // What the user pauses is theirs to resume, also when the agent pauses it once more.
    attack.set_paused(true, true);
    control(cx, "pause").expect("still paused");
    assert!(control(cx, "resume").unwrap_err().starts_with("The user paused"));

    assert!(control(cx, "stop").expect("stopped").contains(": stopped, "));
    cx.run_until_parked();
    assert!(showing(cx, window, "Stopped"));
    thread::sleep(Duration::from_millis(100)); // the one under way
    let sent = asked.lock().len();
    thread::sleep(Duration::from_millis(200));
    assert_eq!(asked.lock().len(), sent, "nothing is sent any more");
    assert!(sent < 1001);

    // Every request of it waits when it is stopped. That they end then does not finish it.
    let waiting = json!({"payloads": [{"repeat": 3}], "delay_ms": 60_000});
    let n = number(&call(cx, &ctx, "start_attack", start(waiting)).expect("started"));
    thread::sleep(Duration::from_millis(100));
    call(cx, &ctx, "control_attack", json!({"attack": n, "action": "stop"})).expect("stopped");
    thread::sleep(Duration::from_millis(200));
    assert!(call(cx, &ctx, "attack_results", json!({"attack": n})).expect("results").contains(": stopped, "));

    core.clear_state();
    assert!(attacks().is_empty(), "another project knows nothing of it");
}

#[gpui_kit::test]
fn a_tab_is_set_up_beside_the_others_and_none_outlives_its_project(cx: &mut TestAppContext) {
    let _serial = SERIAL.lock();
    let (svc, asked) = origin();
    let (ctx, core) = open(cx);
    ctx.scope().include_url(&svc, None, true);
    let attack = json!({"type": "cluster_bomb", "payloads": [{"list": ["é", "É"], "rules": [{"rule": "Add prefix", "value": "ü"}]}, {"numbers": {"from": 1, "to": 5}}],
            "grep": ["não"], "extract": [{"name": "nº", "after": "É"}]});
    let args = json!({"tool": "intruder", "url": svc.url(), "request": "POST /login?next=1 HTTP/1.1\nHost: x\n\nname=joé", "caption": "login", "attack": attack});
    assert!(call(cx, &ctx, "send_to", args).expect("opened").starts_with("Opened in intruder, with 2 positions."));
    cx.run_until_parked();
    let list = call(cx, &ctx, "list_tabs", json!({})).expect("a list");
    let (first, rest) = list.split_once('\n').expect("two lines");
    assert!(first.ends_with(&format!(" \"login\" POST {}/login: 2 positions", svc.url())) && rest.starts_with("[1 more"), "{list}");
    let id: u64 = first.split(' ').nth(1).and_then(|n| n.parse().ok()).expect("a number");
    let tab = call(cx, &ctx, "get_tab", json!({"tool": "intruder", "tab": id})).expect("the tab");
    for says in [
        "Cluster bomb attack",
        "payload set 1: simple list, 2 payloads, the first [\"é\", \"É\"]",
        "; Add prefix: ü\n",
        "payload set 2: numbers, 5 payloads\n",
        "grep: [\"não\"]",
        "extract \"nº\": after \"É\" ",
        "POST /login?next=§1§ HTTP/1.1\r\n",
        "name=§joé§",
    ] {
        assert!(tab.contains(says), "{says:?} is not in {tab}");
    }
    assert!(asked.lock().is_empty());

    // A recorded request has the byte of § in its characters, and those mark nothing.
    let recorded = ctx.record("proxy", svc.clone(), HttpMessage::new("POST /a HTTP/1.1\r\n\r\nnome=França&cidade=Curaçao".into()));
    for attack in [json!({"payloads": [{"list": ["x"]}]}), Value::Null] {
        let args = json!({"tool": "intruder", "number": recorded.number(), "caption": "form", "attack": attack});
        call(cx, &ctx, "send_to", args).expect("opened");
        cx.run_until_parked();
        let row = core.tabs().pop().expect("the tab").1;
        assert_eq!((row[0].as_str(), row[2].matches('§').count()), ("form", 4), "{row:?}");
    }
    core.clear_state();
    cx.run_until_parked();
    call(cx, &ctx, "send_to", json!({"tool": "intruder", "url": svc.url(), "request": "GET /?a=1 HTTP/1.1", "caption": "login"})).expect("opened");
    cx.run_until_parked();

    let old = core.save_state().expect("a state");
    assert!(core.has_contents());
    core.clear_state();
    assert_eq!(core.save_state(), None, "a save before the view has caught up finds no old tab");
    cx.run_until_parked();
    let titles = |core: &Intruder| match IntruderTool::saved_tabs(&core.save_state().expect("a state")) {
        rustsuite_core::intruder::SavedTabs::Tabs(rows) => rows.into_iter().map(|r| r[0].clone()).collect::<Vec<_>>(),
        other => panic!("{other:?}"),
    };
    assert_eq!(titles(&core), ["1"]);
    assert!(!core.has_contents(), "the example is nothing to lose");
    core.clear_state();
    core.restore_state(old.clone());
    assert_eq!(core.save_state(), Some(old), "and finds the new project's at once");
    cx.run_until_parked();
    assert_eq!(titles(&core), ["1", "login"]);
}
