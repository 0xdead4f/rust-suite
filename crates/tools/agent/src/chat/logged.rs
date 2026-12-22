//! Recorded requests and their responses, in a window of their own.

use std::sync::Arc;

use gpui_kit::base::ResizableState;
use gpui_kit::*;
use rustsuite_core::core::{LogEntry, SuiteContext};
use rustsuite_core::ui::MessageEditorModel;
use rustsuite_proxy::history_model::{HistorySelected, HistoryTable};
use rustsuite_ui::message_editor::MessageEditor;
use rustsuite_ui::message_pair::MessagePair;
use rustsuite_ui::ui::{self, DialogKind};
use rustsuite_ui::windows;

pub(super) struct Logged {
    /// To choose one with, when there are more.
    pub list: Option<Entity<HistoryTable>>,
    pub pair: Entity<MessagePair>,
    divider: Entity<ResizableState>,
}

impl Render for Logged {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        match &self.list {
            Some(list) => ui::split(&self.divider, Axis::Vertical, 0.35, list.clone(), self.pair.clone()).into_any_element(),
            None => self.pair.clone().into_any_element(),
        }
    }
}

pub(super) fn open(ctx: &Arc<SuiteContext>, found: &[Arc<LogEntry>], window: &mut Window, cx: &mut App) {
    let title = match found {
        [] => return ui::message_dialog(window, cx, DialogKind::Info, "Recorded requests", "The project has no record of this. It may have been deleted."),
        [one] => format!("Request #{}", one.number()),
        more => format!("{} requests", more.len()),
    };
    let _ = windows::open(title, size(px(1000.), px(640.)), Some(window), cx, |window, cx| {
        let mut editor = |kind| cx.new(|cx| MessageEditor::new(Some(ctx.clone()), kind, false, window, cx));
        let (request, response) = (editor(MessageEditorModel::REQUEST), editor(MessageEditorModel::RESPONSE));
        let pair = cx.new(|cx| MessagePair::new(request, response, cx));
        let list = if let [one] = found {
            pair.update(cx, |pair, cx| pair.show(Some(one), cx));
            None
        } else {
            Some(cx.new(|cx| HistoryTable::listing(ctx, found, window, cx)))
        };
        cx.new(|cx| {
            if let Some(list) = &list {
                cx.subscribe(list, |v: &mut Logged, _, e: &HistorySelected, cx| v.pair.update(cx, |pair, cx| pair.show(e.0.as_ref(), cx))).detach();
            }
            Logged { list, pair, divider: ui::divider(cx) }
        })
    });
}
