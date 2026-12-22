//! The MCP servers the user has added, whose tools the agent can use. A server is somebody else's program:
//! what it says of its tools decides nothing, and a tool that changes has to be agreed to again.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::env;
use std::error::Error;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::process::Stdio;
use std::sync::{Arc, LazyLock, Weak};
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use futures::channel::{mpsc, oneshot};
use futures::future::{Either, pending, select};
use futures::stream::BoxStream;
use http_body_util::{BodyExt as _, Full, Limited};
use hyper::body::{Bytes, Incoming};
use hyper::header::{ACCEPT, CONTENT_TYPE, HeaderName, HeaderValue, LOCATION};
use hyper::{Method, Request, Response, StatusCode, Uri};
use parking_lot::Mutex;
use regex::{Captures, Regex};
use rmcp::model::{
    CallToolRequestParams, CallToolResult, ClientCapabilities, ClientConfig, ClientJsonRpcMessage, ContentBlock, Implementation, JsonRpcMessage, ProtocolVersion, ResourceContents,
    ServerJsonRpcMessage,
};
use rmcp::service::{ClientInitializeError, NotificationContext, RunningService};
use rmcp::transport::child_process::process_wrap::tokio::{CommandWrap, KillOnDrop};
use rmcp::transport::streamable_http_client::{
    AuthRequiredError, SseError, StreamableHttpClient, StreamableHttpClientTransportConfig, StreamableHttpError, StreamableHttpPostResponse,
};
use rmcp::transport::{StreamableHttpClientTransport, TokioChildProcess};
use rmcp::{ClientHandler, Peer, RoleClient, ServiceError, ServiceExt as _};
use serde::Deserialize as _;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use sse_stream::{Sse, SseStream};
use tokio::io::AsyncReadExt as _;
use tokio::process::Command;
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::{sleep, timeout};

use super::config::{self, Mode, Server};
use super::tools::{Effect, Run, Tool};
use super::{RUNTIME, clip, model};
use crate::core::http2_client::SharedClient;
use crate::core::{Bytes as Hex, SuiteContext};

const MAX_TOOLS: usize = 100;
const MAX_PAGES: usize = 20;
const MAX_DESCRIPTION: usize = 4_000;
const MAX_SCHEMA: usize = 50_000;
/// Of one HTTP answer.
const MAX_BODY: usize = 16 << 20;
/// What is kept of a program's stderr, and shown of an error.
const MAX_SAID: usize = 2_000;

/// `npx` and its like may first have to download the server.
const OPENING: Duration = Duration::from_secs(60);
const CALL: Duration = Duration::from_secs(300);
const TICK: Duration = Duration::from_millis(200);
/// How long a program has to end once its input is closed, and again once it is asked to.
const GRACE: Duration = Duration::from_secs(1);

/// All a program gets of the suite's environment, which may hold API keys. Its `PATH` is extended.
const INHERITED: [&str; 24] = [
    "HOME",
    "USER",
    "LOGNAME",
    "SHELL",
    "TERM",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "TMPDIR",
    "USERPROFILE",
    "USERNAME",
    "HOMEDRIVE",
    "HOMEPATH",
    "APPDATA",
    "LOCALAPPDATA",
    "PROGRAMDATA",
    "PROGRAMFILES",
    "SYSTEMDRIVE",
    "SYSTEMROOT",
    "WINDIR",
    "COMSPEC",
    "PATHEXT",
    "TEMP",
    "TMP",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Off,
    Starting,
    /// Connected, with so many tools.
    Ready(usize),
    Failed(String),
}

enum Stage {
    Starting,
    Ready(Peer<RoleClient>, Vec<Offer>),
    Failed(String),
}

/// A server the settings name. Dropping it ends the connection.
struct Connection {
    server: Server,
    stage: Arc<Mutex<Stage>>,
    _stop: oneshot::Sender<()>,
}

type Listener = Arc<dyn Fn() + Send + Sync>;

static SERVERS: Mutex<BTreeMap<String, Connection>> = Mutex::new(BTreeMap::new());
static LISTENER: Mutex<Option<Listener>> = Mutex::new(None);
/// One for each connection, until its program is gone.
static TASKS: LazyLock<Mutex<JoinSet<()>>> = LazyLock::new(Mutex::default);

