//! The Repeater tool. [`Repeater`] holds the tabs' model behind a lock, so the sink, the autosave
//! thread and the send workers can reach it; [`RepeaterView`] is the page that draws it.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Weak, mpsc};

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::*;
use parking_lot::{Mutex, MutexGuard};
use rustsuite_core::core::{HttpMessage, HttpService, SuiteContext, ToolModule};
use rustsuite_core::repeater::{LiveRepeater, RepeaterEvent, RepeaterListener, RepeaterTab, RepeaterTabState, RepeaterTool, SendRefused, SendWorker, TabAction, TabEdit};
use rustsuite_ui::bridge::{self, Poster};
use rustsuite_ui::message_editor::MessageEditor;
use rustsuite_ui::tool::{Menu, Tab, ToolUi};
use rustsuite_ui::tool_intro::{self, ToolIntro};
use rustsuite_ui::ui::{act, val};
use rustsuite_ui::{settings_dialog, tab_strip, ui};
use serde_json::Value;

use crate::repeater_settings_panel::settings_page;
use crate::repeater_tab::{self, Bars, Seen, TabUi};

pub(crate) enum Job {
    /// Redraw from the model.
    Changed,
    Opened(u64),
    Restored,
    /// Sends this tab on the UI thread; its latest worker is the answer.
    Send(u64, mpsc::Sender<Option<SendWorker>>),
    /// For the agent, with the answers of [`LiveRepeater`].
    Edit(u64, TabEdit, mpsc::Sender<bool>),
    SendInScope(u64, mpsc::Sender<Option<Result<SendWorker, SendRefused>>>),
}

/// Runs after "Configure target details" closes, OK or not.
pub(crate) type Then = Box<dyn FnOnce(&mut RepeaterView, &mut Window, &mut Context<RepeaterView>)>;

pub struct Repeater {
    me: Weak<Repeater>,
    pub(crate) ctx: Arc<SuiteContext>,
    model: Mutex<RepeaterTool>,
    view: Mutex<Option<Poster<Job>>>,
}

impl Repeater {
    pub fn new(ctx: &Arc<SuiteContext>) -> Arc<Self> {
        Arc::new_cyclic(|me: &Weak<Repeater>| {
            let heard = me.clone();
            let listener: RepeaterListener = Arc::new(move |e| {
                if let Some(r) = heard.upgrade() {
                    r.heard(e);
                }
            });
            Repeater { me: me.clone(), ctx: ctx.clone(), model: Mutex::new(RepeaterTool::new(ctx.clone(), listener)), view: Mutex::new(None) }
        })
    }

    /// Hold it briefly, and call nothing under it that calls back into the Repeater (the context's
    /// listeners, a view).
    pub fn model(&self) -> MutexGuard<'_, RepeaterTool> {
        self.model.lock()
    }

    pub(crate) fn with_tab<R>(&self, id: u64, f: impl FnOnce(&mut RepeaterTab) -> R) -> Option<R> {
        let mut m = self.model.lock();
        let i = m.index_of(id)?;
        Some(f(m.tab_mut(i)))
    }

    /// Runs on the worker's thread; the send is logged once the lock is let go.
    fn heard(&self, e: RepeaterEvent) {
        let unlogged = self.model.lock().handle_unlogged(e);
        if let Some(outcome) = unlogged {
            outcome.log(&self.ctx);
        }
        self.post(Job::Changed);
    }

    /// With no page the job is dropped, and with it the answer that a caller waits for.
    pub(crate) fn post(&self, job: Job) {
        let view = self.view.lock().clone();
        if let Some(v) = view {
            v.post(job);
        }
    }

    fn open_tab(&self, svc: Option<HttpService>, req: Option<HttpMessage>, caption: Option<&str>) {
        let id = {
            let mut m = self.model.lock();
            let i = m.new_tab(svc, req, caption);
            m.tab(i).id()
        };
        self.post(Job::Opened(id));
    }
}

impl LiveRepeater for Repeater {
    fn model(&self) -> MutexGuard<'_, RepeaterTool> {
        self.model.lock()
    }

    fn edit(&self, id: u64, edit: TabEdit) -> bool {
        let (tx, rx) = mpsc::channel();
        self.post(Job::Edit(id, edit, tx));
        rx.recv().unwrap_or(false)
    }

    fn send(&self, id: u64) -> Option<Result<SendWorker, SendRefused>> {
        let (tx, rx) = mpsc::channel();
        self.post(Job::SendInScope(id, tx));
        rx.recv().ok().flatten()
    }

    fn cancel(&self, id: u64) {
        self.with_tab(id, RepeaterTab::cancel);
        self.post(Job::Changed);
    }
}

