//! What the agent did, folded away: its calls and thoughts as one row, and subagents and findings as cards.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::base::spring;
use gpui_kit::component::shimmer::ShimmerText;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rustsuite_core::agent::chats::{Answer, Helper, Line, State};
use rustsuite_core::agent::mcp_client::written_out;
use rustsuite_core::agent::scan::{FINDING, Finding};
use rustsuite_core::agent::subagents;
use rustsuite_ui::glyphs;
use rustsuite_ui::theme::{RADIUS, palette};
use rustsuite_ui::ui::{self, UiFont as _};

use super::conversation::{BOX, MAX_TELLING, Row, arguments, boxed, first_line, markdown, scrolling, telling};
use super::{Chat, findings};

/// No fold takes longer to open.
const OPENING: Duration = Duration::from_millis(500);

/// Whether the line goes into one row with those around it: every call and thought that has no card of its own.
fn is_step(line: &Line) -> bool {
    match line {
        Line::Thought(_) => true,
        Line::Call { tool, .. } => tool != subagents::TOOL && finding(line).is_none(),
        _ => false,
    }
}

/// The finding a call has put on the list.
pub(super) fn finding(line: &Line) -> Option<Finding> {
    match line {
        Line::Call { tool, input, answer: Some(Answer { ok: true, .. }), .. } if tool == FINDING => Finding::reported(input),
        _ => None,
    }
}

/// The lines by row.
pub(super) fn rows(lines: Vec<Line>) -> Vec<Vec<Line>> {
    let mut rows: Vec<Vec<Line>> = Vec::new();
    for line in lines {
        match rows.last_mut() {
            Some(row) if is_step(&line) && is_step(&row[0]) => row.push(line),
            _ => rows.push(vec![line]),
        }
    }
    rows
}

/// The tools of some calls, each once: "list_history, get_message ×4".
pub(super) fn tally<'a>(tools: impl Iterator<Item = &'a str>) -> String {
    let mut counted: Vec<(&str, usize)> = Vec::new();
    for tool in tools {
        match counted.iter_mut().find(|(name, _)| *name == tool) {
            Some((_, n)) => *n += 1,
            None => counted.push((tool, 1)),
        }
    }
    let one = |(tool, n): &(&str, usize)| if *n > 1 { format!("{} ×{n}", written_out(tool)) } else { written_out(tool) };
    counted.iter().map(one).collect::<Vec<_>>().join(", ")
}

/// What a part of a row is called among the elements.
fn id(name: &'static str, (row, part): (usize, usize)) -> ElementId {
    (ElementId::from((name, row)), part.to_string()).into()
}

/// What is under a heading, which opens and closes smoothly. `content` is made only while some of it shows.
pub(super) fn reveal(id: ElementId, open: bool, window: &mut Window, cx: &mut Context<Chat>, content: impl FnOnce(&mut Window, &mut Context<Chat>) -> Div) -> Option<Div> {
    let shown = spring(id.clone(), if open { 1.0f32 } else { 0. }, cx.theme().motion_tokens().spring_control, window, cx).clamp(0., 1.);
    if !open && shown < 0.01 {
        return None;
    }
    // As high as it was in the frame before.
    let height = window.use_keyed_state((id, "height"), cx, |_, _| Rc::new(Cell::new(px(0.)))).read(cx).clone();
    let room = height.get() * shown;
    let measure = canvas(move |bounds, _, _| height.set(bounds.size.height), |_, _, _, _| {}).absolute().size_full();
    let content = div().relative().flex_none().w_full().pt(px(6.)).child(content(window, cx)).child(measure);
    Some(div().w_full().flex().flex_col().when(shown < 1., |d| d.h(room).overflow_hidden().opacity(shown)).child(content))
}

/// What is being done right now.
pub(super) fn doing(id: impl Into<ElementId>, text: impl Into<SharedString>) -> impl IntoElement {
    let text = text.into();
    let moving = ShimmerText::new(text.clone()).id("text").highlight_color(palette().text).truncate();
    div().id(id).role(Role::Status).aria_label(text).min_w_0().flex_1().text_color(palette().muted).child(moving)
}

pub(super) fn busy() -> impl IntoElement {
    div().flex_none().child(Spinner::new().xsmall().color(palette().muted))
}

