//! The WebSockets history tab: the frames relayed, and the interceptor that holds them.
//! A relay thread waits in [`Interceptor`] for the view's decision, one frame at a time across every
//! connection.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, SyncSender};

use gpui_kit::base::ResizableState;
use gpui_kit::component::IndexPath;
use gpui_kit::component::input::{InputState, Textarea, TextareaState};
use gpui_kit::component::menu::ContextMenuExt as _;
use gpui_kit::component::table::{Column, DataTable, TableDelegate, TableState};
use gpui_kit::*;
use parking_lot::Mutex;
use rustsuite_core::core::{HttpMessage, SuiteContext, WebSocketMessage, WebSocketStoreListener, WsDirection, WsOp};
use rustsuite_core::proxy::{WebSocketConnection, WsDecision, WsInterceptor};
use rustsuite_core::ui::{ListSelection, MessageActions, RowSorter};
use rustsuite_ui::RowSelection;
use rustsuite_ui::bridge::{self, Poster};
use rustsuite_ui::message_editor::{asks_ai, exchange_rows};
use rustsuite_ui::theme::flat_tabbed_pane::{FlatTab, FlatTabs};
use rustsuite_ui::theme::{flat_table, palette};
use rustsuite_ui::ui::{self, ComboItem, ComboState, UiFont as _};
use rustsuite_ui::{empty_state, shell};

pub const EMPTY_TITLE: &str = "WebSockets history is empty";
pub const EMPTY_TEXT: &str = "This displays the history of all WebSocket traffic sent between RustSuite's browser and your target \
                              applications. WebSockets provide long-lived connections for streaming data and other asynchronous traffic.";
pub const NOTE: &str = " Text frames can be edited before forwarding; binary frames are forwarded as captured.";
pub const NO_FRAME_HELD: &str = "no frame held";

pub const COLUMNS: [&str; 6] = ["#", "Conn", "Direction", "Opcode", "Length", "Preview"];
const WEIGHTS: [f32; 6] = [50., 60., 70., 70., 70., 360.];

enum Event {
    Added(Arc<WebSocketMessage>),
    /// Dropped by the memory cap.
    Removed(Arc<WebSocketMessage>),
    /// A restored project.
    Reloaded(Vec<Arc<WebSocketMessage>>),
    /// A connection opened or closed.
    Live,
    Held(Arc<WebSocketMessage>),
    Cleared,
}

struct Frames(Poster<Event>);

impl WebSocketStoreListener for Frames {
    fn message_added(&self, m: &Arc<WebSocketMessage>) {
        self.0.post(Event::Added(m.clone()));
    }

    fn message_removed(&self, m: &Arc<WebSocketMessage>) {
        self.0.post(Event::Removed(m.clone()));
    }

    fn reloaded(&self, all: &[Arc<WebSocketMessage>]) {
        self.0.post(Event::Reloaded(all.to_vec()));
    }
}

/// The receiving end of the view's decisions, behind a lock so one frame is held at a time.
pub struct Interceptor {
    decisions: Mutex<Receiver<WsDecision>>,
    view: Poster<Event>,
}

impl WsInterceptor for Interceptor {
    /// Runs on a relay thread; forwards when interception is off or the view has gone.
    fn intercept(&self, frame: Arc<WebSocketMessage>) -> WsDecision {
        let decisions = self.decisions.lock();
        // A decision nobody took is not for this frame. Emptied before the flag is read, so the one
        // sent when the box is cleared is never lost.
        while decisions.try_recv().is_ok() {}
        if !WebSocketConnection::intercepting() {
            return WsDecision::forward();
        }
        if !self.view.post(Event::Held(frame)) {
            return WsDecision::forward();
        }
        let d = decisions.recv().unwrap_or_else(|_| WsDecision::forward());
        self.view.post(Event::Cleared);
        d
    }
}

/// `rows` holds the frames in arrival order, `view` the model rows in the order shown.
pub struct FrameRows {
    rows: Vec<Arc<WebSocketMessage>>,
    view: Vec<usize>,
    sorter: RowSorter,
    selection: ListSelection,
    columns: Vec<Column>,
    /// Each column's least, preferred and most width.
    bounds: Vec<(f32, f32, f32)>,
    fitted: f32,
    owner: WeakEntity<WebSocketsPanel>,
}