impl ToolModule for Repeater {
    fn name(&self) -> String {
        RepeaterTool::NAME.into()
    }

    /// The Settings page is registered by [`RepeaterUi`], which has the UI context.
    fn init(&self, ctx: &Arc<SuiteContext>) {
        let me = self.me.clone();
        let sink = move |svc: Option<&HttpService>, req: Option<&HttpMessage>, _: Option<&HttpMessage>, caption: Option<&str>| {
            if let Some(r) = me.upgrade() {
                r.open_tab(svc.cloned(), req.cloned(), caption);
            }
        };
        ctx.register_sink(RepeaterTool::NAME, Arc::new(sink));
    }

    fn save_state(&self) -> Option<Value> {
        let tabs = self.model.lock().save_state()?;
        serde_json::to_value(tabs).ok()
    }

    fn restore_state(&self, state: Value) {
        let Ok(tabs) = serde_json::from_value::<Vec<RepeaterTabState>>(state) else { return };
        if tabs.is_empty() {
            return;
        }
        self.model.lock().restore_state(tabs);
        self.post(Job::Restored);
    }

    fn has_contents(&self) -> bool {
        self.model.lock().request_tabs().iter().any(|t| !t.request.is_empty())
    }

    fn clear_state(&self) {
        self.model.lock().clear();
        self.post(Job::Restored);
    }

    fn live_repeater(&self) -> Option<Arc<dyn LiveRepeater>> {
        Some(self.me.upgrade()?)
    }
}

pub struct RepeaterUi {
    core: Arc<Repeater>,
    page: Rc<RefCell<Option<Entity<RepeaterView>>>>,
}

impl RepeaterUi {
    pub fn new(core: Arc<Repeater>) -> Self {
        RepeaterUi { core, page: Rc::default() }
    }

    /// The page once `tabs` has made it.
    pub fn page(&self) -> Rc<RefCell<Option<Entity<RepeaterView>>>> {
        self.page.clone()
    }
}

impl ToolUi for RepeaterUi {
    fn module(&self) -> Arc<dyn ToolModule> {
        self.core.clone()
    }

    fn tabs(&mut self, window: &mut Window, cx: &mut App) -> Vec<Tab> {
        let settings = self.core.ctx.settings().clone();
        settings_dialog::register("Repeater", move |window, cx| cx.new(|cx| settings_page(&settings, window, cx)).into(), cx);
        let core = self.core.clone();
        let view = cx.new(|cx| RepeaterView::new(core, window, cx));
        *self.page.borrow_mut() = Some(view.clone());
        vec![Tab::new(RepeaterTool::NAME, view)]
    }

    fn hotkey(&self, name: &str, shown: Option<usize>, window: &mut Window, cx: &mut App) -> bool {
        let Some(view) = self.page.borrow().clone().filter(|_| shown.is_some()) else { return false };
        view.update(cx, |v, cx| v.hotkey(name, window, cx))
    }

    fn menus(&self) -> Vec<Menu> {
        let (core, page) = (self.core.clone(), self.page.clone());
        vec![Menu::new(RepeaterTool::NAME, move |mut m, window, cx| {
            let view = page.borrow().clone();
            if let Some(view) = &view
                && let Some((id, req)) = view.read(cx).front()
            {
                m = repeater_tab::settings_menu(m, &core, &view.downgrade(), id, false, window, cx)
                    .separator()
                    .submenu("Action", window, cx, move |m, window, cx| MessageEditor::fill_menu(&req, m, window, cx))
                    .separator();
            }
            for action in RepeaterTool::MENU_ACTIONS {
                let view = view.as_ref().map(Entity::downgrade);
                m = m.item(PopupMenuItem::new(action.label()).on_click(move |_, window, cx| {
                    if let Some(v) = &view {
                        let _ = v.update(cx, |v, cx| v.act_on(action, v.selected, window, cx));
                    }
                }));
            }
            m
        })]
    }
}

pub struct RepeaterView {
    pub(crate) core: Arc<Repeater>,
    /// In the model's order once synced.
    tabs: Vec<TabUi>,
    /// The id of the tab in front.
    pub(crate) selected: u64,
}

impl RepeaterView {
    pub fn new(core: Arc<Repeater>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let poster = bridge::connect_in(window, cx, |view: &mut Self, jobs: Vec<Job>, window, cx| view.run(jobs, window, cx));
        *core.view.lock() = Some(poster);
        core.model().tabs();
        let mut view = RepeaterView { core, tabs: Vec::new(), selected: 0 };
        view.sync(window, cx);
        view.selected = view.tabs.last().map_or(0, |t| t.id);
        view
    }

