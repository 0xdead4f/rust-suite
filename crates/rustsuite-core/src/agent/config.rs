//! What the user has set up for the agent, in `~/.rustsuite/agent.json`. It is not in `Settings`, which
//! project files carry: somebody else's project must not name a program to start, a host to send
//! a key to or a tool to allow.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::sync::Arc;

use parking_lot::{Mutex, RwLock};
pub use rig_core::completion::Effort;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::{private_path, write_private_file};

pub const DEFAULT_MODEL: &str = "anthropic/claude-opus-5-5";
pub(super) const FILE: &str = "agent.json";
/// The efforts to choose from.
pub const EFFORTS: [Effort; 5] = [Effort::Low, Effort::Medium, Effort::High, Effort::XHigh, Effort::Max];
const MAX_STEPS: usize = 50;
const AT_ONCE: usize = 4;

/// Whether a tool runs at once, after the user agrees, or not at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Allow,
    Ask,
    Off,
}

/// How a server of the user's own talks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    OpenAi,
    Anthropic,
}

/// What the user changed about a provider, or all there is to know of one they added.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProviderSettings {
    /// Set on a provider the user added.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format: Option<Format>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    /// Model ids beside those Rig knows of.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<String>,
}

/// An MCP server as every client writes one: a `command` to run, or a `url`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Server {
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub disabled: bool,
    /// What another client keeps here, kept.
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// What a new chat starts with, as `provider/model`.
    pub model: String,
    /// What a new chat starts with; `None` leaves it to the model.
    pub effort: Option<Effort>,
    /// The longest answer in tokens; `None` is the model's own limit, up to [`super::turn::MAX_TOKENS`].
    pub max_tokens: Option<u64>,
    /// Requests one question may take before the user has to ask for more.
    pub max_steps: usize,
    /// In place of [`super::turn::ROLE`].
    pub prompt: Option<String>,
    /// In place of [`super::scan::SCAN`].
    pub scan_prompt: Option<String>,
    /// What subagents use, as `provider/model`; `None` is the model of the chat.
    pub subagent_model: Option<String>,
    /// How many subagents of a chat work at the same time.
    pub subagents_at_once: usize,
    pub subagents_off: BTreeSet<String>,
    pub providers: BTreeMap<String, ProviderSettings>,
    /// Where it is not what the tool starts with: Off by its name, any other by [`super::tools::Tool::key`].
    pub tools: BTreeMap<String, Mode>,
    #[serde(rename = "mcpServers")]
    pub servers: BTreeMap<String, Server>,
    pub skills_off: BTreeSet<String>,
    /// Offer the skills of Claude Code as well.
    pub claude_skills: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            model: DEFAULT_MODEL.into(),
            effort: None,
            max_tokens: None,
            max_steps: MAX_STEPS,
            prompt: None,
            scan_prompt: None,
            subagent_model: None,
            subagents_at_once: AT_ONCE,
            subagents_off: BTreeSet::new(),
            providers: BTreeMap::new(),
            tools: BTreeMap::new(),
            servers: BTreeMap::new(),
            skills_off: BTreeSet::new(),
            claude_skills: false,
        }
    }
}

static CONFIG: RwLock<Option<Arc<Config>>> = RwLock::new(None);
/// Held while the file is read or written, so that nobody who only looks at [`CONFIG`] waits for the disk.
static FILE_USED: Mutex<()> = Mutex::new(());

/// The settings now in force: the defaults while the file cannot be read.
pub fn get() -> Arc<Config> {
    if let Some(config) = &*CONFIG.read() {
        return config.clone();
    }
    CONFIG.write().get_or_insert_with(|| Arc::new(read().unwrap_or_default())).clone()
}

/// Read the file afresh. What is in force stays when it cannot be read.
pub fn reload() -> io::Result<()> {
    let _used = FILE_USED.lock();
    let config = read()?;
    *CONFIG.write() = Some(Arc::new(config));
    Ok(())
}

/// Change the settings. The file is read again first, as another window of the suite may have
/// written it, and one that cannot be read is left as it is.
pub fn change(edit: impl FnOnce(&mut Config)) -> io::Result<()> {
    let _used = FILE_USED.lock();
    let mut config = read()?;
    edit(&mut config);
    write_private_file(FILE, &serde_json::to_vec_pretty(&config)?)?;
    *CONFIG.write() = Some(Arc::new(config));
    Ok(())
}

fn read() -> io::Result<Config> {
    let path = private_path(FILE);
    match std::fs::read(&path) {
        Ok(text) => serde_json::from_slice(&text).map_err(|e| io::Error::other(format!("{} is not valid: {e}", path.display()))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Config::default()),
        Err(e) => Err(e),
    }
}
