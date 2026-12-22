//! The file picker's window: where it opens, typing on its list, and saving over a file.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::test::TestWindowExt;
use gpui_kit::{AnyWindowHandle, AppContext, Context, IntoElement, Render, TestAppContext, Window, div, px, size};
use rustsuite_ui::file_chooser::FileChooser;
use rustsuite_ui::testing;

struct Blank;

impl Render for Blank {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

#[gpui_kit::test]
fn the_picker_opens_on_the_screen_of_a_small_owner_at_its_edge(cx: &mut TestAppContext) {
    let (owner, _) = testing::open(cx, size(px(300.), px(200.)), |_, cx| cx.new(|_| Blank));
    cx.update_window(owner, |_, window, cx| FileChooser::new().show_open_dialog(window, cx, |_, _, _| {})).expect("open the picker");
    cx.run_until_parked();
    let picker = cx.windows().into_iter().find(|w| *w != owner).expect("the picker is open");
    let at = cx.update_window(picker, |_, window, _| window.bounds().origin).expect("the picker is open");
    assert!(at.x >= px(0.) && at.y >= px(0.), "kept on the screen, not centred off it: {at:?}");
}

fn folder(name: &str, files: &[&str]) -> PathBuf {
    let d = std::env::temp_dir().join(format!("rustsuite-chooser-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("make a folder");
    for f in files {
        std::fs::write(d.join(f), "precious").expect("write a file");
    }
    d
}

type Answer = Rc<RefCell<Option<Option<PathBuf>>>>;

/// A picker that starts in `dir`, and what it answers.
fn open(cx: &mut TestAppContext, save: bool, dir: &Path, file: Option<&str>) -> (AnyWindowHandle, Answer) {
    // The folder is listed off the test's own threads.
    cx.executor().allow_parking();
    let (owner, _) = testing::open(cx, size(px(1000.), px(700.)), |_, cx| cx.new(|_| Blank));
    let answer = Answer::default();
    let told = answer.clone();
    let mut chooser = FileChooser::starting_at(Some(dir));
    chooser.set_selected_file(file.map(|f| dir.join(f)));
    cx.update_window(owner, move |_, window, cx| {
        let done = move |f: Option<PathBuf>, _: &mut Window, _: &mut gpui_kit::App| *told.borrow_mut() = Some(f);
        if save { chooser.show_save_dialog(window, cx, done) } else { chooser.show_open_dialog(window, cx, done) }
    })
    .expect("open the picker");
    cx.run_until_parked();
    (cx.windows().into_iter().find(|w| *w != owner).expect("the picker is open"), answer)
}

fn press(cx: &mut TestAppContext, window: AnyWindowHandle, keys: &[&str]) {
    for key in keys {
        let _ = cx.update_window(window, |_, window, cx| window.press(key, cx));
        cx.run_until_parked();
    }
}

#[gpui_kit::test]
fn typing_a_name_on_the_list_chooses_that_file(cx: &mut TestAppContext) {
    let dir = folder("typed", &["app1.log", "before.json", "load.properties", "shell2-old.log", "user-settings"]);
    let (picker, answer) = open(cx, false, &dir, None);
    press(cx, picker, &["l", "o", "a", "d", "enter"]);
    assert_eq!(*answer.borrow(), Some(Some(dir.join("load.properties"))));
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui_kit::test]
fn saving_over_a_file_asks_first(cx: &mut TestAppContext) {
    let dir = folder("over", &["v2.txt"]);
    let (picker, answer) = open(cx, true, &dir, Some("v2.txt"));
    press(cx, picker, &["enter"]);
    assert_eq!(*answer.borrow(), None, "the question comes first");
    press(cx, picker, &["escape"]);
    assert_eq!(*answer.borrow(), None, "no leaves the picker open");

    press(cx, picker, &["enter"]);
    cx.update_window(picker, |_, window, cx| {
        window.render_frame(cx);
        window.click(("option", 1usize), cx);
    })
    .expect("the picker is still open");
    cx.run_until_parked();
    assert_eq!(*answer.borrow(), Some(Some(dir.join("v2.txt"))));
    let _ = std::fs::remove_dir_all(&dir);
}
