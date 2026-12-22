use super::SuiteContext;
use crate::intruder::LiveIntruder;
use crate::proxy::proxy_server::ProxyServer;
use crate::repeater::LiveRepeater;
use serde_json::Value;
use std::sync::Arc;

/// What every tool implements, without the UI, which the UI crate adds.
pub trait ToolModule: Send + Sync {
    /// Lower-case, as shown on the tab and in "send to" menus.
    fn name(&self) -> String;

    /// Called once every tool is registered.
    fn init(&self, _ctx: &Arc<SuiteContext>) {}

    fn shutdown(&self) {}

    /// The state saved with the project, if there is any.
    fn save_state(&self) -> Option<Value> {
        None
    }

    fn restore_state(&self, _state: Value) {}

    /// Whether the state holds work of the user's: it is not lost unasked with a project that is in no file,
    /// and a copy of a project may leave it out.
    fn has_contents(&self) -> bool {
        false
    }

    /// Another project takes the place of this one, and may have no state for this tool.
    fn clear_state(&self) {}

    /// Of the tool that has it.
    fn proxy_server(&self) -> Option<Arc<ProxyServer>> {
        None
    }

    /// Of the Repeater.
    fn live_repeater(&self) -> Option<Arc<dyn LiveRepeater>> {
        None
    }

    /// Of the Intruder.
    fn live_intruder(&self) -> Option<Arc<dyn LiveIntruder>> {
        None
    }
}
