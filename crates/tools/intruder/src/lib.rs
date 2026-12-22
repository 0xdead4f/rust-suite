//! Panels, pages and windows of the Intruder tool.

use std::sync::Arc;

use rustsuite_core::core::SuiteContext;
use rustsuite_ui::tool::ToolUi;

pub mod attack_config_dialog;
pub mod attack_filter_dialog;
pub mod expression_list;
pub mod generators;
pub mod intruder_settings_panel;
pub mod intruder_tool;
pub mod options_panel;
pub mod payload_processor;
pub mod payload_set;
pub mod payloads_panel;
pub mod positions_panel;
pub mod results_window;
pub mod target_panel;
mod util;

pub use intruder_tool::{Intruder, IntruderUi};
pub use options_panel::OptionsPanel;
pub use payload_processor::PayloadProcessor;
pub use payload_set::PayloadSet;
pub use payloads_panel::PayloadsPanel;
pub use positions_panel::PositionsPanel;
pub use results_window::ResultsWindow;
pub use target_panel::TargetPanel;

/// Emitted by a view whose configuration changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Changed;

pub fn tool(ctx: &Arc<SuiteContext>) -> Box<dyn ToolUi> {
    Box::new(IntruderUi::new(Intruder::new(ctx)))
}
