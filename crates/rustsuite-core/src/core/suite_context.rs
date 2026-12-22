use super::{
    Alert, CopyOnWriteList, Debug, HttpClient, HttpMessage, HttpService, LogEntry, MessageStore, MessageStoreListener, NetworkConfig, PlatformAuth, ProxyProvider, Scope, Settings,
    StoredScope, ToolModule, TrafficLog, UpstreamProxyManager, WebSocketStore,
};
use crate::issues::Issues;
use crate::ui::panic_text;
use indexmap::IndexMap;
use parking_lot::{Mutex, ReentrantMutex, RwLock};
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Weak};

/// Where a "send to" menu delivers a message.
pub trait MessageSink: Send + Sync {
    fn receive(&self, service: Option<&HttpService>, request: Option<&HttpMessage>, response: Option<&HttpMessage>, caption: Option<&str>);

    /// For a tool that makes something of where in the history a message is.
    fn receive_entry(&self, e: &Arc<LogEntry>) {
        self.receive(Some(e.service()), e.request().as_deref(), e.response().as_deref(), None);
    }
}

impl<F> MessageSink for F
where
    F: Fn(Option<&HttpService>, Option<&HttpMessage>, Option<&HttpMessage>, Option<&str>) + Send + Sync,
{
    fn receive(&self, service: Option<&HttpService>, request: Option<&HttpMessage>, response: Option<&HttpMessage>, caption: Option<&str>) {
        self(service, request, response, caption)
    }
}

pub trait AlertListener: Send + Sync {
    fn alert_raised(&self, a: &Arc<Alert>);
}

impl<F: Fn(&Arc<Alert>) + Send + Sync> AlertListener for F {
    fn alert_raised(&self, a: &Arc<Alert>) {
        self(a)
    }
}

pub trait ScopeListener: Send + Sync {
    fn scope_changed(&self);
}

impl<F: Fn() + Send + Sync> ScopeListener for F {
    fn scope_changed(&self) {
        self()
    }
}

pub trait SiteMapListener: Send + Sync {
    fn site_map_changed(&self, e: &Arc<LogEntry>);
    /// The whole history was replaced: rebuild once from `all`.
    fn site_map_reloaded(&self, _all: &[Arc<LogEntry>]) {}
}

impl<F: Fn(&Arc<LogEntry>) + Send + Sync> SiteMapListener for F {
    fn site_map_changed(&self, e: &Arc<LogEntry>) {
        self(e)
    }
}

/// Told the tool's name.
pub type SendListener = dyn Fn(&str) + Send + Sync;

struct Changes(Arc<AtomicI64>);

impl MessageStoreListener for Changes {
    fn entry_added(&self, _e: &Arc<LogEntry>) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
    fn entry_updated(&self, _e: &Arc<LogEntry>) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

/// The services every tool reaches for, and the routes that move a message from one tool to another.
pub struct SuiteContext {
    store: Arc<MessageStore>,
    // Bumped on every change worth saving, so the autosave can skip a write.
    changes: Arc<AtomicI64>,
    ws_store: Arc<WebSocketStore>,
    issues: Arc<Issues>,
    scope: Arc<Scope>,
    settings: Arc<Settings>,
    upstream_proxies: Arc<UpstreamProxyManager>,
    drop_scope: Arc<StoredScope>,
    streaming: Arc<StoredScope>,
    site_map_listeners: CopyOnWriteList<dyn SiteMapListener>,

    /// Reentrant, so a listener may read the alerts.
    alerts: ReentrantMutex<RefCell<Vec<Arc<Alert>>>>,

    sinks: Mutex<IndexMap<String, Arc<dyn MessageSink>>>,
    alert_listeners: CopyOnWriteList<dyn AlertListener>,
    scope_listeners: CopyOnWriteList<dyn ScopeListener>,
    tools: CopyOnWriteList<dyn ToolModule>,

    // `None` for a temporary project.
    project_file: RwLock<Option<PathBuf>>,
    on_project_file: RwLock<Option<Arc<dyn Fn() + Send + Sync>>>,
    // Tells a scope that arrived from a file apart from one the user just added.
    restoring: AtomicBool,
    project_trusted: AtomicBool,

