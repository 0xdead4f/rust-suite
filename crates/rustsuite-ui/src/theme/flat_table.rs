//! The suite's look on gpui-component's table. A delegate keeps its own [`SortState`] and selection
//! ([`follow_selection`]), since the table does not hand them to it while it renders.

use gpui_kit::base::{TestSupportExt as _, TestTextExt as _};
use gpui_kit::component::scroll::Scrollbar;
use gpui_kit::component::table::{Column, DataTable, TableDelegate, TableEvent, TableState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::glyphs;
use crate::theme::{DEFAULT_FONT_SIZE, font_size, palette};
use crate::ui::{self, UiFont as _};

pub fn row_height() -> f32 {
    row_height_at(font_size())
}

/// Never less than a line of text, which gpui makes 1.62 times the font size.
pub fn row_height_at(font_size: i32) -> f32 {
    let font = font_size as f32;
    (font + 7.0).max((font * 1.62).ceil())
}

/// 25px, and 26 with its rule at the larger font sizes; taller than a row all the same.
pub fn header_height() -> f32 {
    let height: f32 = if ui::font_growth() > 0 { 26.0 } else { 25.0 };
    height.max(row_height() + 2.0)
}

/// No outline of its own: wrap it in [`crate::ui::table_box`].
pub fn style<D: TableDelegate>(table: DataTable<D>) -> DataTable<D> {
    table.stripe(true).bordered(false).header_row_height(px(header_height())).scrollbar_visible(true, false).with_size(gpui_kit::component::Size::Size(px(row_height())))
}

/// A table with a horizontal scroll bar. The bar has a strip of its own: the one the table draws lies
/// over the last row.
pub fn wide<D: TableDelegate>(table: &Entity<TableState<D>>, cx: &App) -> Div {
    let bar = Scrollbar::horizontal(&table.read(cx).horizontal_scroll_handle).viewport_from_layout();
    let strip = div().relative().flex_none().w_full().h(Scrollbar::width()).child(bar);
    div().flex().flex_col().size_full().child(div().flex_1().min_h_0().child(style(DataTable::new(table)))).child(strip)
}

/// 4px either side (3 on the left at the larger sizes), 8px in for the table's first column.
pub fn cell_paddings(first: bool) -> Edges<Pixels> {
    let left = if first {
        8.0
    } else if ui::font_growth() > 0 {
        3.0
    } else {
        4.0
    };
    Edges { top: px(1.), right: px(4.), bottom: px(1.), left: px(left) }
}

/// Columns cannot be dragged into another order, and a click on a heading only sorts.
pub fn column(key: impl Into<SharedString>, name: &str, first: bool) -> Column {
    Column::new(key, rustsuite_core::ui::sentence(name)).paddings(cell_paddings(first)).movable(false).selectable(false)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SortState {
    pub col: Option<usize>,
    pub ascending: bool,
}

impl SortState {
    pub fn descending(col: usize) -> Self {
        SortState { col: Some(col), ascending: false }
    }

    /// Ascending first; the same column again reverses it.
    pub fn toggle(&mut self, col: usize) {
        if self.col == Some(col) {
            self.ascending = !self.ascending;
        } else {
            self.col = Some(col);
            self.ascending = true;
        }
    }

    pub fn mark(&self, col: usize) -> Option<glyphs::Glyph> {
        if self.col != Some(col) {
            return None;
        }
        let text = palette().text;
        Some(if font_size() > DEFAULT_FONT_SIZE { glyphs::sort_mark(text, self.ascending) } else { glyphs::chevron(12.0, text, if self.ascending { 2 } else { 1 }, 1.2) })
    }
}

/// A header cell for `render_th`: the title, then the sort mark. Its click handler toggles the
/// delegate's [`SortState`] and re-sorts.
pub fn th(id: impl Into<ElementId>, title: impl Into<SharedString>, mark: Option<glyphs::Glyph>) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(1.))
        .size_full()
        .plain_font()
        .text_color(palette().text)
        .cursor_pointer()
        .child(div().flex_none().child(ui::text(title)))
        .children(mark)
}

/// The fill is an opaque layer of its own under the cells: gpui-component's table shades the row
/// under the pointer by setting the row's background, which would hide a fill set there.
pub fn tr(id: impl Into<ElementId>, row_ix: usize, fill: Option<Hsla>, cx: &App) -> Stateful<Div> {
    let fill = fill.or_else(|| (row_ix % 2 == 1).then(|| cx.theme().table_even)).map(|c| cx.theme().table.blend(c));
    div().id(id).relative().when_some(fill, |d, c| d.child(div().id("row-fill").test_support().absolute().top_0().left_0().right_0().bottom(px(-1.)).bg(c)))
}

/// A delegate that mirrors its table's selected row.
pub trait Selects {
    fn set_selected(&mut self, row: Option<usize>);
}

/// Through every select and clear: a click, the arrow keys, Escape, or code.
pub fn follow_selection<D: TableDelegate + Selects>(table: &Entity<TableState<D>>, cx: &mut App) {
    cx.subscribe(table, |t, e: &TableEvent, cx| {
        let row = match e {
            TableEvent::SelectRow(ix) => Some(*ix),
            TableEvent::ClearSelection => None,
            _ => return,
        };
        t.update(cx, |t, cx| {
            t.delegate_mut().set_selected(row);
            cx.notify();
        });
    })
    .detach();
}

