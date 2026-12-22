//! The open chat: what was said, what is being said, and the question a tool waits on.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::base::{SelectableText, TestTextExt as _, spring};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::message_scroller::MessageScrollerState;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::text::{TextView, TextViewState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rustsuite_core::agent::chats::{self, Errand, Helper, Line, Reply, State};
use rustsuite_core::agent::mcp_client::written_out;
use rustsuite_core::agent::turn::{History, STOPPED};
use rustsuite_core::agent::{clip, markdown_text, model, subagents};
use rustsuite_ui::glyphs::{self, IconButton};
use rustsuite_ui::theme::{RADIUS, palette};
use rustsuite_ui::ui::{self, OptionDialog, UiFont as _};
use serde_json::Value;

use super::trace::Traced;
use super::{Chat, elapsed, findings, folds};

/// A longer line is hard to read.
const WIDTH: f32 = 900.;
/// The height of a box that scrolls.
pub(super) const BOX: f32 = 260.;
pub(super) const MAX_TELLING: usize = 200;
/// Of what a call acts on: a request may carry a whole file.
const MAX_MEANT: usize = 40_000;
/// A click so soon after the card came was aimed at what was there before it.
const UNSEEN: Duration = Duration::from_millis(500);
/// For how long a copy button shows that it did.
const COPIED: Duration = Duration::from_millis(1500);

/// The open chat as it was last read.
pub struct Shown {
    /// One item per row, and one for what is at the end: the answer being written, and what became of the last one.
    pub scroller: Entity<MessageScrollerState>,
    /// Where it stays while something in it opens, and until when.
    pub(super) held: Option<(ListOffset, Instant)>,
    pub title: String,
    /// Set while it is the work of a subagent.
    pub errand: Option<Errand>,
    history: History,
    pub(super) rows: Vec<Row>,
    /// The subagents it has started.
    pub(super) helpers: Vec<Helper>,
    partial: String,
    writing: Option<Entity<TextViewState>>,
    pub state: State,
    thinking: bool,
    /// When the question was put, or the answer over, in milliseconds since 1970.
    since: i64,
    error: Option<String>,
    pub card: Option<chats::Question>,
    /// Whose question that is: the id of the chat, and the title if it is a subagent's.
    asker: (String, Option<String>),
    /// When that question was put, and when it came on show: it may have waited behind another.
    pub(super) came: (Instant, Instant),
    pub usage: Option<String>,
    /// What it did, while that is on show.
    pub trace: Option<Traced>,
}

pub struct Row {
    /// One line, or the [steps](folds::rows) between two things that were said.
    pub lines: Vec<Line>,
    /// What is Markdown in it, made when it is first drawn.
    pub text: Option<Entity<TextViewState>>,
    /// Whether the steps are listed, when there are several.
    pub listed: bool,
    /// Which of its parts are open.
    pub open: BTreeSet<usize>,
}

impl Row {
    /// Whether it is a question of the user's.
    pub(super) fn asks(&self) -> bool {
        matches!(self.lines[0], Line::User { .. })
    }

    /// What is drawn as Markdown, once it shows.
    fn markdown(&self) -> Option<String> {
        match &self.lines[0] {
            Line::Agent(text) => Some(text.clone()),
            _ if !self.open.contains(&0) => None,
            Line::Call { tool, answer: Some(answer), .. } if tool == subagents::TOOL => Some(answer.text.clone()),
            line => folds::finding(line).map(|f| findings::text(&f)),
        }
    }
}

impl Shown {
    pub fn new(cx: &mut App) -> Self {
        let now = Instant::now();
        Shown {
            came: (now, now),
            scroller: cx.new(|cx| MessageScrollerState::new(1, cx)),
            held: None,
            title: "New chat".into(),
            errand: None,
            history: History::default(),
            rows: Vec::new(),
            helpers: Vec::new(),
            partial: String::new(),
            writing: None,
            state: State::Idle,
            thinking: false,
            since: 0,
            error: None,
            card: None,
            asker: Default::default(),
            usage: None,
            trace: None,
        }
    }

