//! The window of one attack: its results live, or read back from a file ([`open_saved`]).
//! The engine reports from its threads through [`ResultsWindow::sink`].

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::BufWriter;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use gpui_kit::base::ResizableState;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::table::{Column, TableDelegate, TableState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rustsuite_core::core::{HttpMessage, HttpService, LogEntry, SuiteContext};
use rustsuite_core::intruder::{
    AttackFile, AttackFilter, AttackType, AttackWindow, CellValue, ColumnClass, EXTENSION, IntruderSettings, IntruderTool as Tool, Result as AttackResult, ResultsWindow as Model,
};
use rustsuite_core::ui::{FileFilter, ListSelection, MessageActions, MessageEditorModel, RowSelection, RowSorter};
use rustsuite_ui::bridge::{self, Poster};
use rustsuite_ui::client_frame;
use rustsuite_ui::empty_state;
use rustsuite_ui::file_chooser::FileChooser;
use rustsuite_ui::glyphs::{self, Cap, Glyph, IconButton, Join};
use rustsuite_ui::message_editor::{MessageEditor, asks_ai, exchange_rows};
use rustsuite_ui::message_pair::MessagePair;
use rustsuite_ui::notice_dialog::{Kind, NoticeDialog};
use rustsuite_ui::resource_pool_panel::ResourcePoolPanel;
use rustsuite_ui::side_dock::{self, DockState, Item};
use rustsuite_ui::theme::check_icon::check_icon;
use rustsuite_ui::theme::flat_tabbed_pane::{FlatTab, FlatTabs};
use rustsuite_ui::theme::{self, flat_table, palette};
use rustsuite_ui::ui::{self, BarPart, DialogKind, OptionDialog, Trigger, UiFont as _};
use rustsuite_ui::{settings_dialog, shell, windows};

use crate::attack_filter_dialog;
use crate::intruder_tool::AttackSource;
use crate::util::{Fit, Fitted, fitted_table};
use crate::{Changed, OptionsPanel, PayloadsPanel, PositionsPanel, TargetPanel};

pub enum Event {
    Total(usize),
    Result(Box<AttackResult>),
    Finished,
    AutoPaused(i32),
    /// From outside the window.
    Paused(bool),
    Stopped,
}

struct Sink(Poster<Event>);

impl AttackWindow for Sink {
    fn set_total(&self, total: usize) {
        self.0.post(Event::Total(total));
    }

    fn add_result(&self, result: AttackResult) {
        self.0.post(Event::Result(Box::new(result)));
    }

    fn finished(&self) {
        self.0.post(Event::Finished);
    }

    fn auto_paused(&self, number: i32) {
        self.0.post(Event::AutoPaused(number));
    }

    fn paused(&self, on: bool) {
        self.0.post(Event::Paused(on));
    }

    fn stopped(&self) {
        self.0.post(Event::Stopped);
    }
}

/// What follows a save, told whether the attack was saved.
type AfterSave = Box<dyn FnOnce(&mut ResultsWindow, bool, &mut Window, &mut Context<ResultsWindow>)>;

type Repeat = Rc<dyn Fn(&mut Window, &mut App)>;

/// Repeats the attack from the panes given.
type Again = Rc<dyn Fn(AttackSource, &mut Window, &mut App)>;

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

fn decode(hex: &str) -> Hsla {
    theme::hex(u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0))
}

/// Rows are kept in `rows`; `view` holds the model rows shown, and `selection` the view rows picked.
pub struct ResultRows {
    rows: Vec<AttackResult>,
    cells: Vec<Vec<CellValue>>,
    names: Vec<String>,
    classes: Vec<ColumnClass>,
    /// The model columns shown, in the model's order.
    shown: Vec<usize>,
    fitted: Fitted,
    view: Vec<usize>,
    sorter: RowSorter,
    view_filter: AttackFilter,
    /// Colours by request number.
    highlights: HashMap<i32, Hsla>,
    selection: ListSelection,
    /// The comment being typed: its model row and the field.
    editing: Option<(usize, Entity<InputState>)>,
    window: WeakEntity<ResultsWindow>,
}

impl ResultRows {
    fn new(names: Vec<String>, classes: Vec<ColumnClass>, window: WeakEntity<ResultsWindow>) -> Self {
        // Sorted twice is descending: the latest result is on the top row while an attack runs.
        let mut sorter = RowSorter::default();
        sorter.toggle_sort_order(0);
        sorter.toggle_sort_order(0);
        let mut rows = ResultRows {
            rows: Vec::new(),
            cells: Vec::new(),
            names,
            classes,
            shown: Vec::new(),
            fitted: Fitted::new(Vec::new(), Vec::new()),
            view: Vec::new(),
            sorter,
            view_filter: AttackFilter::new(),
            highlights: HashMap::new(),
            selection: ListSelection::default(),
            editing: None,
            window,
        };
        rows.default_columns();
        rows
    }

    fn default_columns(&mut self) {
        self.shown = (0..self.names.len()).filter(|c| !Model::OPTIONAL.contains(c)).collect();
        self.refit();
    }

    /// The last column shown cannot be hidden.
    fn set_shown(&mut self, column: usize, show: bool) {
        if show == self.shown.contains(&column) {
            return;
        }
        if !show {
            if self.shown.len() > 1 {
                self.shown.retain(|&c| c != column);
            }
        } else {
            self.shown.push(column);
            self.shown.sort_unstable();
        }
        self.refit();
    }

    fn refit(&mut self) {
        let widths = Model::widths(self.names.len() - Model::FIXED);
        let columns =
            self.shown.iter().enumerate().map(|(i, &c)| flat_table::column(format!("c{c}"), &rustsuite_core::ui::sentence(&self.names[c]), i == 0).min_width(px(0.))).collect();
        self.fitted.refit(columns, self.shown.iter().map(|&c| (widths[c], false)).collect());
    }

    fn keeps(&self, m: usize) -> bool {
        let r = &self.rows[m];
        let comment = Model::text(&self.cells[m][Model::COMMENT]);
        self.view_filter.accepts(r, Some(&comment), self.highlights.contains_key(&r.number))
    }

    fn resort(&mut self) {
        let order = Model::sorted(&self.cells, &self.classes, self.sorter.sort_keys());
        let view: Vec<usize> = if self.view_filter.all() { order } else { order.into_iter().filter(|&m| self.keeps(m)).collect() };
        self.selection = RowSorter::carry(&self.selection, &self.view, &view);
        self.view = view;
    }

    /// Puts the rows from model row `from` on where [`resort`](Self::resort) would.
    /// While comments count, every row is filtered anew: one may have been typed since.
    ///
    /// ponytail: a `Vec::insert` per new row, O(new x shown); merge the new rows in one pass if
    /// batches grow to thousands.
    fn sort_in(&mut self, from: usize) {
        let keys = self.sorter.sort_keys();
        if self.view_filter.notes_only || keys.iter().any(|k| k.column == Model::COMMENT) {
            return self.resort();
        }
        let old = self.view.clone();
        for m in from..self.rows.len() {
            if self.view_filter.all() || self.keeps(m) {
                let at = self.view.partition_point(|&v| Model::compare_rows(&self.cells, &self.classes, keys, v, m).is_lt());
                self.view.insert(at, m);
            }
        }
        self.selection = RowSorter::carry(&self.selection, &old, &self.view);
    }

    fn first_selected(&self) -> Option<usize> {
        self.selection.first().and_then(|v| self.view.get(v).copied())
    }

