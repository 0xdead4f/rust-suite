//! Save and restore state, the progress windows, and the dialog helpers the project flows share.

use std::cell::RefCell;
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::*;
use rustsuite_core::core::{Debug, SuiteContext};
use rustsuite_core::ui::{AutoBackup, ExitPrompt, RecentProjects, StateIO};
use rustsuite_ui::file_chooser::FileChooser;
use rustsuite_ui::theme::palette;
use rustsuite_ui::ui::{self, DialogKind, OptionDialog, UiFont as _};
use rustsuite_ui::{bridge, windows};

/// The session is then bound to the file, so later saves reuse it.
pub fn save_dialog(ctx: &Arc<SuiteContext>, window: &mut Window, cx: &mut App) {
    let mut fc = FileChooser::new();
    fc.set_dialog_title(StateIO::SAVE_TITLE);
    fc.set_selected_file(Some(StateIO::save_dialog_file(ctx)));
    fc.set_ask_to_replace(false);
    let ctx = ctx.clone();
    fc.show_save_dialog(window, cx, move |chosen, window, cx| {
        let Some(chosen) = chosen else { return };
        let exists = StateIO::with_extension(&chosen).exists();
        let save = move |window: &mut Window, cx: &mut App| {
            in_background(
                window,
                cx,
                move || StateIO::save_chosen(&ctx, &chosen),
                |r, window, cx| {
                    let failure = match r {
                        Ok(Ok(_)) => return,
                        Ok(Err(text)) => text,
                        Err(panic) => StateIO::error_text(&io::Error::other(panic)),
                    };
                    ui::message_dialog(window, cx, DialogKind::Error, StateIO::ERROR_TITLE, failure);
                },
            );
        };
        if exists {
            confirm(window, cx, DialogKind::Question, StateIO::CONFIRM_TITLE, StateIO::OVERWRITE_QUESTION, save);
        } else {
            save(window, cx);
        }
    });
}

/// The file chosen takes the place of the open project, which is saved to its own file first.
pub fn restore_dialog(ctx: &Arc<SuiteContext>, window: &mut Window, cx: &mut App) {
    let mut fc = FileChooser::new();
    fc.set_dialog_title(StateIO::RESTORE_TITLE);
    let ctx = ctx.clone();
    fc.show_open_dialog(window, cx, move |file, window, cx| {
        let Some(file) = file else { return };
        let lost = ExitPrompt::risk(ctx.project_file().is_none() && ctx.has_contents());
        let open = move |window: &mut Window, cx: &mut App| {
            let (c, f) = (ctx.clone(), file.clone());
            restore_async(&ctx, &file, window, cx, move |n, window, cx| {
                RecentProjects::record(None, Some(&f));
                let text = StateIO::restored(&c, n, &f);
                ui::message_dialog(window, cx, DialogKind::Info, StateIO::RESTORE_TITLE, text);
                warn_damage(&c, window, cx);
            });
        };
        if lost.is_empty() {
            open(window, cx);
        } else {
            confirm(window, cx, DialogKind::Warning, StateIO::RESTORE_TITLE, &format!("{lost}\n\nOpen the other project anyway?"), open);
        }
    });
}

/// The history of the file chosen is added to the open project.
pub fn import_dialog(ctx: &Arc<SuiteContext>, window: &mut Window, cx: &mut App) {
    let mut fc = FileChooser::new();
    fc.set_dialog_title(StateIO::IMPORT_TITLE);
    let ctx = ctx.clone();
    fc.show_open_dialog(window, cx, move |file, window, cx| {
        let Some(file) = file else { return };
        let (c, f) = (ctx.clone(), file.clone());
        opening(
            &file,
            window,
            cx,
            move |file, done| StateIO::import_async(&ctx, file, done).map(drop),
            move |added, window, cx| {
                let text = StateIO::imported(&c, added, &f);
                ui::message_dialog(window, cx, DialogKind::Info, StateIO::IMPORT_TITLE, text);
            },
        );
    });
}

/// Say so when the project just opened has damaged records.
pub(crate) fn warn_damage(ctx: &SuiteContext, window: &mut Window, cx: &mut App) {
    if let Some(text) = ctx.store().disk_store().and_then(|s| StateIO::damage(&s)) {
        ui::message_dialog(window, cx, DialogKind::Warning, StateIO::OPENING_TITLE, text);
    }
}

/// Open `file` on a thread of its own behind a progress window. `on_done` gets the number of
/// history items; a failure is shown in `window` instead.
pub fn restore_async(ctx: &Arc<SuiteContext>, file: &Path, window: &mut Window, cx: &mut App, on_done: impl FnOnce(usize, &mut Window, &mut App) + 'static) {
    let ctx = ctx.clone();
    opening(file, window, cx, move |file, done| StateIO::restore_async(&ctx, file, done).map(drop), on_done);
}

/// Show the progress window until the thread `start` starts has handed its result to the callback.
pub(crate) fn opening<T: Send + 'static>(
    file: &Path,
    window: &mut Window,
    cx: &mut App,
    start: impl FnOnce(&Path, Box<dyn FnOnce(io::Result<T>) + Send>) -> io::Result<()>,
    on_done: impl FnOnce(T, &mut Window, &mut App) + 'static,
) {
    let progress = progress_window(StateIO::OPENING_TITLE, &StateIO::reading_text(file), 380., false, Some(window), cx);
    let (tx, rx) = async_channel::bounded(1);
    let started = start(
        file,
        Box::new(move |r| {
            let _ = tx.try_send(r);
        }),
    );
    let parent = window.window_handle();
    cx.spawn(async move |cx| {
        let r = match started {
            Ok(()) => rx.recv().await.ok(),
            Err(e) => Some(Err(e)),
        };
        cx.update(|cx| {
            close(progress, cx);
            let Some(r) = r else { return };
            let _ = parent.update(cx, |_, window, cx| match r {
                Ok(n) => on_done(n, window, cx),
                Err(e) => ui::message_dialog(window, cx, DialogKind::Error, StateIO::ERROR_TITLE, StateIO::error_text(&e)),
            });
        });
    })
    .detach();
}

