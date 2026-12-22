//! The Repeater tool's page and settings.

use std::sync::Arc;

use rustsuite_core::core::SuiteContext;
use rustsuite_ui::ToolUi;

mod repeater_settings_panel;
mod repeater_tab;
mod repeater_tool;

pub use repeater_settings_panel::settings_page;
pub use repeater_tool::{Repeater, RepeaterUi, RepeaterView};

pub fn tool(ctx: &Arc<SuiteContext>) -> Box<dyn ToolUi> {
    Box::new(RepeaterUi::new(Repeater::new(ctx)))
}
