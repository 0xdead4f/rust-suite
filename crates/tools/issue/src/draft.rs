//! The dialogs that write down a finding, and that choose the requests that show one.

use std::sync::Arc;

use gpui_kit::component::input::{Enter, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rustsuite_core::agent::mcp_client::written_out;
use rustsuite_core::agent::scan::Severity;
use rustsuite_core::core::{LogEntry, Os, SuiteContext};
use rustsuite_core::issues::{Issue, address};
use rustsuite_proxy::history_model::HistoryTable;
use rustsuite_ui::theme::{RADIUS, palette};
use rustsuite_ui::ui::{self, ComboState, FormRow, OptionDialog, UiFont as _};

const NEW: &str = "New finding";
const UNTITLED: &str = "Untitled finding";
/// How many of the requests that were sent are named.
const NAMED: usize = 4;

/// The history to choose requests from.
pub struct Picker {
    search: Entity<InputState>,
    list: Entity<HistoryTable>,
}

impl Picker {
    fn new(ctx: &Arc<SuiteContext>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let entries: Vec<_> = ctx.store().all().into_iter().filter(|e| e.has_request()).collect();
        let list = cx.new(|cx| HistoryTable::choice(ctx, &entries, window, cx));
        let search = cx.new(|cx| ui::search_state(window, cx));
        cx.subscribe(&search, |v: &mut Self, search, e: &InputEvent, cx| {
            if let InputEvent::Change = e {
                let text = search.read(cx).value();
                v.list.update(cx, |list, cx| list.search(&text, cx));
            }
        })
        .detach();
        cx.observe(&list, |_, _, cx| cx.notify()).detach();
        Picker { search, list }
    }

    pub fn chosen(&self, cx: &App) -> Vec<Arc<LogEntry>> {
        self.list.read(cx).selected(cx)
    }
}

impl Render for Picker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let told = match self.chosen(cx).len() {
            0 => format!("Choose the requests that show it. Hold Shift or {} to choose more than one.", if Os::MAC { "Command" } else { "Ctrl" }),
            1 => "1 request is chosen".into(),
            n => format!("{n} requests are chosen"),
        };
        let bar = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(div().flex_1().min_w_0().truncate().text_color(palette().muted).child(ui::text(told)))
            // Enter would press the dialog's button, with nothing chosen yet.
            .child(div().flex_none().w(px(ui::em(220.))).capture_action(|_: &Enter, _, cx| cx.stop_propagation()).child(ui::search_field(&self.search)));
        div().flex().flex_col().gap(px(6.)).plain_font().child(bar).child(div().h(px(ui::em(240.))).child(self.list.clone()))
    }
}

/// What the dialog of a new finding holds.
pub struct Draft {
    /// The findings the requests can go to instead, and the choice among them, [`NEW`] first.
    others: Vec<String>,
    into: Entity<ComboState>,
    pub title: Entity<InputState>,
    pub severity: Entity<ComboState>,
    pub detail: Entity<TextareaState>,
    /// The requests it is about, or the history to choose them from.
    named: Vec<String>,
    pub picker: Option<Entity<Picker>>,
}

/// What the user decided.
pub enum Written {
    /// Another finding.
    New(Box<Issue>),
    /// The one with this id.
    Known(String),
}

impl Draft {
    /// About `sent`, or without any, about what the user chooses.
    fn new(ctx: &Arc<SuiteContext>, sent: &[Arc<LogEntry>], window: &mut Window, cx: &mut Context<Self>) -> Self {
        let known = if sent.is_empty() { Vec::new() } else { ctx.issues().all() };
        // Numbered, since the box knows its rows by their text.
        let titles = known.iter().zip(1..).map(|(i, n)| {
            let f = &i.finding;
            format!("{n}. {}: {}  {}", f.severity.name(), written_out(&f.title), written_out(&f.url))
        });
        let titles: Vec<String> = std::iter::once(NEW.to_string()).chain(titles).collect();
        let into = cx.new(|cx| ui::combo_state(titles, Some(0), window, cx));
        cx.observe(&into, |_, _, cx| cx.notify()).detach();
        let mut named: Vec<_> = sent.iter().take(NAMED).map(|e| written_out(&format!("{} {}", e.method(), address(e)))).collect();
        if sent.len() > NAMED {
            named.push(format!("and {} more", sent.len() - NAMED));
        }
        Draft {
            others: known.into_iter().map(|i| i.finding.id).collect(),
            into,
            title: cx.new(|cx| InputState::new(window, cx).placeholder(UNTITLED)),
            severity: cx.new(|cx| ui::combo_state(Severity::ALL.map(Severity::name), Some(Severity::Medium as usize), window, cx)),
            detail: cx.new(|cx| TextareaState::new(window, cx).auto_grow(5, 12).placeholder("What is wrong, how to see it and what it leads to. Markdown is shown as such.")),
            named,
            picker: sent.is_empty().then(|| cx.new(|cx| Picker::new(ctx, window, cx))),
        }
    }

