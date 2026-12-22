//! The models the agent can use. [`rig_core`] knows the providers, their wire formats and their models;
//! its requests go out over the suite's own HTTP client.

use std::time::Duration;

use futures::TryStreamExt as _;
use http_body_util::{BodyExt as _, Full};
use hyper::body::{Bytes, Incoming};
use hyper::{Request, Response};
use rig_core::DynModel;
use rig_core::catalog::{Catalog, ModelFacts, ModelSpec};
use rig_core::error::ProviderError;
use rig_core::http_client::{BoxedStream, DynHttpClient, Error, HttpClientExt, LazyBody, MultipartForm, Result as Sent, StreamingResponse};
use rig_core::operation::Completion;
use rig_core::providers::anthropic::extension::SERVER_SIDE_FALLBACK_BETA;
use rig_core::providers::anthropic::{self, wire::AnthropicConfig, wire::MaxTokens};
use rig_core::providers::openai::{self, OpenAIConfig, Route};
use rig_core::providers::registry::{ProviderConfig, ProviderId};

use super::config::{self, EFFORTS, Effort, Format, ProviderSettings};
use super::{RUNTIME, client, mcp_client, secret};
use crate::core::http2_client::SharedClient;

const ANTHROPIC: &str = "anthropic";
/// Those Rig can reach whose models call no tools, need a sign-in of their own, or are better added by address (Azure).
const LEFT_OUT: [&str; 6] = ["azure.openai", "chatgpt", "copilot", "hyperbolic", "mira", "perplexity"];
/// Offered first, under names their vendor id does not give.
const NAMES: [(&str, &str); 14] = [
    (ANTHROPIC, "Anthropic"),
    ("openai", "OpenAI"),
    ("gcp.gemini", "Google Gemini"),
    ("openrouter", "OpenRouter"),
    ("ollama", "Ollama (local)"),
    ("llamacpp", "llama.cpp (local)"),
    ("xai", "xAI"),
    ("deepseek", "DeepSeek"),
    ("huggingface", "Hugging Face"),
    ("together", "Together AI"),
    ("zai", "Z.ai"),
    ("minimax", "MiniMax"),
    ("xiaomimimo", "Xiaomi MiMo"),
    ("opencode", "OpenCode Zen"),
];

pub struct Provider {
    /// What comes before the `/` in a model's reference.
    pub id: String,
    pub name: String,
    /// Added by the user.
    pub custom: bool,
    /// Where requests go now.
    pub base_url: String,
    needs_key: bool,
    /// The environment variables a key is also taken from.
    pub envs: Vec<&'static str>,
}

/// Where a provider's key comes from.
#[derive(Debug, PartialEq, Eq)]
pub enum Key {
    Saved,
    Env(&'static str),
    /// The account of `ant auth login`, if there is one.
    SignIn,
    Missing,
    NotNeeded,
}

impl Provider {
    pub fn key(&self) -> Key {
        if secret(&key_file(&self.id)).is_some() {
            Key::Saved
        } else if let Some(name) = self.envs.iter().find(|name| set(name).is_some()) {
            Key::Env(name)
        } else if self.id == ANTHROPIC {
            Key::SignIn
        } else if self.needs_key {
            Key::Missing
        } else {
            Key::NotNeeded
        }
    }

    /// Whether a question can be put to it. To learn of a sign-in a program is started, so this is not for the UI thread.
    pub fn ready(&self) -> bool {
        match self.key() {
            Key::Missing => false,
            Key::SignIn => signed_in().is_some(),
            // Every local server is known, whether or not it is there.
            Key::NotNeeded => config::get().providers.contains_key(&self.id),
            Key::Saved | Key::Env(_) => true,
        }
    }
}

/// The file the key of the provider `id` is kept in, for [`secret`] and [`super::set_secret`].
pub fn key_file(id: &str) -> String {
    format!("{id}-key")
}

/// Whether `id` can name a provider the user adds: it becomes part of a file's name.
pub fn usable_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 40 && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') && ProviderId::catalog(id).is_none()
}