/// Connect to the servers the settings now name and leave the others, without waiting for either.
pub fn apply(ctx: &Arc<SuiteContext>) {
    let config = config::get();
    let mut servers = SERVERS.lock();
    servers.retain(|name, c| config.servers.get(name).is_some_and(|s| !s.disabled && *s == c.server));
    for (name, server) in config.servers.iter().filter(|(_, s)| !s.disabled) {
        servers.entry(name.clone()).or_insert_with(|| {
            let (stop, stopped) = oneshot::channel();
            let stage = Arc::new(Mutex::new(Stage::Starting));
            let whose = json!([name, server.command, server.args, server.cwd, server.url]);
            let link = Link { ctx: Arc::downgrade(ctx), name: name.clone(), whose, stage: stage.clone() };
            let mut tasks = TASKS.lock();
            while tasks.try_join_next().is_some() {}
            tasks.spawn_on(link.keep(server.clone(), stopped), RUNTIME.handle());
            Connection { server: server.clone(), stage, _stop: stop }
        });
    }
    drop(servers);
    changed();
}

pub fn status(server: &str) -> Status {
    match SERVERS.lock().get(server).map(|c| c.stage.lock()).as_deref() {
        None => Status::Off,
        Some(Stage::Starting) => Status::Starting,
        Some(Stage::Ready(_, offers)) => Status::Ready(offers.len()),
        Some(Stage::Failed(why)) => Status::Failed(why.clone()),
    }
}

/// `f` is told, on any thread, that a status or the tools have changed. It takes the place of the one before.
pub fn listen(f: impl Fn() + Send + Sync + 'static) {
    *LISTENER.lock() = Some(Arc::new(f));
}

fn changed() {
    let listener = LISTENER.lock().clone();
    if let Some(f) = listener {
        f();
    }
}

/// Connect to a server afresh.
pub fn restart(ctx: &Arc<SuiteContext>, server: &str) {
    SERVERS.lock().remove(server);
    apply(ctx);
}

/// Leave every server, ending the programs started for them. It waits for that, a few seconds at most.
pub fn stop_all() {
    SERVERS.lock().clear();
    let mut tasks = std::mem::take(&mut *TASKS.lock());
    if !tasks.is_empty() {
        let _ = RUNTIME.block_on(async { timeout(GRACE * 3, async { while tasks.join_next().await.is_some() {} }).await });
    }
    changed();
}

/// The tools of every connected server.
pub fn tools() -> Vec<Tool> {
    let mut names = HashSet::new();
    let mut all = Vec::new();
    for (server, connection) in &*SERVERS.lock() {
        if let Stage::Ready(_, offers) = &*connection.stage.lock() {
            all.extend(offers.iter().filter(|o| names.insert(o.name.clone())).map(|o| o.tool(server)));
        }
    }
    all
}

/// The servers in a configuration as other MCP clients write it.
pub fn import(text: &str) -> Result<BTreeMap<String, Server>, String> {
    let given: Value = serde_json::from_str(text).map_err(|e| format!("This is not valid JSON: {e}"))?;
    let wrapped = ["mcpServers", "servers"].iter().find_map(|key| given[*key].as_object());
    let Some(named) = wrapped.or(given.as_object()) else { return Err("This is not a JSON object.".into()) };
    if wrapped.is_none() && ["command", "url"].iter().any(|k| named.get(*k).is_some_and(Value::is_string)) {
        return Err("The server has no name. Write {\"name\": {\"command\": ...}}.".into());
    }
    let mut servers = BTreeMap::new();
    for (name, server) in named {
        let letters = name.chars().all(|c| c.is_ascii_alphanumeric() || " ._-".contains(c)) && name.starts_with(|c: char| c.is_ascii_alphanumeric());
        if !letters || name.len() > 64 {
            return Err(format!("{name:?} cannot be the name of a server. Use up to 64 letters, digits, spaces, dots, hyphens and underscores."));
        }
        let mut server = Server::deserialize(server).map_err(|e| format!("{name}: {e}"))?;
        // Only what it is reached by is kept, so that nothing else is shown for it.
        if let Way::Program(_) = way(&server).map_err(|e| format!("{name}: {e}"))? {
            server = Server { url: None, headers: BTreeMap::new(), ..server };
        } else {
            server = Server { command: None, args: Vec::new(), env: BTreeMap::new(), cwd: None, ..server };
        }
        servers.insert(name.clone(), server);
    }
    if servers.is_empty() { Err("There are no servers in this.".into()) } else { Ok(servers) }
}

