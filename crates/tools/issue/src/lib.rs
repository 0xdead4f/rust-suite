//! The Issue tool: the findings of the project, which the scanner, the agent and the user report, to confirm, correct and hand on.
//! What it keeps is `rustsuite_core::issues`'.

use std::collections::HashSet;
use std::sync::Arc;

use gpui_kit::{App, AppContext as _, Window};
use parking_lot::Mutex;
use rustsuite_core::core::{HttpMessage, HttpService, LogEntry, MessageSink, SuiteContext, ToolModule};
use rustsuite_core::issues::{self, Issues};
use rustsuite_core::ui::MessageActions;
use rustsuite_ui::bridge::Poster;
use rustsuite_ui::{Tab, ToolUi};
use serde_json::Value;

mod draft;
mod form;
mod table;
#[cfg(test)]
mod tests;
mod view;

pub fn tool(ctx: &Arc<SuiteContext>) -> Box<dyn ToolUi> {
    Box::new(IssueUi(Arc::new(IssueTool { ctx: ctx.clone(), sink: Arc::default() })))
}

struct IssueTool {
    ctx: Arc<SuiteContext>,
    sink: Arc<Sink>,
}

impl ToolModule for IssueTool {
    fn name(&self) -> String {
        Issues::TOOL.into()
    }

    fn init(&self, ctx: &Arc<SuiteContext>) {
        ctx.register_sink(MessageActions::FINDINGS, self.sink.clone());
    }

    fn save_state(&self) -> Option<Value> {
        self.ctx.issues().save()
    }

    fn restore_state(&self, state: Value) {
        self.ctx.issues().restore(state);
    }

    fn has_contents(&self) -> bool {
        !self.ctx.issues().is_empty()
    }

    fn clear_state(&self) {
        self.ctx.issues().clear();
    }
}

struct IssueUi(Arc<IssueTool>);

impl ToolUi for IssueUi {
    fn module(&self) -> Arc<dyn ToolModule> {
        self.0.clone()
    }

    fn tabs(&mut self, window: &mut Window, cx: &mut App) -> Vec<Tab> {
        let (ctx, sink) = (self.0.ctx.clone(), self.0.sink.clone());
        vec![Tab::new(Issues::TOOL, cx.new(|cx| view::IssueView::new(&ctx, &sink, window, cx)))]
    }
}

/// `sent` as entries of the history, those that are not in it recorded now. One without a request shows nothing.
fn recorded(ctx: &SuiteContext, sent: &[Arc<LogEntry>]) -> Vec<Arc<LogEntry>> {
    let known: HashSet<_> = ctx.store().all().iter().map(Arc::as_ptr).collect();
    let entry = |e: &Arc<LogEntry>| {
        if known.contains(&Arc::as_ptr(e)) { Some(e.clone()) } else { Some(issues::recorded(ctx, e.service(), &*e.request()?, e.response().as_deref())) }
    };
    sent.iter().filter_map(entry).collect()
}

type Held = (Vec<Arc<LogEntry>>, Option<Poster<()>>);

/// Keeps what is sent until the tab takes it.
#[derive(Default)]
struct Sink(Mutex<Held>);

impl Sink {
    fn put(&self, sent: Arc<LogEntry>) {
        let mut held = self.0.lock();
        held.0.push(sent);
        if let Some(tab) = &held.1 {
            tab.post(());
        }
    }

    /// `tab` is told when there is something to [`take`](Self::take).
    fn connect(&self, tab: Poster<()>) {
        self.0.lock().1 = Some(tab);
    }

    fn take(&self) -> Vec<Arc<LogEntry>> {
        std::mem::take(&mut self.0.lock().0)
    }
}

impl MessageSink for Sink {
    fn receive(&self, service: Option<&HttpService>, request: Option<&HttpMessage>, response: Option<&HttpMessage>, _: Option<&str>) {
        if let (Some(service), Some(request)) = (service, request) {
            let e = LogEntry::link(service.clone(), request.clone());
            e.set_response(response.cloned());
            self.put(Arc::new(e));
        }
    }

    fn receive_entry(&self, e: &Arc<LogEntry>) {
        self.put(e.clone());
    }
}