impl FrameRows {
    /// The number is the model row + 1, so it changes after a removal.
    fn value(&self, m: usize, col: usize) -> String {
        let f = &self.rows[m];
        match col {
            0 => (m + 1).to_string(),
            1 => format!("#{}", f.connection_id),
            2 => if f.direction == WsDirection::C2S { "client->server" } else { "server->client" }.to_string(),
            3 => format!("{}{}", f.op.label(), if f.edited { " (edited)" } else { "" }),
            4 => f.length().to_string(),
            _ => f.preview(),
        }
    }

    fn sorted(&self) -> Vec<usize> {
        self.sorter.order(0..self.rows.len(), |m, c| self.value(m, c))
    }

    /// A data change clears the selection; inserted rows are sorted in.
    fn settle(&mut self, inserted: bool, data_changed: bool) {
        if data_changed {
            self.selection.clear();
            self.view = self.sorted();
        } else if inserted {
            let mut view = self.view.clone();
            self.sorter.insert(&mut view, self.view.len()..self.rows.len(), |m, c| self.value(m, c));
            self.show(view);
        }
    }

    fn show(&mut self, view: Vec<usize>) {
        self.selection = RowSorter::carry(&self.selection, &self.view, &view);
        self.view = view;
    }

    fn fit(&mut self, width: f32) -> bool {
        if width == self.fitted || width <= 0. {
            return false;
        }
        self.fitted = width;
        for (c, w) in self.columns.iter_mut().zip(flat_table::fit_widths(&self.bounds, width)) {
            c.width = px(w);
        }
        true
    }

    pub fn frame_at(&self, row: usize) -> Option<&Arc<WebSocketMessage>> {
        self.view.get(row).map(|&m| &self.rows[m])
    }
}

impl TableDelegate for FrameRows {
    fn columns_count(&self, _: &App) -> usize {
        self.columns.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.view.len()
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        self.columns[col_ix].clone()
    }

    fn render_th(&mut self, col_ix: usize, _: &mut Window, _: &mut Context<TableState<Self>>) -> impl IntoElement {
        let mark = self.sorter.sort_keys().first().filter(|k| k.column == col_ix).and_then(|k| flat_table::SortState { col: Some(col_ix), ascending: k.ascending }.mark(col_ix));
        let owner = self.owner.clone();
        flat_table::th(("th", col_ix), self.columns[col_ix].name.clone(), mark).on_click(move |_, window, cx| {
            let _ = owner.update(cx, |p, cx| p.sort_by(col_ix, window, cx));
        })
    }

