//! Tabs, settings pages and dialogs of the Proxy tool.

use std::sync::Arc;

use rustsuite_core::core::SuiteContext;
use rustsuite_ui::tool::ToolUi;

mod settings_parts;

pub mod browser_settings_panel;
pub mod browser_setup;
pub mod certificate_actions;
pub mod filter_dialog;
pub mod history_context_menu;
pub mod history_model;
pub mod history_panel;
pub mod icons;
pub mod intercept_panel;
pub mod intercept_rule_dialog;
pub mod intercept_rules_panel;
pub mod listener_dialog;
pub mod listeners_panel;
pub mod match_replace_panel;
pub mod options_panel;
pub mod proxy_tool;
pub mod tls_pass_through_panel;
pub mod upstream_proxy_panel;
pub mod web_sockets_panel;

pub fn tool(ctx: &Arc<SuiteContext>) -> Box<dyn ToolUi> {
    Box::new(proxy_tool::ProxyUi::new(ctx))
}
