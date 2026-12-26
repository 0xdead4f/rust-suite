//! The active scanner: it sends crafted requests to the targets the user picked and judges the answers. Each scan runs on
//! threads of its own, like a crawl, and stops with its project or the suite.

use std::cell::Cell;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::thread;
use std::time::{Duration, Instant};

use chrono::Utc;
use parking_lot::{Condvar, Mutex, RwLock};

use super::{RULES, Rule, TOOL, inject, inject_raw};
use crate::core::{
    CopyOnWriteList, Debug, HttpClient, HttpClientOptions, HttpMessage, HttpMode, HttpService, LogEntry, NetworkConfig, Param, ResourcePool, Scope, ScopeRule, Settings,
    SuiteContext,
};
use crate::scanner::{Exchange, Hit, Maturity, Threshold};

/// How long a thread that waits goes without a look at the clock.
const POLL: Duration = Duration::from_millis(250);
/// How long an answer is read that does not say where it ends, in milliseconds.
const OPEN_ENDED: i32 = 10_000;
/// How long any other is read for.
const LONGEST: i32 = 60_000;
/// An answer larger than this is not read: a rule judges heads and the start of a body.
const MAX_ANSWER: usize = 4 << 20;
/// How many requests one scan may send, so that a site with many parameters cannot make it run without end.
const MAX_REQUESTS: i32 = 50_000;
/// How many targets a scan takes.
pub const MOST_TARGETS: usize = 5_000;

const LIMIT_REACHED: &str = "The limit on how many requests one scan may send was reached, and the rest was left out.";

type Listener = dyn Fn() + Send + Sync;

/// How to run an active scan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActiveScanOptions {
    /// The name of the [`ResourcePool`] that says how many requests go at once, and how fast.
    pub pool: String,
}

impl Default for ActiveScanOptions {
    fn default() -> Self {
        ActiveScanOptions { pool: ResourcePool::DEFAULT_NAME.into() }
    }
}

impl ActiveScanOptions {
    pub fn pool(&self) -> Arc<ResourcePool> {
        ResourcePool::by_name(&self.pool)
    }
}

/// Every active scan of the session. They stop when it is dropped, or when the suite is gone.
pub struct ActiveScans {
    ctx: Weak<SuiteContext>,
    scans: Mutex<Vec<Arc<ActiveScan>>>,
    listeners: Arc<CopyOnWriteList<Listener>>,
    started: AtomicU64,
    /// Whether the project is gone that the scans started now are for. They have it too, on the list or not.
    forgotten: Mutex<Arc<RwLock<bool>>>,
}

impl ActiveScans {
    pub fn new(ctx: &Arc<SuiteContext>) -> Arc<Self> {
        Arc::new(ActiveScans { ctx: Arc::downgrade(ctx), scans: Mutex::default(), listeners: Arc::default(), started: AtomicU64::new(0), forgotten: Mutex::default() })
    }

    /// `f` is called on any thread whenever a scan changes.
    pub fn listen(&self, f: impl Fn() + Send + Sync + 'static) {
        self.listeners.add(Arc::new(f));
    }