    pub fn selected(&self) -> usize {
        self.tabs.iter().position(|t| t.id == self.selected).unwrap_or(0)
    }

    pub fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(t) = self.tabs.get(index) {
            self.selected = t.id;
            cx.notify();
        }
    }

    /// False when `name` is no hotkey action of the Repeater's.
    pub fn hotkey(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.core.model().intro_shown() {
            return false;
        }
        if name == "Send Repeater request" {
            if self.core.with_tab(self.selected, |t| t.can_send()).unwrap_or(false) {
                self.send(self.selected, window, cx);
            }
            return true;
        }
        let Some(to) = tab_strip::tab_for_hotkey(name, self.selected(), self.tabs.len()) else { return false };
        self.select(to, cx);
        true
    }

    pub fn editors(&self, index: usize) -> Option<(Entity<MessageEditor>, Entity<MessageEditor>)> {
        self.tabs.get(index).map(|t| (t.req.clone(), t.resp.clone()))
    }

    pub fn tab_action(&mut self, action: TabAction, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.tabs.get(index).map(|t| t.id) {
            self.act_on(action, id, window, cx);
        }
    }

    fn front(&self) -> Option<(u64, Entity<MessageEditor>)> {
        self.tabs.iter().find(|t| t.id == self.selected).map(|t| (t.id, t.req.clone()))
    }

    fn run(&mut self, jobs: Vec<Job>, window: &mut Window, cx: &mut Context<Self>) {
        for job in jobs {
            match job {
                Job::Changed => {}
                Job::Opened(id) => {
                    self.sync(window, cx);
                    if self.tabs.iter().any(|t| t.id == id) {
                        self.selected = id;
                    }
                }
                Job::Restored => {
                    self.sync(window, cx);
                    self.selected = self.tabs.last().map_or(0, |t| t.id);
                }
                Job::Send(id, tx) => self.send_then(id, Some(Box::new(move |worker| drop(tx.send(worker)))), window, cx),
                Job::Edit(id, edit, tx) => drop(tx.send(self.edit(id, edit, window, cx))),
                Job::SendInScope(id, tx) => {
                    self.pull(cx);
                    drop(tx.send(self.core.with_tab(id, RepeaterTab::send_in_scope)));
                }
            }
        }
        self.sync(window, cx);
        cx.notify();
    }

    /// Brings the widgets in line with the model. A request editor is only ever set by its own tab: what
    /// the user types is the model's request.
    pub(crate) fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let seen: Vec<(u64, HttpService, Option<Seen>)> = {
            let m = self.core.model();
            m.request_tabs()
                .iter()
                .map(|t| {
                    let shown = self.tabs.iter().find(|u| u.id == t.id()).map(|u| u.shown);
                    (t.id(), t.service(), (shown != Some(Seen::key(t))).then(|| Seen::of(t, shown.is_none())))
                })
                .collect()
        };
        let mut old = std::mem::take(&mut self.tabs);
        for (id, service, seen) in seen {
            match (old.iter().position(|u| u.id == id), seen) {
                (Some(k), seen) => {
                    let mut tab = old.swap_remove(k);
                    tab.req.update(cx, |e, _| e.set_service(service));
                    if let Some(s) = seen {
                        tab.show_response(&s, cx);
                    }
                    self.tabs.push(tab);
                }
                (None, Some(s)) => self.tabs.push(TabUi::new(&self.core, &s, window, cx)),
                (None, None) => {}
            }
        }
    }

    /// The change listener misses an edit in the hex view, so the requests are read before they are used.
    fn pull(&self, cx: &App) {
        let mut m = self.core.model();
        for t in &self.tabs {
            let bytes = t.req.read(cx).bytes();
            if let Some(i) = m.index_of(t.id)
                && m.tab(i).request != bytes
            {
                m.tab_mut(i).request = bytes.to_vec();
            }
        }
    }

    fn show(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.sync(window, cx);
        self.selected = id;
        cx.notify();
    }

    fn new_blank_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = {
            let mut m = self.core.model();
            let i = m.new_blank_tab();
            m.tab(i).id()
        };
        self.show(id, window, cx);
    }

    pub(crate) fn act_on(&mut self, action: TabAction, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            TabAction::Rename => self.rename(id, window, cx),
            TabAction::Duplicate => {
                self.pull(cx);
                let made = {
                    let mut m = self.core.model();
                    m.index_of(id).map(|i| {
                        let n = m.duplicate_tab(i);
                        m.tab(n).id()
                    })
                };
                if let Some(made) = made {
                    self.show(made, window, cx);
                }
            }
            TabAction::SendAllInSequence => self.send_all_in_sequence(cx),
            TabAction::SendAllInParallel => self.send_all_in_parallel(window, cx),
            TabAction::Close => self.close(RepeaterTool::close_tab, id, window, cx),
            TabAction::CloseOthers => self.close(RepeaterTool::close_other_tabs, id, window, cx),
            TabAction::CloseLeft => self.close(RepeaterTool::close_tabs_to_the_left, id, window, cx),
            TabAction::CloseRight => self.close(RepeaterTool::close_tabs_to_the_right, id, window, cx),
            TabAction::ReopenClosed => {
                let made = {
                    let mut m = self.core.model();
                    m.reopen_closed().map(|i| m.tab(i).id())
                };
                if let Some(made) = made {
                    self.show(made, window, cx);
                }
            }
        }
    }

    fn rename(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(title) = self.core.with_tab(id, |t| t.title.clone()) else { return };
        let view = cx.entity().downgrade();
        ui::input_dialog_with(window, cx, "Input", RepeaterTool::RENAME_PROMPT, &title, move |name, _, cx| {
            let _ = view.update(cx, |v, cx| {
                let mut m = v.core.model();
                if let Some(i) = m.index_of(id) {
                    m.rename_tab(i, Some(&name));
                }
                cx.notify();
            });
        });
    }

    /// The agent's. False when the tab has closed.
    fn edit(&mut self, id: u64, edit: TabEdit, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // A tab opened since the last batch has its editors by now.
        self.sync(window, cx);
        let Some(tab) = self.tabs.iter().find(|t| t.id == id) else { return false };
        let service = {
            let mut m = self.core.model();
            let Some(i) = m.index_of(id) else { return false };
            m.rename_tab(i, edit.title.as_deref());
            let t = m.tab_mut(i);
            if let Some(svc) = &edit.service {
                t.use_target(svc);
            }
            t.service()
        };
        if let Some(request) = edit.request {
            tab.req.update(cx, |e, cx| e.replace_message(service, request, window, cx));
        }
        if let Some(more) = edit.notes {
            let kept = self.core.with_tab(id, |t| t.notes.clone()).unwrap_or_default();
            let notes = if kept.is_empty() { more } else { format!("{kept}\n{more}") };
            self.core.with_tab(id, |t| t.notes.clone_from(&notes));
            tab.show_notes(&self.core, &notes, window, cx);
        }
        // The editor told the model of the request only after this update.
        self.pull(cx);
        if edit.close {
            self.act_on(TabAction::Close, id, window, cx);
        }
        true
    }

    /// Landing on the "+" tab opens a blank tab.
    fn close(&mut self, which: fn(&mut RepeaterTool, usize), id: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.pull(cx);
        let (before, after) = {
            let mut m = self.core.model();
            let Some(i) = m.index_of(id) else { return };
            let ids = |m: &RepeaterTool| m.request_tabs().iter().map(RepeaterTab::id).collect::<Vec<u64>>();
            let before = ids(&m);
            which(&mut m, i);
            (before, ids(&m))
        };
        match tab_strip::tab_landing(&before, &after, Some(self.selected)) {
            Some(i) => self.show(after[i], window, cx),
            None => self.new_blank_tab(window, cx),
        }
    }

    pub(crate) fn send(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.send_then(id, None, window, cx);
    }

    /// With no target yet, asks for one first. `answer` is told the tab's latest worker afterwards.
    fn send_then(&mut self, id: u64, answer: Option<Box<dyn FnOnce(Option<SendWorker>)>>, window: &mut Window, cx: &mut Context<Self>) {
        self.pull(cx);
        let refused = self.core.with_tab(id, |t| t.send().err()).flatten();
        let latest = move |v: &RepeaterView| v.core.with_tab(id, |t| t.worker()).flatten();
        if refused == Some(SendRefused::NoTarget) {
            let then: Then = Box::new(move |v, _, _| {
                v.send_if_targeted(id);
                if let Some(a) = answer {
                    a(latest(v));
                }
            });
            self.target_dialog(id, Some(then), window, cx);
        } else if let Some(a) = answer {
            a(latest(self));
        }
        cx.notify();
    }

    fn send_if_targeted(&self, id: u64) {
        self.core.with_tab(id, |t| {
            if t.target_known() {
                let _ = t.send();
            }
        });
    }

    pub(crate) fn cancel(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.core.with_tab(id, RepeaterTab::cancel);
        self.sync(window, cx);
        cx.notify();
    }

    pub(crate) fn navigate(&mut self, id: u64, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let moved = self
            .core
            .with_tab(id, |t| {
                let from = t.history_pos();
                t.navigate(delta);
                (t.history_pos() != from).then(|| (t.service(), HttpMessage::new(t.request.clone())))
            })
            .flatten();
        if let (Some((svc, request)), Some(tab)) = (moved, self.tabs.iter().find(|t| t.id == id)) {
            tab.req.update(cx, |e, cx| e.set_message(Some(svc), Some(request), None, cx));
        }
        self.sync(window, cx);
        cx.notify();
    }

    fn send_all_in_parallel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pull(cx);
        let sent = self.core.model().send_all_in_parallel();
        let unknown: Vec<u64> = sent.into_iter().filter(|(_, r)| matches!(r, Err(SendRefused::NoTarget))).map(|(id, _)| id).collect();
        self.configure_each(unknown, window, cx);
        cx.notify();
    }

    /// Asks for the target of each of `ids` in turn and sends those that got one.
    fn configure_each(&mut self, mut ids: Vec<u64>, window: &mut Window, cx: &mut Context<Self>) {
        if ids.is_empty() {
            return;
        }
        let id = ids.remove(0);
        let then: Then = Box::new(move |v, window, cx| {
            v.send_if_targeted(id);
            v.configure_each(ids, window, cx);
        });
        self.target_dialog(id, Some(then), window, cx);
    }

    /// On its own thread: each tab is sent on the UI thread and its response waited for before the next.
    fn send_all_in_sequence(&mut self, cx: &mut Context<Self>) {
        self.pull(cx);
        let core = self.core.clone();
        let _ = self.core.model().send_all_in_sequence(move |id| {
            let (tx, rx) = mpsc::channel();
            core.post(Job::Send(id, tx));
            rx.recv().ok().flatten()
        });
    }
}

