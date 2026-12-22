use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex, MutexGuard, Once};

use gpui_kit::base::test_support::texts;
use gpui_kit::test::TestWindowExt;
// Not `gpui_kit::*`: its `test` would shadow `#[test]`.
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Entity, InputEvent as _, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point, TestAppContext, Window, px, size,
};
use rustsuite_core::agent::config::{self, Config, DEFAULT_MODEL, Format, Mode, Server};
use rustsuite_core::agent::tools::{self, Effect, Tool};
use rustsuite_core::agent::{model, secret, subagents};
use rustsuite_core::core::{Settings, SuiteContext};
use rustsuite_ui::settings::rows_table::Cell;
use rustsuite_ui::settings::settings_page::SettingsPage;
use rustsuite_ui::testing;

use super::Page;
use crate::Agent;

/// The agent's settings are one file for the process: the tests take turns, each from the defaults.
pub(crate) fn turn() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    static ONCE: Once = Once::new();
    let turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    ONCE.call_once(|| {
        let home = std::env::temp_dir().join(format!("rustsuite-agent-settings-{}", std::process::id()));
        // SAFETY: every test waits here before it starts anything.
        unsafe {
            std::env::set_var("HOME", &home);
            std::env::set_var("USERPROFILE", &home);
            std::env::set_var("RUSTSUITE_SETTINGS", home.join("settings.json"));
        }
        Settings::in_memory();
    });
    config::change(|c| *c = Config::default()).unwrap();
    turn
}

fn agent() -> Arc<Agent> {
    let ctx = SuiteContext::new();
    Agent::new(&ctx)
}

fn open(cx: &mut TestAppContext, agent: &Arc<Agent>, page: Page) -> AnyWindowHandle {
    let agent = agent.clone();
    let (window, _): (_, Entity<SettingsPage>) = testing::open(cx, size(px(1100.), px(1000.)), move |window, cx| page(&agent, window, cx));
    cx.run_until_parked();
    window
}

/// Runs `f` in the window, then lets what it started finish.
fn act<R>(cx: &mut TestAppContext, window: AnyWindowHandle, f: impl FnOnce(&mut Window, &mut App) -> R) -> R {
    let r = cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        f(window, cx)
    });
    cx.run_until_parked();
    r.unwrap()
}

fn shown(cx: &mut TestAppContext, window: AnyWindowHandle) -> Vec<String> {
    act(cx, window, |window, _| texts(window).iter().filter(|t| t.visible()).map(|t| t.text().to_string()).collect())
}

/// The middle of the last `text` painted: a dialog paints over the page.
fn place(window: &Window, text: &str) -> Point<Pixels> {
    let at = texts(window).iter().rfind(|t| t.visible() && t.text() == text).map(|t| t.bounds().center());
    at.unwrap_or_else(|| panic!("{text} is not among {:?}", texts(window).iter().map(|t| t.text().to_string()).collect::<Vec<_>>()))
}

fn press_at(window: &mut Window, position: Point<Pixels>, cx: &mut App) {
    let (button, modifiers, click_count) = (MouseButton::Left, Modifiers::default(), 1);
    window.dispatch_event(MouseDownEvent { button, position, modifiers, click_count, first_mouse: false }.to_platform_input(), cx);
    window.render_frame(cx);
    window.dispatch_event(MouseUpEvent { button, position, modifiers, click_count }.to_platform_input(), cx);
}

fn press(cx: &mut TestAppContext, window: AnyWindowHandle, text: &str) {
    act(cx, window, |window, cx| press_at(window, place(window, text), cx));
}

fn fill(cx: &mut TestAppContext, window: AnyWindowHandle, id: &'static str, text: &str) {
    act(cx, window, |window, cx| {
        window.click(id, cx);
        window.press("secondary-a", cx);
        window.press("backspace", cx);
        window.input(text, cx);
    });
}

fn click(cx: &mut TestAppContext, window: AnyWindowHandle, id: &'static str) {
    act(cx, window, |window, cx| window.click(id, cx));
}

