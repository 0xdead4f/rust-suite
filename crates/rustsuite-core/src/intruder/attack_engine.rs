//! Runs one attack on a bounded pool of threads.

use super::attack_type::AttackType;
use super::config_text::MARK;
use super::response_grep::{Match, ResponseGrep};
use super::result::{CellValue, Result as AttackResult};
use crate::core::http_client::is_whole;
use crate::core::{Bytes, Debug, HttpClient, HttpClientOptions, HttpMessage, HttpMode, HttpService, LogEntry, ResourcePool, SuiteContext, on_site};
use parking_lot::{Condvar, Mutex};
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::time::Duration;

pub const MAX_REQUESTS: usize = 50_000;

pub const PAYLOAD_KEPT: usize = 100;

/// The live results window the engine feeds. Every method may be called from a worker thread.
pub trait AttackWindow: Send + Sync {
    fn set_total(&self, total: usize);
    fn add_result(&self, result: AttackResult);
    fn finished(&self);
    fn auto_paused(&self, number: i32);
    /// Paused or resumed from outside the engine.
    fn paused(&self, _on: bool) {}
    /// Stopped before its last request: [`finished`](Self::finished) may never come.
    fn stopped(&self) {}
}

/// Whole, or its first [`PAYLOAD_KEPT`] characters and a mark that more followed.
pub fn stored_payload(payload: Option<&str>, full: bool) -> Option<String> {
    let p = payload?;
    if full || p.chars().count() <= PAYLOAD_KEPT {
        return Some(p.to_string());
    }
    Some(format!("{}\u{2026}", p.chars().take(PAYLOAD_KEPT).collect::<String>()))
}

#[derive(Debug, Clone)]
pub struct Options {
    pub update_content_length: bool,
    pub set_connection_header: bool,
    pub retries: i32,
    pub retry_pause_ms: i32,
    pub store_requests: bool,
    pub store_responses: bool,
    /// Otherwise a long payload is kept by its start only.
    pub store_full_payloads: bool,
    /// Plain text or regular expressions.
    pub pause_expressions: Vec<String>,
    pub pause_regex: bool,
    pub pause_case_sensitive: bool,
    /// `never`, `onsite`, `inscope` or `always`.
    pub redirects: String,
    pub cookies_in_redirects: bool,
    /// Whether HTTP/1 connections are kept for the next request; `None` leaves it to the project.
    pub keep_alive: Option<bool>,
    /// Write the attack beside the project file when it finishes.
    pub save_to_project: bool,
    pub baseline_request: bool,
    pub dos_mode: bool,
    pub auto_pause: bool,
    /// Pause when an expression is missing; else when one appears.
    pub pause_on_missing: bool,
    /// A request that its payload takes out of scope is not sent, nor a redirect out of scope followed.
    pub in_scope_only: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            update_content_length: true,
            set_connection_header: true,
            retries: 0,
            retry_pause_ms: 2000,
            store_requests: true,
            store_responses: true,
            store_full_payloads: false,
            pause_expressions: Vec::new(),
            pause_regex: false,
            pause_case_sensitive: false,
            redirects: "always".to_string(),
            cookies_in_redirects: false,
            keep_alive: None,
            save_to_project: false,
            baseline_request: false,
            dos_mode: false,
            auto_pause: false,
            pause_on_missing: false,
            in_scope_only: false,
        }
    }
}

/// One request: the payload of each position (`None` keeps the base value) and a label.
#[derive(Clone)]
struct Combo {
    values: Vec<Option<String>>,
    label: Option<String>,
}

/// Pause and stop, with a `Condvar` that makes the workers' sleeps interruptible.
struct Signal {
    stopped: AtomicBool,
    paused: AtomicBool,
    lock: Mutex<()>,
    cv: Condvar,
}

impl Signal {
    /// Under the lock a sleeper checks the flags under, so none misses the wake-up.
    fn set(&self, flag: &AtomicBool, on: bool) {
        let _checking = self.lock.lock();
        flag.store(on, Ordering::SeqCst);
        self.cv.notify_all();
    }

    fn set_paused(&self, p: bool) {
        self.set(&self.paused, p);
    }

    fn stop(&self) {
        self.set(&self.stopped, true);
    }

    /// Returns at once when stopped.
    fn sleep(&self, ms: i64) {
        if ms <= 0 || self.stopped.load(Ordering::SeqCst) {
            return;
        }
        let mut g = self.lock.lock();
        if !self.stopped.load(Ordering::SeqCst) {
            self.cv.wait_for(&mut g, Duration::from_millis(ms as u64));
        }
    }