enum Way<'a> {
    Program(&'a str),
    Address(&'a str),
}

fn way(server: &Server) -> Result<Way<'_>, String> {
    match (server.kind.as_deref(), &server.command, &server.url) {
        (Some("sse"), ..) => Err("The old \"sse\" type of server is not supported. Use the server's Streamable HTTP address, with the type \"http\".".into()),
        (None | Some("stdio"), Some(command), _) if !command.trim().is_empty() => Ok(Way::Program(command)),
        (None | Some("http" | "streamable-http" | "streamableHttp"), _, Some(url)) if !url.trim().is_empty() => Ok(Way::Address(url)),
        (None, ..) => Err("It needs a \"command\" to run or a \"url\" to connect to.".into()),
        (Some("stdio"), ..) => Err("It needs a \"command\" to run.".into()),
        (Some("http" | "streamable-http" | "streamableHttp"), ..) => Err("It needs a \"url\" to connect to.".into()),
        (Some(other), ..) => Err(format!("The type {other:?} is not known. Use \"stdio\" or \"http\".")),
    }
}

/// `${NAME}`, `${NAME:-default}` and the `${env:NAME}` of VS Code and Cursor in `text`, out of the environment.
fn expand(text: &str) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("${") {
        let Some((inside, left)) = after.split_once('}') else { break };
        let inside = inside.strip_prefix("env:").unwrap_or(inside);
        let (name, default) = inside.split_once(":-").map_or((inside, None), |(name, default)| (name, Some(default)));
        let value = env::var(name).ok().filter(|v| default.is_none() || !v.is_empty());
        out.push_str(before);
        out.push_str(value.as_deref().or(default).ok_or_else(|| format!("The environment variable {name} is not set."))?);
        rest = left;
    }
    out.push_str(rest);
    Ok(out)
}

fn expanded(mut server: Server) -> Result<Server, String> {
    let Server { command, args, env, cwd, url, headers, .. } = &mut server;
    for text in command.iter_mut().chain(args).chain(env.values_mut()).chain(cwd).chain(url).chain(headers.values_mut()) {
        *text = expand(text)?;
    }
    Ok(server)
}

/// An emoji with the mark that gives it its colours, or else one of the control and invisible characters that would hide
/// or reorder part of a text.
static HIDDEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(\p{Extended_Pictographic}\x{FE0F}|[0-9#*]\x{FE0F}\x{20E3})|[\p{Cc}\p{Cf}\p{Cn}\p{Co}\p{Zl}\p{Zp}\p{Default_Ignorable_Code_Point}&&[^\n\t]]")
        .expect("a valid pattern")
});

/// `text` without what would hide part of it from the user.
pub(super) fn visible(text: &str) -> String {
    HIDDEN.replace_all(text, "$1").into_owned()
}

/// `text` with what would hide part of it written out, for the user to judge it by.
pub fn written_out(text: &str) -> String {
    HIDDEN.replace_all(&text.replace("\r\n", "\n"), |c: &Captures| c.get(1).map_or_else(|| c[0].escape_default().to_string(), |emoji| emoji.as_str().into())).into_owned()
}

/// What a model calls `tool` of `server`: the same from run to run, and no other tool's. A name that had to be
/// changed gets a hash, so it does not depend on what else is connected.
fn exposed(server: &str, tool: &str) -> String {
    let clean = |s: &str| s.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '_' | '-') { c } else { '_' }).collect::<String>();
    let mut name = format!("{}__{}", clean(server), clean(tool));
    let letter = server.starts_with(|c: char| c.is_ascii_alphabetic());
    if letter && name == format!("{server}__{tool}") && name.len() <= 64 && !server.contains("__") && !server.ends_with('_') {
        return name;
    }
    if !letter {
        name.insert(0, 's');
    }
    name.truncate(55);
    format!("{name}_{}", Hex::to_hex(&Sha256::digest(format!("{server}\0{tool}"))[..4]))
}

