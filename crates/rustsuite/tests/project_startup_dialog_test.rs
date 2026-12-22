//! The startup dialog: its rows, the choice each way out gives, and the warnings.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::test::TestWindowExt;
// Not `gpui_kit::*`: its `test` would shadow the built-in `#[test]`.
use gpui_kit::{AnyWindowHandle, AppContext, Context, Entity, IntoElement, Render, Styled, TestAppContext, Window, div, point, px, size};
use rustsuite::project::project_startup_dialog::{self, ProjectStartupDialog, WELCOME, short_date};
use rustsuite::project::{Mode, StartupChoice};
use rustsuite_core::core::Settings;
use rustsuite_core::ui::{RecentProjectsEntry, StateIO, user_home};
use rustsuite_ui::testing;
use rustsuite_ui::theme::flat_table;

struct Blank;

impl Render for Blank {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full()
    }
}

const NOW: i64 = 1_765_000_000_000;
const DAY: i64 = 86_400_000;

fn entry(name: &str, ago_days: i64) -> RecentProjectsEntry {
    RecentProjectsEntry { name: name.to_string(), file: PathBuf::from(format!("/work/projects/{name}")), last_accessed: NOW - ago_days * DAY }
}

/// Not in date order.
fn recents() -> Vec<RecentProjectsEntry> {
    vec![entry("older.rsuite", 9), entry("newest.rsuite", 0), entry("middle.rsuite", 2)]
}

type Answer = Rc<RefCell<Option<Option<StartupChoice>>>>;

struct Shown {
    window: AnyWindowHandle,
    dialog: Entity<ProjectStartupDialog>,
    answer: Answer,
}

fn show(cx: &mut TestAppContext, recents: Vec<RecentProjectsEntry>, always_trust: bool) -> Shown {
    let _ = Settings::in_memory();
    // The suite's UI layer comes up with the first test window.
    testing::open(cx, size(px(200.), px(100.)), |_, cx| cx.new(|_| Blank));
    let answer: Answer = Rc::default();
    let seen = answer.clone();
    let (window, dialog) =
        cx.update(|cx| project_startup_dialog::show("RustSuite dev", recents, always_trust, cx, move |c, _| *seen.borrow_mut() = Some(c))).expect("open the startup dialog");
    cx.run_until_parked();
    Shown { window, dialog, answer }
}

fn texts(cx: &mut TestAppContext, window: AnyWindowHandle) -> Vec<(String, f32, f32)> {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        gpui_kit::base::test_support::texts(window).iter().map(|t| (t.text().to_string(), t.bounds().origin.x.as_f32(), t.bounds().origin.y.as_f32())).collect()
    })
    .expect("the window is open")
}

fn has(texts: &[(String, f32, f32)], text: &str) -> bool {
    texts.iter().any(|(t, _, _)| t == text)
}

fn row_order(texts: &[(String, f32, f32)]) -> Vec<String> {
    let mut rows: Vec<_> = texts.iter().filter(|(t, _, _)| t.ends_with(".rsuite") && !t.starts_with('/')).cloned().collect();
    rows.sort_by(|a, b| a.2.total_cmp(&b.2));
    rows.into_iter().map(|(t, _, _)| t).collect()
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

fn retype(cx: &mut TestAppContext, window: AnyWindowHandle, id: &'static str, text: &str) {
    click(cx, window, id);
    press(cx, window, "secondary-a");
    if text.is_empty() {
        press(cx, window, "backspace");
    } else {
        cx.update_window(window, |_, window, cx| window.input(text, cx)).expect("type");
        cx.run_until_parked();
    }
}

fn value(cx: &mut TestAppContext, window: AnyWindowHandle, id: &'static str) -> String {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.find(id).value().unwrap_or_default().to_string()
    })
    .expect("the window is open")
}

fn choice(cx: &mut TestAppContext, s: &Shown) -> StartupChoice {
    cx.update(|cx| s.dialog.read(cx).choice(cx))
}

fn click_row(cx: &mut TestAppContext, window: AnyWindowHandle, row: usize) {
    let y = 1. + flat_table::header_height() + flat_table::row_height() * (row as f32 + 0.5);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click_at("startup-recents", point(px(60.), px(y)), cx);
    })
    .expect("click a row");
    cx.run_until_parked();
}

#[gpui_kit::test]
fn the_dialog_shows_its_texts_and_the_recent_projects_newest_first(cx: &mut TestAppContext) {
    let s = show(cx, recents(), true);
    let t = texts(cx, s.window);
    for text in [
        WELCOME,
        "Temporary project in memory",
        "New project on disk",
        "Open existing project",
        "Name:",
        "File:",
        "Name",
        "File",
        "Last Accessed",
        "Trust this project file",
        "Cancel",
        "Next",
        "Choose file...",
        "/work/projects/newest.rsuite",
    ] {
        assert!(has(&t, text), "{text:?} is missing from {t:?}");
    }
    assert_eq!(t.iter().filter(|(x, _, _)| x == "Choose file...").count(), 2, "one chooser per file row");
    assert_eq!(row_order(&t), ["newest.rsuite", "middle.rsuite", "older.rsuite"], "sorted by Last Accessed, newest first");
    for days in [0, 2, 9] {
        assert!(has(&t, &short_date(NOW - days * DAY)), "the date of {days} days ago");
    }
    assert!(s.answer.borrow().is_none(), "nothing chosen yet");
}

