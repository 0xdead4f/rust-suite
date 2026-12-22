//! A settings table that reads its rows from core. Its owner has the buttons beside it.

use std::rc::Rc;

use gpui_kit::component::table::{Column, DataTable, TableDelegate, TableState};
use gpui_kit::*;
use rustsuite_core::ui::ListSelection;

use crate::sections;
use crate::theme::check_icon::check_icon;
use crate::theme::flat_table;
use crate::ui::{self, UiFont as _};

pub enum Cell {
    Text(String),
    /// Names the rows under it.
    Heading(String),
    /// A Boolean edited in place: a check box.
    Check(bool),
    /// One of the row's choices, of which one is on.
    Radio(bool),
}

type Count = Rc<dyn Fn() -> usize>;
type Cells = Rc<dyn Fn(usize, usize) -> Cell>;
type OnCheck = Rc<dyn Fn(usize, usize, bool, &mut Window, &mut App)>;
type OnOpen = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// The row count and each cell are read as the table draws, so it always shows what core holds.
pub struct Rows {
    columns: Vec<Column>,
    count: Count,
    cell: Cells,
    /// One row at most unless `multi`.
    pub selection: ListSelection,
    multi: bool,
    on_check: OnCheck,
    on_open: Option<OnOpen>,
}

impl Rows {
    /// `names` with `widths` (`Ui.exactWidths`), `count` and `cell` reading core.
    pub fn new(names: &[&str], widths: &[f32], count: impl Fn() -> usize + 'static, cell: impl Fn(usize, usize) -> Cell + 'static) -> Self {
        let cols = names.iter().enumerate().map(|(i, n)| flat_table::column(n.to_string(), n, i == 0)).collect();
        Rows {
            columns: flat_table::exact_widths(cols, widths),
            count: Rc::new(count),
            cell: Rc::new(cell),
            selection: ListSelection::default(),
            multi: false,
            on_check: Rc::new(|_, _, _, _, _| {}),
            on_open: None,
        }
    }

    pub fn multiple(mut self) -> Self {
        self.multi = true;
        self
    }