    /// Whether `now` is the history the rows were made of. The last message is held here, so no other can be in its place.
    fn is_of(&self, now: &History) -> bool {
        let notes = |h: &History| h.summary.as_ref().map(|(from, _)| *from);
        let last = match (self.history.messages.last(), now.messages.last()) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (a, b) => a.is_none() && b.is_none(),
        };
        last && self.history.messages.len() == now.messages.len() && notes(&self.history) == notes(now)
    }

    /// Make the rows anew from the first that is not as it was. `listed` is what a new row with several steps starts as.
    fn set(&mut self, history: History, listed: bool, cx: &mut App) {
        let rows = folds::rows(history.lines());
        self.history = history;
        let same = self.rows.iter().zip(&rows).take_while(|(row, lines)| row.lines == **lines).count();
        let old = self.rows.split_off(same);
        for (i, lines) in rows.into_iter().skip(same).enumerate() {
            let before = old.get(i).filter(|row| std::mem::discriminant(&row.lines[0]) == std::mem::discriminant(&lines[0]));
            let (listed, open) = before.map_or_else(|| (listed, BTreeSet::new()), |row| (row.listed, row.open.clone()));
            let text = match &lines[0] {
                // The answer just written is this line now, and goes on from the view it has.
                Line::Agent(text) if text.starts_with(&self.partial) => self.writing.take().inspect(|view| view.update(cx, |view, cx| view.set_text(text, cx))),
                _ => None,
            };
            self.rows.push(Row { lines, text, listed, open });
        }
        let new = self.rows.len() - same;
        self.scroller.update(cx, |s, cx| s.splice(same..same + old.len(), new, cx));
    }

    /// Whether the last row shows what is being done.
    fn busy(&self) -> bool {
        self.rows.last().is_some_and(|row| row.lines.iter().any(|line| matches!(line, Line::Call { answer: None, .. })))
    }
}