#[gpui_kit::test]
fn a_provider_and_its_key_are_saved_and_removed(cx: &mut TestAppContext) {
    let _turn = turn();
    let window = open(cx, &agent(), super::models::page);
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1", server.local_addr().unwrap());

    click(cx, window, "provider-add");
    fill(cx, window, "provider-name", "Lab Box");
    fill(cx, window, "provider-url", "127.0.0.1/v1");
    fill(cx, window, "provider-key", "sk-test");
    fill(cx, window, "provider-models", "qwen");
    press(cx, window, "Save");
    assert!(config::get().providers.is_empty(), "an address without a scheme is refused");
    press(cx, window, "OK");
    fill(cx, window, "provider-url", &format!("{url}/"));
    press(cx, window, "Save");

    let saved = config::get().providers["lab-box"].clone();
    assert_eq!((saved.name.as_deref(), saved.format, saved.base_url.as_deref()), (Some("Lab Box"), Some(Format::OpenAi), Some(&*url)), "the form came back as typed");
    assert_eq!(saved.models, ["qwen"]);
    assert_eq!(secret(&model::key_file("lab-box")).as_deref(), Some("sk-test"));
    assert!(!serde_json::to_string(&*config::get()).unwrap().contains("sk-test"), "the key is not among the settings");
    assert!(shown(cx, window).contains(&url), "the table lists it");

    let answered = std::thread::spawn(move || {
        let (mut stream, _) = server.accept().unwrap();
        let head: Vec<String> = BufReader::new(&stream).lines().map_while(Result::ok).take_while(|l| !l.is_empty()).collect();
        let body = r#"{"object":"list","data":[{"id":"qwen","object":"model"},{"id":"new-one","object":"model"}]}"#;
        write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        head
    });
    click(cx, window, "provider-fetch");
    press(cx, window, "Save");
    assert!(answered.join().unwrap().iter().any(|l| l.to_lowercase() == "authorization: bearer sk-test"));
    assert_eq!(config::get().providers["lab-box"].models, ["qwen", "new-one"], "what it has beside those listed is added");

    config::change(|c| c.model = "lab-box/qwen".into()).unwrap();
    click(cx, window, "provider-remove");
    press(cx, window, "Remove");
    assert!(config::get().providers.is_empty());
    assert_eq!(config::get().model, DEFAULT_MODEL, "its model cannot stay the default");
    assert_eq!(secret(&model::key_file("lab-box")), None, "no key waits for the next provider of that name");
}

#[gpui_kit::test]
fn a_number_is_taken_when_its_typing_ends(cx: &mut TestAppContext) {
    let _turn = turn();
    let window = open(cx, &agent(), super::models::page);
    fill(cx, window, "agent-steps", "7");
    fill(cx, window, "agent-longest", "900");
    click(cx, window, "agent-steps");
    assert_eq!((config::get().max_steps, config::get().max_tokens), (7, Some(900)));
    fill(cx, window, "agent-steps", "0");
    click(cx, window, "agent-longest");
    assert_eq!(config::get().max_steps, 7, "no question could be answered in 0 steps");
    fill(cx, window, "agent-longest", "");
    click(cx, window, "agent-steps");
    assert_eq!(config::get().max_tokens, None, "empty is the model's own");

    // The window may close before the caret has left; a field nobody typed in then changes nothing.
    fill(cx, window, "agent-steps", "9");
    config::change(|c| c.max_tokens = Some(5)).unwrap();
    act(cx, window, |window, _| window.remove_window());
    cx.run_until_parked();
    assert_eq!((config::get().max_steps, config::get().max_tokens), (9, Some(5)));
}

