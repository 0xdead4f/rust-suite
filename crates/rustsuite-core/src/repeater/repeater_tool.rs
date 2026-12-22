//! The Repeater's request tabs: their targets, settings, sends, history and saved state. The widgets are the UI's.
//!
//! The UI owns these values and calls them on its own thread. Sends run on threads here and report through a
//! [`RepeaterListener`]; the UI hands each [`RepeaterEvent`] to [`RepeaterTool::handle_unlogged`].

use super::RepeaterSettingsPanel as Keys;
use crate::core::http_client::is_whole;
use crate::core::network_config::os_message;
use crate::core::text::group_thousands;
use crate::core::{Bytes, Debug, HttpClient, HttpClientOptions, HttpClientResult, HttpMessage, HttpMode, HttpService, LogEntry, NetworkConfig, Scope, SuiteContext, on_site};
use crate::ui::truncate;
use parking_lot::{Condvar, Mutex, MutexGuard};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::io::{self, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{SystemTime, UNIX_EPOCH};

pub enum RepeaterEvent {
    Sent(Box<SendOutcome>),
    /// What "Default to HTTP/2" found a tab's server to speak: the tab's id and the mode.
    DefaultMode(u64, HttpMode),
}

/// Called on the worker's thread; the UI posts each event to its own.
pub type RepeaterListener = Arc<dyn Fn(RepeaterEvent) + Send + Sync>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SendRefused {
    /// The UI asks for the target, and sends again if that gave a host.
    NoTarget,
    InvalidPort,
    OutOfScope,
    /// In scope by its path, but a server may read something in it that is not.
    Ambiguous,
    /// A send is under way.
    Busy,
}

/// A change to a tab; what is `None` stays.
#[derive(Clone, Debug, Default)]
pub struct TabEdit {
    pub service: Option<HttpService>,
    pub request: Option<HttpMessage>,
    pub title: Option<String>,
    /// Added below the notes there are.
    pub notes: Option<String>,
    pub close: bool,
}

/// The open Repeater, as the agent drives it. Not for the UI thread, which does what is asked here.
pub trait LiveRepeater: Send + Sync {
    /// Hold it briefly, and not across a call of the others.
    fn model(&self) -> MutexGuard<'_, RepeaterTool>;

    /// Through the tab's own editor, so that undo brings back what the user had. False when there is no such tab.
    fn edit(&self, id: u64, edit: TabEdit) -> bool;

    /// [`RepeaterTab::send_in_scope`] of the tab as it shows. `None` when there is no such tab.
    fn send(&self, id: u64) -> Option<Result<SendWorker, SendRefused>>;

    fn cancel(&self, id: u64);
}

#[derive(Clone)]
pub struct SendWorker(Arc<WorkerState>);

#[derive(Default)]
struct WorkerState {
    cancelled: AtomicBool,
    finished: Mutex<bool>,
    ended: Condvar,
}

impl SendWorker {
    fn new() -> Self {
        SendWorker(Arc::default())
    }

    /// Its result is then dropped.
    pub fn is_cancelled(&self) -> bool {
        self.0.cancelled.load(Ordering::SeqCst)
    }

    /// True once its outcome is reported.
    pub fn is_finished(&self) -> bool {
        *self.0.finished.lock()
    }

    /// Waits until the worker has ended or been cancelled.
    pub fn join(&self) {
        let mut finished = self.0.finished.lock();
        while !*finished && !self.is_cancelled() {
            self.0.ended.wait(&mut finished);
        }
    }

    fn cancel(&self) {
        let _finished = self.0.finished.lock();
        self.0.cancelled.store(true, Ordering::SeqCst);
        self.0.ended.notify_all();
    }

    fn finish(&self) {
        *self.0.finished.lock() = true;
        self.0.ended.notify_all();
    }
}

pub struct SendOutcome {
    /// The id of the tab that sent it.
    pub tab: u64,
    worker: SendWorker,
    svc: HttpService,
    req: HttpMessage,
    /// The result and the milliseconds it took, or a failed worker's message.
    result: Result<(HttpClientResult, i64), String>,
}

impl SendOutcome {
    /// Records a send that worked in the history and the site map. Call it holding no lock: their listeners run
    /// here.
    pub fn log(&self, ctx: &SuiteContext) {
        let Ok((r, ms)) = &self.result else { return };
        let Some(resp) = r.response.as_ref().filter(|_| r.ok()) else { return };
        let entry = Arc::new(LogEntry::new("repeater", self.svc.clone(), self.req.clone()));
        entry.set_response(resp.clone());
        entry.set_remote_ip(r.remote_ip.as_str());
        entry.set_duration_millis(*ms);
        ctx.store().add(&entry);
        ctx.site_map_changed(&entry);
    }
}

/// One send in a tab's history, as it went out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub svc: HttpService,
    pub request: Vec<u8>,
    pub response: Option<HttpMessage>,
    pub status: String,
    pub size: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TargetDialog {
    pub host: String,
    /// Stored only; sends do not use it.
    pub override_sni: bool,
    pub port: String,
    pub https: bool,
}

impl TargetDialog {
    pub const TITLE: &'static str = "Configure target details";
    pub const NOTE: &'static str = "Specify the details of the server to which the request will be sent.";

    /// A port that is the old scheme's default follows.
    pub fn set_https(&mut self, on: bool) {
        self.https = on;
        let p = Bytes::trim(&self.port);
        if p == "80" && on {
            self.port = "443".into();
        } else if p == "443" && !on {
            self.port = "80".into();
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabSettingItem {
    /// Label and key.
    Toggle(&'static str, &'static str),
    Follow,
    StreamTimeout,
    HttpVersion,
}

impl TabSettingItem {
    pub fn label(self) -> &'static str {
        match self {
            TabSettingItem::Toggle(label, _) => label,
            TabSettingItem::Follow => "Follow redirections",
            TabSettingItem::StreamTimeout => "Streaming response timeout",
            TabSettingItem::HttpVersion => "HTTP version",
        }
    }
}

static NEXT_TAB_ID: AtomicU64 = AtomicU64::new(1);

pub struct RepeaterTab {
    id: u64,
    pub title: String,
    pub host: String,
    pub port: String,
    pub ssl: bool,
    /// The UI keeps its edits here.
    pub request: Vec<u8>,
    /// The UI keeps the Notes pane's text here.
    pub notes: String,
    mode: HttpMode,
    override_sni: bool,
    response: HttpMessage,
    status: String,
    length_label: String,
    version_chip: &'static str,
    /// The target and the request of the send under way.
    sending: Option<(HttpService, Vec<u8>)>,
    overrides: HashMap<String, String>,
    history: Vec<Snapshot>,
    history_pos: isize,
    /// What the response of a tab from the project file answers.
    restored: Option<(HttpService, HttpMessage)>,
    worker: Option<SendWorker>,
    opened_empty: bool,
    ctx: Arc<SuiteContext>,
    listener: RepeaterListener,
}

impl RepeaterTab {
    pub const HELP: &'static str = "Edit the request in the left pane and click Send. The response is shown in the right pane.\nUse the arrows to navigate this tab's history and the pencil to edit the target.";
    pub const HELP_TITLE: &'static str = "Repeater";
    pub const SETTINGS_HEAD: &'static str = "Repeater settings for this tab";
    pub const RESTORE_DEFAULTS: &'static str = "Restore global defaults";
    pub const SETTINGS_ITEMS: [TabSettingItem; 12] = [
        TabSettingItem::Toggle("Update Content-Length", Keys::UPDATE_LENGTH),
        TabSettingItem::Toggle("Unpack compressed responses", Keys::UNPACK),
        TabSettingItem::Follow,
        TabSettingItem::Toggle("Process cookies in redirections", Keys::REDIRECT_COOKIES),
        TabSettingItem::Toggle("Enforce protocol choice on cross-domain redirections", Keys::REDIRECT_PROTOCOL),
        TabSettingItem::Toggle("Normalize HTTP/1 line endings", Keys::NORMALISE),
        TabSettingItem::Toggle("Enable HTTP/1 connection reuse", Keys::H1_REUSE),
        TabSettingItem::Toggle("Enable HTTP/2 connection reuse", Keys::H2_REUSE),
        TabSettingItem::Toggle("Strip Connection header over HTTP/2", Keys::STRIP_CONNECTION),
        TabSettingItem::Toggle("Allow HTTP/2 ALPN override", Keys::ALPN_OVERRIDE),
        TabSettingItem::StreamTimeout,
        TabSettingItem::HttpVersion,
    ];
    /// Label and seconds.
    pub const TIMEOUT_CHOICES: [(&'static str, &'static str); 5] = [("30 seconds", "30"), ("1 minute", "60"), ("5 minutes", "300"), ("10 minutes", "600"), ("Never", "0")];
    pub const TIMEOUT_PROMPT: &'static str = "Streaming response timeout in seconds (0 for never)";
    pub const NOTHING_SENT: &'static str = "This tab has not sent anything yet.";
    pub const SAVE_HISTORY: &'static str = "Save entire history";

    /// For an HTTPS target, when "Default to HTTP/2" is on, asks the server on a thread whether it speaks HTTP/2.
    pub fn new(ctx: Arc<SuiteContext>, listener: RepeaterListener, svc: &HttpService, req: &HttpMessage, title: String) -> Self {
        let id = NEXT_TAB_ID.fetch_add(1, Ordering::SeqCst);
        if svc.secure() && ctx.settings().get_bool(NetworkConfig::HTTP2_DEFAULT, true) {
            let (svc, listener) = (svc.clone(), Arc::clone(&listener));
            let ask = thread::Builder::new().name("repeater-http2-default".into()).spawn(move || {
                let mode = NetworkConfig::default_mode(&svc);
                if mode != HttpMode::Http1 {
                    listener(RepeaterEvent::DefaultMode(id, mode));
                }
            });
            if let Err(e) = ask {
                Debug::error("repeater-http2-default", Some(&e));
            }
        }
        RepeaterTab {
            id,
            title,
            host: svc.host().to_string(),
            port: svc.port().to_string(),
            ssl: svc.secure(),
            request: req.raw().to_vec(),
            notes: String::new(),
            mode: HttpMode::Http1,
            override_sni: false,
            response: HttpMessage::default(),
            status: "Ready".into(),
            length_label: String::new(),
            version_chip: "HTTP/1",
            sending: None,
            overrides: HashMap::new(),
            history: Vec::new(),
            history_pos: -1,
            restored: None,
            worker: None,
            opened_empty: req.raw().is_empty(),
            ctx,
            listener,
        }
    }

    /// Unique in the process; events name their tab by it.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Its request editor then starts on "Raw".
    pub fn opened_empty(&self) -> bool {
        self.opened_empty
    }

    /// Empty until a response arrives.
    pub fn response(&self) -> &HttpMessage {
        &self.response
    }

    pub fn status(&self) -> &str {
        &self.status
    }

    /// The size and time beside the status, e.g. "1,234 bytes | 56 millis".
    pub fn length_label(&self) -> &str {
        &self.length_label
    }

    pub fn can_send(&self) -> bool {
        self.sending.is_none()
    }

    pub fn can_cancel(&self) -> bool {
        self.sending.is_some()
    }

    pub fn worker(&self) -> Option<SendWorker> {
        self.worker.clone()
    }

    pub fn mode(&self) -> HttpMode {
        self.mode
    }

    pub fn set_mode(&mut self, mode: HttpMode) {
        self.mode = mode;
        self.version_chip = if matches!(mode, HttpMode::Http2 | HttpMode::Http2IgnoreAlpn) { "HTTP/2" } else { "HTTP/1" };
    }

    /// The protocol set, corrected by a response over HTTP/2.
    pub fn version_chip(&self) -> &'static str {
        self.version_chip
    }

    /// Taken only while the tab is still on HTTP/1 with nothing sent.
    pub fn apply_default_mode(&mut self, mode: HttpMode) {
        if self.mode == HttpMode::Http1 && self.history.is_empty() {
            self.set_mode(mode);
        }
    }

    pub fn override_sni(&self) -> bool {
        self.override_sni
    }

    pub fn target_known(&self) -> bool {
        !Bytes::trim(&self.host).is_empty()
    }

    /// The port shows only when it is not the scheme's default.
    pub fn target_label(&self) -> String {
        let host = Bytes::trim(&self.host);
        let port = Bytes::trim(&self.port);
        if host.is_empty() {
            return "Target: Not specified".into();
        }
        let default_port = if self.ssl { port == "443" } else { port == "80" };
        format!("Target: {}{host}{}", if self.ssl { "https://" } else { "http://" }, if default_port { String::new() } else { format!(":{port}") })
    }

    /// A bad port falls back to the scheme's default.
    pub fn service(&self) -> HttpService {
        let port = Bytes::trim(&self.port).parse::<i32>().unwrap_or(if self.ssl { 443 } else { 80 });
        HttpService::new(Bytes::trim(&self.host), port, self.ssl)
    }

    /// From a URL pasted as a request.
    pub fn use_target(&mut self, target: &HttpService) {
        self.host = target.host().to_string();
        self.port = target.port().to_string();
        self.ssl = target.secure();
    }

    /// With no host yet, the request's own Host header without its port.
    pub fn target_dialog(&self) -> TargetDialog {
        let mut host = Bytes::trim(&self.host).to_string();
        if host.is_empty()
            && let Some(h) = HttpMessage::new(self.request.clone()).header("Host")
        {
            host = without_port(Bytes::trim(&h)).to_string();
        }
        TargetDialog { host, override_sni: self.override_sni, port: self.port.clone(), https: self.ssl }
    }

    pub fn apply_target(&mut self, d: &TargetDialog) {
        self.host = Bytes::trim(&d.host).to_string();
        self.port = Bytes::trim(&d.port).to_string();
        self.ssl = d.https;
        self.override_sni = d.override_sni;
    }

    /// The tab's own override, else the project's value, else the default.
    pub fn setting(&self, key: &str) -> String {
        match self.overrides.get(key) {
            Some(mine) => mine.clone(),
            None => self.ctx.settings().get(key, Keys::default_of(key)),
        }
    }

    pub fn on(&self, key: &str) -> bool {
        self.setting(key) == "true"
    }

    pub fn set_override(&mut self, key: &str, value: &str) {
        self.overrides.insert(key.to_string(), value.to_string());
    }

    pub fn restore_global_defaults(&mut self) {
        self.overrides.clear();
    }

    /// Selected when the current value is not one of [`TIMEOUT_CHOICES`](Self::TIMEOUT_CHOICES).
    pub fn custom_timeout_item(&self) -> (String, bool) {
        let current = self.setting(Keys::STREAM_TIMEOUT);
        if Self::TIMEOUT_CHOICES.iter().any(|(_, s)| *s == current) { ("Custom...".into(), false) } else { (format!("Custom ({current} seconds)..."), true) }
    }

    /// `None` when the dialog was cancelled. Anything but a whole number is reported in the status.
    pub fn set_custom_timeout(&mut self, typed: Option<&str>) {
        let Some(typed) = typed else { return };
        match Bytes::trim(typed).parse::<i32>().ok() {
            Some(n) => self.set_override(Keys::STREAM_TIMEOUT, &n.max(0).to_string()),
            None => self.status = format!("Invalid number of seconds: {}", Bytes::trim(typed)),
        }
    }

    /// Sends on a worker with the settings as they stand; the outcome comes back as [`RepeaterEvent::Sent`].
    pub fn send(&mut self) -> Result<SendWorker, SendRefused> {
        self.send_within(None)
    }

    /// As [`send`](Self::send), for the agent: only what is in scope, redirects included, and never over a send
    /// under way.
    pub fn send_in_scope(&mut self) -> Result<SendWorker, SendRefused> {
        if !self.can_send() {
            return Err(SendRefused::Busy);
        }
        self.send_within(Some(Arc::clone(self.ctx.scope())))
    }

    fn send_within(&mut self, scope: Option<Arc<Scope>>) -> Result<SendWorker, SendRefused> {
        if Bytes::trim(&self.host).is_empty() {
            return Err(SendRefused::NoTarget);
        }
        let Some(port) = Bytes::trim(&self.port).parse::<i32>().ok() else {
            self.status = "Invalid port number".into();
            return Err(SendRefused::InvalidPort);
        };
        let svc = HttpService::new(Bytes::trim(&self.host), port, self.ssl);
        let chosen = self.mode;
        let mut typed = self.request.clone();
        if chosen == HttpMode::Http1 && self.on(Keys::NORMALISE) {
            typed = HttpClient::normalise_line_endings(&typed);
        }
        let mut req = HttpMessage::new(typed);
        let update_length = self.on(Keys::UPDATE_LENGTH);
        if update_length && !req.body().is_empty() {
            req.update_content_length();
        }
        if scope.as_ref().is_some_and(|s| !s.is_message_in_scope(&svc, &req, chosen)) {
            let by_path = scope.is_some_and(|s| s.is_request_in_scope(&svc, &req.path()));
            return Err(if by_path { SendRefused::Ambiguous } else { SendRefused::OutOfScope });
        }
        let mut opt = self.options(update_length, chosen);
        // A site that is in scope as a whole may be sent two requests in one, but not pass them on to another.
        opt.follow_redirects &= scope.is_none() || is_whole(&req);
        opt.redirect_scope = scope.or(opt.redirect_scope);

        self.status = "Waiting".into();
        self.length_label.clear();
        self.sending = Some((svc.clone(), req.raw().to_vec()));
        let worker = SendWorker::new();
        self.worker = Some(worker.clone());
        let (tab, listener, w) = (self.id, Arc::clone(&self.listener), worker.clone());
        let spawned = thread::Builder::new().name("repeater-send".into()).spawn(move || {
            let t0 = now_millis();
            let sent = Debug::catch(|| HttpClient::new().send(&svc, &req, &opt));
            let ms = now_millis() - t0;
            let result = sent.map(|r| (r, ms)).map_err(|panic| {
                Debug::error("repeater request failed", None);
                panic_message(&panic)
            });
            listener(RepeaterEvent::Sent(Box::new(SendOutcome { tab, worker: w.clone(), svc, req, result })));
            w.finish();
        });
        if let Err(e) = spawned {
            Debug::error("repeater request failed", Some(&e));
            self.unanswered(format!("Failed: {}", os_message(&e)));
            worker.finish();
        }
        Ok(worker)
    }

    fn options(&self, update_length: bool, chosen: HttpMode) -> HttpClientOptions {
        let follow = self.setting(Keys::FOLLOW);
        let mut opt = HttpClientOptions::new();
        opt.update_content_length = update_length;
        opt.unpack_gzip = self.on(Keys::UNPACK);
        opt.follow_redirects = follow != "never";
        if follow == "onsite" {
            opt.redirect_filter = Some(Arc::new(on_site));
        } else if follow == "inscope" {
            opt.redirect_scope = Some(Arc::clone(self.ctx.scope()));
        }
        opt.cookies_in_redirects = self.on(Keys::REDIRECT_COOKIES);
        opt.mode_across_hosts = self.on(Keys::REDIRECT_PROTOCOL);
        opt.keep_alive = self.on(Keys::H1_REUSE);
        opt.h2_reuse = self.on(Keys::H2_REUSE);
        opt.h2_strip_connection = self.on(Keys::STRIP_CONNECTION);
        let seconds = Bytes::trim(&self.setting(Keys::STREAM_TIMEOUT)).parse::<i32>().unwrap_or(600);
        opt.stream_timeout_ms = (i64::from(seconds.max(0)) * 1000).min(i64::from(i32::MAX)) as i32;
        opt.mode = if chosen == HttpMode::Http2 && self.on(Keys::ALPN_OVERRIDE) { HttpMode::Http2IgnoreAlpn } else { chosen };
        opt
    }

    /// Gives the latest send up at once; its result is dropped when it arrives.
    pub fn cancel(&mut self) {
        let Some(w) = self.worker.clone() else { return };
        if w.is_finished() || w.is_cancelled() {
            return;
        }
        w.cancel();
        self.unanswered("Failed: cancelled".into());
    }

    /// The send under way brought no response: its history entry says so, and an earlier response no
    /// longer stands beside it.
    fn unanswered(&mut self, status: String) {
        self.response = HttpMessage::default();
        self.length_label.clear();
        self.status = status.clone();
        if let Some((svc, request)) = self.sending.take() {
            self.push_history(Snapshot { svc, request, response: None, status, size: String::new() });
        }
    }

    /// Call on the UI thread. True when the send is still to be logged with [`SendOutcome::log`].
    pub fn apply_outcome(&mut self, outcome: &SendOutcome) -> bool {
        if outcome.worker.is_cancelled() {
            return false;
        }
        let (r, ms) = match &outcome.result {
            Ok(sent) => sent,
            Err(message) => {
                self.unanswered(format!("Failed: {message}"));
                return false;
            }
        };
        let Some(resp) = r.response.clone().filter(|_| r.ok()) else {
            self.unanswered(r.error.clone());
            return false;
        };
        self.sending = None;
        self.response = resp.clone();
        self.version_chip = if resp.start_line().starts_with("HTTP/2") { "HTTP/2" } else { "HTTP/1" };
        let redirects = r.redirects_followed;
        let status = if redirects > 0 { format!("Done (followed {redirects} redirect{})", if redirects == 1 { "" } else { "s" }) } else { "Done".to_string() };
        let size = format!("{} bytes | {} millis", group_thousands(resp.length() as i64), group_thousands(*ms));
        self.status = status.clone();
        self.length_label = size.clone();
        self.push_history(Snapshot { svc: outcome.svc.clone(), request: outcome.req.raw().to_vec(), response: Some(resp), status, size });
        true
    }

    pub fn history(&self) -> &[Snapshot] {
        &self.history
    }

    /// -1 before the first send.
    pub fn history_pos(&self) -> isize {
        self.history_pos
    }

    /// Where the request went that the response on show answers, and that request; the tab may hold another by now. `None`
    /// before the first send.
    pub fn answered(&self) -> Option<(HttpService, HttpMessage)> {
        let sent = usize::try_from(self.history_pos).ok().and_then(|i| self.history.get(i));
        sent.map(|s| (s.svc.clone(), HttpMessage::new(s.request.clone()))).or_else(|| self.restored.clone())
    }

    /// Drops any forward entries.
    fn push_history(&mut self, s: Snapshot) {
        self.history.truncate((self.history_pos + 1) as usize);
        self.history.push(s);
        self.history_pos = self.history.len() as isize - 1;
    }

    /// Moves through the tab's sends.
    pub fn navigate(&mut self, delta: isize) {
        let target = self.history_pos + delta;
        if target < 0 || target >= self.history.len() as isize {
            return;
        }
        self.history_pos = target;
        let s = &self.history[target as usize];
        self.host = s.svc.host().to_string();
        self.port = s.svc.port().to_string();
        self.ssl = s.svc.secure();
        self.request = s.request.clone();
        self.response = s.response.clone().unwrap_or_default();
        self.length_label = s.size.clone();
        self.status = s.status.clone();
    }

    pub fn prev_enabled(&self) -> bool {
        self.history_pos > 0
    }

    pub fn next_enabled(&self) -> bool {
        self.history_pos >= 0 && self.history_pos < self.history.len() as isize - 1
    }

    /// "2/5", or "" before the first send.
    pub fn history_label(&self) -> String {
        if self.history.is_empty() { String::new() } else { format!("{}/{}", self.history_pos + 1, self.history.len()) }
    }

    /// The sends before (`dir` < 0) or after the current one, nearest first, each with its
    /// [`navigate`](Self::navigate) move; one disabled item (`None`) when there are none.
    pub fn history_menu(&self, dir: isize) -> Vec<(Option<isize>, String)> {
        let step = if dir < 0 { -1 } else { 1 };
        let mut out = Vec::new();
        let mut i = self.history_pos + step;
        while i >= 0 && i < self.history.len() as isize {
            let text = Bytes::str(&self.history[i as usize].request);
            let first = match text.find('\n') {
                Some(n) => text[..n].strip_suffix('\r').unwrap_or(&text[..n]),
                None => &text,
            };
            out.push((Some(i - self.history_pos), format!("{}. {}", i + 1, truncate(first, 60))));
            i += step;
        }
        if out.is_empty() {
            out.push((None, format!("No {} requests", if step < 0 { "earlier" } else { "later" })));
        }
        out
    }

    /// `Err` is the message to show.
    pub fn save_entire_history(&self, file: &Path) -> Result<(), String> {
        Self::save_history(&self.history, file)
    }

    /// Works on a copy of the history, for writing off the UI thread.
    pub fn save_history(history: &[Snapshot], file: &Path) -> Result<(), String> {
        let exchanges: Vec<(&[u8], Option<&[u8]>)> = history.iter().map(|h| (h.request.as_slice(), h.response.as_ref().map(HttpMessage::raw))).collect();
        let mut out = std::fs::File::create(file).map_err(|e| {
            let msg = match e.kind() {
                io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied => file.display().to_string(),
                _ => format!("{}: {}", file.display(), os_message(&e)),
            };
            format!("Could not write the file: {msg}")
        })?;
        RepeaterTool::write_history(&exchanges, &mut out).map_err(|e| format!("Could not write the file: {}", os_message(&e)))
    }
}

/// Kept so the tab can be reopened.
struct Closed {
    svc: HttpService,
    request: Vec<u8>,
}

/// One tab as the project file keeps it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RepeaterTabState {
    pub title: Option<String>,
    pub host: Option<String>,
    pub port: i32,
    pub secure: bool,
    pub req: Option<HttpMessage>,
    pub resp: Option<HttpMessage>,
    /// What `resp` answers.
    pub sent: Option<(HttpService, HttpMessage)>,
    pub notes: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabAction {
    Rename,
    Duplicate,
    SendAllInSequence,
    SendAllInParallel,
    Close,
    CloseOthers,
    CloseLeft,
    CloseRight,
    ReopenClosed,
}

impl TabAction {
    pub fn label(self) -> &'static str {
        match self {
            TabAction::Rename => "Rename tab",
            TabAction::Duplicate => "Duplicate tab",
            TabAction::SendAllInSequence => "Send all tabs in sequence (separate connections)",
            TabAction::SendAllInParallel => "Send all tabs in parallel",
            TabAction::Close => "Close tab",
            TabAction::CloseOthers => "Close other tabs",
            TabAction::CloseLeft => "Close tabs to the left",
            TabAction::CloseRight => "Close tabs to the right",
            TabAction::ReopenClosed => "Reopen closed tab",
        }
    }
}

pub struct RepeaterTool {
    ctx: Arc<SuiteContext>,
    listener: RepeaterListener,
    tabs: Vec<RepeaterTab>,
    counter: i32,
    closed: VecDeque<Closed>,
    intro_shown: bool,
}

impl RepeaterTool {
    pub const NAME: &'static str = "repeater";
    pub const INTRO_HIDDEN: &'static str = "repeater.introHidden";
    pub const INTRO: &'static str = "Modify and resend individual requests to test how the server's response changes based on your input.";
    pub const CLOSED_MAX: usize = 20;
    pub const RENAME_PROMPT: &'static str = "Enter the new tab name";
    pub const MENU_ACTIONS: [TabAction; 3] = [TabAction::SendAllInSequence, TabAction::SendAllInParallel, TabAction::ReopenClosed];

    /// The UI registers the "repeater" sink and the settings page.
    pub fn new(ctx: Arc<SuiteContext>, listener: RepeaterListener) -> Self {
        RepeaterTool { ctx, listener, tabs: Vec::new(), counter: 0, closed: VecDeque::new(), intro_shown: false }
    }

    /// Each request, a blank line and its response, with a line of 54 '=' between exchanges.
    pub fn write_history(exchanges: &[(&[u8], Option<&[u8]>)], out: &mut dyn Write) -> io::Result<()> {
        for (i, (request, response)) in exchanges.iter().enumerate() {
            if i > 0 {
                out.write_all(b"\n\n")?;
                out.write_all(format!("{}\n", "=".repeat(54)).as_bytes())?;
            }
            out.write_all(request)?;
            if let Some(response) = response {
                out.write_all(b"\n\n")?;
                out.write_all(response)?;
            }
        }
        Ok(())
    }

    /// An empty strip gets a blank tab. Returns whether the intro page is in front.
    pub fn tabs(&mut self) -> bool {
        let fresh = self.tabs.is_empty() && !self.ctx.settings().get_bool(Self::INTRO_HIDDEN, false);
        if self.tabs.is_empty() {
            self.new_blank_tab();
        }
        self.intro_shown = fresh;
        fresh
    }

    pub fn intro_shown(&self) -> bool {
        self.intro_shown
    }

    /// Opening a tab does this too.
    pub fn close_intro(&mut self) {
        self.intro_shown = false;
    }

    pub fn request_tabs(&self) -> &[RepeaterTab] {
        &self.tabs
    }

    pub fn tab(&self, index: usize) -> &RepeaterTab {
        &self.tabs[index]
    }

    pub fn tab_mut(&mut self, index: usize) -> &mut RepeaterTab {
        &mut self.tabs[index]
    }

    pub fn index_of(&self, id: u64) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }

    /// No target and no request yet.
    pub fn new_blank_tab(&mut self) -> usize {
        self.new_tab(Some(HttpService::new("", 80, false)), Some(HttpMessage::default()), None)
    }

    /// Titled by the caption, else the next number; 127.0.0.1:80 and a plain GET by default. Returns the tab's
    /// index.
    pub fn new_tab(&mut self, svc: Option<HttpService>, req: Option<HttpMessage>, caption: Option<&str>) -> usize {
        let svc = svc.unwrap_or_else(|| HttpService::new("127.0.0.1", 80, false));
        let req = req.unwrap_or_else(|| HttpMessage::new(Bytes::bytes(&format!("GET / HTTP/1.1\r\nHost: {}\r\n\r\n", svc.host()))));
        let title = match caption.filter(|c| !c.trim().is_empty()) {
            Some(c) => c.to_string(),
            None => {
                self.counter += 1;
                self.counter.to_string()
            }
        };
        let tab = RepeaterTab::new(Arc::clone(&self.ctx), Arc::clone(&self.listener), &svc, &req, title);
        self.close_intro();
        self.tabs.push(tab);
        self.tabs.len() - 1
    }

    /// A blank name changes nothing.
    pub fn rename_tab(&mut self, index: usize, name: Option<&str>) {
        if let Some(name) = name.filter(|n| !n.trim().is_empty()) {
            self.tabs[index].title = Bytes::trim(name).to_string();
        }
    }

    /// Only the target and the request are copied.
    pub fn duplicate_tab(&mut self, index: usize) -> usize {
        let t = &self.tabs[index];
        let (svc, req) = (t.service(), HttpMessage::new(t.request.clone()));
        self.new_tab(Some(svc), Some(req), None)
    }

    /// The tab can be reopened.
    fn remove_tab(&mut self, index: usize) {
        let t = self.tabs.remove(index);
        self.closed.push_front(Closed { svc: t.service(), request: t.request });
        self.closed.truncate(Self::CLOSED_MAX);
    }

    /// Never closes the last tab.
    fn close_tabs(&mut self, which: impl Fn(&Self, u64) -> bool) {
        let ids: Vec<u64> = self.tabs.iter().map(|t| t.id).collect();
        for id in ids {
            if which(self, id)
                && self.tabs.len() > 1
                && let Some(i) = self.index_of(id)
            {
                self.remove_tab(i);
            }
        }
    }

    /// Never the last tab.
    pub fn close_tab(&mut self, index: usize) {
        let me = self.tabs[index].id;
        self.close_tabs(|_, id| id == me);
    }

    pub fn close_other_tabs(&mut self, index: usize) {
        let me = self.tabs[index].id;
        self.close_tabs(|_, id| id != me);
    }

    pub fn close_tabs_to_the_left(&mut self, index: usize) {
        let me = self.tabs[index].id;
        self.close_tabs(|t, id| t.index_of(id) < t.index_of(me));
    }

    pub fn close_tabs_to_the_right(&mut self, index: usize) {
        let me = self.tabs[index].id;
        self.close_tabs(|t, id| t.index_of(id) > t.index_of(me));
    }

    pub fn can_reopen(&self) -> bool {
        !self.closed.is_empty()
    }

    /// The most recently closed, as a new numbered tab.
    pub fn reopen_closed(&mut self) -> Option<usize> {
        let c = self.closed.pop_front()?;
        Some(self.new_tab(Some(c.svc), Some(HttpMessage::new(c.request)), None))
    }

    /// Each item with its enabled state; `None` is a separator.
    pub fn tab_menu(&self, index: usize) -> Vec<Option<(TabAction, bool)>> {
        let many = self.tabs.len() > 1;
        vec![
            Some((TabAction::Rename, true)),
            Some((TabAction::Duplicate, true)),
            None,
            Some((TabAction::SendAllInSequence, true)),
            Some((TabAction::SendAllInParallel, true)),
            None,
            Some((TabAction::Close, many)),
            Some((TabAction::CloseOthers, many)),
            Some((TabAction::CloseLeft, index > 0)),
            Some((TabAction::CloseRight, index + 1 < self.tabs.len())),
            Some((TabAction::ReopenClosed, self.can_reopen())),
        ]
    }

    pub fn send(&mut self, index: usize) -> Result<SendWorker, SendRefused> {
        self.tabs[index].send()
    }

    /// The tabs that refused (no target yet) are for the UI to configure and send.
    pub fn send_all_in_parallel(&mut self) -> Vec<(u64, Result<SendWorker, SendRefused>)> {
        self.tabs.iter_mut().map(|t| (t.id, t.send())).collect()
    }

    /// Each tab is sent on the UI thread by `send_on_ui` (given its id, returning its latest worker) and waited
    /// for before the next: a multi-step process, such as logging in and then acting, needs the order.
    pub fn send_all_in_sequence(&self, send_on_ui: impl Fn(u64) -> Option<SendWorker> + Send + 'static) -> Option<JoinHandle<()>> {
        let ids: Vec<u64> = self.tabs.iter().map(|t| t.id).collect();
        let spawned = thread::Builder::new().name("repeater-sequence".into()).spawn(move || {
            for id in ids {
                match Debug::catch(|| send_on_ui(id)) {
                    Ok(Some(worker)) => worker.join(),
                    Ok(None) => {}
                    Err(panic) => Debug::log(&format!("repeater sequence: {}", panic_message(&panic))),
                }
            }
        });
        spawned.map_err(|e| Debug::error("repeater-sequence", Some(&e))).ok()
    }

    /// Returns the outcome still to be logged with [`SendOutcome::log`], for a caller that holds this model
    /// behind a lock. A send whose tab has closed is returned too.
    pub fn handle_unlogged(&mut self, event: RepeaterEvent) -> Option<Box<SendOutcome>> {
        match event {
            RepeaterEvent::Sent(outcome) => match self.tabs.iter_mut().find(|t| t.id == outcome.tab) {
                Some(tab) => tab.apply_outcome(&outcome).then_some(outcome),
                None => (!outcome.worker.is_cancelled()).then_some(outcome),
            },
            RepeaterEvent::DefaultMode(id, mode) => {
                if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) {
                    tab.apply_default_mode(mode);
                }
                None
            }
        }
    }

    /// For another project: no tab of this one is left, open or closed, and its sends are given up.
    pub fn clear(&mut self) {
        self.tabs.iter_mut().for_each(RepeaterTab::cancel);
        self.tabs.clear();
        self.closed.clear();
        self.counter = 0;
        self.new_blank_tab();
    }

    /// `None` without tabs.
    pub fn save_state(&self) -> Option<Vec<RepeaterTabState>> {
        let out: Vec<RepeaterTabState> = self
            .tabs
            .iter()
            .map(|t| RepeaterTabState {
                title: Some(t.title.clone()),
                host: Some(t.host.clone()),
                port: Bytes::trim(&t.port).parse::<i32>().unwrap_or(80),
                secure: t.ssl,
                req: Some(HttpMessage::new(t.request.clone())),
                resp: Some(t.response.clone()),
                sent: t.answered(),
                notes: t.notes.clone(),
            })
            .collect();
        (!out.is_empty()).then_some(out)
    }

    /// Replaces the open tabs, which cannot be reopened; an empty list changes nothing. Numbering carries on
    /// past the restored numeric titles.
    pub fn restore_state(&mut self, state: Vec<RepeaterTabState>) {
        if state.is_empty() {
            return;
        }
        self.tabs.clear();
        for s in state {
            let svc = HttpService::new(s.host.unwrap_or_else(|| "127.0.0.1".into()), s.port, s.secure);
            let i = self.new_tab(Some(svc), Some(s.req.unwrap_or_default()), s.title.as_deref());
            self.tabs[i].notes = s.notes;
            let tab = &mut self.tabs[i];
            tab.restored = s.sent;
            if let Some(resp) = s.resp.filter(|r| !r.raw().is_empty()) {
                // An earlier release did not say what it answers.
                tab.restored = tab.restored.take().or_else(|| Some((tab.service(), HttpMessage::new(tab.request.clone()))));
                tab.response = resp;
            }
        }
        let numbered = self.tabs.iter().filter(|t| !t.title.is_empty() && t.title.bytes().all(|b| b.is_ascii_digit()));
        if let Some(max) = numbered.filter_map(|t| t.title.parse::<i32>().ok()).max() {
            self.counter = self.counter.max(max);
        }
    }
}

fn without_port(host: &str) -> &str {
    match host.rfind(':') {
        Some(c) if c + 1 < host.len() && host[c + 1..].bytes().all(|b| b.is_ascii_digit()) => &host[..c],
        _ => host,
    }
}

fn now_millis() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

/// "null" when the panic has no text.
fn panic_message(panic: &Box<dyn std::any::Any + Send>) -> String {
    panic.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| panic.downcast_ref::<String>().cloned()).unwrap_or_else(|| "null".into())
}
