//! Suite-wide search across recorded traffic, in a window of its own. It runs on a background task,
//! and a new search replaces the last.

use std::sync::Arc;
use std::time::Duration;

use gpui_kit::base::ResizableState;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::menu::ContextMenuExt as _;
use gpui_kit::component::table::{Column, DataTable, TableDelegate, TableEvent, TableState};
use gpui_kit::*;
use rustsuite_core::core::{HttpMessage, LogEntry, SuiteContext};
use rustsuite_core::ui::{MessageActions, MessageEditorModel, SearchOptions, SearchWindow as Search, sentence};

use crate::message_editor::{MessageEditor, asks_ai, exchange_rows};
use crate::theme::{flat_table, palette};
use crate::ui::{self, DialogKind, UiFont as _};
use crate::{sections, windows};

const WIDTHS: [f32; 5] = [70.0, 200.0, 420.0, 60.0, 70.0];
const TERM_COLUMNS: usize = 32;

/// The entries, their rows' text, and how many items were looked through.
type Found = Result<(Vec<Arc<LogEntry>>, Vec<[String; 5]>, Option<usize>), String>;

/// Placed on `near`, or on the main window.
pub fn open(ctx: &Arc<SuiteContext>, near: Option<&Window>, cx: &mut App) -> Result<(AnyWindowHandle, Entity<SearchWindow>)> {
    let ctx = ctx.clone();
    windows::open(Search::TITLE, size(px(1000.), px(700.)), near, cx, move |window, cx| cx.new(|cx| SearchWindow::new(&ctx, window, cx)))
}

pub struct Results {
    entries: Vec<Arc<LogEntry>>,
    cells: Vec<[String; 5]>,
    columns: Vec<Column>,
    selected: Option<usize>,
}

impl flat_table::Selects for Results {
    fn set_selected(&mut self, row: Option<usize>) {
        self.selected = row;
    }
}

impl TableDelegate for Results {
    fn columns_count(&self, _: &App) -> usize {
        self.columns.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.entries.len()
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        self.columns[col_ix].clone()
    }

    fn render_th(&mut self, col_ix: usize, _: &mut Window, _: &mut Context<TableState<Self>>) -> impl IntoElement {
        flat_table::th(("th", col_ix), self.columns[col_ix].name.clone(), None)
    }

