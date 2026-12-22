//! What the startup dialog's choice, or a project named on the command line, does once the main
//! window is up.

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::{App, Window};
use rustsuite_core::core::{Debug, SuiteContext};
use rustsuite_core::ui::{Main, file_name};
use rustsuite_ui::ui::{self, DialogKind};

use super::project_startup_dialog::{Mode, StartupChoice};
use super::state_io::{in_background, opening, warn_damage};

pub fn start_chosen(ctx: &Arc<SuiteContext>, choice: StartupChoice, window: &mut Window, cx: &mut App) {
    Main::started(ctx);
    open_chosen(ctx, choice, window, cx);
}

/// It is opened, or created when it is not there yet.
pub fn open_project_from_arg(ctx: &Arc<SuiteContext>, file: PathBuf, window: &mut Window, cx: &mut App) {
    Debug::log(&format!("opening project from the command line: {}", file.display()));
    let mode = if file.exists() { Mode::Open } else { Mode::New };
    let project_name = file_name(&file);
    open_chosen(ctx, StartupChoice { mode, file: Some(file), project_name, trust_file: false }, window, cx);
}

fn open_chosen(ctx: &Arc<SuiteContext>, choice: StartupChoice, window: &mut Window, cx: &mut App) {
    let Some(file) = choice.file else { return };
    let (ctx, name) = (ctx.clone(), choice.project_name);
    match choice.mode {
        Mode::Temporary => {}
        Mode::New => in_background(
            window,
            cx,
            move || Main::create_chosen(&ctx, &file, Some(&name)),
            |r, window, cx| {
                let failure = match r {
                    Ok(Ok(())) => return,
                    Ok(Err(text)) => text,
                    Err(panic) => format!("Could not create the project file:\n{panic}"),
                };
                ui::message_dialog(window, cx, DialogKind::Error, Main::NEW_PROJECT_TITLE, failure);
            },
        ),
        Mode::Open => {
            let (trust, opened) = (choice.trust_file, ctx.clone());
            opening(&file, window, cx, move |file, done| Main::open_chosen(&ctx, file, Some(&name), trust, done), move |_, window, cx| warn_damage(&opened, window, cx));
        }
    }
}