    /// Scans `targets`, each request attacked by every rule that is on. The error is a sentence for the user.
    pub fn start(&self, targets: Vec<Arc<LogEntry>>, options: ActiveScanOptions) -> Result<Arc<ActiveScan>, String> {
        let ctx = self.ctx.upgrade().ok_or("The project is closed.")?;
        let rules: Vec<&'static Rule> = RULES.iter().filter(|r| r.threshold(ctx.settings()).is_some()).copied().collect();
        if rules.is_empty() {
            return Err("No active scan rule is on.".into());
        }
        // Only what has a response and a parameter a rule on attacks, and what the scope lets be scanned.
        let in_scope = |e: &LogEntry| ctx.scope().is_empty() || !ctx.settings().get_bool(ActiveScanner::IN_SCOPE, true) || ctx.scope().is_entry_in_scope(e);
        let wanted = |e: &Arc<LogEntry>| e.has_response() && in_scope(e) && attackable(e, &rules);
        let mut targets: Vec<Arc<LogEntry>> = targets.into_iter().filter(wanted).collect();
        targets.truncate(MOST_TARGETS);
        let Some(first) = targets.first() else {
            return Err("None of the chosen requests can be scanned: each must have an answer, a parameter a rule on attacks, and be in the project's scope.".into());
        };

        let mut queue = VecDeque::new();
        for target in &targets {
            for rule in &rules {
                queue.push_back(Job { target: target.clone(), rule });
            }
        }
        let total = queue.len();
        let scan = Arc::new(ActiveScan {
            id: self.started.fetch_add(1, Ordering::SeqCst) + 1,
            started: Utc::now().timestamp_millis(),
            url: first.service().url(),
            targets: targets.len(),
            pool: options.pool(),
            ctx: self.ctx.clone(),
            listeners: Arc::clone(&self.listeners),
            forgotten: Arc::clone(&self.forgotten.lock()),
            options,
            live: Mutex::new(Live { progress: Progress { done: 0, total }, queue, ..Live::default() }),
            changed: Condvar::new(),
        });

        let threads = scan.pool.effective_concurrent().max(1);
        for started in 0..threads {
            let worker = Arc::clone(&scan);
            if let Err(e) = thread::Builder::new().name(TOOL.into()).spawn(move || worker.work()) {
                Debug::error(&format!("only {started} of {threads} active-scan threads could be started"), Some(&e));
                if started == 0 {
                    return Err(format!("The scan could not be started: {e}"));
                }
                break;
            }
        }
        self.scans.lock().push(Arc::clone(&scan));
        scan.tell();
        Ok(scan)
    }

    /// The oldest first.
    pub fn all(&self) -> Vec<Arc<ActiveScan>> {
        self.scans.lock().clone()
    }

    /// Stops the scan and takes it off the list. What it had sent already is still recorded.
    pub fn remove(&self, id: u64) {
        let mut scans = self.scans.lock();
        if let Some(at) = scans.iter().position(|s| s.id() == id) {
            let scan = scans.remove(at);
            drop(scans);
            scan.stop();
        }
    }

    /// Stops every scan, and nothing more of them is recorded. For another project.
    pub fn clear(&self) {
        let mut forgotten = self.forgotten.lock();
        *forgotten.write() = true;
        *forgotten = Arc::new(RwLock::new(false));
        drop(forgotten);
        let scans = std::mem::take(&mut *self.scans.lock());
        for scan in &scans {
            scan.stop();
        }
    }
}

impl Drop for ActiveScans {
    fn drop(&mut self) {
        for scan in self.scans.lock().drain(..) {
            scan.stop();
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ActiveScanState {
    #[default]
    Running,
    Finished,
    /// By the user, or with the suite.
    Stopped,
}

impl ActiveScanState {
    pub fn name(self) -> &'static str {
        match self {
            ActiveScanState::Running => "Running",
            ActiveScanState::Finished => "Finished",
            ActiveScanState::Stopped => "Stopped",
        }
    }
}

/// In jobs: one is a target attacked by one rule.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    pub done: usize,
    pub total: usize,
}

/// A request to attack a target with one rule.
struct Job {
    target: Arc<LogEntry>,
    rule: &'static Rule,
}

/// One active scan. It goes on by itself, on as many threads as its pool lets it have.
pub struct ActiveScan {
    id: u64,
    started: i64,
    url: String,
    targets: usize,
    options: ActiveScanOptions,
    pool: Arc<ResourcePool>,
    ctx: Weak<SuiteContext>,
    listeners: Arc<CopyOnWriteList<Listener>>,
    /// Nothing more is recorded once this is set.
    forgotten: Arc<RwLock<bool>>,
    live: Mutex<Live>,
    changed: Condvar,
}

#[derive(Default)]
struct Live {
    state: ActiveScanState,
    notes: Vec<&'static str>,
    found: usize,
    sent: i32,
    queue: VecDeque<Job>,
    busy: usize,
    progress: Progress,
}

impl Live {
    fn is_over(&self) -> bool {
        matches!(self.state, ActiveScanState::Finished | ActiveScanState::Stopped)
    }