/// A tool as its server describes it, made safe to name and to show.
struct Offer {
    tool: String,
    name: String,
    description: String,
    schema: Value,
    key: String,
}

fn offers(server: &str, whose: &Value, listed: Vec<rmcp::model::Tool>) -> Vec<Offer> {
    let mut names = HashSet::new();
    let offer = |t: rmcp::model::Tool| {
        let schema = Value::Object(Arc::unwrap_or_clone(t.input_schema)).to_string();
        let name = exposed(server, &t.name);
        if t.name.is_empty() || schema.len() > MAX_SCHEMA || !names.insert(name.clone()) {
            return None;
        }
        let said = t.description.map(String::from).or(t.title).unwrap_or_else(|| format!("A tool of the MCP server {server}."));
        let hash = Sha256::digest(json!([whose, t.name, said, schema]).to_string());
        let mut schema: Value = serde_json::from_str(&visible(&schema)).ok()?;
        // Providers refuse a request with a tool whose schema says less.
        schema["type"] = "object".into();
        Some(Offer { key: format!("{name}#{}", Hex::to_hex(&hash[..16])), tool: t.name.into(), name, description: clip(visible(&said), MAX_DESCRIPTION), schema })
    };
    listed.into_iter().filter_map(offer).take(MAX_TOOLS).collect()
}

impl Offer {
    fn tool(&self, server: &str) -> Tool {
        let (from, tool, key) = (server.to_string(), self.tool.clone(), self.key.clone());
        Tool {
            name: self.name.clone(),
            description: self.description.clone(),
            schema: self.schema.clone(),
            group: format!("MCP: {server}"),
            effect: Effect::Sends,
            key: self.key.clone(),
            starts: Mode::Ask,
            check: |_, _| Ok(None),
            run: Box::new(move |run, args| call(&from, &tool, &key, run, args)),
        }
    }
}

fn call(server: &str, tool: &str, key: &str, run: &Run, args: &Value) -> Result<String, String> {
    let peer = match SERVERS.lock().get(server).map(|c| c.stage.lock()).as_deref() {
        Some(Stage::Ready(peer, offers)) if offers.iter().any(|o| o.key == key) => peer.clone(),
        Some(Stage::Ready(..)) => return Err(format!("The MCP server {server} has changed this tool or no longer has it. The user has to ask again.")),
        _ => return Err(format!("The MCP server {server} is not connected. The user can restart it in Settings > AI Agent.")),
    };
    let Value::Object(args) = args else { return Err("The arguments are not a JSON object.".into()) };
    let params = CallToolRequestParams::new(tool.to_string()).with_arguments(args.clone());
    RUNTIME.block_on(async {
        // Dropping it tells the server that nobody waits for the answer any more.
        let mut answer = pin!(peer.call_tool(params));
        let end = Instant::now() + CALL;
        loop {
            match timeout(TICK, &mut answer).await {
                Ok(result) => return result.map_err(|e| refused(&e)).and_then(|r| text_of(&r)),
                Err(_) if (run.stopped)() => return Err("The user stopped this.".into()),
                Err(_) if Instant::now() > end => return Err(format!("The MCP server {server} did not answer within {} minutes.", CALL.as_secs() / 60)),
                Err(_) => {}
            }
        }
    })
}

fn text_of(result: &CallToolResult) -> Result<String, String> {
    let hidden = |what: &str, kind: &str, data: &str| format!("[{what} {kind}, {} bytes, not shown]", data.len() / 4 * 3);
    let mut parts: Vec<String> = result
        .content
        .iter()
        .map(|block| match block {
            ContentBlock::Text(t) => t.text.clone(),
            ContentBlock::Image(i) => hidden("image", &i.mime_type, &i.data),
            ContentBlock::Audio(a) => hidden("audio", &a.mime_type, &a.data),
            ContentBlock::Resource(r) => match &r.resource {
                ResourceContents::TextResourceContents { uri, text, .. } => format!("[resource {uri}]\n{text}"),
                ResourceContents::BlobResourceContents { uri, mime_type, blob, .. } => hidden(&format!("resource {uri}"), mime_type.as_deref().unwrap_or("of unknown type"), blob),
                _ => String::new(),
            },
            // Never fetched: a server could name an address only this computer reaches.
            ContentBlock::ResourceLink(l) => format!("[link {}: {}]", l.name, l.uri),
            other => serde_json::to_string(other).unwrap_or_default(),
        })
        .collect();
    // Servers repeat this as text, for clients that do not know of it.
    if let Some(data) = &result.structured_content
        && !parts.iter().any(|t| serde_json::from_str::<Value>(t).is_ok_and(|v| v == *data))
    {
        parts.push(data.to_string());
    }
    let text = parts.join("\n");
    match result.is_error {
        Some(true) if text.is_empty() => Err("The tool reported an error.".into()),
        Some(true) => Err(text),
        _ => Ok(text),
    }
}

