//! The project's name, the status line, autosave, Rename, Save copy, and closing the application.

use std::cell::RefCell;
use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use chrono::{Local, NaiveTime};
use gpui_kit::component::input::InputState;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rustsuite_core::core::SuiteContext;
use rustsuite_core::intruder::IntruderTool;
use rustsuite_core::issues::Issues;
use rustsuite_core::repeater::RepeaterTool;
use rustsuite_core::ui::{AutoBackup, ExitPrompt, Main, MessageActions, ProjectSizeDialog, RecentProjects, SaveOptions, StateIO, file_name};
use rustsuite_ui::file_chooser::FileChooser;
use rustsuite_ui::theme::check_icon;
use rustsuite_ui::ui::{self, DialogKind, OptionDialog, UiFont as _};

use super::exit_prompt;
use super::state_io::{confirm, confirm_or, in_background};

pub const NO_CONFIRM_CLOSE: &str = "suite.noConfirmClose";
pub const RENAME_TITLE: &str = "Rename project";
pub const COPY_TITLE: &str = "save copy";

pub const AUTOSAVE_INTERVAL: Duration = Duration::from_millis(30_000);

pub fn project_label(f: Option<&Path>) -> String {
    match f {
        None => "Temporary Project".to_string(),
        Some(f) => RecentProjects::base_name(f),
    }
}

pub fn window_title(ctx: &SuiteContext) -> String {
    format!("{} - {}", Main::title(), project_label(ctx.project_file().as_deref()))
}

type Sink = dyn Fn(SharedString, &mut App);

struct StatusSink(Rc<Sink>);

impl Global for StatusSink {}

pub fn set_status_sink(sink: impl Fn(SharedString, &mut App) + 'static, cx: &mut App) {
    cx.set_global(StatusSink(Rc::new(sink)));
}

/// Shown once the current update is over; `None` shows a blank.
pub fn set_status(s: Option<&str>, cx: &mut App) {
    let text = SharedString::from(s.unwrap_or(" ").to_string());
    cx.defer(move |cx| {
        if let Some(sink) = cx.try_global::<StatusSink>().map(|s| s.0.clone()) {
            sink(text, cx);
        }
    });
}

pub fn saved_status(time: NaiveTime, size: u64) -> String {
    format!("Project saved at {}, {} on disk", time.format("%H:%M:%S"), ProjectSizeDialog::human(i64::try_from(size).unwrap_or(i64::MAX)))
}

/// A session bound to a project file is written back when something changed, so a crash costs half
/// a minute at most.
pub fn start_autosave(ctx: &Arc<SuiteContext>, cx: &mut App) {
    let ctx = Arc::downgrade(ctx);
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(AUTOSAVE_INTERVAL).await;
            let Some(ctx) = ctx.upgrade() else { break };
            let (tx, rx) = async_channel::bounded(1);
            StateIO::autosave(
                &ctx,
                Some(Box::new(move |size| {
                    let _ = tx.try_send(size);
                })),
            );
            cx.spawn(async move |cx| {
                if let Ok(size) = rx.recv().await {
                    cx.update(|cx| set_status(Some(&saved_status(Local::now().time(), size)), cx));
                }
            })
            .detach();
        }
    })
    .detach();
}

pub fn rename_project(ctx: &Arc<SuiteContext>, window: &mut Window, cx: &mut App) {
    let Some(current) = ctx.project_file() else {
        ui::message_dialog(
            window,
            cx,
            DialogKind::Info,
            RENAME_TITLE,
            "This session has not been saved as a project. Use RustSuite > save state to save it to a file, then rename it.",
        );
        return;
    };
    let ctx = ctx.clone();
    input(window, cx, "New project name:", &RecentProjects::base_name(&current), move |name, window, cx| {
        if name.trim().is_empty() {
            return;
        }
        let mut name = name.trim().to_string();
        if !StateIO::is_project_name(&name) {
            name.push_str(StateIO::EXT);
        }
        // A name is always taken inside the project's folder.
        let target = current.with_file_name(name.trim_start_matches(['/', '\\']));
        if target == current {
            return;
        }
        if StateIO::name_taken(&current, &target) {
            let text = format!("A project called {} already exists.", file_name(&target));
            ui::message_dialog(window, cx, DialogKind::Warning, RENAME_TITLE, text);
            return;
        }
        in_background(
            window,
            cx,
            move || -> io::Result<()> {
                StateIO::rename(&ctx, &current, &target)?;
                RecentProjects::record(Some(&RecentProjects::base_name(&target)), Some(&target));
                ctx.alert("suite", &format!("Project renamed to {}", file_name(&target)));
                Ok(())
            },
            |r, window, cx| {
                let failure = match r {
                    Ok(Ok(())) => return,
                    Ok(Err(e)) => e.to_string(),
                    Err(panic) => panic,
                };
                ui::message_dialog(window, cx, DialogKind::Error, RENAME_TITLE, format!("Could not rename the project: {failure}"));
            },
        );
    });
}

