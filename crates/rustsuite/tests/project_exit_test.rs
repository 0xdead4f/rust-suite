//! Closing and restarting: when the question is asked, and what each answer does.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use gpui_kit::test::TestWindowExt;
// Not `gpui_kit::*`: its `test` would shadow the built-in `#[test]`.
use gpui_kit::{AnyWindowHandle, AppContext, Context, IntoElement, Render, SharedString, Styled, TestAppContext, Window, div, px, size};
use rustsuite::project::suite_frame::NO_CONFIRM_CLOSE;
use rustsuite::project::{self, exit_prompt, restart};
use rustsuite_core::core::{HttpMessage, HttpService, LogEntry, Settings, SuiteContext, ToolModule};
use rustsuite_core::ui::{ExitPrompt, ExitQuestion, Restart};
use rustsuite_ui::testing;

struct Blank;

impl Render for Blank {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full()
    }
}

/// Its shutdowns are the sign the application went.
struct Counting(Arc<AtomicUsize>);

impl ToolModule for Counting {
    fn name(&self) -> String {
        "counting".to_string()
    }

    fn shutdown(&self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

/// Such as the agent with its chats.
struct Working;

impl ToolModule for Working {
    fn name(&self) -> String {
        "agent".to_string()
    }

    fn has_contents(&self) -> bool {
        true
    }
}

struct Main {
    window: AnyWindowHandle,
    ctx: Arc<SuiteContext>,
    shut: Arc<AtomicUsize>,
    status: Rc<RefCell<Vec<String>>>,
}

fn main_window(cx: &mut TestAppContext, entries: usize) -> Main {
    let _ = Settings::in_memory();
    // The suite's UI layer comes up with the first test window; the project's after it.
    testing::open(cx, size(px(200.), px(100.)), |_, cx| cx.new(|_| Blank));
    cx.update(project::init);
    let (window, _) = testing::open(cx, size(px(900.), px(600.)), |_, cx| cx.new(|_| Blank));
    let status: Rc<RefCell<Vec<String>>> = Rc::default();
    let seen = status.clone();
    cx.update(|cx| project::set_status_sink(move |s: SharedString, _| seen.borrow_mut().push(s.to_string()), cx));
    let ctx = SuiteContext::new();
    // Each session says it explicitly: the in-memory settings are one store per process.
    ctx.settings().set_bool(NO_CONFIRM_CLOSE, false);
    for i in 0..entries {
        let req = format!("GET /item/{i} HTTP/1.1\r\nHost: shop.example.com\r\n\r\n");
        let e = LogEntry::new("proxy", HttpService::new("shop.example.com", 443, true), Some(HttpMessage::new(req.into_bytes())));
        ctx.store().add(&Arc::new(e));
    }
    let shut = Arc::new(AtomicUsize::new(0));
    ctx.register_tool(Arc::new(Counting(shut.clone())));
    Main { window, ctx, shut, status }
}

fn confirm_exit(cx: &mut TestAppContext, m: &Main) {
    let ctx = m.ctx.clone();
    cx.update_window(m.window, |_, window, cx| project::confirm_exit(&ctx, window, cx)).expect("the main window is open");
    cx.run_until_parked();
}

fn asking(cx: &mut TestAppContext, window: AnyWindowHandle) -> bool {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let shown = window.try_find("exit-prompt").is_some_and(|p| p.visible());
        assert_eq!(shown, exit_prompt::is_asking(window, cx), "the layer shows what stands");
        shown
    })
    .expect("the main window is open")
}

fn texts(cx: &mut TestAppContext, window: AnyWindowHandle) -> Vec<String> {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        gpui_kit::base::test_support::texts(window).iter().map(|t| t.text().to_string()).collect()
    })
    .expect("the main window is open")
}

fn click(cx: &mut TestAppContext, window: AnyWindowHandle, id: &'static str) {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
    })
    .expect("click");
    cx.run_until_parked();
}

fn press(cx: &mut TestAppContext, window: AnyWindowHandle, key: &str) {
    cx.update_window(window, |_, window, cx| window.press(key, cx)).expect("press");
    cx.run_until_parked();
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rustsuite-project-exit-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("make a scratch folder");
    dir
}