    fn chosen(&self) -> Vec<usize> {
        self.selection.rows().iter().filter_map(|&v| self.view.get(v).copied()).collect()
    }

    fn text_cell(text: String, color: Hsla) -> Div {
        div().w_full().plain_font().whitespace_nowrap().overflow_hidden().text_ellipsis().text_color(color).child(ui::text(text))
    }
}

impl Fit for ResultRows {
    fn fitted(&mut self) -> &mut Fitted {
        &mut self.fitted
    }
}

fn header_cell(id: impl Into<ElementId>, title: SharedString, mark: Option<Glyph>) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(1.))
        .size_full()
        .plain_font()
        .text_color(palette().text)
        .cursor_pointer()
        .map(|d| ui::tooltip(d, "Click a column header to sort by that column"))
        .child(div().flex_none().child(ui::text(title)))
        .children(mark)
}

impl TableDelegate for ResultRows {
    fn columns_count(&self, _: &App) -> usize {
        self.shown.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.view.len()
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        self.fitted.columns[col_ix].clone()
    }

    fn render_th(&mut self, col_ix: usize, _: &mut Window, _: &mut Context<TableState<Self>>) -> impl IntoElement {
        let model = self.shown[col_ix];
        let mark = self.sorter.sort_keys().first().filter(|k| k.column == model).and_then(|k| flat_table::SortState { col: Some(col_ix), ascending: k.ascending }.mark(col_ix));
        let window = self.window.clone();
        header_cell(("results-th", col_ix), self.fitted.columns[col_ix].name.clone(), mark).on_click(move |_, _, cx| {
            let _ = window.update(cx, |w, cx| w.sort_by(model, cx));
        })
    }

    fn render_tr(&mut self, row_ix: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> Stateful<Div> {
        let on = row_ix < self.view.len() && self.selection.contains(row_ix);
        let tint = self.view.get(row_ix).and_then(|&m| self.highlights.get(&self.rows[m].number)).copied();
        // Below the last row (the striped filler) a press clears the selection.
        let row = (row_ix < self.view.len()).then_some(row_ix);
        let window = self.window.clone();
        flat_table::tr(("result", row_ix), row_ix, if on { Some(ui::selection()) } else { tint }, cx).on_mouse_down(MouseButton::Left, move |e, w, cx| {
            cx.stop_propagation();
            let (toggle, extend) = (e.modifiers.secondary(cx), e.modifiers.shift);
            let _ = window.update(cx, |v, cx| v.press_row(row, toggle, extend, w, cx));
        })
    }

    fn render_td(&mut self, row_ix: usize, col_ix: usize, _: &mut Window, _: &mut Context<TableState<Self>>) -> impl IntoElement {
        let (Some(&m), Some(&c)) = (self.view.get(row_ix), self.shown.get(col_ix)) else {
            return div().into_any_element();
        };
        if c == Model::COMMENT
            && let Some((row, field)) = &self.editing
            && *row == m
        {
            let window = self.window.clone();
            return div()
                .id("results-comment-editor")
                .w_full()
                .on_mouse_down_out(ui::end_typing(field))
                .capture_key_down(move |e, w, cx| {
                    if e.keystroke.key == "escape" {
                        cx.stop_propagation();
                        let _ = window.update(cx, |v, cx| v.end_comment(false, w, cx));
                    }
                })
                .child(Input::new(field).appearance(false).plain_font())
                .into_any_element();
        }
        let tinted = !self.selection.contains(row_ix) && self.highlights.contains_key(&self.rows[m].number);
        let color = if tinted { black() } else { palette().text };
        let value = &self.cells[m][c];
        let cell = if c == Model::ERROR || c == Model::TIMEOUT {
            Self::text_cell(if *value == CellValue::Bool(true) { "\u{2713}".into() } else { String::new() }, color)
        } else if self.classes[c] == ColumnClass::Boolean {
            let on = *value == CellValue::Bool(true);
            div().flex().size_full().items_center().justify_center().when(on, |d| d.child(glyphs::tick(14.0 + ui::font_growth() as f32, color)))
        } else {
            Self::text_cell(Model::text(value), color)
        };
        if c != Model::COMMENT {
            return cell.into_any_element();
        }
        let window = self.window.clone();
        cell.id(("results-comment", m))
            .on_mouse_down(MouseButton::Left, move |e, w, cx| {
                if e.click_count == 2 {
                    let window = window.clone();
                    // After the row's own press has picked the row and taken the focus.
                    w.defer(cx, move |w, cx| {
                        let _ = window.update(cx, |v, cx| v.edit_comment(m, w, cx));
                    });
                }
            })
            .into_any_element()
    }

    fn render_empty(&mut self, _: &mut Window, _: &mut Context<TableState<Self>>) -> impl IntoElement {
        div()
    }
}

struct AttackPanes {
    positions: Entity<PositionsPanel>,
    payloads: Entity<PayloadsPanel>,
    pool: Entity<ResourcePoolPanel>,
    options: Entity<OptionsPanel>,
}

pub struct ResultsWindow {
    suite: Option<Arc<SuiteContext>>,
    title: String,
    extra_names: Vec<String>,
    extra_classes: Vec<ColumnClass>,
    /// Opened from a file: there is nothing to pause or stop.
    saved: bool,
    table: Entity<TableState<ResultRows>>,
    focus: FocusHandle,
    pair: Entity<MessagePair>,
    divider: Entity<ResizableState>,
    dock: Entity<DockState>,
    viewer: RowSelection<usize>,
    /// The picked row's error, the table's tooltip.
    tip: Option<SharedString>,
    status: SharedString,
    /// The progress bar's maximum and value.
    progress: (usize, usize),
    pause_control: Option<Rc<dyn Fn(bool)>>,
    on_close: Option<Rc<dyn Fn()>>,
    repeat: Option<Repeat>,
    paused: bool,
    done: bool,
    save_to_project: bool,
    kept_with_project: bool,
    capture_filter: AttackFilter,
    apply_capture: bool,
    attack_config: Option<BTreeMap<String, String>>,
    views: Vec<&'static str>,
    view: usize,
    attack: Option<AttackPanes>,
    poster: Poster<Event>,
    _subs: Vec<Subscription>,
}

impl ResultsWindow {
    pub fn new(
        suite: Option<Arc<SuiteContext>>,
        title: String,
        extra_names: Vec<String>,
        extra_classes: Vec<ColumnClass>,
        saved: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let names = Model::column_names(&extra_names);
        let classes = (0..names.len()).map(|c| Model::column_class(c, &extra_classes)).collect();
        let rows = ResultRows::new(names, classes, cx.entity().downgrade());
        let table = cx.new(|cx| TableState::new(rows, window, cx).row_selectable(false));
        let req = cx.new(|cx| MessageEditor::new(suite.clone(), MessageEditorModel::REQUEST, false, window, cx));
        let resp = cx.new(|cx| MessageEditor::new(suite.clone(), MessageEditorModel::RESPONSE, false, window, cx));
        resp.update(cx, |e, cx| e.set_inspector_only(cx));
        let pair = cx.new(|cx| {
            let mut p = MessagePair::new(req, resp, cx);
            p.set_blank_background(palette().bg, cx);
            p
        });
        let poster = bridge::connect_in(window, cx, |v: &mut Self, events: Vec<Event>, window, cx| v.take(events, window, cx));
        let me = cx.entity().downgrade();
        client_frame::on_close(window, cx, move |window, cx| {
            let _ = me.update(cx, |v, cx| v.confirm_close(window, cx));
            false
        });
        ResultsWindow {
            suite,
            title,
            extra_names,
            extra_classes,
            saved,
            table,
            focus: cx.focus_handle(),
            pair,
            divider: ui::divider(cx),
            dock: DockState::new(cx),
            viewer: RowSelection::new(),
            tip: None,
            status: "Waiting".into(),
            progress: (1, 0),
            pause_control: None,
            on_close: None,
            repeat: None,
            paused: false,
            done: false,
            save_to_project: false,
            kept_with_project: false,
            capture_filter: AttackFilter::new(),
            apply_capture: false,
            attack_config: None,
            views: vec!["Results"],
            view: 0,
            attack: None,
            poster,
            _subs: Vec::new(),
        }
    }

