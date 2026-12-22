//! What the card of a finding shows in the chat that reported it. The finding itself is the Issue tool's.

use std::sync::Arc;

use gpui_kit::component::text::TextViewState;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rustsuite_core::agent::mcp_client::written_out;
use rustsuite_core::agent::scan::{Finding, Severity};
use rustsuite_core::core::SuiteContext;
use rustsuite_core::issues::{self, Issues};
use rustsuite_ui::markdown::markdown;
use rustsuite_ui::shell;
use rustsuite_ui::theme::palette;
use rustsuite_ui::ui::{self, DialogKind, UiFont as _};

use super::logged;

/// The finding in one line, for those who hear it.
pub(super) fn label(f: &Finding) -> String {
    format!("Finding, {}: {}", f.severity.name().to_lowercase(), written_out(&f.title))
}

pub(super) fn head(f: &Finding) -> Div {
    let color = ui::severity_color(f.severity);
    let severity = ui::pill(f.severity.name(), color).when(f.severity == Severity::Critical, |d| d.bg(color).text_color(palette().content));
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

/// The requests that show the finding reported in row `i`, the way to it in the Issue tool, and its text.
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
    let (ctx, reported) = (ctx.clone(), f.clone());
    let open =
        ui::button_tip("agent-finding-open", "Open in Issue", "Confirm it, correct it or add notes").on_click(move |_, window, cx| match issues::reported(&ctx, &reported) {
            Some(issue) => shell::open(Issues::TOOL, &issue.finding.id, cx),
            None => ui::message_dialog(window, cx, DialogKind::Info, "Open in Issue", "This finding was deleted."),
        });
    let requests = div().id(("agent-requests", i)).flex().flex_wrap().items_center().gap(px(6.)).child(named).children(requests).child(div().flex_1()).child(open);
    div().flex().flex_col().gap(px(8.)).pl(px(16.)).child(requests).child(markdown(text))
}
