//! The Contents table of the site map.

use std::sync::Arc;

use gpui_kit::component::menu::ContextMenuExt as _;
use gpui_kit::component::table::{Column, TableDelegate, TableState};
use gpui_kit::*;
use rustsuite_core::core::LogEntry;
use rustsuite_core::target::{TargetItem, TargetTool};
use rustsuite_core::ui::{ListSelection, RowSorter, TableSearch};
use rustsuite_proxy::history_context_menu::{HistoryTableRows, tint};
use rustsuite_ui::table_layout_menu::{self, HasTableLayout, TableLayout};
use rustsuite_ui::theme::{flat_table, palette};
use rustsuite_ui::ui::{self, UiFont as _};

use crate::target_tool::SiteMapView;

const PARAMS: usize = 3;
/// Read live, as adding notes only redraws the table.
const NOTES: usize = 8;

/// `items` holds the model rows, `view` the model rows shown; `selection` holds view rows.
pub struct ItemsRows {
    items: Vec<TargetItem>,
    cells: Vec<[String; 10]>,
    view: Vec<usize>,
    sorter: RowSorter,
    filter: Option<String>,
    selection: ListSelection,
    layout: TableLayout,
    owner: WeakEntity<SiteMapView>,
}

impl ItemsRows {
    /// The ten columns at `Ui.exactWidths(186, 73, 186, 73, 121, 73, 111, 186, 186, 113)`.
    pub(crate) fn new(owner: WeakEntity<SiteMapView>) -> Self {
        let columns = TargetTool::ITEM_COLUMNS.iter().enumerate().map(|(i, n)| flat_table::column(*n, n, i == 0)).collect();
        let weights = TargetTool::ITEM_WIDTHS.map(|w| w as f32);
        let columns = flat_table::exact_widths(columns, &weights);
        ItemsRows {
            items: Vec::new(),
            cells: Vec::new(),
            view: Vec::new(),
            sorter: RowSorter::default(),
            filter: None,
            selection: ListSelection::default(),
            layout: TableLayout::new(columns),
            owner,
        }
    }

    pub fn entry_at(&self, row: usize) -> Option<Arc<LogEntry>> {
        self.view.get(row).and_then(|&m| self.items.get(m)).map(|i| i.entry.clone())
    }

    /// The colour the user marked the row with. The selection hides it.
    fn tint(&self, row: usize) -> Option<Hsla> {
        if self.selection.contains(row) { None } else { self.entry_at(row).and_then(|e| tint(&e)) }
    }

    pub fn selected_row(&self) -> Option<usize> {
        self.selection.first()
    }

    pub fn shown(&self) -> Vec<[String; 10]> {
        self.view.iter().map(|&m| self.cells[m].clone()).collect()
    }

    /// With `first` (a new tree selection) row 0 is selected; otherwise the selected view row stays while
    /// it is in range.
    pub(crate) fn set_items(&mut self, items: Vec<TargetItem>, first: bool) {
        let was = self.selection.first();
        self.cells = items.iter().map(|i| std::array::from_fn(|c| TargetTool::value_at(&i.entry, c))).collect();
        self.items = items;
        self.view = self.sorted();
        self.selection.clear();
        let again = if first { Some(0) } else { was };
        if let Some(r) = again.filter(|&r| r < self.view.len()) {
            self.selection.select(r);
        }
    }

    /// Keeps the rows holding the trimmed text in any column, ignoring ASCII case.
    pub(crate) fn set_search(&mut self, text: &str) {
        self.filter = TableSearch::filter_of(text);
        self.resort();
    }

    pub(crate) fn sort_by(&mut self, column: usize) {
        self.sorter.toggle_sort_order(column);
        self.resort();
    }

    pub(crate) fn press(&mut self, row: Option<usize>, toggle: bool, extend: bool) {
        self.selection.press_at(row, toggle, extend);
    }

    /// Answers the view row to scroll to.
    pub(crate) fn key(&mut self, key: &str, secondary: bool, shift: bool) -> Option<usize> {
        self.selection.key(self.view.len(), key, secondary, shift)
    }