impl Render for RepeaterView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (intro, rows, bars) = {
            let m = self.core.model();
            let rows: Vec<(u64, SharedString)> = self.tabs.iter().filter_map(|t| m.index_of(t.id).map(|i| (t.id, m.tab(i).title.clone().into()))).collect();
            (m.intro_shown(), rows, m.index_of(self.selected).map(|i| Bars::of(m.tab(i))))
        };
        if intro {
            let close = act(cx, |v: &mut Self, _, _| v.core.model().close_intro());
            let never = act(cx, |v: &mut Self, _, _| {
                v.core.ctx.settings().set_bool(RepeaterTool::INTRO_HIDDEN, true);
                v.core.model().close_intro();
            });
            return ToolIntro::new("Repeater", RepeaterTool::INTRO, tool_intro::repeat(), 33., 268., close, never).into_any_element();
        }
        let selected = rows.iter().position(|(id, _)| *id == self.selected).unwrap_or(0);
        let ids: Rc<Vec<u64>> = Rc::new(rows.iter().map(|(id, _)| *id).collect());
        let titles = rows.into_iter().map(|(_, title)| title).collect();
        let content = self.tabs.iter().find(|t| t.id == self.selected).zip(bars).map(|(t, b)| t.render(b, &self.core, cx));
        let (on_select, on_close, on_rename, on_menu) = (ids.clone(), ids.clone(), ids.clone(), ids);
        let (core, view) = (self.core.clone(), cx.entity().downgrade());
        let strip = tab_strip::wrap("repeater-tabs", titles, selected)
            .content(div().size_full().children(content))
            .on_select(val(cx, move |v: &mut Self, i: usize, _, _| v.selected = on_select[i]))
            .on_close(val(cx, move |v: &mut Self, i: usize, window, cx| v.act_on(TabAction::Close, on_close[i], window, cx)))
            .on_new(act(cx, |v: &mut Self, window, cx| v.new_blank_tab(window, cx)))
            .tab_menu(
                move |i, mut m, _, cx| {
                    let id = on_menu[i];
                    let _ = view.update(cx, |v, cx| {
                        v.selected = id;
                        cx.notify();
                    });
                    let rows = {
                        let model = core.model();
                        model.index_of(id).map(|k| model.tab_menu(k)).unwrap_or_default()
                    };
                    for row in rows {
                        m = match row {
                            None => m.separator(),
                            Some((action, enabled)) => {
                                let view = view.clone();
                                m.item(PopupMenuItem::new(action.label()).disabled(!enabled).on_click(move |_, window, cx| {
                                    let _ = view.update(cx, |v, cx| v.act_on(action, id, window, cx));
                                }))
                            }
                        };
                    }
                    m
                },
                val(cx, move |v: &mut Self, i: usize, window, cx| v.rename(on_rename[i], window, cx)),
            );
        div().id("repeater-page").size_full().child(strip).test_support().into_any_element()
    }
}
