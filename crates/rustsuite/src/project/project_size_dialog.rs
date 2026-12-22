//! Project > Project size: what takes up the room in the project.

use std::sync::Arc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::table::{Column, DataTable, TableState};
use gpui_kit::*;
use rustsuite_core::core::SuiteContext;
use rustsuite_core::ui::{ProjectSizeDialog, ProjectSizeRow};
use rustsuite_ui::theme::flat_table::{self, TextRows};
use rustsuite_ui::theme::palette;
use rustsuite_ui::ui::{self, UiFont as _};

use super::state_io::in_background;

const WIDTH: f32 = 560.;

pub fn show(ctx: &Arc<SuiteContext>, window: &mut Window, cx: &mut App) {
    let ctx = ctx.clone();
    in_background(
        window,
        cx,
        move || {
            let rows = ProjectSizeDialog::rows(&ctx);
            let note = ProjectSizeDialog::note(&ctx, &rows);
            (rows, note)
        },
        |r, window, cx| {
            if let Ok((rows, note)) = r {
                open(rows, note, window, cx);
            }
        },
    );
}

pub fn open(rows: Vec<ProjectSizeRow>, note: String, window: &mut Window, cx: &mut App) {
    let height = 260f32.min(40. + rows.len() as f32 * 22.);
    let table = cx.new(|cx| TableState::new(size_rows(&rows, cx), window, cx));
    flat_table::follow_selection(&table, cx);
    let note = SharedString::from(note);
    window.open_dialog(cx, move |dialog, _, _| {
        let p = palette();
        let close = ui::button("project-size-close-button", "Close").on_click(|_, window, cx| window.close_dialog(cx));
        dialog.title(ProjectSizeDialog::TITLE).w(px(WIDTH + 32.)).bg(p.bg).overlay_closable(false).child(
            div()
                .id("project-size")
                .flex()
                .flex_col()
                .gap(px(10.))
                .plain_font()
                .line_height(px(ui::font_height()))
                .text_color(p.text)
                .child(div().w(px(WIDTH)).h(px(height)).child(ui::table_box(flat_table::style(DataTable::new(&table)))))
                .child(div().w(px(WIDTH)).child(ui::text(note.clone())))
                .child(div().flex().justify_end().pt(px(8.)).child(div().id("project-size-close").test_support().child(close))),
        )
    });
}

fn size_rows(rows: &[ProjectSizeRow], cx: &App) -> TextRows {
    let columns = ProjectSizeDialog::COLUMNS.iter().enumerate().map(|(i, n)| flat_table::column(*n, n, i == 0)).collect();
    let weights = ProjectSizeDialog::WIDTHS.map(|w| w as f32);
    let columns: Vec<Column> = flat_table::distribute_widths(columns, &weights, cx);
    let wanted: f32 = columns.iter().map(|c| c.width.as_f32()).sum();
    let k = (WIDTH - 2.) / wanted;
    let columns = columns
        .into_iter()
        .map(|c| {
            let w = c.width.as_f32();
            c.width(px((w * k).floor()))
        })
        .collect();
    TextRows { id: "size-row", rows: rows.iter().map(|r| ProjectSizeDialog::cells(r).into()).collect(), columns, selected: None }
}