/// A word set apart from the text around it.
pub(super) fn pill(text: impl Into<SharedString>, color: Hsla) -> Div {
    div().flex_none().px(px(6.)).rounded(px(RADIUS)).border_1().border_color(color.opacity(0.5)).text_color(color).child(ui::text(text))
}

/// A row with a border of its own.
pub(super) fn card() -> Div {
    let p = palette();
    div().w_full().flex().flex_col().px(px(10.)).py(px(8.)).rounded(px(8.)).border_1().border_color(p.border).bg(p.bg)
}

impl Chat {
    /// Open or close a part of a row, or with none the list of its steps.
    fn toggle(&mut self, row: usize, part: Option<usize>, cx: &mut Context<Self>) {
        if let Some(row) = self.shown.rows.get_mut(row) {
            match part {
                None => row.listed = !row.listed,
                Some(part) => {
                    if !row.open.remove(&part) {
                        row.open.insert(part);
                    }
                }
            }
            // What opens, opens downwards: a list that follows its end would push the heading up, out of view.
            let opened = part.map_or(row.listed, |part| row.open.contains(&part));
            let scroller = self.shown.scroller.read(cx);
            self.shown.held = (opened && scroller.is_following_tail()).then(|| (scroller.logical_scroll_top(), Instant::now() + OPENING));
            cx.notify();
        }
    }

    /// A heading that opens and closes what is under it; `label` says it without its looks.
    pub(super) fn fold(
        id: impl Into<ElementId>,
        (row, part): (usize, Option<usize>),
        open: bool,
        label: String,
        head: impl IntoElement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let fold =
            ui::tab_stop(div().id(id), true, false).role(Role::Button).aria_label(label).aria_expanded(open).on_click(cx.listener(move |v, _, _, cx| v.toggle(row, part, cx)));
        ui::observed(fold, None, true, window, cx)
            .flex()
            .flex_1()
            .items_center()
            .gap(px(4.))
            .min_w_0()
            .rounded(px(RADIUS))
            .cursor_pointer()
            .child(glyphs::chevron(12., palette().muted, if open { 1 } else { 0 }, 1.5))
            .child(head)
            .into_any_element()
    }

    /// What was done between two things that were said. More than one step is told in one line, and listed under it.
    /// ponytail: a list that is open is drawn whole; make the steps rows of their own if a chat with hundreds in a row gets slow.
    pub(super) fn steps(&self, i: usize, row: &Row, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (p, state) = (palette(), self.shown.state);
        if let [step] = &row.lines[..] {
            return Self::one_step(step, (i, 0), row.open.contains(&0), state, window, cx);
        }
        let calls: Vec<_> =
            row.lines.iter().filter_map(|line| if let Line::Call { tool, input, answer, .. } = line { Some((tool.as_str(), input, answer)) } else { None }).collect();
        let running = calls.iter().find(|(_, _, answer)| answer.is_none() && state != State::Idle);
        let failed = calls.iter().filter(|(_, _, answer)| answer.as_ref().is_some_and(|a| !a.ok)).count();
        let used = match calls.len() {
            0 => "Reasoning".into(),
            1 => "Used 1 tool".into(),
            n => format!("Used {n} tools"),
        };
        let mut label = used.clone();
        let head = div().flex().flex_1().min_w_0().items_center().gap(px(8.));
        let head = if let Some((tool, input, _)) = running {
            let now = format!("{} {}", written_out(tool), telling(input));
            label.push_str(&format!(", now {now}"));
            let head =
                if state == State::Working { head.child(busy()).child(doing(("agent-now", i), now)) } else { head.child(div().flex_1().min_w_0().truncate().child(ui::text(now))) };
            head.child(div().flex_none().text_color(p.muted).child(ui::text(if state == State::Working { format!("Step {}", calls.len()) } else { "Waiting".into() })))
        } else {
            let tools = tally(calls.iter().map(|(tool, _, _)| *tool));
            head.child(div().flex_none().child(ui::text(used))).child(div().flex_1().min_w_0().truncate().text_color(p.muted).child(ui::text(tools)))
        };
        let wrong = (failed > 0).then(|| format!("{failed} failed"));
        label.extend(wrong.iter().map(|wrong| format!(", {wrong}")));
        let head = head.children(wrong.map(|wrong| div().flex_none().text_color(p.error_red).child(ui::text(wrong))));
        let head = Self::fold(("agent-steps", i), (i, None), row.listed, label, head, window, cx);
        let steps = reveal(("agent-steps-list", i).into(), row.listed, window, cx, |window, cx| {
            let steps: Vec<_> = row.lines.iter().enumerate().map(|(n, step)| Self::one_step(step, (i, n), row.open.contains(&n), state, window, cx)).collect();
            div().ml(px(5.)).pl(px(12.)).border_l_1().border_color(p.border).flex().flex_col().gap(px(6.)).children(steps)
        });
        div().w_full().child(head).children(steps)
    }

