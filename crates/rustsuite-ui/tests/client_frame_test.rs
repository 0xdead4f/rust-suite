//! The close button of the frame a window draws itself: it asks the window, as the OS's does.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::{AnyWindowHandle, AppContext, Context, IntoElement, Render, TestAppContext, Window, div, px, size};
use rustsuite_ui::file_chooser::FileChooser;
use rustsuite_ui::{client_frame, testing};

struct Blank;

impl Render for Blank {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

fn close(cx: &mut TestAppContext, window: AnyWindowHandle) -> bool {
    cx.update_window(window, |_, window, cx| client_frame::close(window, cx)).expect("open");
    cx.run_until_parked();
    cx.windows().contains(&window)
}

#[gpui_kit::test]
fn the_close_button_closes_only_when_the_window_agrees(cx: &mut TestAppContext) {
    let (window, _) = testing::open(cx, size(px(300.), px(200.)), |_, cx| cx.new(|_| Blank));
    let (asked, agree) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(false)));
    let (a, g) = (asked.clone(), agree.clone());
    cx.update_window(window, |_, window, cx| {
        client_frame::on_close(window, cx, move |_, _| {
            a.set(a.get() + 1);
            g.get()
        })
    })
    .expect("open");
    assert!(close(cx, window), "kept open when it says no");
    agree.set(true);
    assert!(!close(cx, window));
    assert_eq!(asked.get(), 2);
}

#[gpui_kit::test]
fn closing_the_picker_from_its_frame_cancels_it(cx: &mut TestAppContext) {
    let (owner, _) = testing::open(cx, size(px(300.), px(200.)), |_, cx| cx.new(|_| Blank));
    let answer = Rc::new(RefCell::new(None::<Option<PathBuf>>));
    let a = answer.clone();
    cx.update_window(owner, |_, window, cx| FileChooser::new().show_open_dialog(window, cx, move |p, _, _| *a.borrow_mut() = Some(p))).expect("open the picker");
    cx.run_until_parked();
    let picker = cx.windows().into_iter().find(|w| *w != owner).expect("the picker is open");
    assert!(!close(cx, picker));
    assert_eq!(*answer.borrow(), Some(None), "told it was cancelled");
}