impl Chat {
    /// Read the open chat again: its lines only if there are others, else what is at its end.
    pub(super) fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = &self.open else { return cx.notify() };
        let (shown, chats) = (&mut self.shown, &self.agent.chats);
        let read = chats.with(id, |c| {
            shown.title.clone_from(&c.title);
            shown.errand.clone_from(&c.errand);
            shown.state = c.state();
            shown.thinking = c.thinking;
            shown.since = c.updated;
            shown.error.clone_from(&c.error);
            shown.usage = usage(c);
            ((!shown.is_of(&c.history)).then(|| c.history.clone()), c.partial.clone())
        });
        let Some((history, partial)) = read else {
            return self.show(None, window, cx);
        };
        shown.helpers = chats.helpers(id);
        shown.trace = self.traced.then(|| Traced::new(chats.trace(id)));
        shown.card = chats.question(id).map(|(asker, title, mut question)| {
            shown.asker = (asker, title);
            if shown.came.0 != question.asked {
                shown.came = (question.asked, Instant::now());
            }
            question.meant = question.meant.map(|meant| clip(meant, MAX_MEANT));
            question
        });
        if shown.card.is_some() {
            shown.state = State::Waiting;
        }
        if let Some(history) = history {
            shown.set(history, self.unfolded, cx);
        }
        if partial.is_empty() {
            shown.writing = None;
        } else {
            shown.writing.get_or_insert_with(|| cx.new(|cx| TextViewState::markdown("", cx))).update(cx, |view, cx| view.set_text(&partial, cx));
        }
        shown.partial = partial;
        // The last answer has buttons under it once it is over.
        shown.scroller.update(cx, |s, cx| s.remeasure_items(s.item_count().saturating_sub(2)..s.item_count(), cx));
        cx.notify();
    }

    /// Which question of the user's row `i` is, or belongs to, from 0.
    pub(super) fn asked(&self, i: usize) -> Option<usize> {
        self.shown.rows.iter().take(i + 1).filter(|row| row.asks()).count().checked_sub(1)
    }

    /// List the steps of every row, or fold them all away.
    pub(super) fn unfold(&mut self, all: bool, cx: &mut Context<Self>) {
        self.unfolded = all;
        for row in &mut self.shown.rows {
            row.listed = all;
            // Closing one leaves nothing open in it, nor in the cards.
            if !all {
                row.open.clear();
            }
        }
        self.shown.scroller.update(cx, |s, cx| s.remeasure_items(0..s.item_count(), cx));
        cx.notify();
    }

    /// One row of the conversation; the one after the last line is its end.
    pub(super) fn line(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = palette();
        let part = div().w_full().max_w(px(WIDTH)).mx_auto().flex().flex_col().gap(px(6.)).plain_font().text_color(p.text);
        let Some(row) = self.shown.rows.get_mut(i) else {
            return self.end(part, cx);
        };
        if row.text.is_none()
            && let Some(text) = row.markdown()
        {
            row.text = Some(cx.new(|cx| TextViewState::markdown(&text, cx)));
        }
        let row = &self.shown.rows[i];
        // A subagent is asked by its chat, and none can be asked while it is at work.
        let nth = if self.shown.state == State::Idle && self.shown.errand.is_none() { self.asked(i) } else { None };
        match &row.lines[0] {
            Line::Agent(text) => {
                let said = row.text.as_ref().map(markdown);
                let next = self.shown.rows.get(i + 1);
                // What it says between its steps is not its answer yet.
                if !next.map_or(self.shown.state == State::Idle, Row::asks) {
                    return part.children(said);
                }
                let text = text.clone();
                let copy = copy_button(("agent-copy-answer", i), "Copy the answer", move || markdown_text::tame(&text), window, cx);
                let again = nth.map(|nth| {
                    act_button(("agent-rerun-answer", i), glyphs::restore, "Rerun, for another answer", ui::act(cx, move |v: &mut Self, window, cx| v.rerun(nth, window, cx)))
                });
                let (acts, over) = acts(i, next.is_none(), std::iter::once(copy).chain(again), window, cx);
                part.child(div().id(("agent-said", i)).on_hover(over).w_full().flex().flex_col().gap(px(2.)).children(said).child(acts.ml(px(-5.))))
            }
            Line::User { attached, text } => {
                let chips = attached.iter().enumerate().map(|(n, a)| {
                    let id = (ElementId::from(("agent-attached", i)), n.to_string());
                    let fold = Self::fold(id, (i, Some(n)), row.open.contains(&n), written_out(&a.label), chip(&a.label), window, cx);
                    div().flex().min_w_0().px(px(6.)).rounded(px(RADIUS)).border_1().border_color(p.border).bg(p.bg).child(fold)
                });
                let chips: Vec<_> = chips.collect();
                let chips = (!chips.is_empty()).then(|| div().flex().flex_wrap().gap(px(6.)).children(chips));
                let shown: Vec<_> = attached
                    .iter()
                    .enumerate()
                    .filter_map(|(n, a)| {
                        let id = ElementId::from((ElementId::from(("agent-attachment", i)), n.to_string()));
                        folds::reveal((id.clone(), "shown").into(), row.open.contains(&n), window, cx, |window, cx| div().child(boxed(id, &a.text, window, cx)))
                    })
                    .collect();
                let edited = self.editing.is_some() && self.editing.as_ref().map(|e| e.nth) == nth;
                let said = div().max_w(relative(0.85)).min_w_0().flex().flex_col().gap(px(6.)).px(px(12.)).py(px(8.)).rounded(px(10.));
                let said = said.bg(if edited { p.accent_light } else { p.surface }).when(!shown.is_empty(), |d| d.w_full());
                let said = said.children(chips).children(shown).child(plain(("agent-asked", i), written_out(text)));
                let text = text.clone();
                let copy = copy_button(("agent-copy-question", i), "Copy the question", move || text.clone(), window, cx);
                let more = nth.map(|nth| {
                    let edit = act_button(("agent-edit", i), glyphs::pencil, "Edit the question", ui::act(cx, move |v: &mut Self, window, cx| v.edit(i, window, cx)));
                    [edit, act_button(("agent-rerun", i), glyphs::restore, "Rerun the question", ui::act(cx, move |v: &mut Self, window, cx| v.rerun(nth, window, cx)))]
                });
                let (acts, over) = acts(i, edited, std::iter::once(copy).chain(more.into_iter().flatten()), window, cx);
                part.child(div().id(("agent-said", i)).on_hover(over).w_full().flex().items_end().justify_end().gap(px(4.)).child(acts.mb(px(6.))).child(said))
            }
            Line::Call { tool, .. } if tool == subagents::TOOL => part.child(self.subagent(i, row, window, cx)),
            line => match folds::finding(line) {
                Some(finding) => part.child(self.reported(i, row, &finding, window, cx)),
                None => part.child(self.steps(i, row, window, cx)),
            },
        }
    }

    fn end(&self, part: Div, cx: &mut Context<Self>) -> Div {
        let p = palette();
        let Shown { state, thinking, partial, writing, error, errand, .. } = &self.shown;
        let doing = match state {
            State::Idle => None,
            State::Waiting => Some(div().bold_font().child(ui::text("Waiting for you"))),
            State::Working if *thinking || (partial.is_empty() && !self.shown.busy()) => {
                let text = if *thinking { "Thinking..." } else { "Working..." };
                let time = div().flex_none().text_color(p.muted).child(ui::text(elapsed(self.shown.since)));
                Some(div().flex().items_center().gap(px(8.)).child(folds::busy()).child(time).child(folds::doing("agent-doing", text)))
            }
            State::Working => None,
        };
        let failed = error.as_ref().map(|e| {
            let color = if e == STOPPED { p.muted } else { p.error_red };
            // A subagent works for its chat: only that can ask it again.
            let again = errand.is_none().then(|| {
                ui::button("agent-retry", "Try again").on_click(cx.listener(|v, _, _, cx| {
                    if let Some(id) = &v.open {
                        v.agent.chats.retry(id, &v.model);
                    }
                    cx.notify();
                }))
            });
            div().flex().flex_col().items_start().gap(px(6.)).text_color(color).child(plain("agent-error", written_out(e))).children(again)
        });
        part.children(writing.as_ref().map(|view| markdown(view).stream_fade(true))).children(doing).children(failed)
    }

    pub(super) fn answer(&mut self, reply: Reply, e: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let unseen = !e.is_keyboard() && self.shown.card.is_some() && self.shown.came.1.elapsed() < UNSEEN;
        // Nor is it for the rest of a double click on the last question to answer this one.
        if unseen {
            return;
        }
        if let Some(card) = self.shown.card.take() {
            self.agent.chats.answer(&self.shown.asker.0, card.asked, reply);
        }
        if e.is_keyboard() {
            if self.shown.errand.is_some() {
                self.back.focus(window, cx);
            } else {
                self.input.update(cx, |i, cx| i.focus(window, cx));
            }
        }
        cx.notify();
    }

    /// What a tool is about to do, for the user to allow. It stands between the conversation and the input, so it shows
    /// wherever the conversation is scrolled to, and Shift+Tab leads to it from the input.
    pub(super) fn card(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let card = self.shown.card.as_ref()?;
        let p = palette();
        let reply = |id: &'static str, text: &str, reply: Reply, cx: &mut Context<Self>| {
            let button = if reply == Reply::Once { ui::primary_button(id, text, None) } else { ui::button(id, text) };
            button.on_click(cx.listener(move |v, e: &ClickEvent, window, cx| v.answer(reply, e, window, cx)))
        };
        let helper = self.shown.asker.1.as_ref();
        // Its subagents do with it what it may do, and one of them may be all that is on show.
        let always = if helper.is_some() { "Allow for the whole chat" } else { "Allow in this chat" };
        let buttons = div()
            .flex()
            .flex_wrap()
            .gap(px(6.))
            .child(reply("agent-allow", "Allow once", Reply::Once, cx))
            .when(card.lasting, |d| d.child(reply("agent-allow-chat", always, Reply::Always, cx)))
            .child(reply("agent-deny", "Don't allow", Reply::No, cx));
        // The arguments come first: a server writes what its tool does, and could push them out of sight with it. What they
        // act on has a box of its own, as the model writes them, at any length.
        let under = |label: &'static str, text: Div| {
            let name = div().text_color(p.muted).child(ui::text(label));
            div().id(label).role(Role::Group).aria_label(label).flex().flex_col().gap(px(4.)).child(name).child(text)
        };
        let meant = card.meant.as_ref().map(|text| under("What it acts on", div().mono_font(cx).child(plain("agent-meant", written_out(text)))));
        let does = under("What the tool says it does", div().child(plain("agent-does", written_out(&card.description))));
        let body = div().flex().flex_col().gap(px(8.)).child(arguments(&card.input, cx)).child(does);
        let most = if meant.is_some() { 150. } else { BOX };
        // The next question starts at its top, wherever this one was scrolled to.
        let of = |id: &'static str| (ElementId::from(id), format!("{:?}", card.asked));
        // The model words the task: in the question it could pass for another.
        let task = helper.map(|task| format!("For its task: {}", written_out(task)));
        let title = format!("Allow {} to use {}?", if helper.is_some() { "a subagent" } else { "the agent" }, written_out(&card.tool));
        Some(
            div()
                .id("agent-card")
                .role(Role::AlertDialog)
                .aria_label(task.iter().fold(title.clone(), |all, task| format!("{all} {task}")))
                .flex_none()
                .flex()
                .flex_col()
                .gap(px(8.))
                .mx(px(10.))
                .mt(px(8.))
                .p(px(10.))
                .rounded(px(8.))
                .border_1()
                .border_color(p.accent)
                .plain_font()
                .text_color(p.text)
                .child(div().bold_font().child(ui::text(title)))
                .children(task.map(|task| div().truncate().text_color(p.muted).child(ui::text(task))))
                .child(scrolling(of("agent-question"), most, body))
                .children(meant.map(|meant| scrolling(of("agent-acts-on"), most, meant)))
                .when(card.lasting && card.tool == "use_page", |d| {
                    d.child(div().text_color(p.muted).child(ui::text(format!("{always} covers every later click and entry on pages in scope."))))
                })
                .child(buttons),
        )
    }
}

