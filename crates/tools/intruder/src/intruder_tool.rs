//! The Intruder tool. [`Intruder`] holds the sink and the saved state, [`IntruderView`] the attack tabs.
//! The core half may run off the UI thread, so it reads a snapshot of the tabs and reaches the view
//! through a [`Poster`].

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Weak, mpsc};

use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::*;
use parking_lot::Mutex;
use rustsuite_core::core::{HttpMessage, HttpMode, HttpService, NetworkConfig, Settings, SuiteContext, ToolModule};
use rustsuite_core::intruder::{
    Attack, AttackType, IntruderSettings, IntruderTool as Tool, LiveIntruder, Plan, SavedTabs, config_from, config_text, forget_attacks, original_values, with_host,
};
use rustsuite_core::ui::MessageActions;
use rustsuite_ui::bridge::{self, Poster};
use rustsuite_ui::empty_state::{self, EmptyState};
use rustsuite_ui::file_chooser::FileChooser;
use rustsuite_ui::glyphs;
use rustsuite_ui::library_dialog;
use rustsuite_ui::message_editor::exchange_rows;
use rustsuite_ui::side_dock::{self, DockState, Item};
use rustsuite_ui::tool::{Menu, Tab, ToolUi};
use rustsuite_ui::tool_intro::{self, ToolIntro};
use rustsuite_ui::ui::{self, DialogKind, OptionDialog, UiFont as _, act, val};
use rustsuite_ui::{settings_dialog, tab_strip, theme};
use serde_json::Value;

use crate::attack_config_dialog;
use crate::intruder_settings_panel;
use crate::payloads_panel::PayloadsConfig;
use crate::positions_panel::DEFAULT_REQUEST;
use crate::results_window;
use crate::target_panel::DEFAULT_TARGET;
use crate::{Changed, OptionsPanel, PayloadsPanel, PositionsPanel, TargetPanel};
use rustsuite_ui::resource_pool_panel::ResourcePoolPanel;

type PaneAction = Rc<dyn Fn(&mut Window, &mut App)>;

pub enum Job {
    /// With the name for its tab, where it has one.
    Send(Option<HttpService>, Option<HttpMessage>, Option<SharedString>),
    Restore(SavedTabs),
    Clear,
    Open([String; 5]),
    /// The answer is the attack once it has started.
    Start(Box<Plan>, mpsc::Sender<Arc<Attack>>),
}

/// An attack configuration, its payload lists still with the panel.
#[derive(Clone)]
struct AttackConfig {
    rest: BTreeMap<String, String>,
    payloads: PayloadsConfig,
}

impl AttackConfig {
    fn capture(&self) -> BTreeMap<String, String> {
        let mut m = self.rest.clone();
        m.extend(self.payloads.capture().into_iter().map(|(k, v)| (format!("payloads/{k}"), v)));
        m
    }
}

/// A tab's id, and what is saved of it: its title, target, marked request and Host header tick, and the
/// attack.
#[derive(Clone)]
struct Row(u64, [String; 4], AttackConfig);

pub struct Intruder {
    me: Weak<Intruder>,
    pub(crate) ctx: Arc<SuiteContext>,
    /// One per tab, kept current by the view.
    rows: Mutex<Vec<Row>>,
    view: Mutex<Option<Poster<Job>>>,
    /// Jobs posted before the view connected.
    pending: Mutex<Vec<Job>>,
    /// The state that another project brought, null for none, until the view has it: a save meanwhile
    /// must not find the old one's tabs.
    untaken: Mutex<Option<Value>>,
}

impl Intruder {
    pub fn new(ctx: &Arc<SuiteContext>) -> Arc<Self> {
        Arc::new_cyclic(|me: &Weak<Intruder>| Intruder {
            me: me.clone(),
            ctx: ctx.clone(),
            rows: Mutex::default(),
            view: Mutex::default(),
            pending: Mutex::default(),
            untaken: Mutex::default(),
        })
    }

    fn post(&self, job: Job) {
        // `connect` drains `pending` under the same guard, so a job cannot fall between the two.
        let view = self.view.lock();
        match &*view {
            Some(v) => {
                v.post(job);
            }
            None => self.pending.lock().push(job),
        }
    }

    pub(crate) fn connect(&self, poster: Poster<Job>) {
        let mut view = self.view.lock();
        for job in std::mem::take(&mut *self.pending.lock()) {
            poster.post(job);
        }
        *view = Some(poster);
    }
}

impl LiveIntruder for Intruder {
    fn tabs(&self) -> Vec<(u64, [String; 5])> {
        // Cloned, so that the view does not wait for the lists to be read.
        let rows = self.rows.lock().clone();
        rows.into_iter().map(|Row(id, [title, target, marked, host], config)| (id, [title, target, marked, host, Tool::config_cell(&config.capture())])).collect()
    }

    fn open(&self, row: [String; 5]) {
        self.post(Job::Open(row));
    }

    fn start(&self, plan: Plan) -> Option<Arc<Attack>> {
        let (tx, rx) = mpsc::channel();
        self.post(Job::Start(Box::new(plan), tx));
        rx.recv().ok()
    }
}

impl ToolModule for Intruder {
    fn name(&self) -> String {
        Tool::NAME.into()
    }

    /// The Settings page is registered by [`IntruderUi::tabs`], which has the UI context.
    fn init(&self, ctx: &Arc<SuiteContext>) {
        let settings = ctx.settings().clone();
        crate::generators::set_custom_lists(move || {
            if settings.get(IntruderSettings::LISTS, "builtin") != "custom" {
                return None;
            }
            let dir = settings.get(IntruderSettings::LISTS_DIR, "");
            (!dir.trim().is_empty()).then(|| PathBuf::from(dir))
        });
        let me = self.me.clone();
        let sink = move |svc: Option<&HttpService>, req: Option<&HttpMessage>, _: Option<&HttpMessage>, caption: Option<&str>| {
            if let Some(r) = me.upgrade() {
                r.post(Job::Send(svc.cloned(), req.cloned(), caption.map(|c| c.to_string().into())));
            }
        };
        ctx.register_sink(Tool::NAME, Arc::new(sink));
    }

    fn save_state(&self) -> Option<Value> {
        if let Some(state) = &*self.untaken.lock() {
            return (!state.is_null()).then(|| state.clone());
        }
        let saved: Vec<[String; 5]> = self.tabs().into_iter().map(|(_, row)| row).collect();
        Tool::save_state(&saved)
    }