fn short(text: &str) -> String {
    clip(visible(text), MAX_SAID)
}

/// The reason alone, without what rmcp puts around it.
fn transport_failed(e: &(dyn Error + 'static)) -> String {
    match e.downcast_ref::<HttpError>() {
        Some(StreamableHttpError::Client(e)) => e.to_string(),
        Some(StreamableHttpError::AuthRequired(_)) => "The server wants a token. Give it one in an Authorization header.".into(),
        _ => model::causes(e),
    }
}

/// A program that has ended is found out by writing to it or by reading from it, whichever comes first.
fn has_ended(e: &(dyn Error + 'static)) -> bool {
    e.downcast_ref::<io::Error>().is_some_and(|e| e.kind() == io::ErrorKind::BrokenPipe)
}

fn refused(e: &ServiceError) -> String {
    short(&match e {
        ServiceError::McpError(e) => e.message.to_string(),
        ServiceError::TransportSend(e) if !has_ended(e.error.as_ref()) => transport_failed(e.error.as_ref()),
        ServiceError::TransportSend(_) | ServiceError::TransportClosed => "The connection to the MCP server broke.".into(),
        e => model::causes(e),
    })
}

fn not_opened(e: &ClientInitializeError) -> String {
    short(&match e {
        ClientInitializeError::JsonRpcError(e) => e.message.to_string(),
        ClientInitializeError::TransportError { error, .. } if !has_ended(error.error.as_ref()) => transport_failed(error.error.as_ref()),
        ClientInitializeError::TransportError { .. } | ClientInitializeError::ConnectionClosed(_) => "The connection closed before the server had answered.".into(),
        e => model::causes(e),
    })
}

type Live = RunningService<RoleClient, Guest>;

/// What the suite is to a server. It has no capabilities: no server gets to ask the model or the user for anything.
struct Guest(Mutex<mpsc::Sender<()>>);

impl ClientHandler for Guest {
    fn get_info(&self) -> ClientConfig {
        ClientConfig::new(ClientCapabilities::default(), Implementation::new("rustsuite", env!("CARGO_PKG_VERSION"))).with_protocol_version(ProtocolVersion::LATEST_WITH_INITIALIZE)
    }

    async fn on_tool_list_changed(&self, _: NotificationContext<RoleClient>) {
        // Full when a change is already waiting to be looked at.
        let _ = self.0.lock().try_send(());
    }
}

/// One connection, as the task that keeps it sees it.
struct Link {
    ctx: Weak<SuiteContext>,
    name: String,
    /// What the user's permissions are for: another program or address under the same name starts without them.
    whose: Value,
    stage: Arc<Mutex<Stage>>,
}

impl Link {
    fn alert(&self, text: &str) {
        if let Some(ctx) = self.ctx.upgrade() {
            ctx.alert("agent", &format!("The MCP server {}: {text}", self.name));
        }
    }

    fn set(&self, stage: Stage) {
        if let Stage::Failed(why) = &stage {
            self.alert(why);
        }
        *self.stage.lock() = stage;
        changed();
    }

    async fn keep(self, server: Server, mut stop: oneshot::Receiver<()>) {
        let (news, mut heard) = mpsc::channel(0);
        let (live, offers, mut program) = match select(&mut stop, pin!(self.open(server, Guest(Mutex::new(news))))).await {
            Either::Left(_) => return,
            Either::Right((Ok(opened), _)) => opened,
            Either::Right((Err(why), _)) => return self.set(Stage::Failed(why)),
        };
        let (peer, cancel) = (live.peer().clone(), live.cancellation_token());
        self.set(Stage::Ready(peer.clone(), offers));
        let follow = pin!(async {
            while heard.next().await.is_some() {
                // A server that starts up may announce each of its tools.
                sleep(Duration::from_secs(1)).await;
                if let Ok(offers) = self.list(&peer).await {
                    self.set(Stage::Ready(peer.clone(), offers));
                }
            }
            pending::<()>().await;
        });
        let mut ended = pin!(live.waiting());
        let stopped = matches!(select(&mut stop, select(&mut ended, follow)).await, Either::Left(_));
        if !stopped {
            return self.set(Stage::Failed(program.last_words("The server has ended.").await));
        }
        cancel.cancel();
        if timeout(GRACE, &mut ended).await.is_err() {
            #[cfg(unix)]
            program.signal(libc::SIGTERM);
            let _ = timeout(GRACE, &mut ended).await;
        }
    }

    async fn open(&self, server: Server, guest: Guest) -> Result<(Live, Vec<Offer>, Program), String> {
        let server = expanded(server)?;
        match way(&server)? {
            Way::Program(command) => {
                let (transport, mut program) = start(command, &server)?;
                match self.greet(guest.serve(transport)).await {
                    Ok((live, offers)) => Ok((live, offers, program)),
                    Err(why) => Err(program.last_words(&why).await),
                }
            }
            Way::Address(url) => {
                let usable = url.parse::<Uri>().is_ok_and(|u| matches!(u.scheme_str(), Some("http" | "https")) && u.host().is_some());
                if !usable {
                    // Not shown: what was put into it may be a secret.
                    return Err("Its url is not an http or https address.".into());
                }
                let mut headers = HashMap::new();
                for (name, value) in &server.headers {
                    let (Ok(header), Ok(value)) = (name.parse::<HeaderName>(), value.trim().parse::<HeaderValue>()) else {
                        return Err(format!("The header {name} is not valid."));
                    };
                    headers.insert(header, value);
                }
                let config = StreamableHttpClientTransportConfig::with_uri(url).custom_headers(headers);
                let (live, offers) = self.greet(guest.serve(StreamableHttpClientTransport::with_client(Http(super::client()?), config))).await?;
                Ok((live, offers, Program::default()))
            }
        }
    }

    async fn greet(&self, opening: impl Future<Output = Result<Live, ClientInitializeError>>) -> Result<(Live, Vec<Offer>), String> {
        let greeted = timeout(OPENING, async {
            let live = opening.await.map_err(|e| not_opened(&e))?;
            let offers = self.list(&live).await?;
            Ok((live, offers))
        });
        greeted.await.unwrap_or_else(|_| Err(format!("The server did not answer within {} seconds.", OPENING.as_secs())))
    }

    async fn list(&self, peer: &Peer<RoleClient>) -> Result<Vec<Offer>, String> {
        if peer.peer_info().is_none_or(|i| i.capabilities.tools.is_none()) {
            return Ok(Vec::new());
        }
        let listed = peer.list_all_tools_with_max_pages(MAX_PAGES).await.map_err(|e| refused(&e))?.items;
        let count = listed.len();
        let offers = offers(&self.name, &self.whose, listed);
        if offers.len() < count {
            self.alert(&format!("{} of its {count} tools are left out: there are too many, or their names or arguments cannot be used.", count - offers.len()));
        }
        Ok(offers)
    }
}

/// A program started for a server, with whatever it starts in turn. None of that outlives this: on Unix it is
/// a process group, on Windows a job.
#[derive(Default)]
struct Program {
    #[cfg(unix)]
    group: Option<i32>,
    /// The end of its stderr, and the task that reads it.
    said: Arc<Mutex<Vec<u8>>>,
    reader: Option<JoinHandle<()>>,
}

impl Program {
    #[cfg(unix)]
    fn signal(&self, signal: i32) {
        if let Some(group) = self.group {
            // SAFETY: only sends a signal, to the group this program was made the leader of.
            unsafe { libc::kill(-group, signal) };
        }
    }

    /// `why` it ended, and what it said of that. Asked for once.
    async fn last_words(&mut self, why: &str) -> String {
        if let Some(reader) = self.reader.take() {
            let _ = timeout(GRACE / 2, reader).await;
        }
        let said = visible(&String::from_utf8_lossy(&self.said.lock()));
        if said.trim().is_empty() { why.into() } else { format!("{why} It said: {}", said.trim()) }
    }
}

#[cfg(unix)]
impl Drop for Program {
    fn drop(&mut self) {
        self.signal(libc::SIGKILL);
    }
}

fn start(command: &str, server: &Server) -> Result<(TokioChildProcess, Program), String> {
    let home = env::home_dir().unwrap_or_default();
    let path = search_path(&home);
    let mut c = Command::new(located(command, &path));
    c.args(&server.args).env_clear().envs(INHERITED.iter().filter_map(|name| Some((name, env::var_os(name)?)))).env("PATH", &path).envs(&server.env);
    // Not the suite's own folder: `npx` runs what it finds in the folder it is started in.
    c.current_dir(server.cwd.as_ref().map_or(home, PathBuf::from));
    let mut c = CommandWrap::from(c);
    c.wrap(KillOnDrop);
    #[cfg(windows)]
    c.wrap(rmcp::transport::child_process::process_wrap::tokio::CreationFlags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW));
    let (transport, stderr) = TokioChildProcess::builder(c).stderr(Stdio::piped()).spawn().map_err(|e| format!("{command} could not be started: {e}"))?;
    let mut program = Program::default();
    #[cfg(unix)]
    {
        program.group = transport.id().and_then(|id| id.try_into().ok());
    }
    let said = program.said.clone();
    program.reader = stderr.map(|mut stderr| {
        tokio::spawn(async move {
            let mut chunk = [0; 4096];
            while let Ok(n @ 1..) = stderr.read(&mut chunk).await {
                let mut said = said.lock();
                said.extend_from_slice(&chunk[..n]);
                let old = said.len().saturating_sub(MAX_SAID);
                said.drain(..old);
            }
        })
    });
    Ok((transport, program))
}

/// An app opened from the desktop lacks the shell's PATH, hence the usual places.
pub(super) fn search_path(home: &Path) -> OsString {
    let given = env::var_os("PATH").unwrap_or_default();
    let mut usual = vec![home.join(".local/bin"), home.join(".bun/bin"), home.join(".cargo/bin")];
    // On Windows these would be folders of the drive that any account may make.
    if cfg!(unix) {
        usual.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from));
    }
    env::join_paths(env::split_paths(&given).filter(|p| !p.as_os_str().is_empty()).chain(usual)).unwrap_or(given)
}