    send_listeners: CopyOnWriteList<SendListener>,
}

impl SuiteContext {
    pub fn new() -> Arc<SuiteContext> {
        Arc::new_cyclic(|me: &Weak<SuiteContext>| {
            // The network globals below follow the context made last.
            let store = Arc::new(MessageStore::new());
            let changes = Arc::new(AtomicI64::new(0));
            store.add_listener(Arc::new(Changes(Arc::clone(&changes))));
            let ws_store = Arc::new(WebSocketStore::new());
            let issues = Arc::new(Issues::new(Arc::clone(&changes)));
            let scope = Arc::new(Scope::new());
            let settings = Arc::new(Settings::new());
            let upstream_proxies = Arc::new(UpstreamProxyManager::new(Arc::clone(&settings)));
            let rules = Arc::downgrade(&upstream_proxies);
            settings.add_listener(Arc::new(move |key: &str| {
                if key == UpstreamProxyManager::KEY
                    && let Some(rules) = rules.upgrade()
                {
                    rules.load();
                }
            }));
            HttpClient::set_proxy_provider(Some(Arc::clone(&upstream_proxies) as Arc<dyn ProxyProvider>));
            NetworkConfig::bind(Some(Arc::clone(&settings)));
            PlatformAuth::bind(Some(Arc::clone(&settings)));
            let drop_scope = StoredScope::new(&settings, Self::DROP_CUSTOM);
            let streaming = StoredScope::new(&settings, "http.streaming.scope");
            // Weak, so a context that is done with can go.
            let gate = me.clone();
            HttpClient::set_gate(Some(Arc::new(move |svc: &HttpService, request: &HttpMessage| gate.upgrade().and_then(|ctx| ctx.drop_reason(svc, Some(request))))));
            let listed = Arc::clone(&streaming);
            NetworkConfig::set_stream_test(Some(Arc::new(move |svc: &HttpService, path: &str| !listed.scope().is_empty() && listed.scope().is_in_scope(svc, path))));
            store.add_listener(Arc::new(TrafficLog::new(Arc::clone(&settings))) as Arc<dyn MessageStoreListener>);
            SuiteContext {
                store,
                changes,
                ws_store,
                issues,
                scope,
                upstream_proxies,
                drop_scope,
                streaming,
                site_map_listeners: CopyOnWriteList::default(),
                settings,
                alerts: ReentrantMutex::new(RefCell::new(Vec::new())),
                sinks: Mutex::default(),
                alert_listeners: CopyOnWriteList::default(),
                scope_listeners: CopyOnWriteList::default(),
                tools: CopyOnWriteList::default(),
                project_file: RwLock::new(None),
                on_project_file: RwLock::new(None),
                restoring: AtomicBool::new(false),
                project_trusted: AtomicBool::new(false),
                send_listeners: CopyOnWriteList::default(),
            }
        })
    }

    pub const DROP_OUT_OF_SCOPE: &'static str = "scope.dropOutOfScope";
    pub const DROP_MODE: &'static str = "scope.outOfScope.mode";
    pub const DROP_CUSTOM: &'static str = "scope.outOfScope.custom";

    pub fn change_stamp(&self) -> i64 {
        self.changes.load(Ordering::SeqCst)
    }

    pub fn touch(&self) {
        self.changes.fetch_add(1, Ordering::SeqCst);
    }

    pub fn store(&self) -> &Arc<MessageStore> {
        &self.store
    }

    pub fn ws_store(&self) -> &Arc<WebSocketStore> {
        &self.ws_store
    }

    /// The findings of the project.
    pub fn issues(&self) -> &Arc<Issues> {
        &self.issues
    }

    /// Write what is still queued and close the files. A project's history and frames share one, so
    /// both are drained before either closes it.
    pub fn close_stores(&self) {
        self.store.drain();
        self.ws_store.drain();
        self.store.close_store();
        self.ws_store.close_store();
    }

    /// Whether there is anything to lose with the project.
    pub fn has_contents(&self) -> bool {
        self.store.size() > 0 || self.tools().iter().any(|t| t.has_contents())
    }

    /// Have every tool do `what`, which `act` does. One that fails is logged, and the rest still go.
    pub fn each_tool(&self, what: &str, act: impl Fn(&dyn ToolModule)) {
        for t in self.tools().iter() {
            if let Err(p) = Debug::catch(|| act(&**t)) {
                Debug::error(&format!("tool '{}' failed to {what}", t.name()), Some(anyhow::anyhow!(panic_text(&*p)).as_ref()));
            }
        }
    }

    pub fn scope(&self) -> &Arc<Scope> {
        &self.scope
    }

    pub fn settings(&self) -> &Arc<Settings> {
        &self.settings
    }

    pub fn drop_scope(&self) -> &Arc<Scope> {
        self.drop_scope.scope()
    }

    pub fn streaming_scope(&self) -> &Arc<Scope> {
        self.streaming.scope()
    }

    /// Call when any scope is edited.
    pub fn save_drop_scope(&self) {
        self.drop_scope.save();
        self.streaming.save();
    }

    /// Why a request is dropped, or `None` when it may be sent.
    pub fn drop_reason(&self, svc: &HttpService, request: Option<&HttpMessage>) -> Option<String> {
        if !self.settings.get_bool(Self::DROP_OUT_OF_SCOPE, false) {
            return None;
        }
        let sc: &Scope = if self.settings.get(Self::DROP_MODE, "suite") == "custom" { self.drop_scope.scope() } else { &self.scope };
        let path = request.map_or_else(|| "/".to_string(), HttpMessage::path);
        if sc.is_in_scope(svc, path.as_str()) { None } else { Some("dropped: out of scope (Settings > Project > Scope)".into()) }
    }

    pub fn upstream_proxies(&self) -> &Arc<UpstreamProxyManager> {
        &self.upstream_proxies
    }

    pub fn tools(&self) -> Arc<Vec<Arc<dyn ToolModule>>> {
        self.tools.snapshot()
    }

