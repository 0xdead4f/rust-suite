//! The table of the findings.

use gpui_kit::component::menu::ContextMenuExt as _;
use gpui_kit::component::table::{Column, TableDelegate, TableState};
use gpui_kit::*;
use rustsuite_core::agent::mcp_client::written_out;
use rustsuite_core::issues::{Issue, Status};
use rustsuite_core::ui::{ListSelection, RowSorter, TableSearch};
use rustsuite_ui::table_layout_menu::{self, HasTableLayout, TableLayout};
use rustsuite_ui::theme::{flat_table, palette};
use rustsuite_ui::ui::{self, UiFont as _};

use crate::view::IssueView;

const COLUMNS: [&str; 7] = ["Severity", "Finding", "Address", "Status", "Confidence", "Reported by", "Requests"];
const WIDTHS: [f32; 7] = [70., 300., 330., 90., 80., 80., 66.];
const SEVERITY: usize = 0;
const CONFIDENCE: usize = 4;

fn cells(issue: &Issue) -> [String; 7] {
    let f = &issue.finding;
    [
        f.severity.name().into(),
        written_out(&f.title),
        written_out(&f.url),
        issue.status.name().into(),
        f.confidence.name().into(),
        match (&issue.chat, &issue.rule) {
            (Some(_), _) => "AI Agent",
            (None, Some(_)) => "Scanner",
            (None, None) => "You",
        }
        .into(),
        f.requests.len().to_string(),
    ]
}

/// `view` holds the places in `issues` of the rows shown; `selection` holds rows.
pub struct IssueRows {
    issues: Vec<Issue>,
    cells: Vec<[String; 7]>,
    view: Vec<usize>,
    sorter: RowSorter,
    status: Option<Status>,
    search: Option<String>,
    selection: ListSelection,
    layout: TableLayout,
    owner: WeakEntity<IssueView>,
}

impl IssueRows {
    /// The worst first, the surest of them before the others.
    pub fn new(owner: WeakEntity<IssueView>) -> Self {
        let columns = COLUMNS.iter().enumerate().map(|(i, n)| flat_table::column(*n, n, i == 0)).collect();
        let mut sorter = RowSorter::default();
        sorter.toggle_sort_order(CONFIDENCE);
        sorter.toggle_sort_order(SEVERITY);
        IssueRows {
            issues: Vec::new(),
            cells: Vec::new(),
            view: Vec::new(),
            sorter,
            status: None,
            search: None,
            selection: ListSelection::default(),
            layout: TableLayout::new(flat_table::exact_widths(columns, &WIDTHS)),
            owner,
        }
    }

    pub fn issues(&self) -> &[Issue] {
        &self.issues
    }

    /// Those listed, in the order of the table.
    pub fn shown(&self) -> impl Iterator<Item = &Issue> {
        self.view.iter().map(|&m| &self.issues[m])
    }

    pub fn status(&self) -> Option<Status> {
        self.status
    }

    pub fn selected(&self) -> Vec<&Issue> {
        self.selection.rows().into_iter().filter_map(|r| self.view.get(r)).map(|&m| &self.issues[m]).collect()
    }

    fn chosen(&self) -> Vec<String> {
        self.selected().into_iter().map(|i| i.finding.id.clone()).collect()
    }

    /// The selected ones stay on the list while they are, though what the user just made of them may not match the filter.
    pub fn set_issues(&mut self, issues: Vec<Issue>) {
        let chosen = self.chosen();
        self.cells = issues.iter().map(cells).collect();
        self.issues = issues;
        self.arrange(&chosen, &chosen);
    }

    pub fn set_status(&mut self, status: Option<Status>) {
        self.status = status;
        self.arrange(&self.chosen(), &[]);
    }

    pub fn set_search(&mut self, text: &str) {
        self.search = TableSearch::filter_of(text);
        self.arrange(&self.chosen(), &[]);
    }

    /// Select the one with this `id` alone, listed or not. The row to scroll to, if there is one.
    pub fn select(&mut self, id: &str) -> Option<usize> {
        let id = [id.to_string()];
        self.arrange(&id, &id);
        self.selection.first()
    }

    fn sort_by(&mut self, column: usize) {
        self.sorter.toggle_sort_order(column);
        let chosen = self.chosen();
        self.arrange(&chosen, &chosen);
    }