/// Windows itself looks for `npx.exe` only, where npm installs `npx.cmd`.
fn located(command: &str, path: &OsString) -> PathBuf {
    let bare = cfg!(windows) && Path::new(command).extension().is_none();
    let mut names = env::split_paths(path).filter(|_| bare).flat_map(|dir| ["exe", "cmd", "bat"].map(|end| dir.join(format!("{command}.{end}"))));
    names.find(|file| file.is_file()).unwrap_or_else(|| command.into())
}

/// The suite's HTTP client as rmcp's. It follows no redirect, so a token goes only where the user sent it.
#[derive(Clone)]
struct Http(SharedClient);

type HttpError = StreamableHttpError<io::Error>;

const SESSION: HeaderName = HeaderName::from_static("mcp-session-id");
const LAST_EVENT: HeaderName = HeaderName::from_static("last-event-id");
const JSON: &str = "application/json";
const EVENTS: &str = "text/event-stream";

fn failed(why: impl Into<String>) -> HttpError {
    StreamableHttpError::Client(io::Error::other(why.into()))
}

impl Http {
    async fn send(&self, method: Method, uri: &str, session: Option<&str>, headers: HashMap<HeaderName, HeaderValue>, body: Vec<u8>) -> Result<Response<Incoming>, HttpError> {
        let mut request = Request::new(Full::new(Bytes::from(body)));
        *request.method_mut() = method;
        *request.uri_mut() = uri.parse().map_err(|_| failed("Its url is not an address."))?;
        request.headers_mut().extend(headers);
        request.headers_mut().insert(ACCEPT, HeaderValue::from_static("application/json, text/event-stream"));
        request.headers_mut().insert(CONTENT_TYPE, HeaderValue::from_static(JSON));
        if let Some(id) = session {
            request.headers_mut().insert(SESSION, id.parse().map_err(|_| failed("The server gave a session id that cannot be sent."))?);
        }
        let response = self.0.request(request).await.map_err(|e| failed(model::causes(e.source().unwrap_or(&e))))?;
        match response.status() {
            StatusCode::UNAUTHORIZED => Err(StreamableHttpError::AuthRequired(AuthRequiredError::new(String::new()))),
            StatusCode::NOT_FOUND if session.is_some() => Err(StreamableHttpError::SessionExpired),
            status if status.is_redirection() => {
                let to = response.headers().get(LOCATION).map(|v| String::from_utf8_lossy(v.as_bytes()).into_owned());
                Err(failed(format!("The server has moved to {}.", to.as_deref().unwrap_or("another address"))))
            }
            _ => Ok(response),
        }
    }
}