fn input(window: &mut Window, cx: &mut App, prompt: &str, initial: &str, on_ok: impl FnOnce(String, &mut Window, &mut App) + 'static) {
    let state = cx.new(|cx| ui::field_state(initial, window, cx));
    let (body_state, focus_state) = (state.clone(), state.clone());
    let on_ok = RefCell::new(Some(on_ok));
    let prompt = SharedString::from(prompt.to_string());
    OptionDialog::new("Input").kind(DialogKind::Question).buttons(&["Cancel", "OK"]).default_button(1).show(
        window,
        cx,
        move |_, _| div().flex().flex_col().gap(px(6.)).child(ui::text(prompt.clone())).child(ui::field(&body_state).id("input-field")).into_any_element(),
        move |answer, window, cx| {
            if answer == Some(1)
                && let Some(f) = on_ok.borrow_mut().take()
            {
                let text = state.read(cx).value().to_string();
                f(text, window, cx);
            }
        },
    );
    // Once the dialog has taken the focus, hand it to the field with its text selected.
    window.defer(cx, move |window, cx| {
        focus_state.update(cx, |s: &mut InputState, cx| {
            s.focus(window, cx);
            s.select_all(window, cx);
        })
    });
}

pub struct CopyChoices {
    in_scope: bool,
    tools: Vec<(String, bool)>,
}

impl CopyChoices {
    pub fn new(ctx: &SuiteContext) -> Self {
        let mut seen = HashSet::new();
        let working = ctx.tools().iter().filter(|t| t.has_contents()).map(|t| t.name()).collect::<Vec<_>>();
        let tools = ctx.store().all().iter().map(|e| e.tool().to_string()).chain(working).filter(|t| seen.insert(t.clone())).map(|t| (t, true)).collect();
        CopyChoices { in_scope: false, tools }
    }

    pub fn apply(&self, opts: SaveOptions) -> SaveOptions {
        SaveOptions {
            in_scope_only: self.in_scope,
            tools: if self.tools.is_empty() { opts.tools } else { Some(self.tools.iter().filter(|(_, on)| *on).map(|(t, _)| t.clone()).collect()) },
            ..opts
        }
    }

    fn width(&self, cx: &App) -> f32 {
        let text = |t: &str| ui::text_width(&ui::sentence(t), ui::font_size(), false, cx).ceil();
        let check = |t: &str| check_icon::size() + 4. + text(t);
        let mut w = [text(LEAD), check(IN_SCOPE)].into_iter().fold(0., f32::max);
        if !self.tools.is_empty() {
            w = self.tools.iter().map(|(t, _)| 16. + check(shown_tool(t))).fold(w.max(text(TOOLS)), f32::max);
        }
        w + 8.
    }
}

const LEAD: &str = "Select the contents of the copy.";
const IN_SCOPE: &str = "Save in-scope items only";
const TOOLS: &str = "History from these tools:";

fn shown_tool(name: &str) -> &str {
    match name {
        MessageActions::AGENT => "AI Agent, with its chats",
        RepeaterTool::NAME => "repeater, with its tabs",
        IntruderTool::NAME => "intruder, with its tabs",
        Issues::TOOL => "issue, with its findings",
        name => name,
    }
}

impl Render for CopyChoices {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.weak_entity();
        let tick = move |f: fn(&mut CopyChoices, bool)| {
            let this = this.clone();
            move |on: bool, _: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |v, cx| {
                    f(v, on);
                    cx.notify();
                });
            }
        };
        let tools = self.tools.iter().enumerate().map(|(i, (t, on))| {
            let this = cx.weak_entity();
            ui::check(("copy-tool", i), shown_tool(t), *on).on_change(move |on, _, cx| {
                let _ = this.update(cx, |v, cx| {
                    v.tools[i].1 = on;
                    cx.notify();
                });
            })
        });
        div()
            .id("copy-choices")
            .flex()
            .flex_col()
            .items_start()
            .p(px(4.))
            .plain_font()
            .line_height(px(ui::font_height()))
            .child(ui::label(LEAD))
            .child(div().h(px(10.)))
            .child(ui::check("copy-in-scope", IN_SCOPE, self.in_scope).on_change(tick(|v, on| v.in_scope = on)))
            .when(!self.tools.is_empty(), |d| d.child(div().h(px(10.))).child(ui::label(TOOLS)).child(div().flex().flex_col().items_start().pt(px(2.)).pl(px(16.)).children(tools)))
    }
}

