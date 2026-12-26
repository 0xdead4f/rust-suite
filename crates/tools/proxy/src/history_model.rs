//! The HTTP history table over a [`HistoryModel`].

use std::collections::HashSet;
use std::sync::Arc;

use gpui_kit::component::table::{Column, TableDelegate, TableState};
use gpui_kit::*;
use rustsuite_core::core::{LogEntry, SuiteContext};
use rustsuite_core::proxy::{HISTORY_COLUMNS, HistoryCell, HistoryChange, HistoryModel};
use rustsuite_core::ui::{ListSelection, RowSorter, TableSearch};
use rustsuite_ui::RowSelection;
use rustsuite_ui::bridge;
use rustsuite_ui::table_layout_menu::{HasTableLayout, TableLayout};
use rustsuite_ui::theme::{flat_table, palette};
use rustsuite_ui::ui;

use crate::history_context_menu::{HistoryContextMenu, HistoryTableRows, tint};

/// The model column shown at each view column.
pub const VIEW_ORDER: [usize; 18] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 15, 14, 17, 16];

/// Column widths in view order, at the 11px font.
const WIDTHS_AT_11: [f32; 18] = [40., 172., 54., 206., 54., 54., 82., 56., 68., 68., 137., 103., 40., 109., 109., 82., 82., 82.];

/// Column widths in view order, at 13px; wider in proportion above.
const WIDTHS_AT_13: [f32; 18] = [49., 204., 66., 246., 66., 68., 98., 66., 82., 82., 164., 122., 49., 131., 131., 98., 98., 100.];

const PLAIN_WIDTH: f32 = 75.0;

/// The first selected row's entry changed; `None` when no row is selected.
pub struct HistorySelected(pub Option<Arc<LogEntry>>);

fn text(cell: HistoryCell) -> String {
    match cell {
        HistoryCell::Null => String::new(),
        HistoryCell::Int(n) => n.to_string(),
        HistoryCell::Long(n) => n.to_string(),
        HistoryCell::Bool(b) => b.to_string(),
        HistoryCell::Str(s) => s,
    }
}

/// The table's rows: the rows shown (as model rows, in the order shown), the sorter, and the rows
/// picked (view rows).
pub struct HistoryRows {
    model: Arc<HistoryModel>,
    view: Vec<usize>,
    /// `None` for the plain table.
    sorter: Option<RowSorter>,
    selection: ListSelection,
    layout: TableLayout,
    owner: WeakEntity<HistoryTable>,
}

impl HistoryRows {
    pub fn entry_at(&self, row: usize) -> Option<Arc<LogEntry>> {
        let m = *self.view.get(row)?;
        self.model.at(i32::try_from(m).ok()?)
    }

    /// The colour the user marked the row with. The selection hides it.
    fn tint(&self, row: usize) -> Option<Hsla> {
        if self.selection.contains(row) { None } else { self.entry_at(row).and_then(|e| tint(&e)) }
    }

    fn model_column(&self, col: usize) -> Option<usize> {
        let key = &self.layout.columns().get(col)?.key;
        HISTORY_COLUMNS.iter().position(|c| *c == key.as_ref())
    }

    fn sorted(&self) -> Vec<usize> {
        let n = self.model.row_count();
        match &self.sorter {
            Some(s) => s.order(0..n, |r, c| text(self.model.value_at(r, c))),
            None => (0..n).collect(),
        }
    }

    /// The rows shown, in the order of the sorter.
    fn resort(&mut self) {
        let shown: HashSet<usize> = self.view.iter().copied().collect();
        self.show(self.sorted().into_iter().filter(|m| shown.contains(m)).collect());
    }

    /// Show the rows that have `text`, and those selected.
    fn search(&mut self, text: &str) {
        let query = TableSearch::filter_of(text);
        let selected: HashSet<usize> = self.selection.rows().into_iter().filter_map(|r| self.view.get(r).copied()).collect();
        let has = |m: usize, q: &str| {
            let e = i32::try_from(m).ok().and_then(|m| self.model.at(m));
            e.is_some_and(|e| TableSearch::keeps(&[format!("#{} {} {}", e.number(), e.method(), e.url()), e.status().to_string()], q))
        };
        let view = self.sorted().into_iter().filter(|m| selected.contains(m) || query.as_deref().is_none_or(|q| has(*m, q))).collect();
        self.show(view);
    }

    fn show(&mut self, view: Vec<usize>) {
        self.selection = RowSorter::carry(&self.selection, &self.view, &view);
        self.view = view;
    }

    /// A data change clears the selection; inserted rows are sorted in.
    fn changed(&mut self, changes: &[HistoryChange]) {
        if changes.contains(&HistoryChange::DataChanged) {
            self.selection.clear();
            self.view = self.sorted();
        } else if changes.iter().any(|c| matches!(c, HistoryChange::RowsInserted(..))) {
            let (mut view, new) = (self.view.clone(), self.view.len()..self.model.row_count());
            match &self.sorter {
                Some(s) => s.insert(&mut view, new, |r, c| text(self.model.value_at(r, c))),
                None => view.extend(new),
            }
            self.show(view);
        }
    }
}

