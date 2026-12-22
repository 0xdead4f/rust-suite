//! The AI Agent tab: the chats of the project, the open one, and the input. What is said is
//! `rustsuite_core::agent::chats`'s; the tab draws it, and calls it.

use std::collections::HashSet;
use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::base::{ResizableState, h_resizable, resizable_panel};
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::message_scroller::MessageScroller;
use gpui_kit::component::select::{SearchableVec, SelectEvent, SelectState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rustsuite_core::agent::chats::{Attachment, Chats, Line, State, Summary};
use rustsuite_core::agent::config;
use rustsuite_core::agent::mcp_client::written_out;
use rustsuite_core::agent::model;
use rustsuite_core::agent::skills::Skill;
use rustsuite_core::agent::turn::{CLOSED, PAUSED, STOPPED};
use rustsuite_ui::glyphs::{self, IconButton};
use rustsuite_ui::theme::palette;
use rustsuite_ui::ui::{self, DialogKind, OptionDialog, UiFont as _};
use rustsuite_ui::{bridge, empty_state, shell};

use crate::{Agent, NAME};
use conversation::Shown;
use input::{Editing, Models};

mod browser;
mod conversation;
mod findings;
mod folds;
mod input;
mod logged;
mod scan;
#[cfg(test)]
mod tests;
mod trace;

const ABOUT: &str = "An assistant that reads the traffic of this project, tests what it suspects and works the suite's tools for you. \
    It sees only what is in Target scope and what you attach. What it reads is sent to the provider of the model you choose. \
    To have requests checked in the background, right-click them anywhere and choose AI scan.";

pub struct Chat {
    agent: Arc<Agent>,
    list: Vec<Summary>,
    /// The chats that came to rest while nobody looked.
    unseen: HashSet<String>,
    search: Entity<InputState>,
    /// The chats the search left, while there is one.
    found: Option<HashSet<String>>,
    searching: Task<()>,
    list_hidden: bool,
    divider: Entity<ResizableState>,
    /// The chat on show; none is a new one, which is made by its first question.
    open: Option<String>,
    shown: Shown,
    /// Whether what it did is on show in figures, in place of what was said.
    traced: bool,
    /// Whether the steps of the agent are listed rather than told in one line.
    unfolded: bool,
    /// The findings of the project, while they are on show in place of a chat.
    findings: Option<Vec<findings::Found>>,
    input: Entity<TextareaState>,
    attached: Vec<Attachment>,
    /// The question in the input, when it is one that was put before.
    editing: Option<Editing>,
    /// What the next question goes to.
    model: String,
    models: Entity<SelectState<Models>>,
    /// Whether any provider can be used, once that is known.
    ready: Option<bool>,
    /// How many projects were opened: what was asked about one must not go on in the next.
    projects: usize,
    /// The button that leads from a subagent back to its chat.
    back: FocusHandle,
    skills: Vec<Skill>,
    /// The skill Enter takes of those offered, unless Escape put them away.
    skill: Option<usize>,
    /// Whether the providers and skills were read since the window last came to the front.
    looked: bool,
    looking: Task<()>,
    /// Draws the times in the list anew.
    ticking: Task<()>,
    pages: browser::Pages,
}

impl Chat {
    pub fn new(agent: Arc<Agent>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(2, 10).submit_on_enter(true).placeholder("Ask the agent. Shift+Enter makes a new line, / names a skill."));
        cx.subscribe_in(&input, window, |v, _, e: &InputEvent, window, cx| match e {
            InputEvent::PressEnter { shift: false, .. } => v.send(window, cx),
            InputEvent::Change => {
                v.skill = Some(0);
                cx.notify();
            }
            _ => {}
        })
        .detach();
        let search = cx.new(|cx| ui::search_state(window, cx));
        cx.subscribe(&search, |v, _, e: &InputEvent, cx| {
            if let InputEvent::Change = e {
                v.search(cx);
            }
        })
        .detach();
        let models = cx.new(|cx| SelectState::new(SearchableVec::new(Vec::new()), None, window, cx).searchable(true));
        cx.subscribe_in(&models, window, |v, _, e: &SelectEvent<Models>, window, cx| {
            if let SelectEvent::Confirm(Some(reference)) = e {
                v.choose(reference, window, cx);
            }
        })
        .detach();
        // Settings have a window of their own: what was set there counts once the user is back.
        cx.observe_window_activation(window, |v, window, cx| {
            if window.is_window_active() {
                v.looked = false;
                cx.notify();
            }
        })
        .detach();
        let changes = bridge::connect_in(window, cx, Self::follow);
        agent.chats.listen(move |id| {
            changes.post(id.to_string());
        });
        agent.sink.connect(bridge::connect_in(window, cx, |v, _, window, cx| v.take(window, cx)));
        agent.scans.connect(bridge::connect_in(window, cx, |v, _, window, cx| v.take_scan(window, cx)));
        Chat {
            list: agent.chats.list(),
            unseen: HashSet::new(),
            search,
            found: None,
            searching: Task::ready(()),
            list_hidden: false,
            divider: ui::divider(cx),
            open: None,
            shown: Shown::new(cx),
            traced: false,
            unfolded: false,
            findings: None,
            input,
            attached: Vec::new(),
            editing: None,
            model: config::get().model.clone(),
            models,
            ready: None,
            projects: 0,
            back: cx.focus_handle(),
            skills: Vec::new(),
            skill: None,
            looked: false,
            looking: Task::ready(()),
            ticking: Task::ready(()),
            pages: browser::Pages::new(window, cx),
            agent,
        }
    }

    /// The chats with these ids have changed, or with "" all of them.
    fn follow(&mut self, changed: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let known = std::mem::replace(&mut self.list, self.agent.chats.list());
        let all = changed.iter().any(String::is_empty);
        if self.list.iter().any(|c| c.state == State::Waiting && changed.contains(&c.id)) {
            shell::badge_tool(NAME, cx);
        }
        self.read_findings(cx);
        if all {
            // What is attached was the former project's.
            self.leave_edit(window, cx);
            self.attached.clear();
            self.unseen.clear();
            self.projects += 1;
            self.pages.leave();
            self.show(None, window, cx);
        } else if self.open.as_ref().is_some_and(|open| changed.contains(open)) {
            self.refresh(window, cx);
        }
        if !all {
            for chat in Self::ended(&known, &self.list) {
                if self.open.as_ref() == Some(&chat.id) && shell::selected_tool(cx) == NAME && window.is_window_active() {
                    continue;
                }
                // Whoever has stopped it knows.
                if chat.error.as_deref() != Some(STOPPED) {
                    self.unseen.insert(chat.id.clone());
                    shell::badge_tool(NAME, cx);
                }
                if chat.scanning {
                    self.scan_over(&chat, window, cx);
                }
            }
        }
        let ids = |list: &[Summary]| list.iter().map(|c| c.id.clone()).collect::<HashSet<_>>();
        if all || ids(&known) != ids(&self.list) {
            self.search(cx);
        }
        cx.notify();
    }

    /// Put the chat `id` on show, or a new one.
    fn show(&mut self, id: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_edit(window, cx);
        let model = id.as_deref().and_then(|id| self.agent.chats.with(id, |c| c.model.clone())).filter(|m| !m.is_empty());
        self.model = model.unwrap_or_else(|| config::get().model.clone());
        self.models.update(cx, |m, cx| m.set_selected_value(&self.model.clone().into(), window, cx));
        self.traced &= id.is_some();
        self.open = id;
        self.findings = None;
        self.shown = Shown::new(cx);
        self.refresh(window, cx);
        self.follow_pages();
    }

    /// A new chat, with the input ready for its question.
    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show(None, window, cx);
        self.input.update(cx, |i, cx| i.focus(window, cx));
    }

    /// Leave the chats whose title or text has what was typed in the search field.
    fn search(&mut self, cx: &mut Context<Self>) {
        let wanted = self.search.read(cx).value().trim().to_lowercase();
        if wanted.is_empty() {
            self.searching = Task::ready(());
            self.found = None;
            return cx.notify();
        }
        let (chats, list) = (self.agent.chats.clone(), self.list.clone());
        let found = cx.background_executor().spawn(async move {
            let has = |text: &str| text.to_lowercase().contains(&wanted);
            let said = |line: &Line| match line {
                Line::User { attached, text } => has(text) || attached.iter().any(|a| has(&a.label)),
                Line::Agent(text) => has(text),
                _ => false,
            };
            let matches = |c: &Summary| has(&c.title) || chats.with(&c.id, |c| c.history.clone()).is_some_and(|h| h.lines().iter().any(said));
            list.into_iter().filter(matches).map(|c| c.id).collect()
        });
        self.searching = cx.spawn(async move |this, cx| {
            let found = found.await;
            this.update(cx, |v, cx| {
                v.found = Some(found);
                cx.notify();
            })
            .ok();
        });
    }

    /// The chats of the list. One that waits for the user is there whatever is searched for.
    fn listed(&self) -> impl Iterator<Item = &Summary> {
        self.list.iter().filter(|c| c.state == State::Waiting || self.found.as_ref().is_none_or(|found| found.contains(&c.id)))
    }

    fn rows(&mut self, range: Range<usize>, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = palette();
        let chats: Vec<Summary> = self.listed().skip(range.start).take(range.len()).cloned().collect();
        // The work of a subagent is shown under the chat it is for.
        let shown = self.shown.errand.as_ref().map(|errand| &errand.of).or(self.open.as_ref()).cloned();
        let row = |c: Summary| {
            let (open, unseen) = (shown.as_ref() == Some(&c.id), self.unseen.contains(&c.id));
            let used = self.browsing(&c.id);
            let menu = chat_menu(cx.entity().downgrade(), &self.agent, &c, used.is_some());
            let (tip, state) = (details(&c, used.as_ref()), status(&c, unseen, used.as_ref().is_some_and(|used| used.asks)));
            let id = SharedString::from(c.id);
            let found = c.worst.map(|worst| {
                let count = if c.findings == 1 { "1 finding".into() } else { format!("{} findings", c.findings) };
                div().flex_none().text_color(findings::color(worst)).child(ui::text(count))
            });
            let kind = c.scan.then(|| div().flex_none().child(ui::text("Scan")));
            // What it is at may be long, and is cut off first.
            let (state, doing) = state;
            let about = kind.into_iter().chain(state).chain(found).map(|part| (part, false)).chain(doing.map(|part| (part, true)));
            let about = about.enumerate().map(|(i, (part, cut))| {
                let dot = (i > 0).then(|| div().flex_none().child(ui::text("·")));
                div().flex().when(cut, |d| d.min_w_0()).when(!cut, |d| d.flex_none()).gap(px(4.)).children(dot).child(part)
            });
            let mark = if c.state == State::Working {
                folds::busy().into_any_element()
            } else {
                let mark = if c.scan { glyphs::search } else { glyphs::sparkle };
                mark(14., if c.state == State::Waiting { p.accent } else { p.muted }).into_any_element()
            };
            let pages = used.map(|used| {
                let (to, tip) = (id.to_string(), format!("Show the browser: {}", used.told()));
                let show = cx.listener(move |v, _: &ClickEvent, window, cx| {
                    // The row under it would do the same without the browser.
                    cx.stop_propagation();
                    v.show_pages(to.clone(), window, cx);
                });
                let glyph = browser::glyph(if used.driven || used.asks { p.accent } else { p.muted });
                IconButton::new((ElementId::from(id.clone()), "pages"), glyph).tip(tip.clone()).on_click(show).role(Role::Button).aria_label(tip)
            });
            let to = id.to_string();
            let row = ui::tab_stop(div().id(id.clone()), true, true)
                .role(Role::ListItem)
                .aria_selected(open)
                .on_click(cx.listener(move |v, _, window, cx| v.show(Some(to.clone()), window, cx)));
            let text = ui::tooltip(div().id((ElementId::from(id.clone()), "about")), tip)
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(div().truncate().when(unseen, |d| d.bold_font()).child(ui::text(c.title)))
                .child(div().flex().min_w_0().overflow_hidden().gap(px(4.)).text_color(p.muted).children(about));
            ui::observed(row, None, true, window, cx)
                .flex()
                .items_center()
                .gap(px(8.))
                .w_full()
                .h(px(ui::tall(44.)))
                .pl(px(10.))
                .pr(px(4.))
                .cursor_pointer()
                .plain_font()
                .text_color(p.text)
                .hover(|s| if open { s } else { s.bg(p.surface) })
                .when(open, |d| d.bg(p.accent_light))
                .child(div().flex_none().w(px(16.)).flex().justify_center().child(mark))
                .child(text)
                .children(pages)
                .child(glyphs::menu_button((ElementId::from(id), "menu"), "More", menu.clone()))
                .context_menu(menu)
                .into_any_element()
        };
        chats.into_iter().map(row).collect()
    }

    /// The chats of the project, and the way to its findings.
    fn side(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = palette();
        let count = self.listed().count();
        let rows = if count > 0 {
            uniform_list("agent-chats", count, cx.processor(Self::rows)).size_full().into_any_element()
        } else {
            let none = if self.found.is_some() { "No chat has this in it." } else { "The chats and scans of this project are listed here." };
            div().p(px(10.)).plain_font().text_color(p.muted).child(ui::text(none)).into_any_element()
        };
        let new = ui::button("agent-new", "New chat").icon(glyphs::plus(12., p.text)).on_click(cx.listener(|v, _, window, cx| v.start(window, cx)));
        let head = div().flex_none().flex().flex_col().gap(px(8.)).p(px(10.)).child(new).child(ui::search_field(&self.search).id("agent-search"));
        let (found, open) = (self.list.iter().map(|c| c.findings).sum::<usize>(), self.findings.is_some());
        let worst = self.list.iter().filter_map(|c| c.worst).min();
        let count = div().flex_none().text_color(worst.map_or(p.muted, findings::color)).child(ui::text(found.to_string()));
        let row = ui::tab_stop(div().id("agent-findings-open"), true, true).role(Role::Button).aria_label(format!("Findings, {found}")).aria_selected(open);
        let findings = ui::observed(row.on_click(cx.listener(|v, _, window, cx| v.show_findings(window, cx))), None, true, window, cx)
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(ui::tall(30.)))
            .px(px(10.))
            .mb(px(4.))
            .border_y_1()
            .border_color(ui::grid())
            .cursor_pointer()
            .plain_font()
            .text_color(p.text)
            .hover(|s| if open { s } else { s.bg(p.surface) })
            .when(open, |d| d.bg(p.accent_light))
            .child(div().flex_1().child(ui::text("Findings")))
            .child(count);
        div().size_full().flex().flex_col().bg(p.bg).child(head).child(findings).child(div().flex_1().min_h_0().child(rows))
    }

    /// What is over the conversation.
    fn bar(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = palette();
        let (crowded, _) = self.crowded(window);
        let hidden = self.list_hidden || crowded;
        // The open chat shows its own question, but the page of a subagent only that one's.
        let shown = match &self.shown.errand {
            Some(errand) => self.shown.card.is_some().then_some(&errand.of),
            None => self.open.as_ref(),
        };
        let waits = self.list.iter().any(|c| c.state == State::Waiting && shown != Some(&c.id));
        let (color, tip) = match hidden {
            false => (p.icon, "Hide the chats"),
            true if waits => (p.accent, "Show the chats, one waits for you"),
            true if !self.unseen.is_empty() => (p.accent, "Show the chats, one has a new answer"),
            true => (p.icon, "Show the chats"),
        };
        let toggle = ui::act(cx, move |v: &mut Self, window, cx| {
            v.list_hidden = !hidden;
            // It comes back in place of what took its room.
            if crowded {
                v.toggle_browser(window, cx);
            }
        });
        let toggle = glyphs::button("agent-list", glyphs::hamburger(16., color), tip, toggle);
        let toggle = toggle.role(Role::Button).aria_label(tip);
        let title = if self.findings.is_some() { "Findings".into() } else { self.shown.title.clone() };
        let back = self.shown.errand.as_ref().map(|errand| {
            let tip = "Back to the chat";
            let button = glyphs::button("agent-back", glyphs::arrow(16., p.icon, 3), tip, ui::act(cx, Self::back)).role(Role::Button).aria_label(tip);
            (button, folds::pill(written_out(&errand.agent), p.muted))
        });
        let (back, agent) = back.unzip();
        let views = self
            .open
            .is_some()
            .then(|| ui::segmented("agent-view", &["Chat", "Trace"], usize::from(self.traced), ui::val(cx, |v: &mut Self, i, window, cx| v.show_trace(i == 1, window, cx))));
        let foldable = self.open.is_some() && !self.traced && self.shown.rows.iter().any(|row| row.lines.len() > 1 || !row.open.is_empty());
        let fold = foldable.then(|| {
            let all = !self.shown.rows.iter().any(|row| (row.listed && row.lines.len() > 1) || !row.open.is_empty());
            let tip = if all { "Show every step" } else { "Fold the steps away" };
            glyphs::button("agent-fold", glyphs::fold(p.icon, !all, 1.5), tip, ui::act(cx, move |v: &mut Self, _, cx| v.unfold(all, cx))).role(Role::Button).aria_label(tip)
        });
        // Where there is little room it goes to the title: the menu in the list copies the chat too.
        let copy = self.open.clone().filter(|_| !crowded).map(|id| {
            let chats = self.agent.chats.clone();
            conversation::copy_button("agent-copy-chat", "Copy the chat as Markdown", move || markdown(&chats, &id), window, cx)
        });
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.))
            .h(px(ui::tall(32.)))
            .px(px(6.))
            .border_b_1()
            .border_color(ui::grid())
            .child(toggle)
            .children(back)
            .child(div().min_w_0().truncate().bold_font().text_color(p.text).child(ui::text(title)))
            .children(agent.map(|agent| agent.plain_font()))
            .child(div().flex_1())
            .children(self.findings_buttons(cx))
            .children(fold)
            .children(copy)
            .children(views)
            .when(self.findings.is_none(), |d| d.child(self.browser_button(cx)))
            .when(hidden, |d| d.child(glyphs::button("agent-new", glyphs::plus(16., p.icon), "New chat", ui::act(cx, Self::start))))
    }

    /// From the work of a subagent to the chat it is for.
    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(errand) = self.shown.errand.take() {
            self.show(Some(errand.of), window, cx);
        }
    }

    /// The open chat and what is under it.
    fn main(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = palette();
        let found = self.findings_page(window, cx);
        let on_findings = found.is_some();
        let page = found.or_else(|| self.trace_page(cx)).unwrap_or_else(|| {
            if self.open.is_some() {
                match self.shown.held {
                    Some((at, until)) if Instant::now() < until => {
                        self.shown.scroller.update(cx, |s, cx| s.scroll_to_offset(at, cx));
                    }
                    _ => self.shown.held = None,
                }
                let rows = StyleRefinement::default().pb(px(10.));
                MessageScroller::new("agent-lines", self.shown.scroller.clone(), cx.processor(Self::line)).with_row_style(rows).with_bottom_fade(p.content).into_any_element()
            } else {
                empty_state::general(Some(glyphs::sparkle(36., p.accent)), 16., "AI Agent", ABOUT, 440., p.content, self.suggestions(cx)).into_any_element()
            }
        });
        let main = div().size_full().min_w_0().flex().flex_col().child(self.bar(window, cx)).child(div().flex_1().min_h_0().bg(p.content).child(page));
        if on_findings {
            return main;
        }
        let main = main.children(self.card(cx));
        if self.shown.errand.is_some() { main.child(self.errand(cx)) } else { main.child(self.composer(window, cx)) }
    }
}