    fn restore_state(&self, state: Value) {
        match Tool::saved_tabs(&state) {
            SavedTabs::Nothing => {}
            saved => {
                *self.untaken.lock() = Some(state);
                self.post(Job::Restore(saved));
            }
        }
    }

    fn has_contents(&self) -> bool {
        if let Some(state) = &*self.untaken.lock() {
            return !state.is_null();
        }
        self.rows.lock().iter().any(|Row(_, [_, target, marked, _], _)| target != DEFAULT_TARGET || marked != DEFAULT_REQUEST)
    }

    fn clear_state(&self) {
        forget_attacks();
        *self.untaken.lock() = Some(Value::Null);
        self.post(Job::Clear);
    }

    fn live_intruder(&self) -> Option<Arc<dyn LiveIntruder>> {
        Some(self.me.upgrade()?)
    }
}

/// The panes an attack is started from: a tab's, or those of an attack window that repeats it.
#[derive(Clone)]
pub struct AttackSource {
    pub target: Entity<TargetPanel>,
    pub positions: Entity<PositionsPanel>,
    pub payloads: Entity<PayloadsPanel>,
    pub options: Entity<OptionsPanel>,
    pub pool: Entity<ResourcePoolPanel>,
}

impl AttackSource {
    fn parts(&self, cx: &App) -> AttackConfig {
        let mut rest = BTreeMap::from([("attackType".to_string(), self.positions.read(cx).attack_type().name().to_string())]);
        rest.extend(self.pool.read(cx).capture(cx).into_iter().map(|(k, v)| (format!("pool/{k}"), v)));
        rest.extend(self.options.read(cx).capture().into_iter().map(|(k, v)| (format!("settings/{k}"), v)));
        AttackConfig { rest, payloads: self.payloads.read(cx).config(cx) }
    }

    fn config(&self, cx: &App) -> BTreeMap<String, String> {
        self.parts(cx).capture()
    }

    fn apply_config(&self, m: &BTreeMap<String, String>, window: &mut Window, cx: &mut App) {
        let type_ = m.get("attackType").and_then(|s| AttackType::value_of(s)).unwrap_or_else(|| self.positions.read(cx).attack_type());
        self.positions.update(cx, |p, cx| p.set_attack_type(type_, window, cx));
        self.payloads.update(cx, |p, cx| p.follow(&self.positions, window, cx));
        self.payloads.update(cx, |p, cx| p.apply(&Tool::under(m, "payloads/"), window, cx));
        self.pool.update(cx, |p, cx| p.apply(&Tool::under(m, "pool/"), window, cx));
        self.options.update(cx, |p, cx| p.apply(&Tool::under(m, "settings/"), window, cx));
    }
}

pub struct IntruderUi {
    core: Arc<Intruder>,
    page: Rc<RefCell<Option<Entity<IntruderView>>>>,
}

impl IntruderUi {
    pub fn new(core: Arc<Intruder>) -> Self {
        IntruderUi { core, page: Rc::default() }
    }
}

impl ToolUi for IntruderUi {
    fn module(&self) -> Arc<dyn ToolModule> {
        self.core.clone()
    }

    fn tabs(&mut self, window: &mut Window, cx: &mut App) -> Vec<Tab> {
        let settings = self.core.ctx.settings().clone();
        settings_dialog::register("Intruder", move |window, cx| cx.new(|cx| intruder_settings_panel::settings_page(&settings, window, cx)).into(), cx);
        let core = self.core.clone();
        let view = cx.new(|cx| IntruderView::new(core, window, cx));
        *self.page.borrow_mut() = Some(view.clone());
        vec![Tab::new(Tool::NAME, view)]
    }

    fn hotkey(&self, name: &str, shown: Option<usize>, window: &mut Window, cx: &mut App) -> bool {
        let Some(view) = self.page.borrow().clone().filter(|_| shown.is_some()) else { return false };
        view.update(cx, |v, cx| v.hotkey(name, window, cx))
    }

    fn menus(&self) -> Vec<Menu> {
        let page = self.page.clone();
        vec![Menu::new(Tool::NAME, move |m, window, cx| {
            let Some(view) = page.borrow().clone() else { return m };
            fill_menu(m, &view, window, cx)
        })]
    }
}

struct AttackTab {
    id: u64,
    title: SharedString,
    source: AttackSource,
    payload_pane: Entity<PayloadPane>,
    dock: Entity<DockState>,
    intro_closed: bool,
    _subs: [Subscription; 5],
}

impl AttackTab {
    fn config(&self, cx: &App) -> BTreeMap<String, String> {
        self.source.config(cx)
    }
}

pub struct IntruderView {
    core: Arc<Intruder>,
    tabs: Vec<AttackTab>,
    selected: usize,
    counter: i32,
    intro_shown: bool,
    next_id: u64,
}

impl IntruderView {
    pub fn new(core: Arc<Intruder>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let poster = bridge::connect_in(window, cx, |view: &mut Self, jobs: Vec<Job>, window, cx| view.run(jobs, window, cx));
        core.connect(poster);
        let fresh = !core.ctx.settings().get_bool(Tool::INTRO_HIDDEN, false);
        let mut view = IntruderView { core, tabs: Vec::new(), selected: 0, counter: 0, intro_shown: false, next_id: 1 };
        // A job held for the page is posted but only seen next turn, so a tab must exist meanwhile.
        view.new_tab(None, window, cx);
        view.intro_shown = fresh;
        view
    }

    fn run(&mut self, jobs: Vec<Job>, window: &mut Window, cx: &mut Context<Self>) {
        let mut restored = false;
        for job in jobs {
            match job {
                Job::Send(svc, req, caption) => self.open_from_sink(svc, req, caption, window, cx),
                Job::Restore(saved) => {
                    self.restore(saved, window, cx);
                    restored = true;
                }
                Job::Clear => {
                    self.tabs.clear();
                    self.counter = 0;
                    self.new_tab(None, window, cx);
                }
                Job::Open(row) => self.open_row(&row, window, cx),
                Job::Start(plan, tx) => self.launch(*plan, move |attack| drop(tx.send(attack)), cx),
            }
        }
        self.refresh_rows(cx);
        // A state that came after the Clear just done is still to be restored.
        self.core.untaken.lock().take_if(|state| restored || state.is_null());
        cx.notify();
    }