#[test]
fn short_dates_have_four_digit_years() {
    let d = short_date(NOW);
    let parts: Vec<&str> = d.split('/').collect();
    assert_eq!(parts.len(), 3, "{d}");
    assert_eq!(parts[2].len(), 4, "d/M/yyyy: {d}");
    assert!(!parts[0].starts_with('0') && !parts[1].starts_with('0'), "no leading zeros: {d}");
}

#[gpui_kit::test]
fn the_date_heading_turns_the_order_round(cx: &mut TestAppContext) {
    let s = show(cx, recents(), true);
    cx.update_window(s.window, |_, window, cx| {
        window.render_frame(cx);
        window.click(("recent-th", 2usize), cx);
    })
    .expect("click the heading");
    cx.run_until_parked();
    assert_eq!(row_order(&texts(cx, s.window)), ["older.rsuite", "middle.rsuite", "newest.rsuite"], "ascending after one click");
}

#[gpui_kit::test]
fn cancel_chooses_nothing_and_closes_the_window(cx: &mut TestAppContext) {
    let s = show(cx, recents(), true);
    click(cx, s.window, "startup-cancel");
    assert_eq!(*s.answer.borrow(), Some(None), "Cancel: not proceeded");
    assert!(cx.update_window(s.window, |_, _, _| ()).is_err(), "the window has gone");
}

#[gpui_kit::test]
fn next_starts_a_temporary_project_by_default(cx: &mut TestAppContext) {
    let s = show(cx, recents(), true);
    click(cx, s.window, "startup-next");
    let want = StartupChoice { mode: Mode::Temporary, file: None, project_name: String::new(), trust_file: true };
    assert_eq!(*s.answer.borrow(), Some(Some(want)));
    assert!(cx.update_window(s.window, |_, _, _| ()).is_err(), "the window has gone");
}

#[gpui_kit::test]
fn a_new_project_gets_a_dated_name_and_a_file_in_the_home_folder(cx: &mut TestAppContext) {
    let s = show(cx, recents(), true);
    click(cx, s.window, "startup-new");
    let name = value(cx, s.window, "startup-name");
    assert!(name.starts_with("project-") && name.ends_with(StateIO::EXT), "the default name: {name}");
    assert_eq!(name.len(), "project-yyyyMMdd-HHmmss.rsuite".len(), "{name}");
    let file = value(cx, s.window, "startup-new-file");
    assert_eq!(PathBuf::from(&file), user_home().join(&name), "the file sits in the home folder");
    click(cx, s.window, "startup-next");
    let want = StartupChoice { mode: Mode::New, file: Some(PathBuf::from(&file)), project_name: name, trust_file: true };
    assert_eq!(*s.answer.borrow(), Some(Some(want)));
}

#[gpui_kit::test]
fn the_name_and_the_new_file_follow_each_other(cx: &mut TestAppContext) {
    let s = show(cx, recents(), true);
    click(cx, s.window, "startup-new");
    retype(cx, s.window, "startup-name", "acme shop!");
    assert_eq!(PathBuf::from(value(cx, s.window, "startup-new-file")), user_home().join("acme_shop_"), "the file takes the name, made safe");
    retype(cx, s.window, "startup-name", "con.rsuite");
    assert_eq!(PathBuf::from(value(cx, s.window, "startup-new-file")), user_home().join("con_.rsuite"), "and no Windows device name");
    retype(cx, s.window, "startup-new-file", "/work/elsewhere/other.rsuite");
    assert_eq!(value(cx, s.window, "startup-name"), "other.rsuite", "the name takes the file's");
    let c = choice(cx, &s);
    assert_eq!((c.mode, c.file, c.project_name.as_str()), (Mode::New, Some(PathBuf::from("/work/elsewhere/other.rsuite")), "other.rsuite"));
}

#[gpui_kit::test]
fn a_recent_project_picked_is_the_one_opened(cx: &mut TestAppContext) {
    let s = show(cx, recents(), false);
    click_row(cx, s.window, 1);
    assert_eq!(value(cx, s.window, "startup-open-file"), "/work/projects/middle.rsuite", "the row's file fills the field");
    assert_eq!(choice(cx, &s).mode, Mode::Open, "and selects \"Open existing project\"");
    click(cx, s.window, "startup-next");
    let want = StartupChoice { mode: Mode::Open, file: Some(PathBuf::from("/work/projects/middle.rsuite")), project_name: "middle.rsuite".to_string(), trust_file: false };
    assert_eq!(*s.answer.borrow(), Some(Some(want)));
}