    fn render_tr(&mut self, row_ix: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> Stateful<Div> {
        flat_table::tr(("result", row_ix), row_ix, (self.selected == Some(row_ix)).then(ui::selection), cx)
    }

    fn render_td(&mut self, row_ix: usize, col_ix: usize, _: &mut Window, _: &mut Context<TableState<Self>>) -> impl IntoElement {
        flat_table::text_cell(self.cells.get(row_ix).map(|r| r[col_ix].clone()).unwrap_or_default())
    }
}

/// The option at `i` in [`Search::OPTION_LABELS`].
fn option(o: &mut SearchOptions, i: usize) -> &mut bool {
    match i {
        0 => &mut o.case_sensitive,
        1 => &mut o.regex,
        2 => &mut o.in_scope_only,
        3 => &mut o.negative,
        4 => &mut o.dynamic_update,
        5 => &mut o.request_headers,
        6 => &mut o.response_headers,
        7 => &mut o.request_body,
        _ => &mut o.response_body,
    }
}

pub struct SearchWindow {
    ctx: Arc<SuiteContext>,
    term: Entity<InputState>,
    options: SearchOptions,
    count: SharedString,
    table: Entity<TableState<Results>>,
    req_view: Entity<MessageEditor>,
    resp_view: Entity<MessageEditor>,
    /// Under the table, and between the viewers.
    dividers: [Entity<ResizableState>; 2],
    /// How many items the last search looked through, so a dynamic search knows when there is more.
    searched: usize,
    /// Searches started; only the last one's results are shown.
    runs: u64,
    running: bool,
    /// Rows shown in the viewers; only the last one's messages are.
    shown: u64,
    _subs: Vec<Subscription>,
}

impl SearchWindow {
    pub fn new(ctx: &Arc<SuiteContext>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let term = cx.new(|cx| ui::field_state("", window, cx));
        let columns = Search::COLUMNS.iter().enumerate().map(|(i, n)| flat_table::column(*n, n, i == 0)).collect();
        let columns = flat_table::distribute_widths(columns, &WIDTHS, cx);
        let table = cx.new(|cx| TableState::new(Results { entries: Vec::new(), cells: Vec::new(), columns, selected: None }, window, cx));
        flat_table::follow_selection(&table, cx);
        let req_view = cx.new(|cx| MessageEditor::new(Some(ctx.clone()), MessageEditorModel::REQUEST, false, window, cx));
        let resp_view = cx.new(|cx| MessageEditor::new(Some(ctx.clone()), MessageEditorModel::RESPONSE, false, window, cx));
        let subs = vec![
            cx.subscribe_in(&term, window, |this, _, e: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = e {
                    this.run(window, cx);
                }
            }),
            cx.subscribe_in(&table, window, |this, _, e: &TableEvent, window, cx| {
                if let TableEvent::SelectRow(row) = e {
                    this.show_selected(*row, window, cx);
                }
            }),
        ];
        let first = term.clone();
        window.defer(cx, move |window, cx| first.update(cx, |s, cx| s.focus(window, cx)));
        // Stops when the window closes and this view goes.
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(Search::DYNAMIC_PERIOD_MS)).await;
                if this.update_in(cx, |this, window, cx| this.tick(window, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        SearchWindow {
            ctx: ctx.clone(),
            term,
            options: SearchOptions::default(),
            count: sentence("0 results").into(),
            table,
            req_view,
            resp_view,
            dividers: [ui::divider(cx), ui::divider(cx)],
            searched: 0,
            runs: 0,
            running: false,
            shown: 0,
            _subs: subs,
        }
    }

    /// The field's text is searched as typed, not trimmed.
    fn run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let term = self.term.read(cx).value().to_string();
        let (ctx, options) = (self.ctx.clone(), self.options);
        self.runs += 1;
        self.running = true;
        let run = self.runs;
        cx.spawn_in(window, async move |this, cx| {
            let found = cx
                .background_executor()
                .spawn(async move {
                    Search::run(&ctx, &term, &options).map(|(kept, searched)| {
                        let cells = kept.iter().map(|e| Search::row_values(e)).collect();
                        (kept, cells, searched)
                    })
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| this.found(run, found, window, cx));
        })
        .detach();
    }

    fn found(&mut self, run: u64, found: Found, window: &mut Window, cx: &mut Context<Self>) {
        if run != self.runs {
            return;
        }
        self.running = false;
        let (entries, cells) = match found {
            Ok((entries, cells, searched)) => {
                if let Some(n) = searched {
                    self.searched = n;
                }
                self.count = Search::count_label(entries.len()).into();
                (entries, cells)
            }
            Err(message) => {
                ui::message_dialog(window, cx, DialogKind::Error, Search::TITLE, message);
                (Vec::new(), Vec::new())
            }
        };
        self.table.update(cx, |t, cx| {
            let d = t.delegate_mut();
            d.entries = entries;
            d.cells = cells;
            d.selected = None;
            t.clear_selection(cx);
            t.refresh(cx);
            cx.notify();
        });
        cx.notify();
    }

    /// With "Dynamic update" ticked, search again when the store holds another number of items.
    fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.running && Search::should_rerun(&self.options, true, self.ctx.store().size(), self.searched) {
            self.run(window, cx);
        }
    }