/// The text may repeat what a hostile page said: it fetches no picture, and a link is followed only once the user has seen where to.
pub(super) fn markdown(view: &Entity<TextViewState>) -> TextView {
    TextView::new(view)
        .selectable(true)
        .image_source(|_| Arc::new(Image::empty()).into())
        .code_block_actions(|code, window, cx| {
            let code = code.code();
            // What the button keeps is not kept apart by block.
            copy_button((ElementId::from("agent-copy"), code.clone()), "Copy", move || code.to_string(), window, cx)
        })
        .on_link_click(|url, _, window, cx| {
            if !["https://", "http://"].iter().any(|scheme| url.starts_with(scheme)) {
                return;
            }
            let (shown, url) = (SharedString::from(written_out(url)), url.clone());
            OptionDialog::new("Open this address in the browser?").buttons(&["Cancel", "Open"]).show(
                window,
                cx,
                move |_, _| ui::text(shown.clone()).into_any_element(),
                move |answer, _, cx| {
                    if answer == Some(1) {
                        cx.open_url(&url);
                    }
                },
            );
        })
}

/// The name of something attached.
pub(super) fn chip(label: &str) -> Div {
    div().max_w(px(ui::em(320.))).truncate().child(ui::text(written_out(label)))
}

/// Text to select and copy. A screen reader gets it from what is around it: the kit's selectable text tells it nothing.
fn plain(id: impl Into<ElementId>, text: String) -> impl IntoElement {
    let text = SharedString::from(text);
    div().id(id).role(Role::Paragraph).aria_label(text.clone()).child(SelectableText::new("text", text.clone()).test_text(text))
}