    pub fn sink(&self) -> Arc<dyn AttackWindow> {
        Arc::new(Sink(self.poster.clone()))
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn column_titles(&self, cx: &App) -> Vec<String> {
        let d = self.table.read(cx).delegate();
        d.shown.iter().map(|&c| d.names[c].clone()).collect()
    }

    pub fn shown_rows(&self, cx: &App) -> Vec<Vec<String>> {
        let d = self.table.read(cx).delegate();
        d.view.iter().map(|&m| d.shown.iter().map(|&c| Model::text(&d.cells[m][c])).collect()).collect()
    }

    pub fn results(&self, cx: &App) -> Vec<AttackResult> {
        self.table.read(cx).delegate().rows.clone()
    }

    pub fn set_pause_control(&mut self, c: impl Fn(bool) + 'static) {
        self.pause_control = Some(Rc::new(c));
    }

    pub fn set_on_close(&mut self, r: impl Fn() + 'static) {
        self.on_close = Some(Rc::new(r));
    }

    pub fn set_save_to_project(&mut self, on: bool) {
        self.save_to_project = on;
    }

    fn take(&mut self, events: Vec<Event>, window: &mut Window, cx: &mut Context<Self>) {
        let mut added = Vec::new();
        for e in events {
            if let Event::Result(r) = e {
                added.push(*r);
                continue;
            }
            self.add_results(std::mem::take(&mut added), cx);
            match e {
                Event::Total(total) => self.set_total(total, cx),
                Event::Finished => self.finished(window, cx),
                Event::AutoPaused(number) => self.auto_paused(number, cx),
                Event::Paused(on) => self.show_paused(on, cx),
                Event::Stopped => {
                    self.done = true;
                    self.status = "Stopped".into();
                    cx.notify();
                }
                Event::Result(_) => {}
            }
        }
        self.add_results(added, cx);
    }

    pub fn set_total(&mut self, total: usize, cx: &mut Context<Self>) {
        self.progress = (total.max(1), 0);
        self.status = if self.saved { "Finished" } else { "Running" }.into();
        cx.notify();
    }

    pub fn add_results(&mut self, results: Vec<AttackResult>, cx: &mut Context<Self>) {
        if results.is_empty() {
            return;
        }
        self.progress.1 = (self.progress.1 + results.len()).min(self.progress.0);
        let (apply, capture, now) = (self.apply_capture, self.capture_filter.clone(), now_ms());
        self.table.update(cx, |t, cx| {
            let d = t.delegate_mut();
            let (columns, from) = (d.names.len(), d.rows.len());
            for r in results {
                if apply && !capture.accepts(&r, Some(""), false) {
                    continue;
                }
                d.cells.push(Model::row(&r, columns, now));
                d.rows.push(r);
            }
            d.sort_in(from);
            cx.notify();
        });
        self.follow_selection(cx);
        cx.notify();
    }

    pub fn finished(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.done = true;
        if self.save_to_project && !self.kept_with_project {
            self.save_with_project(
                window,
                cx,
                Box::new(|v, ok, _, _| {
                    if ok {
                        v.kept_with_project = true;
                    }
                }),
            );
        }
        self.progress.1 = self.progress.0;
        self.status = "Finished".into();
        cx.notify();
    }

    pub fn auto_paused(&mut self, number: i32, cx: &mut Context<Self>) {
        self.paused = true;
        self.status = format!("Paused at request {number}").into();
        cx.notify();
    }

    fn toggle_pause(&mut self, cx: &mut Context<Self>) {
        if let Some(c) = &self.pause_control {
            c(!self.paused);
        }
        self.show_paused(!self.paused, cx);
    }

    fn show_paused(&mut self, on: bool, cx: &mut Context<Self>) {
        self.paused = on;
        self.status = if on { "Paused" } else { "Running" }.into();
        cx.notify();
    }

    /// Adds the attack's positions as a tab and its other panes at the side. `again` starts an attack
    /// from these panes as they then stand.
    #[allow(clippy::too_many_arguments)]
    pub fn set_attack(
        &mut self,
        attack_type: AttackType,
        svc: &HttpService,
        marked: &str,
        update_host: bool,
        config: BTreeMap<String, String>,
        again: Option<Again>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = cx.new(|cx| TargetPanel::new(window, cx));
        target.update(cx, |t, cx| {
            t.set(Some(svc), window, cx);
            t.set_update_host_header(update_host, cx);
            t.lock(cx);
        });
        let positions = cx.new(|cx| PositionsPanel::new(window, cx));
        positions.update(cx, |p, cx| {
            p.set_target_row(target.clone(), cx);
            p.set_attack_type(attack_type, window, cx);
            p.set_marked_text(marked, window, cx);
            p.hide_start(cx);
        });
        if !self.views.contains(&"Positions") {
            self.views.push("Positions");
        }
        let payloads = cx.new(|cx| PayloadsPanel::new(window, cx));
        payloads.update(cx, |p, cx| p.follow(&positions, window, cx));
        let pool = cx.new(|cx| ResourcePoolPanel::new("attack", window, cx));
        let options = cx.new(|cx| OptionsPanel::new(window, cx));
        if let Some(s) = &self.suite {
            let settings = s.settings().clone();
            options.update(cx, |o, cx| o.apply_defaults(&settings, cx));
        }
        payloads.update(cx, |p, cx| p.apply(&Tool::under(&config, "payloads/"), window, cx));
        pool.update(cx, |p, cx| p.apply(&Tool::under(&config, "pool/"), window, cx));
        options.update(cx, |p, cx| p.apply(&Tool::under(&config, "settings/"), window, cx));
        payloads.update(cx, |_, cx| cx.subscribe_in(&positions, window, |p, positions, _: &Changed, window, cx| p.follow(positions, window, cx)).detach());
        self.attack_config = Some(config);
        // Whatever has been changed here since goes into the attack that Repeat starts.
        self.repeat = again.map(|again| {
            let source = AttackSource { target, positions: positions.clone(), payloads: payloads.clone(), options: options.clone(), pool: pool.clone() };
            Rc::new(move |window: &mut Window, cx: &mut App| again(source.clone(), window, cx)) as Rc<dyn Fn(&mut Window, &mut App)>
        });
        self.attack = Some(AttackPanes { positions, payloads, pool, options });
        cx.notify();
    }

    fn sort_by(&mut self, column: usize, cx: &mut Context<Self>) {
        self.table.update(cx, |t, cx| {
            let d = t.delegate_mut();
            d.sorter.toggle_sort_order(column);
            d.resort();
            cx.notify();
        });
        self.follow_selection(cx);
        cx.notify();
    }

    fn press_row(&mut self, row: Option<usize>, toggle: bool, extend: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        self.table.update(cx, |t, cx| {
            if t.delegate_mut().selection.press_at(row, toggle, extend) {
                cx.notify();
            }
        });
        self.follow_selection(cx);
        cx.notify();
    }

    fn key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.suite.as_ref().is_some_and(|s| asks_ai(s, e)) {
            cx.stop_propagation();
            let chosen = self.table.read(cx).delegate().chosen();
            self.hand_to(MessageActions::AGENT, &chosen, cx);
            return;
        }
        let m = &e.keystroke.modifiers;
        let (secondary, shift) = (m.secondary(cx), m.shift);
        let key = e.keystroke.key.clone();
        self.table.update(cx, |t, cx| {
            let d = t.delegate_mut();
            if let Some(to) = d.selection.key(d.view.len(), &key, secondary, shift) {
                t.scroll_to_row(to, cx);
            }
            cx.notify();
        });
        self.follow_selection(cx);
        cx.notify();
    }

