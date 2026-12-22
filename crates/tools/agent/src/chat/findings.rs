//! The findings of the project: what scans and chats could show to be wrong.

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::component::text::TextViewState;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rustsuite_core::agent::mcp_client::written_out;
use rustsuite_core::agent::scan::{Finding, Severity};
use rustsuite_core::core::SuiteContext;
use rustsuite_ui::file_chooser::FileChooser;
use rustsuite_ui::theme::{RADIUS, hex, is_dark, palette};
use rustsuite_ui::ui::{self, DialogKind, OptionDialog, UiFont as _};
use rustsuite_ui::{empty_state, glyphs};

use super::Chat;
use super::conversation::markdown;
use super::folds::{self, card, pill};
use super::logged;

const NONE: &str = "Right-click requests and choose AI scan to have them checked in the background, or ask the agent to look for weaknesses. \
    What it can show with recorded requests is listed here.";

pub struct Found {
    /// The chat that reported it.
    chat: String,
    finding: Finding,
    text: Option<Entity<TextViewState>>,
    open: bool,
}

pub(super) fn color(severity: Severity) -> Hsla {
    let p = palette();
    match severity {
        Severity::Critical | Severity::High => p.error_red,
        Severity::Medium => hex(if is_dark() { 0xF0A040 } else { 0xB86200 }),
        Severity::Low => p.control,
        Severity::Info => p.muted,
    }
}

/// The finding in one line, for those who hear it.
pub(super) fn label(f: &Finding) -> String {
    format!("Finding, {}: {}", f.severity.name().to_lowercase(), written_out(&f.title))
}

pub(super) fn head(f: &Finding) -> Div {
    let color = color(f.severity);
    let severity = pill(f.severity.name(), color).when(f.severity == Severity::Critical, |d| d.bg(color).text_color(palette().content));
    let sure = div().flex_none().text_color(palette().muted).child(ui::text(f.confidence.name()));
    div()
        .flex()
        .flex_1()
        .min_w_0()
        .items_center()
        .gap(px(8.))
        .child(severity)
        .child(div().flex_1().min_w_0().truncate().bold_font().child(ui::text(written_out(&f.title))))
        .child(sure)
}

/// The text under the heading, as Markdown.
pub(super) fn text(f: &Finding) -> String {
    format!("{}\n\n**Fix**\n\n{}", f.detail.trim(), f.fix.trim())
}

/// The requests that show the finding in row `i`, and its text.
pub(super) fn body(i: usize, ctx: &Arc<SuiteContext>, f: &Finding, text: &Entity<TextViewState>) -> Div {
    let requests = f.requests.iter().map(|&number| {
        let ctx = ctx.clone();
        let button = ui::button_tip(("agent-request", number as usize), &format!("#{number}"), "Show this request and its response");
        button.on_click(move |_, window, cx| {
            let found: Vec<_> = ctx.store().all().into_iter().filter(|e| e.number() == number).collect();
            logged::open(&ctx, &found, window, cx);
        })
    });
    let named = div().text_color(palette().muted).child(ui::text("Shown by"));
    let requests = div().id(("agent-requests", i)).flex().flex_wrap().items_center().gap(px(6.)).child(named).children(requests);
    div().flex().flex_col().gap(px(8.)).pl(px(16.)).child(requests).child(markdown(text))
}