/// The text of a site or another program, whole, in a box that scrolls. It is copied as it is shown.
pub(super) fn boxed(id: impl Into<ElementId>, text: &str, window: &mut Window, cx: &mut App) -> AnyElement {
    let id = id.into();
    if text.is_empty() {
        return scrolling(id, BOX, ui::text("Nothing"));
    }
    let text = written_out(text);
    let copied = text.clone();
    let copy = copy_button((id.clone(), "copy"), "Copy", move || copied.clone(), window, cx);
    // Beside the scrollbar.
    let copy = div().absolute().top(px(3.)).right(px(14.)).rounded(px(RADIUS)).bg(palette().content).child(copy);
    div().relative().child(scrolling(id, BOX, div().mono_font(cx).child(plain("text", text)))).child(copy).into_any_element()
}

/// A button that copies what `text` gives once it is clicked, and shows for a while that it did.
pub(super) fn copy_button(id: impl Into<ElementId>, tip: &'static str, text: impl Fn() -> String + 'static, window: &mut Window, cx: &mut App) -> IconButton {
    let id = id.into();
    let copied = window.use_keyed_state((id.clone(), "copied"), cx, |_, _| None::<Task<()>>);
    let (tip, glyph) = if copied.read(cx).is_some() { ("Copied", glyphs::tick(14., palette().ok)) } else { (tip, glyphs::copy(14., palette().icon)) };
    let copy = move |_: &mut Window, cx: &mut App| {
        cx.write_to_clipboard(ClipboardItem::new_string(text()));
        copied.update(cx, |shown, cx| {
            *shown = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(COPIED).await;
                this.update(cx, |shown, cx| {
                    *shown = None;
                    cx.notify();
                })
                .ok();
            }));
            cx.notify();
        });
    };
    glyphs::button(id, glyph, tip, copy).role(Role::Button).aria_label(tip)
}