    fn render_tr(&mut self, row_ix: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> Stateful<Div> {
        let on = row_ix < self.view.len() && self.selection.contains(row_ix);
        // Below the last row a press clears the selection.
        let row = (row_ix < self.view.len()).then_some(row_ix);
        let owner = self.owner.clone();
        flat_table::tr(("ws-frame", row_ix), row_ix, on.then(ui::selection), cx).on_mouse_down(MouseButton::Left, move |e, window, cx| {
            cx.stop_propagation();
            let (toggle, extend) = (e.modifiers.secondary(cx), e.modifiers.shift);
            let _ = owner.update(cx, |p, cx| p.press_row(row, toggle, extend, window, cx));
        })
    }

    fn render_td(&mut self, row_ix: usize, col_ix: usize, _: &mut Window, _: &mut Context<TableState<Self>>) -> impl IntoElement {
        match self.view.get(row_ix) {
            Some(&m) => flat_table::text_cell(self.value(m, col_ix)),
            None => div(),
        }
    }

    fn render_empty(&mut self, _: &mut Window, _: &mut Context<TableState<Self>>) -> impl IntoElement {
        div()
    }

    fn cell_text(&self, row_ix: usize, col_ix: usize, _: &App) -> String {
        self.view.get(row_ix).map(|&m| self.value(m, col_ix)).unwrap_or_default()
    }
}

pub struct WebSocketsPanel {
    ctx: Arc<SuiteContext>,
    table: Entity<TableState<FrameRows>>,
    /// The table's, for its key.
    focus: FocusHandle,
    viewer: Entity<TextareaState>,
    divider: Entity<ResizableState>,
    connections: Vec<Arc<WebSocketConnection>>,
    combo: Entity<ComboState>,
    send_field: Entity<InputState>,
    /// 0 History, 1 Intercept.
    tab: usize,
    /// Decided on the model's events only, not when interception is switched.
    empty: bool,
    intercepting: bool,
    held: Option<Arc<WebSocketMessage>>,
    held_label: String,
    edit_area: Entity<TextareaState>,
    /// A text frame is held.
    editable: bool,
    decide: SyncSender<WsDecision>,
    interceptor: Arc<Interceptor>,
    store_listener: Arc<dyn WebSocketStoreListener>,
    watch: RowSelection<usize>,
}

impl WebSocketsPanel {
    pub fn new(ctx: &Arc<SuiteContext>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let events = bridge::connect_in(window, cx, |this: &mut Self, events: Vec<Event>, window, cx| this.handle(events, window, cx));
        let store_listener: Arc<dyn WebSocketStoreListener> = Arc::new(Frames(events.clone()));
        ctx.ws_store().add_listener(store_listener.clone());
        let (decide, decisions) = mpsc::sync_channel(1);
        let interceptor = Arc::new(Interceptor { decisions: Mutex::new(decisions), view: events.clone() });
        WebSocketConnection::set_interceptor(Some(interceptor.clone()));
        // ponytail: core keeps live listeners for good (`post` is false once the view has gone); add
        // `WebSocketConnection::remove_live_listener` if this tab comes and goes.
        let live = events;
        WebSocketConnection::add_live_listener(Arc::new(move || {
            live.post(Event::Live);
        }));

        let columns = COLUMNS.iter().enumerate().map(|(i, n)| flat_table::column(*n, n, i == 0)).collect();
        let columns: Vec<Column> = flat_table::distribute_widths(columns, &WEIGHTS, cx).into_iter().map(|c| c.max_width(px(flat_table::UNBOUNDED))).collect();
        let bounds = columns.iter().map(|c| (f32::from(c.min_width), f32::from(c.width), flat_table::UNBOUNDED)).collect();
        // Sorted twice is descending: newest first.
        let mut sorter = RowSorter::default();
        sorter.toggle_sort_order(0);
        sorter.toggle_sort_order(0);
        let rows = FrameRows { rows: Vec::new(), view: Vec::new(), sorter, selection: ListSelection::default(), columns, bounds, fitted: 0., owner: cx.entity().downgrade() };
        let table = cx.new(|cx| TableState::new(rows, window, cx).row_selectable(false));
        let viewer = cx.new(|cx| TextareaState::new(window, cx));
        let edit_area = cx.new(|cx| TextareaState::new(window, cx));
        let combo = cx.new(|cx| ui::combo_state(Vec::<String>::new(), None, window, cx));
        let send_field = cx.new(|cx| ui::field_state("", window, cx));
        let mut panel = WebSocketsPanel {
            ctx: ctx.clone(),
            table,
            focus: cx.focus_handle(),
            viewer,
            divider: ui::divider(cx),
            connections: Vec::new(),
            combo,
            send_field,
            tab: 0,
            empty: true,
            intercepting: false,
            held: None,
            held_label: ui::sentence(NO_FRAME_HELD),
            edit_area,
            editable: false,
            decide,
            interceptor,
            store_listener,
            watch: RowSelection::new(),
        };
        panel.refresh_connections(window, cx);
        panel.sync(cx);
        panel
    }

    pub fn interceptor(&self) -> Arc<dyn WsInterceptor> {
        self.interceptor.clone()
    }

    pub fn table(&self) -> &Entity<TableState<FrameRows>> {
        &self.table
    }

    pub fn viewer(&self) -> &Entity<TextareaState> {
        &self.viewer
    }

    pub fn edit_area(&self) -> &Entity<TextareaState> {
        &self.edit_area
    }

    pub fn send_field(&self) -> &Entity<InputState> {
        &self.send_field
    }

    pub fn connections(&self) -> &[Arc<WebSocketConnection>] {
        &self.connections
    }

    pub fn is_empty(&self) -> bool {
        self.empty
    }