impl Render for Chat {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !std::mem::replace(&mut self.looked, true) {
            self.look(window, cx);
        }
        self.hear_browser(window, cx);
        if let Some(open) = self.open.as_ref().filter(|_| window.is_window_active()) {
            self.unseen.remove(open);
        }
        let wait = Duration::from_secs(if self.list.iter().any(|c| c.state != State::Idle) { 1 } else { 30 });
        self.ticking = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            this.update(cx, |_, cx| cx.notify()).ok();
        });
        let main = self.main(window, cx);
        let (no_list, no_talk) = self.crowded(window);
        let main = match self.browser_panel(window, cx) {
            Some(panel) if no_talk => panel,
            Some(panel) => {
                let pages = resizable_panel().size(px(ui::em(560.))).size_range(px(320.)..Pixels::MAX).child(panel);
                let talk = resizable_panel().size_range(px(280.)..Pixels::MAX).child(main);
                h_resizable("agent-browser-split").with_state(&self.pages.divider).child(talk).child(pages).into_any_element()
            }
            None => main.into_any_element(),
        };
        let page = if self.list_hidden || no_list {
            main
        } else {
            let side = resizable_panel().size(px(ui::em(220.))).child(self.side(window, cx));
            h_resizable("agent-split").with_state(&self.divider).child(side).child(resizable_panel().child(main)).into_any_element()
        };
        div().size_full().bg(palette().bg).child(page)
    }
}

