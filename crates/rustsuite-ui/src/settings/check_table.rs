//! A settings table of named rows with tick-box columns: a header box sets its whole column, a
//! locked row shows a padlock, and Up and Down reorder the rows.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::*;
use rustsuite_core::ui::{CHECK_TABLE_HEADER, CheckGrid, CheckRows, check_table_move, column_state};

use crate::glyphs::{Cap, Glyph, Join};
use crate::theme::check_icon::check_icon;
use crate::theme::flat_button::FlatButton;
use crate::theme::{is_dark, palette};
use crate::ui;

/// `widths` are the padlock column's (0 for none), the name column's, then each tick column's, at
/// 11px.
pub struct CheckTable {
    rows: Rc<dyn CheckRows>,
    first: SharedString,
    ticks: Vec<SharedString>,
    grid: CheckGrid,
    selected: Option<usize>,
    origin: Rc<Cell<Point<Pixels>>>,
}

impl CheckTable {
    pub fn new(rows: Rc<dyn CheckRows>, first: &str, ticks: &[&str], widths: &[i32]) -> Self {
        CheckTable {
            rows,
            first: SharedString::from(first.to_string()),
            ticks: ticks.iter().map(|t| SharedString::from(t.to_string())).collect(),
            grid: CheckGrid::new(widths, ui::font_growth()),
            selected: None,
            origin: Rc::new(Cell::new(Point::default())),
        }
    }

    /// Up (-1) or down (1), unless that passes a locked row.
    fn move_by(&mut self, by: i32, cx: &mut Context<Self>) {
        if let Some(to) = check_table_move(self.rows.as_ref(), self.selected, by) {
            self.selected = Some(to);
        }
        cx.notify();
    }

    fn grid(&self, cx: &mut Context<Self>) -> Div {
        let p = palette();
        let g = &self.grid;
        let fs = ui::font_size();
        let (ascent, descent) = ui::font_metrics(fs, false, cx);
        let fm_height = (ascent + descent).ceil() as i32;
        let base = ((CHECK_TABLE_HEADER - fm_height) / 2) as f32 + ascent;
        let rows = self.rows.as_ref();
        let total = g.total() as f32;
        let mut grid = div().relative().flex_none().w(px(total)).h(px(g.height(rows.count()) as f32)).overflow_hidden();
        grid = grid
            .child(div().absolute().left_0().top_0().w(px(total)).h(px(CHECK_TABLE_HEADER as f32)).bg(p.surface))
            .child(div().absolute().left_0().top(px(CHECK_TABLE_HEADER as f32)).w(px(total)).h(px(1.)).bg(p.border));
        for c in 1..g.widths.len() {
            let x = g.left(c) as f32;
            if x > 0.0 {
                grid = grid.child(div().absolute().left(px(x)).top_0().w(px(1.)).h(px(CHECK_TABLE_HEADER as f32)).bg(p.border));
            }
            if c == 1 {
                grid = grid.child(ui::text_at(self.first.clone(), x + if x == 0.0 { 8.0 } else { 4.0 }, base, fs, false, p.text, cx));
                continue;
            }
            let state = column_state(rows, c - 2);
            let by = ((CHECK_TABLE_HEADER - g.boxed) / 2) as f32;
            let mark = if state >= 0 { check_icon(false, state == 1, true, false) } else { mixed(g.boxed) };
            grid = grid.child(div().absolute().left(px(x + 5.0)).top(px(by)).child(mark));
            if let Some(t) = self.ticks.get(c - 2) {
                grid = grid.child(ui::text_at(t.clone(), x + 29.0 + ui::font_growth() as f32, base, fs, false, p.text, cx));
            }
        }
        let row_h = g.row as f32;
        for r in 0..rows.count() {
            let y = (CHECK_TABLE_HEADER + 1) as f32 + r as f32 * row_h;
            let bg = if self.selected == Some(r) {
                ui::selection()
            } else if r % 2 == 0 {
                p.content
            } else if is_dark() {
                p.bg
            } else {
                p.accent_faint
            };
            grid = grid.child(div().absolute().left_0().top(px(y)).w(px(total)).h(px(row_h)).bg(bg));
            if rows.locked(r) && g.widths[0] > 0 {
                grid = grid.child(div().absolute().left(px((g.widths[0] / 2 - 2) as f32)).top(px(y + 4.0)).child(padlock()));
            }
            let l1 = g.left(1) as f32;
            let name_base = y + ((g.row - fm_height) / 2) as f32 + ascent;
            grid = grid.child(ui::text_at(rows.name(r), l1 + if l1 == 0.0 { 8.0 } else { 4.0 }, name_base, fs, false, p.text, cx));
            for c in 0..self.ticks.len() {
                if rows.has(r, c) {
                    let top = y + ((g.row - g.boxed) / 2) as f32;
                    grid = grid.child(div().absolute().left(px(g.left(c + 2) as f32 + 5.0)).top(px(top)).child(check_icon(false, rows.get(r, c), !rows.fixed(r, c), false)));
                }
            }
        }
        let origin = self.origin.clone();
        grid.child(canvas(move |bounds, _, _| origin.set(bounds.origin), |_, _, _, _| {}).absolute().size_full()).on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, e: &MouseDownEvent, _, cx| {
                let o = this.origin.get();
                let (x, y) = (f32::from(e.position.x - o.x).floor() as i32, f32::from(e.position.y - o.y).floor() as i32);
                this.selected = this.grid.press(this.rows.as_ref(), this.ticks.len(), this.selected, x, y);
                cx.notify();
            }),
        )
    }
}

/// The header box of a column whose boxes differ.
fn mixed(boxed: i32) -> Glyph {
    let b = boxed as f32;
    Glyph::new(&format!("checktable-mixed-{boxed}"), b, b, palette().control, |g| {
        g.round_rect(0.0, 0.0, b, b, 6.0, true);
    })
    .layer(&format!("checktable-mixed-bar-{boxed}"), white(), |g| {
        g.rect(3.0, (boxed / 2 - 1) as f32, b - 6.0, 2.0, true);
    })
}

fn padlock() -> Glyph {
    Glyph::new("checktable-padlock", 11.0, 10.0, palette().text, |g| {
        g.stroke(1.0, Cap::Butt, Join::Miter);
        g.arc(3.0, 0.0, 5.0, 7.0, 0.0, 180.0);
        g.round_rect(0.5, 4.5, 10.0, 5.0, 2.0, false);
        g.rect(5.0, 6.0, 1.0, 2.0, true);
    })
}

impl Render for CheckTable {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let width = ui::sized_alike(73.0, &["Up", "Down"], true, cx);
        let button = |id: &'static str, text: &'static str| FlatButton::new(id, text).w(px(width)).h(px(ui::tall(22.)));
        let up = button("check-table-up", "Up").on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.move_by(-1, cx)));
        let down = button("check-table-down", "Down").on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.move_by(1, cx)));
        div().flex().flex_none().items_start().child(self.grid(cx)).child(div().pl(px(5.)).child(ui::button_column(vec![up, down])))
    }
}