    fn handle(&mut self, events: Vec<Event>, window: &mut Window, cx: &mut Context<Self>) {
        let (mut inserted, mut data_changed) = (false, false);
        for e in events {
            match e {
                Event::Added(m) => {
                    self.table.update(cx, |t, _| t.delegate_mut().rows.push(m));
                    inserted = true;
                }
                Event::Removed(m) => {
                    data_changed |= self.table.update(cx, |t, _| {
                        let rows = &mut t.delegate_mut().rows;
                        rows.iter().position(|r| Arc::ptr_eq(r, &m)).map(|i| rows.remove(i)).is_some()
                    });
                }
                Event::Reloaded(all) => {
                    self.table.update(cx, |t, _| t.delegate_mut().rows = all);
                    data_changed = true;
                }
                Event::Live => self.refresh_connections(window, cx),
                Event::Held(f) => self.show_held(f, window, cx),
                Event::Cleared => self.clear_held(window, cx),
            }
        }
        if inserted || data_changed {
            self.table.update(cx, |t, cx| {
                t.delegate_mut().settle(inserted, data_changed);
                cx.notify();
            });
            self.sync(cx);
            self.follow_selection(window, cx);
        }
        cx.notify();
    }

    fn sync(&mut self, cx: &App) {
        self.empty = self.table.read(cx).delegate().rows.is_empty() && !WebSocketConnection::intercepting();
    }

    fn follow_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (row, frame) = {
            let d = self.table.read(cx).delegate();
            let first = d.selection.first();
            (first.and_then(|r| d.view.get(r).copied()), first.and_then(|r| d.frame_at(r).cloned()))
        };
        let key = frame.as_ref().map(|f| Arc::as_ptr(f) as usize);
        if self.watch.changed(row, false, |_| key) {
            let text = frame.map(|f| f.text()).unwrap_or_default();
            self.viewer.update(cx, |v, cx| v.set_value(text, window, cx));
        }
    }

    fn press_row(&mut self, row: Option<usize>, toggle: bool, extend: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.table.update(cx, |t, cx| {
            if t.delegate_mut().selection.press_at(row, toggle, extend) {
                cx.notify();
            }
        });
        self.focus.focus(window, cx);
        self.follow_selection(window, cx);
    }