#[gpui_kit::test]
fn an_empty_temporary_project_exits_at_once(cx: &mut TestAppContext) {
    let m = main_window(cx, 0);
    confirm_exit(cx, &m);
    assert!(!asking(cx, m.window), "nothing would be lost: no question");
    assert_eq!(m.shut.load(Ordering::SeqCst), 1, "every tool was shut down");
}

#[gpui_kit::test]
fn what_a_tool_holds_is_asked_about_though_the_history_is_empty(cx: &mut TestAppContext) {
    let m = main_window(cx, 0);
    m.ctx.register_tool(Arc::new(Working));
    confirm_exit(cx, &m);
    assert!(asking(cx, m.window));
    assert!(Restart::question(&m.ctx, "the new theme").risk.ends_with("its contents will be lost."));
}

#[gpui_kit::test]
fn a_temporary_project_with_contents_asks_first(cx: &mut TestAppContext) {
    let m = main_window(cx, 2);
    confirm_exit(cx, &m);
    assert!(asking(cx, m.window), "the question stands");
    let t = texts(cx, m.window);
    for text in ["Exit RustSuite?", "This project is not saved to a file, so its contents will be lost.", "Cancel", "Exit"] {
        assert!(t.iter().any(|x| x == text), "{text:?} is missing from {t:?}");
    }
    let focused = cx.update_window(m.window, |_, window, _| window.find("exit-prompt-cancel").focused()).expect("open");
    assert_eq!(focused, Some(true), "Cancel has the focus");
    assert_eq!(m.shut.load(Ordering::SeqCst), 0, "still open while it asks");

    click(cx, m.window, "exit-prompt-cancel");
    assert!(!asking(cx, m.window), "Cancel takes the question away");
    assert_eq!(m.shut.load(Ordering::SeqCst), 0, "and keeps the application open");

    for key in ["escape", "enter"] {
        confirm_exit(cx, &m);
        press(cx, m.window, key);
        assert!(!asking(cx, m.window), "{key} is Cancel");
        assert_eq!(m.shut.load(Ordering::SeqCst), 0);
    }

    confirm_exit(cx, &m);
    press(cx, m.window, "tab");
    press(cx, m.window, "enter");
    assert!(!asking(cx, m.window));
    assert_eq!(m.shut.load(Ordering::SeqCst), 1, "Exit closes the application");
}

#[gpui_kit::test]
fn the_setting_never_to_ask_exits_at_once(cx: &mut TestAppContext) {
    let m = main_window(cx, 2);
    m.ctx.settings().set_bool(NO_CONFIRM_CLOSE, true);
    confirm_exit(cx, &m);
    assert!(!asking(cx, m.window));
    assert_eq!(m.shut.load(Ordering::SeqCst), 1);
}

#[gpui_kit::test]
fn a_second_question_while_one_stands_is_ignored(cx: &mut TestAppContext) {
    let m = main_window(cx, 0);
    let answers: Rc<RefCell<Vec<&str>>> = Rc::default();
    let question = |heading: &str| ExitQuestion { heading: heading.to_string(), ..ExitPrompt::exit_question("This project is not saved to a file, so its contents will be lost.") };
    for heading in ["First?", "Second?"] {
        let (yes, no) = (answers.clone(), answers.clone());
        let tag: &'static str = if heading == "First?" { "first" } else { "second" };
        cx.update_window(m.window, |_, window, cx| {
            exit_prompt::ask(window, cx, question(heading), move |_, _| yes.borrow_mut().push(tag), move |_, _| no.borrow_mut().push("refused"))
        })
        .expect("ask");
        cx.run_until_parked();
    }
    let t = texts(cx, m.window);
    assert!(t.iter().any(|x| x == "First?") && !t.iter().any(|x| x == "Second?"), "{t:?}");
    click(cx, m.window, "exit-prompt-yes");
    assert_eq!(*answers.borrow(), ["first"], "only the first question was answered");
    assert!(!asking(cx, m.window));
}