    fn open_from_sink(&mut self, svc: Option<HttpService>, req: Option<HttpMessage>, caption: Option<SharedString>, window: &mut Window, cx: &mut Context<Self>) {
        let i = self.new_tab(caption, window, cx);
        let tab = &self.tabs[i];
        tab.source.target.update(cx, |t, cx| t.set(svc.as_ref(), window, cx));
        tab.source.positions.update(cx, |p, cx| p.set_request(req.as_ref(), window, cx));
        self.after_positions(i, window, cx);
    }

    fn restore(&mut self, saved: SavedTabs, window: &mut Window, cx: &mut Context<Self>) {
        match saved {
            SavedTabs::Marked(marked) => {
                // A project saved before Intruder had tabs: one marked request on the current tab.
                let i = if self.tabs.is_empty() { self.new_tab(None, window, cx) } else { self.selected };
                let tab = &self.tabs[i];
                tab.source.positions.update(cx, |p, cx| p.set_marked_text(&marked, window, cx));
                self.after_positions(i, window, cx);
            }
            SavedTabs::Tabs(rows) => {
                self.tabs.clear();
                self.selected = 0;
                for row in &rows {
                    self.open_row(row, window, cx);
                }
                if self.tabs.is_empty() {
                    self.new_tab(None, window, cx);
                }
                // Keep the numbering above any restored numeric title.
                let titles: Vec<String> = self.tabs.iter().map(|t| t.title.to_string()).collect();
                self.counter = Tool::tab_counter(self.counter, titles.iter().map(String::as_str));
            }
            SavedTabs::Nothing => {}
        }
    }

    /// A row as it is saved, of three cells at least.
    fn open_row(&mut self, row: &[String], window: &mut Window, cx: &mut Context<Self>) {
        let i = self.new_tab(Some(row[Tool::S_TITLE].clone().into()), window, cx);
        let source = self.tabs[i].source.clone();
        source.target.update(cx, |t, cx| t.set_text(&row[Tool::S_TARGET], window, cx));
        if let Some(host) = row.get(Tool::S_HOST) {
            source.target.update(cx, |t, cx| t.set_update_host_header(Tool::parse_boolean(host), cx));
        }
        source.positions.update(cx, |p, cx| p.set_marked_text(&row[Tool::S_MARKED], window, cx));
        if let Some(config) = Tool::saved_config(row) {
            source.apply_config(&config, window, cx);
        }
        self.after_positions(i, window, cx);
    }

    fn new_tab(&mut self, title: Option<SharedString>, window: &mut Window, cx: &mut Context<Self>) -> usize {
        let id = self.next_id;
        self.next_id += 1;
        let target = cx.new(|cx| TargetPanel::new(window, cx));
        let positions = cx.new(|cx| PositionsPanel::new(window, cx));
        let payloads = cx.new(|cx| PayloadsPanel::new(window, cx));
        let pool = cx.new(|cx| ResourcePoolPanel::new("attack", window, cx));
        let options = cx.new(|cx| OptionsPanel::new(window, cx));
        positions.update(cx, |p, cx| p.set_target_row(target.clone(), cx));
        let settings = self.core.ctx.settings().clone();
        options.update(cx, |o, cx| o.apply_defaults(&settings, cx));
        {
            let settings = settings.clone();
            positions.update(cx, |p, _| p.set_append_placement(move || settings.get(IntruderSettings::AUTO_PLACE, "replace") == "append"));
        }
        let source = AttackSource { target, positions: positions.clone(), payloads: payloads.clone(), options, pool };
        let start_source = source.clone();
        let me = cx.entity().downgrade();
        positions.update(cx, |p, _| {
            let (menu_me, ctx) = (me.clone(), self.core.ctx.clone());
            p.set_menu(move |menu, _, _| exchange_rows(menu, &ctx, &MessageActions::EXCHANGE, hand_over(menu_me.clone())));
            let (me, start_source) = (me.clone(), start_source.clone());
            p.set_start_action(move |window, cx| {
                let (me, start_source) = (me.clone(), start_source.clone());
                let _ = me.update(cx, |v, cx| v.start_attack(start_source, window, cx));
            });
        });
        let payload_pane = {
            let (close_me, never_me) = (cx.entity().downgrade(), cx.entity().downgrade());
            let on_close = move |window: &mut Window, cx: &mut App| {
                let _ = close_me.update(cx, |v: &mut Self, cx| v.close_payload_intro(id, false, window, cx));
            };
            let on_never = move |window: &mut Window, cx: &mut App| {
                let _ = never_me.update(cx, |v: &mut Self, cx| v.close_payload_intro(id, true, window, cx));
            };
            cx.new(|_| PayloadPane::new(payloads.clone(), on_close, on_never))
        };
        let subs = [
            cx.subscribe_in(&positions, window, move |v: &mut Self, _, _: &Changed, window, cx| {
                if let Some(i) = v.tabs.iter().position(|t| t.id == id) {
                    v.after_positions(i, window, cx);
                }
                v.refresh_rows(cx);
            }),
            cx.subscribe(&source.target, |v, _, _: &Changed, cx| v.refresh_rows(cx)),
            cx.observe(&source.payloads, |v, _, cx| v.refresh_rows(cx)),
            cx.observe(&source.options, |v, _, cx| v.refresh_rows(cx)),
            cx.observe(&source.pool, |v, _, cx| v.refresh_rows(cx)),
        ];
        let title = match title {
            Some(t) if !t.trim().is_empty() => t,
            _ => {
                self.counter += 1;
                self.counter.to_string().into()
            }
        };
        let tab = AttackTab { id, title, source, payload_pane, dock: DockState::new(cx), intro_closed: false, _subs: subs };
        let start = settings.get(IntruderSettings::NEW_TAB, "default");
        let copy = Tool::new_tab_source(&start, self.tabs.len()).map(|from| self.tabs[from].config(cx));
        self.tabs.push(tab);
        let i = self.tabs.len() - 1;
        if let Some(config) = copy {
            let source = self.tabs[i].source.clone();
            source.apply_config(&config, window, cx);
        }
        self.close_intro();
        self.selected = i;
        self.after_positions(i, window, cx);
        self.refresh_rows(cx);
        i
    }

