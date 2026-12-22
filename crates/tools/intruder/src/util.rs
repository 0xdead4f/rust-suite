//! What the Intruder views share: one-column lists and columns fitted to the viewport.

use gpui_kit::component::table::{Column, DataTable, TableDelegate, TableState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rustsuite_ui::theme::flat_button::FlatButton;
use rustsuite_ui::theme::{flat_table, palette};
use rustsuite_ui::ui::{self, UiFont as _};

pub(crate) fn button_column(buttons: Vec<FlatButton>, cx: &App) -> (Div, f32) {
    let w = buttons.iter().map(|b| b.natural_width(cx)).fold(0.0, f32::max);
    (ui::button_column(buttons.into_iter().map(|b| b.w(px(w))).collect()), w)
}

pub(crate) struct Fitted {
    pub columns: Vec<Column>,
    /// Preferred width of each column, and whether it is fixed.
    wants: Vec<(f32, bool)>,
    width: f32,
}

impl Fitted {
    pub fn new(columns: Vec<Column>, wants: Vec<(f32, bool)>) -> Self {
        Fitted { columns, wants, width: 0.0 }
    }

    pub fn refit(&mut self, columns: Vec<Column>, wants: Vec<(f32, bool)>) {
        let width = self.width;
        *self = Fitted::new(columns, wants);
        self.fit(width);
    }

    /// Fixed columns keep their width; the others share the rest in proportion to what they want.
    /// False when nothing changed.
    pub fn fit(&mut self, width: f32) -> bool {
        if (width - self.width).abs() < 0.5 || width <= 0.0 {
            return false;
        }
        self.width = width;
        let fixed: f32 = self.wants.iter().filter(|w| w.1).map(|w| w.0).sum();
        let flex: f32 = self.wants.iter().filter(|w| !w.1).map(|w| w.0).sum();
        let room = (width - fixed).max(0.0);
        let last = self.wants.iter().rposition(|w| !w.1);
        let mut used = 0.0;
        for (i, (c, &(want, is_fixed))) in self.columns.iter_mut().zip(&self.wants).enumerate() {
            let least = f32::from(c.min_width);
            let w = if is_fixed {
                want
            } else if Some(i) == last {
                (room - used).max(least)
            } else {
                (room * want / flex.max(1.0)).floor().max(least)
            };
            if !is_fixed {
                used += w;
            }
            *c = c.clone().width(px(w));
        }
        true
    }
}

pub(crate) trait Fit {
    fn fitted(&mut self) -> &mut Fitted;
}

pub(crate) use rustsuite_ui::theme::flat_table::{Selects, follow_selection};

pub(crate) fn select<D: TableDelegate + Selects>(table: &Entity<TableState<D>>, row: Option<usize>, cx: &mut App) {
    table.update(cx, |t, cx| {
        t.delegate_mut().set_selected(row);
        match row {
            Some(r) => {
                t.set_selected_row(r, cx);
                t.scroll_to_row(r, cx);
            }
            None => t.clear_selection(cx),
        }
        t.refresh(cx);
        cx.notify();
    });
}

pub(crate) fn fitted_table<D: TableDelegate + Fit>(table: &Entity<TableState<D>>, header: bool) -> Div {
    let t = table.downgrade();
    let measure = canvas(
        move |bounds, _, cx| {
            // The viewport is the box less its 1px outline.
            let width = f32::from(bounds.size.width) - 2.0;
            let _ = t.update(cx, |t, cx| {
                if t.delegate_mut().fitted().fit(width) {
                    t.refresh(cx);
                    cx.notify();
                }
            });
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_full();
    let data = flat_table::style(DataTable::new(table)).when(!header, |d| d.header_row_height(px(0.)));
    ui::table_box(data).relative().child(measure)
}

pub(crate) struct Lines {
    pub rows: Vec<String>,
    pub selected: Option<usize>,
    fitted: Fitted,
}

impl Lines {
    pub fn new(key: &str, name: &str, width: f32, cx: &App) -> Self {
        let columns = flat_table::set_widths(vec![flat_table::column(key.to_string(), name, true)], &[width], cx);
        Lines { rows: Vec::new(), selected: None, fitted: Fitted::new(columns, vec![(width, false)]) }
    }
}

impl Fit for Lines {
    fn fitted(&mut self) -> &mut Fitted {
        &mut self.fitted
    }
}

impl Selects for Lines {
    fn set_selected(&mut self, row: Option<usize>) {
        self.selected = row;
    }
}

impl TableDelegate for Lines {
    fn columns_count(&self, _: &App) -> usize {
        1
    }

    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        self.fitted.columns[col_ix].clone()
    }

    fn render_header(&mut self, _: &mut Window, _: &mut Context<TableState<Self>>) -> Stateful<Div> {
        div().id("header").h(px(0.)).overflow_hidden()
    }

    fn render_tr(&mut self, row_ix: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> Stateful<Div> {
        flat_table::tr(("row", row_ix), row_ix, (self.selected == Some(row_ix)).then(ui::selection), cx)
    }

    fn render_td(&mut self, row_ix: usize, _: usize, _: &mut Window, _: &mut Context<TableState<Self>>) -> impl IntoElement {
        let text = self.rows.get(row_ix).cloned().unwrap_or_default();
        div().plain_font().whitespace_nowrap().overflow_hidden().text_ellipsis().text_color(palette().text).child(ui::text(text))
    }

    fn render_empty(&mut self, _: &mut Window, _: &mut Context<TableState<Self>>) -> impl IntoElement {
        div()
    }
}

/// Byte ranges of `hay` where `needle` is found, ignoring case, without overlaps.
pub(crate) fn find_ignoring_case(hay: &str, needle: &str) -> Vec<std::ops::Range<usize>> {
    let lower = |c: char| c.to_lowercase().next().unwrap_or(c);
    let at: Vec<(usize, char)> = hay.char_indices().map(|(i, c)| (i, lower(c))).collect();
    let n: Vec<char> = needle.chars().map(lower).collect();
    let mut out = Vec::new();
    if n.is_empty() || n.len() > at.len() {
        return out;
    }
    let mut i = 0;
    while i + n.len() <= at.len() {
        if at[i..i + n.len()].iter().zip(&n).all(|(a, b)| a.1 == *b) {
            let end = at.get(i + n.len()).map_or(hay.len(), |a| a.0);
            out.push(at[i].0..end);
            i += n.len();
        } else {
            i += 1;
        }
    }
    out
}
