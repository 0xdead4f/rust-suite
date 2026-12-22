//! An `OptionDialog`: which button Enter chooses, and room for the buttons.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::test::TestWindowExt;
use gpui_kit::{AppContext, Context, IntoElement, ParentElement, Render, Styled, TestAppContext, Window, div, px, size};
use rustsuite_ui::testing;
use rustsuite_ui::ui::{DialogKind, OptionDialog};

struct Blank;

impl Render for Blank {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full()
    }
}

/// `None` when it was not answered at all.
fn answer_to(cx: &mut TestAppContext, dialog: OptionDialog, key: &str) -> Option<Option<usize>> {
    let (window, _) = testing::open(cx, size(px(640.), px(420.)), |_, cx| cx.new(|_| Blank));
    let got = Rc::new(Cell::new(None));
    let seen = got.clone();
    cx.update_window(window, |_, window, cx| {
        dialog.show(window, cx, |_, _| div().child("This file already exists. Overwrite it?").into_any_element(), move |a, _, _| seen.set(Some(a)));
    })
    .expect("open the dialog");
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| window.press(key, cx)).expect("press the key");
    cx.run_until_parked();
    got.get()
}

#[gpui_kit::test]
fn enter_chooses_the_default_button_of_a_question(cx: &mut TestAppContext) {
    let dialog = OptionDialog::new("confirm").kind(DialogKind::Question).buttons(&["No", "Yes"]).default_button(1);
    assert_eq!(answer_to(cx, dialog, "enter"), Some(Some(1)), "Enter is Yes");
}

#[gpui_kit::test]
fn the_default_button_wins_over_the_primary_one(cx: &mut TestAppContext) {
    let dialog = OptionDialog::new("Save copy").buttons(&["Cancel", "Choose file...", "Other"]).primary(2).default_button(1);
    assert_eq!(answer_to(cx, dialog, "enter"), Some(Some(1)));
}

#[gpui_kit::test]
fn without_a_default_button_enter_chooses_the_primary_one(cx: &mut TestAppContext) {
    let dialog = OptionDialog::new("Delete items").buttons(&["Cancel", "Delete"]).primary(1);
    assert_eq!(answer_to(cx, dialog, "enter"), Some(Some(1)));
    let dialog = OptionDialog::new("Note").buttons(&["OK", "Cancel"]);
    assert_eq!(answer_to(cx, dialog, "enter"), Some(Some(0)), "else the first");
}

#[gpui_kit::test]
fn escape_answers_nothing(cx: &mut TestAppContext) {
    let dialog = OptionDialog::new("confirm").kind(DialogKind::Question).buttons(&["No", "Yes"]).default_button(1);
    assert_eq!(answer_to(cx, dialog, "escape"), Some(None), "closed without a button");
}

#[gpui_kit::test]
fn a_dialog_opened_by_the_answer_to_enter_stays_open(cx: &mut TestAppContext) {
    let (window, _) = testing::open(cx, size(px(640.), px(420.)), |_, cx| cx.new(|_| Blank));
    cx.update_window(window, |_, window, cx| {
        OptionDialog::new("Input").buttons(&["Cancel", "OK"]).default_button(1).show(
            window,
            cx,
            |_, _| div().child("New project name:").into_any_element(),
            |answer, window, cx| {
                if answer == Some(1) {
                    rustsuite_ui::ui::message_dialog(window, cx, DialogKind::Warning, "Rename project", "A project called taken.rsuite already exists.");
                }
            },
        );
    })
    .expect("open the dialog");
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| window.press("enter", cx)).expect("press Enter");
    cx.run_until_parked();
    let texts = cx
        .update_window(window, |_, window, cx| {
            window.render_frame(cx);
            gpui_kit::base::test_support::texts(window).iter().map(|t| t.text().to_string()).collect::<Vec<_>>()
        })
        .expect("the window is open");
    assert!(texts.iter().any(|t| t == "A project called taken.rsuite already exists."), "the warning is shown: {texts:?}");
    assert!(!texts.iter().any(|t| t == "New project name:"), "the question has gone: {texts:?}");
}

#[gpui_kit::test]
fn the_dialog_is_as_wide_as_its_buttons(cx: &mut TestAppContext) {
    let (window, _) = testing::open(cx, size(px(900.), px(420.)), |_, cx| cx.new(|_| Blank));
    let left = cx
        .update_window(window, |_, window, cx| {
            OptionDialog::new("Predefined payload lists").buttons(&["Cancel", "Choose a directory...", "Use the built-in lists"]).show(
                window,
                cx,
                |_, _| div().child("Lists").into_any_element(),
                |_, _, _| {},
            );
            window.render_frame(cx);
            let texts = gpui_kit::base::test_support::texts(window);
            ["Predefined payload lists", "Cancel"].map(|want| texts.iter().find(|t| t.text() == want).expect("shown").bounds().left())
        })
        .expect("the window is open");
    assert!(left[1] > left[0], "Cancel starts at {}, the title at {}", left[1], left[0]);
}

/// Opens a question with a tick box and `keys` pressed in it.
fn answer_after(cx: &mut TestAppContext, keys: &[&str]) -> Option<Option<usize>> {
    let (window, _) = testing::open(cx, size(px(640.), px(420.)), |_, cx| cx.new(|_| Blank));
    let got = Rc::new(Cell::new(None));
    let seen = got.clone();
    cx.update_window(window, |_, window, cx| {
        OptionDialog::new("Delete items").buttons(&["Cancel", "Delete"]).primary(1).show(
            window,
            cx,
            |_, _| rustsuite_ui::ui::check("again", "Do not ask again", false).on_change(|_, _, _| {}).into_any_element(),
            move |a, _, _| seen.set(Some(a)),
        );
    })
    .expect("open the dialog");
    for key in keys {
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| window.press(key, cx)).expect("press the key");
    }
    cx.run_until_parked();
    got.get()
}

#[gpui_kit::test]
fn the_keys_act_on_the_button_with_the_focus(cx: &mut TestAppContext) {
    assert_eq!(answer_after(cx, &["space"]), Some(Some(1)), "a dialog opens on its default button");
    assert_eq!(answer_after(cx, &["shift-tab", "enter"]), Some(Some(0)), "Cancel");
    assert_eq!(answer_after(cx, &["shift-tab", "shift-tab", "space"]), None, "the tick box");
    assert_eq!(answer_after(cx, &["shift-tab", "shift-tab", "enter"]), Some(Some(1)), "Enter on a tick box is the default button's");
    assert_eq!(answer_after(cx, &["tab", "enter"]), Some(None), "the close button closes");
}

#[gpui_kit::test]
fn a_dialog_opens_on_its_text_field(cx: &mut TestAppContext) {
    let (window, _) = testing::open(cx, size(px(640.), px(420.)), |_, cx| cx.new(|_| Blank));
    let field = cx
        .update_window(window, |_, window, cx| {
            let field = cx.new(|cx| rustsuite_ui::ui::field_state("", window, cx));
            let shown = field.clone();
            OptionDialog::new("Add").buttons(&["OK", "Cancel"]).show(
                window,
                cx,
                move |_, _| div().child(rustsuite_ui::ui::check("on", "Enabled", true).on_change(|_, _, _| {})).child(rustsuite_ui::ui::field(&shown)).into_any_element(),
                |_, _, _| {},
            );
            field
        })
        .expect("open the dialog");
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| window.input("host", cx)).expect("type");
    assert_eq!(field.read_with(cx, |f, _| f.value()), "host");
}