/// How many milliseconds have gone by since `at`, which counts them from 1970.
fn since(at: i64) -> i64 {
    std::time::UNIX_EPOCH.elapsed().unwrap_or_default().as_millis() as i64 - at
}

/// For how long something has gone on that began at `at`.
fn elapsed(at: i64) -> String {
    match since(at).max(0) / 1000 {
        s @ ..60 => format!("{s} s"),
        s @ 60..3600 => format!("{} min", s / 60),
        s => format!("{} h {} min", s / 3600, s / 60 % 60),
    }
}

/// How long ago `at` was.
fn ago(at: i64) -> String {
    match since(at) / 60_000 {
        ..1 => "Just now".into(),
        n @ 1..60 => format!("{n} min ago"),
        n @ 60..1440 => format!("{} h ago", n / 60),
        n => format!("{} d ago", n / 1440),
    }
}

/// How the last answer of a chat ended that has none.
fn outcome(error: &str) -> (&'static str, Hsla) {
    let p = palette();
    match error {
        STOPPED => ("Stopped", p.muted),
        e if e.starts_with(PAUSED) => ("Paused", p.text),
        e if e.starts_with(CLOSED) => ("Not finished", p.muted),
        _ => ("Failed", p.error_red),
    }
}

/// How a chat is, for its row in the list, and what it does right now. `asks` says that it waits for the user in the browser.
fn status(c: &Summary, unseen: bool, asks: bool) -> (Vec<Div>, Option<Div>) {
    let p = palette();
    let word = |text: String| div().flex_none().child(ui::text(text));
    let state = match (c.state, &c.error) {
        (State::Working, _) if asks => return (vec![word("Needs you in the browser".into()).bold_font().text_color(p.accent)], None),
        (State::Working, _) => vec![word("Running".into()).text_color(p.ok), word(elapsed(c.updated))],
        (State::Waiting, _) => vec![word("Waiting for you".into()).bold_font().text_color(p.text)],
        (State::Idle, Some(e)) => {
            let (text, color) = outcome(e);
            vec![word(text.into()).text_color(color), word(ago(c.updated))]
        }
        (State::Idle, None) if unseen => vec![word("New answer".into()).text_color(p.accent), word(ago(c.updated))],
        (State::Idle, None) => vec![word(ago(c.updated))],
    };
    (state, c.doing.as_ref().map(|doing| div().min_w_0().truncate().child(ui::text(written_out(doing)))))
}