    fn say(&mut self, note: &'static str) {
        if !self.notes.contains(&note) {
            self.notes.push(note);
        }
    }
}

impl ActiveScan {
    pub fn id(&self) -> u64 {
        self.id
    }

    /// The host of the first target.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// In milliseconds since 1970.
    pub fn started(&self) -> i64 {
        self.started
    }

    pub fn options(&self) -> &ActiveScanOptions {
        &self.options
    }

    pub fn target_count(&self) -> usize {
        self.targets
    }

    pub fn state(&self) -> ActiveScanState {
        self.live.lock().state
    }

    pub fn progress(&self) -> Progress {
        self.live.lock().progress
    }

    pub fn found_count(&self) -> usize {
        self.live.lock().found
    }

    pub fn sent_count(&self) -> i32 {
        self.live.lock().sent
    }

    /// What there is to say about it, each once.
    pub fn notes(&self) -> Vec<&'static str> {
        self.live.lock().notes.clone()
    }

    /// Stops it. What was under way is still recorded when its answer comes.
    pub fn stop(&self) {
        if self.end(&mut self.live.lock(), ActiveScanState::Stopped) {
            self.tell();
        }
    }

    /// Until it is over. For tests.
    pub fn wait(&self) {
        let mut live = self.live.lock();
        while !self.has_ended(&mut live) {
            self.changed.wait_for(&mut live, POLL);
        }
    }

    fn tell(&self) {
        for listener in self.listeners.snapshot().iter() {
            if Debug::catch(|| listener()).is_err() {
                Debug::log("active scan: a listener panicked");
            }
        }
    }

    /// False when it was over before.
    fn end(&self, live: &mut Live, state: ActiveScanState) -> bool {
        if live.is_over() {
            return false;
        }
        live.state = state;
        live.queue = VecDeque::new();
        self.changed.notify_all();
        true
    }

    /// Whether it is over, which it is when the suite is gone.
    fn has_ended(&self, live: &mut Live) -> bool {
        if self.ctx.strong_count() == 0 {
            self.end(live, ActiveScanState::Stopped);
        }
        live.is_over()
    }

    /// What one thread does: take jobs and run each rule over the parameters of its target.
    fn work(&self) {
        let throttled = Cell::new(0);
        while let Some(job) = self.next() {
            if Debug::catch(|| self.run(&job, &throttled)).is_err() {
                Debug::log(&format!("active scan: rule {} panicked on #{}", job.rule.id, job.target.number()));
            }
            let mut live = self.live.lock();
            live.busy -= 1;
            live.progress.done += 1;
            self.changed.notify_all();
            drop(live);
            self.tell();
        }
        self.tell();
    }

    /// Waits for a job. `None` when the scan is over.
    fn next(&self) -> Option<Job> {
        let mut live = self.live.lock();
        while !self.has_ended(&mut live) {
            if let Some(job) = live.queue.pop_front() {
                live.busy += 1;
                return Some(job);
            }
            if live.busy == 0 {
                self.end(&mut live, ActiveScanState::Finished);
                break;
            }
            self.changed.wait_for(&mut live, POLL);
        }
        None
    }

    /// Runs one rule over one target, parameter by parameter.
    fn run(&self, job: &Job, throttled: &Cell<u32>) {
        let Some(ctx) = self.ctx.upgrade() else { return };
        while ctx.restoring() {
            thread::sleep(Duration::from_millis(5));
        }
        let Some(request) = job.target.request() else { return };
        let Ok(Some(original)) = Debug::catch(|| Exchange::of(&job.target)) else { return };
        let threshold = match job.rule.threshold(ctx.settings()) {
            Some(threshold) => threshold,
            None => return,
        };
        let params: Vec<Param> = request.parameters().into_iter().filter(|p| job.rule.places.contains(&p.kind())).collect();
        for param in &params {
            if self.state() != ActiveScanState::Running {
                return;
            }
            let attack = Attack { scan: self, ctx: &ctx, service: job.target.service(), original: &original, threshold, throttled };
            (job.rule.scan)(&attack, param);
        }
    }