    fn after_positions(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(i) else { return };
        tab.source.payloads.update(cx, |p, cx| p.follow(&tab.source.positions, window, cx));
        self.show_payload_pane(i, cx);
    }

    fn show_payload_pane(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(i) else { return };
        let hidden = tab.intro_closed || tab.source.positions.read(cx).position_count(cx) > 0 || self.core.ctx.settings().get_bool(Tool::PAYLOADS_INTRO_HIDDEN, false);
        tab.payload_pane.update(cx, |p, cx| p.set_hidden(hidden, cx));
    }

    fn close_payload_intro(&mut self, id: u64, never: bool, _: &mut Window, cx: &mut Context<Self>) {
        if never {
            self.core.ctx.settings().set_bool(Tool::PAYLOADS_INTRO_HIDDEN, true);
        }
        if let Some(i) = self.tabs.iter().position(|t| t.id == id) {
            self.tabs[i].intro_closed = true;
            self.show_payload_pane(i, cx);
        }
    }

    fn refresh_rows(&mut self, cx: &App) {
        let rows = self
            .tabs
            .iter()
            .map(|t| {
                let (target, host) = t.source.target.read_with(cx, |p, cx| (p.text(cx), p.update_host_header()));
                let marked = t.source.positions.read(cx).marked_text(cx);
                Row(t.id, [t.title.to_string(), target, marked, host.to_string()], t.source.parts(cx))
            })
            .collect();
        *self.core.rows.lock() = rows;
    }

    fn close_intro(&mut self) {
        self.intro_shown = false;
    }

    fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.tabs.len() {
            self.selected = index;
            cx.notify();
        }
    }

    fn hotkey(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.intro_shown {
            return false;
        }
        if name == MessageActions::ASK_AI {
            self.send_to(MessageActions::AGENT, cx);
            return true;
        }
        if let Some(to) = tab_strip::tab_for_hotkey(name, self.selected, self.tabs.len()) {
            self.select(to, cx);
            return true;
        }
        self.tabs.get(self.selected).is_some_and(|t| t.source.positions.clone().update(cx, |p, cx| p.hotkey(name, window, cx)))
    }

    fn rename(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(title) = self.tabs.get(index).map(|t| t.title.to_string()) else { return };
        let me = cx.entity().downgrade();
        ui::input_dialog_with(window, cx, "Input", Tool::RENAME_PROMPT, &title, move |name, _, cx| {
            let name = name.trim().to_string();
            if name.is_empty() {
                return;
            }
            let _ = me.update(cx, |v, cx| {
                if let Some(t) = v.tabs.get_mut(index) {
                    t.title = name.clone().into();
                }
                v.refresh_rows(cx);
                cx.notify();
            });
        });
    }

    fn duplicate(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(from) = self.tabs.get(index) else { return };
        let (text, host) = from.source.target.read_with(cx, |t, cx| (t.text(cx), t.update_host_header()));
        let marked = from.source.positions.read(cx).marked_text(cx);
        let i = self.new_tab(None, window, cx);
        let tab = &self.tabs[i];
        tab.source.target.update(cx, |t, cx| {
            t.set_text(&text, window, cx);
            t.set_update_host_header(host, cx);
        });
        tab.source.positions.update(cx, |p, cx| p.set_marked_text(&marked, window, cx));
        self.after_positions(i, window, cx);
    }

    /// Closes the tabs `which` picks, never the last one. Landing on the "+" tab opens a blank tab.
    fn close_tabs(&mut self, which: impl Fn(usize, usize) -> bool, pivot: usize, window: &mut Window, cx: &mut Context<Self>) {
        let before: Vec<u64> = self.tabs.iter().map(|t| t.id).collect();
        let selected_id = self.tabs.get(self.selected).map(|t| t.id);
        if self.tabs.len() > 1 {
            let mut i = 0;
            self.tabs.retain(|_| {
                let close = which(i, pivot);
                i += 1;
                !close
            });
        }
        let after: Vec<u64> = self.tabs.iter().map(|t| t.id).collect();
        match tab_strip::tab_landing(&before, &after, selected_id) {
            Some(i) => self.selected = i,
            None => {
                self.new_tab(None, window, cx);
            }
        }
        self.refresh_rows(cx);
        cx.notify();
    }

    fn copy_config_to(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let config = self.tabs.get(self.selected).map(|t| t.config(cx));
        if let (Some(config), Some(tab)) = (config, self.tabs.get(index)) {
            let source = tab.source.clone();
            source.apply_config(&config, window, cx);
            self.after_positions(index, window, cx);
        }
    }

    fn copy_config_to_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(config) = self.tabs.get(self.selected).map(|t| t.config(cx)) else { return };
        let i = self.new_tab(None, window, cx);
        let source = self.tabs[i].source.clone();
        source.apply_config(&config, window, cx);
        self.after_positions(i, window, cx);
    }

    fn current_config(&self, cx: &App) -> Option<BTreeMap<String, String>> {
        self.tabs.get(self.selected).map(|t| t.config(cx))
    }

    fn start_current(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(source) = self.tabs.get(self.selected).map(|t| t.source.clone()) {
            self.start_attack(source, window, cx);
        }
    }

    fn send_to(&mut self, tool: &str, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.selected) else { return };
        let marked = tab.source.positions.read(cx).marked_text(cx);
        let svc = tab.source.target.read(cx).service(cx);
        let req = HttpMessage::new(Tool::repeater_request(&marked));
        self.core.ctx.send_to(tool, Some(&svc), Some(&req), None, None);
    }

    fn save_config_to_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(config) = self.current_config(cx) else { return };
        let mut fc = FileChooser::new();
        fc.set_selected_file(Some(PathBuf::from(Tool::CONFIG_FILE)));
        fc.show_save_dialog(window, cx, move |f, window, cx| {
            let Some(f) = f else { return };
            if let Err(msg) = std::fs::write(&f, config_text(&config)) {
                ui::message_dialog(window, cx, DialogKind::Error, "Save attack config", format!("Could not save: {msg}"));
            }
        });
    }

    fn save_config_to_library(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(config) = self.current_config(cx) else { return };
        ui::input_dialog(window, cx, "Save attack config", "Name for this attack configuration", move |name, window, cx| {
            let name = name.trim().to_string();
            if !name.is_empty() {
                library_dialog::write(Tool::CONFIG_KIND, &name, &config_text(&config), window, cx);
            }
        });
    }

    fn load_config_from_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.get(self.selected).is_none() {
            return;
        }
        let me = cx.entity().downgrade();
        FileChooser::new().show_open_dialog(window, cx, move |path, window, cx| {
            let Some(path) = path else { return };
            let _ = me.update(cx, |_, cx| {
                cx.spawn_in(window, async move |this, cx| {
                    let p = path.clone();
                    let read = cx.background_executor().spawn(async move { std::fs::read_to_string(&p) }).await;
                    let _ = this.update_in(cx, |v: &mut Self, window, cx| match read {
                        Ok(text) => {
                            let m = config_from(Some(&text));
                            if m.is_empty() {
                                ui::message_dialog(window, cx, DialogKind::Warning, "Load attack config", "The file does not contain an attack configuration.");
                            } else if let Some(tab) = v.tabs.get(v.selected) {
                                let source = tab.source.clone();
                                let i = v.selected;
                                source.apply_config(&m, window, cx);
                                v.after_positions(i, window, cx);
                            }
                        }
                        Err(e) => ui::message_dialog(window, cx, DialogKind::Error, "Load attack config", format!("Could not read: {e}")),
                    });
                })
                .detach();
            });
        });
    }

    fn load_config_from_library(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.get(self.selected).is_none() {
            return;
        }
        let me = cx.entity().downgrade();
        library_dialog::pick(window, cx, Tool::CONFIG_KIND, "Load attack config", move |name, window, cx| {
            let text = rustsuite_core::ui::LibraryDialog::read(Tool::CONFIG_KIND, &name);
            let m = config_from(text.as_deref());
            if m.is_empty() {
                return;
            }
            let _ = me.update(cx, |v, cx| {
                if let Some(tab) = v.tabs.get(v.selected) {
                    let source = tab.source.clone();
                    let i = v.selected;
                    source.apply_config(&m, window, cx);
                    v.after_positions(i, window, cx);
                }
            });
        });
    }

    fn choose_payload_lists(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let s = self.core.ctx.settings().clone();
        let dir = s.get(IntruderSettings::LISTS_DIR, "");
        let body = Tool::lists_message(&s.get(IntruderSettings::LISTS, "builtin"), &dir);
        // The buttons are shown in reverse, so button `i` is option 2 - `i`.
        let (s_answer, dir_answer) = (s.clone(), dir.clone());
        OptionDialog::new("Configure predefined payload lists").buttons(&["Cancel", "Choose a directory...", "Use the built-in lists"]).default_button(0).show(
            window,
            cx,
            move |_, _| div().child(ui::text(body.clone())).into_any_element(),
            move |answer, window, cx| {
                let Some(display) = answer else { return };
                match 2 - display as i32 {
                    0 => s_answer.set(IntruderSettings::LISTS, "builtin"),
                    1 => {
                        let s = s_answer.clone();
                        let start = (!dir_answer.is_empty()).then(|| PathBuf::from(&dir_answer));
                        let mut fc = FileChooser::starting_at(start.as_deref());
                        fc.set_file_selection_mode(rustsuite_core::ui::SelectionMode::DirectoriesOnly);
                        fc.show_open_dialog(window, cx, move |folder, _, _| {
                            if let Some(f) = folder {
                                s.set(IntruderSettings::LISTS_DIR, &f.to_string_lossy());
                                s.set(IntruderSettings::LISTS, "custom");
                            }
                        });
                    }
                    _ => {}
                }
            },
        );
    }

    pub fn start_attack(&mut self, source: AttackSource, window: &mut Window, cx: &mut Context<Self>) {
        let position_count = source.positions.read(cx).position_count(cx);
        let marked_text = source.positions.read(cx).marked_text(cx);
        let base = original_values(&marked_text);
        source.payloads.update(cx, |p, cx| p.follow(&source.positions, window, cx));
        let sets = source.payloads.read(cx).active_sets();
        // A sniper whose single set has a BASE rule needs per-position payloads.
        let per_position = source.positions.read(cx).attack_type() == AttackType::Sniper && sets.len() == 1 && sets[0].read(cx).uses_base();
        let count = if per_position { position_count.max(0) as usize } else { sets.len() };
        let mut materialised = Vec::new();
        let mut originals = std::collections::HashMap::new();
        for k in 0..count {
            let set = &sets[if per_position { 0 } else { k }];
            let b = base.get(k).map(String::as_str).unwrap_or("");
            let (payloads, sent_to_plain) = set.read(cx).materialise(b);
            materialised.push(payloads);
            originals.extend(sent_to_plain);
        }
        let svc = source.target.read(cx).service(cx);
        let update_host = source.target.read(cx).update_host_header();
        let errors = Tool::attack_errors(position_count, &materialised, per_position, svc.host());

        let mut grep = source.options.read(cx).response_grep();
        grep.set_originals(originals);
        let marked = if update_host { with_host(&marked_text, &svc) } else { marked_text };
        let settings = self.core.ctx.settings().clone();
        let plan = Plan {
            svc,
            marked,
            update_host,
            type_: source.positions.read(cx).attack_type(),
            positions: position_count,
            payloads: materialised,
            grep,
            options: source.options.read(cx).engine_options(),
            follow: source.options.read(cx).follow_redirects(),
            http2: source.options.read(cx).prefers_http2(Some(&settings)),
            config: source.config(cx),
            pool: source.pool.update(cx, |p, cx| p.selected(cx)),
        };
        if errors.is_empty() {
            self.launch(plan, |_| {}, cx);
            return;
        }
        let (plan, me) = (Cell::new(Some(plan)), cx.entity().downgrade());
        attack_config_dialog::ignore(&errors, window, cx, move |ignored, _, cx| {
            if let Some(plan) = plan.take().filter(|p| ignored && !p.svc.host().is_empty()) {
                let _ = me.update(cx, |v, cx| v.launch(plan, |_| {}, cx));
            }
        });
    }

    /// `told` is dropped when the window cannot be opened.
    fn launch(&mut self, plan: Plan, told: impl FnOnce(Arc<Attack>) + 'static, cx: &mut Context<Self>) {
        if !plan.http2 || !plan.svc.secure() {
            self.open_attack(plan, HttpMode::Http1, told, cx);
            return;
        }
        // Asking the server whether it speaks HTTP/2 blocks, so it is not done on the UI thread.
        let probe = plan.svc.clone();
        cx.spawn(async move |view, cx| {
            let mode = cx.background_executor().spawn(async move { if NetworkConfig::speaks_http2(&probe) { HttpMode::Http2 } else { HttpMode::Http1 } }).await;
            let _ = view.update(cx, |v, cx| v.open_attack(plan, mode, told, cx));
        })
        .detach();
    }

    fn open_attack(&mut self, plan: Plan, mode: HttpMode, told: impl FnOnce(Arc<Attack>) + 'static, cx: &mut Context<Self>) {
        let (suite, me, number) = (self.core.ctx.clone(), cx.entity().downgrade(), Attack::next_number());
        let title = rustsuite_core::intruder::ResultsWindow::title(number, Some(&plan.svc));
        results_window::open(Some(suite.clone()), title, plan.grep.column_names(), plan.grep.column_classes(), false, cx, move |w, window, cx| {
            let again = Rc::new(move |src: AttackSource, window: &mut Window, cx: &mut App| {
                let _ = me.update(cx, |v, cx| v.start_attack(src, window, cx));
            });
            w.set_attack(plan.type_, &plan.svc, &plan.marked, plan.update_host, plan.config.clone(), Some(again), window, cx);
            w.set_save_to_project(plan.options.save_to_project);
            let attack = Attack::start(number, plan, mode, suite, w.sink());
            let (on_close, on_pause) = (attack.clone(), attack.clone());
            w.set_on_close(move || on_close.stop());
            w.set_pause_control(move |on| _ = on_pause.set_paused(on, true));
            told(attack);
        });
    }
}