/// Every provider: the known ones, then those the user added.
pub fn providers() -> Vec<Provider> {
    let settings = config::get();
    let mut known: Vec<&str> = Vec::new();
    for id in ProviderId::all() {
        if !LEFT_OUT.contains(&id.vendor()) && !known.contains(&id.vendor()) {
            known.push(id.vendor());
        }
    }
    known.sort_by_key(|v| NAMES.iter().position(|(id, _)| id == v).unwrap_or(NAMES.len()));
    let known = known.into_iter().filter_map(|vendor| {
        let id = ProviderId::catalog(vendor)?;
        let name = NAMES.iter().find(|(id, _)| *id == vendor).map_or_else(|| title(vendor), |(_, name)| (*name).to_string());
        let mut envs = id.api_key_envs();
        if vendor == ANTHROPIC {
            envs.push("ANTHROPIC_AUTH_TOKEN");
        }
        let base_url = addressed(id.config("")?, settings.providers.get(vendor)).base_url().to_string();
        Some(Provider { id: vendor.into(), name, custom: false, base_url, needs_key: id.requires_credential(), envs })
    });
    let added = settings.providers.iter().filter(|(_, p)| p.format.is_some()).map(|(id, p)| Provider {
        id: id.clone(),
        name: p.name.clone().unwrap_or_else(|| id.clone()),
        custom: true,
        base_url: p.base_url.clone().unwrap_or_default(),
        needs_key: false,
        envs: Vec::new(),
    });
    known.chain(added).collect()
}

fn title(vendor: &str) -> String {
    let mut c = vendor.chars();
    c.next().map(|first| first.to_uppercase().chain(c).collect()).unwrap_or_default()
}

pub struct Model {
    /// `provider/model`.
    pub reference: String,
    pub name: String,
}

/// The models of a provider that call tools, and those the user added to it.
pub fn models(provider: &Provider) -> Vec<Model> {
    let settings = config::get();
    let added = settings.providers.get(&provider.id).map(|p| p.models.as_slice()).unwrap_or_default();
    let known = Catalog::builtin().iter().filter(|m| m.provider.vendor() == provider.id && m.tools && !m.deprecated && !added.contains(&m.id));
    let reference = |id: &str| format!("{}/{id}", provider.id);
    added.iter().map(|id| Model { reference: reference(id), name: id.clone() }).chain(known.map(|m| Model { reference: reference(&m.id), name: m.display_name.clone() })).collect()
}

/// What to call the model `reference` names.
pub fn name(reference: &str) -> String {
    spec(reference).map_or_else(|| reference.split_once('/').map_or(reference, |(_, model)| model).to_string(), |m| m.display_name.clone())
}

/// What Rig knows of a model; nothing for one behind an address of the user's own.
pub fn spec(reference: &str) -> Option<&'static ModelSpec> {
    let (vendor, model) = reference.split_once('/')?;
    Catalog::builtin().get(ProviderId::catalog(vendor)?, model).map(|found| found.spec)
}

/// The efforts the model `reference` names can be asked for, all where that is not known, and the one it uses unasked.
pub fn efforts(reference: &str) -> (Vec<Effort>, Option<Effort>) {
    let reasoning = spec(reference).map(|m| &m.reasoning);
    let takes = |effort: &Effort| reasoning.and_then(|r| r.levels()).is_none_or(|levels| levels.contains(effort));
    (EFFORTS.into_iter().filter(takes).collect(), reasoning.and_then(|r| r.default_effort()))
}

/// Ask the provider `id` for the models it has.
pub fn fetch(id: &str) -> Result<Vec<String>, String> {
    let config = configured(id, None)?;
    let http = Http(client()?);
    let list = async {
        match config {
            ProviderConfig::OpenAi(c) => c.connect(http).list_models().await,
            ProviderConfig::Anthropic(c) => c.connect(http).list_models().await,
            ProviderConfig::Gemini(c) => c.connect(http).list_models().await,
        }
    };
    let list = RUNTIME.block_on(async { tokio::time::timeout(Duration::from_secs(60), list).await });
    let list = list.map_err(|_| "The provider did not answer in time.".to_string())?.map_err(|e| explain(&e))?;
    Ok(list.data.into_iter().filter(|m| m.supports_tool_calls != Some(false)).map(|m| m.id).collect())
}

