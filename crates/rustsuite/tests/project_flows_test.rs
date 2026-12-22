//! The project flows: title, autosave line, Project size, Save copy, Rename and opening a project.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::NaiveTime;
use gpui_kit::test::TestWindowExt;
// Not `gpui_kit::*`: its `test` would shadow the built-in `#[test]`.
use gpui_kit::{AnyWindowHandle, AppContext, Context, IntoElement, Render, SharedString, Styled, TestAppContext, Window, div, px, size};
use rustsuite::project::suite_frame::{AUTOSAVE_INTERVAL, CopyChoices, NO_CONFIRM_CLOSE};
use rustsuite::project::{self, project_label, project_size_dialog, saved_status, state_io, window_title};
use rustsuite_core::core::{HttpMessage, HttpService, LogEntry, Settings, SuiteContext, ToolModule};
use rustsuite_core::ui::{Main, ProjectSizeDialog, SaveOptions, StateIO};
use rustsuite_ui::testing;
use rustsuite_ui::ui::DialogKind;

struct Blank;

impl Render for Blank {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full()
    }
}

/// The agent, with a chat.
struct Chats;

impl ToolModule for Chats {
    fn name(&self) -> String {
        "agent".to_string()
    }

    fn has_contents(&self) -> bool {
        true
    }
}

fn main_window(cx: &mut TestAppContext) -> AnyWindowHandle {
    let _ = Settings::in_memory();
    testing::open(cx, size(px(200.), px(100.)), |_, cx| cx.new(|_| Blank));
    cx.update(project::init);
    testing::open(cx, size(px(1000.), px(700.)), |_, cx| cx.new(|_| Blank)).0
}

fn session(tools: &[(&str, usize)]) -> Arc<SuiteContext> {
    let _ = Settings::in_memory();
    let ctx = SuiteContext::new();
    ctx.settings().set_bool(NO_CONFIRM_CLOSE, false);
    for (tool, n) in tools {
        for i in 0..*n {
            let req = format!("GET /item/{i} HTTP/1.1\r\nHost: shop.example.com\r\n\r\n");
            let e = LogEntry::new(tool, HttpService::new("shop.example.com", 443, true), Some(HttpMessage::new(req.into_bytes())));
            e.set_response(Some(HttpMessage::new(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello".to_vec())));
            ctx.store().add(&Arc::new(e));
        }
    }
    ctx
}

fn texts(cx: &mut TestAppContext, window: AnyWindowHandle) -> Vec<(String, f32)> {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        gpui_kit::base::test_support::texts(window).iter().map(|t| (t.text().to_string(), t.bounds().origin.y.as_f32())).collect()
    })
    .expect("the window is open")
}

fn has(texts: &[(String, f32)], text: &str) -> bool {
    texts.iter().any(|(t, _)| t == text)
}

fn press(cx: &mut TestAppContext, window: AnyWindowHandle, key: &str) {
    cx.update_window(window, |_, window, cx| window.press(key, cx)).expect("press");
    cx.run_until_parked();
}

fn in_window(cx: &mut TestAppContext, window: AnyWindowHandle, f: impl FnOnce(&mut Window, &mut gpui_kit::App)) {
    cx.update_window(window, |_, window, cx| f(window, cx)).expect("the window is open");
    cx.run_until_parked();
}

/// Let the suite's own threads finish, up to five seconds.
fn wait_until(cx: &mut TestAppContext, mut done: impl FnMut(&mut TestAppContext) -> bool) {
    let start = Instant::now();
    while !done(cx) {
        assert!(start.elapsed() < Duration::from_secs(5), "timed out");
        std::thread::sleep(Duration::from_millis(10));
        cx.run_until_parked();
    }
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rustsuite-project-flows-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("make a scratch folder");
    dir
}

fn window_count(cx: &mut TestAppContext) -> usize {
    cx.update(|cx| cx.windows().len())
}

#[test]
fn the_title_bar_names_the_project() {
    assert_eq!(project_label(None), "Temporary Project");
    assert_eq!(project_label(Some(Path::new("/work/acme-webshop.rsuite"))), "acme-webshop");
    let ctx = session(&[]);
    assert_eq!(window_title(&ctx), format!("{} - Temporary Project", Main::title()));
    ctx.set_project_file(Some(PathBuf::from("/work/shop.rsuite")));
    assert_eq!(window_title(&ctx), format!("{} - shop", Main::title()));
}

#[test]
fn the_autosave_line_always_has_seconds() {
    let at = NaiveTime::from_hms_opt(10, 15, 0).expect("a time");
    assert_eq!(saved_status(at, 2048), "Project saved at 10:15:00, 2.0 KB on disk");
    let at = NaiveTime::from_hms_opt(9, 5, 7).expect("a time");
    assert_eq!(saved_status(at, 512), "Project saved at 09:05:07, 512 B on disk");
}

#[gpui_kit::test]
fn autosave_writes_a_changed_project_and_says_so(cx: &mut TestAppContext) {
    // The save runs on a thread of its own, not under the test's scheduler.
    cx.executor().allow_parking();
    let window = main_window(cx);
    let ctx = session(&[("proxy", 2)]);
    let file = scratch("autosave").join("shop.rsuite");
    ctx.set_project_file(Some(file.clone()));
    let status: Rc<RefCell<Vec<String>>> = Rc::default();
    let seen = status.clone();
    cx.update(|cx| {
        project::set_status_sink(move |s: SharedString, _| seen.borrow_mut().push(s.to_string()), cx);
        project::start_autosave(&ctx, cx);
    });
    cx.run_until_parked();
    assert!(!file.exists(), "nothing before the first tick");
    cx.executor().advance_clock(AUTOSAVE_INTERVAL);
    wait_until(cx, |_| !status.borrow().is_empty());
    let line = status.borrow()[0].clone();
    assert!(file.is_file(), "the project was written");
    let size = ProjectSizeDialog::human(std::fs::metadata(&file).expect("the file").len() as i64);
    assert!(line.starts_with("Project saved at ") && line.ends_with(&format!(", {size} on disk")), "{line}");
    let time = &line["Project saved at ".len()..][..8];
    assert!(NaiveTime::parse_from_str(time, "%H:%M:%S").is_ok(), "HH:MM:SS: {line}");
    let _ = window;
}

#[gpui_kit::test]
fn project_size_lists_what_takes_the_room(cx: &mut TestAppContext) {
    let window = main_window(cx);
    let ctx = session(&[("proxy", 3), ("repeater", 1)]);
    let rows = ProjectSizeDialog::rows(&ctx);
    let note = ProjectSizeDialog::note(&ctx, &rows);
    in_window(cx, window, |window, cx| project_size_dialog::show(&ctx, window, cx));
    let t = texts(cx, window);
    for text in ["What", "Items", "Headers", "Bodies", "Total", "proxy history", "repeater history", "3", "Close", note.as_str()] {
        assert!(has(&t, text), "{text:?} is missing from {t:?}");
    }
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("project-size-close", cx);
    })
    .expect("click Close");
    cx.run_until_parked();
    assert!(!has(&texts(cx, window), "proxy history"), "Close closes it");
}