#[gpui_kit::test]
fn servers_are_saved_only_once_what_they_start_was_shown(cx: &mut TestAppContext) {
    let _turn = turn();
    let agent = agent();
    let window = open(cx, &agent, super::mcp::page);
    let server = Server {
        command: Some("/no/such/program".into()),
        args: vec!["-y".into(), "a b".into(), "\u{202e}txt".into()],
        env: BTreeMap::from([("API_TOKEN".to_string(), "${SECRET}".to_string())]),
        ..Server::default()
    };
    let servers = BTreeMap::from([("files".to_string(), server)]);
    let import = |cx: &mut TestAppContext| {
        let (ctx, servers) = (agent.ctx.clone(), servers.clone());
        act(cx, window, move |window, cx| super::mcp::confirm_import(&ctx, servers, window, cx));
    };

    import(cx);
    let drawn = shown(cx, window).join("\n");
    assert!(drawn.contains(r#"/no/such/program -y "a b" "\u{202e}txt""#), "the whole command, with what would be misread written out: {drawn}");
    assert!(drawn.contains("API_TOKEN=\"${SECRET}\""), "{drawn}");
    press(cx, window, "Cancel");
    assert!(config::get().servers.is_empty());

    import(cx);
    assert!(config::get().servers.is_empty());
    press(cx, window, "Save and connect");
    assert_eq!(config::get().servers, servers);
}

#[gpui_kit::test]
fn a_server_is_added_and_edited_in_the_form(cx: &mut TestAppContext) {
    let _turn = turn();
    let window = open(cx, &agent(), super::mcp::page);
    let other = serde_json::from_str(r#"{"timeout":5}"#).unwrap();
    let key = BTreeMap::from([("KEY".to_string(), "two\nlines".to_string())]);
    config::change(|c| drop(c.servers.insert("one".into(), Server { command: Some("/no/such".into()), env: key.clone(), disabled: true, other, ..Server::default() }))).unwrap();
    press(cx, window, "one");
    click(cx, window, "server-edit");
    fill(cx, window, "server-name", "two");
    fill(cx, window, "server-args", "--root\n/tmp/a b\n");
    press(cx, window, "Save");
    let config = config::get();
    assert_eq!(config.servers.keys().collect::<Vec<_>>(), ["two"]);
    let server = &config.servers["two"];
    assert_eq!(server.args, ["--root", "/tmp/a b"]);
    assert!(server.disabled && server.env == key && server.other.contains_key("timeout"), "what was not touched stays: {server:?}");

    click(cx, window, "server-edit");
    act(cx, window, |window, cx| {
        let label = place(window, "Kind:");
        press_at(window, Point { x: label.x + px(150.), ..label }, cx);
    });
    for key in ["down", "enter"] {
        act(cx, window, |window, cx| window.press(key, cx));
    }
    assert!(shown(cx, window).iter().any(|t| t == "Address:"), "the form asks for what the kind needs");
    fill(cx, window, "server-url", "http://127.0.0.1:1/mcp");
    fill(cx, window, "server-headers", "X-Key: a:b");
    // Tab leaves the text for the check box after it.
    act(cx, window, |window, cx| window.press("tab", cx));
    press(cx, window, "Save");
    let server = config::get().servers["two"].clone();
    assert_eq!((server.url.as_deref(), server.command), (Some("http://127.0.0.1:1/mcp"), None));
    assert_eq!(server.headers, BTreeMap::from([("X-Key".to_string(), "a:b".to_string())]));
}

#[gpui_kit::test]
fn a_mode_is_chosen_for_a_tool_and_for_its_group(cx: &mut TestAppContext) {
    let _turn = turn();
    let agent = agent();
    let window = open(cx, &agent, super::tools::page);
    let group = tools::all()[0].group.clone();
    let of_group = || tools::all().into_iter().filter(|t| t.group == group).collect::<Vec<Tool>>();

    // The first tool, then its choices, from the keyboard.
    press(cx, window, &group);
    let first = || tools::all()[0].mode();
    let starts = first();
    let key = |cx: &mut TestAppContext, key: &str| act(cx, window, |window, cx| window.press(key, cx));
    key(cx, "space");
    assert!(of_group().iter().all(|t| t.mode() == Mode::Off), "a group whose tools differ is not allowed as a whole by one key");
    config::change(|c| c.tools.clear()).unwrap();
    key(cx, "down");
    key(cx, "space");
    assert_ne!(first(), starts);
    assert_eq!(config::get().tools.len(), 1, "only that tool");
    key(cx, "space");
    key(cx, "space");
    assert_eq!(first(), starts);
    assert!(config::get().tools.is_empty(), "nothing is kept of a tool that does what it does from the start");

    act(cx, window, |window, cx| press_at(window, Point { x: place(window, "Off").x, y: place(window, &group).y }, cx));
    assert!(of_group().iter().all(|t| t.mode() == Mode::Off), "Off on the heading");
    assert!(tools::all().iter().all(|t| t.group == group || t.mode() != Mode::Off), "and on no other");

    // A tool that gives the agent more to reach is never allowed outright.
    let tool = Tool { effect: Effect::Grants, ..tools::all().swap_remove(0) };
    let key = tool.key.clone();
    let line = super::tools::Line { heading: true, name: String::new(), about: String::new(), tools: vec![tool.into()] };
    assert!(matches!(line.cell(2), Cell::Text(_)), "Allow is not offered");
    act(cx, window, |_, cx| line.choose(Mode::Allow, &agent.ctx, cx));
    assert_ne!(config::get().tools.get(&key), Some(&Mode::Allow));
    assert!(matches!(line.cell(3), Cell::Radio(true)), "it asks");
}

#[gpui_kit::test]
fn subagents_are_listed_and_switched_off(cx: &mut TestAppContext) {
    let _turn = turn();
    let agent = agent();
    let folder = subagents::folder();
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("idor.md"), "---\nname: idor\ndescription: Tries the ids of others\ntools: get_message\n---\nYou try ids.\n").unwrap();
    let window = open(cx, &agent, super::subagents::page);
    std::fs::remove_file(folder.join("idor.md")).unwrap();
    let on_page = shown(cx, window);
    assert!(["idor", "You", "scout", "Built in"].iter().all(|text| on_page.iter().any(|t| t == text)), "{on_page:?}");
    press(cx, window, "idor");
    assert!(shown(cx, window).iter().any(|t| t.contains("Tools: get_message")), "{:?}", shown(cx, window));
    for (typed, kept) in [("2", 2), ("0", 2), ("999", 2), ("", 4)] {
        fill(cx, window, "subagents-most", typed);
        act(cx, window, |window, cx| window.press("enter", cx));
        assert_eq!(config::get().subagents_at_once, kept, "{typed}");
    }
}

#[gpui_kit::test]
fn the_scan_has_instructions_of_its_own(cx: &mut TestAppContext) {
    let _turn = turn();
    let agent = agent();
    let window = open(cx, &agent, super::prompt::page);
    fill(cx, window, "agent-prompt-scan", "Look at cookies only.");
    act(cx, window, |window, _| window.remove_window());
    cx.run_until_parked();
    let now = config::get();
    assert_eq!((now.scan_prompt.as_deref(), now.prompt.as_deref()), (Some("Look at cookies only."), None));
}

#[gpui_kit::test]
fn instructions_are_saved_though_the_window_closes_while_typing(cx: &mut TestAppContext) {
    let _turn = turn();
    let agent = agent();
    let opener = agent.clone();
    // Held on to, as the suite does with the pages of the last window.
    let (window, _page): (_, Entity<SettingsPage>) = testing::open(cx, size(px(1100.), px(1000.)), move |window, cx| super::prompt::page(&opener, window, cx));
    cx.run_until_parked();
    fill(cx, window, "agent-prompt-text", "Answer in Dutch.");
    act(cx, window, |window, _| window.remove_window());
    cx.run_until_parked();
    assert_eq!(config::get().prompt.as_deref(), Some("Answer in Dutch."));

    let window = open(cx, &agent, super::prompt::page);
    act(cx, window, |window, _| window.remove_window());
    assert_eq!(config::get().prompt.as_deref(), Some("Answer in Dutch."), "the page opens with it");

    let window = open(cx, &agent, super::prompt::page);
    // Another window of the suite saves newer ones: leaving the old text alone does not put it back.
    click(cx, window, "agent-prompt-text");
    config::change(|c| c.prompt = Some("Answer in Frisian.".into())).unwrap();
    act(cx, window, |window, cx| window.press("tab", cx));
    assert_eq!(config::get().prompt.as_deref(), Some("Answer in Frisian."));
    act(cx, window, |window, cx| window.click(("block-gear", 1usize), cx));
    for key in ["down", "enter"] {
        act(cx, window, |window, cx| window.press(key, cx));
    }
    assert_eq!(config::get().prompt, None);
}
