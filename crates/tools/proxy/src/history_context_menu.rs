//! The right-click menu of a history table, and the hotkeys that reach its items.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::table::{TableDelegate, TableState};
use gpui_kit::*;
use rustsuite_core::core::{LogEntry, SuiteContext};
use rustsuite_core::proxy::{HIGHLIGHTS, HistoryContextMenu as Logic, HistoryMenuAction, HistoryMenuEntry, HistoryMenuItem, HistoryModel, Swatch};
use rustsuite_core::ui::{HotkeyFocus, HotkeyMenuItem, HotkeyMenuSupplier, Hotkeys, HotkeysAction, MessageActions, Unbuilt};
use rustsuite_ui::file_chooser::FileChooser;
use rustsuite_ui::message_editor::{clip, key_stroke_text, keyed_row, open_response_in_browser};
use rustsuite_ui::theme::{self, palette};
use rustsuite_ui::ui::{self, DialogKind, OptionDialog, UiFont as _};
use rustsuite_ui::windows;

use crate::history_model::HistoryTable;

pub trait HistoryTableRows: TableDelegate {
    fn selected_rows(&self) -> Vec<usize>;
    fn select_row(&mut self, row: usize);
}

type Refresh = Rc<dyn Fn(&mut App)>;
/// Carries out a chosen item for the entries the menu was built for.
type Run = Rc<dyn Fn(HistoryMenuAction, &mut Window, &mut App)>;
type EntryAt<D> = Rc<dyn Fn(&D, usize) -> Option<Arc<LogEntry>>>;

#[derive(Clone)]
pub struct HistoryContextMenu {
    ctx: Arc<SuiteContext>,
    model: Option<Arc<HistoryModel>>,
}

impl HistoryContextMenu {
    pub fn new(ctx: &Arc<SuiteContext>, model: &Arc<HistoryModel>) -> Self {
        HistoryContextMenu { ctx: ctx.clone(), model: Some(model.clone()) }
    }

    /// For a table over rows of its own: without the items that need the history model.
    pub fn with_resolver(ctx: &Arc<SuiteContext>) -> Self {
        HistoryContextMenu { ctx: ctx.clone(), model: None }
    }

    /// Call it in each render. `entry_at` gives the entry at a view row of `table`.
    pub fn install<D: HistoryTableRows>(
        &self,
        element: Stateful<Div>,
        table: &Entity<TableState<D>>,
        entry_at: impl Fn(&D, usize) -> Option<Arc<LogEntry>> + 'static,
    ) -> impl IntoElement {
        let entry_at: EntryAt<D> = Rc::new(entry_at);
        let refresh = self.refresh_of(table);
        let (me, keys_table, keys_at, keys_refresh) = (self.clone(), table.clone(), entry_at.clone(), refresh.clone());
        let me_menu = self.clone();
        let table = table.clone();
        element
            .on_key_down(move |e: &KeyDownEvent, window, cx| {
                let Some(action) = bound_action(e, &me.ctx) else { return };
                let sel = selected(&keys_table, &*keys_at, cx);
                let entries = Logic::entries(&me.ctx, &sel, me.model.is_some(), me.model.is_some());
                let chosen = Rc::new(RefCell::new(None));
                if !Hotkeys::perform(action, Some(&Focus { entries: &entries, chosen: chosen.clone() }), None) {
                    return;
                }
                let Some(action) = chosen.take() else { return };
                cx.stop_propagation();
                me.run(action, &sel, keys_refresh.clone(), window, cx);
            })
            .context_menu(move |menu, window, cx| {
                table.update(cx, |t, cx| {
                    let Some(row) = t.right_clicked_row() else { return };
                    // The selection shows the row, so gpui-component's right-click outline is cleared.
                    t.set_right_clicked_row(None, cx);
                    let d = t.delegate_mut();
                    if row < d.rows_count(cx) && !d.selected_rows().contains(&row) {
                        d.select_row(row);
                    }
                    cx.notify();
                });
                let sel = selected(&table, &*entry_at, cx);
                let entries = Logic::entries(&me_menu.ctx, &sel, me_menu.model.is_some(), me_menu.model.is_some());
                let (me, refresh) = (me_menu.clone(), refresh.clone());
                let run: Run = Rc::new(move |action, window, cx| me.run(action, &sel, refresh.clone(), window, cx));
                // gpui-component's menus stop at half the window otherwise.
                let menu = menu.max_h(window.viewport_size().height);
                fill(menu, &entries, &run, window, cx)
            })
    }

