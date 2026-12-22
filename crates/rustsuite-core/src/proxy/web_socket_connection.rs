//! One upgraded WebSocket connection: relays its frames both ways, records them, and can hold or inject them.

use std::fmt;
use std::io::{self, Read, Write};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

use parking_lot::{Mutex, RwLock};

use super::{MatchReplaceRule, WebSocketFrame, WsInterceptor};
use crate::core::{Debug, HttpService, SuiteContext, WebSocketMessage, WsDirection, WsOp};

static IDS: AtomicI32 = AtomicI32::new(0);
static LIVE: RwLock<Vec<Arc<WebSocketConnection>>> = RwLock::new(Vec::new());
static LIVE_LISTENERS: RwLock<Vec<Arc<dyn Fn() + Send + Sync>>> = RwLock::new(Vec::new());
static INTERCEPTING: AtomicBool = AtomicBool::new(false);
static INTERCEPT_CLIENT_TO_SERVER: AtomicBool = AtomicBool::new(true);
static INTERCEPT_SERVER_TO_CLIENT: AtomicBool = AtomicBool::new(true);
static INTERCEPT_IN_SCOPE_ONLY: AtomicBool = AtomicBool::new(false);
static INTERCEPTOR: RwLock<Option<Arc<dyn WsInterceptor>>> = RwLock::new(None);

pub struct WebSocketConnection {
    pub id: i32,
    pub service: Option<HttpService>,
    /// The path it was opened with.
    pub path: String,
    ctx: Arc<SuiteContext>,
    /// Frames unmasked.
    client_out: Mutex<Box<dyn Write + Send>>,
    /// Frames masked.
    server_out: Mutex<Box<dyn Write + Send>>,
    rules: Option<Arc<RwLock<Vec<MatchReplaceRule>>>>,
    open: AtomicBool,
}

/// Sets `open` false however a pump ends.
struct Ending<'a>(&'a AtomicBool);

impl Drop for Ending<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

impl WebSocketConnection {
    pub fn intercepting() -> bool {
        INTERCEPTING.load(Ordering::SeqCst)
    }

    pub fn set_intercepting(on: bool) {
        INTERCEPTING.store(on, Ordering::SeqCst);
    }

    pub fn intercept_client_to_server() -> bool {
        INTERCEPT_CLIENT_TO_SERVER.load(Ordering::SeqCst)
    }

    pub fn set_intercept_client_to_server(on: bool) {
        INTERCEPT_CLIENT_TO_SERVER.store(on, Ordering::SeqCst);
    }

    pub fn intercept_server_to_client() -> bool {
        INTERCEPT_SERVER_TO_CLIENT.load(Ordering::SeqCst)
    }

    pub fn set_intercept_server_to_client(on: bool) {
        INTERCEPT_SERVER_TO_CLIENT.store(on, Ordering::SeqCst);
    }

    pub fn intercept_in_scope_only() -> bool {
        INTERCEPT_IN_SCOPE_ONLY.load(Ordering::SeqCst)
    }

    pub fn set_intercept_in_scope_only(on: bool) {
        INTERCEPT_IN_SCOPE_ONLY.store(on, Ordering::SeqCst);
    }

    pub fn holds(&self, dir: WsDirection) -> bool {
        let wanted = if dir == WsDirection::C2S { Self::intercept_client_to_server() } else { Self::intercept_server_to_client() };
        let in_scope = || self.service.as_ref().is_none_or(|s| self.ctx.scope().is_in_scope(s, self.path.as_str()));
        wanted && (!Self::intercept_in_scope_only() || in_scope())
    }

    /// Whether the match and replace rules are applied to it, which is settled when it opens.
    pub fn takes_rules(&self) -> bool {
        self.rules.is_some()
    }

    pub fn live() -> Vec<Arc<WebSocketConnection>> {
        LIVE.read().clone()
    }

    pub fn set_interceptor(i: Option<Arc<dyn WsInterceptor>>) {
        *INTERCEPTOR.write() = i;
    }

    /// Runs on the relay's thread.
    pub fn add_live_listener(r: Arc<dyn Fn() + Send + Sync>) {
        LIVE_LISTENERS.write().push(r);
    }

    fn live_changed() {
        let listeners = LIVE_LISTENERS.read().clone();
        for r in listeners {
            r();
        }
    }

    pub fn new(
        ctx: Arc<SuiteContext>,
        service: Option<HttpService>,
        path: &str,
        client_out: Box<dyn Write + Send>,
        server_out: Box<dyn Write + Send>,
        rules: Option<Arc<RwLock<Vec<MatchReplaceRule>>>>,
    ) -> Arc<WebSocketConnection> {
        Arc::new(WebSocketConnection {
            id: IDS.fetch_add(1, Ordering::SeqCst).wrapping_add(1),
            service,
            path: path.to_string(),
            ctx,
            client_out: Mutex::new(client_out),
            server_out: Mutex::new(server_out),
            rules,
            open: AtomicBool::new(true),
        })
    }

