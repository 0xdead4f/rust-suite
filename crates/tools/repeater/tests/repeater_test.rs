use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use gpui_kit::component::input::Undo;
use gpui_kit::test::TestWindowExt;
// Not `gpui_kit::*`: its `test` would shadow `#[test]`.
use gpui_kit::{AnyWindowHandle, AppContext, Entity, Focusable as _, InputEvent as _, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, TestAppContext, point, px, size};
use parking_lot::Mutex;
use rustsuite_core::agent::tools::{self, Run};
use rustsuite_core::core::{HttpMessage, HttpService, NetworkConfig, Settings, SuiteContext, ToolModule};
use rustsuite_core::repeater::{RepeaterSettingsPanel as Keys, RepeaterTool, TabAction, TargetDialog};
use rustsuite_core::ui::{EditorText, Kind, sentence};
use rustsuite_repeater::{Repeater, RepeaterUi, RepeaterView, settings_page};
use rustsuite_ui::message_editor::MessageEditor;
use rustsuite_ui::{ToolUi, settings_dialog, testing};
use serde_json::{Value, json};

/// The tests share the process's in-memory settings, so they run one at a time.
static SERIAL: Mutex<()> = Mutex::new(());

fn context() -> Arc<SuiteContext> {
    let _ = Settings::in_memory();
    let ctx = SuiteContext::new();
    for block in &Keys::BLOCKS {
        Keys::restore(ctx.settings(), block);
    }
    ctx.settings().set_bool(NetworkConfig::HTTP2_DEFAULT, false);
    ctx.settings().set_bool(RepeaterTool::INTRO_HIDDEN, true);
    ctx
}

/// An origin on a free local port answering every request with "hello <path>", but sending on one to `/to/<port>`.
fn origin() -> HttpService {
    let listener = TcpListener::bind("127.0.0.1:0").expect("listen");
    let port = listener.local_addr().expect("a port").port();
    thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            thread::spawn(move || serve(conn));
        }
    });
    HttpService::new("127.0.0.1", i32::from(port), false)
}

fn serve(mut c: TcpStream) {
    loop {
        let mut head = Vec::new();
        let mut one = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            match c.read(&mut one) {
                Ok(1) => head.push(one[0]),
                _ => return,
            }
        }
        let text = String::from_utf8_lossy(&head).into_owned();
        let path = text.split(' ').nth(1).unwrap_or("/");
        let body = format!("hello {path}");
        let status = path.strip_prefix("/to/").map_or_else(|| "200 OK".into(), |port| format!("307 Moved\r\nLocation: http://127.0.0.1:{port}/ok"));
        if c.write_all(format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\n\r\n{body}", body.len()).as_bytes()).is_err() {
            return;
        }
    }
}

fn get(path: &str) -> HttpMessage {
    HttpMessage::new(format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").into_bytes())
}

fn open(cx: &mut TestAppContext, ctx: &Arc<SuiteContext>) -> (Arc<Repeater>, AnyWindowHandle, Entity<RepeaterView>) {
    // The sends answer from their own threads.
    cx.executor().allow_parking();
    let core = Repeater::new(ctx);
    core.init(ctx);
    let mut tool = RepeaterUi::new(core.clone());
    let page = tool.page();
    let (window, view) = testing::open(cx, size(px(1000.), px(700.)), move |window, cx| {
        let _ = tool.tabs(window, cx);
        page.borrow().clone().expect("tabs() made the page")
    });
    (core, window, view)
}

fn texts(cx: &mut TestAppContext, window: AnyWindowHandle) -> Vec<String> {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        gpui_kit::base::test_support::texts(window).iter().map(|t| t.text().to_string()).collect()
    })
    .expect("render")
}

fn shows(cx: &mut TestAppContext, window: AnyWindowHandle, want: &[&str]) {
    let t = texts(cx, window);
    for w in want {
        assert!(t.iter().any(|x| x == w), "{w:?} is on screen: {t:?}");
    }
}

/// Runs the UI until `done`, in real time: the sends are on their own threads.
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

/// Near the top left of `id`: the step half of a history button.
fn click(cx: &mut TestAppContext, window: AnyWindowHandle, id: &'static str) {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click_at(id, point(px(4.), px(4.)), cx);
    })
    .expect("click");
    cx.run_until_parked();
}