    fn follow_selection(&mut self, cx: &mut Context<Self>) {
        let d = self.table.read(cx).delegate();
        let row = d.first_selected();
        if !self.viewer.changed(row, false, |m| d.rows.get(m).map(|_| m)) {
            return;
        }
        let result = row.and_then(|m| d.rows.get(m).cloned());
        self.show_selected(result, cx);
    }

    fn show_selected(&mut self, r: Option<AttackResult>, cx: &mut Context<Self>) {
        self.tip = r.as_ref().and_then(|r| r.error.clone()).filter(|e| !e.is_empty()).map(SharedString::from);
        let Some(r) = r else {
            self.pair.update(cx, |p, cx| p.set_blank(true, cx));
            return;
        };
        let (req, resp) = {
            let p = self.pair.read(cx);
            (p.request().clone(), p.response().clone())
        };
        let empty = || HttpMessage::new(Vec::new());
        let request = r.request.clone().unwrap_or_else(empty);
        req.update(cx, |e, cx| e.set_message(r.svc.clone(), Some(request), None, cx));
        match &r.response {
            Some(response) => resp.update(cx, |e, cx| e.set_message(r.svc.clone(), Some(response.clone()), r.request.clone(), cx)),
            None => resp.update(cx, |e, cx| e.set_message(r.svc.clone(), Some(empty()), None, cx)),
        }
        self.pair.update(cx, |p, cx| p.set_blank(false, cx));
    }

    fn default_columns(&mut self, cx: &mut Context<Self>) {
        self.table.update(cx, |t, cx| {
            t.delegate_mut().default_columns();
            t.refresh(cx);
            cx.notify();
        });
    }

    fn set_shown(&mut self, column: usize, show: bool, cx: &mut Context<Self>) {
        self.table.update(cx, |t, cx| {
            t.delegate_mut().set_shown(column, show);
            t.refresh(cx);
            cx.notify();
        });
    }

    fn highlight(&mut self, chosen: &[usize], colour: Option<Hsla>, cx: &mut Context<Self>) {
        self.table.update(cx, |t, cx| {
            let d = t.delegate_mut();
            for &m in chosen {
                let Some(number) = d.rows.get(m).map(|r| r.number) else { continue };
                if let Some(c) = colour {
                    d.highlights.insert(number, c);
                } else {
                    d.highlights.remove(&number);
                }
            }
            if d.view_filter.highlighted_only {
                d.resort();
            }
            cx.notify();
        });
        self.follow_selection(cx);
        cx.notify();
    }

    fn comment(&mut self, chosen: &[usize], typed: String, cx: &mut Context<Self>) {
        self.table.update(cx, |t, cx| {
            let d = t.delegate_mut();
            for &m in chosen {
                if let Some(row) = d.cells.get_mut(m) {
                    row[Model::COMMENT] = CellValue::Str(typed.clone());
                }
            }
            if d.view_filter.notes_only {
                d.resort();
            }
            cx.notify();
        });
        self.follow_selection(cx);
        cx.notify();
    }

    fn edit_comment(&mut self, m: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.end_comment(true, window, cx);
        let now = self.table.read(cx).delegate().cells.get(m).map(|r| Model::text(&r[Model::COMMENT])).unwrap_or_default();
        let field = cx.new(|cx| InputState::new(window, cx).default_value(now));
        let sub = cx.subscribe_in(&field, window, |v, _, e: &InputEvent, window, cx| {
            if matches!(e, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                v.end_comment(true, window, cx);
            }
        });
        self._subs = vec![sub];
        field.update(cx, |f, cx| f.focus(window, cx));
        self.table.update(cx, |t, cx| {
            t.delegate_mut().editing = Some((m, field));
            cx.notify();
        });
    }