impl Render for IntruderView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = theme::palette();
        if self.intro_shown {
            let close = act(cx, |v: &mut Self, _, _| v.close_intro());
            let never = act(cx, |v: &mut Self, _, _| {
                v.core.ctx.settings().set_bool(Tool::INTRO_HIDDEN, true);
                v.close_intro();
            });
            return ToolIntro::new("Intruder", Tool::INTRO, tool_intro::crosshair(), 33., 306., close, never).into_any_element();
        }
        let titles: Vec<SharedString> = self.tabs.iter().map(|t| t.title.clone()).collect();
        let selected = self.selected.min(self.tabs.len().saturating_sub(1));
        let content = self.tabs.get(selected).map(|tab| self.tab_body(tab));
        let view = cx.entity().downgrade();
        let strip = tab_strip::wrap("intruder-tabs", titles, selected)
            .content(div().size_full().children(content))
            .on_select(val(cx, |v: &mut Self, i: usize, _, cx| v.select(i, cx)))
            .on_close(val(cx, |v: &mut Self, i: usize, window, cx| v.close_tabs(|a, b| a == b, i, window, cx)))
            .on_new(act(cx, |v: &mut Self, window, cx| {
                v.new_tab(None, window, cx);
            }))
            .tab_menu(
                move |i, m, window, cx| {
                    let _ = view.update(cx, |v, cx| v.select(i, cx));
                    tab_menu(m, view.clone(), i, window, cx)
                },
                val(cx, move |v: &mut Self, i: usize, window, cx| v.rename(i, window, cx)),
            );
        div().id("intruder-page").size_full().bg(p.bg).child(strip).into_any_element()
    }
}

impl IntruderView {
    fn tab_body(&self, tab: &AttackTab) -> AnyElement {
        let t = theme::palette().text;
        let s = self.core.ctx.settings();
        let left = s.get(IntruderSettings::SIDE_POSITION, "right") == "left";
        let collapsed = s.get(IntruderSettings::SIDE_MODE, "auto") == "collapsed";
        let items = vec![
            Item::new("Payloads", tab.payload_pane.clone(), Some(glyphs::section(18., t))),
            Item::new("Resource pool", tab.source.pool.clone(), Some(glyphs::clock(18., t))),
            Item::new("Settings", tab.source.options.clone(), Some(glyphs::gear(18., t))),
        ];
        side_dock::build(&tab.dock, tab.source.positions.clone(), items, left, collapsed, "Intruder settings", move |window, cx| {
            settings_dialog::open(Some(window), Some("Intruder"), cx);
        })
        .into_any_element()
    }
}

struct PayloadPane {
    payloads: Entity<PayloadsPanel>,
    hidden: bool,
    on_close: PaneAction,
    on_never: PaneAction,
}

impl PayloadPane {
    fn new(payloads: Entity<PayloadsPanel>, on_close: impl Fn(&mut Window, &mut App) + 'static, on_never: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        PayloadPane { payloads, hidden: false, on_close: Rc::new(on_close), on_never: Rc::new(on_never) }
    }

    fn set_hidden(&mut self, hidden: bool, cx: &mut Context<Self>) {
        if self.hidden != hidden {
            self.hidden = hidden;
            cx.notify();
        }
    }

    fn intro(&self) -> EmptyState {
        let p = theme::palette();
        let close = self.on_close.clone();
        let close_btn = ui::button("payloads-intro-close", "Close").on_click(move |_, window, cx| close(window, cx));
        let never_action = self.on_never.clone();
        let never = div()
            .id("payloads-intro-never")
            .plain_font()
            .text_color(p.accent)
            .cursor_pointer()
            .on_click(move |_, window, cx| never_action(window, cx))
            .child(ui::text("Don't show this again"));
        let art = empty_state::icon("payloads", |g| {
            for y in [6.0, 12.0, 18.0] {
                g.line(3.5, y, 3.5, y).line(8.5, y, 21.0, y);
            }
        });
        empty_state::general(Some(art), 33., "Payloads", Tool::PAYLOADS_INTRO, 239., p.bg, vec![close_btn.into_any_element()]).footer(never, 30.)
    }
}

impl Render for PayloadPane {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        if self.hidden { div().size_full().child(self.payloads.clone()).into_any_element() } else { self.intro().into_any_element() }
    }
}

fn hand_over(view: WeakEntity<IntruderView>) -> impl Fn(&'static str, &mut App) {
    move |tool, cx| {
        let _ = view.update(cx, |v, cx| v.send_to(tool, cx));
    }
}