    fn refresh_of<D: HistoryTableRows>(&self, table: &Entity<TableState<D>>) -> Refresh {
        let (model, table) = (self.model.clone(), table.downgrade());
        Rc::new(move |cx| match &model {
            Some(m) => m.fire_data_changed(),
            None => {
                let _ = table.update(cx, |_, cx| cx.notify());
            }
        })
    }

    fn run(&self, action: HistoryMenuAction, sel: &[Arc<LogEntry>], refresh: Refresh, window: &mut Window, cx: &mut App) {
        use HistoryMenuAction as A;
        let Some(first) = sel.first().cloned() else { return };
        let ctx = &self.ctx;
        match action {
            A::RemoveFromScope => Logic::remove_from_scope(ctx, &first),
            A::AddToScope => Logic::add_to_scope(ctx, sel),
            A::SendTo { tool } => MessageActions::send_entries(ctx, &tool, sel),
            A::OpenResponseInBrowser => open_response_in_browser(Some(first.service()), first.request().as_deref(), first.response().as_deref(), window, cx),
            A::OpenInBrowser => open_in_browser(&first.url(), window, cx),
            A::NewHistoryWindow => {
                if let Some(m) = &self.model {
                    new_history_window(m.clone(), window, cx);
                }
            }
            A::AddNotes => {
                let ctx = ctx.clone();
                ui::input_dialog_with(window, cx, "Input", "Notes:", &first.notes(), move |text, _, cx| {
                    Logic::set_notes(&ctx, &first, text.as_str());
                    refresh(cx);
                })
            }
            A::Highlight(name) => {
                Logic::highlight(ctx, sel, name);
                refresh(cx);
            }
            A::Delete => {
                if let Some(m) = &self.model {
                    m.remove(sel);
                }
            }
            A::ClearHistory => {
                if let Some(m) = &self.model {
                    clear_history(m.clone(), window, cx);
                }
            }
            A::CopyUrls => clip(&Logic::urls(sel), cx),
            A::CopyCurl => clip(&Logic::curl(&first), cx),
            A::CopyLinks => clip(&Logic::links(&first), cx),
            A::SaveItem => save_item(first, window, cx),
            A::AddToSiteMap => Logic::add_to_site_map(ctx, sel),
            A::Documentation => cx.open_url(Unbuilt::PROJECT_URL),
        }
    }
}

fn selected<D: HistoryTableRows>(table: &Entity<TableState<D>>, entry_at: &dyn Fn(&D, usize) -> Option<Arc<LogEntry>>, cx: &App) -> Vec<Arc<LogEntry>> {
    let d = table.read(cx).delegate();
    d.selected_rows().into_iter().filter_map(|r| entry_at(d, r)).collect()
}

fn bound_action(e: &KeyDownEvent, ctx: &SuiteContext) -> Option<&'static HotkeysAction> {
    Hotkeys::bound(Some(&**ctx.settings()), &Hotkeys::text(&ui::key_press(&e.keystroke)?)?)
}

struct Focus<'a> {
    entries: &'a [HistoryMenuEntry],
    chosen: Rc<RefCell<Option<HistoryMenuAction>>>,
}

impl HotkeyFocus for Focus<'_> {
    fn menus(&self) -> Vec<HotkeyMenuSupplier<'_>> {
        vec![Box::new(|| Some(hotkey_items(self.entries, &self.chosen)))]
    }
}

fn hotkey_items(entries: &[HistoryMenuEntry], chosen: &Rc<RefCell<Option<HistoryMenuAction>>>) -> Vec<HotkeyMenuItem> {
    entries
        .iter()
        .filter_map(|e| match e {
            HistoryMenuEntry::Item(item) => {
                let (action, chosen) = (item.action.clone(), chosen.clone());
                Some(HotkeyMenuItem::item(&item.label, move || *chosen.borrow_mut() = Some(action.clone())))
            }
            HistoryMenuEntry::Submenu { label, entries } => Some(HotkeyMenuItem::menu(label, hotkey_items(entries, chosen))),
            HistoryMenuEntry::Heading(_) | HistoryMenuEntry::Separator => None,
        })
        .collect()
}