    fn show_selected(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = self.table.read(cx).delegate().entries.get(row).cloned() else { return };
        self.shown += 1;
        let shown = self.shown;
        cx.spawn_in(window, async move |this, cx| {
            let svc = e.service().clone();
            let (req, resp) = cx.background_executor().spawn(async move { (e.request(), e.response()) }).await;
            let _ = this.update(cx, |this, cx| {
                if shown != this.shown {
                    return;
                }
                let copy = |m: Option<&HttpMessage>| m.map_or_else(|| HttpMessage::new(Vec::new()), HttpMessage::copy);
                let related = req.as_deref().cloned();
                this.req_view.update(cx, |v, cx| v.set_message(Some(svc.clone()), Some(copy(req.as_deref())), None, cx));
                this.resp_view.update(cx, |v, cx| v.set_message(Some(svc), Some(copy(resp.as_deref())), related, cx));
            });
        })
        .detach();
    }

    fn hand_to(&self, tool: &str, cx: &App) {
        let d = self.table.read(cx).delegate();
        if let Some(e) = d.selected.and_then(|row| d.entries.get(row)) {
            self.ctx.send_entry(tool, e);
        }
    }

    fn check(&self, i: usize, cx: &Context<Self>) -> ui::Check {
        let mut o = self.options;
        let this = cx.entity().downgrade();
        ui::check(("search-option", i), Search::OPTION_LABELS[i], *option(&mut o, i)).on_change(move |on, _, cx| {
            let _ = this.update(cx, |v, cx| {
                *option(&mut v.options, i) = on;
                cx.notify();
            });
        })
    }
}

impl Render for SearchWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette();
        let go = ui::button("search-go", "Go").on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.run(window, cx)));
        let term_row = div()
            .flex()
            .items_center()
            .child(div().flex_none().w(px(ui::columns_width(TERM_COLUMNS, cx))).child(ui::field(&self.term)))
            .child(div().flex_none().w(px(5.)))
            .child(go);
        let option_row = div().flex().items_center().children((0..5).flat_map(|i| [self.check(i, cx).into_any_element(), div().flex_none().w(px(12.)).into_any_element()]));
        let search = sections::column(0.0, [sections::caption("Search").into_any_element(), term_row.into_any_element(), option_row.into_any_element()]);
        let locations = div().grid().grid_cols(2).gap_x(px(12.)).gap_y(px(2.)).children((5..9).map(|i| self.check(i, cx)));
        let locations = sections::column(0.0, [sections::caption("Locations").into_any_element(), locations.into_any_element()]);
        let north = div().flex().flex_none().gap(px(30.)).child(div().flex_none().child(search)).child(div().flex_1().min_w_0().child(locations));
        let (ctx, rows, me) = (self.ctx.clone(), self.table.clone(), cx.entity().downgrade());
        let table = ui::table_box(flat_table::style(DataTable::new(&self.table)))
            .id("search-results")
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                if asks_ai(&this.ctx, e) {
                    cx.stop_propagation();
                    this.hand_to(MessageActions::AGENT, cx);
                }
            }))
            .context_menu(move |menu, _, cx| {
                let chosen = rows.update(cx, |t, cx| {
                    let row = t.right_clicked_row().or(t.selected_row()).filter(|row| *row < t.delegate().entries.len());
                    if let Some(row) = row {
                        t.set_selected_row(row, cx);
                    }
                    row
                });
                if chosen.is_none() {
                    return menu;
                }
                let me = me.clone();
                exchange_rows(menu, &ctx, &MessageActions::EXCHANGE, move |tool, cx| {
                    let _ = me.update(cx, |this, cx| this.hand_to(tool, cx));
                })
            });
        let detail = ui::split(&self.dividers[1], Axis::Horizontal, 0.5, self.req_view.clone(), self.resp_view.clone());
        let count = div().flex_none().plain_font().text_color(p.text).child(self.count.clone());
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(6.))
            .p(px(10.))
            .bg(p.bg)
            .child(north)
            .child(div().flex_1().min_h_0().child(ui::split(&self.dividers[0], Axis::Vertical, 0.45, table, detail)))
            .child(count)
    }
}