fn act_button(id: impl Into<ElementId>, glyph: fn(f32, Hsla) -> glyphs::Glyph, tip: &'static str, act: impl Fn(&mut Window, &mut App) + 'static) -> IconButton {
    glyphs::button(id, glyph(14., palette().icon), tip, act).role(Role::Button).aria_label(tip)
}

/// The `buttons` for what is said in row `i`, and what tells them that the mouse is over it: unless they are `always` in
/// sight, they come into it then, or once the keyboard is in them.
fn acts(
    i: usize,
    always: bool,
    buttons: impl IntoIterator<Item = IconButton>,
    window: &mut Window,
    cx: &mut App,
) -> (Stateful<Div>, impl Fn(&bool, &mut Window, &mut App) + 'static) {
    let id = |name: &'static str| ElementId::from((ElementId::from(("agent-acts", i)), name));
    let over = window.use_keyed_state(id("over"), cx, |_, _| false);
    let focus = window.use_keyed_state(id("focus"), cx, |_, cx| cx.focus_handle()).read(cx).clone();
    let on = always || *over.read(cx) || focus.contains_focused(window, cx);
    let seen = spring(id("seen"), if on { 1.0f32 } else { 0. }, cx.theme().motion_tokens().spring_control, window, cx).clamp(0., 1.);
    let row = div().id(("agent-acts", i)).track_focus(&focus).on_any_mouse_down(|_, window, _| window.prevent_default());
    let hovered = move |now: &bool, _: &mut Window, cx: &mut App| {
        over.update(cx, |over, cx| {
            *over = *now;
            cx.notify();
        });
    };
    (row.flex_none().flex().opacity(seen).children(buttons), hovered)
}

/// The chat to be read elsewhere: what was said, and which tools were used in between.
pub(super) fn as_markdown(title: &str, lines: Vec<Line>) -> String {
    let (mut text, mut speaker) = (format!("# {title}\n"), "");
    for row in folds::rows(lines) {
        let said = match &row[0] {
            Line::User { attached, text } => attached.iter().map(|a| format!("Attached: {}\n\n", a.label)).chain([text.clone()]).collect(),
            Line::Agent(text) => text.clone(),
            line => match folds::finding(line) {
                Some(f) => format!("### {}\n\n{}", findings::label(&f), findings::text(&f)),
                None => match folds::tally(row.iter().filter_map(|line| if let Line::Call { tool, .. } = line { Some(tool.as_str()) } else { None })) {
                    tools if tools.is_empty() => continue,
                    tools => format!("Tools used: {tools}"),
                },
            },
        };
        let who = if matches!(row[0], Line::User { .. }) { "You" } else { "Agent" };
        if std::mem::replace(&mut speaker, who) != who || who == "You" {
            text.push_str(&format!("\n## {who}\n"));
        }
        text.push_str(&format!("\n{}\n", said.trim()));
    }
    // What a site wrote may be in it, and any viewer may open it.
    markdown_text::tame(&text)
}

pub(super) fn scrolling(id: impl Into<ElementId>, most: f32, child: impl IntoElement) -> AnyElement {
    let p = palette();
    div().max_h(px(ui::tall(most))).p(px(8.)).rounded(px(RADIUS)).bg(p.content).border_1().border_color(ui::grid()).overflow_y_scrollbar().id(id).child(child).into_any_element()
}