impl TableDelegate for HistoryRows {
    fn columns_count(&self, _: &App) -> usize {
        self.layout.columns().len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.view.len()
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        self.layout.columns()[col_ix].clone()
    }

    fn render_th(&mut self, col_ix: usize, _: &mut Window, _: &mut Context<TableState<Self>>) -> impl IntoElement {
        let name = self.layout.columns()[col_ix].name.clone();
        let Some(sorter) = &self.sorter else { return flat_table::th(("th", col_ix), name, None) };
        let model = self.model_column(col_ix);
        let mark = sorter.sort_keys().first().filter(|k| Some(k.column) == model).and_then(|k| flat_table::SortState { col: Some(col_ix), ascending: k.ascending }.mark(col_ix));
        let owner = self.owner.clone();
        flat_table::th(("th", col_ix), name, mark).on_click(move |_, _, cx| {
            if let Some(m) = model {
                let _ = owner.update(cx, |t, cx| t.sort_by(m, cx));
            }
        })
    }

    fn render_tr(&mut self, row_ix: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> Stateful<Div> {
        let on = row_ix < self.view.len() && self.selection.contains(row_ix);
        // Below the last row a press clears the selection.
        let row = (row_ix < self.view.len()).then_some(row_ix);
        let owner = self.owner.clone();
        flat_table::tr(("history", row_ix), row_ix, on.then(ui::selection).or_else(|| self.tint(row_ix)), cx).on_mouse_down(MouseButton::Left, move |e, window, cx| {
            cx.stop_propagation();
            let (toggle, extend) = (e.modifiers.secondary(cx), e.modifiers.shift);
            let _ = owner.update(cx, |t, cx| t.press_row(row, toggle, extend, window, cx));
        })
    }

    fn render_td(&mut self, row_ix: usize, col_ix: usize, _: &mut Window, _: &mut Context<TableState<Self>>) -> impl IntoElement {
        let (Some(&m), Some(c)) = (self.view.get(row_ix), self.model_column(col_ix)) else {
            return div().into_any_element();
        };
        let color = if self.tint(row_ix).is_some() { black() } else { palette().text };
        match self.model.value_at(m, c) {
            HistoryCell::Bool(b) => flat_table::tick_in(b, color).into_any_element(),
            v => flat_table::text_cell(text(v)).text_color(color).into_any_element(),
        }
    }

    fn cell_text(&self, row_ix: usize, col_ix: usize, _: &App) -> String {
        match (self.view.get(row_ix), self.model_column(col_ix)) {
            (Some(&m), Some(c)) => text(self.model.value_at(m, c)),
            _ => String::new(),
        }
    }
}

impl HasTableLayout for HistoryRows {
    fn table_layout(&mut self) -> &mut TableLayout {
        &mut self.layout
    }
}

impl HistoryTableRows for HistoryRows {
    fn selected_rows(&self) -> Vec<usize> {
        self.selection.rows()
    }

    fn select_row(&mut self, row: usize) {
        self.selection.press(row, false, false);
    }
}

pub struct HistoryTable {
    table: Entity<TableState<HistoryRows>>,
    focus: FocusHandle,
    menu: Option<HistoryContextMenu>,
    watch: RowSelection<usize>,
}

impl EventEmitter<HistorySelected> for HistoryTable {}

impl HistoryTable {
    pub fn new(ctx: &Arc<SuiteContext>, model: &Arc<HistoryModel>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::full(model, HistoryContextMenu::new(ctx, model), window, cx)
    }

    /// The table of these entries alone, with the newest selected. Its menu has nothing to delete them with.
    pub fn listing(ctx: &Arc<SuiteContext>, entries: &[Arc<LogEntry>], window: &mut Window, cx: &mut Context<Self>) -> Self {
        let listing = Self::choice(ctx, entries, window, cx);
        listing.table.update(cx, |t, cx| {
            t.delegate_mut().select_row(0);
            cx.notify();
        });
        listing
    }

    /// `entries`, to [choose](Self::selected) from: none is chosen yet.
    pub fn choice(ctx: &Arc<SuiteContext>, entries: &[Arc<LogEntry>], window: &mut Window, cx: &mut Context<Self>) -> Self {
        let model = Arc::new(HistoryModel::new(None));
        model.reload(entries);
        Self::live(ctx, &model, window, cx)
    }

    /// The entries of `model`, whose owner adds to it. The menu has nothing to delete them with.
    pub fn live(ctx: &Arc<SuiteContext>, model: &Arc<HistoryModel>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::full(model, HistoryContextMenu::with_resolver(ctx), window, cx)
    }

    /// List `entries` too. What is selected stays so.
    pub fn add(&self, entries: &[Arc<LogEntry>], cx: &App) {
        let model = &self.table.read(cx).delegate().model;
        entries.iter().for_each(|e| model.add(e));
    }