    /// A right click on a row outside the selection selects it. Whether any row is selected then.
    fn press_for_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let row = self.table.update(cx, |t, cx| {
            let row = t.right_clicked_row();
            // The selection shows the row; gpui-component's right-click outline is not wanted.
            t.set_right_clicked_row(None, cx);
            let d = t.delegate();
            row.filter(|&r| r < d.view.len() && !d.selection.contains(r))
        });
        if row.is_some() {
            self.press_row(row, false, false, window, cx);
        }
        self.table.read(cx).delegate().selection.first().is_some()
    }

    fn ask_ai(&self, cx: &App) {
        let d = self.table.read(cx).delegate();
        let frames: Vec<_> = d.selection.rows().into_iter().filter_map(|r| d.frame_at(r)).collect();
        MessageActions::send_each(&self.ctx, MessageActions::AGENT, &frames, |f| {
            let caption = format!("WebSocket frame {} {}", if f.direction == WsDirection::C2S { "to" } else { "from" }, f.host);
            let text = HttpMessage::new(f.text().into_bytes());
            self.ctx.send_to(MessageActions::AGENT, None, None, Some(&text), Some(&caption));
        });
    }

    fn sort_by(&mut self, column: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.table.update(cx, |t, cx| {
            let d = t.delegate_mut();
            d.sorter.toggle_sort_order(column);
            d.show(d.sorted());
            cx.notify();
        });
        self.follow_selection(window, cx);
    }

    pub fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ctx.ws_store().clear();
        self.table.update(cx, |t, cx| {
            let d = t.delegate_mut();
            d.rows.clear();
            d.settle(false, true);
            cx.notify();
        });
        self.sync(cx);
        self.follow_selection(window, cx);
        cx.notify();
    }

    fn refresh_connections(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.connections = WebSocketConnection::live();
        let items: Vec<ComboItem> = self.connections.iter().map(|c| ComboItem::new(c.to_string())).collect();
        let any = !items.is_empty();
        self.combo.update(cx, |s, cx| {
            s.set_items(items, window, cx);
            if any && s.selected_value().is_none() {
                s.set_selected_index(Some(IndexPath::new(0)), window, cx);
            }
        });
    }

    fn selected_connection(&self, cx: &App) -> Option<Arc<WebSocketConnection>> {
        let chosen = self.combo.read(cx).selected_value()?.clone();
        self.connections.iter().find(|c| c.to_string() == *chosen).cloned()
    }

    pub fn replay(&mut self, cx: &mut Context<Self>) {
        let text = self.send_field.read(cx).value().to_string();
        let Some(c) = self.selected_connection(cx) else {
            self.ctx.alert("websockets", "no live connection selected");
            return;
        };
        let ctx = self.ctx.clone();
        let spawned = std::thread::Builder::new().name("ws-replay".into()).spawn(move || {
            if let Err(e) = c.send_text_to_server(&text) {
                ctx.alert("websockets", &format!("send failed: {e}"));
            }
        });
        if let Err(e) = spawned {
            self.ctx.alert("websockets", &format!("send failed: {e}"));
        }
    }

    pub fn set_tab(&mut self, tab: usize, cx: &mut Context<Self>) {
        self.tab = tab;
        cx.notify();
    }

    /// Turning it off lets the held frame go.
    pub fn set_intercepting(&mut self, on: bool, cx: &mut Context<Self>) {
        self.intercepting = on;
        WebSocketConnection::set_intercepting(on);
        if !on {
            self.resolve(WsDecision::forward());
        }
        cx.notify();
    }

    fn show_held(&mut self, f: Arc<WebSocketMessage>, window: &mut Window, cx: &mut Context<Self>) {
        self.held_label = format!("#{}  {}  {}  {} bytes", f.connection_id, f.direction.label(), f.op.label(), f.length());
        self.editable = f.op == WsOp::Text;
        let text = f.text();
        self.edit_area.update(cx, |a, cx| a.set_value(text, window, cx));
        self.held = Some(f);
    }

    fn clear_held(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.held_label = NO_FRAME_HELD.to_string();
        self.edit_area.update(cx, |a, cx| a.set_value("", window, cx));
        self.editable = false;
        self.held = None;
    }

    /// An edited text frame goes with the editor's text, any other as captured: text that was not
    /// touched may stand for bytes it cannot hold.
    pub fn resolve_forward(&mut self, cx: &mut Context<Self>) {
        let text = self.edit_area.read(cx).value();
        let d = match &self.held {
            Some(f) if f.op == WsOp::Text && *text != f.text() => WsDecision::edit(text.as_bytes().to_vec()),
            _ => WsDecision::forward(),
        };
        self.resolve(d);
    }

    pub fn resolve(&self, d: WsDecision) {
        let _ = self.decide.try_send(d);
    }

    fn history_tab(&self, cx: &mut Context<Self>) -> Div {
        let p = palette();
        let names: Vec<String> = self.connections.iter().map(|c| c.to_string()).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let bar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .pl(px(6.))
            .pt(px(4.))
            .pb(px(4.))
            .overflow_hidden()
            .child(ui::button("ws-clear", "clear").on_click(cx.listener(|this, _, window, cx| this.clear(window, cx))))
            .child(div().flex_none().w(px(2.)))
            .child(ui::bold("replay:").flex_none())
            .child(ui::label("connection").flex_none())
            .child(div().flex_none().w(px(ui::combo_width(&names, cx))).child(ui::combo(&self.combo)))
            .child(div().flex_none().w(px(ui::columns_width(ui::FIELD_COLUMNS, cx))).child(ui::field(&self.send_field)))
            .child(
                ui::primary_button("ws-send", "send frame", Some("Inject a text frame into the selected live connection")).on_click(cx.listener(|this, _, _, cx| this.replay(cx))),
            );
        let shown = self.table.downgrade();
        let measure = canvas(
            move |bounds, window, _| {
                let width = f32::from(bounds.size.width) - 2.;
                window.on_next_frame(move |_, cx| {
                    let _ = shown.update(cx, |t, cx| {
                        if t.delegate_mut().fit(width) {
                            t.refresh(cx);
                            cx.notify();
                        }
                    });
                });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        let (me, ctx) = (cx.entity().downgrade(), self.ctx.clone());
        let table = div()
            .id("ws-frames")
            .relative()
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                if asks_ai(&this.ctx, e) {
                    cx.stop_propagation();
                    this.ask_ai(cx);
                }
            }))
            .child(measure)
            .child(ui::table_box(flat_table::style(DataTable::new(&self.table))))
            .context_menu(move |menu, window, cx| {
                if !me.update(cx, |this, cx| this.press_for_menu(window, cx)).unwrap_or(false) {
                    return menu;
                }
                let me = me.clone();
                exchange_rows(menu, &ctx, &[MessageActions::AGENT], move |_, cx| {
                    let _ = me.update(cx, |this, cx| this.ask_ai(cx));
                })
            });
        let viewer = div()
            .size_full()
            .border_1()
            .border_color(ui::grid())
            .bg(p.content)
            .child(Textarea::new(&self.viewer).appearance(false).readonly(true).h_full().mono_font(cx).text_color(p.text));
        div().size_full().flex().flex_col().child(bar).child(div().flex_1().min_h_0().child(ui::split(&self.divider, Axis::Vertical, 0.6, table, viewer)))
    }

    fn intercept_tab(&self, cx: &mut Context<Self>) -> Div {
        let p = palette();
        let held = self.held.is_some();
        let me = cx.entity().downgrade();
        let check = ui::check("ws-intercept", "intercept WebSocket frames", self.intercepting).on_change(move |on, _, cx| {
            let _ = me.update(cx, |this, cx| this.set_intercepting(on, cx));
        });
        let bar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .pl(px(6.))
            .pt(px(4.))
            .pb(px(4.))
            .overflow_hidden()
            .child(check)
            .child(div().flex_none().w(px(2.)))
            .child(
                ui::primary_button("ws-forward", "forward", Some("Forward this frame, including any edits"))
                    .disabled(!held)
                    .on_click(cx.listener(|this, _, _, cx| this.resolve_forward(cx))),
            )
            .child(ui::button_tip("ws-drop", "drop", "Discard this frame").disabled(!held).on_click(cx.listener(|this, _, _, _| this.resolve(WsDecision::drop()))))
            .child(div().flex_none().whitespace_nowrap().plain_font().text_color(p.text).child(ui::text(self.held_label.clone())));
        let editor = div()
            .flex_1()
            .min_h_0()
            .border_1()
            .border_color(ui::grid())
            .bg(p.content)
            .child(Textarea::new(&self.edit_area).appearance(false).readonly(!self.editable).h_full().mono_font(cx).text_color(p.text));
        let (_, rows) = ui::note_size(NOTE.chars().count());
        let note = div().flex_none().w_full().min_h(px(rows as f32 * ui::font_height())).plain_font().text_color(p.text).child(ui::text(NOTE));
        div().size_full().flex().flex_col().child(bar).child(editor).child(note)
    }
}

impl Drop for WebSocketsPanel {
    fn drop(&mut self) {
        self.ctx.ws_store().remove_listener(&self.store_listener);
    }
}

impl Render for WebSocketsPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette();
        if self.empty {
            let open = ui::primary_button("ws-open-browser", "Open browser", Some("Launch a browser routed through the proxy")).on_click(|_, _, cx| shell::launch_browser(cx));
            let card = empty_state::general(Some(crate::icons::two_way()), 33., EMPTY_TITLE, EMPTY_TEXT, 325., p.bg, vec![open.into_any_element()]);
            return div().size_full().bg(p.bg).child(card).into_any_element();
        }
        let me = cx.entity().downgrade();
        let tabs = FlatTabs::new("ws-tabs", vec![FlatTab::new("History"), FlatTab::new("Intercept")], self.tab).on_select(move |i, _, cx| {
            let _ = me.update(cx, |this, cx| this.set_tab(i, cx));
        });
        let body = if self.tab == 0 { self.history_tab(cx) } else { self.intercept_tab(cx) };
        div().size_full().flex().flex_col().bg(p.bg).child(tabs).child(div().flex_1().min_h_0().child(body)).into_any_element()
    }
}