    /// The rows are not filtered again until the next ones arrive.
    fn end_comment(&mut self, keep: bool, window: &mut Window, cx: &mut Context<Self>) {
        let editing = self.table.update(cx, |t, cx| {
            cx.notify();
            t.delegate_mut().editing.take()
        });
        let Some((m, field)) = editing else { return };
        self._subs.clear();
        if keep {
            let typed = field.read(cx).value().to_string();
            self.table.update(cx, |t, _| {
                if let Some(row) = t.delegate_mut().cells.get_mut(m) {
                    row[Model::COMMENT] = CellValue::Str(typed);
                }
            });
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn chosen_for_menu(&mut self, cx: &mut Context<Self>) -> Vec<usize> {
        let chosen = self.table.update(cx, |t, cx| {
            let Some(row) = t.right_clicked_row() else { return Vec::new() };
            // The selection shows the row; gpui-component's right-click outline is not wanted.
            t.set_right_clicked_row(None, cx);
            let d = t.delegate_mut();
            if row >= d.view.len() {
                return Vec::new();
            }
            if !d.selection.contains(row) {
                d.selection.select(row);
            }
            cx.notify();
            d.chosen()
        });
        self.follow_selection(cx);
        cx.notify();
        chosen
    }

    fn hand_to(&self, tool: &str, chosen: &[usize], cx: &App) {
        let Some(suite) = &self.suite else { return };
        let d = self.table.read(cx).delegate();
        let results: Vec<&AttackResult> = chosen.iter().filter_map(|&m| d.rows.get(m)).collect();
        MessageActions::send_each(suite, tool, &results, |r| match logged(suite, r).filter(|_| tool == MessageActions::FINDINGS) {
            Some(e) => suite.send_entry(tool, &e),
            None => suite.send_to(tool, r.svc.as_ref(), r.request.as_ref(), r.response.as_ref(), None),
        });
    }

    fn ask_filter(&mut self, capture: bool, window: &mut Window, cx: &mut Context<Self>) {
        let current = if capture { self.capture_filter.clone() } else { self.table.read(cx).delegate().view_filter.clone() };
        let me = cx.entity().downgrade();
        attack_filter_dialog::ask(capture, &current, window, cx, move |chosen, _, cx| {
            let _ = me.update(cx, |v, cx| v.set_filter(capture, chosen, cx));
        });
    }

    pub fn set_filter(&mut self, capture: bool, chosen: AttackFilter, cx: &mut Context<Self>) {
        if capture {
            self.capture_filter = chosen;
        } else {
            self.table.update(cx, |t, cx| {
                let d = t.delegate_mut();
                d.view_filter = chosen;
                d.resort();
                cx.notify();
            });
            self.follow_selection(cx);
        }
        cx.notify();
    }

    pub fn set_apply_capture(&mut self, on: bool, cx: &mut Context<Self>) {
        self.apply_capture = on;
        cx.notify();
    }

    fn choose_file(&mut self, title: &str, window: &mut Window, cx: &mut Context<Self>, then: impl FnOnce(&mut Self, &Path, &mut Window, &mut Context<Self>) + 'static) {
        let mut fc = FileChooser::new();
        fc.set_dialog_title(title);
        let me = cx.entity().downgrade();
        fc.show_save_dialog(window, cx, move |f, window, cx| {
            let Some(f) = f else { return };
            let _ = me.update(cx, |v, cx| then(v, &f, window, cx));
        });
    }

    fn in_background<T: Send + 'static>(
        window: &Window,
        cx: &mut Context<Self>,
        work: impl FnOnce() -> T + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let work = cx.background_executor().spawn(async move { work() });
        cx.spawn_in(window, async move |v, cx| {
            let outcome = work.await;
            let _ = v.update_in(cx, |v, window, cx| done(v, outcome, window, cx));
        })
        .detach();
    }

    fn export_csv(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.choose_file("Export results to CSV", window, cx, |v, f, window, cx| {
            let d = v.table.read(cx).delegate();
            let (f, names, cells) = (f.to_path_buf(), d.names.clone(), d.cells.clone());
            Self::in_background(
                window,
                cx,
                move || Model::write_file(&f, Model::csv_text(&names, &cells).as_bytes()),
                |_, written, window, cx| {
                    if let Err(msg) = written {
                        ui::message_dialog(window, cx, DialogKind::Info, "Message", format!("Export failed: {msg}"));
                    }
                },
            );
        });
    }

    fn save_responses(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.choose_file("Save server responses", window, cx, |v, f, window, cx| {
            let (f, name, rows) = (f.to_path_buf(), Model::file_name(f), v.results(cx));
            let write = move || {
                let (bytes, kept) = Model::responses_text(&rows);
                Model::write_file(&f, &bytes).map(|()| kept)
            };
            Self::in_background(window, cx, write, move |v, written, window, cx| {
                match written {
                    Ok(kept) => v.status = format!("Saved {kept} responses to {name}").into(),
                    Err(msg) => ui::message_dialog(window, cx, DialogKind::Error, "Save server responses", format!("Could not save the responses: {msg}")),
                }
                cx.notify();
            });
        });
    }

    fn save_configuration(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.choose_file("Save attack configuration", window, cx, |v, f, window, cx| {
            let text = Model::configuration_text(v.attack_config.as_ref().unwrap_or(&BTreeMap::new()), &v.title);
            match Model::write_file(f, text.as_bytes()) {
                Ok(()) => v.status = format!("Saved the configuration to {}", Model::file_name(f)).into(),
                Err(msg) => ui::message_dialog(window, cx, DialogKind::Error, "Save attack configuration", format!("Could not save the configuration: {msg}")),
            }
            cx.notify();
        });
    }

    /// The file is made at once, so that the next save with the project finds its name taken.
    fn write_attack(&self, f: &Path, window: &mut Window, cx: &mut Context<Self>, then: impl FnOnce(&mut Self, bool, &mut Window, &mut Context<Self>) + 'static) {
        let file = File::create(f).map_err(|e| format!("{}: {e}", f.display()));
        let (title, names, classes, rows) = (self.title.clone(), self.extra_names.clone(), self.extra_classes.clone(), self.results(cx));
        let write = move || AttackFile::write(&mut BufWriter::new(file?), Some(&title), &names, &classes, &rows).map_err(|e| e.to_string());
        Self::in_background(window, cx, write, |v, written, window, cx| {
            if let Err(msg) = &written {
                ui::message_dialog(window, cx, DialogKind::Error, "Save attack", format!("Could not save the attack: {msg}"));
            }
            then(v, written.is_ok(), window, cx);
        });
    }

    fn save_attack(&mut self, window: &mut Window, cx: &mut Context<Self>, then: AfterSave) {
        let then = Rc::new(RefCell::new(Some(then)));
        let mut fc = FileChooser::new();
        fc.set_dialog_title("save attack");
        fc.set_ask_to_replace(false);
        fc.set_file_filter(Some(attack_filter()));
        let me = cx.entity().downgrade();
        fc.show_save_dialog(window, cx, move |chosen, window, cx| {
            let Some(f) = chosen.as_deref().map(Model::with_extension) else {
                let _ = me.update(cx, |v, cx| finish(&then, v, false, window, cx));
                return;
            };
            if !f.exists() {
                let _ = me.update(cx, |v, cx| v.write_saved_attack(&f, &then, window, cx));
                return;
            }
            let name = Model::file_name(&f);
            let me = me.clone();
            OptionDialog::new("Save attack").kind(DialogKind::Warning).buttons(&["Cancel", "OK"]).default_button(1).show(
                window,
                cx,
                move |_, _| div().child(ui::text(format!("{name} already exists. Replace it?"))).into_any_element(),
                move |answer, window, cx| {
                    let _ = me.update(cx, |v, cx| {
                        if answer == Some(1) {
                            v.write_saved_attack(&f, &then, window, cx);
                        } else {
                            finish(&then, v, false, window, cx);
                        }
                    });
                },
            );
        });
    }

    fn write_saved_attack(&mut self, f: &Path, then: &Rc<RefCell<Option<AfterSave>>>, window: &mut Window, cx: &mut Context<Self>) {
        let (name, then) = (Model::file_name(f), then.clone());
        self.write_attack(f, window, cx, move |v, ok, window, cx| {
            if ok {
                v.status = format!("Saved to {name}").into();
            }
            finish(&then, v, ok, window, cx);
            cx.notify();
        });
    }

    /// Saves beside the project's file; a project without one asks where to put the attack.
    fn save_with_project(&mut self, window: &mut Window, cx: &mut Context<Self>, then: AfterSave) {
        let Some(project) = self.suite.as_ref().and_then(|s| s.project_file()) else {
            return self.save_attack(window, cx, then);
        };
        let dir = Model::attack_folder(&project);
        if !dir.is_dir() && std::fs::create_dir_all(&dir).is_err() {
            return self.save_attack(window, cx, then);
        }
        let f = Model::project_file(&dir, &self.title);
        self.write_attack(&f, window, cx, then);
    }

    fn confirm_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saved || self.kept_with_project {
            return self.discard(window, cx);
        }
        let (key, title, text, buttons, answers): (_, _, _, &[&str], &'static [&'static str]) = if self.done {
            (
                IntruderSettings::CLOSE_FINISHED,
                "Save attack?",
                "If you keep the attack in memory, its window is minimized; you can restore it until you close RustSuite.",
                &["Save to project file", "Keep in memory", "Discard"],
                &["save", "memory", "delete"],
            )
        } else {
            (
                IntruderSettings::CLOSE_RUNNING,
                "Close attack?",
                "This attack is still running. If continued in the background, its window is minimized and the attack keeps running.",
                &["Continue in background", "Discard"],
                &["background", "delete"],
            )
        };
        let settings = self.suite.as_ref().map(|s| s.settings().clone());
        let how = settings.as_ref().map_or("ask".to_string(), |s| s.get(key, "ask"));
        if how != "ask" {
            return self.close_as(&how, window, cx);
        }
        let me = cx.entity().downgrade();
        NoticeDialog::new(Kind::Info, title, text).tick("Remember my choice").buttons(buttons).primary(buttons.len() - 1).show(window, cx, move |a, window, cx| {
            let Some(&how) = a.button.and_then(|b| answers.get(b)) else { return };
            if a.ticked
                && let Some(s) = &settings
            {
                s.set(key, how);
            }
            let _ = me.update(cx, |v, cx| v.close_as(how, window, cx));
        });
    }