    /// One call or thought, or the notes made of what came before, with the whole of it under a line that says which.
    fn one_step(line: &Line, at: (usize, usize), open: bool, state: State, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = palette();
        let (name, about, done): (String, String, Option<(String, Hsla)>) = match line {
            Line::Call { tool, input, answer, .. } => {
                let done = match (answer, state) {
                    (Some(Answer { ok: true, .. }), _) => None,
                    (Some(Answer { text, .. }), _) => Some((first_line(text, 80), p.error_red)),
                    (None, State::Idle) => Some(("Not finished".into(), p.muted)),
                    (None, State::Working) => Some(("Running".into(), p.muted)),
                    (None, State::Waiting) => Some(("Waiting".into(), p.text)),
                };
                (written_out(tool), telling(input), done)
            }
            Line::Notes(_) => ("Earlier messages were condensed into notes".into(), String::new(), None),
            _ => ("Reasoning".into(), String::new(), None),
        };
        let called = matches!(line, Line::Call { .. });
        let finished = matches!(line, Line::Call { answer: Some(Answer { ok: true, .. }), .. });
        let end = done.as_ref().map_or(if finished { ", done" } else { "" }.into(), |(text, _)| format!(", {text}"));
        let head = div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(8.))
            .child(div().flex_none().when(called, |d| d.mono_font(cx)).when(!called, |d| d.text_color(p.muted)).child(ui::text(name.clone())))
            .child(div().flex_1().min_w_0().truncate().mono_font(cx).text_color(p.muted).child(ui::text(about.clone())))
            .when(finished, |d| d.child(glyphs::tick(12., p.muted)))
            .children(done.map(|(text, color)| div().flex_none().text_color(color).child(ui::text(text))));
        let label = [name, about].into_iter().filter(|text| !text.is_empty()).collect::<Vec<_>>().join(" ") + &end;
        let head = Self::fold(id("agent-step", at), (at.0, Some(at.1)), open, label, head, window, cx);
        let more = reveal(id("agent-step-more", at), open, window, cx, |window, cx| match line {
            Line::Call { input, answer, .. } => {
                let result = answer.as_ref().map(|a| boxed(id("agent-result", at), &a.text, window, cx));
                let arguments = scrolling(id("agent-arguments", at), BOX, arguments(input, cx));
                div().flex().flex_col().gap(px(6.)).pl(px(16.)).child(arguments).children(result)
            }
            Line::Thought(text) | Line::Notes(text) => div().pl(px(16.)).child(boxed(id("agent-folded", at), text, window, cx)),
            _ => div(),
        });
        div().w_full().child(head).children(more)
    }

    /// A subagent at work, or what came of it.
    pub(super) fn subagent(&self, i: usize, row: &Row, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = palette();
        let Some(Line::Call { place, input, answer, .. }) = row.lines.first() else { return div() };
        let helper = self.shown.helpers.iter().rfind(|h| h.place == *place);
        let said = |name: &str| input[name].as_str().unwrap_or_default();
        let title = first_line(said("title"), 120);
        let agent = first_line(said("agent"), 40);
        let open = row.open.contains(&0);
        let working = answer.is_none() && self.shown.state != State::Idle;
        let (now, color) = match (answer, helper) {
            (Some(Answer { ok, text }), _) => (first_line(&text.trim_start_matches(['#', ' ']).replace(['*', '`'], ""), MAX_TELLING), if *ok { p.muted } else { p.error_red }),
            (None, _) if !working => ("Not finished".into(), p.muted),
            (None, None) => ("Waiting for its turn".into(), p.muted),
            (None, Some(Helper { state: State::Waiting, .. })) => ("Waiting for you".into(), p.text),
            (None, Some(Helper { state: State::Idle, .. })) => ("Finished".into(), p.muted),
            (None, Some(Helper { last: Some((tool, input)), .. })) => (format!("{} {}", written_out(tool), telling(input)), p.muted),
            (None, Some(_)) => ("Thinking...".into(), p.muted),
        };
        let moves = working && helper.is_some_and(|h| h.state == State::Working);
        let calls = helper.map(|h| h.calls).filter(|n| *n > 0).map(|n| if n == 1 { "1 call".into() } else { format!("{n} calls") });
        let label = format!("Subagent {agent}: {title}. {now}");
        let mark = if moves {
            busy().into_any_element()
        } else {
            glyphs::sparkle(14., if working && helper.is_some_and(|h| h.state == State::Waiting) { p.accent } else { p.muted }).into_any_element()
        };
        let mark = div().flex_none().w(px(16.)).flex().justify_center().child(mark);
        let head = div().flex().flex_1().min_w_0().items_center().gap(px(8.)).child(mark).child(div().min_w_0().truncate().bold_font().child(ui::text(title)));
        let head = head.child(pill(agent, p.muted)).children(calls.map(|calls| div().flex_none().text_color(p.muted).child(ui::text(calls))));
        let head = Self::fold(("agent-helper", i), (i, Some(0)), open, label, head, window, cx);
        let visit = helper.map(|h| {
            let to = h.id.clone();
            ui::button_tip(("agent-visit", i), "Open", "Show what this subagent did, step by step")
                .on_click(cx.listener(move |v, _: &ClickEvent, window, cx| v.show(Some(to.clone()), window, cx)))
        });
        let now = if moves { doing(("agent-helper-now", i), now).into_any_element() } else { div().min_w_0().truncate().text_color(color).child(ui::text(now)).into_any_element() };
        let (task, report) = (said("task").to_string(), row.text.clone());
        let more = reveal(("agent-helper-more", i).into(), open, window, cx, |window, cx| {
            let named = |name: &'static str| div().text_color(p.muted).child(ui::text(name));
            let task = div().flex().flex_col().gap(px(4.)).child(named("Task")).child(boxed(("agent-task", i), &task, window, cx));
            let report = report.map(|text| div().flex().flex_col().gap(px(4.)).child(named("Report")).child(markdown(&text)));
            div().flex().flex_col().gap(px(8.)).child(task).children(report)
        });
        card().gap(px(4.)).child(div().flex().items_center().gap(px(8.)).child(head).children(visit)).child(div().flex().min_w_0().pl(px(16.)).child(now)).children(more)
    }

    /// A finding where it was reported.
    pub(super) fn reported(&self, i: usize, row: &Row, finding: &Finding, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let open = row.open.contains(&0);
        let head = Self::fold(("agent-finding", i), (i, Some(0)), open, findings::label(finding), findings::head(finding), window, cx);
        let ctx = self.agent.ctx.clone();
        let more = row.text.as_ref().and_then(|text| reveal(("agent-finding-more", i).into(), open, window, cx, |_, _| findings::body(i, &ctx, finding, text)));
        card().child(head).children(more)
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: the `test` of `gpui_kit::*` would shadow `#[test]`.
    use super::{Answer, FINDING, Line, rows, subagents, tally};
    use serde_json::{Value, json};

    #[test]
    fn what_was_done_is_one_row() {
        let call = |tool: &str, input: Value, ok: Option<bool>| Line::Call { place: (0, 0), tool: tool.into(), input, answer: ok.map(|ok| Answer { ok, text: "".into() }) };
        let look = || call("get_message", json!({}), Some(true));
        let found = json!({"title": "XSS", "severity": "high", "confidence": "firm", "requests": [1], "detail": "d", "fix": "f"});
        let lines = vec![
            Line::Thought("Hm".into()),
            look(),
            look(),
            Line::Agent("So".into()),
            call(FINDING, found.clone(), Some(false)),
            call(FINDING, found, Some(true)),
            call(subagents::TOOL, json!({}), None),
            call(subagents::TOOL, json!({}), None),
            call(FINDING, json!({"title": 7}), Some(true)),
            look(),
        ];
        assert_eq!(rows(lines).iter().map(Vec::len).collect::<Vec<_>>(), [3, 1, 1, 1, 1, 1, 2], "only a finding on the list and a subagent have a card");
        assert_eq!(tally(["b", "a", "b", "a\u{200b}"].into_iter()), "b ×2, a, a\\u{200b}");
    }
}