    /// Told the row, the column and the new value of a check box or radio button.
    pub fn on_check(mut self, f: impl Fn(usize, usize, bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_check = Rc::new(f);
        self
    }

    /// A double click on a row anywhere but a check box, or Enter.
    pub fn on_open(mut self, f: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_open = Some(Rc::new(f));
        self
    }

    pub fn into_state(self, window: &mut Window, cx: &mut App) -> Entity<TableState<Rows>> {
        let single = !self.multi;
        let table = cx.new(|cx| TableState::new(self, window, cx).row_selectable(single));
        if single {
            // The arrow keys select in the table, which does not tell its delegate.
            flat_table::follow_selection(&table, cx);
        }
        table
    }

    pub fn len(&self) -> usize {
        (self.count)()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// What Space does in `row`: it turns the check box, or goes back one radio button, and from the first
    /// or from none to the last. Choices get stricter to the right, so none is loosened on the way to a stricter one.
    fn next(&self, row: usize) -> Option<(usize, bool)> {
        let mut radios = Vec::new();
        for c in 0..self.columns.len() {
            match (self.cell)(row, c) {
                Cell::Check(on) => return Some((c, !on)),
                Cell::Radio(on) => radios.push((c, on)),
                Cell::Text(_) | Cell::Heading(_) => {}
            }
        }
        let on = radios.iter().position(|(_, on)| *on).unwrap_or(0);
        radios.get(on.checked_sub(1).unwrap_or(radios.len().saturating_sub(1))).map(|(c, _)| (*c, true))
    }
}

impl flat_table::Selects for Rows {
    fn set_selected(&mut self, row: Option<usize>) {
        self.selection.clear();
        if let Some(row) = row {
            self.selection.select(row);
        }
    }
}

impl TableDelegate for Rows {
    fn columns_count(&self, _: &App) -> usize {
        self.columns.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.len()
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        self.columns[col_ix].clone()
    }

    fn render_th(&mut self, col_ix: usize, _: &mut Window, _: &mut Context<TableState<Self>>) -> impl IntoElement {
        flat_table::th(("th", col_ix), self.columns[col_ix].name.clone(), None)
    }

    fn render_empty(&mut self, _: &mut Window, _: &mut Context<TableState<Self>>) -> impl IntoElement {
        div()
    }

    fn render_tr(&mut self, row_ix: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> Stateful<Div> {
        let on = self.selection.contains(row_ix);
        flat_table::tr(("row", row_ix), row_ix, on.then(ui::selection), cx)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |t, e: &MouseDownEvent, _, cx| {
                    let d = t.delegate_mut();
                    if row_ix < d.len() {
                        let multi = d.multi;
                        d.selection.press(row_ix, multi && e.modifiers.secondary(cx), multi && e.modifiers.shift);
                        if !multi {
                            // The arrow keys go on from here.
                            t.set_selected_row(row_ix, cx);
                        }
                        cx.notify();
                    }
                }),
            )
            .on_click(cx.listener(move |t, e: &ClickEvent, window, cx| {
                if e.click_count() == 2
                    && let Some(open) = t.delegate().on_open.clone()
                {
                    window.defer(cx, move |window, cx| open(row_ix, window, cx));
                }
            }))
    }

    fn render_td(&mut self, row_ix: usize, col_ix: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        if row_ix >= self.len() {
            return div().into_any_element();
        }
        let (round, on) = match (self.cell)(row_ix, col_ix) {
            Cell::Text(s) => return flat_table::text_cell(s).into_any_element(),
            Cell::Heading(s) => return flat_table::text_cell(s).bold_font().into_any_element(),
            Cell::Check(on) => (false, on),
            Cell::Radio(on) => (true, on),
        };
        // The press is the box's: it changes the value and never opens the row.
        div()
            .id(("check", row_ix * 16 + col_ix))
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .on_click(cx.listener(move |t, _: &ClickEvent, window, cx| {
                cx.stop_propagation();
                let f = t.delegate().on_check.clone();
                window.defer(cx, move |window, cx| f(row_ix, col_ix, round || !on, window, cx));
            }))
            .child(check_icon(round, on, true, false))
            .into_any_element()
    }
}

pub fn table(id: &'static str, state: &Entity<TableState<Rows>>, width_at11: f32, height: f32) -> impl IntoElement {
    let rows = state.clone();
    let table = ui::table_box(flat_table::style(DataTable::new(state))).on_key_down(move |e, window, cx| {
        let Some(row) = selected(&rows, cx).filter(|_| !e.keystroke.modifiers.modified()) else { return };
        let d = rows.read(cx).delegate();
        match e.keystroke.key.as_str() {
            "enter" => {
                if let Some(open) = d.on_open.clone() {
                    open(row, window, cx);
                }
            }
            "space" => {
                if let Some((col, on)) = d.next(row) {
                    let f = d.on_check.clone();
                    f(row, col, on, window, cx);
                }
            }
            _ => {}
        }
    });
    sections::with_arrow(id, table, width_at11, height)
}

pub fn selected(state: &Entity<TableState<Rows>>, cx: &App) -> Option<usize> {
    let d = state.read(cx).delegate();
    d.selection.first().filter(|&i| i < d.len())
}

/// Redraws the table with only `row` selected and in view, or nothing selected.
pub fn reselect(state: &Entity<TableState<Rows>>, row: Option<usize>, cx: &mut App) {
    state.update(cx, |t, cx| {
        let d = t.delegate_mut();
        let row = row.filter(|&r| r < d.len());
        flat_table::Selects::set_selected(d, row);
        if let Some(r) = row {
            t.scroll_to_row(r, cx);
        }
        match row.filter(|_| !t.delegate().multi) {
            Some(r) => t.set_selected_row(r, cx),
            None => t.clear_selection(cx),
        }
        cx.notify();
    });
}