fn front(cx: &mut TestAppContext, core: &Repeater, view: &Entity<RepeaterView>) -> (String, String, String) {
    let i = cx.read(|cx| view.read(cx).selected());
    let m = core.model();
    let t = m.tab(i);
    (t.status().to_string(), t.length_label().to_string(), t.history_label())
}

fn text_of(cx: &mut TestAppContext, editor: &Entity<MessageEditor>) -> String {
    cx.read(|cx| String::from_utf8_lossy(editor.read(cx).bytes()).into_owned())
}

fn menu_open(cx: &mut TestAppContext, window: AnyWindowHandle) -> Option<gpui_kit::test::ElementSnapshot> {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.try_find("popup-menu")
    })
    .expect("render")
}

fn titles(core: &Repeater) -> Vec<String> {
    core.model().request_tabs().iter().map(|t| t.title.clone()).collect()
}

fn act(cx: &mut TestAppContext, window: AnyWindowHandle, view: &Entity<RepeaterView>, action: TabAction, index: usize) {
    cx.update_window(window, |_, window, cx| view.update(cx, |v, cx| v.tab_action(action, index, window, cx))).expect("a tab action");
    cx.run_until_parked();
}

#[gpui_kit::test]
fn send_to_a_local_origin_fills_the_response(cx: &mut TestAppContext) {
    let _serial = SERIAL.lock();
    let svc = origin();
    let ctx = context();
    let (core, window, view) = open(cx, &ctx);
    cx.update(|cx| assert!(settings_dialog::registered("Repeater", cx).is_some(), "Settings > Tools > Repeater is registered"));

    ctx.send_to(RepeaterTool::NAME, Some(&svc), Some(&get("/hello")), None, None);
    cx.run_until_parked();
    assert_eq!(titles(&core), ["1", "2"], "the blank tab and the one sent here");
    assert_eq!(cx.read(|cx| view.read(cx).selected()), 1, "the new tab is in front");
    let target = format!("Target: http://127.0.0.1:{}", svc.port());
    shows(cx, window, &["Send", "Cancel", "Ready", &target, "HTTP/1"]);

    let logged = ctx.store().size();
    click(cx, window, "repeater-send");
    wait(cx, "the response", |cx| front(cx, &core, &view).0 == "Done");
    let (_, length, history) = front(cx, &core, &view);
    assert_eq!(history, "1/1");
    assert!(length.contains(" bytes | ") && length.ends_with(" millis"), "{length}");
    let (_, resp) = cx.read(|cx| view.read(cx).editors(1)).expect("the tab's editors");
    // The model has it before the editor.
    wait(cx, "the response in its editor", |cx| !text_of(cx, &resp).is_empty());
    let shown = text_of(cx, &resp);
    assert!(shown.starts_with("HTTP/1.1 200 OK") && shown.ends_with("hello /hello"), "{shown}");
    shows(cx, window, &["Done", &length, "1/1"]);
    assert_eq!(ctx.store().size(), logged + 1, "the send is logged once");
}

#[gpui_kit::test]
fn the_arrows_step_through_the_tab_history(cx: &mut TestAppContext) {
    let _serial = SERIAL.lock();
    let svc = origin();
    let ctx = context();
    let (core, window, view) = open(cx, &ctx);
    ctx.send_to(RepeaterTool::NAME, Some(&svc), Some(&get("/first")), None, None);
    cx.run_until_parked();
    click(cx, window, "repeater-send");
    wait(cx, "the first response", |cx| front(cx, &core, &view).2 == "1/1");

    let (req, resp) = cx.read(|cx| view.read(cx).editors(1)).expect("the tab's editors");
    cx.update(|cx| req.update(cx, |e, cx| e.set_message(Some(svc.clone()), Some(get("/second")), None, cx)));
    click(cx, window, "repeater-send");
    wait(cx, "the second response", |cx| front(cx, &core, &view).2 == "2/2");
    wait(cx, "the second response in its editor", |cx| text_of(cx, &resp).ends_with("hello /second"));

    click(cx, window, "repeater-prev");
    assert_eq!(front(cx, &core, &view).2, "1/2");
    assert!(menu_open(cx, window).is_none(), "the step half opens no menu");
    assert!(text_of(cx, &req).starts_with("GET /first "), "{}", text_of(cx, &req));
    assert!(text_of(cx, &resp).ends_with("hello /first"), "{}", text_of(cx, &resp));
    shows(cx, window, &["1/2", "Done"]);

    click(cx, window, "repeater-next");
    assert_eq!(front(cx, &core, &view).2, "2/2");
    assert!(text_of(cx, &req).starts_with("GET /second "));
    assert!(text_of(cx, &resp).ends_with("hello /second"));
    click(cx, window, "repeater-next");
    assert_eq!(front(cx, &core, &view).2, "2/2");

    cx.update_window(window, |_, window, cx| window.click_at("repeater-prev", point(px(37.), px(11.)), cx)).expect("click");
    cx.run_until_parked();
    assert!(menu_open(cx, window).is_some(), "the history menu is open");
    cx.update_window(window, |_, window, cx| window.click_at("popup-menu", point(px(30.), px(14.)), cx)).expect("click");
    cx.run_until_parked();
    assert_eq!(front(cx, &core, &view).2, "1/2");
    assert!(text_of(cx, &req).starts_with("GET /first "));
}