/// Anthropic's format has to name a limit, also for a model whose own is not known.
const UNKNOWN_MODEL: MaxTokens = MaxTokens::Fixed(16_000);

/// The model `reference` names, ready to be asked.
pub(super) fn connect(reference: &str) -> Result<DynModel<Completion>, String> {
    let (vendor, model) = reference.split_once('/').ok_or("No model is chosen.")?;
    let facts = ProviderId::catalog(vendor).map_or_else(ModelFacts::default, |id| Catalog::builtin().facts(id, model));
    Ok(configured(vendor, spec(reference))?.completion_model(model, DynHttpClient::new(Http(client()?)), facts))
}

fn configured(id: &str, model: Option<&ModelSpec>) -> Result<ProviderConfig, String> {
    let settings = config::get();
    let settings = settings.providers.get(id);
    if let Some(ProviderSettings { format: Some(format), base_url, .. }) = settings {
        let key = secret(&key_file(id)).unwrap_or_default();
        let url = base_url.as_deref().unwrap_or_default();
        return Ok(match format {
            Format::OpenAi => {
                let dialect = openai::wire::Dialect::gateway("custom", "", "");
                let config = OpenAIConfig::with_key(&dialect, key).with_base_url(url).with_auth(openai::wire::Auth::OptionalBearer);
                ProviderConfig::OpenAi(config.with_route(Route::Chat))
            }
            Format::Anthropic => {
                let mut config = AnthropicConfig::new(key).with_base_url(url);
                config.dialect.quirks.max_tokens = UNKNOWN_MODEL;
                ProviderConfig::Anthropic(config)
            }
        });
    }
    // Some vendors speak two formats, and their models are known by one of them.
    let provider = model.map(|m| m.provider).or_else(|| ProviderId::catalog(id)).ok_or_else(|| format!("There is no provider called {id}."))?;
    let envs = provider.api_key_envs();
    let saved = secret(&key_file(id)).or_else(|| envs.iter().find_map(|name| set(name)));
    let token = if saved.is_none() && id == ANTHROPIC { set("ANTHROPIC_AUTH_TOKEN").or_else(signed_in) } else { None };
    if saved.is_none() && token.is_none() && provider.requires_credential() {
        return Err(match envs.first() {
            _ if id == ANTHROPIC => "Sign in with \"ant auth login\", set ANTHROPIC_API_KEY, or save an API key in Settings > AI Agent > Models.".into(),
            Some(env) => format!("Save an API key for {id} in Settings > AI Agent > Models, or set {env}."),
            None => format!("Save an API key for {id} in Settings > AI Agent > Models."),
        });
    }
    let bearer = token.is_some();
    let config = provider.config(saved.or(token).unwrap_or_default()).ok_or_else(|| format!("{id} cannot be reached from here."))?;
    Ok(match addressed(config, settings) {
        ProviderConfig::Anthropic(mut c) => {
            if model.is_none() {
                c.dialect.quirks.max_tokens = UNKNOWN_MODEL;
            }
            if bearer {
                c.dialect.quirks.auth = anthropic::wire::Auth::OptionalBearer;
            }
            ProviderConfig::Anthropic(if id == ANTHROPIC { c.with_beta(SERVER_SIDE_FALLBACK_BETA) } else { c })
        }
        config => config,
    })
}