    fn wait_while_paused(&self) {
        while self.paused.load(Ordering::SeqCst) && !self.stopped.load(Ordering::SeqCst) {
            let mut g = self.lock.lock();
            if self.paused.load(Ordering::SeqCst) && !self.stopped.load(Ordering::SeqCst) {
                self.cv.wait_for(&mut g, Duration::from_millis(100));
            }
        }
    }
}

pub struct AttackEngine {
    inner: Arc<EngineInner>,
}

struct EngineInner {
    ctx: Arc<SuiteContext>,
    svc: HttpService,
    marked_text: String,
    type_: AttackType,
    positions: usize,
    payloads_per_set: Vec<Vec<String>>,
    grep: ResponseGrep,
    threads: usize,
    follow_redirects: bool,
    pool: Arc<ResourcePool>,
    mode: HttpMode,
    window: Arc<dyn AttackWindow>,
    opts: Options,
    signal: Signal,
    pause_grep: ResponseGrep,
}

impl AttackEngine {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        ctx: Arc<SuiteContext>,
        svc: HttpService,
        marked_text: String,
        type_: AttackType,
        positions: i32,
        payloads_per_set: Vec<Vec<String>>,
        grep: ResponseGrep,
        threads: i32,
        follow_redirects: bool,
        pool: Arc<ResourcePool>,
        mode: HttpMode,
        window: Arc<dyn AttackWindow>,
        opts: Options,
    ) -> AttackEngine {
        let pause = Match { expressions: opts.pause_expressions.clone(), regex: opts.pause_regex, case_sensitive: opts.pause_case_sensitive, exclude_headers: false };
        AttackEngine {
            inner: Arc::new(EngineInner {
                ctx,
                svc,
                marked_text,
                type_,
                positions: positions.max(0) as usize,
                payloads_per_set,
                grep,
                threads: threads.max(1) as usize,
                follow_redirects,
                pool,
                mode,
                window,
                opts,
                signal: Signal { stopped: AtomicBool::new(false), paused: AtomicBool::new(false), lock: Mutex::new(()), cv: Condvar::new() },
                pause_grep: ResponseGrep::new(Some(pause), None, None),
            }),
        }
    }

    pub fn set_paused(&self, p: bool) {
        self.inner.signal.set_paused(p);
    }

    pub fn stop(&self) {
        self.inner.signal.stop();
    }

    pub fn start(&self) {
        let mut combos = self.inner.build_combos();
        // An unmodified baseline request goes first, so results can be compared to it.
        if self.inner.opts.baseline_request {
            combos.insert(0, Combo { values: vec![None; self.inner.positions], label: Some(String::new()) });
        }
        let total = combos.len();
        self.inner.window.set_total(total);

        if total == 0 {
            self.inner.window.finished();
            return;
        }

        let queue = Arc::new(Mutex::new(VecDeque::from(combos)));
        // The baseline is request 0; the payloads count from 1.
        let counter = Arc::new(AtomicI32::new(if self.inner.opts.baseline_request { -1 } else { 0 }));
        let done = Arc::new(AtomicI32::new(0));

        for started in 0..self.inner.threads {
            let inner = Arc::clone(&self.inner);
            let queue = Arc::clone(&queue);
            let counter = Arc::clone(&counter);
            let done = Arc::clone(&done);
            let total_i = total as i32;
            let mut throttled = 0; // answers in a row that asked this worker to slow down
            let spawned = std::thread::Builder::new().name("intruder-attack".to_string()).spawn(move || {
                loop {
                    let combo = { queue.lock().pop_front() };
                    let Some(combo) = combo else { break };
                    if inner.signal.stopped.load(Ordering::SeqCst) {
                        break;
                    }
                    let number = counter.fetch_add(1, Ordering::SeqCst) + 1;
                    // Mirror Java's per-task catch: a panic must not stop the done count.
                    if Debug::catch(|| inner.run_one(number, &combo, &mut throttled)).is_err() {
                        Debug::log("intruder request: worker panicked");
                    }
                    if done.fetch_add(1, Ordering::SeqCst) + 1 == total_i {
                        inner.window.finished();
                    }
                }
            });
            if let Err(e) = spawned {
                Debug::error(&format!("only {started} of {} attack threads could be started", self.inner.threads), Some(&e));
                if started == 0 {
                    self.inner.window.finished();
                }
                break;
            }
        }
    }
}

impl EngineInner {
    fn set(&self, p: usize) -> &[String] {
        self.payloads_per_set.get(p).map_or(&[], |v| v.as_slice())
    }