    fn sorted(&self) -> Vec<usize> {
        let q = self.filter.as_deref();
        self.sorter.view(&self.cells, |row| q.is_none_or(|q| TableSearch::keeps(row, q)))
    }

    fn cell(&self, m: usize, c: usize) -> String {
        if c == NOTES { self.items[m].entry.notes() } else { self.cells[m][c].clone() }
    }

    fn resort(&mut self) {
        for (cells, i) in self.cells.iter_mut().zip(&self.items) {
            cells[NOTES] = i.entry.notes();
        }
        let view = self.sorted();
        self.selection = RowSorter::carry(&self.selection, &self.view, &view);
        self.view = view;
    }

    fn model_column(&self, col: usize) -> Option<usize> {
        let key = &self.layout.columns().get(col)?.key;
        TargetTool::ITEM_COLUMNS.iter().position(|c| *c == key.as_ref())
    }
}

impl TableDelegate for ItemsRows {
    fn columns_count(&self, _: &App) -> usize {
        self.layout.columns().len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.view.len()
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        self.layout.columns()[col_ix].clone()
    }

    fn render_th(&mut self, col_ix: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        let name = self.layout.columns()[col_ix].name.clone();
        let model = self.model_column(col_ix);
        let mark =
            self.sorter.sort_keys().first().filter(|k| Some(k.column) == model).and_then(|k| flat_table::SortState { col: Some(col_ix), ascending: k.ascending }.mark(col_ix));
        let (owner, table) = (self.owner.clone(), cx.entity());
        flat_table::th(("contents-th", col_ix), name, mark)
            .on_click(move |_, _, cx| {
                if let Some(m) = model {
                    let _ = owner.update(cx, |v, cx| v.sort_items(m, cx));
                }
            })
            .context_menu(move |menu, window, cx| table_layout_menu::build(menu, &table, window, cx))
    }

    fn render_tr(&mut self, row_ix: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> Stateful<Div> {
        let on = row_ix < self.view.len() && self.selection.contains(row_ix);
        // Below the last row a press clears the selection.
        let row = (row_ix < self.view.len()).then_some(row_ix);
        let owner = self.owner.clone();
        flat_table::tr(("contents", row_ix), row_ix, on.then(ui::selection).or_else(|| self.tint(row_ix)), cx).on_mouse_down(MouseButton::Left, move |e, window, cx| {
            cx.stop_propagation();
            let (toggle, extend) = (e.modifiers.secondary(cx), e.modifiers.shift);
            let _ = owner.update(cx, |v, cx| v.press_item(row, toggle, extend, window, cx));
        })
    }

    fn render_td(&mut self, row_ix: usize, col_ix: usize, _: &mut Window, _: &mut Context<TableState<Self>>) -> impl IntoElement {
        let (Some(&m), Some(c)) = (self.view.get(row_ix), self.model_column(col_ix)) else {
            return div().into_any_element();
        };
        // An item known only from a link is grey until it is selected.
        let p = palette();
        let color = if self.tint(row_ix).is_some() {
            black()
        } else if self.items[m].linked && !self.selection.contains(row_ix) {
            p.muted
        } else {
            p.text
        };
        if c == PARAMS {
            return flat_table::tick_in(self.cells[m][c] == "true", color).into_any_element();
        }
        div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().plain_font().text_color(color).child(ui::text(self.cell(m, c))).into_any_element()
    }

    fn cell_text(&self, row_ix: usize, col_ix: usize, _: &App) -> String {
        match (self.view.get(row_ix), self.model_column(col_ix)) {
            (Some(&m), Some(c)) => self.cell(m, c),
            _ => String::new(),
        }
    }
}

impl HasTableLayout for ItemsRows {
    fn table_layout(&mut self) -> &mut TableLayout {
        &mut self.layout
    }
}

impl HistoryTableRows for ItemsRows {
    fn selected_rows(&self) -> Vec<usize> {
        self.selection.rows()
    }

    fn select_row(&mut self, row: usize) {
        self.selection.press(row, false, false);
    }
}
