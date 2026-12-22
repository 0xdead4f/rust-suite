//! The AI side of the suite: the [`tools`] a model may call, used by the in-app agent ([`chats`], whose
//! answers [`turn`] gets from a [`model`] and whose steps [`trace`] keeps) and served to other programs over [`mcp`]. The user adds to
//! them with [`skills`], [`subagents`] and the servers of [`mcp_client`].

pub mod chats;
pub mod config;
pub mod markdown_text;
pub mod mcp;
pub mod mcp_client;
pub mod model;
pub mod scan;
pub mod skills;
pub mod subagents;
pub mod tools;
pub mod trace;
pub mod turn;

use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::time::Duration;

use tokio::runtime::{Builder, Runtime};

use crate::core::http2_client::{SharedClient, download_client};
use crate::core::os;
use crate::core::settings::settings_file;
use crate::proxy::certificate_authority::write_private;

/// What an MCP client must send as its bearer token.
pub const MCP_TOKEN: &str = "mcp-token";

/// Where connections to models and MCP servers live. Tools block, so they never run on it.
pub(crate) static RUNTIME: LazyLock<Runtime> =
    LazyLock::new(|| Builder::new_multi_thread().worker_threads(2).thread_name("agent").enable_all().build().expect("the system can start threads"));

static CLIENT: LazyLock<Result<SharedClient, String>> = LazyLock::new(|| download_client(Duration::from_secs(20)));

pub(crate) fn client() -> Result<SharedClient, String> {
    CLIENT.clone()
}

/// The agent's files are beside the settings file.
fn private_path(name: &str) -> PathBuf {
    settings_file().unwrap_or_else(|| ".rustsuite/settings.json".into()).with_file_name(name)
}

/// The agent's files where the settings file was moved to a folder that others may use as well.
pub(crate) fn moved_files() -> Vec<PathBuf> {
    if std::env::var_os("RUSTSUITE_SETTINGS").is_none_or(|file| file.is_empty()) {
        return Vec::new();
    }
    let keys = model::providers().into_iter().map(|p| private_path(&model::key_file(&p.id)));
    keys.chain([config::FILE, MCP_TOKEN].map(private_path)).chain([skills::folder(), subagents::folder()]).collect()
}

/// Replace one of these files, which only their owner may read, whole or not at all.
fn write_private_file(name: &str, data: &[u8]) -> io::Result<()> {
    let path = private_path(name);
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let new = path.with_extension(format!("{}.tmp", std::process::id()));
    write_private(&new, data)?;
    os::replace_file(&new, &path)
}

/// Secrets have files of their own, because `Settings` are copied into every project file.
pub fn secret(name: &str) -> Option<String> {
    let text = fs::read_to_string(private_path(name)).ok()?;
    Some(text.trim().to_string()).filter(|t| !t.is_empty())
}

/// Keep a secret; an empty one is forgotten.
pub fn set_secret(name: &str, value: &str) -> io::Result<()> {
    if !value.trim().is_empty() {
        return write_private_file(name, value.trim().as_bytes());
    }
    match os::remove_file(private_path(name)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// The MCP token, made the first time it is asked for.
pub fn mcp_token() -> io::Result<String> {
    if let Some(token) = secret(MCP_TOKEN) {
        return Ok(token);
    }
    let token = crate::core::Bytes::to_hex(&rand::random::<[u8; 32]>());
    set_secret(MCP_TOKEN, &token)?;
    Ok(token)
}

/// `text` cut to `max` bytes, at a character and saying so.
pub fn clip(mut text: String, max: usize) -> String {
    if text.len() > max {
        let left = text.len() - max;
        text.truncate(text.floor_char_boundary(max));
        text.push_str(&format!("\n[{left} more bytes not shown]"));
    }
    text
}