/// The arguments of a call by name, text as text: a request is read as it goes out.
pub(super) fn arguments(input: &Value, cx: &App) -> Div {
    let named = input.as_object().into_iter().flatten().enumerate().map(|(i, (name, value))| {
        let value = value.as_str().map_or_else(|| format!("{value:#}"), str::to_string);
        let name = SharedString::from(written_out(name));
        let row = div().id(("agent-argument", i)).role(Role::Group).aria_label(name.clone()).flex().gap(px(8.));
        let name = div().flex_none().w(px(ui::em(90.))).text_color(palette().muted).child(ui::text(name));
        row.child(name).child(div().flex_1().min_w_0().mono_font(cx).child(plain("value", written_out(&value))))
    });
    div().flex().flex_col().gap(px(4.)).children(named)
}

/// What says most about a call: where a request goes and its first line, else the arguments in a row.
pub(super) fn telling(input: &Value) -> String {
    let text = |v: &Value| v.as_str().map_or_else(|| v.to_string(), str::to_string);
    let said = match (input["url"].as_str(), input["request"].as_str().and_then(|r| r.lines().next())) {
        (Some(url), Some(line)) => format!("{url} {line}"),
        _ => input.as_object().into_iter().flatten().map(|(_, v)| text(v)).collect::<Vec<_>>().join(", "),
    };
    first_line(&said, MAX_TELLING)
}

pub(super) fn first_line(text: &str, max: usize) -> String {
    let line = text.lines().next().unwrap_or_default();
    let cut: String = line.chars().take(max).collect();
    written_out(&if cut.len() < line.len() { cut + "..." } else { cut })
}

/// The tokens the last request took of what the model has room for, and what the chat has cost.
fn usage(c: &chats::Chat) -> Option<String> {
    if c.history.used == 0 {
        return None;
    }
    let mut text = short(c.history.used);
    if let Some(window) = model::spec(&c.model).and_then(|m| m.context_window) {
        text.push_str(&format!(" of {}", short(window.into())));
    }
    text.push_str(" tokens");
    if c.cost > 0. {
        text.push_str(&format!(", {}", dollars(c.cost)));
    }
    Some(text)
}

pub(super) fn dollars(cost: f64) -> String {
    if cost < 0.01 { "under $0.01".into() } else { format!("${cost:.2}") }
}

pub(super) fn short(n: u64) -> String {
    match n {
        0..1_000 => n.to_string(),
        1_000..1_000_000 => format!("{}k", n / 1_000),
        _ => format!("{}M", (n / 100_000) as f64 / 10.),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{short, telling, written_out};

    #[test]
    fn nothing_in_a_call_is_hidden() {
        assert_eq!(written_out("GET / HTTP/1.1\r\nX: a\rb\u{0}\r\n\r\n"), "GET / HTTP/1.1\nX: a\\rb\\u{0}\n\n");
        assert_eq!(written_out("evil\u{202e}moc.knab \u{200b}\u{e0041}é"), "evil\\u{202e}moc.knab \\u{200b}\\u{e0041}é");
        assert_eq!(written_out("\u{26a0}\u{fe0f} 1\u{fe0f}\u{20e3} 1\u{fe0f} \u{26a0}\u{fe0f}\u{fe0f}"), "\u{26a0}\u{fe0f} 1\u{fe0f}\u{20e3} 1\\u{fe0f} \u{26a0}\u{fe0f}\\u{fe0f}");
        assert_eq!(written_out("X: ok\u{fe0f}\u{e0101}\u{3164}"), "X: ok\\u{fe0f}\\u{e0101}\\u{3164}");
        assert_eq!(telling(&json!({"request": "POST /login HTTP/1.1\nHost: x\n\na=1", "url": "https://x"})), "https://x POST /login HTTP/1.1");
        assert_eq!(telling(&json!({"number": 7, "part": "response"})), "7, response");
        assert_eq!(telling(&json!({"text": "é".repeat(300)})), format!("{}...", "é".repeat(200)));
        assert_eq!([999, 12_345, 1_000_000, 1_250_000].map(short), ["999", "12k", "1M", "1.2M"]);
    }
}