/// Read-only rows of text under fixed columns, in the order given. `id` names the rows.
pub struct TextRows {
    pub id: &'static str,
    pub rows: Vec<Vec<String>>,
    pub columns: Vec<Column>,
    pub selected: Option<usize>,
}

impl Selects for TextRows {
    fn set_selected(&mut self, row: Option<usize>) {
        self.selected = row;
    }
}

impl TableDelegate for TextRows {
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
        let title = self.columns[col_ix].name.clone();
        th(("th", col_ix), title.clone(), None).test_text(title)
    }

    fn render_tr(&mut self, row_ix: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> Stateful<Div> {
        tr((self.id, row_ix), row_ix, (self.selected == Some(row_ix)).then(ui::selection), cx)
    }

    fn render_td(&mut self, row_ix: usize, col_ix: usize, _: &mut Window, _: &mut Context<TableState<Self>>) -> impl IntoElement {
        let text = self.rows.get(row_ix).map(|r| r[col_ix].clone()).unwrap_or_default();
        text_cell(text)
    }
}

pub fn text_cell(text: String) -> Div {
    div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().plain_font().text_color(palette().text).child(ui::text(text))
}

/// A tick when true, nothing when false.
pub fn tick(value: bool) -> Div {
    tick_in(value, palette().text)
}

pub fn tick_in(value: bool, color: Hsla) -> Div {
    div().flex().size_full().items_center().justify_center().when(value, |d| d.child(glyphs::tick(14.0 + ui::font_growth() as f32, color)))
}

/// Each column wants its width, and never goes narrower than its own title and `padding`, a third
/// of its width, or 24.
fn title_widths(columns: Vec<Column>, widths: &[f32], padding: f32, cx: &App) -> Vec<Column> {
    columns
        .into_iter()
        .enumerate()
        .map(|(i, c)| match widths.get(i) {
            Some(&w) => {
                let header_min = ui::text_width(&c.name, ui::font_size(), false, cx) + padding;
                c.width(px(w.max(header_min))).min_width(px(24f32.max(w / 3.0).max(header_min)))
            }
            None => c,
        })
        .collect()
}

/// None narrower than its title or a third of its weight.
pub fn distribute_widths(columns: Vec<Column>, weights: &[f32], cx: &App) -> Vec<Column> {
    title_widths(columns, weights, 10.0, cx)
}

/// As [`distribute_widths`], but a title may be cut: a column may go down to 24.
pub fn exact_widths(columns: Vec<Column>, weights: &[f32]) -> Vec<Column> {
    columns
        .into_iter()
        .enumerate()
        .map(|(i, c)| match weights.get(i) {
            Some(&w) => c.width(px(ui::wide(w))).min_width(px(24.)),
            None => c,
        })
        .collect()
}

/// Initial widths, none narrower than its title or a third of the width.
pub fn set_widths(columns: Vec<Column>, widths: &[f32], cx: &App) -> Vec<Column> {
    title_widths(columns, widths, 18.0, cx)
}

/// The most width of a column that nothing bounds.
pub const UNBOUNDED: f32 = i32::MAX as f32;

/// Fit `columns`, each a (least, preferred, most) width, into `target`. With less room each gives
/// up its share of what it has above its least; with more, each takes its share of what it may
/// still grow. The last takes up the rounding.
pub fn fit_widths(columns: &[(f32, f32, f32)], target: f32) -> Vec<f32> {
    let preferred: f64 = columns.iter().map(|c| f64::from(c.1)).sum();
    let grow = f64::from(target) >= preferred;
    let bounds: Vec<(f64, f64)> = columns.iter().map(|&(least, pref, most)| if grow { (f64::from(pref), f64::from(most)) } else { (f64::from(least), f64::from(pref)) }).collect();
    let (mut lower, mut upper) = bounds.iter().fold((0., 0.), |(l, u), b| (l + b.0, u + b.1));
    let mut target = f64::from(target).clamp(lower, upper);
    bounds
        .iter()
        .map(|&(lo, hi)| {
            let size = if lower == upper { lo } else { (lo + (target - lower) / (upper - lower) * (hi - lo)).round() };
            target -= size;
            lower -= lo;
            upper -= hi;
            size as f32
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{UNBOUNDED, fit_widths};

    #[test]
    fn columns_share_the_room_as_a_jtable_does() {
        let cols = [(46.7, 140., UNBOUNDED), (100., 300., UNBOUNDED), (73.3, 220., UNBOUNDED)];
        assert_eq!(fit_widths(&cols, 660.), [140., 300., 220.], "the preferred widths when they fit");
        assert_eq!(fit_widths(&cols, 960.), [240., 400., 320.], "the extra shared alike");
        let narrow = fit_widths(&cols, 440.);
        assert_eq!(narrow.iter().sum::<f32>(), 440.);
        assert!(narrow[1] < 300. && narrow[0] < 140., "each gives up its share: {narrow:?}");
        assert_eq!(fit_widths(&cols, 10.), [47., 100., 73.], "never below the least widths");
        let pinned = [(15., 36., 36.), (15., 75., UNBOUNDED), (15., 70., 70.)];
        assert_eq!(fit_widths(&pinned, 600.), [36., 494., 70.], "only the unbounded column grows");
    }
}
