//! UI of the AI side of the suite: the AI Agent tab ([`chat`]) and Settings > AI Agent ([`settings`]), which
//! also runs the MCP server. The logic is `rustsuite_core::agent`'s.

use std::sync::{Arc, Mutex};

use gpui_kit::component::input::{IndentInline, OutdentInline};
use gpui_kit::{App, AppContext as _, InteractiveElement, Window};
use rustsuite_core::agent::chats::Chats;
use rustsuite_core::agent::mcp::{DEFAULT_PORT, McpServer};
use rustsuite_core::agent::{config, mcp_client, mcp_token};
use rustsuite_core::core::{SuiteContext, ToolModule};
use rustsuite_core::ui::{MessageActions, Prefs};
use rustsuite_ui::{Tab, ToolUi};
use serde_json::Value;

mod chat;
mod settings;
mod sink;

const NAME: &str = "agent";
/// Preferences, not `Settings`: those are copied into project files, and opening someone's
/// project must not start a server.
const MCP_ON: &str = "mcp.enabled";
const MCP_PORT: &str = "mcp.port";

pub fn tool(ctx: &Arc<SuiteContext>) -> Box<dyn ToolUi> {
    Box::new(AgentUi(Agent::new(ctx)))
}

/// In the text area in `around`, Tab goes on to the next control, as in any other field of the suite.
fn tab_leaves<E: InteractiveElement>(around: E) -> E {
    around
        .capture_action(|_: &IndentInline, window, cx| {
            cx.stop_propagation();
            window.focus_next(cx);
        })
        .capture_action(|_: &OutdentInline, window, cx| {
            cx.stop_propagation();
            window.focus_prev(cx);
        })
}

struct Agent {
    ctx: Arc<SuiteContext>,
    chats: Arc<Chats>,
    sink: Arc<sink::Sink>,
    /// What is to be scanned.
    scans: Arc<sink::Sink>,
    server: Mutex<Result<Option<McpServer>, String>>,
}

impl Agent {
    fn new(ctx: &Arc<SuiteContext>) -> Arc<Self> {
        Arc::new(Agent { ctx: ctx.clone(), chats: Chats::new(ctx), sink: Arc::default(), scans: Arc::default(), server: Mutex::new(Ok(None)) })
    }

    /// Start, move or stop the MCP server, as the preferences now say.
    fn apply(&self) {
        let mut server = self.server.lock().unwrap();
        // The old one first: it may hold the port.
        *server = Ok(None);
        if !mcp_on() {
            return;
        }
        // With the defaults in place of settings it cannot read, it would offer tools the user has switched off.
        let started = config::reload().and_then(|()| mcp_token()).and_then(|token| McpServer::start(self.ctx.clone(), mcp_port(), token));
        if let Err(e) = &started {
            self.ctx.alert(NAME, &format!("The MCP server could not start on port {}: {e}", mcp_port()));
        }
        *server = started.map(Some).map_err(|e| e.to_string());
    }

    fn status(&self) -> String {
        match &*self.server.lock().unwrap() {
            Ok(Some(server)) => format!("Running at {}", server.url()),
            Ok(None) => "Not running".into(),
            Err(e) => format!("Could not start: {e}"),
        }
    }
}

fn mcp_on() -> bool {
    Prefs::get(MCP_ON).as_deref() == Some("true")
}

fn mcp_port() -> u16 {
    Prefs::get(MCP_PORT).and_then(|p| p.parse().ok()).unwrap_or(DEFAULT_PORT)
}

impl ToolModule for Agent {
    fn name(&self) -> String {
        NAME.into()
    }

    fn init(&self, ctx: &Arc<SuiteContext>) {
        ctx.register_sink(NAME, self.sink.clone());
        ctx.register_sink(MessageActions::SCANNER, self.scans.clone());
        if let Err(e) = config::reload() {
            ctx.alert(NAME, &format!("The agent's settings could not be read, so it starts with the defaults: {e}"));
        }
        mcp_client::apply(ctx);
        self.apply();
    }

    fn save_state(&self) -> Option<Value> {
        self.chats.save()
    }

    fn restore_state(&self, state: Value) {
        self.chats.restore(state);
    }

    fn has_contents(&self) -> bool {
        !self.chats.is_empty()
    }

    fn clear_state(&self) {
        self.chats.clear();
    }

    fn shutdown(&self) {
        self.chats.stop_all();
        mcp_client::stop_all();
        *self.server.lock().unwrap() = Ok(None);
    }
}

struct AgentUi(Arc<Agent>);

impl ToolUi for AgentUi {
    fn module(&self) -> Arc<dyn ToolModule> {
        self.0.clone()
    }

    fn tabs(&mut self, window: &mut Window, cx: &mut App) -> Vec<Tab> {
        settings::register(&self.0, cx);
        let agent = self.0.clone();
        vec![Tab::new(NAME, cx.new(|cx| chat::Chat::new(agent, window, cx)))]
    }
}