#[gpui_kit::test]
fn tabs_are_renamed_and_closed_as_the_strip_leaves_them(cx: &mut TestAppContext) {
    let _serial = SERIAL.lock();
    let svc = origin();
    let ctx = context();
    let (core, window, view) = open(cx, &ctx);
    for path in ["/a", "/b"] {
        ctx.send_to(RepeaterTool::NAME, Some(&svc), Some(&get(path)), None, None);
    }
    cx.run_until_parked();
    assert_eq!(titles(&core), ["1", "2", "3"]);

    // The prompt opens on the old name, selected, so typing replaces it.
    act(cx, window, &view, TabAction::Rename, 0);
    shows(cx, window, &["OK", "Cancel"]);
    cx.update_window(window, |_, window, cx| {
        window.input("Login", cx);
        window.press("enter", cx);
    })
    .expect("type the name");
    cx.run_until_parked();
    assert_eq!(titles(&core), ["Login", "2", "3"]);
    assert!(!texts(cx, window).iter().any(|t| t == "OK"), "the prompt has closed");

    // Closing the selected last tab lands on "+", which opens a blank tab.
    assert_eq!(cx.read(|cx| view.read(cx).selected()), 2);
    act(cx, window, &view, TabAction::Close, 2);
    assert_eq!(titles(&core), ["Login", "2", "4"]);
    assert_eq!(cx.read(|cx| view.read(cx).selected()), 2, "the new tab is in front");

    cx.update(|cx| view.update(cx, |v, cx| v.select(0, cx)));
    act(cx, window, &view, TabAction::CloseOthers, 0);
    assert_eq!(titles(&core), ["Login"]);
    assert_eq!(cx.read(|cx| view.read(cx).selected()), 0);
    // The last tab stays.
    act(cx, window, &view, TabAction::Close, 0);
    assert_eq!(titles(&core), ["Login"]);

    // The latest closed first, each as a new numbered tab in front.
    act(cx, window, &view, TabAction::ReopenClosed, 0);
    act(cx, window, &view, TabAction::ReopenClosed, 0);
    assert_eq!(titles(&core), ["Login", "5", "6"]);
    assert_eq!(cx.read(|cx| view.read(cx).selected()), 2);
    let (req, _) = cx.read(|cx| view.read(cx).editors(2)).expect("the reopened tab's editors");
    assert!(text_of(cx, &req).starts_with("GET /a "), "{}", text_of(cx, &req));
}

#[gpui_kit::test]
fn a_tab_with_no_target_asks_for_one_then_sends(cx: &mut TestAppContext) {
    let _serial = SERIAL.lock();
    let svc = origin();
    let ctx = context();
    let (core, window, view) = open(cx, &ctx);
    shows(cx, window, &["Target: Not specified"]);
    let (req, resp) = cx.read(|cx| view.read(cx).editors(0)).expect("the blank tab's editors");
    cx.update(|cx| req.update(cx, |e, cx| e.set_message(None, Some(get("/typed")), None, cx)));

    // With no target, it is asked for first, on the request's Host header.
    click(cx, window, "repeater-send");
    shows(cx, window, &[TargetDialog::NOTE, "Host:", "Port:", "Override SNI", "Use HTTPS", "OK", "Cancel"]);
    let host = cx.update_window(window, |_, window, _| window.find("repeater-target-host").value().map(str::to_string)).expect("the host field");
    assert_eq!(host.as_deref(), Some("127.0.0.1"));
    cx.update_window(window, |_, window, cx| {
        window.click("repeater-target-port", cx);
        window.press("secondary-a", cx);
        window.input(&svc.port().to_string(), cx);
        window.press("enter", cx);
    })
    .expect("give the port");
    wait(cx, "the response", |cx| front(cx, &core, &view).0 == "Done" && text_of(cx, &resp).ends_with("hello /typed"));
    shows(cx, window, &[&format!("Target: http://127.0.0.1:{}", svc.port()), "HTTP/1"]);
}

