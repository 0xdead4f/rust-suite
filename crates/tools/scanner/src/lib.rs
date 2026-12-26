//! The Scanner tool: crawls, and the rules of the passive scan. The work is `rustsuite_core::crawler`'s and
//! `rustsuite_core::scanner`'s, and what is found goes to the Issue tab.

use std::sync::Arc;

use gpui_kit::{App, AppContext as _, Window};
use rustsuite_core::core::{SuiteContext, ToolModule};
use rustsuite_core::crawler::Crawls;
use rustsuite_core::scanner::active::ActiveScans;
use rustsuite_core::scanner::passive::PassiveScanner;
use rustsuite_ui::{Tab, ToolUi};

mod arules;
mod ascans;
mod crawls;
mod rules;
mod start;
#[cfg(test)]
mod tests;

const TOOL: &str = "scanner";

pub fn tool(ctx: &Arc<SuiteContext>) -> Box<dyn ToolUi> {
    Box::new(ScannerUi(Arc::new(ScannerTool { ctx: ctx.clone(), crawls: Crawls::new(ctx), passive: Arc::new(PassiveScanner::new(ctx)), active: ActiveScans::new(ctx) })))
}

struct ScannerTool {
    ctx: Arc<SuiteContext>,
    crawls: Arc<Crawls>,
    passive: Arc<PassiveScanner>,
    active: Arc<ActiveScans>,
}

impl ToolModule for ScannerTool {
    fn name(&self) -> String {
        TOOL.into()
    }

    fn shutdown(&self) {
        self.crawls.clear();
        self.active.clear();
    }

    /// The pages stay in the history of their project.
    fn clear_state(&self) {
        self.crawls.clear();
        self.active.clear();
    }
}

struct ScannerUi(Arc<ScannerTool>);

impl ToolUi for ScannerUi {
    fn module(&self) -> Arc<dyn ToolModule> {
        self.0.clone()
    }

    fn tabs(&mut self, window: &mut Window, cx: &mut App) -> Vec<Tab> {
        let t = &self.0;
        vec![
            Tab::new("Crawls", cx.new(|cx| crawls::CrawlView::new(&t.ctx, &t.crawls, window, cx))),
            Tab::new("Active scan", cx.new(|cx| ascans::ActiveScanView::new(&t.ctx, &t.active, window, cx))),
            Tab::new("Passive scan", cx.new(|cx| rules::RulesView::new(&t.ctx, &t.passive, window, cx))),
            Tab::new("Active rules", cx.new(|cx| arules::ActiveRulesView::new(&t.ctx, window, cx))),
        ]
    }
}
