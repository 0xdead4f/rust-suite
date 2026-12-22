//! The site map's "Save items" dialog.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::*;
use rustsuite_core::core::LogEntry;
use rustsuite_core::target::SaveItems;
use rustsuite_ui::file_chooser::FileChooser;
use rustsuite_ui::options_page;
use rustsuite_ui::ui::{self, DialogKind};

pub fn save_items_dialog(entries: Vec<Arc<LogEntry>>, window: &mut Window, cx: &mut App) {
    if entries.is_empty() {
        ui::message_dialog(window, cx, DialogKind::Info, SaveItems::SAVE_ITEMS_TITLE, SaveItems::NO_ITEMS);
        return;
    }
    let base64 = Rc::new(Cell::new(false));
    let mut chooser = FileChooser::new();
    chooser.set_dialog_title(SaveItems::SAVE_ITEMS_CHOOSER);
    chooser.set_selected_file(Some(PathBuf::from(SaveItems::ITEMS_FILE)));
    let tick = base64.clone();
    chooser.set_accessory(Some(options_page::build(move |_, _| {
        let tick = tick.clone();
        ui::check("save-items-base64", SaveItems::BASE64_CHECK, tick.get()).on_change(move |on, window, _| {
            tick.set(on);
            window.refresh();
        })
    })));
    chooser.show_save_dialog(window, cx, move |path, window, cx| {
        let Some(path) = path else { return };
        let (b64, owner) = (base64.get(), window.window_handle());
        cx.spawn(async move |cx| {
            let saved = cx.background_executor().spawn(async move { SaveItems::save_items(&path, &entries, b64) }).await;
            let _ = owner.update(cx, move |_, window, cx| match saved {
                Ok(m) => ui::message_dialog(window, cx, DialogKind::Info, SaveItems::SAVE_ITEMS_TITLE, m),
                Err(m) => ui::message_dialog(window, cx, DialogKind::Error, SaveItems::SAVE_ITEMS_TITLE, m),
            });
        })
        .detach();
    });
}