#[gpui_kit::test]
fn the_saved_tabs_come_back_in_another_repeater(cx: &mut TestAppContext) {
    let _serial = SERIAL.lock();
    let svc = origin();
    let ctx = context();
    let (core, window, view) = open(cx, &ctx);
    ctx.send_to(RepeaterTool::NAME, Some(&svc), Some(&get("/saved")), None, None);
    cx.run_until_parked();
    click(cx, window, "repeater-send");
    wait(cx, "the response", |cx| front(cx, &core, &view).0 == "Done");
    core.model().rename_tab(1, Some("Saved"));
    let state = core.save_state().expect("the tabs are saved");

    let (other, window, view) = open(cx, &ctx);
    other.restore_state(state);
    cx.run_until_parked();
    assert_eq!(titles(&other), ["1", "Saved"]);
    assert_eq!(cx.read(|cx| view.read(cx).selected()), 1, "the last restored tab is in front");
    let (req, resp) = cx.read(|cx| view.read(cx).editors(1)).expect("the restored tab's editors");
    assert!(text_of(cx, &req).starts_with("GET /saved "), "{}", text_of(cx, &req));
    assert!(text_of(cx, &resp).ends_with("hello /saved"), "{}", text_of(cx, &resp));
    shows(cx, window, &[&format!("Target: http://127.0.0.1:{}", svc.port())]);
    assert!(other.save_state().is_some(), "repeater tab state restored");
}

#[gpui_kit::test]
fn a_tabs_notes_are_saved_with_it_and_come_back(cx: &mut TestAppContext) {
    let _serial = SERIAL.lock();
    let ctx = context();
    let note = |cx: &mut TestAppContext, window: AnyWindowHandle, text: &str| {
        click(cx, window, "dock-notes");
        // Into the pane, which opens beside its tab.
        cx.update_window(window, |_, w, cx| {
            let (at, modifiers) = (w.find("dock-notes").bounds().origin + point(px(-150.), px(40.)), Modifiers::default());
            w.dispatch_event(MouseDownEvent { button: MouseButton::Left, position: at, modifiers, click_count: 1, first_mouse: false }.to_platform_input(), cx);
            w.dispatch_event(MouseUpEvent { button: MouseButton::Left, position: at, modifiers, click_count: 1 }.to_platform_input(), cx);
            w.render_frame(cx);
            w.input(text, cx);
        })
        .expect("type");
        cx.run_until_parked();
    };
    let (core, window, _) = open(cx, &ctx);
    note(cx, window, "repnote");
    let state = core.save_state().expect("the tabs are saved");
    assert!(state.to_string().contains("\"repnote\""), "{state}");

    let (other, window, _) = open(cx, &ctx);
    other.restore_state(state);
    cx.run_until_parked();
    note(cx, window, "!");
    assert!(other.save_state().expect("saved").to_string().contains("\"repnote!\""), "the pane shows the note it was saved with");
}