    /// Waits `millis`, then returns whether the scan is still running (and under the request limit).
    fn hold(&self, millis: i64) -> bool {
        let (began, time) = (Instant::now(), Duration::from_millis(millis.max(0).unsigned_abs()));
        let mut live = self.live.lock();
        while !self.has_ended(&mut live) {
            if live.sent >= MAX_REQUESTS {
                live.say(LIMIT_REACHED);
                return false;
            }
            let left = time.saturating_sub(began.elapsed());
            if left.is_zero() {
                live.sent += 1;
                return true;
            }
            self.changed.wait_for(&mut live, left.min(POLL));
        }
        false
    }

    /// Sends one crafted request to `service` and records it. `None` when the scan is over, the limit is reached, or the
    /// request falls out of scope.
    fn send(&self, ctx: &Arc<SuiteContext>, service: &HttpService, request: &HttpMessage, throttled: &Cell<u32>) -> Option<Response> {
        let allowed = || is_allowed(ctx, service, request);
        let mode = if allowed() { NetworkConfig::default_mode(service) } else { HttpMode::Http1 };
        // Read `sent` and drop the lock before `hold`, which locks `live` itself.
        let wait = self.pool.wait_ms(self.live.lock().sent, throttled.get());
        if !self.hold(wait) {
            return None;
        }
        if !allowed() {
            // Nothing was sent, so the slot that `hold` took back does not count.
            self.live.lock().sent -= 1;
            return None;
        }
        let options = HttpClientOptions { stream_timeout_ms: OPEN_ENDED, max_response_bytes: MAX_ANSWER, max_response_ms: LONGEST, mode, ..HttpClientOptions::new() };
        let sent = Instant::now();
        let answer = HttpClient::new().send(service, request, &options);
        let millis = i64::try_from(sent.elapsed().as_millis()).unwrap_or(i64::MAX);
        let Some(response) = answer.response.filter(|_| answer.error.is_empty()) else {
            throttled.set(0);
            return None;
        };
        throttled.set(if self.pool.throttles(response.status_code()) { throttled.get().saturating_add(1) } else { 0 });

        let entry = LogEntry::new(TOOL, service.clone(), request.copy());
        entry.set_response(response.copy());
        entry.set_remote_ip(answer.remote_ip.as_str());
        entry.set_duration_millis(millis);
        let entry = Arc::new(entry);
        // Held until it is recorded, so that nothing comes after the project was forgotten.
        let forgotten = self.forgotten.read();
        if *forgotten {
            return None;
        }
        ctx.store().add(&entry);
        ctx.site_map_changed(&entry);
        drop(forgotten);
        Some(Response { exchange: Exchange::new(service.clone(), request.copy(), response), entry })
    }

    fn raise(&self, ctx: &Arc<SuiteContext>, hit: Hit, shown_by: &Response) {
        // Hold the lock across the report, as `send` does, so a finding of a project being closed cannot land in the next one.
        let forgotten = self.forgotten.read();
        if *forgotten || shown_by.entry.number() <= 0 {
            return;
        }
        hit.report(ctx, &shown_by.entry);
        drop(forgotten);
        let mut live = self.live.lock();
        live.found += 1;
        drop(live);
        self.changed.notify_all();
    }
}

/// One crafted request and its answer, as a rule reads it.
pub struct Response {
    exchange: Exchange,
    entry: Arc<LogEntry>,
}

impl Response {
    pub fn exchange(&self) -> &Exchange {
        &self.exchange
    }

    /// The body, unpacked and decoded from its charset.
    pub fn body(&self) -> &str {
        self.exchange.body()
    }

    pub fn status(&self) -> i32 {
        self.exchange.status()
    }

    /// The first response header with this name.
    pub fn header(&self, name: &str) -> Option<String> {
        self.exchange.header(name)
    }

    /// How long the answer took, in milliseconds. For a rule that judges by time.
    pub fn millis(&self) -> i64 {
        self.entry.duration_millis()
    }

    /// The number the request was recorded under.
    pub fn number(&self) -> i32 {
        self.entry.number()
    }
}

