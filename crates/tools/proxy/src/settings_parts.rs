//! What the Proxy's settings panels share: what the buttons beside a table do, and work off the UI thread.

use std::sync::Arc;

use gpui_kit::component::table::TableState;
use gpui_kit::*;
use parking_lot::RwLock;
use rustsuite_core::core::Settings;
pub(crate) use rustsuite_core::core::SettingsWatch as Watch;
use rustsuite_ui::bridge::Poster;
pub(crate) use rustsuite_ui::settings::rows_table::{Cell, Rows, reselect, selected, table};
use rustsuite_ui::theme::flat_button::FlatButton;
use rustsuite_ui::ui;

/// The insets of an in-window dialog, added to the content's own width.
pub(crate) const DIALOG_INSETS: f32 = 32.0;

pub(crate) fn remove_selected<T>(table: &Entity<TableState<Rows>>, rules: &RwLock<Vec<T>>, cx: &mut App) {
    let Some(i) = selected(table, cx) else { return };
    {
        let mut rules = rules.write();
        if i >= rules.len() {
            return;
        }
        rules.remove(i);
    }
    reselect(table, None, cx);
}

pub(crate) fn move_selected<T>(table: &Entity<TableState<Rows>>, rules: &RwLock<Vec<T>>, delta: isize, cx: &mut App) {
    let Some(i) = selected(table, cx) else { return };
    let to = {
        let mut rules = rules.write();
        let Some(to) = i.checked_add_signed(delta).filter(|&to| to < rules.len()) else { return };
        rules.swap(i, to);
        to
    };
    reselect(table, Some(to), cx);
}

pub(crate) fn sized_column(buttons: Vec<FlatButton>, texts: &[&str], cx: &App) -> Div {
    let w = ui::sized_alike(87.0, texts, true, cx);
    ui::button_column(buttons.into_iter().map(|b| b.w(px(w)).h(px(ui::tall(22.)))).collect())
}

/// Runs core work (sockets, files, keys) off the UI thread, then `then` with its result on it.
pub(crate) fn off_thread<R: Send + 'static>(window: &Window, cx: &mut App, work: impl FnOnce() -> R + Send + 'static, then: impl FnOnce(R, &mut Window, &mut App) + 'static) {
    let task = cx.background_spawn(async move { work() });
    window
        .spawn(cx, async move |cx| {
            let r = task.await;
            cx.update(|window, cx| then(r, window, cx)).ok();
        })
        .detach();
}

pub(crate) fn watch(settings: &Arc<Settings>, keys: &'static [&'static str], poster: Poster<&'static str>) -> Watch {
    settings.watch(move |k| {
        if let Some(key) = keys.iter().find(|key| **key == k) {
            poster.post(key);
        }
    })
}
