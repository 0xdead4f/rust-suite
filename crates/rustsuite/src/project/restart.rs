//! The question before a change that needs the application started again.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::{App, Window};
use rustsuite_core::core::SuiteContext;
use rustsuite_core::ui::{Restart, StateIO, file_name};
use rustsuite_ui::ui::DialogKind;

use super::exit_prompt;
use super::state_io::{confirm_or, in_background};

/// Agreed to, the project is saved and `apply` stores the setting and starts the application again;
/// refused, `refused` puts the control back. A failed save is asked about first.
pub fn ask(
    window: &mut Window,
    cx: &mut App,
    ctx: &Arc<SuiteContext>,
    change: &str,
    apply: impl FnOnce(&mut Window, &mut App) + 'static,
    refused: impl FnOnce(&mut Window, &mut App) + 'static,
) {
    let question = Restart::question(ctx, change);
    let name = ctx.project_file().map(|f| file_name(&f)).unwrap_or_default();
    let ctx = ctx.clone();
    let answers = Rc::new(Cell::new(Some((apply, refused))));
    let no = answers.clone();
    exit_prompt::ask(
        window,
        cx,
        question,
        move |window, cx| {
            in_background(
                window,
                cx,
                move || StateIO::save_project(&ctx),
                move |r, window, cx| {
                    let Some((apply, refused)) = answers.take() else { return };
                    let failure = match r {
                        Ok(Ok(_)) => return apply(window, cx),
                        Ok(Err(e)) => e.to_string(),
                        Err(panic) => panic,
                    };
                    let text = format!("Could not save the project to {name}:\n{failure}\n\nRestart anyway and discard unsaved work?");
                    confirm_or(window, cx, DialogKind::Warning, "Save project", &text, apply, refused);
                },
            )
        },
        move |window, cx| {
            if let Some((_, refused)) = no.take() {
                refused(window, cx);
            }
        },
    );
}