    fn close_as(&mut self, how: &str, window: &mut Window, cx: &mut Context<Self>) {
        match how {
            "background" | "memory" => window.minimize_window(),
            "delete" => self.discard(window, cx),
            "save" => self.save_with_project(
                window,
                cx,
                Box::new(|v, ok, window, cx| {
                    if ok {
                        v.discard(window, cx);
                    }
                }),
            ),
            _ => {}
        }
    }

    fn discard(&mut self, window: &mut Window, _: &mut Context<Self>) {
        if !self.saved
            && !self.done
            && let Some(stop) = &self.on_close
        {
            stop();
        }
        window.remove_window();
    }

    fn header(&self, cx: &mut Context<Self>) -> Div {
        let p = palette();
        let back = IconButton::new("results-back", back_mark()).tip("Show the main window").p_0().on_click(|_, _, cx| {
            shell::with_main_window(cx, |window, _| window.activate_window());
        });
        let name = div().font_weight(FontWeight::BOLD).text_size(px(ui::em(13.))).text_color(p.tab_text_on).whitespace_nowrap().child(ui::text(self.title.clone()));
        let me = cx.entity().downgrade();
        let help = IconButton::new("results-help", glyphs::help(17., p.text)).tip("About attack results").p_0().on_click(|_, _, cx| empty_state::open_docs(cx));
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .h(px(ui::tall(68.) - 2.))
            .pl(px(21.))
            .pr(px(20.))
            .bg(p.bg)
            .child(div().flex().items_center().min_w_0().child(back).child(div().w(px(16.)).flex_none()).child(name))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .child(drop_button("results-attack-button", "Attack", 104., attack_menu(me.clone())))
                    .child(div().w(px(11.)))
                    .child(drop_button("results-save-button", "Save", 91., save_menu(me)))
                    .child(div().w(px(20.)))
                    .child(help),
            )
    }

    fn menu_bar(&self, cx: &mut Context<Self>) -> Div {
        let p = palette();
        let me = cx.entity().downgrade();
        let menu = |id: &'static str, label: &'static str| Trigger::new(id).pt(px(4.)).pb(px(4.)).pl(px(8.)).pr(px(8.)).plain_font().text_color(p.text).child(ui::text(label));
        div()
            .flex()
            .flex_none()
            .w_full()
            .bg(p.chrome)
            .border_b_1()
            .border_color(p.border)
            .child(menu("results-menu-attack", "Attack").dropdown_menu(attack_menu(me.clone())))
            .child(menu("results-menu-save", "Save").dropdown_menu(save_menu(me)))
    }

    fn results_view(&self, cx: &mut Context<Self>) -> Div {
        let p = palette();
        let (view_summary, columns_menu) = {
            let d = self.table.read(cx).delegate();
            (d.view_filter.summary("Showing all items"), column_menu(cx.entity().downgrade()))
        };
        let capture = ui::filter_button("results-capture-filter", format!("Capture filter: {}", self.capture_filter.summary("Capturing all items")))
            .on_click(cx.listener(|v, _, window, cx| v.ask_filter(true, window, cx)));
        let switch = div()
            .id("results-apply-capture")
            .flex()
            .items_center()
            .h(px(ui::tall(22.)))
            .pl(px(2.))
            .map(|d| ui::tooltip(d, "Store only results that match the capture filter"))
            .child(
                ui::switch_box("results-apply-capture-switch", "Apply capture filter", self.apply_capture)
                    .on_change(ui::val(cx, |v: &mut Self, on: bool, _, cx| v.set_apply_capture(on, cx))),
            );
        let capture_bar = ui::filter_bar(capture, vec![BarPart::Check(switch.into_any_element())]).pt(px(10.)).pl(px(20.)).pb(px(5.)).pr(px(19.));
        let view = ui::filter_button("results-view-filter", format!("View filter: {view_summary}")).on_click(cx.listener(|v, _, window, cx| v.ask_filter(false, window, cx)));
        let kebab = IconButton::new("results-columns", glyphs::kebab(glyphs::SIZE, p.text))
            .tip("Columns")
            .pt(px(3.))
            .pb(px(3.))
            .pl(px(10.))
            .pr(px(0.))
            .h(px(ui::tall(22.)))
            .dropdown_menu(columns_menu);
        let view_bar = ui::filter_bar(view, vec![BarPart::Button(kebab.into_any_element())]).pt(px(5.)).pl(px(20.)).pb(px(10.)).pr(px(19.));

        let me = cx.entity().downgrade();
        let list = div()
            .id("results-table")
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|v, e: &KeyDownEvent, window, cx| v.key(e, window, cx)))
            .when_some(self.tip.clone(), ui::tooltip)
            .child(fitted_table(&self.table, true).size_full())
            .context_menu(move |menu, window, cx| {
                let chosen = me.update(cx, |v, cx| v.chosen_for_menu(cx)).unwrap_or_default();
                if chosen.is_empty() {
                    return menu;
                }
                row_menu(menu, me.clone(), Rc::new(chosen), window, cx)
            });
        let table_wrap = div().size_full().pl(px(20.)).pr(px(19.)).pb(px(2.)).child(list);
        let pair = div().size_full().pt(px(2.)).bg(p.bg).child(self.pair.clone());
        let south = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .bg(p.bg)
            .pt(px(1.))
            .pl(px(5.))
            .pb(px(4.))
            .pr(px(3.))
            .child(ui::label(&self.status).flex_none())
            .child(thin_bar(self.progress.0, self.progress.1));
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(p.bg)
            .child(capture_bar)
            .child(view_bar)
            .child(div().flex_1().min_h_0().child(ui::split(&self.divider, Axis::Vertical, 0.2255, table_wrap, pair)))
            .child(south)
    }
}

impl Render for ResultsWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette();
        client_frame::set_title(window, &self.title, cx);
        let tabs =
            FlatTabs::new("results-tabs", self.views.iter().map(|v| FlatTab::new(*v)).collect(), self.view).on_select(ui::val(cx, |v: &mut Self, i: usize, _, _| v.view = i));
        let tab_row = div().flex_none().h(px(46.)).pt(px(9.)).pl(px(20.)).bg(p.bg).child(tabs);
        let shown = match (&self.attack, self.view) {
            (Some(a), 1) => div().size_full().child(a.positions.clone()),
            _ => self.results_view(cx),
        };
        let main = div().size_full().bg(p.bg).child(shown);
        let body = match &self.attack {
            Some(a) => {
                let t = p.text;
                let items = vec![
                    Item::new("Payloads", a.payloads.clone(), Some(glyphs::section(18., t))),
                    Item::new("Resource pool", a.pool.clone(), Some(glyphs::clock(18., t))),
                    Item::new("Settings", a.options.clone(), Some(glyphs::gear(18., t))),
                ];
                let suite = self.suite.clone();
                side_dock::build(&self.dock, main, items, false, true, "Intruder settings", move |window, cx| {
                    if suite.is_some() {
                        settings_dialog::open(Some(window), Some("Intruder"), cx);
                    }
                })
                .width(520.)
                .into_any_element()
            }
            None => main.into_any_element(),
        };
        div().id("results-window").size_full().flex().flex_col().bg(p.bg).child(self.menu_bar(cx)).child(self.header(cx)).child(tab_row).child(div().flex_1().min_h_0().child(body))
    }
}