#[gpui_kit::test]
fn the_settings_pane_shows_its_blocks_and_restores_them(cx: &mut TestAppContext) {
    let _serial = SERIAL.lock();
    let ctx = context();
    let s = ctx.settings().clone();
    let (window, page) = testing::open(cx, size(px(1000.), px(1400.)), move |window, cx| cx.new(|cx| settings_page(&s, window, cx)));
    let (titles, kinds) = cx.read(|cx| (page.read(cx).block_titles().to_vec(), page.read(cx).kinds().iter().copied().collect::<Vec<_>>()));
    assert_eq!(titles, ["Connections", "Message modification", "Redirects", "Streaming responses"]);
    assert_eq!(kinds, [Kind::Project]);
    let mut want: Vec<String> = Keys::CHECKS.iter().map(|(_, l)| sentence(l)).collect();
    want.extend(Keys::FOLLOW_LABELS.iter().map(|l| sentence(l)));
    want.extend([Keys::FOLLOW_CAPTION.to_string(), sentence(Keys::TIMEOUT_LABEL)]);
    shows(cx, window, &want.iter().map(String::as_str).collect::<Vec<_>>());

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("repeater-stream-timeout", cx);
        window.press("secondary-a", cx);
        window.input("30", cx);
    })
    .expect("type a timeout");
    cx.run_until_parked();
    assert_eq!(ctx.settings().get_int(Keys::STREAM_TIMEOUT, 600), 30);

    ctx.settings().set_bool(Keys::H1_REUSE, true);
    ctx.settings().set_bool(Keys::UNPACK, false);
    ctx.settings().set(Keys::FOLLOW, "always");
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| page.update(cx, |p, cx| p.restore_all(window, cx))).expect("restore");
    cx.run_until_parked();
    for block in &Keys::BLOCKS {
        for key in block.keys {
            assert_eq!(ctx.settings().get(key, Keys::default_of(key)), Keys::default_of(key), "{key} is back to its default");
        }
    }
    let shown = cx
        .update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.find("repeater-stream-timeout").value().map(str::to_string)
        })
        .expect("the field");
    assert_eq!(shown.as_deref(), Some("600"));
}

#[gpui_kit::test]
fn a_cleared_timeout_is_back_at_its_default_and_shows_it(cx: &mut TestAppContext) {
    let _serial = SERIAL.lock();
    let ctx = context();
    let s = ctx.settings().clone();
    let (window, _) = testing::open(cx, size(px(1000.), px(1400.)), move |window, cx| cx.new(|cx| settings_page(&s, window, cx)));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("repeater-stream-timeout", cx);
        window.press("secondary-a", cx);
        window.input("5", cx);
    })
    .expect("type a timeout");
    cx.run_until_parked();
    assert_eq!(ctx.settings().get(Keys::STREAM_TIMEOUT, ""), "5");
    let field = cx
        .update_window(window, |_, window, cx| {
            window.press("secondary-a", cx);
            window.press("backspace", cx);
            window.render_frame(cx);
            let f = window.find("repeater-stream-timeout");
            (f.value().map(str::to_string), f.placeholder().map(str::to_string))
        })
        .expect("clear it");
    cx.run_until_parked();
    assert_eq!(ctx.settings().get(Keys::STREAM_TIMEOUT, ""), "600", "blank is the default, not the 5 typed before");
    assert_eq!(field, (Some(String::new()), Some("600".to_string())), "and the blank field shows it");
}

#[gpui_kit::test]
fn the_hotkeys_send_and_step_through_the_tabs(cx: &mut TestAppContext) {
    let _serial = SERIAL.lock();
    let ctx = context();
    let (core, window, view) = open(cx, &ctx);
    let svc = origin();
    for path in ["/a", "/b"] {
        ctx.send_to(RepeaterTool::NAME, Some(&svc), Some(&get(path)), None, None);
    }
    wait(cx, "both tabs", |_| titles(&core).len() == 3);
    let key = |cx: &mut TestAppContext, name: &str| cx.update_window(window, |_, window, cx| view.update(cx, |v, cx| v.hotkey(name, window, cx))).expect("open");
    let at = |cx: &mut TestAppContext| cx.read(|cx| view.read(cx).selected());
    assert_eq!(at(cx), 2, "the tab sent last is in front");
    assert!(key(cx, "Go to next tab") && at(cx) == 0, "round to the first");
    assert!(key(cx, "Go to previous tab") && at(cx) == 2);
    assert!(key(cx, "Go to previous tab") && at(cx) == 1);
    assert!(key(cx, "Send Repeater request"));
    let (_, response) = cx.read(|cx| view.read(cx).editors(1)).expect("editors");
    wait(cx, "the answer", |cx| text_of(cx, &response).ends_with("hello /a"));
    assert!(!key(cx, "Search in editor"), "the editor's, not the tool's");
}

