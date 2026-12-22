//! What the hidden browser may reach. The proxy asks here before it sends anything on, so it holds for all a page can
//! make: scripts, frames, workers and WebSockets alike.

use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Weak};

use parking_lot::Mutex;

use super::session::Session;
use crate::core::{HttpMessage, HttpService, SuiteContext};

/// What was kept from one host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Blocked {
    pub host: String,
    /// How many of each kind, such as `script`.
    pub kinds: BTreeMap<&'static str, usize>,
}

impl Blocked {
    pub fn count(&self) -> usize {
        self.kinds.values().sum()
    }
}

/// A request under way, until it is dropped.
pub struct Pass(Arc<AtomicUsize>);

impl Drop for Pass {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

pub struct Gate {
    ctx: Weak<SuiteContext>,
    /// Whether all that is in scope may go; else only the `allowed` addresses.
    scope: bool,
    /// Whether nothing is kept from its pages, in a chat that bypasses permission.
    free: AtomicBool,
    /// Hosts the user lets this chat reach though they are not in scope, or whole addresses.
    allowed: Mutex<HashSet<String>>,
    blocked: Mutex<Vec<Blocked>>,
    under_way: Arc<AtomicUsize>,
    passed: AtomicUsize,
    session: Weak<Session>,
}

impl Gate {
    pub(super) fn new(ctx: Weak<SuiteContext>, scope: bool, session: Weak<Session>) -> Arc<Gate> {
        Arc::new(Gate {
            ctx,
            scope,
            free: AtomicBool::new(false),
            allowed: Mutex::default(),
            blocked: Mutex::default(),
            under_way: Arc::default(),
            passed: AtomicUsize::new(0),
            session,
        })
    }

    pub(super) fn lets(&self, service: &HttpService, target: &str) -> bool {
        let allowed = self.allowed.lock();
        if !self.scope {
            return allowed.contains(&format!("{}{target}", service.url()));
        }
        if self.is_free() {
            return true;
        }
        let path = target.split(['?', '#']).next().unwrap_or_default();
        // Without a scope nothing is in it: what a page asks for could go anywhere.
        let in_scope = |ctx: Arc<SuiteContext>| !ctx.scope().is_empty() && ctx.scope().is_request_in_scope(service, path);
        allowed.contains(&service.host().to_ascii_lowercase()) || self.ctx.upgrade().is_some_and(in_scope)
    }

    /// Let `request` go on, or refuse it.
    pub fn enter(&self, service: &HttpService, request: &HttpMessage) -> Option<Pass> {
        if self.lets(service, &request.request_target()) {
            self.passed.fetch_add(1, Ordering::Relaxed);
            self.under_way.fetch_add(1, Ordering::Relaxed);
            return Some(Pass(self.under_way.clone()));
        }
        // What the browser asks for by itself is no loss to a page.
        if request.header("Sec-Fetch-Site").as_deref() == Some("none") && request.header("Sec-Fetch-Dest").as_deref() == Some("empty") {
            return None;
        }
        {
            let mut blocked = self.blocked.lock();
            let host = service.host().to_ascii_lowercase();
            let at = blocked.iter().position(|b| b.host == host).unwrap_or_else(|| {
                blocked.push(Blocked { host, kinds: BTreeMap::new() });
                blocked.len() - 1
            });
            *blocked[at].kinds.entry(kind(request)).or_default() += 1;
        }
        if let Some(session) = self.session.upgrade() {
            session.tell();
        }
        None
    }

    pub(super) fn allow(&self, what: impl IntoIterator<Item = String>) {
        let what: HashSet<String> = what.into_iter().collect();
        self.blocked.lock().retain(|b| !what.contains(&b.host));
        self.allowed.lock().extend(what);
    }

    pub(super) fn set_free(&self, on: bool) {
        self.free.store(on, Ordering::Relaxed);
        if on {
            self.blocked.lock().clear();
        }
    }

    pub(super) fn is_free(&self) -> bool {
        self.free.load(Ordering::Relaxed)
    }

    pub(super) fn blocked(&self) -> Vec<Blocked> {
        self.blocked.lock().clone()
    }

    pub(super) fn under_way(&self) -> usize {
        self.under_way.load(Ordering::Relaxed)
    }

    pub(super) fn passed(&self) -> usize {
        self.passed.load(Ordering::Relaxed)
    }
}

/// What a request is for. Over plain HTTP the browser says so only in what it accepts.
fn kind(request: &HttpMessage) -> &'static str {
    match request.header("Sec-Fetch-Dest").as_deref() {
        Some("document") => return "page",
        Some("iframe" | "frame") => return "frame",
        Some("script" | "worker" | "sharedworker" | "serviceworker") => return "script",
        Some("style") => return "style sheet",
        Some("image") => return "picture",
        Some("font") => return "font",
        Some(_) => return "request",
        None => {}
    }
    let accepts = request.header("Accept").unwrap_or_default();
    match request.file_extension().to_ascii_lowercase().as_str() {
        _ if accepts.starts_with("text/html") => "page",
        _ if accepts.starts_with("image/") => "picture",
        _ if accepts.starts_with("text/css") => "style sheet",
        "js" | "mjs" => "script",
        "woff" | "woff2" | "ttf" | "otf" => "font",
        _ => "request",
    }
}