fn finish(then: &Rc<RefCell<Option<AfterSave>>>, v: &mut ResultsWindow, ok: bool, window: &mut Window, cx: &mut Context<ResultsWindow>) {
    let step = then.borrow_mut().take();
    if let Some(step) = step {
        step(v, ok, window, cx);
    }
}

fn attack_filter() -> FileFilter {
    FileFilter::extensions(&format!("Saved attack (*.{EXTENSION})"), &[EXTENSION])
}

fn back_mark() -> Glyph {
    Glyph::new("intruder-results-back", 20., 20., palette().text, |g| {
        g.stroke(1.5, Cap::Round, Join::Round);
        g.poly(&[(2., 10.), (9., 3.), (17., 3.), (17., 17.), (9., 17.)], true, false);
        g.line(7.5, 10., 13.5, 10.).line(7.5, 10., 10., 7.5).line(7.5, 10., 10., 12.5);
    })
}

fn drop_button(id: &'static str, text: &str, width: f32, items: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static) -> impl IntoElement {
    ui::button(id, text)
        .icon(glyphs::fold(palette().text, false, 1.5))
        .flex_row_reverse()
        .gap(px(12.))
        .pl(px(10.))
        .pr(px(3.))
        .w(px((width * ui::font_size() / 13.0).round()))
        .dropdown_menu_with_anchor(Anchor::TopRight, move |m, window, cx| items(m.min_w(px(92.)), window, cx))
}

fn attack_menu(me: WeakEntity<ResultsWindow>) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
    move |m, _, cx| {
        let Some(v) = me.upgrade() else { return m };
        let (paused, can_pause, can_repeat) = {
            let v = v.read(cx);
            (v.paused, !v.saved && !v.done && v.pause_control.is_some(), v.repeat.is_some())
        };
        let (pause, repeat) = (me.clone(), me.clone());
        m.item(PopupMenuItem::new(if paused { "Resume" } else { "Pause" }).disabled(!can_pause).on_click(move |_, _, cx| {
            let _ = pause.update(cx, |v, cx| v.toggle_pause(cx));
        }))
        .item(PopupMenuItem::new("Repeat").disabled(!can_repeat).on_click(move |_, window, cx| {
            let again = repeat.upgrade().and_then(|v| v.read(cx).repeat.clone());
            if let Some(again) = again {
                again(window, cx);
            }
        }))
    }
}

fn save_menu(me: WeakEntity<ResultsWindow>) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
    move |m, _, cx| {
        let has_config = me.upgrade().is_some_and(|v| v.read(cx).attack_config.is_some());
        let run = |f: fn(&mut ResultsWindow, &mut Window, &mut Context<ResultsWindow>)| {
            let me = me.clone();
            move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                let _ = me.update(cx, |v, cx| f(v, window, cx));
            }
        };
        m.item(PopupMenuItem::new("Results table").on_click(run(ResultsWindow::export_csv)))
            .item(PopupMenuItem::new("Server responses").on_click(run(ResultsWindow::save_responses)))
            .item(PopupMenuItem::new("Attack configuration").disabled(!has_config).on_click(run(ResultsWindow::save_configuration)))
            .item(PopupMenuItem::new("Project File").on_click(run(|v, window, cx| v.save_with_project(window, cx, Box::new(|_, _, _, _| {})))))
    }
}

fn column_menu(me: WeakEntity<ResultsWindow>) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
    move |mut m, _, cx| {
        let Some(v) = me.upgrade() else { return m };
        let (names, shown) = {
            let d = v.read(cx).table.read(cx).delegate();
            (d.names.clone(), d.shown.clone())
        };
        for (c, name) in names.into_iter().enumerate() {
            let on = shown.contains(&c);
            let (me, label) = (me.clone(), SharedString::from(rustsuite_core::ui::sentence(&name)));
            m = m.item(
                PopupMenuItem::element(move |_, _| div().flex().items_center().gap(px(8.)).plain_font().child(check_icon(false, on, true, false)).child(ui::text(label.clone())))
                    .on_click(move |_, _, cx| {
                        let _ = me.update(cx, |v, cx| v.set_shown(c, !on, cx));
                    }),
            );
        }
        let me = me.clone();
        m.item(
            PopupMenuItem::element(|_, _| div().flex().items_center().gap(px(4.)).plain_font().child(glyphs::restore(14., palette().text)).child(ui::text("Restore default")))
                .on_click(move |_, _, cx| {
                    let _ = me.update(cx, |v, cx| v.default_columns(cx));
                }),
        )
    }
}

/// The history's entry of a result whose response the attack did not keep: the newest with its request.
fn logged(suite: &SuiteContext, r: &AttackResult) -> Option<Arc<LogEntry>> {
    let (svc, request) = r.svc.as_ref().zip(r.request.as_ref()).filter(|_| r.response.is_none() && r.error.is_none())?;
    let all = suite.store().all();
    all.iter().rev().find(|e| e.tool() == "intruder" && e.service() == svc && e.request().as_deref() == Some(request)).cloned()
}