#[gpui_kit::test]
fn a_cancelled_send_clears_the_response_pane(cx: &mut TestAppContext) {
    let _serial = SERIAL.lock();
    let ctx = context();
    let (core, window, view) = open(cx, &ctx);
    ctx.send_to(RepeaterTool::NAME, Some(&origin()), Some(&get("/a")), None, None);
    wait(cx, "the tab", |_| titles(&core).len() == 2);
    click(cx, window, "repeater-send");
    let (_, response) = cx.read(|cx| view.read(cx).editors(1)).expect("editors");
    wait(cx, "the answer", |cx| text_of(cx, &response).ends_with("hello /a"));
    // Takes connections and never answers.
    let silent = TcpListener::bind("127.0.0.1:0").expect("listen");
    core.model().tab_mut(1).port = silent.local_addr().expect("a port").port().to_string();
    click(cx, window, "repeater-send");
    click(cx, window, "repeater-cancel");
    assert_eq!(front(cx, &core, &view), ("Failed: cancelled".to_string(), String::new(), "2/2".to_string()));
    assert_eq!(text_of(cx, &response), "");
}

/// Runs one of the agent's tools as the agent does, off the UI thread.
fn call(cx: &mut TestAppContext, ctx: &Arc<SuiteContext>, stop: bool, name: &'static str, args: Value) -> Result<String, String> {
    let ctx = ctx.clone();
    let running = thread::spawn(move || {
        let tool = tools::builtin().into_iter().find(|t| t.name == name).expect("a tool of that name");
        (tool.run)(&Run { ctx: &ctx, caller: "agent", stopped: &|| stop, chat: None }, &args)
    });
    wait(cx, name, |_| running.is_finished());
    running.join().expect("the tool runs")
}

