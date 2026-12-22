//! The configuration library's picker. The store is [`LibraryDialog`] in `rustsuite-core`.

use std::rc::Rc;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::table::{Column, DataTable, TableDelegate, TableEvent, TableState};
use gpui_kit::component::{Selectable as _, WindowExt as _};
use gpui_kit::*;
pub use rustsuite_core::ui::LibraryDialog;

use crate::glyphs;
use crate::theme::flat_button::FlatButton;
use crate::theme::{flat_table, palette};
use crate::ui::{self, DialogKind};

pub fn write(kind: &str, name: &str, text: &str, window: &mut Window, cx: &mut App) {
    if let Err(msg) = LibraryDialog::write(kind, name, text) {
        ui::message_dialog(window, cx, DialogKind::Error, LibraryDialog::SAVE_TITLE, msg);
    }
}

type Chosen = Rc<dyn Fn(String, &mut Window, &mut App)>;

/// `done` gets the name chosen; nothing is told on Close.
pub fn pick(window: &mut Window, cx: &mut App, kind: &str, title: &str, done: impl Fn(String, &mut Window, &mut App) + 'static) {
    let done: Chosen = Rc::new(done);
    let picker = cx.new(|cx| LibraryPicker::new(kind, done.clone(), window, cx));
    let title = SharedString::from(title.to_string());
    window.open_dialog(cx, move |dialog, _, _| {
        let select = {
            let (picker, done) = (picker.clone(), done.clone());
            ui::primary_button("library-select", "Select", Some("use the selected item")).on_click(move |_, window, cx| {
                if let Some(name) = picker.read(cx).selected_name(cx) {
                    window.close_dialog(cx);
                    done(name, window, cx);
                }
            })
        };
        let close = ui::button("library-close", "Close").on_click(|_, window, cx| window.close_dialog(cx));
        dialog
            .title(title.clone())
            // 700px of table inside the dialog's 16px padding.
            .w(px(700.0 + 32.0))
            .bg(palette().bg)
            .overlay_closable(false)
            .child(div().flex().flex_col().child(picker.clone()).child(div().flex().justify_end().gap(px(6.)).pt(px(10.)).child(select).child(close)))
    });
}

pub struct LibraryRows {
    rows: Vec<[String; 3]>,
    columns: Vec<Column>,
    selected: Option<usize>,
}

impl flat_table::Selects for LibraryRows {
    fn set_selected(&mut self, row: Option<usize>) {
        self.selected = row;
    }
}

impl TableDelegate for LibraryRows {
    fn columns_count(&self, _: &App) -> usize {
        self.columns.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        self.columns[col_ix].clone()
    }

    fn render_th(&mut self, col_ix: usize, _: &mut Window, _: &mut Context<TableState<Self>>) -> impl IntoElement {
        flat_table::th(("th", col_ix), self.columns[col_ix].name.clone(), None)
    }

    fn render_tr(&mut self, row_ix: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> Stateful<Div> {
        flat_table::tr(("item", row_ix), row_ix, (self.selected == Some(row_ix)).then(ui::selection), cx)
    }

    fn render_td(&mut self, row_ix: usize, col_ix: usize, _: &mut Window, _: &mut Context<TableState<Self>>) -> impl IntoElement {
        flat_table::text_cell(self.rows.get(row_ix).map(|r| r[col_ix].clone()).unwrap_or_default())
    }
}

pub struct LibraryPicker {
    kind: String,
    custom: bool,
    search: Entity<InputState>,
    table: Entity<TableState<LibraryRows>>,
    generation: u64,
    done: Chosen,
}

impl LibraryPicker {
    fn new(kind: &str, done: Chosen, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        cx.subscribe(&search, |this, _, e: &InputEvent, cx| {
            if let InputEvent::Change = e {
                this.reload(cx);
            }
        })
        .detach();
        let columns = LibraryDialog::COLUMNS.iter().enumerate().map(|(i, n)| flat_table::column(*n, n, i == 0).width(px(75.))).collect();
        let table = cx.new(|cx| TableState::new(LibraryRows { rows: Vec::new(), columns, selected: None }, window, cx));
        flat_table::follow_selection(&table, cx);
        cx.subscribe_in(&table, window, |this: &mut LibraryPicker, table, e: &TableEvent, window, cx| {
            if let TableEvent::DoubleClickedRow(ix) = e
                && let Some(name) = table.read(cx).delegate().rows.get(*ix).map(|r| r[0].clone())
            {
                let done = this.done.clone();
                window.close_dialog(cx);
                done(name, window, cx);
            }
        })
        .detach();
        let mut picker = LibraryPicker { kind: kind.to_string(), custom: true, search, table, generation: 0, done };
        picker.reload(cx);
        picker
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        let generation = self.generation;
        let (kind, custom, search) = (self.kind.clone(), self.custom, self.search.read(cx).value().to_string());
        cx.spawn(async move |this, cx| {
            let rows = cx.background_executor().spawn(async move { LibraryDialog::rows(&kind, custom, &search) }).await;
            let _ = this.update(cx, |v, cx| {
                if v.generation != generation {
                    return;
                }
                v.table.update(cx, |t, cx| {
                    let d = t.delegate_mut();
                    d.rows = rows;
                    d.selected = None;
                    t.clear_selection(cx);
                    t.refresh(cx);
                    cx.notify();
                });
            });
        })
        .detach();
    }

    fn selected_name(&self, cx: &App) -> Option<String> {
        let d = self.table.read(cx).delegate();
        d.selected.and_then(|i| d.rows.get(i)).map(|r| r[0].clone())
    }
}

impl Render for LibraryPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette();
        let custom = FlatButton::new("library-custom", LibraryDialog::CUSTOM).plain().selected(self.custom).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.custom = !this.custom;
            this.reload(cx);
            cx.notify();
        }));
        let bar = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .pl(px(6.))
            .child(glyphs::funnel(14.0, p.muted))
            .child(ui::label("Filter"))
            .child(custom)
            .child(div().w(px(12.)))
            .child(div().w(px(ui::columns_width(ui::FIELD_COLUMNS, cx))).child(ui::field(&self.search)));
        div().flex().flex_col().gap(px(8.)).child(bar).child(div().w(px(700.)).h(px(360.)).child(ui::table_box(flat_table::style(DataTable::new(&self.table)))))
    }
}