fn row_menu(mut menu: PopupMenu, me: WeakEntity<ResultsWindow>, chosen: Rc<Vec<usize>>, window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
    if let Some(suite) = me.upgrade().and_then(|v| v.read(cx).suite.clone()) {
        let (me, chosen) = (me.clone(), chosen.clone());
        // The attack may have kept no requests, and without one there is nothing to show a finding.
        let some = me.upgrade().is_some_and(|v| {
            let d = v.read(cx).table.read(cx).delegate();
            chosen.iter().any(|&m| d.rows.get(m).is_some_and(|r| r.request.is_some()))
        });
        let tools: &[&'static str] = if some { &MessageActions::EXCHANGE } else { &MessageActions::AI };
        menu = exchange_rows(menu, &suite, tools, move |tool, cx| {
            let _ = me.update(cx, |v, cx| v.hand_to(tool, &chosen, cx));
        });
    }
    let (paint, paint_chosen) = (me.clone(), chosen.clone());
    menu.submenu("Highlight", window, cx, move |mut m, _, _| {
        for (hex, name) in Model::HIGHLIGHTS {
            let colour = (!hex.is_empty()).then(|| decode(hex));
            let (me, chosen) = (paint.clone(), paint_chosen.clone());
            m = m.item(PopupMenuItem::element(move |_, _| highlight_row(colour, name)).on_click(move |_, _, cx| {
                let _ = me.update(cx, |v, cx| v.highlight(&chosen, colour, cx));
            }));
        }
        m
    })
    .item(PopupMenuItem::new("Add comment").on_click(move |_, window, cx| {
        let Some(v) = me.upgrade() else { return };
        let now = {
            let d = v.read(cx).table.read(cx).delegate();
            chosen.first().and_then(|&m| d.cells.get(m)).map(|r| Model::text(&r[Model::COMMENT])).unwrap_or_default()
        };
        let (me, chosen) = (me.clone(), chosen.clone());
        ui::input_dialog_with(window, cx, "Input", "Comment:", &now, move |typed, _, cx| {
            let _ = me.update(cx, |v, cx| v.comment(&chosen, typed, cx));
        });
    }))
}

fn highlight_row(colour: Option<Hsla>, name: &'static str) -> Div {
    let p = palette();
    let row = div().flex().flex_1().items_center().h(rems(1.625)).mx(rems(-0.5)).px(rems(0.5)).plain_font().hover(|s| s.bg(p.accent_light)).child(ui::text(name));
    match colour {
        Some(c) => row.bg(c).text_color(black()),
        None => row.text_color(p.text),
    }
}

fn thin_bar(max: usize, value: usize) -> Div {
    let (h, tall) = (6.0, ui::font_height());
    let y = ((tall - h) / 2.0).floor() - 1.0;
    let part = value.min(max) as f32 / max.max(1) as f32;
    div()
        .flex_1()
        .h(px(tall))
        .relative()
        .child(div().absolute().left_0().right_0().top(px(y)).h(px(h)).rounded(px(h / 2.0)).bg(ui::grid()))
        .when(part > 0.0, |d| d.child(div().absolute().left_0().top(px(y)).h(px(h)).w(relative(part)).min_w(px(h)).rounded(px(h / 2.0)).bg(palette().control)))
}

/// What Windows puts around a window's client area at the default metrics: the caption and the
/// borders, 39 high. GPUI hangs half of it above the bounds asked for and half below.
const WINDOWS_FRAME: f32 = 39.0;

/// 120 narrower than `screen`, centred, and as tall as the screen once Windows' caption is on.
pub fn full_height(screen: Bounds<Pixels>, captioned: bool) -> Bounds<Pixels> {
    let (sx, sy) = (f32::from(screen.origin.x), f32::from(screen.origin.y));
    let (sw, sh) = (f32::from(screen.size.width), f32::from(screen.size.height));
    let w = (sw - 120.0).max(900.0);
    let x = sx + ((sw - w) / 2.0).floor();
    let frame = if cfg!(windows) && captioned { WINDOWS_FRAME } else { 0.0 };
    Bounds::new(point(px(x), px(sy + frame / 2.0)), size(px(w), px(sh - frame)))
}

/// `init` runs on the content before the window shows.
pub fn open(
    suite: Option<Arc<SuiteContext>>,
    title: String,
    extra_names: Vec<String>,
    extra_classes: Vec<ColumnClass>,
    saved: bool,
    cx: &mut App,
    init: impl FnOnce(&mut ResultsWindow, &mut Window, &mut Context<ResultsWindow>) + 'static,
) -> Option<Entity<ResultsWindow>> {
    let mut options = windows::options(title.clone(), size(px(1200.), px(800.)), None, cx);
    if let Some(s) = &suite {
        windows::merge_title_bar(&mut options, s.settings());
    }
    if let Some(display) = cx.primary_display() {
        let captioned = options.titlebar.as_ref().is_none_or(|t| !t.appears_transparent);
        options.window_bounds = Some(WindowBounds::Windowed(full_height(display.visible_bounds(), captioned)));
        options.display_id = Some(display.id());
    }
    windows::open_window(options, cx, move |window, cx| {
        cx.new(|cx| {
            let mut v = ResultsWindow::new(suite, title, extra_names, extra_classes, saved, window, cx);
            init(&mut v, window, cx);
            v
        })
    })
    .ok()
    .map(|(_, v)| v)
}

pub fn open_saved(suite: Option<Arc<SuiteContext>>, window: &mut Window, cx: &mut App) {
    let mut fc = FileChooser::new();
    fc.set_dialog_title("Open saved attack");
    // Attacks kept with the project are in the folder beside its file.
    if let Some(dir) = suite.as_ref().and_then(|s| s.project_file()).map(|p| Model::attack_folder(&p)).filter(|d| d.is_dir()) {
        fc.set_current_directory(Some(&dir));
    }
    fc.set_file_filter(Some(attack_filter()));
    fc.show_open_dialog(window, cx, move |path, window, cx| {
        if let Some(f) = path {
            show_saved(suite.clone(), &f, window, cx).detach();
        }
    });
}

pub fn show_saved(suite: Option<Arc<SuiteContext>>, f: &Path, window: &mut Window, cx: &mut App) -> Task<Option<Entity<ResultsWindow>>> {
    let (f, name) = (f.to_path_buf(), Model::file_name(f));
    let read = cx.background_executor().spawn(async move { Model::read_saved(&f) });
    window.spawn(cx, async move |cx| {
        let saved = read.await;
        cx.update(|window, cx| match saved {
            Ok(s) => {
                let title = Model::saved_title(s.title.as_deref(), &name);
                let total = s.results.len();
                open(suite, title, s.extra_columns, s.extra_classes, true, cx, move |v, window, cx| {
                    v.set_total(total, cx);
                    v.add_results(s.results, cx);
                    v.finished(window, cx);
                })
            }
            Err(msg) => {
                ui::message_dialog(window, cx, DialogKind::Error, "Open saved attack", format!("Could not open the attack: {msg}"));
                None
            }
        })
        .ok()
        .flatten()
    })
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui_kit::{AppContext as _, TestAppContext, px, size};
    use rustsuite_core::intruder::Result as AttackResult;

    use super::{Model, ResultsWindow, full_height};

    #[test]
    fn the_window_fills_the_screen_height_with_its_caption() {
        let screen = gpui_kit::Bounds::new(gpui_kit::point(px(0.), px(40.)), size(px(1920.), px(1000.)));
        let b = full_height(screen, true);
        assert_eq!((b.origin.x, b.size.width), (px(60.), px(1800.)));
        let caption = if cfg!(windows) { 39. } else { 0. };
        assert_eq!((b.origin.y, b.size.height), (px(40. + caption / 2.), px(1000. - caption)), "Windows puts its caption and borders outside");
        assert_eq!(full_height(screen, false).size.height, px(1000.), "no caption: the frame's bar is inside");
    }

    #[gpui_kit::test]
    fn a_saved_attack_reads_back(cx: &mut TestAppContext) {
        let (window, view) = rustsuite_ui::testing::open(cx, size(px(1200.), px(800.)), |window, cx| {
            cx.new(|cx| ResultsWindow::new(None, "attack".into(), Vec::new(), Vec::new(), false, window, cx))
        });
        let file = std::env::temp_dir().join(format!("intruder-saved-{}.otattack", std::process::id()));
        let saved = Rc::new(Cell::new(None));
        cx.update_window(window, |_, window, cx| {
            view.update(cx, |v, cx| {
                v.add_results(vec![AttackResult::new(1, Some("admin".into()), None, None, None, 200, 0, 0, None, Vec::new())], cx);
                let saved = saved.clone();
                v.write_attack(&file, window, cx, move |_, ok, _, _| saved.set(Some(ok)));
            })
        })
        .expect("the window is open");
        cx.run_until_parked();
        assert_eq!(saved.get(), Some(true));
        let back = Model::read_saved(&file).expect("the file reads back");
        let _ = std::fs::remove_file(&file);
        assert_eq!((back.title.as_deref(), back.results.len(), back.results[0].payload.as_deref()), (Some("attack"), 1, Some("admin")));
    }

    #[gpui_kit::test]
    fn the_error_tooltip_goes_with_the_selection(cx: &mut TestAppContext) {
        let (window, view) = rustsuite_ui::testing::open(cx, size(px(1200.), px(800.)), |window, cx| {
            cx.new(|cx| ResultsWindow::new(None, "attack".into(), Vec::new(), Vec::new(), false, window, cx))
        });
        cx.update_window(window, |_, window, cx| {
            view.update(cx, |v, cx| {
                v.add_results(vec![AttackResult::new(1, None, None, None, None, 0, 0, 0, Some("connection refused".into()), Vec::new())], cx);
                v.press_row(Some(0), false, false, window, cx);
                assert_eq!(v.tip.as_deref(), Some("connection refused"));
                v.press_row(None, false, false, window, cx);
                assert_eq!(v.tip, None);
            })
        })
        .expect("the window is open");
    }
}