#[gpui_kit::test]
fn the_agent_works_in_an_open_tab(cx: &mut TestAppContext) {
    let _serial = SERIAL.lock();
    let (svc, elsewhere, listener) = (origin(), origin(), TcpListener::bind("127.0.0.1:0").expect("listen"));
    let silent = HttpService::new("127.0.0.1", i32::from(listener.local_addr().expect("a port").port()), false);
    let ctx = context();
    let (core, window, view) = open(cx, &ctx);
    ctx.register_tool(core.clone());
    let send_to = |request: &str| json!({"tool": "repeater", "url": svc.url(), "request": request, "caption": "mine"});
    assert!(call(cx, &ctx, false, "list_tabs", json!({})).unwrap_err().starts_with("Nothing is in scope"));
    for known in [&svc, &silent] {
        ctx.scope().include_url(known, None, true);
    }
    ctx.scope().exclude_url(&svc, Some("/logout"), false);

    let opened = call(cx, &ctx, false, "send_to", send_to("GET /a HTTP/1.1\nHost: x\n\n")).expect("opened");
    let id = core.model().request_tabs()[1].id();
    assert_eq!(opened, format!("Opened in repeater as tab {id}."));
    let list = call(cx, &ctx, false, "list_tabs", json!({})).expect("a list");
    assert_eq!(list, format!("repeater {id} \"mine\" GET {}/a: Ready\n[1 more without a target in scope]\n", svc.url()));

    // What the user has typed is there to send, and to come back to once the agent has put its own text.
    let (req, _) = cx.read(|cx| view.read(cx).editors(1)).expect("the tab's editors");
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let text = req.read(cx).text_state(EditorText::Pretty).clone();
        text.update(cx, |s, cx| s.set_selected_range(6..6, cx));
        let focus = text.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        window.input("typed", cx);
    })
    .expect("type");
    cx.run_until_parked();
    let edit = json!({"tab": id, "request": "GET /b HTTP/1.1\nHost: x\n\n", "title": "renamed", "notes": "one"});
    assert_eq!(call(cx, &ctx, false, "edit_tab", edit), Ok(format!("Changed tab {id}.")));
    call(cx, &ctx, false, "edit_tab", json!({"tab": id, "notes": "two"})).expect("changed");
    {
        let m = core.model();
        assert_eq!((m.tab(1).title.as_str(), m.tab(1).notes.as_str()), ("renamed", "one\ntwo"));
        assert!(m.tab(1).request.starts_with(b"GET /b HTTP/1.1\r\n"));
    }
    assert!(text_of(cx, &req).starts_with("GET /b "));

    let sent = call(cx, &ctx, false, "repeater_send", json!({"tab": id})).expect("a response");
    assert!(sent.starts_with("Done. ") && sent.ends_with("\r\n\r\nhello /b"), "{sent}");
    assert_eq!(front(cx, &core, &view).2, "1/1", "the user sees the send");
    // By its response the agent's trace finds it in the log.
    let recorded = ctx.store().all().pop().expect("the send");
    assert_eq!((recorded.tool(), recorded.response().as_deref()), ("repeater", core.model().tab(1).history().last().expect("the send").response.as_ref()));
    let read = call(cx, &ctx, false, "get_tab", json!({"tool": "repeater", "tab": id})).expect("the tab");
    assert!(read.contains("\nsend 1: GET /b HTTP/1.1 Done ") && read.contains("notes: one\ntwo\n\nGET /b "), "{read}");
    let read = call(cx, &ctx, false, "get_tab", json!({"tool": "repeater", "tab": id, "part": "response", "offset": 4})).expect("the response");
    assert!(read.starts_with("/1.1 200 OK"), "{read}");

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.dispatch_action(Box::new(Undo), cx);
    })
    .expect("undo");
    cx.run_until_parked();
    assert!(text_of(cx, &req).starts_with("GET /atyped "), "{}", text_of(cx, &req));

    // Out of scope: another host, and a path that only the server's reading of it leads to, or of the body.
    let logged = ctx.store().size();
    assert!(call(cx, &ctx, false, "edit_tab", json!({"tab": id, "url": elsewhere.url()})).unwrap_err().contains("not in scope"));
    let hidden = HttpMessage::new(b"POST /b HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\nGET /logout HTTP/1.1\r\n\r\n".to_vec());
    for request in [get("/x/../logout"), get("/%6cogout"), hidden] {
        cx.update(|cx| req.update(cx, |e, cx| e.set_message(Some(svc.clone()), Some(request.clone()), None, cx)));
        core.model().tab_mut(1).request = request.raw().to_vec();
        assert!(call(cx, &ctx, false, "repeater_send", json!({"tab": id})).unwrap_err().contains("not in scope"), "{request}");
    }
    assert_eq!(ctx.store().size(), logged, "and nothing was sent");

    // A site that is in scope as a whole may be sent two requests in one, but does not pass them on to one that is not.
    let whole = origin();
    ctx.scope().include_url(&whole, None, true);
    ctx.settings().set(Keys::FOLLOW, "always");
    for (framing, arrives) in [("Content-Length: 0\n\n", "200 OK"), ("Transfer-Encoding: chunked\n\n0\n\nGET /logout HTTP/1.1\n\n", "307 Moved")] {
        let request = format!("POST /to/{} HTTP/1.1\nHost: x\n{framing}", svc.port());
        call(cx, &ctx, false, "edit_tab", json!({"tab": id, "url": whole.url(), "request": request})).expect("changed");
        let sent = call(cx, &ctx, false, "repeater_send", json!({"tab": id})).expect("a response");
        assert!(sent.contains(arrives), "{framing}: {sent}");
    }

    // Stop gives up a send that has no answer.
    call(cx, &ctx, false, "edit_tab", json!({"tab": id, "url": silent.url(), "request": "GET / HTTP/1.1\n\n"})).expect("changed");
    assert_eq!(call(cx, &ctx, true, "repeater_send", json!({"tab": id})), Err("Stopped.".into()));
    assert_eq!(front(cx, &core, &view).0, "Failed: cancelled");

    assert_eq!(call(cx, &ctx, false, "edit_tab", json!({"tab": id, "close": true})), Ok(format!("Closed tab {id}.")));
    assert_eq!(titles(&core), ["1", "2"], "a blank tab takes its place, as when the user closes the last of the strip");
}

#[gpui_kit::test]
fn another_project_starts_without_the_tabs_of_the_last(cx: &mut TestAppContext) {
    let _serial = SERIAL.lock();
    let ctx = context();
    let (core, _, view) = open(cx, &ctx);
    assert!(!core.has_contents(), "a blank tab is nothing to lose");
    for path in ["/one", "/two"] {
        ctx.send_to(RepeaterTool::NAME, Some(&origin()), Some(&get(path)), None, None);
    }
    cx.run_until_parked();
    let old = core.save_state().expect("a state");
    assert!(core.has_contents());
    core.clear_state();
    cx.run_until_parked();
    assert_eq!(titles(&core), ["1"], "a blank tab, numbered anew");
    assert!(!core.model().can_reopen(), "nor is an old tab to be reopened");
    let (req, _) = cx.read(|cx| view.read(cx).editors(0)).expect("the tab's editors");
    assert_eq!(text_of(cx, &req), "");
    assert!(cx.read(|cx| view.read(cx).editors(1)).is_none());
    core.clear_state();
    core.restore_state(old);
    cx.run_until_parked();
    assert_eq!(titles(&core), ["1", "2", "3"], "the new project's own are there");
}