fn fill_menu(mut m: PopupMenu, view: &Entity<IntruderView>, window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
    let has_tab = !view.read(cx).tabs.is_empty();
    let others: Vec<(usize, SharedString)> = {
        let v = view.read(cx);
        v.tabs.iter().enumerate().filter(|(i, _)| *i != v.selected).map(|(i, t)| (i, t.title.clone())).collect()
    };
    let run = |f: fn(&mut IntruderView, &mut Window, &mut Context<IntruderView>)| {
        let view = view.downgrade();
        move |_: &gpui_kit::ClickEvent, window: &mut Window, cx: &mut App| {
            let _ = view.update(cx, |v, cx| f(v, window, cx));
        }
    };
    let suite = view.read(cx).core.ctx.clone();
    if has_tab {
        m = exchange_rows(m, &suite, &MessageActions::EXCHANGE, hand_over(view.downgrade()));
    }
    m = m.item(PopupMenuItem::new("Start attack").disabled(!has_tab).on_click(run(|v, window, cx| v.start_current(window, cx))));
    let (open_suite, settings) = (suite.clone(), suite.settings().clone());
    m.item(PopupMenuItem::new("Open saved attack").on_click(move |_, window, cx| results_window::open_saved(Some(open_suite.clone()), window, cx)))
        .item(PopupMenuItem::new("Send to Repeater").disabled(!has_tab).on_click(run(|v, _, cx| v.send_to("repeater", cx))))
        .separator()
        .submenu("Save attack config", window, cx, {
            let view = view.downgrade();
            move |m, _, _| {
                let (a, b) = (view.clone(), view.clone());
                m.item(PopupMenuItem::new("To file").disabled(!has_tab).on_click(move |_, window, cx| {
                    let _ = a.update(cx, |v, cx| v.save_config_to_file(window, cx));
                }))
                .item(PopupMenuItem::new("To configuration library").disabled(!has_tab).on_click(move |_, window, cx| {
                    let _ = b.update(cx, |v, cx| v.save_config_to_library(window, cx));
                }))
            }
        })
        .submenu("Load attack config", window, cx, {
            let view = view.downgrade();
            move |m, _, _| {
                let (a, b) = (view.clone(), view.clone());
                m.item(PopupMenuItem::new("From file").disabled(!has_tab).on_click(move |_, window, cx| {
                    let _ = a.update(cx, |v, cx| v.load_config_from_file(window, cx));
                }))
                .item(PopupMenuItem::new("From configuration library").disabled(!has_tab).on_click(move |_, window, cx| {
                    let _ = b.update(cx, |v, cx| v.load_config_from_library(window, cx));
                }))
            }
        })
        .submenu("Copy attack config", window, cx, {
            let (view, others) = (view.downgrade(), others.clone());
            move |mut m, _, _| {
                for (i, title) in &others {
                    let (view, i) = (view.clone(), *i);
                    m = m.item(PopupMenuItem::new(format!("To tab {title}")).on_click(move |_, window, cx| {
                        let _ = view.update(cx, |v, cx| v.copy_config_to(i, window, cx));
                    }));
                }
                if !others.is_empty() {
                    m = m.separator();
                }
                let view = view.clone();
                m.item(PopupMenuItem::new("To a new tab").on_click(move |_, window, cx| {
                    let _ = view.update(cx, |v, cx| v.copy_config_to_new(window, cx));
                }))
            }
        })
        .separator()
        .submenu("New tab behavior", window, cx, {
            let s = settings.clone();
            move |m, _, _| {
                radio_items(
                    m,
                    &s,
                    IntruderSettings::NEW_TAB,
                    "default",
                    &[("default", "Use default attack config"), ("first", "Copy config from first tab"), ("last", "Copy config from last tab")],
                )
            }
        })
        .submenu("Automatic payload positions", window, cx, {
            let s = settings.clone();
            move |m, _, _| radio_items(m, &s, IntruderSettings::AUTO_PLACE, "replace", &[("replace", "Replace base parameter value"), ("append", "Append to base parameter value")])
        })
        .separator()
        .item(PopupMenuItem::new("Configure predefined payload lists").on_click(run(|v, window, cx| v.choose_payload_lists(window, cx))))
        .item(PopupMenuItem::new("Close attack results preferences").on_click(|_, window, cx| settings_dialog::open(Some(window), Some("Intruder"), cx)))
}