    pub fn press(&mut self, row: Option<usize>, toggle: bool, extend: bool) {
        self.selection.press_at(row, toggle, extend);
    }

    /// The menu is about the selected ones, or the row under it alone if that is not one of them.
    pub fn press_for_menu(&mut self, row: usize) {
        if row < self.view.len() && !self.selection.contains(row) {
            self.selection.select(row);
        }
    }

    /// Answers the row to scroll to.
    pub fn key(&mut self, key: &str, secondary: bool, shift: bool) -> Option<usize> {
        self.selection.key(self.view.len(), key, secondary, shift)
    }

    /// Filter and sort anew, with `chosen` selected where they are listed and `kept` listed in any case.
    fn arrange(&mut self, chosen: &[String], kept: &[String]) {
        let keep = |m: usize| {
            let issue = &self.issues[m];
            kept.contains(&issue.finding.id)
                || (self.status.is_none_or(|s| s == issue.status)
                    && self.search.as_ref().is_none_or(|q| TableSearch::keeps(&self.cells[m], q) || TableSearch::keeps(&[&issue.notes], q)))
        };
        // A severity is not in the order of its name.
        let cell = |m: usize, c: usize| match c {
            SEVERITY => (self.issues[m].finding.severity as u8).to_string(),
            CONFIDENCE => (self.issues[m].finding.confidence as u8).to_string(),
            c => self.cells[m][c].clone(),
        };
        self.view = self.sorter.order((0..self.issues.len()).filter(|&m| keep(m)), cell);
        self.selection.clear();
        for (row, &m) in self.view.iter().enumerate() {
            if chosen.contains(&self.issues[m].finding.id) {
                self.selection.press(row, true, false);
            }
        }
    }

    /// Which column of [`COLUMNS`] is shown at `col`.
    fn model_column(&self, col: usize) -> Option<usize> {
        let key = &self.layout.columns().get(col)?.key;
        COLUMNS.iter().position(|c| *c == key.as_ref())
    }
}

impl TableDelegate for IssueRows {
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
        let table = cx.entity();
        flat_table::th(("issue-th", col_ix), name, mark)
            .on_click(cx.listener(move |t, _, _, cx| {
                if let Some(m) = model {
                    t.delegate_mut().sort_by(m);
                    cx.notify();
                }
            }))
            .context_menu(move |menu, window, cx| table_layout_menu::build(menu, &table, window, cx))
    }

    fn render_tr(&mut self, row_ix: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> Stateful<Div> {
        let row = (row_ix < self.view.len()).then_some(row_ix);
        let on = row.is_some_and(|r| self.selection.contains(r));
        let owner = self.owner.clone();
        flat_table::tr(("issue", row_ix), row_ix, on.then(ui::selection), cx).on_mouse_down(MouseButton::Left, move |e, window, cx| {
            cx.stop_propagation();
            let (toggle, extend) = (e.modifiers.secondary(cx), e.modifiers.shift);
            let _ = owner.update(cx, |v, cx| v.press_row(row, toggle, extend, window, cx));
        })
    }

    fn render_td(&mut self, row_ix: usize, col_ix: usize, _: &mut Window, _: &mut Context<TableState<Self>>) -> impl IntoElement {
        let (Some(&m), Some(c)) = (self.view.get(row_ix), self.model_column(col_ix)) else {
            return div().into_any_element();
        };
        let (p, issue) = (palette(), &self.issues[m]);
        let color = match issue.status {
            Status::FalsePositive => p.muted,
            _ if c == SEVERITY && !self.selection.contains(row_ix) => ui::severity_color(issue.finding.severity),
            _ => p.text,
        };
        div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().plain_font().text_color(color).child(ui::text(self.cells[m][c].clone())).into_any_element()
    }

    fn cell_text(&self, row_ix: usize, col_ix: usize, _: &App) -> String {
        match (self.view.get(row_ix), self.model_column(col_ix)) {
            (Some(&m), Some(c)) => self.cells[m][c].clone(),
            _ => String::new(),
        }
    }
}

impl HasTableLayout for IssueRows {
    fn table_layout(&mut self) -> &mut TableLayout {
        &mut self.layout
    }
}
