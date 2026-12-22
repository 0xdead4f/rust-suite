//! The Target tool's site map and Scope tab.

use std::sync::Arc;

use rustsuite_core::core::SuiteContext;
use rustsuite_ui::ToolUi;

pub mod export;
pub mod items_table;
pub mod target_tool;

pub use target_tool::{ScopeTab, SiteMapView, TargetUi};

pub fn tool(ctx: &Arc<SuiteContext>) -> Box<dyn ToolUi> {
    Box::new(TargetUi::new(ctx))
}