#[gpui_kit::test]
fn save_copy_offers_its_choices(cx: &mut TestAppContext) {
    let window = main_window(cx);
    let ctx = session(&[("proxy", 2), ("repeater", 1), ("proxy", 1)]);
    ctx.register_tool(Arc::new(Chats));
    let windows = window_count(cx);
    in_window(cx, window, |window, cx| project::save_project_copy(&ctx, window, cx));
    let t = texts(cx, window);
    for text in [
        "Select the contents of the copy.",
        "Save in-scope items only",
        "History from these tools:",
        "Proxy",
        "Repeater, with its tabs",
        "AI Agent, with its chats",
        "Cancel",
        "Choose file...",
    ] {
        assert!(has(&t, text), "{text:?} is missing from {t:?}");
    }
    press(cx, window, "escape");
    assert!(!has(&texts(cx, window), "Select the contents of the copy."), "Escape is Cancel");
    assert_eq!(window_count(cx), windows, "and no chooser follows");
}

#[test]
fn the_copy_keeps_what_the_boxes_say() {
    let ctx = session(&[("proxy", 1), ("repeater", 1)]);
    ctx.register_tool(Arc::new(Chats));
    let opts = SaveOptions::from_settings(&ctx);
    let c = CopyChoices::new(&ctx).apply(opts.clone());
    assert!(!c.in_scope_only);
    let mut tools: Vec<String> = c.tools.expect("the tools with history").into_iter().collect();
    tools.sort();
    assert_eq!(tools, ["agent", "proxy", "repeater"]);
    assert_eq!(c.body_cap_bytes, opts.body_cap_bytes, "the rest as the settings say");
    let empty = session(&[]);
    assert_eq!(CopyChoices::new(&empty).apply(SaveOptions::from_settings(&empty)).tools, SaveOptions::from_settings(&empty).tools, "no history: no tool filter");
}

#[gpui_kit::test]
fn rename_needs_a_project_file(cx: &mut TestAppContext) {
    let window = main_window(cx);
    let ctx = session(&[("proxy", 1)]);
    in_window(cx, window, |window, cx| project::rename_project(&ctx, window, cx));
    let t = texts(cx, window);
    assert!(has(&t, "This session has not been saved as a project. Use RustSuite > save state to save it to a file, then rename it."), "{t:?}");
}