#[gpui_kit::test]
fn the_trust_box_belongs_to_opening_a_project(cx: &mut TestAppContext) {
    let s = show(cx, recents(), true);
    click(cx, s.window, "startup-trust");
    assert!(choice(cx, &s).trust_file, "greyed while a temporary project is chosen");
    click(cx, s.window, "startup-open");
    click(cx, s.window, "startup-trust");
    assert!(choice(cx, &s).trust_file, "trust stays as the setting says");

    let s = show(cx, recents(), false);
    assert!(!choice(cx, &s).trust_file);
    click(cx, s.window, "startup-trust");
    assert!(!choice(cx, &s).trust_file, "greyed until opening is chosen");
    click(cx, s.window, "startup-open");
    click(cx, s.window, "startup-trust");
    assert!(choice(cx, &s).trust_file);
}

#[gpui_kit::test]
fn next_without_a_file_warns_and_stays(cx: &mut TestAppContext) {
    let s = show(cx, Vec::new(), true);
    click(cx, s.window, "startup-open");
    click(cx, s.window, "startup-next");
    let t = texts(cx, s.window);
    // gpui-component draws a dialog's title unrecorded.
    assert!(has(&t, "Choose a project file to open.") && has(&t, "OK"), "{t:?}");
    assert!(s.answer.borrow().is_none(), "the dialog stays");
    press(cx, s.window, "escape");

    click(cx, s.window, "startup-new");
    retype(cx, s.window, "startup-new-file", "");
    assert_eq!(value(cx, s.window, "startup-new-file"), "");
    click(cx, s.window, "startup-next");
    let t = texts(cx, s.window);
    assert!(has(&t, "Choose a file for the new project."), "{t:?}");
    assert!(s.answer.borrow().is_none(), "the dialog stays");
}

#[gpui_kit::test]
fn typing_in_a_projects_fields_chooses_it(cx: &mut TestAppContext) {
    let s = show(cx, Vec::new(), true);
    retype(cx, s.window, "startup-new-file", "/work/acme.rsuite");
    let c = choice(cx, &s);
    assert_eq!((c.mode, c.file), (Mode::New, Some(PathBuf::from("/work/acme.rsuite"))));
    retype(cx, s.window, "startup-open-file", "/work/old.rsuite");
    let c = choice(cx, &s);
    assert_eq!((c.mode, c.file), (Mode::Open, Some(PathBuf::from("/work/old.rsuite"))));

    let s = show(cx, Vec::new(), true);
    retype(cx, s.window, "startup-name", "acme.rsuite");
    let c = choice(cx, &s);
    assert_eq!((c.mode, c.file), (Mode::New, Some(user_home().join("acme.rsuite"))), "a name alone is enough");
}

#[gpui_kit::test]
fn a_new_project_over_an_existing_file_is_asked_about(cx: &mut TestAppContext) {
    let file = std::env::temp_dir().join(format!("startup-taken-{}.rsuite", std::process::id()));
    std::fs::write(&file, "someone's work").unwrap();
    let s = show(cx, Vec::new(), true);
    retype(cx, s.window, "startup-new-file", &file.to_string_lossy());
    click(cx, s.window, "startup-next");
    assert!(has(&texts(cx, s.window), StateIO::OVERWRITE_QUESTION));
    press(cx, s.window, "escape");
    assert!(s.answer.borrow().is_none(), "the dialog stays");
    assert!(!has(&texts(cx, s.window), StateIO::OVERWRITE_QUESTION));
    click(cx, s.window, "startup-next");
    press(cx, s.window, "enter");
    let _ = std::fs::remove_file(&file);
    assert_eq!(s.answer.borrow().clone().flatten().and_then(|c| c.file), Some(file), "Yes goes on");
}

#[gpui_kit::test]
fn a_new_projects_file_chosen_over_an_existing_one_is_asked_about_once(cx: &mut TestAppContext) {
    let file = std::env::temp_dir().join(format!("startup-chosen-{}.rsuite", std::process::id()));
    std::fs::write(&file, "someone's work").unwrap();
    cx.executor().allow_parking(); // the chooser lists the folder off the test's threads
    let s = show(cx, Vec::new(), true);
    retype(cx, s.window, "startup-new-file", &file.to_string_lossy());
    let before = cx.windows();
    click(cx, s.window, "startup-choose-new");
    let picker = cx.windows().into_iter().find(|w| !before.contains(w)).expect("the chooser is open");
    press(cx, picker, "enter");
    let _ = std::fs::remove_file(&file);
    assert_eq!(cx.windows().len(), before.len(), "the chooser closes without a question of its own");
    assert_eq!(value(cx, s.window, "startup-new-file"), file.to_string_lossy());
}
