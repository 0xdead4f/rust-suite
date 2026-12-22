//! The event log: the newest alert on top, with Clear under it.

use std::sync::Arc;

use gpui_kit::component::table::{Column, DataTable, TableDelegate, TableState};
use gpui_kit::*;
use rustsuite_core::core::{Alert, AlertListener, SuiteContext};
use rustsuite_core::ui::AlertsPanel as Log;

use crate::bridge;
use crate::theme::{flat_table, palette};
use crate::ui;

/// Oldest first, as the context keeps them.
pub struct Alerts {
    alerts: Vec<Arc<Alert>>,
    columns: Vec<Column>,
    selected: Option<usize>,
}

impl flat_table::Selects for Alerts {
    fn set_selected(&mut self, row: Option<usize>) {
        self.selected = row;
    }
}

impl TableDelegate for Alerts {
    fn columns_count(&self, _: &App) -> usize {
        self.columns.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.alerts.len()
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        self.columns[col_ix].clone()
    }

    fn render_th(&mut self, col_ix: usize, _: &mut Window, _: &mut Context<TableState<Self>>) -> impl IntoElement {
        flat_table::th(("th", col_ix), self.columns[col_ix].name.clone(), None)
    }

    fn render_tr(&mut self, row_ix: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> Stateful<Div> {
        flat_table::tr(("alert", row_ix), row_ix, (self.selected == Some(row_ix)).then(ui::selection), cx)
    }

    fn render_td(&mut self, row_ix: usize, col_ix: usize, _: &mut Window, _: &mut Context<TableState<Self>>) -> impl IntoElement {
        flat_table::text_cell(Log::value_at(&self.alerts, row_ix, col_ix))
    }
}

pub struct AlertsPanel {
    ctx: Arc<SuiteContext>,
    table: Entity<TableState<Alerts>>,
    listener: Arc<dyn AlertListener>,
}

impl AlertsPanel {
    pub fn new(ctx: &Arc<SuiteContext>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let columns = Log::COLUMNS.iter().enumerate().map(|(i, n)| flat_table::column(*n, n, i == 0)).collect();
        let columns = flat_table::distribute_widths(columns, &Log::WIDTHS, cx);
        let rows = Alerts { alerts: ctx.alerts(), columns, selected: None };
        let table = cx.new(|cx| TableState::new(rows, window, cx));
        flat_table::follow_selection(&table, cx);
        let poster = bridge::connect(cx, |this: &mut AlertsPanel, _: Vec<()>, cx| this.alerted(cx));
        let listener: Arc<dyn AlertListener> = Arc::new(move |_: &Arc<Alert>| {
            poster.post(());
        });
        ctx.add_alert_listener(listener.clone());
        AlertsPanel { ctx: ctx.clone(), table, listener }
    }

    fn refresh(&mut self, cx: &mut Context<Self>) -> usize {
        let alerts = self.ctx.alerts();
        let n = alerts.len();
        self.table.update(cx, |t, cx| {
            t.delegate_mut().alerts = alerts;
            t.clear_selection(cx);
            t.refresh(cx);
            cx.notify();
        });
        n
    }

    fn alerted(&mut self, cx: &mut Context<Self>) {
        if self.refresh(cx) > 0 {
            self.table.update(cx, |t, cx| t.scroll_to_row(0, cx));
        }
    }

    fn clear(&mut self, cx: &mut Context<Self>) {
        self.ctx.clear_alerts();
        self.refresh(cx);
    }
}

impl Drop for AlertsPanel {
    fn drop(&mut self) {
        self.ctx.remove_alert_listener(&self.listener);
    }
}

impl Render for AlertsPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let clear = ui::button("alerts-clear", Log::CLEAR).on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.clear(cx)));
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(palette().bg)
            .child(div().flex_1().min_h_0().child(ui::table_box(flat_table::style(DataTable::new(&self.table)))))
            .child(div().flex().flex_none().pl(px(6.)).pt(px(4.)).pb(px(4.)).child(clear))
    }
}
