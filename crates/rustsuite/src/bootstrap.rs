//! The tools, in tab order.

use std::sync::Arc;

use rustsuite_core::core::SuiteContext;
use rustsuite_proxy::proxy_tool::ProxyUi;
use rustsuite_ui::ToolUi;

use crate::frame::suite_frame::ProxyServerFn;

pub struct Registered {
    pub tools: Vec<Box<dyn ToolUi>>,
    pub proxy_server: ProxyServerFn,
}

pub fn register_tools(ctx: &Arc<SuiteContext>) -> Registered {
    let proxy = ProxyUi::new(ctx);
    let core = proxy.core().clone();
    let tools: Vec<Box<dyn ToolUi>> = vec![
        rustsuite_agent::tool(ctx),
        rustsuite_target::tool(ctx),
        Box::new(proxy),
        rustsuite_intruder::tool(ctx),
        rustsuite_repeater::tool(ctx),
        rustsuite_scanner::tool(ctx),
        rustsuite_issue::tool(ctx),
    ];
    Registered { tools, proxy_server: Arc::new(move || core.server()) }
}