fn radio_items(mut m: PopupMenu, s: &Arc<Settings>, key: &'static str, def: &'static str, values: &[(&'static str, &str)]) -> PopupMenu {
    let now = s.get(key, def);
    for (value, label) in values {
        let (s, value) = (s.clone(), value.to_string());
        m = m.item(PopupMenuItem::new(label.to_string()).checked(value == now).on_click(move |_, _, _| s.set(key, &value)));
    }
    m
}

fn tab_menu(mut m: PopupMenu, view: WeakEntity<IntruderView>, index: usize, _: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
    let Some(v) = view.upgrade() else { return m };
    let count = v.read(cx).tabs.len();
    let item = |m: PopupMenu, label: &str, enabled: bool, f: fn(&mut IntruderView, usize, &mut Window, &mut Context<IntruderView>)| {
        let view = view.clone();
        m.item(PopupMenuItem::new(label.to_string()).disabled(!enabled).on_click(move |_, window, cx| {
            let _ = view.update(cx, |v, cx| f(v, index, window, cx));
        }))
    };
    m = item(m, "Rename tab", true, |v, i, window, cx| v.rename(i, window, cx));
    m = item(m, "Duplicate tab", true, |v, i, window, cx| v.duplicate(i, window, cx));
    m = m.separator();
    m = item(m, "Close tab", count > 1, |v, i, window, cx| v.close_tabs(|a, b| a == b, i, window, cx));
    m = item(m, "Close other tabs", count > 1, |v, i, window, cx| v.close_tabs(|a, b| a != b, i, window, cx));
    m = item(m, "Close tabs to the left", index > 0, |v, i, window, cx| v.close_tabs(|a, b| a < b, i, window, cx));
    m = item(m, "Close tabs to the right", index < count - 1, |v, i, window, cx| v.close_tabs(|a, b| a > b, i, window, cx));
    m
}

#[cfg(test)]
mod tests {
    use gpui_kit::{AppContext as _, TestAppContext, px, size};
    use rustsuite_core::core::{Settings, SuiteContext, ToolModule as _};
    use rustsuite_core::intruder::{self as model, AttackType};

    use super::{Intruder, IntruderView};

    #[gpui_kit::test]
    fn the_saved_state_follows_the_target(cx: &mut TestAppContext) {
        let _ = Settings::in_memory();
        let core = Intruder::new(&SuiteContext::new());
        let page = core.clone();
        let (window, view) = rustsuite_ui::testing::open(cx, size(px(1200.), px(800.)), |window, cx| cx.new(|cx| IntruderView::new(page, window, cx)));
        cx.update_window(window, |_, window, cx| {
            let target = view.read(cx).tabs[0].source.target.clone();
            target.update(cx, |t, cx| t.set_text("https://shop.example", window, cx));
        })
        .expect("the window is open");
        cx.run_until_parked();
        let saved = core.save_state().expect("a state").to_string();
        assert!(saved.contains("https://shop.example"), "{saved}");
    }

    fn config(pairs: &[(&str, &str)]) -> std::collections::BTreeMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[gpui_kit::test]
    fn a_tab_comes_back_with_its_attack_configuration(cx: &mut TestAppContext) {
        let _ = Settings::in_memory();
        let open = |cx: &mut TestAppContext| {
            let core = Intruder::new(&SuiteContext::new());
            let page = core.clone();
            let (window, view) = rustsuite_ui::testing::open(cx, size(px(1200.), px(800.)), |window, cx| cx.new(|cx| IntruderView::new(page, window, cx)));
            (core, window, view)
        };
        let (core, window, view) = open(cx);
        // Each pane is changed on its own, as its controls do it.
        let panes: [fn(&super::AttackSource, &mut gpui_kit::Window, &mut gpui_kit::App); 4] = [
            |s, window, cx| s.positions.update(cx, |p, cx| p.set_attack_type(AttackType::ClusterBomb, window, cx)),
            |s, window, cx| s.payloads.update(cx, |p, cx| p.apply(&config(&[("1/list", "2"), ("1/list/0", "alpha"), ("1/list/1", "b\u{e9}\n"), ("set", "1")]), window, cx)),
            |s, window, cx| s.options.update(cx, |p, cx| p.apply(&config(&[("retries", "7")]), window, cx)),
            |s, window, cx| s.pool.update(cx, |p, cx| p.apply(&config(&[("existing", "false"), ("name", "slow")]), window, cx)),
        ];
        for change in panes {
            cx.update_window(window, |_, window, cx| change(&view.read(cx).tabs[0].source.clone(), window, cx)).expect("the window is open");
            cx.run_until_parked();
        }
        let saved = core.save_state().expect("a state");

        let (other, _, view) = open(cx);
        other.restore_state(saved.clone());
        cx.run_until_parked();
        cx.read(|cx| {
            let source = &view.read(cx).tabs[0].source;
            assert_eq!(source.positions.read(cx).attack_type(), AttackType::ClusterBomb);
            let sets = source.payloads.read(cx).active_sets();
            assert_eq!(sets[1].read(cx).payloads(""), ["alpha", "b\u{e9}\n"]);
            let all = source.config(cx);
            assert_eq!([&all["payloads/set"], &all["settings/retries"], &all["pool/name"], &all["pool/existing"]], ["1", "7", "slow", "false"]);
        });
        assert_eq!(other.save_state(), Some(saved), "and is saved again as it was");

        // A project saved before the configuration was.
        let (old, _, view) = open(cx);
        old.restore_state(serde_json::json!([["Login", "https://a", "GET /?q=\u{a7}x\u{a7} HTTP/1.1", "false"]]));
        cx.run_until_parked();
        cx.read(|cx| {
            let tab = &view.read(cx).tabs[0];
            assert_eq!((tab.title.as_ref(), tab.source.positions.read(cx).attack_type()), ("Login", AttackType::Sniper));
        });
    }

    #[gpui_kit::test]
    fn the_payload_count_follows_the_marked_value(cx: &mut TestAppContext) {
        let _ = Settings::in_memory();
        let core = Intruder::new(&SuiteContext::new());
        let (window, view) = rustsuite_ui::testing::open(cx, size(px(1200.), px(800.)), |window, cx| cx.new(|cx| IntruderView::new(core, window, cx)));
        let source = cx.read(|cx| view.read(cx).tabs[0].source.clone());
        let frobber = model::PayloadSet::new().labels().iter().position(|l| l.contains("frobber")).expect("a frobber").to_string();
        cx.update_window(window, |_, window, cx| source.payloads.update(cx, |p, cx| p.apply(&config(&[("0/type", &frobber)]), window, cx))).expect("the window is open");
        for (value, count) in [("AB", "2"), ("ABCDEF", "6")] {
            let marked = format!("GET /?q=\u{a7}{value}\u{a7} HTTP/1.1");
            cx.update_window(window, |_, window, cx| source.positions.update(cx, |p, cx| p.set_marked_text(&marked, window, cx))).expect("the window is open");
            cx.run_until_parked();
            let shown = cx.read(|cx| source.payloads.read(cx).active_sets()[0].read(cx).counts.clone());
            assert_eq!(shown, [count, count], "payloads and requests for {value}");
        }
    }

    #[gpui_kit::test]
    fn closing_tabs_goes_by_their_places_before_the_close(cx: &mut TestAppContext) {
        let _ = Settings::in_memory();
        let core = Intruder::new(&SuiteContext::new());
        let (window, view) = rustsuite_ui::testing::open(cx, size(px(1200.), px(800.)), |window, cx| cx.new(|cx| IntruderView::new(core, window, cx)));
        cx.update_window(window, |_, window, cx| {
            view.update(cx, |v, cx| {
                for _ in 0..3 {
                    v.new_tab(None, window, cx);
                }
                let titles = |v: &IntruderView| v.tabs.iter().map(|t| t.title.to_string()).collect::<Vec<_>>();
                v.close_tabs(|a, b| a == b, 1, window, cx);
                assert_eq!(titles(v), ["1", "3", "4"]);
                v.close_tabs(|a, b| a < b, 1, window, cx);
                assert_eq!(titles(v), ["3", "4"]);
                v.close_intro();
                v.select(1, cx);
                assert!(v.hotkey("Go to next tab", window, cx) && v.selected == 0, "round to the first");
                assert!(v.hotkey("Go to previous tab", window, cx) && v.selected == 1);
                assert!(!v.hotkey("Send Repeater request", window, cx));
            })
        })
        .expect("the window is open");
    }
}