    /// Blocks until either side closes.
    pub fn run(self: &Arc<Self>, client_in: &mut dyn Read, server_in: Box<dyn Read + Send>) {
        LIVE.write().push(self.clone());
        Self::live_changed();
        let (done, s2c_done) = mpsc::channel::<()>();
        let me = self.clone();
        let started = thread::Builder::new().name(format!("ws-s2c-{}", self.id)).spawn(move || {
            let _done = done;
            let mut server_in = server_in;
            if Debug::catch(|| me.pump(&mut *server_in, WsDirection::S2C)).is_err() {
                // A panic would otherwise look like a silently dead direction.
                let service = me.service.as_ref().map_or_else(|| "null".to_string(), ToString::to_string);
                Debug::error(&format!("websocket s2c relay failed for {service}"), None);
            }
        });
        let relayed = if started.is_ok() { Debug::catch(|| self.pump(client_in, WsDirection::C2S)) } else { Ok(()) };
        // Every exit lands here, so no stale "live" entry stays in the WebSockets panel.
        self.open.store(false, Ordering::SeqCst);
        let _ = s2c_done.recv_timeout(Duration::from_millis(1000));
        LIVE.write().retain(|c| !Arc::ptr_eq(c, self));
        Self::live_changed();
        if let Err(panic) = relayed {
            std::panic::resume_unwind(panic);
        }
    }

    fn pump(&self, input: &mut dyn Read, dir: WsDirection) {
        let _ending = Ending(&self.open);
        // An I/O failure on either side ends the relay.
        let _ = self.relay(input, dir);
    }

    fn relay(&self, mut input: &mut dyn Read, dir: WsDirection) -> io::Result<()> {
        while self.open.load(Ordering::SeqCst) {
            let Some(f) = WebSocketFrame::read(&mut input)? else { break };
            let op = WebSocketMessage::op_from(f.opcode);
            let mut payload = f.payload;
            let mut edited = false;

            // The rules run on whole, unfragmented text messages only, before interception sees them.
            if f.fin
                && op == WsOp::Text
                && let Some(rules) = &self.rules
            {
                let rules = rules.read();
                if !rules.is_empty() {
                    let text = String::from_utf8_lossy(&payload).into_owned();
                    let replaced = MatchReplaceRule::apply_all_ws(&rules, &text, dir == WsDirection::C2S);
                    if replaced != text {
                        payload = replaced.into_bytes();
                        edited = true;
                    }
                }
            }

            let interceptor = INTERCEPTOR.read().clone();
            if Self::intercepting()
                && let Some(interceptor) = interceptor
                && (op == WsOp::Text || op == WsOp::Binary)
                && self.holds(dir)
            {
                let probe = self.message(dir, op, payload.clone(), false);
                let d = interceptor.intercept(probe);
                if d.drop {
                    continue; // drop: do not forward or log
                }
                if let Some(p) = d.payload
                    && p != payload
                {
                    payload = p;
                    edited = true;
                }
            }

            self.ctx.ws_store().add(&self.message(dir, op, payload.clone(), edited));
            let target = if dir == WsDirection::C2S { &self.server_out } else { &self.client_out };
            let out = WebSocketFrame::encode(f.fin, f.opcode, &payload, dir == WsDirection::C2S);
            {
                let mut t = target.lock();
                t.write_all(&out)?;
                t.flush()?;
            }
            if op == WsOp::Close {
                break;
            }
        }
        Ok(())
    }

    pub fn send_text_to_server(&self, text: &str) -> io::Result<()> {
        let p = text.as_bytes().to_vec();
        let frame = WebSocketFrame::encode(true, 1, &p, true);
        {
            let mut out = self.server_out.lock();
            out.write_all(&frame)?;
            out.flush()?;
        }
        self.ctx.ws_store().add(&self.message(WsDirection::C2S, WsOp::Text, p, true));
        Ok(())
    }

    fn message(&self, dir: WsDirection, op: WsOp, payload: Vec<u8>, edited: bool) -> Arc<WebSocketMessage> {
        let url = self.service.as_ref().map(|s| format!("{}{}", s.url(), self.path));
        Arc::new(WebSocketMessage::new(self.id, &self.host(), dir, op, payload, edited).with_url(url))
    }

    fn host(&self) -> String {
        self.service.as_ref().map_or_else(String::new, |s| s.host().to_string())
    }
}

impl fmt::Display for WebSocketConnection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{} {}", self.id, self.host())
    }
}