/// Write the current state to another file without rebinding the session to it. Choosing what the
/// copy keeps also makes it the way to shrink a project.
pub fn save_project_copy(ctx: &Arc<SuiteContext>, window: &mut Window, cx: &mut App) {
    let opts = SaveOptions::from_settings(ctx);
    let choices = cx.new(|_| CopyChoices::new(ctx));
    let button = |t: &str| ui::em(84.).max(rustsuite_ui::theme::flat_button::FlatButton::new("w", t.to_string()).natural_width(cx));
    let width = choices.read(cx).width(cx).max(button("Cancel") + 6. + button("Choose file..."));
    let body = choices.clone();
    let ctx = ctx.clone();
    let opts = RefCell::new(Some(opts));
    // The first option is drawn last.
    OptionDialog::new("Save copy").buttons(&["Cancel", "Choose file..."]).default_button(1).width(width + 32.).show(
        window,
        cx,
        move |_, _| body.clone().into_any_element(),
        move |answer, window, cx| {
            let Some(opts) = opts.borrow_mut().take() else { return };
            if answer != Some(1) {
                return;
            }
            let opts = choices.read(cx).apply(opts);
            choose_copy_file(ctx.clone(), opts, window, cx);
        },
    );
}

fn choose_copy_file(ctx: Arc<SuiteContext>, opts: SaveOptions, window: &mut Window, cx: &mut App) {
    let mut fc = FileChooser::new();
    fc.set_dialog_title(COPY_TITLE);
    fc.set_ask_to_replace(false);
    fc.set_selected_file(Some(match ctx.project_file() {
        Some(current) => current.with_file_name(format!("{}-copy{}", RecentProjects::base_name(&current), StateIO::EXT)),
        None => PathBuf::from(StateIO::default_project_file_name()),
    }));
    fc.show_save_dialog(window, cx, move |f, window, cx| {
        let Some(mut f) = f else { return };
        if !StateIO::is_project_name(&file_name(&f)) {
            f = f.with_file_name(format!("{}{}", file_name(&f), StateIO::EXT));
        }
        let exists = f.exists();
        let save = move |window: &mut Window, cx: &mut App| {
            in_background(
                window,
                cx,
                move || -> io::Result<()> {
                    StateIO::save_with(&ctx, &f, &opts)?;
                    let len = std::fs::metadata(&f).map(|m| m.len()).unwrap_or(0);
                    ctx.alert("suite", &format!("Copy saved to {}, {}", file_name(&f), ProjectSizeDialog::human(i64::try_from(len).unwrap_or(i64::MAX))));
                    Ok(())
                },
                |r, window, cx| {
                    let failure = match r {
                        Ok(Ok(())) => return,
                        Ok(Err(e)) => e.to_string(),
                        Err(panic) => panic,
                    };
                    ui::message_dialog(window, cx, DialogKind::Error, COPY_TITLE, format!("Could not save the copy: {failure}"));
                },
            );
        };
        if exists {
            confirm(window, cx, DialogKind::Question, COPY_TITLE, StateIO::OVERWRITE_QUESTION, save);
        } else {
            save(window, cx);
        }
    });
}

/// Ask first only when the project is in no file and the settings do not say never to ask.
pub fn confirm_exit(ctx: &Arc<SuiteContext>, window: &mut Window, cx: &mut App) {
    let unsaved = ctx.project_file().is_none() && ctx.has_contents();
    let risk = ExitPrompt::risk(unsaved);
    if risk.is_empty() || ctx.settings().get_bool(NO_CONFIRM_CLOSE, false) {
        exit_now(ctx, window, cx);
        return;
    }
    let ctx = ctx.clone();
    exit_prompt::ask_exit(window, cx, &risk, move |window, cx| exit_now(&ctx, window, cx));
}

/// A session bound to a project file is written to it on the way out; a failure asks whether to
/// exit anyway.
pub fn exit_now(ctx: &Arc<SuiteContext>, window: &mut Window, cx: &mut App) {
    let Some(project) = ctx.project_file() else {
        shut_down(ctx.clone(), cx);
        return;
    };
    let name = file_name(&project);
    set_status(Some(&format!("Saving project {name}...")), cx);
    let saving = ctx.clone();
    let ctx = ctx.clone();
    in_background(
        window,
        cx,
        move || StateIO::save_project(&saving),
        move |r, window, cx| {
            let failure = match r {
                Ok(Ok(_)) => return shut_down(ctx, cx),
                Ok(Err(e)) => e.to_string(),
                Err(panic) => panic,
            };
            let text = format!("Could not save the project to {name}:\n{failure}\n\nExit anyway and discard unsaved work?");
            confirm_or(window, cx, DialogKind::Warning, "Save project", &text, move |_, cx| shut_down(ctx, cx), |_, cx| set_status(Some(" "), cx));
        },
    );
}

fn shut_down(ctx: Arc<SuiteContext>, cx: &mut App) {
    let done = cx.background_executor().spawn(async move {
        ctx.each_tool("shut down", |t| t.shutdown());
        AutoBackup::on_clean_exit(&ctx);
    });
    cx.spawn(async move |cx| {
        done.await;
        cx.update(|cx| cx.quit());
    })
    .detach();
}