#[gpui_kit::test]
fn rename_refuses_a_name_already_taken(cx: &mut TestAppContext) {
    let window = main_window(cx);
    let dir = scratch("rename");
    let current = dir.join("shop.rsuite");
    std::fs::write(&current, b"x").expect("the project");
    std::fs::write(dir.join("taken.rsuite"), b"y").expect("another project");
    let ctx = session(&[("proxy", 1)]);
    ctx.set_project_file(Some(current.clone()));
    in_window(cx, window, |window, cx| project::rename_project(&ctx, window, cx));
    let t = texts(cx, window);
    assert!(has(&t, "New project name:") && has(&t, "Cancel") && has(&t, "OK"), "{t:?}");
    let shown = cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.find("input-field").value().unwrap_or_default().to_string()
    });
    assert_eq!(shown.expect("open"), "shop", "the field starts on the project's name");

    press(cx, window, "enter");
    assert_eq!(ctx.project_file(), Some(current.clone()));
    assert!(!has(&texts(cx, window), "New project name:"), "the box has gone");

    in_window(cx, window, |window, cx| project::rename_project(&ctx, window, cx));
    press(cx, window, "secondary-a");
    cx.update_window(window, |_, window, cx| window.input("taken", cx)).expect("type");
    cx.run_until_parked();
    press(cx, window, "enter");
    let t = texts(cx, window);
    assert!(has(&t, "A project called taken.rsuite already exists."), "{t:?}");
    assert_eq!(ctx.project_file(), Some(current.clone()), "still bound to its own file");
    assert!(current.is_file(), "and the file stays where it was");
    press(cx, window, "enter");

    // Where case does not count, this name is there already: it is the project's own.
    in_window(cx, window, |window, cx| project::rename_project(&ctx, window, cx));
    press(cx, window, "secondary-a");
    cx.update_window(window, |_, window, cx| window.input("SHOP", cx)).expect("type");
    cx.run_until_parked();
    press(cx, window, "enter");
    let renamed = dir.join("SHOP.rsuite");
    wait_until(cx, |_| ctx.project_file() == Some(renamed.clone()));
    assert!(std::fs::read_dir(&dir).expect("the folder").any(|e| e.expect("a file").file_name() == "SHOP.rsuite"));
}

#[gpui_kit::test]
fn a_project_opens_behind_the_progress_window(cx: &mut TestAppContext) {
    // The project is read on a thread of its own, not under the test's scheduler.
    cx.executor().allow_parking();
    let window = main_window(cx);
    let file = scratch("restore").join("shop.rsuite");
    StateIO::save(&session(&[("proxy", 2), ("repeater", 1)]), &file).expect("write a project");
    let target = session(&[]);
    let windows = window_count(cx);
    let got = Rc::new(Cell::new(None));
    let seen = got.clone();
    in_window(cx, window, |window, cx| state_io::restore_async(&target, &file, window, cx, move |n, _, _| seen.set(Some(n))));
    if got.get().is_none() {
        assert_eq!(window_count(cx), windows + 1, "the progress window is up while it reads");
    }
    wait_until(cx, |_| got.get().is_some());
    assert_eq!(got.get(), Some(3), "every history item came back");
    assert_eq!(target.store().size(), 3);
    assert_eq!(window_count(cx), windows, "the progress window has gone");
}

#[gpui_kit::test]
fn a_file_that_is_no_project_is_reported(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let window = main_window(cx);
    let file = scratch("broken").join("broken.rsuite");
    std::fs::write(&file, b"this is not a project").expect("write the file");
    let target = session(&[]);
    let windows = window_count(cx);
    let got = Rc::new(Cell::new(None));
    let seen = got.clone();
    in_window(cx, window, |window, cx| state_io::restore_async(&target, &file, window, cx, move |n, _, _| seen.set(Some(n))));
    wait_until(cx, |cx| window_count(cx) == windows);
    let t = texts(cx, window);
    assert!(t.iter().any(|(s, _)| s.starts_with("An error occurred: ")), "{t:?}");
    assert_eq!(got.get(), None, "nothing was opened");
}

#[gpui_kit::test]
fn a_blank_line_in_a_question_is_a_gap_not_a_line(cx: &mut TestAppContext) {
    let window = main_window(cx);
    let answered = Rc::new(Cell::new(None));
    let (yes, no) = (answered.clone(), answered.clone());
    in_window(cx, window, |window, cx| {
        state_io::confirm_or(window, cx, DialogKind::Warning, "Save project", "first\n\nsecond\n", move |_, _| yes.set(Some(true)), move |_, _| no.set(Some(false)))
    });
    let t = texts(cx, window);
    let first = t.iter().find(|(s, _)| s == "first").map(|(_, y)| *y).expect("the first line");
    let second = t.iter().find(|(s, _)| s == "second").map(|(_, y)| *y).expect("the second line");
    assert!(!t.iter().any(|(s, _)| s.is_empty()), "no empty labels: {t:?}");
    let line = rustsuite_ui::ui::font_height();
    let gap = rustsuite_ui::ui::font_size() + 2.;
    assert!((second - first - (line + gap)).abs() < 0.5, "a gap of the font's size and 2 between: {first} {second}");
    press(cx, window, "enter");
    assert_eq!(answered.get(), Some(true), "Enter is Yes");
}
