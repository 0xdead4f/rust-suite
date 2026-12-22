//! The finding on show, to correct. What is typed is kept at once.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::IndexPath;
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::component::select::SelectEvent;
use gpui_kit::component::text::TextViewState;
use gpui_kit::*;
use rustsuite_core::agent::scan::{Confidence, Severity};
use rustsuite_core::issues::{Issue, Status};
use rustsuite_ui::markdown::markdown;
use rustsuite_ui::shell;
use rustsuite_ui::theme::palette;
use rustsuite_ui::ui::{self, ComboState, FormRow, UiFont as _};

use crate::draft::{area, chosen, severity_combo};
use crate::view::IssueView;

const AGENT: &str = "agent";

pub struct Form {
    /// The finding as the fields have it.
    pub issue: Option<Issue>,
    pub title: Entity<InputState>,
    address: Entity<InputState>,
    pub severity: Entity<ComboState>,
    confidence: Entity<ComboState>,
    pub detail: Entity<TextareaState>,
    pub fix: Entity<TextareaState>,
    pub notes: Entity<TextareaState>,
    /// The description and the fix as they read.
    read: [Entity<TextViewState>; 2],
    /// Whether those two are being written.
    pub writing: bool,
}

/// Keep what is typed into `state`.
fn keep<T: EventEmitter<InputEvent> + 'static>(state: &Entity<T>, value: fn(&T) -> SharedString, set: fn(&mut Issue, String), cx: &mut Context<IssueView>) {
    cx.subscribe(state, move |v, state, e: &InputEvent, cx| {
        if let InputEvent::Change = e {
            let text = value(state.read(cx)).to_string();
            v.edit(|issue| set(issue, text));
        }
    })
    .detach();
}

fn keep_choice<T: Copy + 'static>(state: &Entity<ComboState>, all: &'static [T], set: fn(&mut Issue, T), cx: &mut Context<IssueView>) {
    cx.subscribe(state, move |v, state, _: &SelectEvent<Vec<ui::ComboItem>>, cx| {
        if let Some(value) = chosen(&state, all, cx) {
            v.edit(|issue| set(issue, value));
        }
    })
    .detach();
}

impl Form {
    pub fn new(window: &mut Window, cx: &mut Context<IssueView>) -> Self {
        let title = cx.new(|cx| InputState::new(window, cx));
        let address = cx.new(|cx| InputState::new(window, cx));
        let mut text = |rows, hint: &'static str| cx.new(|cx| TextareaState::new(window, cx).auto_grow(rows, 40).placeholder(hint));
        let (detail, fix) = (text(4, "What is wrong, how to see it and what it leads to"), text(3, "How to put it right"));
        let notes = text(3, "Your own notes");
        let severity = cx.new(|cx| ui::combo_state(Severity::ALL.map(Severity::name), None, window, cx));
        let confidence = cx.new(|cx| ui::combo_state(Confidence::ALL.map(Confidence::name), None, window, cx));
        // One without a title could not be told from others in the table: it keeps the last it had.
        keep(
            &title,
            InputState::value,
            |issue, text| {
                if !text.trim().is_empty() {
                    issue.finding.title = text;
                }
            },
            cx,
        );
        keep(&address, InputState::value, |issue, text| issue.finding.url = text, cx);
        keep(&detail, TextareaState::value, |issue, text| issue.finding.detail = text, cx);
        keep(&fix, TextareaState::value, |issue, text| issue.finding.fix = text, cx);
        keep(&notes, TextareaState::value, |issue, text| issue.notes = text, cx);
        keep_choice(&severity, &Severity::ALL, |issue, s| issue.finding.severity = s, cx);
        keep_choice(&confidence, &Confidence::ALL, |issue, c| issue.finding.confidence = c, cx);
        Form { issue: None, title, address, severity, confidence, detail, fix, notes, read: [read("", cx), read("", cx)], writing: false }
    }

    /// Show `issue`, leaving alone the fields that have it already: the user may be typing in them.
    pub fn fill(&mut self, issue: Option<Issue>, window: &mut Window, cx: &mut Context<IssueView>) {
        let Some(issue) = issue else {
            self.issue = None;
            return;
        };
        let was = self.issue.take().filter(|was| was.finding.id == issue.finding.id);
        let other = |of: fn(&Issue) -> &str| was.as_ref().is_none_or(|was| of(was) != of(&issue)).then(|| of(&issue).to_string());
        for (state, of) in [(&self.title, (|i| &i.finding.title) as fn(&Issue) -> &str), (&self.address, |i| &i.finding.url)] {
            if let Some(text) = other(of) {
                state.update(cx, |s, cx| s.set_value(text, window, cx));
            }
        }
        for (state, of) in [(&self.detail, (|i| &i.finding.detail) as fn(&Issue) -> &str), (&self.fix, |i| &i.finding.fix), (&self.notes, |i| &i.notes)] {
            if let Some(text) = other(of) {
                state.update(cx, |s, cx| s.set_value(text, window, cx));
            }
        }
        for (state, at) in [(&self.severity, issue.finding.severity as usize), (&self.confidence, issue.finding.confidence as usize)] {
            state.update(cx, |s, cx| {
                if s.selected_index(cx).map(|ix| ix.row) != Some(at) {
                    s.set_selected_index(Some(IndexPath::new(at)), window, cx);
                }
            });
        }
        if was.is_none() {
            self.writing = issue.finding.detail.trim().is_empty() && issue.finding.fix.trim().is_empty();
        }
        if !self.writing && (other(|i| &i.finding.detail).is_some() || other(|i| &i.finding.fix).is_some()) {
            self.read = [read(&issue.finding.detail, cx), read(&issue.finding.fix, cx)];
        }
        self.issue = Some(issue);
    }