    fn build_combos(&self) -> Vec<Combo> {
        let mut out = Vec::new();
        if self.positions == 0 || self.payloads_per_set.is_empty() {
            return out;
        }
        let positions = self.positions;
        match self.type_ {
            AttackType::Sniper => {
                for p in 0..positions {
                    if out.len() >= MAX_REQUESTS {
                        break;
                    }
                    let set_idx = if self.payloads_per_set.len() == positions { p } else { 0 };
                    for payload in &self.payloads_per_set[set_idx] {
                        if out.len() >= MAX_REQUESTS {
                            break;
                        }
                        let mut values = vec![None; positions];
                        values[p] = Some(payload.clone());
                        out.push(Combo { values, label: Some(payload.clone()) });
                    }
                }
            }
            AttackType::BatteringRam => {
                for payload in &self.payloads_per_set[0] {
                    if out.len() >= MAX_REQUESTS {
                        break;
                    }
                    out.push(Combo { values: vec![Some(payload.clone()); positions], label: Some(payload.clone()) });
                }
            }
            AttackType::Pitchfork => {
                let n = (0..positions).map(|p| self.set(p).len()).min().unwrap_or(0);
                for i in 0..n {
                    if out.len() >= MAX_REQUESTS {
                        break;
                    }
                    let values: Vec<Option<String>> = (0..positions).map(|p| Some(self.set(p)[i].clone())).collect();
                    let label = join_values(&values);
                    out.push(Combo { values, label: Some(label) });
                }
            }
            AttackType::ClusterBomb => self.cluster(&mut out),
        }
        out
    }

    fn cluster(&self, out: &mut Vec<Combo>) {
        let positions = self.positions;
        let mut idx = vec![0usize; positions];
        if (0..positions).any(|p| self.set(p).is_empty()) {
            return;
        }
        while out.len() < MAX_REQUESTS {
            let values: Vec<Option<String>> = (0..positions).map(|p| Some(self.set(p)[idx[p]].clone())).collect();
            let label = join_values(&values);
            out.push(Combo { values, label: Some(label) });
            let mut p = positions as i64 - 1;
            while p >= 0 {
                let pu = p as usize;
                idx[pu] += 1;
                if idx[pu] < self.set(pu).len() {
                    break;
                }
                idx[pu] = 0;
                p -= 1;
            }
            if p < 0 {
                break;
            }
        }
    }

    fn run_one(&self, number: i32, combo: &Combo, throttled: &mut u32) {
        let sig = &self.signal;
        sig.wait_while_paused();
        if sig.stopped.load(Ordering::SeqCst) {
            return;
        }
        sig.sleep(self.pool.wait_ms(number.max(1) - 1, *throttled));
        if sig.stopped.load(Ordering::SeqCst) {
            return;
        }

        let substituted = substitute(&self.marked_text, &combo.values);
        let mut req = HttpMessage::new(Bytes::bytes(&substituted));
        let keep = self.opts.keep_alive.unwrap_or_else(HttpClient::default_keep_alive);
        if self.opts.set_connection_header {
            req.set_header("Connection", if keep { "keep-alive" } else { "close" });
        }
        if self.opts.update_content_length {
            req.update_content_length();
        }

        if self.opts.in_scope_only && !self.ctx.scope().is_message_in_scope(&self.svc, &req, self.mode) {
            let payload = stored_payload(combo.label.as_deref(), self.opts.store_full_payloads);
            let extra = self.grep.evaluate(None, Some(&combo.values));
            let by_path = self.ctx.scope().is_request_in_scope(&self.svc, &req.path());
            let error = Some(if by_path { "Not sent: a server could read something out of scope in it" } else { "Not sent: out of scope" }.to_string());
            self.window.add_result(AttackResult::new(number, payload, Some(self.svc.clone()), Some(req), None, 0, 0, 0, error, extra));
            return;
        }

        let mut opt = HttpClientOptions::new();
        opt.update_content_length = false; // already applied above
        opt.unpack_gzip = true;
        // A site that is in scope as a whole may be sent two requests in one, but not pass them on to another.
        opt.follow_redirects = self.follow_redirects && self.opts.redirects != "never" && (!self.opts.in_scope_only || is_whole(&req));
        if self.opts.redirects == "onsite" {
            opt.redirect_filter = Some(Arc::new(on_site));
        }
        if self.opts.in_scope_only || self.opts.redirects == "inscope" {
            opt.redirect_scope = Some(Arc::clone(self.ctx.scope()));
        }
        opt.cookies_in_redirects = self.opts.cookies_in_redirects;
        opt.keep_alive = keep;
        opt.mode = self.mode;

        let t0 = now_ms();
        let mut r = HttpClient::new().send(&self.svc, &req, &opt);
        let mut attempt = 0;
        while attempt < self.opts.retries && !r.ok() && !sig.stopped.load(Ordering::SeqCst) {
            if self.opts.retry_pause_ms > 0 {
                sig.sleep(i64::from(self.opts.retry_pause_ms));
                if sig.stopped.load(Ordering::SeqCst) {
                    return;
                }
            }
            r = HttpClient::new().send(&self.svc, &req, &opt);
            attempt += 1;
        }
        let ms = now_ms() - t0;

        let resp = if r.ok() { r.response.clone() } else { None };
        let status = resp.as_ref().map_or(0, HttpMessage::status_code);
        *throttled = if self.pool.throttles(status) { *throttled + 1 } else { 0 };
        let length = resp.as_ref().map_or(0, |m| m.length() as i32);
        let error = if r.ok() { None } else { Some(r.error.clone()) };
        let extra = self.grep.evaluate(resp.as_ref(), Some(&combo.values));

        // Denial-of-service mode sends the request but keeps no result.
        if !self.opts.dos_mode {
            let stored_resp = if self.opts.store_responses { resp.clone() } else { None };
            self.window.add_result(AttackResult {
                number,
                payload: stored_payload(combo.label.as_deref(), self.opts.store_full_payloads),
                svc: Some(self.svc.clone()),
                request: if self.opts.store_requests { Some(req.clone()) } else { None },
                response: stored_resp,
                status,
                length,
                millis: ms,
                error: error.clone(),
                extra,
                sent_at: if r.sent_at > 0 { r.sent_at } else { t0 },
                first_byte: r.first_byte_millis,
            });
        }
        if self.opts.auto_pause && !sig.paused.load(Ordering::SeqCst) && self.grep_flagged(resp.as_ref()) == !self.opts.pause_on_missing {
            sig.set_paused(true);
            self.window.auto_paused(number);
        }
        self.record(&req, resp.as_ref(), &r.remote_ip, ms, error.as_deref());
    }