    /// Leave the rows that have `text` in their number, method, address or status, the case of ASCII letters ignored. Those chosen
    /// stay too.
    pub fn search(&self, text: &str, cx: &mut App) {
        self.table.update(cx, |t, cx| {
            t.delegate_mut().search(text);
            cx.notify();
        });
    }

    fn full(model: &Arc<HistoryModel>, menu: HistoryContextMenu, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let columns = VIEW_ORDER.iter().enumerate().map(|(i, &m)| flat_table::column(HISTORY_COLUMNS[m], HISTORY_COLUMNS[m], i == 0)).collect();
        let mut columns = flat_table::exact_widths(columns, &WIDTHS_AT_11);
        if ui::font_growth() > 0 {
            columns = columns.into_iter().zip(WIDTHS_AT_13).map(|(c, w)| c.width(px((w * (ui::font_size() / 13.0).max(1.0)).round()))).collect();
        }
        // Sorted twice is descending: newest first.
        let mut sorter = RowSorter::default();
        sorter.toggle_sort_order(0);
        sorter.toggle_sort_order(0);
        Self::build(model, columns, Some(sorter), Some(menu), window, cx)
    }

    /// The table of "Show new history window": model order, no sorter, no menu.
    pub fn plain(model: &Arc<HistoryModel>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let columns = HISTORY_COLUMNS.iter().enumerate().map(|(i, n)| flat_table::column(*n, n, i == 0).width(px(PLAIN_WIDTH))).collect();
        Self::build(model, columns, None, None, window, cx)
    }

    fn build(model: &Arc<HistoryModel>, columns: Vec<Column>, sorter: Option<RowSorter>, menu: Option<HistoryContextMenu>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut rows =
            HistoryRows { model: model.clone(), view: Vec::new(), sorter, selection: ListSelection::default(), layout: TableLayout::new(columns), owner: cx.entity().downgrade() };
        rows.view = rows.sorted();
        let table = cx.new(|cx| TableState::new(rows, window, cx).row_selectable(false));
        // The model tells its listeners on the thread that changed it.
        let poster = bridge::connect(cx, |this: &mut Self, changes: Vec<HistoryChange>, cx| this.changed(&changes, cx));
        // ponytail: the listener stays with the model after the table goes (`post` is false then). Add
        // `HistoryModel::remove_listener` if tables come and go often.
        model.add_listener(Arc::new(move |c| {
            poster.post(c);
        }));
        cx.observe(&table, |this, _, cx| this.follow_selection(cx)).detach();
        HistoryTable { table, focus: cx.focus_handle(), menu, watch: RowSelection::new() }
    }

    pub fn table(&self) -> &Entity<TableState<HistoryRows>> {
        &self.table
    }

    pub fn selected(&self, cx: &App) -> Vec<Arc<LogEntry>> {
        let d = self.table.read(cx).delegate();
        d.selection.rows().into_iter().filter_map(|r| d.entry_at(r)).collect()
    }

    fn changed(&mut self, changes: &[HistoryChange], cx: &mut Context<Self>) {
        self.table.update(cx, |t, cx| {
            t.delegate_mut().changed(changes);
            cx.notify();
        });
        cx.notify();
    }

    fn sort_by(&mut self, column: usize, cx: &mut Context<Self>) {
        self.table.update(cx, |t, cx| {
            let d = t.delegate_mut();
            if let Some(s) = &mut d.sorter {
                s.toggle_sort_order(column);
            }
            d.resort();
            cx.notify();
        });
        cx.notify();
    }

    fn press_row(&mut self, row: Option<usize>, toggle: bool, extend: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        self.table.update(cx, |t, cx| {
            if t.delegate_mut().selection.press_at(row, toggle, extend) {
                cx.notify();
            }
        });
    }

    fn key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) {
        let m = &e.keystroke.modifiers;
        let (secondary, shift) = (m.secondary(cx), m.shift);
        let key = e.keystroke.key.as_str();
        self.table.update(cx, |t, cx| {
            let d = t.delegate_mut();
            if let Some(to) = d.selection.key(d.view.len(), key, secondary, shift) {
                t.scroll_to_row(to, cx);
            }
            cx.notify();
        });
    }

    fn follow_selection(&mut self, cx: &mut Context<Self>) {
        let (row, entry) = {
            let d = self.table.read(cx).delegate();
            let first = d.selection.first();
            (first.and_then(|r| d.view.get(r).copied()), first.and_then(|r| d.entry_at(r)))
        };
        let key = entry.as_ref().map(|e| Arc::as_ptr(e) as usize);
        if self.watch.changed(row, false, |_| key) {
            cx.emit(HistorySelected(entry));
        }
    }
}

impl Render for HistoryTable {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette();
        let table = flat_table::wide(&self.table, cx);
        let root =
            div().id("history-table").key_context("SuiteRows").size_full().track_focus(&self.focus).on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| this.key(e, cx)));
        match &self.menu {
            Some(menu) => menu.install(root.border_t_1().border_color(p.border).bg(p.content).child(table), &self.table, |d, row| d.entry_at(row)).into_any_element(),
            None => root.child(ui::table_box(table)).into_any_element(),
        }
    }
}