    /// Between writing the description and reading it.
    fn turn(&mut self, cx: &mut App) {
        self.writing = !self.writing;
        if let Some(issue) = self.issue.as_ref().filter(|_| !self.writing) {
            self.read = [read(&issue.finding.detail, cx), read(&issue.finding.fix, cx)];
        }
    }
}

fn read(text: &str, cx: &mut App) -> Entity<TextViewState> {
    cx.new(|cx| TextViewState::markdown(text, cx))
}

impl IssueView {
    pub(crate) fn form(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (p, form) = (palette(), &self.form);
        let issue = form.issue.as_ref()?;
        let status =
            ui::segmented("issue-status", &Status::ALL.map(Status::name), issue.status as usize, ui::val(cx, |v, i: usize, _, _| v.edit(|issue| issue.status = Status::ALL[i])));
        let confidence = ui::combo(&form.confidence).id("issue-confidence").accessibility_label("Confidence").w(px(ui::combo_width(&Confidence::ALL.map(Confidence::name), cx)));
        let grades = div().flex().items_center().gap(px(8.)).child(severity_combo(&form.severity, cx)).child(ui::label("Confidence")).child(confidence);
        let rows = vec![
            FormRow::new("Title", ui::field(&form.title).aria_label("Title")),
            FormRow::natural("Status", status),
            FormRow::natural("Severity", grades),
            FormRow::new("Address", ui::field(&form.address).aria_label("Address")),
        ];

        let turn = if form.writing {
            ui::button_tip("issue-write", "Done", "Show them as they read")
        } else {
            ui::button_tip("issue-write", "Edit", "Change the description and the fix")
        };
        let turn = turn.on_click(cx.listener(|v, _, _, cx| {
            v.form.turn(cx);
            cx.notify();
        }));
        let heading = |text: &'static str| div().flex().items_center().justify_between().child(ui::bold(text));
        let part = |name: &'static str, id: &'static str, state: &Entity<TextareaState>, read: &Entity<TextViewState>, text: &str| {
            if form.writing {
                area(id, name, state).into_any_element()
            } else if text.trim().is_empty() {
                div().text_color(p.muted).child(ui::text("None yet")).into_any_element()
            } else {
                markdown(read).into_any_element()
            }
        };
        let content = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(10.))
            .plain_font()
            .text_color(p.text)
            .child(ui::form(rows, cx))
            .child(heading("Description").child(turn))
            .child(part("Description", "issue-detail", &form.detail, &form.read[0], &issue.finding.detail))
            .child(heading("Fix"))
            .child(part("Fix", "issue-fix", &form.fix, &form.read[1], &issue.finding.fix))
            .child(heading("Notes"))
            .child(area("issue-notes", "Notes", &form.notes));

        let chat =
            issue.chat.clone().map(|chat| ui::button_tip("issue-chat", "Go to the chat", "The chat that reported it").on_click(move |_, _, cx| shell::open(AGENT, &chat, cx)));
        let copy = ui::button("issue-copy", "Copy as Markdown").on_click(cx.listener(|v, _, _, cx| {
            if let Some(issue) = &v.form.issue {
                cx.write_to_clipboard(ClipboardItem::new_string(issue.markdown()));
            }
        }));
        let delete = ui::button("issue-delete", "Delete").on_click(cx.listener(|v, _, window, cx| {
            if let Some(issue) = &v.form.issue {
                v.delete(vec![issue.finding.id.clone()], window, cx);
            }
        }));
        let buttons = div().flex_none().flex().flex_wrap().gap(px(6.)).p(px(8.)).border_t_1().border_color(p.border).children(chat).child(copy).child(delete);
        Some(
            div()
                .id("issue-form")
                .test_support()
                .size_full()
                .flex()
                .flex_col()
                .bg(p.bg)
                .child(div().flex_1().min_h_0().child(ui::scroll_column(("issue-scroll", self.scrolls), content)))
                .child(buttons)
                .into_any_element(),
        )
    }
}