impl Chat {
    /// Put the findings in place of the chat.
    pub(super) fn show_findings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show(None, window, cx);
        self.findings = Some(Vec::new());
        self.read_findings(cx);
    }

    /// Read them again, if they are on show.
    pub(super) fn read_findings(&mut self, cx: &mut Context<Self>) {
        let Some(before) = &mut self.findings else { return };
        let mut before = std::mem::take(before);
        let again = |(chat, finding): (String, Finding)| match before.iter().position(|f| f.finding == finding) {
            Some(at) => before.swap_remove(at),
            None => Found { chat, finding, text: None, open: false },
        };
        self.findings = Some(self.agent.chats.findings().into_iter().map(again).collect());
        cx.notify();
    }

    fn open_finding(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Some(found) = self.findings.as_mut().and_then(|all| all.get_mut(i)) {
            found.open = !found.open;
            let text = text(&found.finding);
            found.text.get_or_insert_with(|| cx.new(|cx| TextViewState::markdown(&text, cx)));
            cx.notify();
        }
    }

    fn forget(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Found { chat, finding, .. }) = self.findings.as_ref().and_then(|all| all.get(i)) else { return };
        let (agent, chat, id) = (self.agent.clone(), chat.clone(), finding.id.clone());
        let question = format!("Delete \"{}\"? It cannot be brought back.", written_out(&finding.title));
        OptionDialog::new("Delete finding").kind(DialogKind::Question).buttons(&["Cancel", "Delete"]).primary(1).show(
            window,
            cx,
            move |_, _| ui::text(question.clone()).into_any_element(),
            move |answer, _, _| {
                if answer == Some(1) {
                    agent.chats.forget_finding(&chat, &id);
                    agent.ctx.touch();
                }
            },
        );
    }

    /// All of them as one Markdown text.
    fn report(&self) -> String {
        let all = self.findings.iter().flatten().map(|f| f.finding.markdown());
        format!("# Findings\n\n{}", all.collect::<Vec<_>>().join("\n"))
    }

    fn save_report(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let report = self.report();
        let mut chooser = FileChooser::new();
        chooser.set_selected_file(Some(PathBuf::from("findings.md")));
        chooser.show_save_dialog(window, cx, move |file, window, cx| {
            if let Some(file) = file
                && let Err(e) = std::fs::write(&file, &report)
            {
                ui::message_dialog(window, cx, DialogKind::Error, "Save findings", format!("{} could not be written: {e}", file.display()));
            }
        });
    }

    pub(super) fn findings_page(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = palette();
        let found = self.findings.as_ref()?;
        if found.is_empty() {
            return Some(empty_state::general(Some(glyphs::search(40., p.muted)), 20., "No findings yet", NONE, 440., p.content, Vec::new()).into_any_element());
        }
        let cards: Vec<_> = found.iter().enumerate().map(|(i, found)| self.finding(i, found, window, cx)).collect();
        let list = div().w_full().max_w(px(900.)).mx_auto().flex().flex_col().gap(px(8.)).p(px(12.)).plain_font().text_color(p.text).children(cards);
        Some(ui::scroll_column("agent-findings", list).into_any_element())
    }

    fn finding(&self, i: usize, found: &Found, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (p, f) = (palette(), &found.finding);
        let fold = ui::tab_stop(div().id(("agent-found", i)), true, false).role(Role::Button).aria_label(label(f)).aria_expanded(found.open);
        let fold = ui::observed(fold.on_click(cx.listener(move |v, _, _, cx| v.open_finding(i, cx))), None, true, window, cx)
            .flex()
            .items_center()
            .gap(px(4.))
            .min_w_0()
            .rounded(px(RADIUS))
            .cursor_pointer()
            .child(glyphs::chevron(12., p.muted, if found.open { 1 } else { 0 }, 1.5))
            .child(head(f));
        let address = div().pl(px(16.)).min_w_0().truncate().mono_font(cx).text_color(p.muted).child(ui::text(written_out(&f.url)));
        let more = found.text.as_ref().and_then(|text| {
            folds::reveal(("agent-found-more", i).into(), found.open, window, cx, |_, cx| {
                let (chat, copied) = (found.chat.clone(), f.markdown());
                let buttons = [
                    ui::button("agent-found-chat", "Go to the chat").on_click(cx.listener(move |v, _, window, cx| v.show(Some(chat.clone()), window, cx))),
                    ui::button("agent-found-copy", "Copy as Markdown").on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()))),
                    ui::button("agent-found-delete", "Delete").on_click(cx.listener(move |v, _, window, cx| v.forget(i, window, cx))),
                ];
                let buttons = div().id(("agent-found-buttons", i)).flex().flex_wrap().gap(px(6.)).pl(px(16.)).children(buttons);
                div().flex().flex_col().gap(px(10.)).child(body(i, &self.agent.ctx, f, text)).child(buttons)
            })
        });
        card().child(fold).child(address).children(more)
    }

    /// What can be done with all of them.
    pub(super) fn findings_buttons(&self, cx: &mut Context<Self>) -> Option<Div> {
        let some = self.findings.as_ref().is_some_and(|f| !f.is_empty());
        some.then(|| {
            let copy = ui::button("agent-findings-copy", "Copy all").on_click(cx.listener(|v, _, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(v.report()))));
            let save = ui::button("agent-findings-save", "Save as Markdown...").on_click(cx.listener(|v, _, window, cx| v.save_report(window, cx)));
            div().flex_none().flex().gap(px(6.)).child(copy).child(save)
        })
    }
}