/// `config` at the address the user gave, else the one the environment names.
fn addressed(config: ProviderConfig, settings: Option<&ProviderSettings>) -> ProviderConfig {
    let env = match &config {
        ProviderConfig::OpenAi(c) => c.dialect.base_url_env,
        ProviderConfig::Anthropic(c) => c.dialect.base_url_env,
        ProviderConfig::Gemini(_) => None,
    };
    let given = settings.and_then(|s| s.base_url.clone()).or_else(|| env.and_then(set));
    match (config, given) {
        // Only OpenAI itself has the newer of its two interfaces.
        (ProviderConfig::OpenAi(c), Some(url)) => ProviderConfig::OpenAi(c.with_base_url(url).with_route(Route::Chat)),
        (config, Some(url)) => config.with_base_url(url),
        // Local servers listen on the IPv4 address only, which `localhost` may not resolve to first.
        (config, None) => match config.base_url().strip_prefix("http://localhost:").map(|rest| format!("http://127.0.0.1:{rest}")) {
            Some(url) => config.with_base_url(url),
            None => config,
        },
    }
}

fn set(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}

/// The token of `ant auth login`. Apache Ant has the same name, so the first one found need not be the right one.
fn signed_in() -> Option<String> {
    let path = mcp_client::search_path(&std::env::home_dir().unwrap_or_default());
    let found = async {
        for dir in std::env::split_paths(&path) {
            let mut ant = tokio::process::Command::from(crate::core::os::command(dir.join("ant")));
            let Ok(out) = ant.args(["auth", "print-credentials", "--access-token"]).kill_on_drop(true).output().await else { continue };
            let token = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if out.status.success() && !token.is_empty() {
                return Some(token);
            }
        }
        None
    };
    // It may be waiting for a network that does not answer, and nobody hears Stop meanwhile.
    RUNTIME.block_on(async { tokio::time::timeout(Duration::from_secs(10), found).await }).ok().flatten()
}

/// A provider's failure in its own words, which Rig would show as raw JSON.
pub(super) fn explain(e: &ProviderError) -> String {
    let said = e.provider_response_json().ok().flatten().and_then(|body| {
        let error = if body["error"].is_null() { &body } else { &body["error"] };
        error["message"].as_str().or_else(|| error.as_str()).map(str::to_string)
    });
    match (e.provider_response_status(), said) {
        (Some(status), Some(said)) => format!("The provider answered {status}: {said}"),
        (Some(status), None) => format!("The provider answered {status}."),
        (None, Some(said)) => said,
        (None, None) => causes(e),
    }
}

pub(super) fn causes(e: &dyn std::error::Error) -> String {
    let mut all: Vec<String> = Vec::new();
    for cause in std::iter::successors(Some(e), |e| e.source()).map(ToString::to_string) {
        // Many errors already end in the text of what caused them.
        if all.last().is_none_or(|last| !last.contains(&cause)) {
            all.push(cause);
        }
    }
    all.join(": ")
}

/// The suite's HTTP client as Rig's.
#[derive(Clone)]
struct Http(SharedClient);

impl Http {
    fn open(&self, request: Request<Bytes>) -> impl Future<Output = Sent<Response<Incoming>>> + Send + 'static {
        let sent = self.0.request(request.map(Full::new));
        // A host that cannot be reached, or is not who it says, will not be in a second's time either.
        async move { sent.await.map_err(|e| if e.is_connect() { Error::permanent(e) } else { Error::transient(e) }) }
    }
}

impl HttpClientExt for Http {
    fn send(&self, request: Request<Bytes>) -> impl Future<Output = Sent<Response<LazyBody>>> + Send + 'static {
        let sent = self.open(request);
        async move {
            let (head, body) = sent.await?.into_parts();
            let body: LazyBody = Box::pin(async move { Ok(body.collect().await.map_err(Error::transient)?.to_bytes()) });
            Ok(Response::from_parts(head, body))
        }
    }

    fn send_multipart(&self, _: Request<MultipartForm>) -> impl Future<Output = Sent<Response<LazyBody>>> + Send + 'static {
        std::future::ready(Err(Error::permanent("The agent uploads nothing.")))
    }

    fn send_streaming(&self, request: Request<Bytes>) -> impl Future<Output = Sent<StreamingResponse>> + Send {
        let sent = self.open(request);
        async move {
            let (head, body) = sent.await?.into_parts();
            let body: BoxedStream = Box::pin(body.into_data_stream().map_err(Error::transient));
            Ok(Response::from_parts(head, body))
        }
    }
}