    fn grep_flagged(&self, resp: Option<&HttpMessage>) -> bool {
        resp.is_some() && self.pause_grep.evaluate(resp, None).iter().any(|c| matches!(c, CellValue::Bool(true)))
    }

    fn record(&self, req: &HttpMessage, resp: Option<&HttpMessage>, remote_ip: &str, ms: i64, error: Option<&str>) {
        let entry = LogEntry::new("intruder", self.svc.clone(), req.clone());
        if let Some(resp) = resp {
            entry.set_response(resp.clone());
        }
        if let Some(error) = error {
            entry.set_error(error);
        }
        if !remote_ip.is_empty() {
            entry.set_remote_ip(remote_ip);
        }
        entry.set_duration_millis(ms);
        let entry = Arc::new(entry);
        self.ctx.store().add(&entry);
        self.ctx.site_map_changed(&entry);
    }
}

fn join_values(values: &[Option<String>]) -> String {
    values.iter().map(|v| v.clone().unwrap_or_default()).collect::<Vec<_>>().join(", ")
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// Replace each `§…§` region with its payload, dropping all markers.
pub fn substitute(marked: &str, values: &[Option<String>]) -> String {
    let parts: Vec<&str> = marked.split(MARK).collect();
    let last = parts.len() - 1;
    let mut out = String::with_capacity(marked.len());
    for (i, part) in parts.iter().enumerate() {
        // Every second part is a position, unless its closing mark is missing.
        let value = if i % 2 == 1 && i < last { values.get(i / 2).and_then(Option::as_deref) } else { None };
        out.push_str(value.unwrap_or(part));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_payload_cuts_long_values() {
        let long = "x".repeat(PAYLOAD_KEPT + 50);
        assert_eq!(stored_payload(Some(&long), true), Some(long.clone()));
        let cut = stored_payload(Some(&long), false).unwrap();
        assert_eq!(cut.chars().count(), PAYLOAD_KEPT + 1);
        assert!(cut.ends_with('\u{2026}'));
        assert_eq!(stored_payload(Some("short"), false), Some("short".to_string()));
        assert_eq!(stored_payload(None, false), None);
    }

    #[test]
    fn substitute_fills_marked_regions() {
        let marked = "a\u{A7}one\u{A7}b\u{A7}two\u{A7}c";
        assert_eq!(substitute(marked, &[Some("X".into()), None]), "aXbtwoc");
        assert_eq!(substitute("a\u{A7}onlystart", &[]), "aonlystart");
        assert_eq!(substitute("none here", &[Some("X".into())]), "none here");
    }
}