/// What a rule is given: the exchange it attacks, and the means to send crafted requests and raise findings. It lives for one
/// rule on one parameter, on one thread.
pub struct Attack<'a> {
    scan: &'a ActiveScan,
    ctx: &'a Arc<SuiteContext>,
    service: &'a HttpService,
    original: &'a Exchange,
    threshold: Threshold,
    throttled: &'a Cell<u32>,
}

impl Attack<'_> {
    /// The exchange as it was, before anything was changed.
    pub fn original(&self) -> &Exchange {
        self.original
    }

    /// The request as it was.
    pub fn request(&self) -> &HttpMessage {
        &self.original.request
    }

    /// How readily the rule should raise something; it may also stand for how hard to try.
    pub fn threshold(&self) -> Threshold {
        self.threshold
    }

    /// Whether the scan has been stopped, so a rule in a long loop can give up.
    pub fn stopped(&self) -> bool {
        self.scan.state() != ActiveScanState::Running
    }

    /// The request with `param`'s value set to `payload`, encoded as its place needs.
    pub fn inject(&self, param: &Param, payload: &str) -> HttpMessage {
        inject(self.request(), param, payload)
    }

    /// As [`inject`](Self::inject), but `payload` goes in as it is.
    pub fn inject_raw(&self, param: &Param, payload: &str) -> HttpMessage {
        inject_raw(self.request(), param, payload)
    }

    /// Sends `request` to the target and gives the answer. `None` when the scan is over or the request may not be sent.
    pub fn send(&self, request: &HttpMessage) -> Option<Response> {
        self.scan.send(self.ctx, self.service, request, self.throttled)
    }

    /// Puts `hit` on the list of findings, shown by `response`.
    pub fn raise(&self, hit: Hit, response: &Response) {
        self.scan.raise(self.ctx, hit, response);
    }
}

/// Whether `e` has a parameter that one of `rules` attacks.
fn attackable(e: &LogEntry, rules: &[&'static Rule]) -> bool {
    let Some(request) = e.request() else { return false };
    let params = request.parameters();
    rules.iter().any(|rule| params.iter().any(|p| rule.places.contains(&p.kind())))
}

/// Whether the suite's scope lets a request to `service` be sent. The same rule the crawler uses.
fn is_allowed(ctx: &SuiteContext, service: &HttpService, request: &HttpMessage) -> bool {
    let is_in = |scope: &Scope| scope.is_message_in_scope(service, request, HttpMode::Http1);
    let scope = ctx.scope();
    if !scope.is_empty() {
        return is_in(scope);
    }
    let exclude = scope.exclude();
    if exclude.is_empty() {
        return true;
    }
    let everything = Scope::new();
    everything.include_mut().push(ScopeRule::default());
    *everything.exclude_mut() = exclude;
    is_in(&everything)
}

/// The settings of the active scan as a whole.
pub struct ActiveScanner;

impl ActiveScanner {
    /// Whether a scope that is set limits what is scanned.
    pub const IN_SCOPE: &'static str = "scanner.active.scope";
}

impl Rule {
    fn key(&self) -> String {
        format!("scanner.active.rule.{}", self.id)
    }

    /// `None` when the rule is off, as one is that is not a release unless the user turns it on.
    pub fn threshold(&self, settings: &Settings) -> Option<Threshold> {
        match settings.get(&self.key(), "").as_str() {
            "off" => None,
            "low" => Some(Threshold::Low),
            "medium" => Some(Threshold::Medium),
            "high" => Some(Threshold::High),
            _ => (self.maturity == Maturity::Release).then(Threshold::default),
        }
    }

    pub fn set_threshold(&self, settings: &Settings, threshold: Option<Threshold>) {
        Self::set_thresholds(&[self], settings, threshold);
    }

    pub fn set_thresholds(rules: &[&Rule], settings: &Settings, threshold: Option<Threshold>) {
        let value = match threshold {
            None => "off",
            Some(Threshold::Low) => "low",
            Some(Threshold::Medium) => "medium",
            Some(Threshold::High) => "high",
        };
        settings.set_all(&rules.iter().map(|rule| (rule.key(), value)).collect::<Vec<_>>());
    }
}