pub struct ProgressView {
    text: SharedString,
}

impl Render for ProgressView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = palette();
        div()
            .id("progress")
            .test_support()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .pt(px(16.))
            .pl(px(20.))
            .pb(px(16.))
            .pr(px(20.))
            .bg(p.bg)
            .plain_font()
            .line_height(px(ui::font_height()))
            .child(ui::label(&self.text))
            .child(busy_bar())
    }
}

pub fn busy_bar() -> impl IntoElement {
    let p = palette();
    div().flex_none().w_full().h(px(12.)).relative().overflow_hidden().bg(p.surface_2).child(div().absolute().top_0().bottom_0().w(relative(1. / 6.)).bg(p.accent).with_animation(
        "busy-box",
        Animation::new(Duration::from_millis(3000)).repeat(),
        |el, t| el.left(relative((if t <= 0.5 { 2. * t } else { 2. - 2. * t }) * 5. / 6.)),
    ))
}

/// At least `min_w` wide, placed on `near` or the main window. One that is not `closable` ignores
/// its close box.
pub fn progress_window(title: &str, text: &str, min_w: f32, closable: bool, near: Option<&Window>, cx: &mut App) -> Option<AnyWindowHandle> {
    let text = ui::sentence(text);
    // The bar asks for 146px.
    let w = (ui::text_width(&text, ui::font_size(), false, cx).ceil().max(146.) + 40.).max(min_w);
    let h = 16. + ui::font_height() + 8. + 12. + 16.;
    let text = SharedString::from(text);
    let opened = windows::open(SharedString::from(title.to_string()), size(px(w), px(h)), near, cx, move |window, cx| {
        if !closable {
            windows::on_close(window, cx, |_, _| false);
        }
        cx.new(|_| ProgressView { text })
    });
    opened.ok().map(|(handle, _)| handle)
}

fn close(window: Option<AnyWindowHandle>, cx: &mut App) {
    if let Some(w) = window {
        let _ = w.update(cx, |_, window, _| window.remove_window());
    }
}

/// The backup thread calls this, so the window opens and closes through the UI thread.
pub(crate) fn install_backup_progress() {
    AutoBackup::set_progress_window(Some(Arc::new(|title: &str, text: &str| {
        let shown: Arc<parking_lot::Mutex<Option<AnyWindowHandle>>> = Arc::default();
        let (title, text, opened) = (title.to_string(), text.to_string(), shown.clone());
        bridge::invoke_later(move |cx| {
            let handle = progress_window(&title, &text, 0., true, None, cx);
            *opened.lock() = handle;
        });
        Box::new(move || {
            bridge::invoke_later(move |cx| {
                let handle = shown.lock().take();
                close(handle, cx);
            });
        }) as Box<dyn FnOnce() + Send>
    })));
}

pub fn confirm(window: &mut Window, cx: &mut App, kind: DialogKind, title: &str, text: &str, on_yes: impl FnOnce(&mut Window, &mut App) + 'static) {
    confirm_or(window, cx, kind, title, text, on_yes, |_, _| {});
}

/// `on_no` runs on any other answer, No or the dialog closed.
pub fn confirm_or(
    window: &mut Window,
    cx: &mut App,
    kind: DialogKind,
    title: &str,
    text: &str,
    on_yes: impl FnOnce(&mut Window, &mut App) + 'static,
    on_no: impl FnOnce(&mut Window, &mut App) + 'static,
) {
    let answers = RefCell::new(Some((on_yes, on_no)));
    let text = text.to_string();
    OptionDialog::new(title.to_string()).kind(kind).buttons(&["No", "Yes"]).default_button(1).show(
        window,
        cx,
        move |_, _| lines(&text),
        move |answer, window, cx| {
            if let Some((yes, no)) = answers.borrow_mut().take() {
                if answer == Some(1) { yes(window, cx) } else { no(window, cx) }
            }
        },
    );
}

/// A label per line; an empty line between two is a gap.
pub fn lines(text: &str) -> AnyElement {
    let parts: Vec<&str> = text.split('\n').collect();
    let last = parts.len() - 1;
    div()
        .flex()
        .flex_col()
        .line_height(px(ui::font_height()))
        .children(parts.into_iter().enumerate().filter_map(|(i, l)| match (l.is_empty(), i == last) {
            (false, _) => Some(div().child(ui::text(l.to_string()))),
            (true, false) => Some(div().h(px(ui::font_size() + 2.))),
            (true, true) => None,
        }))
        .into_any_element()
}

/// Run `work` off the UI thread, then `then` in `window` with its result or the text of its panic.
pub(crate) fn in_background<R: Send + 'static>(
    window: &mut Window,
    cx: &mut App,
    work: impl FnOnce() -> R + Send + 'static,
    then: impl FnOnce(Result<R, String>, &mut Window, &mut App) + 'static,
) {
    let task = cx.background_executor().spawn(async move { Debug::catch(work).map_err(|p| panic_text(&*p)) });
    window
        .spawn(cx, async move |cx| {
            let r = task.await;
            let _ = cx.update(|window, cx| then(r, window, cx));
        })
        .detach();
}

pub(crate) fn panic_text(p: &(dyn std::any::Any + Send)) -> String {
    p.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| p.downcast_ref::<String>().cloned()).unwrap_or_else(|| "panic".to_string())
}