    /// The finding the requests go to, unless it is a new one.
    fn known(&self, cx: &App) -> Option<&String> {
        let row = self.into.read(cx).selected_index(cx)?.row;
        self.others.get(row.checked_sub(1)?)
    }

    pub fn written(&self, cx: &App) -> Written {
        if let Some(id) = self.known(cx) {
            return Written::Known(id.clone());
        }
        let title = self.title.read(cx).value();
        let title = if title.trim().is_empty() { UNTITLED } else { title.trim() };
        let mut issue = Issue::new(title, chosen(&self.severity, &Severity::ALL, cx).unwrap_or(Severity::Medium));
        issue.finding.detail = self.detail.read(cx).value().to_string();
        Written::New(Box::new(issue))
    }
}

/// Which of `all` the box stands on.
pub fn chosen<T: Copy>(state: &Entity<ComboState>, all: &[T], cx: &App) -> Option<T> {
    all.get(state.read(cx).selected_index(cx)?.row).copied()
}

impl Render for Draft {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette();
        let new = self.known(cx).is_none();
        let mut rows = Vec::new();
        if !self.others.is_empty() {
            rows.push(FormRow::new("Add to", ui::combo(&self.into).id("issue-into").accessibility_label("Add to")));
        }
        if new {
            rows.push(FormRow::new("Title", ui::field(&self.title).aria_label("Title")));
            rows.push(FormRow::natural("Severity", severity_combo(&self.severity, cx)));
        }
        let named = self.named.iter().map(|line| div().truncate().mono_font(cx).text_color(p.muted).child(ui::text(line.clone())));
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .plain_font()
            .text_color(p.text)
            .child(ui::form(rows, cx))
            .when(new, |d| d.child(ui::text("Description")).child(area("issue-draft-detail", "Description", &self.detail)))
            .children((!self.named.is_empty()).then(|| div().flex().flex_col().gap(px(2.)).child(ui::text("Shown by")).children(named)))
            .children(self.picker.clone())
    }
}

pub fn severity_combo(state: &Entity<ComboState>, cx: &App) -> impl IntoElement + use<> {
    let width = ui::combo_width(&Severity::ALL.map(Severity::name), cx);
    ui::combo(state).id("issue-severity").accessibility_label("Severity").w(px(width))
}

/// A text of some lines, which Tab leaves as it does a field.
pub fn area(id: &'static str, label: &'static str, state: &Entity<TextareaState>) -> impl IntoElement + use<> {
    let p = palette();
    let text = Textarea::new(state).appearance(false).aria_label(label).plain_font().text_color(p.text);
    ui::tab_leaves(div()).id(id).w_full().border_1().border_color(p.border).rounded(px(RADIUS)).bg(p.field_bg).child(text)
}

/// Ask what to write down about `sent`; without any, the user chooses the requests from the history. `done` is told what
/// that is, and the requests chosen.
pub fn ask(
    ctx: &Arc<SuiteContext>,
    title: &'static str,
    sent: &[Arc<LogEntry>],
    window: &mut Window,
    cx: &mut App,
    done: impl Fn(Written, Vec<Arc<LogEntry>>, &mut Window, &mut App) + 'static,
) -> Entity<Draft> {
    let draft = cx.new(|cx| Draft::new(ctx, sent, window, cx));
    let (body, focused, asked) = (draft.clone(), draft.read(cx).title.clone(), draft.clone());
    OptionDialog::new(title).width(ui::em(if sent.is_empty() { 860. } else { 560. })).buttons(&["Cancel", "Add"]).primary(1).show(
        window,
        cx,
        move |_, _| body.clone().into_any_element(),
        move |answer, window, cx| {
            if answer == Some(1) {
                let v = draft.read(cx);
                let (written, chosen) = (v.written(cx), v.picker.as_ref().map(|p| p.read(cx).chosen(cx)).unwrap_or_default());
                done(written, chosen, window, cx);
            }
        },
    );
    // Once the dialog has taken the focus.
    window.defer(cx, move |window, cx| focused.update(cx, |s, cx| s.focus(window, cx)));
    asked
}

/// Ask for more requests.
pub fn ask_requests(ctx: &Arc<SuiteContext>, window: &mut Window, cx: &mut App, done: impl Fn(Vec<Arc<LogEntry>>, &mut Window, &mut App) + 'static) -> Entity<Picker> {
    let picker = cx.new(|cx| Picker::new(ctx, window, cx));
    let (body, asked) = (picker.clone(), picker.clone());
    OptionDialog::new("Add requests").width(ui::em(860.)).buttons(&["Cancel", "Add"]).primary(1).show(
        window,
        cx,
        move |_, _| body.clone().into_any_element(),
        move |answer, window, cx| {
            if answer == Some(1) {
                done(picker.read(cx).chosen(cx), window, cx);
            }
        },
    );
    asked
}