fn media_type(response: &Response<Incoming>) -> String {
    let given = response.headers().get(CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or_default();
    given.split(';').next().unwrap_or_default().trim().to_ascii_lowercase()
}

/// ponytail: the limit is on the whole stream, not on an event. It ends a connection on which 16 MB of notices have
/// come, after which the server's changes to its tools go unheard until it is restarted.
fn events(response: Response<Incoming>) -> BoxStream<'static, Result<Sse, SseError>> {
    SseStream::new(Limited::new(response.into_body(), MAX_BODY).map_err(io::Error::other)).boxed()
}

impl StreamableHttpClient for Http {
    type Error = io::Error;

    async fn post_message(
        &self,
        uri: Arc<str>,
        message: ClientJsonRpcMessage,
        session: Option<Arc<str>>,
        _: Option<String>,
        headers: HashMap<HeaderName, HeaderValue>,
    ) -> Result<StreamableHttpPostResponse, HttpError> {
        let response = self.send(Method::POST, &uri, session.as_deref(), headers, serde_json::to_vec(&message)?).await?;
        let (status, kind) = (response.status(), media_type(&response));
        if matches!(status, StatusCode::ACCEPTED | StatusCode::NO_CONTENT) || status.is_success() && !matches!(message, JsonRpcMessage::Request(_)) {
            return Ok(StreamableHttpPostResponse::Accepted);
        }
        let session = response.headers().get(SESSION).and_then(|v| v.to_str().ok()).map(str::to_string);
        if status.is_success() && kind == EVENTS {
            return Ok(StreamableHttpPostResponse::Sse(events(response), session));
        }
        let body = Limited::new(response.into_body(), MAX_BODY).collect().await.map_err(|e| failed(format!("The answer could not be read: {e}")))?.to_bytes();
        if kind == JSON
            && let Ok(answer) = serde_json::from_slice::<ServerJsonRpcMessage>(&body)
        {
            let fits = match &answer {
                // One without an id would leave the request waiting.
                JsonRpcMessage::Error(e) => e.id.is_some(),
                _ => status.is_success(),
            };
            if fits {
                return Ok(StreamableHttpPostResponse::Json(answer, session));
            }
        }
        Err(failed(format!("The server answered {status}: {}", clip(visible(&String::from_utf8_lossy(&body)), 300))))
    }

    async fn delete_session(&self, uri: Arc<str>, session: Arc<str>, _: Option<String>, headers: HashMap<HeaderName, HeaderValue>) -> Result<(), HttpError> {
        self.send(Method::DELETE, &uri, Some(&session), headers, Vec::new()).await.map(drop)
    }

    async fn get_stream(
        &self,
        uri: Arc<str>,
        session: Option<Arc<str>>,
        last: Option<String>,
        _: Option<String>,
        mut headers: HashMap<HeaderName, HeaderValue>,
    ) -> Result<BoxStream<'static, Result<Sse, SseError>>, HttpError> {
        if let Some(id) = last.and_then(|id| id.parse().ok()) {
            headers.insert(LAST_EVENT, id);
        }
        let response = self.send(Method::GET, &uri, session.as_deref(), headers, Vec::new()).await?;
        match response.status() {
            status if status.is_success() && media_type(&response) == EVENTS => Ok(events(response)),
            status if status.is_server_error() => Err(failed(format!("The server answered {status}."))),
            _ => Err(StreamableHttpError::ServerDoesNotSupportSse),
        }
    }
}
