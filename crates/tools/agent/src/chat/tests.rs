//! The tab, headless, with a provider on this machine that answers from a script.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::rc::Rc;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use gpui_kit::base::test_support::texts;
use gpui_kit::component::table::TableDelegate as _;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
// Not `gpui_kit::*`: its `test` would shadow `#[test]`.
use gpui_kit::{AnyWindowHandle, App, AppContext as _, ElementId, Entity, Pixels, Role, ScrollDelta, SharedString, TestAppContext, Window, point, px, size};
use parking_lot::Mutex;
use rustsuite_core::agent::chats::{Line, Question, Reply, State};
use rustsuite_core::agent::skills::{self, Skill};
use rustsuite_core::agent::{config, model};
use rustsuite_core::core::{HttpMessage, HttpService, SuiteContext, ToolModule};
use rustsuite_core::issues::{Issues, Status};
use rustsuite_core::proxy::{EmbeddedBrowser, MatchReplaceRule, ProxyServer};
use rustsuite_core::ui::MessageActions;
use rustsuite_ui::message_editor::MessageEditor;
use rustsuite_ui::{shell, testing};
use serde_json::{Value, json};

use super::{Chat, logged};
use crate::settings::tests::turn;
use crate::{Agent, NAME};

/// What the provider answers next.
static SCRIPT: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());

static PROVIDER: LazyLock<()> = LazyLock::new(|| {
    let port = serve(|_| SCRIPT.lock().pop_front().expect("the script has an answer for each request"));
    // SAFETY: each test waits here before it starts, and the others wait for their turn.
    unsafe {
        std::env::set_var("ANTHROPIC_API_KEY", "test-key");
        std::env::set_var("ANTHROPIC_BASE_URL", format!("http://127.0.0.1:{port}"));
    }
});

/// A server that answers each request with what `reply` makes of its first line; gives its port.
fn serve(reply: impl Fn(&str) -> String + Send + 'static) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("listen");
    let port = listener.local_addr().expect("a port").port();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            // One that goes wrong is not the end of it for the tests that come after.
            if let Err(e) = answer_one(stream, &reply) {
                eprintln!("the server on this machine: {e}");
            }
        }
    });
    port
}

fn answer_one(mut stream: TcpStream, reply: impl Fn(&str) -> String) -> std::io::Result<()> {
    let mut r = BufReader::new(&stream);
    let (mut first, mut length) = (String::new(), 0);
    if r.read_line(&mut first)? == 0 {
        return Ok(());
    }
    let mut line = String::new();
    while r.read_line(&mut line)? > 2 {
        if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            length = v.trim().parse().expect("a length");
        }
        line.clear();
    }
    r.read_exact(&mut vec![0; length])?;
    stream.write_all(reply(&first).as_bytes())
}

fn http(kind: &str, body: &str) -> String {
    format!("HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
}

/// An answer of the provider made of one block.
fn answer(block: Value, delta: Value, why: &str) -> String {
    let events = [
        json!({"type": "message_start", "message": {"id": "m", "type": "message", "role": "assistant", "model": "claude-opus-5-5", "content": [], "usage": {"input_tokens": 12_000, "output_tokens": 1}}}),
        json!({"type": "content_block_start", "index": 0, "content_block": block}),
        json!({"type": "content_block_delta", "index": 0, "delta": delta}),
        json!({"type": "content_block_stop", "index": 0}),
        json!({"type": "message_delta", "delta": {"stop_reason": why}, "usage": {"output_tokens": 10}}),
        json!({"type": "message_stop"}),
    ];
    http("text/event-stream", &events.iter().map(|e| format!("event: {}\ndata: {e}\n\n", e["type"].as_str().expect("a type"))).collect::<String>())
}

fn says(text: &str) -> String {
    answer(json!({"type": "text", "text": ""}), json!({"type": "text_delta", "text": text}), "end_turn")
}

fn calls(tool: &str, input: &Value) -> String {
    answer(json!({"type": "tool_use", "id": "t1", "name": tool, "input": {}}), json!({"type": "input_json_delta", "partial_json": input.to_string()}), "tool_use")
}

/// The suite around the tab, which keeps the name of the tool in front and of the one that has news.
struct Front(AnyWindowHandle, Rc<RefCell<String>>, Rc<RefCell<String>>);

impl shell::Shell for Front {
    fn main_window(&self) -> AnyWindowHandle {
        self.0
    }
    fn select_tool(&self, name: &str, _: &mut App) {
        *self.1.borrow_mut() = name.into();
    }
    fn selected_tool(&self, _: &App) -> String {
        self.1.borrow().clone()
    }
    fn select_tab(&self, _: &str, _: &str, _: &mut App) {}
    fn launch_browser(&self, _: &mut App) {}
    fn badge_tool(&self, name: &str, _: &mut App) {
        *self.2.borrow_mut() = name.into();
    }
}

struct Tab<'a> {
    cx: &'a mut TestAppContext,
    agent: Arc<Agent>,
    window: AnyWindowHandle,
    view: Entity<Chat>,
    front: Rc<RefCell<String>>,
    badged: Rc<RefCell<String>>,
    _turn: std::sync::MutexGuard<'static, ()>,
}

impl<'a> Tab<'a> {
    /// `before` runs once the tool is there and its tab is not.
    fn open(cx: &'a mut TestAppContext, script: Vec<String>, before: impl FnOnce(&Arc<SuiteContext>)) -> Self {
        let turn = turn();
        LazyLock::force(&PROVIDER);
        *SCRIPT.lock() = script.into();
        // The answers come from threads of their own.
        cx.executor().allow_parking();
        // What opens is open in the next frame.
        cx.update(|cx| cx.set_reduce_motion(true));
        let ctx = SuiteContext::new();
        let agent = Agent::new(&ctx);
        agent.init(&ctx);
        before(&ctx);
        let (window, view) = testing::open(cx, size(px(1000.), px(700.)), |window, cx| cx.new(|cx| Chat::new(agent.clone(), window, cx)));
        let (front, badged) = <(Rc<_>, Rc<_>)>::default();
        let shown = Rc::new(Front(window, Rc::clone(&front), Rc::clone(&badged)));
        cx.update(|cx| shell::install(shown, cx));
        // Whoever tests it looks at it.
        cx.update_window(window, |_, window, _| window.activate_window()).expect("the window is there");
        cx.run_until_parked();
        Tab { cx, agent, window, view, front, badged, _turn: turn }
    }

    fn act<T>(&mut self, f: impl FnOnce(&mut Window, &mut App) -> T) -> T {
        let done = self
            .cx
            .update_window(self.window, |_, window, cx| {
                window.render_frame(cx);
                f(window, cx)
            })
            .expect("the window is there");
        self.cx.run_until_parked();
        done
    }

    fn click(&mut self, id: &'static str) {
        self.act(|window, cx| window.click(id, cx));
    }

    fn texts(&mut self) -> Vec<String> {
        self.act(|window, _| texts(window).iter().map(|t| t.text().to_string()).collect())
    }

    fn has(&mut self, text: &str) -> bool {
        self.texts().iter().any(|t| t == text)
    }

