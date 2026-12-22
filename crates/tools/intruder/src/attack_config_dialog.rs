//! The question asked when an attack starts with a configuration that has problems.

use gpui_kit::*;
use rustsuite_ui::notice_dialog::{Kind, NoticeDialog};

/// `then` is told true to start the attack regardless, false to go back.
pub fn ignore(errors: &[String], window: &mut Window, cx: &mut App, then: impl Fn(bool, &mut Window, &mut App) + 'static) {
    let items: Vec<&str> = errors.iter().map(String::as_str).collect();
    NoticeDialog::new(Kind::Error, "Intruder attack configuration", "There are issues with your attack configuration.")
        .list(Some("Errors"), &items)
        .buttons(&["Ignore", "Go back"])
        .primary(1)
        .show(window, cx, move |answer, window, cx| then(answer.button == Some(0), window, cx));
}