#[gpui_kit::test]
fn a_bound_project_is_saved_on_the_way_out(cx: &mut TestAppContext) {
    let m = main_window(cx, 3);
    let file = scratch("bound").join("shop.rsuite");
    m.ctx.set_project_file(Some(file.clone()));
    confirm_exit(cx, &m);
    assert!(!asking(cx, m.window), "a project in a file loses nothing: no question");
    assert!(file.is_file(), "the session was written to its file");
    assert_eq!(m.shut.load(Ordering::SeqCst), 1);
    assert_eq!(m.status.borrow().first().map(String::as_str), Some("Saving project shop.rsuite..."));
}

#[gpui_kit::test]
fn a_failed_save_asks_whether_to_exit_anyway(cx: &mut TestAppContext) {
    let m = main_window(cx, 1);
    // A file where its folder should be: the save cannot succeed.
    let blocker = scratch("failing").join("blocker");
    std::fs::write(&blocker, b"x").expect("write the blocker");
    m.ctx.set_project_file(Some(blocker.join("shop.rsuite")));

    confirm_exit(cx, &m);
    let t = texts(cx, m.window);
    for text in ["Could not save the project to shop.rsuite:", "Exit anyway and discard unsaved work?", "No", "Yes"] {
        assert!(t.iter().any(|x| x == text), "{text:?} is missing from {t:?}");
    }
    press(cx, m.window, "escape");
    assert_eq!(m.shut.load(Ordering::SeqCst), 0, "not Yes: the application stays");
    assert_eq!(m.status.borrow().last().map(String::as_str), Some(" "), "and the status line is cleared");

    confirm_exit(cx, &m);
    press(cx, m.window, "enter");
    assert_eq!(m.shut.load(Ordering::SeqCst), 1, "Yes (the default) exits anyway");
}

#[gpui_kit::test]
fn a_failed_save_asks_whether_to_restart_anyway(cx: &mut TestAppContext) {
    let m = main_window(cx, 1);
    let blocker = scratch("restarting").join("blocker");
    std::fs::write(&blocker, b"x").expect("write the blocker");
    m.ctx.set_project_file(Some(blocker.join("shop.rsuite")));
    let (applied, refused) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let ask = |cx: &mut TestAppContext| {
        let (a, r, ctx) = (applied.clone(), refused.clone(), m.ctx.clone());
        cx.update_window(m.window, |_, window, cx| restart::ask(window, cx, &ctx, "the new text size", move |_, _| a.set(a.get() + 1), move |_, _| r.set(r.get() + 1)))
            .expect("ask");
        cx.run_until_parked();
        click(cx, m.window, "exit-prompt-yes");
    };
    ask(cx);
    let t = texts(cx, m.window);
    for text in ["Could not save the project to shop.rsuite:", "Restart anyway and discard unsaved work?"] {
        assert!(t.iter().any(|x| x == text), "{text:?} is missing from {t:?}");
    }
    assert_eq!((applied.get(), refused.get()), (0, 0), "nothing restarts while it asks");
    press(cx, m.window, "escape");
    assert_eq!((applied.get(), refused.get()), (0, 1), "not Yes: the setting goes back");
    ask(cx);
    press(cx, m.window, "enter");
    assert_eq!((applied.get(), refused.get()), (1, 1), "Yes restarts anyway");
}

#[gpui_kit::test]
fn a_restart_is_asked_with_its_cost(cx: &mut TestAppContext) {
    let m = main_window(cx, 0);
    let (applied, refused) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let ask = |cx: &mut TestAppContext| {
        let (a, r, ctx) = (applied.clone(), refused.clone(), m.ctx.clone());
        cx.update_window(m.window, |_, window, cx| restart::ask(window, cx, &ctx, "the new text size", move |_, _| a.set(a.get() + 1), move |_, _| r.set(r.get() + 1)))
            .expect("ask");
        cx.run_until_parked();
    };
    ask(cx);
    let t = texts(cx, m.window);
    for text in ["Restart RustSuite?", "RustSuite restarts to apply the new text size. It comes back with a new temporary project.", "Cancel", "Restart"] {
        assert!(t.iter().any(|x| x == text), "{text:?} is missing from {t:?}");
    }
    click(cx, m.window, "exit-prompt-cancel");
    assert_eq!((applied.get(), refused.get()), (0, 1), "Cancel puts the setting back");
    ask(cx);
    click(cx, m.window, "exit-prompt-yes");
    assert_eq!((applied.get(), refused.get()), (1, 1), "Restart applies it");
}