    pub fn project_file(&self) -> Option<PathBuf> {
        self.project_file.read().clone()
    }

    pub fn set_project_file(&self, f: Option<PathBuf>) {
        *self.project_file.write() = f;
        let r = self.on_project_file.read().clone();
        if let Some(r) = r {
            r();
        }
    }

    /// Told when the session is bound to another project file, or to none. The last one set wins.
    pub fn on_project_file(&self, r: Arc<dyn Fn() + Send + Sync>) {
        *self.on_project_file.write() = Some(r);
    }

    pub fn restoring(&self) -> bool {
        self.restoring.load(Ordering::SeqCst)
    }

    pub fn set_restoring(&self, b: bool) {
        self.restoring.store(b, Ordering::SeqCst);
    }

    /// Whether the project whose state is being restored may make this machine act, such as open a port.
    pub fn project_trusted(&self) -> bool {
        self.project_trusted.load(Ordering::SeqCst)
    }

    pub fn set_project_trusted(&self, b: bool) {
        self.project_trusted.store(b, Ordering::SeqCst);
    }

    /// A tool entered twice is entered once.
    pub fn register_tool(&self, t: Arc<dyn ToolModule>) {
        self.tools.add_if_absent(t);
    }

    /// A name registered again keeps its place.
    pub fn register_sink(&self, tool_name: &str, sink: Arc<dyn MessageSink>) {
        self.sinks.lock().insert(tool_name.to_string(), sink);
    }

    fn sink(&self, tool_name: &str) -> Option<Arc<dyn MessageSink>> {
        self.sinks.lock().get(tool_name).cloned()
    }

    pub fn sink_names(&self) -> Vec<String> {
        self.sinks.lock().keys().cloned().collect()
    }

    pub fn send_to(&self, tool_name: &str, svc: Option<&HttpService>, req: Option<&HttpMessage>, resp: Option<&HttpMessage>, caption: Option<&str>) {
        self.deliver(tool_name, |s| s.receive(svc, req, resp, caption));
    }

    pub fn send_entry(&self, tool_name: &str, e: &Arc<LogEntry>) {
        self.deliver(tool_name, |s| s.receive_entry(e));
    }

    fn deliver(&self, tool_name: &str, hand_over: impl FnOnce(&dyn MessageSink)) {
        if let Some(s) = self.sink(tool_name) {
            hand_over(&*s);
        }
        for l in self.send_listeners.snapshot().iter() {
            l(tool_name);
        }
    }

    pub fn add_send_listener(&self, l: Arc<SendListener>) {
        self.send_listeners.add(l);
    }

    pub fn record(&self, tool: &str, svc: HttpService, req: impl Into<Option<HttpMessage>>) -> Arc<LogEntry> {
        let e = Arc::new(LogEntry::new(tool, svc, req));
        self.store.add(&e);
        e
    }

    pub fn site_map_changed(&self, e: &Arc<LogEntry>) {
        for l in self.site_map_listeners.snapshot().iter() {
            l.site_map_changed(e);
        }
    }

    pub fn site_map_reloaded(&self, all: &[Arc<LogEntry>]) {
        for l in self.site_map_listeners.snapshot().iter() {
            l.site_map_reloaded(all);
        }
    }

    pub fn add_site_map_listener(&self, l: Arc<dyn SiteMapListener>) {
        self.site_map_listeners.add(l);
    }

    pub fn remove_site_map_listener(&self, l: &Arc<dyn SiteMapListener>) {
        self.site_map_listeners.remove(l);
    }

    /// The same alert as the last one raised is counted on that one.
    pub fn alert(&self, tool: &str, message: &str) {
        let guard = self.alerts.lock();
        let last = guard.borrow().last().cloned();
        let a = match last {
            Some(last) if last.tool == tool && last.message == message => {
                last.repeats.fetch_add(1, Ordering::SeqCst);
                last
            }
            _ => {
                let a = Arc::new(Alert::new(tool, message));
                guard.borrow_mut().push(Arc::clone(&a));
                a
            }
        };
        for l in self.alert_listeners.snapshot().iter() {
            l.alert_raised(&a);
        }
    }

    pub fn alerts(&self) -> Vec<Arc<Alert>> {
        self.alerts.lock().borrow().clone()
    }

    pub fn clear_alerts(&self) {
        self.alerts.lock().borrow_mut().clear();
    }

    pub fn add_alert_listener(&self, l: Arc<dyn AlertListener>) {
        self.alert_listeners.add(l);
    }

    pub fn remove_alert_listener(&self, l: &Arc<dyn AlertListener>) {
        self.alert_listeners.remove(l);
    }

    pub fn scope_changed(&self) {
        self.touch();
        for l in self.scope_listeners.snapshot().iter() {
            l.scope_changed();
        }
    }

    pub fn add_scope_listener(&self, l: Arc<dyn ScopeListener>) {
        self.scope_listeners.add(l);
    }

    pub fn remove_scope_listener(&self, l: &Arc<dyn ScopeListener>) {
        self.scope_listeners.remove(l);
    }
}