fn fill(mut menu: PopupMenu, entries: &[HistoryMenuEntry], run: &Run, window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
    for entry in entries {
        menu = match entry {
            HistoryMenuEntry::Heading(text) => {
                let text = SharedString::from(text.clone());
                menu.item(PopupMenuItem::element(move |_, _| div().py(px(3.)).bold_font().text_color(palette().text).child(ui::text(text.clone()))).disabled(true))
            }
            HistoryMenuEntry::Separator => menu.separator(),
            HistoryMenuEntry::Item(item) => {
                let (run, action) = (run.clone(), item.action.clone());
                menu.item(row(item).on_click(move |_, window, cx| run(action.clone(), window, cx)))
            }
            HistoryMenuEntry::Submenu { label, entries } => {
                let (entries, run) = (entries.clone(), run.clone());
                menu.submenu(label.clone(), window, cx, move |m, window, cx| fill(m, &entries, &run, window, cx))
            }
        };
    }
    menu
}

fn row(item: &HistoryMenuItem) -> PopupMenuItem {
    let label = SharedString::from(item.label.clone());
    if let Some(swatch) = item.swatch {
        return PopupMenuItem::element(move |_, _| swatch_row(swatch, label.clone()));
    }
    keyed_row(label, item.accel.as_deref().and_then(Hotkeys::key_stroke).and_then(|ks| key_stroke_text(&ks)))
}

fn swatch_row(swatch: Swatch, label: SharedString) -> Div {
    let p = palette();
    let row = div().flex().flex_1().items_center().h(rems(1.625)).mx(rems(-0.5)).px(rems(0.5)).text_color(p.text).hover(|s| s.bg(p.accent_light)).child(ui::text(label));
    match swatch {
        Swatch::Dashed => row.border_1().border_dashed().border_color(p.border),
        Swatch::Colour(c) => row.bg(colour(c)),
    }
}

fn colour(hex: &str) -> Hsla {
    theme::hex(u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0))
}

/// The fill of a highlighted item's row, which takes black text in every theme.
pub fn tint(e: &LogEntry) -> Option<Hsla> {
    let name = e.highlight();
    HIGHLIGHTS.iter().find(|(_, n)| *n == name)?.0.map(colour)
}

/// An address that does not parse is copied to the clipboard instead, and a message says so.
fn open_in_browser(url: &str, window: &mut Window, cx: &mut App) {
    if let Some(url) = MessageActions::browsable(url) {
        cx.open_url(&url);
        return;
    }
    clip(url, cx);
    ui::message_dialog(window, cx, DialogKind::Info, "Open in browser", "Could not open a browser. The URL has been copied to the clipboard.");
}

/// Clears the table's rows, not the store.
fn clear_history(model: Arc<HistoryModel>, window: &mut Window, cx: &mut App) {
    OptionDialog::new("Clear history").kind(DialogKind::Warning).buttons(&["Cancel", "OK"]).primary(1).show(
        window,
        cx,
        |_, _| ui::text("Clear the entire history?").into_any_element(),
        move |answer, _, _| {
            if answer == Some(1) {
                model.clear();
            }
        },
    );
}

fn new_history_window(model: Arc<HistoryModel>, window: &mut Window, cx: &mut App) {
    let _ = windows::open("Proxy history", size(px(1000.), px(600.)), Some(window), cx, move |window, cx| cx.new(|cx| HistoryTable::plain(&model, window, cx)));
}

fn save_item(e: Arc<LogEntry>, window: &mut Window, cx: &mut App) {
    let mut chooser = FileChooser::new();
    chooser.set_selected_file(Some(PathBuf::from(format!("item-{}.txt", e.number()))));
    chooser.show_save_dialog(window, cx, move |path, window, cx| {
        let Some(path) = path else { return };
        let owner = window.window_handle();
        cx.spawn(async move |cx| {
            let saved = cx.background_executor().spawn(async move { Logic::save_item(&e, &path) }).await;
            if let Err(msg) = saved {
                let _ = owner.update(cx, move |_, window, cx| ui::message_dialog(window, cx, DialogKind::Info, "Message", format!("Could not save: {msg}")));
            }
        })
        .detach();
    });
}