/// What the row of a chat has no room for.
fn details(c: &Summary, used: Option<&browser::Browsing>) -> String {
    let effort = c.effort.map_or(String::new(), |effort| format!(", effort {}", effort.as_str()));
    let mut lines = vec![written_out(&c.title)];
    lines.extend(c.error.as_ref().map(|e| conversation::first_line(e, 120)));
    lines.extend((!c.model.is_empty()).then(|| format!("{}{effort}", model::name(&c.model))));
    lines.extend(used.map(|used| format!("Browser: {}", used.told())));
    lines.extend(c.bypass.then(|| "Bypass Permission is on".to_string()));
    lines.join("\n")
}

/// The chat `id` as Markdown.
fn markdown(chats: &Chats, id: &str) -> String {
    let read = chats.with(id, |c| (c.title.clone(), c.history.clone()));
    read.map(|(title, history)| conversation::as_markdown(&title, history.lines())).unwrap_or_default()
}

/// What can be done with a chat in the list; `browses` says whether it has pages open.
fn chat_menu(view: WeakEntity<Chat>, agent: &Arc<Agent>, c: &Summary, browses: bool) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + Clone + 'static {
    let (agent, id, title, busy) = (agent.clone(), c.id.clone(), c.title.clone(), c.state != State::Idle);
    let findings = match c.findings {
        0 => "",
        1 => " Its finding is deleted with it.",
        _ => " Its findings are deleted with it.",
    };
    move |menu, _, _| {
        let (stopped, renamed, deleted) = ((agent.clone(), id.clone()), (agent.clone(), id.clone(), title.clone()), (agent.clone(), id.clone(), title.clone()));
        let menu = if busy { menu.item(PopupMenuItem::new("Stop").on_click(move |_, _, _| stopped.0.chats.stop(&stopped.1))) } else { menu };
        let (copied, (view, browsed)) = ((agent.clone(), id.clone()), (view.clone(), id.clone()));
        let menu =
            menu.item(PopupMenuItem::new("Copy as Markdown").on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(markdown(&copied.0.chats, &copied.1)))));
        let close = PopupMenuItem::new("Close its browser pages").on_click(move |_, _, cx| {
            view.read_with(cx, |v, _| v.close_pages(&browsed)).ok();
        });
        let menu = if browses { menu.item(close) } else { menu };
        menu.item(PopupMenuItem::new("Rename").on_click(move |_, window, cx| {
            let (agent, id, title) = renamed.clone();
            ui::input_dialog_with(window, cx, "Rename chat", "Title:", &title, move |title, _, _| {
                if !title.trim().is_empty() {
                    agent.chats.rename(&id, &title);
                    agent.ctx.touch();
                }
            });
        }))
        .item(PopupMenuItem::new("Delete").on_click(move |_, window, cx| {
            let (agent, id, title) = deleted.clone();
            let question = format!("Delete \"{title}\"? It cannot be brought back.{findings}");
            OptionDialog::new("Delete chat").kind(DialogKind::Question).buttons(&["Cancel", "Delete"]).primary(1).show(
                window,
                cx,
                move |_, _| ui::text(question.clone()).into_any_element(),
                move |answer, _, _| {
                    if answer == Some(1) {
                        agent.chats.delete(&id);
                        agent.ctx.touch();
                    }
                },
            );
        }))
    }
}