    fn read<T>(&self, f: impl FnOnce(&Chat, &App) -> T) -> T {
        self.cx.read(|cx| f(self.view.read(cx), cx))
    }

    /// Runs the tab until `done`, in real time.
    fn wait(&mut self, what: &str, done: impl Fn(&mut Self) -> bool) {
        let start = Instant::now();
        loop {
            self.cx.run_until_parked();
            if done(self) {
                return;
            }
            assert!(start.elapsed() < Duration::from_secs(20), "timed out waiting for {what}: {:?}", self.texts());
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Wait until a click answers the card.
    fn seen(&mut self) {
        self.wait("the card to be seen", |t| t.read(|v, _| v.shown.card.is_some() && v.shown.came.1.elapsed() > Duration::from_millis(500)));
    }

    /// Where `text` is on screen, from the top of the window.
    fn top(&mut self, text: &str) -> Pixels {
        let at = self.act(|window, _| texts(window).iter().find(|t| t.text() == text).map(|t| t.bounds().top()));
        at.unwrap_or_else(|| panic!("{text} is not among {:?}", self.texts()))
    }

    /// Put the chat `id` on show.
    fn go(&mut self, id: &str) {
        let id = ElementId::from(SharedString::from(id.to_string()));
        self.act(|window, cx| window.click(id, cx));
    }

    fn typed(&self) -> String {
        self.read(|v, cx| v.input.read(cx).value().to_string())
    }

    /// The request and the response in the window of the log that `f` opens, and how many there are to choose from.
    fn opened(&mut self, f: impl FnOnce(&mut Window, &mut App)) -> (String, String, usize) {
        let before = self.cx.windows();
        self.act(f);
        let window = self.cx.windows().into_iter().find(|w| !before.contains(w)).expect("a window has opened");
        let read = |window: &mut Window, cx: &mut App| {
            let view = gpui_kit::base::Root::read(window, cx).view().clone().downcast::<logged::Logged>().expect("it shows the log");
            let (view, text) = (view.read(cx), |e: &Entity<MessageEditor>| String::from_utf8_lossy(e.read(cx).bytes()).into_owned());
            let pair = view.pair.read(cx);
            (text(pair.request()), text(pair.response()), view.list.as_ref().map_or(1, |list| list.read(cx).table().read(cx).delegate().rows_count(cx)))
        };
        self.cx.update_window(window, |_, window, cx| read(window, cx)).expect("the window is there")
    }

    /// The lines of the latest chat, once it is at rest.
    fn lines(&mut self) -> Vec<Line> {
        self.wait("the chat to rest", |t| t.agent.chats.list().first().is_some_and(|c| c.state == State::Idle));
        let id = self.agent.chats.list().remove(0).id;
        self.agent.chats.with(&id, |c| c.history.lines()).expect("the chat")
    }
}

#[gpui_kit::test]
fn enter_sends_the_question_and_the_answer_shows(cx: &mut TestAppContext) {
    let refused = http("application/json", r#"{"type": "error", "error": {"type": "authentication_error", "message": "no such key"}}"#).replacen("200 OK", "401 Unauthorized", 1);
    let mut tab = Tab::open(cx, vec![says("It is **a shop**."), refused, says("Yes.")], |_| {});
    assert!(tab.has("Map the application"));
    tab.act(|window, cx| {
        window.click("agent-input", cx);
        window.input("What is", cx);
        window.press("shift-enter", cx);
        window.input("this?", cx);
        window.press("enter", cx);
    });
    assert_eq!(tab.typed(), "");
    assert_eq!(tab.lines(), [Line::User { attached: vec![], text: "What is\nthis?".into() }, Line::Agent("It is **a shop**.".into())]);
    tab.wait("the answer on screen", |t| t.has("What is\nthis?") && t.texts().iter().any(|x| x.contains("a shop")));
    let shown = tab.texts();
    assert!(shown.iter().any(|t| t.starts_with("12k of ") && t.contains(" tokens, $")), "{shown:?}");

    // A second question goes to the same chat, and one that failed can be put again.
    tab.act(|window, cx| {
        window.input("Sure?", cx);
        window.press("enter", cx);
    });
    assert_eq!(tab.lines().len(), 3);
    tab.wait("the error", |t| t.texts().iter().any(|x| x.contains("no such key")));
    tab.click("agent-retry");
    tab.wait("the second answer", |t| t.lines().len() == 4);
    assert_eq!(tab.agent.chats.list().len(), 1);
}

#[gpui_kit::test]
fn what_was_said_is_copied_rerun_and_edited(cx: &mut TestAppContext) {
    let answers = ["A ![shop](http://evil.example/a.png).", "Yes.", "Another shop.", "A third."];
    let mut tab = Tab::open(cx, answers.map(says).into(), |_| {});
    let ask = |tab: &mut Tab, text: &str| {
        tab.act(|window, cx| {
            window.click("agent-input", cx);
            window.input(text, cx);
            window.press("enter", cx);
        });
    };
    let user = |text: &str| Line::User { attached: vec![], text: text.into() };
    let at = |tab: &mut Tab, id: &'static str, row: usize| tab.act(|window, cx| window.click((id, row), cx));
    let copied = |tab: &Tab| tab.cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
    let labelled = |tab: &mut Tab, label: &str| tab.act(|window, _| window.try_find_by_label(label)).is_some();
    let rests = |tab: &mut Tab| tab.wait("the answer to be over", |t| t.lines().len() % 2 == 0 && t.read(|v, _| v.shown.state == State::Idle));

    ask(&mut tab, "What is this?");
    rests(&mut tab);
    at(&mut tab, "agent-copy-question", 0);
    assert_eq!(copied(&tab), "What is this?");
    assert!(labelled(&mut tab, "Copied"));
    at(&mut tab, "agent-copy-answer", 1);
    assert!(copied(&tab).contains("shop") && !copied(&tab).contains("![shop]"), "no picture is fetched where it is pasted: {}", copied(&tab));
    tab.cx.executor().advance_clock(Duration::from_secs(2));
    assert!(!labelled(&mut tab, "Copied"));
    tab.click("agent-copy-chat");
    assert!(copied(&tab).starts_with("# What is this?\n\n## You\n\nWhat is this?\n\n## Agent\n\nA "), "{}", copied(&tab));

    // With another question after it, a click alone deletes nothing.
    ask(&mut tab, "Sure?");
    rests(&mut tab);
    at(&mut tab, "agent-rerun", 0);
    assert!(tab.has("Its answer is replaced, and the question after it is deleted."), "{:?}", tab.texts());
    at(&mut tab, "option", 0);
    assert_eq!(tab.lines().len(), 4);
    at(&mut tab, "agent-rerun-answer", 1);
    at(&mut tab, "option", 1);
    rests(&mut tab);
    assert_eq!(tab.lines(), [user("What is this?"), Line::Agent("Another shop.".into())]);

    // An edit gives back what was being written, whether it is sent or not.
    tab.act(|window, cx| {
        window.click("agent-input", cx);
        window.input("Half a thought", cx);
    });
    at(&mut tab, "agent-edit", 0);
    assert_eq!(tab.typed(), "What is this?");
    tab.act(|window, cx| window.press("escape", cx));
    assert_eq!(tab.typed(), "Half a thought");
    at(&mut tab, "agent-edit", 0);
    tab.act(|window, cx| {
        window.input(" Really.", cx);
        window.press("enter", cx);
    });
    rests(&mut tab);
    assert_eq!(tab.lines(), [user("What is this? Really."), Line::Agent("A third.".into())]);
    assert_eq!(tab.typed(), "Half a thought");

    // The effort is the chat's own, and what the next one starts with.
    assert!(tab.has("Effort"));
    tab.click("agent-effort");
    tab.act(|window, cx| {
        let high = window.find_by_label("High").bounds().center() - window.find("popup-menu").bounds().origin;
        window.click_at("popup-menu", high, cx);
    });
    assert!(tab.has("Effort: high"), "{:?}", tab.texts());
    assert_eq!((tab.agent.chats.list()[0].effort, config::get().effort), (Some(config::Effort::High), Some(config::Effort::High)));
}

#[gpui_kit::test]
fn the_list_tells_how_each_chat_is(cx: &mut TestAppContext) {
    let refused = http("application/json", r#"{"type": "error", "error": {"type": "authentication_error", "message": "no such key"}}"#).replacen("200 OK", "401 Unauthorized", 1);
    let call = calls("send_request", &json!({"url": "http://127.0.0.1:1", "request": "GET / HTTP/1.1\nHost: x\n\n"}));
    let mut tab = Tab::open(cx, vec![call, says("Done."), refused], |_| {});
    tab.agent.ctx.scope().include_url(&HttpService::new("127.0.0.1", 1, false), None, true);
    let ask = |tab: &mut Tab| {
        tab.act(|window, cx| {
            window.click("agent-input", cx);
            window.input("Try it", cx);
            window.press("enter", cx);
        });
    };
    *tab.front.borrow_mut() = NAME.into();
    ask(&mut tab);
    tab.wait("the question", |t| t.has("Waiting for you") && t.has("send_request"));
    let id = tab.agent.chats.list()[0].id.clone();

    // It comes to rest behind another, and is new until it is looked at.
    tab.click("agent-new");
    let (_, _, question) = tab.agent.chats.question(&id).expect("it waits");
    tab.agent.chats.answer(&id, question.asked, Reply::No);
    tab.wait("the news", |t| t.has("New answer"));
    tab.go(&id);
    assert!(!tab.has("New answer") && tab.has("Just now"), "{:?}", tab.texts());

    // One that failed while it was looked at is no news, but says so.
    ask(&mut tab);
    tab.wait("the failure", |t| t.has("Failed"));
    assert!(tab.read(|v, _| v.unseen.is_empty()));
}

#[gpui_kit::test]
fn what_is_sent_here_waits_on_a_new_chat(cx: &mut TestAppContext) {
    let request = || HttpMessage::new(b"GET /a HTTP/1.1\r\nHost: shop.example\r\n\r\n".to_vec());
    let service = HttpService::new("shop.example", 443, true);
    // One of them before there is a tab.
    let mut tab = Tab::open(cx, vec![says("Nothing.")], |ctx| {
        let e = ctx.record("proxy", service.clone(), request());
        ctx.send_entry(NAME, &e);
    });
    let labels = |v: &Chat| v.attached.iter().map(|a| a.label.clone()).collect::<Vec<_>>();
    tab.wait("the first", |t| t.read(|v, _| v.attached.len()) == 1);
    let first = tab.read(|v, _| labels(v)).remove(0);
    assert!(first.starts_with('#') && first.ends_with(" GET https://shop.example/a"), "{first}");
    assert_eq!(*tab.front.borrow(), NAME);

    tab.agent.ctx.send_to(NAME, None, Some(&HttpMessage::new(b"a frame".to_vec())), None, Some("WebSocket frame"));
    tab.wait("the second", |t| t.read(|v, _| v.attached.len()) == 2);
    let shown = tab.texts();
    assert!(["WebSocket frame", "Find weaknesses"].iter().all(|t| shown.iter().any(|s| s == t)), "{shown:?}");
    assert!(tab.act(|window, _| window.try_find_by_label("Do not attach WebSocket frame")).is_some(), "each is told from the others without its looks");
    tab.act(|window, cx| {
        window.input("What are these?", cx);
        window.press("enter", cx);
    });
    let Line::User { attached, text } = tab.lines().remove(0) else { panic!("a question comes first") };
    assert_eq!((text.as_str(), attached[0].label.as_str(), attached[1].text.as_str()), ("What are these?", first.as_str(), "a frame"));
    assert!(tab.read(|v, _| v.attached.is_empty() && v.open.is_some()));

    // A chip opens to what was attached; what is sent now is for another chat.
    tab.act(|window, cx| window.click((ElementId::from(("agent-attached", 0usize)), "1"), cx));
    assert!(tab.has("a frame"), "{:?}", tab.texts());
    tab.agent.ctx.send_to(NAME, Some(&service), Some(&request()), None, None);
    tab.wait("the third", |t| t.read(|v, _| v.attached.len()) == 1);
    assert!(tab.read(|v, _| v.open.is_none()) && tab.has("New chat"));
}

#[gpui_kit::test]
fn a_click_answers_what_a_tool_waits_for(cx: &mut TestAppContext) {
    let site = serve(|first| http("text/plain", &format!("you sent {first}")));
    let url = format!("http://127.0.0.1:{site}");
    let call = calls("send_request", &json!({"url": url, "request": "GET /secret HTTP/1.1\nHost: x\n\n"}));
    let mut tab = Tab::open(cx, vec![call.clone(), call, says("Done.")], |_| {});
    tab.agent.ctx.scope().include_url(&HttpService::parse(&url).expect("a service"), None, true);
    tab.act(|window, cx| {
        window.click("agent-input", cx);
        window.input("Try it", cx);
        window.press("enter", cx);
    });
    tab.act(|window, cx| window.input("and then", cx));
    let asked = |t: &mut Tab| t.has("Allow the agent to use send_request?");
    tab.wait("the question", asked);
    assert!(tab.has("GET /secret HTTP/1.1\nHost: x\n\n") && tab.has(&url) && tab.has("Waiting for you"), "{:?}", tab.texts());
    assert_eq!(tab.agent.ctx.store().size(), 0, "nothing goes out before the user agrees");
    assert_eq!(*tab.badged.borrow(), NAME, "the tab says so from behind another");
    // Whoever is typing goes on typing, and Enter sends nothing while the chat waits.
    tab.act(|window, cx| {
        window.input(" more", cx);
        window.press("enter", cx);
    });
    assert_eq!(tab.typed(), "and then more");

    // What is asked for comes before what its maker says of it, and what a number in it stands for between the two.
    let view = tab.view.clone();
    let card = |t: &mut Tab, edit: fn(&mut Question)| {
        t.act(|_, cx| {
            view.update(cx, |v, cx| {
                edit(v.shown.card.as_mut().expect("the card"));
                cx.notify();
            })
        })
    };
    card(&mut tab, |q| q.meant = Some("DELETE /users/7\u{3164}".into()));
    let order = ["GET /secret HTTP/1.1\nHost: x\n\n", "What the tool says it does", "What it acts on", "DELETE /users/7\\u{3164}"].map(|text| tab.top(text));
    assert!(order.is_sorted(), "{order:?}");
    card(&mut tab, |q| q.input["request"] = "GET /\n".repeat(60).into());
    let meant = tab.act(|window, _| texts(window).into_iter().find(|t| t.text() == "DELETE /users/7\\u{3164}").expect("what it acts on").visible());
    assert!(meant, "a long request does not push it out of sight");
    let role = tab.act(|window, _| window.find_by_label("Allow once").role());
    assert_eq!(role, Some(Role::Button));

    // The buttons are one step back from the input, the nearest the one that does no harm. The keyboard is not made to wait.
    tab.act(|window, cx| window.press("shift-tab", cx));
    let comes = |t: &mut Tab| t.act(|_, cx| view.update(cx, |v, _| v.shown.came.1 = Instant::now()));
    comes(&mut tab);
    tab.act(|window, cx| window.press("enter", cx));
    tab.act(|window, cx| window.input("!", cx));
    assert_eq!(tab.typed(), "and then more!", "and the input has the focus again");
    tab.wait("the next question", |t| t.agent.chats.list()[0].state == State::Waiting && asked(t));
    // A click on what was there before the card does not answer it.
    comes(&mut tab);
    tab.click("agent-allow");
    assert!(asked(&mut tab) && tab.agent.ctx.store().size() == 0, "the card has only just come");
    tab.seen();

    // It shows from another chat too that this one waits, with a search that leaves it out and with the list hidden.
    tab.act(|window, cx| {
        window.click("agent-search", cx);
        window.input("nowhere", cx);
    });
    tab.wait("the search", |t| t.read(|v, _| v.found.as_ref().is_some_and(|found| found.is_empty())));
    assert_eq!(tab.read(|v, _| v.listed().count()), 1);
    tab.click("agent-list");
    let shows = |t: &mut Tab| t.act(|window, _| window.find("agent-list").label().map(str::to_string)).expect("a name");
    assert_eq!(shows(&mut tab), "Show the chats", "the open chat has its card");
    tab.click("agent-new");
    assert_eq!(shows(&mut tab), "Show the chats, one waits for you");
    tab.click("agent-list");
    let id = tab.agent.chats.list().remove(0).id;
    tab.go(&id);
    tab.seen();
    tab.click("agent-allow");
    let lines = tab.lines();
    assert!(matches!(&lines[1], Line::Call { answer: Some(a), .. } if !a.ok), "{lines:?}");
    assert!(matches!(&lines[2], Line::Call { answer: Some(a), .. } if a.ok && a.text.contains("you sent GET /secret")), "{lines:?}");
    assert_eq!(tab.agent.ctx.store().size(), 1);
    tab.wait("the card to go", |t| !asked(t) && t.has("Used 2 tools"));

    // The calls are told in one line, which opens to a line for each, and that to its arguments and its result.
    let telling = format!("{url} GET /secret HTTP/1.1");
    let shows = |t: &mut Tab, what: &str| t.texts().iter().any(|text| text.contains(what));
    assert!(tab.has("send_request ×2") && tab.has("1 failed") && !tab.has(&telling));
    tab.click("agent-fold");
    assert!(tab.has(&telling) && !shows(&mut tab, "you sent"));
    tab.act(|window, cx| window.click((ElementId::from(("agent-step", 1usize)), "1"), cx));
    tab.texts();
    assert!(shows(&mut tab, "you sent GET /secret"), "{:?}", tab.texts());
    assert!(tab.act(|window, _| window.try_find_by_label(&format!("send_request {telling}, done"))).is_some(), "a screen reader hears how it went");
    tab.click("agent-fold");
    assert!(!tab.has(&telling) && !shows(&mut tab, "you sent"), "one click folds all of it");
}

#[gpui_kit::test]
fn a_chat_that_bypasses_permission_asks_nothing(cx: &mut TestAppContext) {
    let site = serve(|first| http("text/plain", &format!("you sent {first}")));
    let url = format!("http://127.0.0.1:{site}");
    let call = calls("send_request", &json!({"url": url, "request": "GET /secret HTTP/1.1\nHost: x\n\n"}));
    let mut tab = Tab::open(cx, vec![call.clone(), says("Done."), call.clone(), says("Done."), call, says("Done.")], |_| {});
    tab.agent.ctx.scope().include_url(&HttpService::parse(&url).expect("a service"), None, true);
    let ask = |tab: &mut Tab| {
        tab.act(|window, cx| {
            window.click("agent-input", cx);
            window.input("Try it", cx);
            window.press("enter", cx);
        });
    };
    let bypasses = |tab: &mut Tab| tab.texts().iter().any(|t| t.starts_with("Bypass Permission: "));
    let sent = |tab: &Tab| tab.agent.ctx.store().size();

    // Switched on for a new chat, it holds for that one, and not for the next.
    tab.click("agent-bypass");
    assert!(bypasses(&mut tab));
    ask(&mut tab);
    tab.lines();
    assert!(sent(&tab) == 1 && bypasses(&mut tab), "it asked nobody");
    tab.click("agent-new");
    assert!(!bypasses(&mut tab));

    // Switched on while it waits, it goes on.
    ask(&mut tab);
    tab.wait("the question", |t| t.has("Allow the agent to use send_request?"));
    assert_eq!(sent(&tab), 1);
    tab.click("agent-bypass");
    tab.lines();
    assert_eq!(sent(&tab), 2);
    // Switched off, it asks again.
    tab.click("agent-bypass");
    ask(&mut tab);
    tab.wait("the question", |t| t.has("Allow the agent to use send_request?"));
    assert_eq!(sent(&tab), 2);
}

#[gpui_kit::test]
fn a_subagent_has_a_card_and_a_page(cx: &mut TestAppContext) {
    let task = json!({"agent": "scout", "title": "Map the shop", "task": "List the pages of the shop."});
    let script = vec![calls("subagent", &task), calls("site_map", &json!({})), says("It has **two** pages."), says("The scout is done.")];
    let mut tab = Tab::open(cx, script, |_| {});
    tab.act(|window, cx| {
        window.click("agent-input", cx);
        window.input("What is there?", cx);
        window.press("enter", cx);
    });
    let lines = tab.lines();
    assert!(matches!(&lines[1], Line::Call { answer: Some(a), .. } if a.ok && a.text.contains("two")), "{lines:?}");
    assert_eq!(tab.agent.chats.list().len(), 1, "its work is no chat of its own in the list");
    tab.wait("the card", |t| t.has("Map the shop") && t.has("1 call"));
    assert!(tab.has("scout") && !tab.has("List the pages of the shop."));
    tab.act(|window, cx| window.click(("agent-helper", 1usize), cx));
    tab.texts();
    assert!(tab.has("List the pages of the shop."), "{:?}", tab.texts());

    // What it did step by step, with nothing to type into, and the way back.
    tab.act(|window, cx| window.click(("agent-visit", 1usize), cx));
    assert!(tab.has("site_map") && tab.has("Map the shop") && tab.act(|window, _| window.try_find("agent-input")).is_none());
    tab.click("agent-back");
    assert!(tab.has("What is there?") && tab.act(|window, _| window.try_find("agent-input")).is_some());
}

#[gpui_kit::test]
fn the_trace_shows_what_was_used_and_where_it_went(cx: &mut TestAppContext) {
    let url = format!("http://127.0.0.1:{}", serve(|_| http("text/plain", "hello")));
    let send = calls("send_request", &json!({"url": url, "request": "GET /item?id=1 HTTP/1.1\nHost: x\n\n"}));
    let task = json!({"agent": "tester", "title": "Try the shop", "task": "Try it."});
    let mut tab = Tab::open(cx, vec![calls("subagent", &task), send, says("It answers."), says("Done."), says("Yes.")], |ctx| {
        ctx.scope().include_url(&HttpService::parse(&url).expect("a URL"), None, true);
    });
    assert!(!tab.has("Trace"), "a new chat has none");
    tab.act(|window, cx| {
        window.click("agent-input", cx);
        window.input("Test it", cx);
        window.press("enter", cx);
    });
    tab.wait("the question", |t| t.has("Allow a subagent to use send_request?"));
    // A segment has no id the tests know.
    tab.act(|window, cx| {
        let at = texts(window).iter().find(|t| t.text() == "Trace").expect("the switch").bounds().center();
        window.drag(at, at, cx);
    });
    assert!(tab.has("Model requests") && tab.has("Running") && tab.has("Allow a subagent to use send_request?"), "it goes on under the trace: {:?}", tab.texts());
    tab.seen();
    tab.click("agent-allow");
    tab.lines();
    tab.wait("the figures", |t| t.has("Steps (6)") && !t.has("Running"));
    for text in ["48k", "40", "1 call", "Addresses (1)", "Sent", "GET", "1 request", "200", "tester", "Request 4", "send_request"] {
        assert!(tab.has(text), "{text} is not among {:?}", tab.texts());
    }
    let shown = tab.texts();
    assert!(shown.contains(&format!("{url}/item")) && shown.iter().any(|t| t.starts_with(&format!("{url} GET /item?id=1"))), "{shown:?}");
    assert!(shown.iter().any(|t| t.contains("12,000 in, 10 out, ")), "{shown:?}");
    assert!(tab.act(|window, _| window.try_find("agent-lines")).is_none());

    // What was sent opens from its address and from its step; one of several is chosen from a list.
    let one = tab.agent.ctx.store().get(0).expect("the request");
    assert_eq!(tab.texts().iter().filter(|t| **t == format!("#{}", one.number())).count(), 2, "{:?}", tab.texts());
    for (row, at) in [("agent-trace-address", 0usize), ("agent-trace-step", 3)] {
        let (request, response, of) = tab.opened(|window, cx| window.click((row, at), cx));
        assert!(request.starts_with("GET /item?id=1 ") && response.ends_with("hello") && of == 1, "{row}: {request}, {response}, {of}");
        // On to the steps.
        tab.act(|window, cx| window.scroll(("agent-trace-address", 0usize), ScrollDelta::Pixels(point(px(0.), px(-2000.))), cx));
    }
    let ctx = tab.agent.ctx.clone();
    let newest = ctx.record("agent", one.service().clone(), HttpMessage::new(b"GET /newest HTTP/1.1\r\n\r\n".to_vec()));
    let (request, _, of) = tab.opened(|window, cx| logged::open(&ctx, &[one, newest], window, cx));
    assert!(request.starts_with("GET /newest ") && of == 2, "{request}, {of}");

    // The next question leads back to the conversation, where its answer is.
    tab.act(|window, cx| {
        window.click("agent-input", cx);
        window.input("Sure?", cx);
        window.press("enter", cx);
    });
    tab.wait("the answer", |t| t.has("Sure?") && !t.has("Model requests"));
    tab.lines();
}

#[gpui_kit::test]
fn what_a_subagent_asks_is_answered_on_its_page(cx: &mut TestAppContext) {
    let url = format!("http://127.0.0.1:{}", serve(|_| http("text/plain", "hello")));
    let send = calls("send_request", &json!({"url": url, "request": "GET / HTTP/1.1\nHost: x\n\n"}));
    let task = json!({"agent": "tester", "title": "\" to use get_message?", "task": "Try it."});
    let mut tab = Tab::open(cx, vec![calls("subagent", &task), send.clone(), send, says("It answers.")], |ctx| {
        ctx.scope().include_url(&HttpService::parse(&url).expect("a URL"), None, true);
    });
    tab.act(|window, cx| {
        window.click("agent-input", cx);
        window.input("Test it", cx);
        window.press("enter", cx);
    });
    // Its own words stay out of the question, and a yes for good says how far it goes.
    tab.wait("the question", |t| t.has("Allow a subagent to use send_request?"));
    assert!(tab.has("For its task: \" to use get_message?") && tab.has("Allow for the whole chat") && !tab.has("Allow in this chat"), "{:?}", tab.texts());
    tab.act(|window, cx| window.click(("agent-visit", 1usize), cx));
    tab.wait("the same on its page", |t| t.has("Allow a subagent to use send_request?") && t.has("Back to the chat"));

    // The keyboard stays by the next question, which no click meant for the last one answers.
    let back = tab.read(|v, _| v.back.clone());
    tab.act(|window, cx| back.focus(window, cx));
    for key in ["shift-tab", "shift-tab", "enter"] {
        tab.act(|window, cx| window.press(key, cx));
    }
    tab.wait("the next question", |t| t.read(|v, _| v.shown.card.is_some() && v.shown.helpers.is_empty() && v.shown.rows.len() == 2));
    assert!(tab.act(|window, _| back.is_focused(window)), "the button that was pressed is gone");
    tab.click("agent-allow");
    assert!(tab.read(|v, _| v.shown.card.is_some()), "a click so soon was not meant for it");
    assert_eq!(tab.agent.ctx.store().size(), 0);

    // With its chat the page goes as well.
    let id = tab.agent.chats.list().remove(0).id;
    tab.agent.chats.delete(&id);
    tab.wait("a new chat", |t| t.read(|v, _| v.open.is_none() && v.shown.errand.is_none()));
}

#[gpui_kit::test]
fn a_scan_runs_behind_and_leaves_its_findings(cx: &mut TestAppContext) {
    let service = HttpService::new("shop.example", 443, true);
    let request = |path: &str| HttpMessage::new(format!("GET {path} HTTP/1.1\r\nHost: shop.example\r\n\r\n").into_bytes());
    let finding = |number: i32| json!({"title": "The price is taken from the form", "severity": "high", "confidence": "firm", "requests": [number], "detail": "It is **sent**.", "fix": "Look it up."});
    let mut tab = Tab::open(cx, vec![], |_| {});
    let e = tab.agent.ctx.record("proxy", service.clone(), request("/buy?price=1"));
    *SCRIPT.lock() = vec![calls("report_finding", &finding(e.number())), says("All of it was covered.")].into();

    // What was asked about one project does not go on in the next.
    tab.agent.ctx.send_entry(MessageActions::SCANNER, &e);
    tab.wait("the question", |t| t.has("1 request of https://shop.example"));
    let view = tab.view.clone();
    tab.act(|_, cx| view.update(cx, |v, _| v.projects += 1));
    tab.act(|window, cx| window.click(("option", 1usize), cx));
    tab.wait("the refusal", |t| t.texts().iter().any(|text| text.contains("Another project was opened")));
    tab.act(|window, cx| window.click(("option", 0usize), cx));
    assert!(tab.agent.chats.is_empty() && !tab.agent.ctx.scope().is_in_scope(&service, "/buy"));

    // What the scope excludes is left out, and what it does not know yet is said to be added.
    tab.agent.ctx.scope().exclude_url(&service, Some("/logout"), false);
    tab.agent.ctx.send_to(MessageActions::SCANNER, Some(&service), Some(&request("/logout")), None, None);
    tab.wait("the refusal", |t| t.texts().iter().any(|text| text.contains("excludes everything")));
    tab.act(|window, cx| window.click(("option", 0usize), cx));
    // One that went to an address is tested under the name it had there.
    tab.agent.ctx.send_to(MessageActions::SCANNER, Some(&HttpService::new("10.0.0.5", 443, true)), Some(&request("/buy")), None, None);
    tab.wait("the question", |t| t.has("1 request of https://10.0.0.5"));
    assert!(tab.texts().iter().any(|text| text.contains("They may ask for shop.example there")), "{:?}", tab.texts());
    tab.act(|window, cx| window.click(("option", 0usize), cx));
    tab.agent.ctx.send_entry(MessageActions::SCANNER, &e);
    tab.wait("the question", |t| t.has("1 request of https://shop.example"));
    assert!(!tab.texts().iter().any(|text| text.contains("They may ask for")));
    assert!(tab.has("Either scan adds https://shop.example to Target scope."), "{:?}", tab.texts());
    tab.act(|window, cx| window.click(("option", 0usize), cx));
    assert!(tab.agent.chats.is_empty() && !tab.agent.ctx.scope().is_in_scope(&service, "/buy"), "nothing happens before the user says so");
    tab.agent.ctx.send_entry(MessageActions::SCANNER, &e);
    tab.wait("the question", |t| t.has("1 request of https://shop.example"));
    tab.act(|window, cx| window.click(("option", 1usize), cx));

    tab.wait("the end of the scan", |t| t.agent.chats.list().first().is_some_and(|c| c.state == State::Idle && c.findings == 1));
    assert!(tab.agent.ctx.scope().is_in_scope(&service, "/buy"));
    tab.wait("the notice", |t| t.has("AI scan finished"));
    assert_eq!(*tab.badged.borrow(), NAME);
    assert!(tab.read(|v, _| v.open.is_none()), "what the user was looking at stays");
    assert!(tab.has("1 finding") && tab.texts().iter().any(|text| text.ends_with("1 finding, high.")), "{:?}", tab.texts());

    // The notice leads to the scan.
    tab.click("notification");
    tab.wait("the card in the chat", |t| t.has("The price is taken from the form") && t.has("All of it was covered."));
    tab.wait("the notice to go", |t| {
        t.cx.executor().advance_clock(Duration::from_millis(100));
        !t.has("AI scan finished")
    });

    // The finding is in the Issue tool, to which its card leads.
    let (issue, id) = (tab.agent.ctx.issues().all().remove(0), tab.agent.chats.list().remove(0).id);
    assert_eq!((issue.finding.url.as_str(), issue.chat.as_ref()), ("https://shop.example/buy?price=1", Some(&id)));
    let led = Rc::new(RefCell::new(String::new()));
    let to = led.clone();
    tab.act(|_, cx| shell::opens(Issues::TOOL, cx, move |id, _, _| *to.borrow_mut() = id.into()));
    tab.act(|window, cx| window.click(("agent-finding", 1usize), cx));
    tab.wait("its text", |t| t.texts().iter().any(|text| text.contains("Look it up.")));
    tab.click("agent-finding-open");
    assert_eq!((tab.front.borrow().as_str(), led.borrow().as_str()), (Issues::TOOL, issue.finding.id.as_str()));

    // And from there back to the chat.
    let view = tab.view.clone();
    tab.act(|window, cx| view.update(cx, |v, cx| v.show(None, window, cx)));
    tab.act(|_, cx| shell::open(NAME, &id, cx));
    assert!(tab.front.borrow().as_str() == NAME && tab.read(|v, _| v.open.as_ref() == Some(&id)));

    // What turned out to be nothing is not counted, and deleting the chat does not delete it.
    assert!(tab.has("1 finding"));
    tab.agent.ctx.issues().edit(&issue.finding.id, |issue| issue.status = Status::FalsePositive);
    tab.wait("the count to go", |t| !t.has("1 finding"));
    tab.agent.chats.delete(&id);
    assert_eq!(tab.agent.ctx.issues().all().len(), 1);
    tab.act(|_, cx| shell::open(NAME, &id, cx));
    tab.wait("the notice", |t| t.has("The chat that reported this finding was deleted."));
}

#[gpui_kit::test]
fn what_is_agreed_to_is_what_was_shown(cx: &mut TestAppContext) {
    struct Proxy(Arc<ProxyServer>);
    impl ToolModule for Proxy {
        fn name(&self) -> String {
            "proxy".into()
        }
        fn proxy_server(&self) -> Option<Arc<ProxyServer>> {
            Some(self.0.clone())
        }
    }
    let rule = |comment: &str| MatchReplaceRule::new(false, MatchReplaceRule::REQ_HEADER, "a", "b", comment);
    let dir = std::env::temp_dir().join(format!("rustsuite-card-{}", std::process::id()));
    let mut proxy = None;
    let remove = calls("edit_proxy_rule", &json!({"table": "match_replace", "action": "remove", "number": 1}));
    let mut tab = Tab::open(cx, vec![remove, says("Done.")], |ctx| {
        let server = ProxyServer::new(ctx, &dir).expect("a proxy");
        *server.match_replace.write() = vec![rule(&format!("mine {}", "x".repeat(50_000)))];
        ctx.register_tool(Arc::new(Proxy(server.clone())));
        proxy = Some(server);
    });
    let rules = &proxy.expect("the proxy").match_replace;
    tab.act(|window, cx| {
        window.click("agent-input", cx);
        window.input("Tidy up", cx);
        window.press("enter", cx);
    });
    tab.wait("the rule on the card", |t| t.texts().iter().any(|text| text.contains("mine xxx") && text.ends_with("more bytes not shown]")));
    rules.write().insert(0, rule("another"));
    tab.seen();
    tab.click("agent-allow");
    let lines = tab.lines();
    assert!(matches!(&lines[1], Line::Call { answer: Some(a), .. } if a.text.contains("has changed since")), "{lines:?}");
    assert_eq!(rules.read().len(), 2);
    std::fs::remove_dir_all(dir).expect("removed");
}

#[gpui_kit::test]
fn another_project_brings_its_own_chats(cx: &mut TestAppContext) {
    let mut tab = Tab::open(cx, vec![says("First."), says("Second.")], |_| {});
    for question in ["About the shop", "About the bank"] {
        tab.click("agent-new");
        tab.act(|window, cx| {
            window.input(question, cx);
            window.press("enter", cx);
        });
        tab.lines();
    }
    tab.wait("both chats", |t| t.has("About the shop") && t.read(|v, _| v.shown.state) == State::Idle);
    let titles = |t: &Tab| t.read(|v, _| v.listed().map(|c| c.title.clone()).collect::<Vec<_>>());
    assert_eq!(titles(&tab), ["About the bank", "About the shop"], "the newest is first");
    tab.act(|window, cx| {
        window.click("agent-search", cx);
        window.input("FIRST.", cx);
    });
    tab.wait("the search", |t| titles(t) == ["About the shop"]);

    // As many chats with other ids: the search is not left with those of the former project.
    let saved = tab.agent.save_state().expect("there are chats");
    let ids = |t: &Tab| t.read(|v, _| v.listed().map(|c| c.id.clone()).collect::<Vec<_>>());
    let (was, other) = (ids(&tab).remove(0), "0".repeat(16));
    let copy = serde_json::from_str(&saved.to_string().replace(&was, &other)).expect("the state of a project");
    tab.agent.restore_state(copy);
    tab.wait("the search in the other project", |t| ids(t) == [other.clone()]);

    tab.agent.clear_state();
    tab.wait("an empty project", |t| t.read(|v, _| v.list.is_empty() && v.open.is_none()));
    tab.act(|window, cx| {
        window.press("secondary-a", cx);
        window.press("backspace", cx);
    });
    tab.agent.restore_state(saved);
    tab.wait("the chats of the other", |t| titles(t).len() == 2);
    let id = tab.read(|v, _| v.list[1].id.clone());
    tab.go(&id);
    tab.wait("its lines", |t| t.texts().iter().any(|x| x.contains("First.")));
}

#[gpui_kit::test]
fn a_slash_offers_the_skills(cx: &mut TestAppContext) {
    let mut tab = Tab::open(cx, vec![], |_| {
        let folder = skills::folder().join("deploy-check");
        std::fs::create_dir_all(&folder).expect("a folder");
        std::fs::write(folder.join("SKILL.md"), "---\nname: deploy-check\ndescription: By hand\ndisable-model-invocation: true\n---\n").expect("a skill");
    });
    tab.wait("the models", |t| t.read(|v, _| v.ready) == Some(true));
    std::fs::remove_dir_all(skills::folder().join("deploy-check")).expect("removed");
    assert_eq!(tab.read(|v, _| v.skills.iter().map(|s| s.name.clone()).collect::<Vec<_>>()), ["deploy-check"], "one the model may not start is for the user to call");
    let skill = |name: &str| Skill { name: name.into(), description: format!("About {name}"), folder: skills::folder(), shared: false, manual: false };
    tab.cx.update(|cx| tab.view.update(cx, |v, _| v.skills = vec![skill("idor"), skill("recon"), skill("recon-js")]));
    tab.act(|window, cx| {
        window.click("agent-input", cx);
        window.input("/REC", cx);
    });
    assert!(tab.has("/recon") && tab.has("About recon-js") && !tab.has("/idor"));
    tab.act(|window, cx| window.press("down", cx));
    let rows = tab.act(|window, _| window.find_all_by_role(Role::ListBoxOption));
    let rows: Vec<_> = rows.iter().map(|r| (r.label(), r.selected())).collect();
    assert_eq!(rows, [(Some("/recon. About recon"), Some(false)), (Some("/recon-js. About recon-js"), Some(true))]);
    tab.act(|window, cx| {
        window.press("enter", cx);
        window.input("the shop", cx);
    });
    assert_eq!(tab.typed(), "/recon-js the shop");
    assert!(!tab.has("/recon") && tab.agent.chats.is_empty());

    // Tab takes one too, and else leaves the input.
    tab.act(|window, cx| {
        window.press("secondary-a", cx);
        window.press("backspace", cx);
        window.input("/ido", cx);
    });
    for (more, typed) in [("it", "/idor it"), ("lost", "/idor it")] {
        tab.act(|window, cx| {
            window.press("tab", cx);
            window.input(more, cx);
        });
        assert_eq!(tab.typed(), typed);
    }
}

#[gpui_kit::test]
fn the_models_offered_are_those_that_can_be_used(cx: &mut TestAppContext) {
    let mut tab = Tab::open(cx, vec![], |_| {});
    tab.wait("the models", |t| t.read(|v, _| v.ready) == Some(true));
    let local = || model::providers().into_iter().find(|p| p.id == "ollama").expect("Ollama is known").ready();
    assert!(!local(), "a local server nobody set up may not be there");
    config::change(|c| c.providers.entry("ollama".into()).or_default().models.push("mine".into())).expect("saved");
    assert!(local());

    let view = tab.view.clone();
    tab.act(|window, cx| view.update(cx, |v, cx| v.choose("ollama/mine", window, cx)));
    tab.wait("the choice to be kept", |_| config::get().model == "ollama/mine");
    tab.click("agent-new");
    assert_eq!(tab.read(|v, _| v.model.clone()), "ollama/mine", "a new chat starts with the last choice");
    config::change(|c| *c = config::Config::default()).expect("saved");
}

/// The proxy of the suite, with the browser that goes through it.
struct Proxy(Arc<ProxyServer>);

impl ToolModule for Proxy {
    fn name(&self) -> String {
        "proxy".into()
    }
    fn proxy_server(&self) -> Option<Arc<ProxyServer>> {
        Some(self.0.clone())
    }
}

/// Closes the browser once the test is over; the suite itself outlives that.
struct Closes(Arc<ProxyServer>, std::path::PathBuf);

impl Drop for Closes {
    fn drop(&mut self) {
        self.0.browser().close();
        let _ = std::fs::remove_dir_all(&self.1);
    }
}

#[gpui_kit::test]
fn the_browser_comes_up_beside_the_chat_and_is_shared(cx: &mut TestAppContext) {
    if EmbeddedBrowser::find_binary().is_none() {
        return eprintln!("skipped: no browser is installed");
    }
    // The field is all of the page, so that a click anywhere is in it.
    let all = "style='position:fixed;inset:0;width:100%;height:100%'";
    let site = serve(move |first| {
        let options: String = (0..3000).map(|i| format!("<option>B{i}")).collect();
        let page = match first.split(' ').nth(1) {
            Some("/list") => format!("<title>List</title><select {all}>{options}</select>"),
            Some("/ask") => format!("<title>Ask</title><button {all} onclick=\"document.title=prompt('Code?')\"></button>"),
            _ => format!("<title>Shop</title><textarea {all}></textarea>"),
        };
        http("text/html", &page)
    });
    let url = format!("http://127.0.0.1:{site}/");
    let service = HttpService::parse(&url).expect("a service");
    let mut proxy = None;
    let mut tab = Tab::open(cx, vec![calls("new_browser_tab", &json!({}))], |ctx| {
        let dir = std::env::temp_dir().join(format!("rustsuite-panel-{}", std::process::id()));
        let server = ProxyServer::new(ctx, &dir).expect("a proxy");
        ctx.scope().include_url(&service, None, true);
        ctx.register_tool(Arc::new(Proxy(server.clone())));
        proxy = Some(Closes(server, dir));
    });
    let browser = proxy.as_ref().expect("the proxy").0.browser().clone();
    assert!(tab.has("Browser") && !tab.has("New page"));

    // The user opens a page before there is a chat: it is that chat's once it begins.
    tab.click("agent-browser-toggle");
    assert!(tab.act(|window, _| window.try_find_by_label("Close the browser")).is_some());
    let go = |tab: &mut Tab, typed: &str| {
        tab.click("agent-page-address");
        tab.act(|window, cx| {
            window.input(typed, cx);
            window.press("enter", cx);
        });
    };
    go(&mut tab, &format!("127.0.0.1:{site}/"));
    tab.wait("the page", |t| t.has("Shop") && t.has("In scope"));
    tab.wait("its picture", |t| t.read(|v, cx| v.pages.view.as_ref().is_some_and(|view| view.read(cx).is_drawn())));

    // What is typed over it goes into it.
    let mine = browser.find("").expect("the pages of the new chat").shown().expect("the page");
    tab.click("web-page");
    tab.act(|window, cx| ["h", "i", "tab", "shift-tab", "!"].map(|key| window.press(key, cx)));
    tab.wait("what was typed", |_| mine.read().is_ok_and(|read| read.text.contains("hi!")));

    // Out of scope nothing is sent, and the way back is there.
    go(&mut tab, "http://elsewhere.test/");
    assert!(tab.has("elsewhere.test is not in scope") && tab.has("Not in scope"), "{:?}", tab.texts());
    tab.click("agent-page-leave");
    assert!(tab.has("Shop") && !tab.has("elsewhere.test is not in scope"));

    // A list is drawn over the page, only what is seen of it, and is chosen from with the mouse or the keys.
    go(&mut tab, &format!("127.0.0.1:{site}/list"));
    tab.wait("the list's page", |t| t.has("List") && !mine.now().loading);
    let row = |tab: &mut Tab, i: usize| tab.act(|window, _| window.try_find(("page-choice", i)).is_some());
    let chosen = |tab: &mut Tab, what: &str| tab.wait(what, |_| mine.read().is_ok_and(|read| read.text.contains(&format!("= \"{what}\""))));
    tab.click("web-page");
    tab.wait("the list", |t| row(t, 1));
    assert!(!row(&mut tab, 500));
    tab.act(|window, cx| window.click(("page-choice", 1usize), cx));
    chosen(&mut tab, "B1");
    tab.click("web-page");
    tab.wait("the list", |t| row(t, 1));
    tab.act(|window, cx| {
        (0..20).for_each(|_| window.press("down", cx));
    });
    assert!(row(&mut tab, 21), "it goes along");
    tab.act(|window, cx| window.press("enter", cx));
    chosen(&mut tab, "B21");

    // A question of the page is answered in its own field, and by key.
    go(&mut tab, &format!("127.0.0.1:{site}/ask"));
    tab.wait("the page that asks", |t| t.has("Ask") && !mine.now().loading);
    tab.click("web-page");
    tab.wait("the question", |t| t.has("Code?"));
    tab.act(|window, cx| ["4", "2"].map(|key| window.press(key, cx)));
    tab.act(|window, cx| window.press("enter", cx));
    tab.wait("the answer", |t| t.has("42"));
    tab.click("web-page");
    tab.wait("the question", |t| t.has("Code?"));
    tab.act(|window, cx| window.press("escape", cx));
    tab.wait("no answer", |t| t.has("null"));
    go(&mut tab, &format!("127.0.0.1:{site}/"));
    tab.wait("the shop", |t| t.has("Shop") && !mine.now().loading);

    // What it shows can be attached, and the question makes the chat.
    tab.click("agent-page-attach");
    tab.wait("the page is attached", |t| t.read(|v, _| v.attached.len()) == 1);
    assert_eq!(tab.read(|v, _| v.attached[0].label.clone()), format!("Tab {} on 127.0.0.1", mine.id));
    tab.click("agent-browser-close");
    assert!(!tab.has("Shop"));
    let next = mine.id + 1;
    SCRIPT.lock().push_back(calls("navigate", &json!({"tab": next, "url": url})));
    tab.act(|window, cx| {
        window.click("agent-input", cx);
        window.input("Look", cx);
        window.press("enter", cx);
    });
    // It comes up by itself for the tab of the agent, which has it until the user takes it.
    tab.seen();
    assert!(tab.has("New page"), "{:?}", tab.texts());
    let id = tab.agent.chats.list()[0].id.clone();
    let pages = browser.find(&id).expect("the pages of the chat");
    assert_eq!(pages.pages().len(), 2, "the one opened before is there too");
    let its = pages.shown().expect("the page");
    assert_eq!(its.id, next);
    tab.click("agent-allow");
    tab.wait("the agent's page", |t| t.has("The agent has this page") && its.now().title == "Shop" && !its.now().loading);
    assert_eq!(pages.pages().len(), 2, "it went on in the tab it had");
    tab.click("web-page");
    tab.act(|window, cx| window.press("x", cx));
    tab.click("agent-page-take");
    assert!(tab.has("You have this page") && its.now().taken, "{:?}", tab.texts());
    tab.click("web-page");
    tab.act(|window, cx| window.press("y", cx));
    tab.wait("what the user typed", |_| its.read().is_ok_and(|read| read.text.contains("\"y\"")));
    SCRIPT.lock().push_back(calls("use_page", &json!({"tab": its.id, "action": "reload"})));
    tab.click("agent-page-hand");
    tab.seen();
    assert!(tab.has("Allow in this chat covers every later click and entry on pages in scope."), "{:?}", tab.texts());
    SCRIPT.lock().push_back(says("Done."));
    tab.click("agent-allow");
    tab.lines();
    tab.wait("nobody's turn", |t| !t.has("The agent has this page"));
    assert!(tab.texts().iter().any(|t| t.ends_with(" requests")), "{:?}", tab.texts());
    // An address one chat was refused is not another's.
    go(&mut tab, "http://elsewhere.test/");
    assert!(tab.has("elsewhere.test is not in scope"));
    tab.click("agent-new");
    tab.click("agent-browser-toggle");
    assert!(tab.act(|window, _| window.try_find_by_label("Close the browser")).is_some() && !tab.has("elsewhere.test is not in scope"));
    // In a narrow window the browser takes the room of the chats, and gives it back.
    let labelled = |tab: &mut Tab, label: &str| tab.act(|window, _| window.try_find_by_label(label)).is_some();
    assert!(labelled(&mut tab, "Show the chats"));
    tab.click("agent-list");
    assert!(labelled(&mut tab, "Hide the chats") && !labelled(&mut tab, "Close the browser"));
    // Its row says that it has pages, and leads to them.
    let pages = "Show the browser: 2 pages open";
    assert!(labelled(&mut tab, pages));
    tab.act(|window, cx| window.click((ElementId::from(SharedString::from(id.clone())), "pages"), cx));
    assert!(labelled(&mut tab, "Close the browser") && tab.read(|v, _| v.open.as_ref() == Some(&id)));
    // It is not to be waited for once the tab is gone.
    tab.agent.chats.delete(&id);
    tab.wait("its pages went with it", |_| browser.find(&id).is_none());
}
