//! The crawl itself: what is fetched when, and what becomes of it.

use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::thread;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use parking_lot::{Condvar, Mutex, RwLock};

use super::filter::{self, Folders};
use super::parse::{self, Page};
use super::{CrawlOptions, Lead, TOOL, Verdict, address};
use crate::core::{
    Bytes, CopyOnWriteList, Debug, HttpClient, HttpClientOptions, HttpMessage, HttpMode, HttpService, JavaPattern, LogEntry, NetworkConfig, ResourcePool, Scope, ScopeRule,
    SuiteContext, is_token, rooted, split_url,
};
use crate::scanner::Exchange;

/// How many rows a crawl has, those that wait to be fetched among them.
const MAX_FOUND: usize = 100_000;
/// How many bytes of addresses and forms they may have, all together.
const MAX_TEXT: usize = 32 * 1024 * 1024;
const MAX_COOKIES: usize = 300;
/// With its name, as browsers have it.
const MAX_COOKIE: usize = 4096;
/// How long a thread that waits goes without a look at the clock.
const POLL: Duration = Duration::from_millis(250);
/// How long an answer is read that does not say where it ends, in milliseconds. That of a camera never does.
const OPEN_ENDED: i32 = 10_000;
/// How long any other is, since a log in chunks may never end either.
const LONGEST: i32 = 60_000;

/// How much is kept of an answer that is too large to be read, such as a video.
const MAX_ANSWER: usize = 16 << 20;
/// A sitemap is read whatever its size, and may have 50 MB.
const MAX_SITEMAP: usize = 64 << 20;

/// For a start that names no browser.
const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Safari/537.36";
const FORM: &str = "application/x-www-form-urlencoded";

const FULL: &str = "More was found than a crawl keeps, and the rest is left out.";
const TIME_IS_UP: &str = "The time limit was reached.";
const TOO_DEEP: &str = "The pages at the greatest depth were fetched, but their links not followed.";

type Listener = dyn Fn() + Send + Sync;

/// Every crawl of the session. They stop when it is dropped, or when the suite is gone.
pub struct Crawls {
    ctx: Weak<SuiteContext>,
    crawls: Mutex<Vec<Arc<Crawl>>>,
    listeners: Arc<CopyOnWriteList<Listener>>,
    started: AtomicU64,
    /// Whether the project is gone that the crawls started now are for. They have it too, on the list or not.
    forgotten: Mutex<Arc<RwLock<bool>>>,
}

impl Crawls {
    pub fn new(ctx: &Arc<SuiteContext>) -> Arc<Self> {
        Arc::new(Crawls { ctx: Arc::downgrade(ctx), crawls: Mutex::default(), listeners: Arc::default(), started: AtomicU64::new(0), forgotten: Mutex::default() })
    }

    /// Crawls from where `request` goes on `service`. Its headers go with every request to the same scheme, host and port, and
    /// its method and body with none. The address is fetched as it is, even if it looks like a sign-in page.
    ///
    /// The error is a sentence for the user.
    pub fn start(&self, service: HttpService, request: &HttpMessage, options: CrawlOptions) -> Result<Arc<Crawl>, String> {
        let time = (options.max_minutes > 0).then(|| Duration::from_secs(u64::from(options.max_minutes) * 60));
        self.begin(service, request, options, time, MAX_FOUND)
    }

    fn begin(&self, site: HttpService, request: &HttpMessage, options: CrawlOptions, time: Option<Duration>, most: usize) -> Result<Arc<Crawl>, String> {
        let ctx = self.ctx.upgrade().ok_or("The project is closed.")?;
        if let Some(pattern) = options.exclude.iter().find(|pattern| JavaPattern::compile(pattern, 0).is_none()) {
            return Err(format!("This is not a regular expression: {pattern}"));
        }
        let typed = start_of(&site, request);
        let url = address::canonical(&typed, "", &options).ok_or_else(|| format!("This is not an address that can be crawled: {typed}"))?;
        // What the user chose is fetched as it is, a session in its query with it.
        let start = Lead::get(if typed.bytes().all(|b| b.is_ascii_graphic()) { typed } else { url.clone() });

        let crawl = Arc::new(Crawl {
            id: self.started.fetch_add(1, Ordering::SeqCst) + 1,
            started: Utc::now().timestamp_millis(),
            until: time.and_then(|time| Instant::now().checked_add(time)),
            most,
            carried: carried(request),
            pool: options.pool(),
            ctx: self.ctx.clone(),
            listeners: Arc::clone(&self.listeners),
            forgotten: Arc::clone(&self.forgotten.lock()),
            folders: Mutex::default(),
            live: Mutex::new(Live { cookies: Cookies::of(request, &site), ..Live::default() }),
            changed: Condvar::new(),
            url: start.url.clone(),
            site,
            options,
        });
        let job = Job { row: 0, number: 0, lead: start, depth: 0, from: None };
        if !is_allowed(&ctx, &crawl.site, &crawl.request(&job, &crawl.site)) {
            return Err(format!("The start is out of the project's scope: {}", crawl.url));
        }
        // Otherwise a sign-in page would be called that, and not excluded.
        let options = CrawlOptions { avoid_logout: false, ..crawl.options.clone() };
        if filter::verdict(&url, &[crawl.site.host().into()], &Folders::default(), &options) == Verdict::Excluded {
            return Err(format!("The start is one of the addresses that the crawl is to leave alone: {}", crawl.url));
        }
        crawl.live.lock().seen.insert(crawl.identity(&Lead::get(url.as_str())));
        crawl.folders.lock().add(&url);
        crawl.list(job, Verdict::Seed);
        crawl.admit(seeds(&url, &crawl.options), 0, None);

        let threads = crawl.pool.effective_concurrent().max(1);
        for started in 0..threads {
            let worker = Arc::clone(&crawl);
            if let Err(e) = thread::Builder::new().name(TOOL.into()).spawn(move || worker.work()) {
                Debug::error(&format!("only {started} of {threads} crawler threads could be started"), Some(&e));
                if started == 0 {
                    return Err(format!("The crawl could not be started: {e}"));
                }
                break;
            }
        }
        self.crawls.lock().push(Arc::clone(&crawl));
        crawl.tell();
        Ok(crawl)
    }

    /// The oldest first.
    pub fn all(&self) -> Vec<Arc<Crawl>> {
        self.crawls.lock().clone()
    }

    /// Stops the crawl and takes it off the list. What it had sent already is still recorded.
    pub fn remove(&self, id: u64) {
        let removed: Vec<_> = self.crawls.lock().extract_if(.., |crawl| crawl.id == id).collect();
        for crawl in removed {
            crawl.stop();
            crawl.tell();
        }
    }

    /// For another project: every crawl stops, and nothing of them is recorded any more.
    pub fn clear(&self) {
        let forgotten = std::mem::take(&mut *self.forgotten.lock());
        *forgotten.write() = true;
        let all = std::mem::take(&mut *self.crawls.lock());
        for crawl in all {
            crawl.stop();
            crawl.tell();
        }
    }

    /// `f` is called after every change of any crawl, on the thread that made it and with no lock held. There may be many in a
    /// second: note that there was one, and read it later. It must not wait for a crawl, whose thread it may be on.
    pub fn listen(&self, f: impl Fn() + Send + Sync + 'static) {
        self.listeners.add(Arc::new(f));
    }
}

impl Drop for Crawls {
    fn drop(&mut self) {
        self.clear();
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CrawlState {
    #[default]
    Running,
    Paused,
    /// Nothing was left to fetch, or the time was up.
    Finished,
    /// By the user, or with the suite.
    Stopped,
}

impl CrawlState {
    pub fn name(self) -> &'static str {
        match self {
            CrawlState::Running => "Running",
            CrawlState::Paused => "Paused",
            CrawlState::Finished => "Finished",
            CrawlState::Stopped => "Stopped",
        }
    }
}

/// In requests, as far as the crawl knows of them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    pub done: usize,
    pub total: usize,
}

/// A request that the crawl found, made or not. Another way to write the same one is not listed again.
#[derive(Clone, Debug)]
pub struct Found {
    pub method: String,
    pub url: String,
    /// [`Verdict::Fetch`] turns into [`Verdict::OutOfScope`] if the scope changes before the request is sent.
    pub verdict: Verdict,
    /// How many links away from the start.
    pub depth: u32,
    /// The exchange, once it was fetched.
    pub entry: Option<Arc<LogEntry>>,
    /// Why it could not be fetched, or was fetched and not read. Empty if there is nothing to say, as for one that waits, or
    /// that waited when the crawl was over.
    pub note: String,
}

/// One crawl. It goes on by itself, on as many threads as its pool lets it have.
pub struct Crawl {
    id: u64,
    url: String,
    options: CrawlOptions,
    started: i64,
    until: Option<Instant>,
    /// How many rows it may have.
    most: usize,
    site: HttpService,
    /// The headers that every request to `site` has, but for the cookies.
    carried: Vec<(String, String)>,
    pool: Arc<ResourcePool>,
    ctx: Weak<SuiteContext>,
    listeners: Arc<CopyOnWriteList<Listener>>,
    /// Nothing more is recorded.
    forgotten: Arc<RwLock<bool>>,
    /// Beside `live`, which the interface asks for: the user's patterns are matched under this lock.
    folders: Mutex<Folders>,
    live: Mutex<Live>,
    /// Something is to be fetched, or the state is another.
    changed: Condvar,
}

#[derive(Default)]
struct Live {
    state: CrawlState,
    notes: Vec<&'static str>,
    found: Vec<Found>,
    /// The row that each change was to.
    changes: Vec<usize>,
    /// The bytes of what was found.
    text: usize,
    seen: HashSet<String>,
    queue: VecDeque<Job>,
    /// How many jobs the threads have.
    busy: usize,
    /// How many they ever took.
    taken: i32,
    progress: Progress,
    cookies: Cookies,
}

impl Live {
    fn is_over(&self) -> bool {
        matches!(self.state, CrawlState::Finished | CrawlState::Stopped)
    }

    fn say(&mut self, note: &'static str) {
        if !self.notes.contains(&note) {
            self.notes.push(note);
        }
    }
}

/// A request to make.
struct Job {
    row: usize,
    /// How many were made before it.
    number: i32,
    lead: Lead,
    depth: u32,
    /// The page that led to it.
    from: Option<Arc<str>>,
}

impl Crawl {
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Where it started.
    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn options(&self) -> &CrawlOptions {
        &self.options
    }

    /// In milliseconds since 1970.
    pub fn started(&self) -> i64 {
        self.started
    }

    pub fn state(&self) -> CrawlState {
        let mut live = self.live.lock();
        // Every thread may be waiting for an answer, and none may see that the time is up.
        self.has_ended(&mut live);
        live.state
    }

    /// What there is to say about the whole crawl, such as that it left something out. Mostly empty.
    pub fn note(&self) -> String {
        self.live.lock().notes.join(" ")
    }

    pub fn progress(&self) -> Progress {
        self.live.lock().progress
    }

    /// How many rows there are.
    pub fn found_count(&self) -> usize {
        self.live.lock().found.len()
    }

    /// The rows after the first `from`, in the order found. Rows are never removed, and keep their places.
    pub fn found(&self, from: usize) -> Vec<Found> {
        self.live.lock().found.get(from..).unwrap_or_default().to_vec()
    }

    /// The rows that came or changed since an earlier call, as they are now, and what to give as `since` in the next one; 0 gives
    /// them all.
    ///
    /// Each has its place in [`found`](Self::found), and they are in the order of these. So a view goes through them, and each
    /// either replaces the row at its place or comes after the last.
    pub fn changes(&self, since: usize) -> (usize, Vec<(usize, Found)>) {
        let live = self.live.lock();
        let mut rows = live.changes.get(since..).unwrap_or_default().to_vec();
        rows.sort_unstable();
        rows.dedup();
        (live.changes.len(), rows.into_iter().filter_map(|row| Some((row, live.found.get(row)?.clone()))).collect())
    }

    /// No request starts until [`resume`](Self::resume); those under way end. The time limit goes on. Does nothing once the
    /// crawl is over.
    pub fn pause(&self) {
        self.turn(CrawlState::Running, CrawlState::Paused);
    }

    pub fn resume(&self) {
        self.turn(CrawlState::Paused, CrawlState::Running);
    }

    fn turn(&self, from: CrawlState, to: CrawlState) {
        let mut live = self.live.lock();
        if live.state == from {
            live.state = to;
            self.changed.notify_all();
            drop(live);
            self.tell();
        }
    }

    /// Returns at once, and no request starts after it. One under way is still recorded when its answer comes, but not read.
    pub fn stop(&self) {
        if self.end(&mut self.live.lock(), CrawlState::Stopped) {
            self.tell();
        }
    }

    /// Until it is over. When nothing was left to fetch, everything is recorded by then.
    pub fn wait(&self) {
        let mut live = self.live.lock();
        while !self.has_ended(&mut live) {
            self.changed.wait_for(&mut live, POLL);
        }
    }

    fn tell(&self) {
        for listener in self.listeners.snapshot().iter() {
            // It must not take the thread, and with it the crawl, down.
            if Debug::catch(|| listener()).is_err() {
                Debug::log("crawler: a listener panicked");
            }
        }
    }

    /// False when it was over before.
    fn end(&self, live: &mut Live, state: CrawlState) -> bool {
        if live.is_over() {
            return false;
        }
        live.state = state;
        (live.queue, live.seen, live.cookies) = Default::default();
        self.changed.notify_all();
        true
    }

    /// Whether it is over. It is when its time is up, or the suite is gone.
    fn has_ended(&self, live: &mut Live) -> bool {
        if self.ctx.strong_count() == 0 {
            self.end(live, CrawlState::Stopped);
        } else if live.state == CrawlState::Running && self.until.is_some_and(|until| Instant::now() >= until) {
            live.say(TIME_IS_UP);
            self.end(live, CrawlState::Finished);
        }
        live.is_over()
    }

    /// What one thread does.
    fn work(&self) {
        let mut throttled = 0; // answers in a row that asked this thread to slow down
        while let Some(job) = self.next() {
            let done = Debug::catch(|| self.fetch(&job, &mut throttled)).unwrap_or_else(|_| {
                Debug::log(&format!("crawler: panic at {}", job.lead.url));
                self.update(job.row, |row| row.note = "The crawler failed here.".into());
                true
            });
            let mut live = self.live.lock();
            live.busy -= 1;
            live.progress.done += usize::from(done);
            self.changed.notify_all();
            drop(live);
            self.tell();
        }
        self.tell();
    }

    /// Waits for something to fetch. `None` when the crawl is over, as it is when nothing is left and nobody may find more.
    fn next(&self) -> Option<Job> {
        let mut live = self.live.lock();
        while !self.has_ended(&mut live) {
            if live.state == CrawlState::Running {
                if let Some(job) = live.queue.pop_front() {
                    live.busy += 1;
                    live.taken = live.taken.saturating_add(1);
                    return Some(Job { number: live.taken - 1, ..job });
                }
                if live.busy == 0 {
                    self.end(&mut live, CrawlState::Finished);
                    break;
                }
            }
            self.changed.wait_for(&mut live, POLL);
        }
        None
    }

    /// Waits that long, and then for as long as the crawl is paused. False when it is over, and nothing may be sent any more.
    fn hold(&self, millis: i64) -> bool {
        let (began, time) = (Instant::now(), Duration::from_millis(millis.max(0).unsigned_abs()));
        let mut live = self.live.lock();
        while !self.has_ended(&mut live) {
            let left = time.saturating_sub(began.elapsed());
            if left.is_zero() && live.state == CrawlState::Running {
                return true;
            }
            self.changed.wait_for(&mut live, if left.is_zero() { POLL } else { left.min(POLL) });
        }
        false
    }

    /// Makes one request, and has what it leads to fetched too. False when the crawl was over before it was sent.
    fn fetch(&self, job: &Job, throttled: &mut u32) -> bool {
        let Some(service) = HttpService::parse(&job.lead.url) else { return true };
        if !self.hold(self.pool.wait_ms(job.number, *throttled)) {
            return false;
        }
        let request = self.request(job, &service);
        let allowed = || self.ctx.upgrade().is_some_and(|ctx| is_allowed(&ctx, &service, &request));
        // The server may have to be asked for its mode first. It must be in scope for that, and still be when it has answered.
        let mode = if allowed() { NetworkConfig::default_mode(&service) } else { HttpMode::Http1 };
        if !self.hold(0) {
            return false;
        }
        if !allowed() {
            self.update(job.row, |row| row.verdict = Verdict::OutOfScope);
            return true;
        }
        let most = self.options.max_page_bytes;
        // Over HTTP/1 the head and the chunk sizes count too, and small chunks have much of that.
        let least = if job.lead.url.ends_with("/sitemap.xml") { MAX_SITEMAP } else { MAX_ANSWER };
        let max_response_bytes = if most == 0 { 0 } else { most.saturating_mul(2).max(least) };
        let options = HttpClientOptions { stream_timeout_ms: OPEN_ENDED, max_response_bytes, max_response_ms: LONGEST, mode, ..HttpClientOptions::new() };
        let sent = Instant::now();
        let answer = HttpClient::new().send(&service, &request, &options);
        let millis = i64::try_from(sent.elapsed().as_millis()).unwrap_or(i64::MAX);

        let Some(response) = answer.response.filter(|_| answer.error.is_empty()) else {
            *throttled = 0;
            self.update(job.row, |row| row.note = if answer.error.is_empty() { "No answer".into() } else { answer.error });
            return true;
        };
        *throttled = if self.pool.throttles(response.status_code()) { throttled.saturating_add(1) } else { 0 };
        if self.options.accept_cookies {
            let mut live = self.live.lock();
            response.headers("Set-Cookie").iter().take(MAX_COOKIES).for_each(|field| live.cookies.set(&service, &request.path(), field));
        }

        let entry = LogEntry::new(TOOL, service.clone(), request.copy());
        entry.set_response(response.copy());
        entry.set_remote_ip(answer.remote_ip.as_str());
        entry.set_duration_millis(millis);
        let entry = Arc::new(entry);
        if let Some(ctx) = self.ctx.upgrade() {
            // Held until it is recorded, so that nothing comes after `Crawls::clear`.
            let forgotten = self.forgotten.read();
            if !*forgotten {
                ctx.store().add(&entry);
                ctx.site_map_changed(&entry);
            }
        }
        self.update(job.row, |row| row.entry = Some(entry));

        let exchange = Exchange::new(service, request, response);
        let deepest = self.options.max_depth != 0 && job.depth >= self.options.max_depth;
        if let Some(why) = filter::unread(&exchange, &self.options) {
            self.update(job.row, |row| row.note = why.into());
        } else if deepest {
            self.live.lock().say(TOO_DEEP);
            self.update(job.row, |row| row.note = "Max Depth".into());
        } else if self.hold(0) {
            let leads = parse::leads(&Page::new(&exchange, &self.options));
            self.admit(leads, job.depth.saturating_add(1), Some(exchange.url().into()));
        } else {
            self.update(job.row, |row| row.note = "Not read, as the crawl was over".into());
        }
        true
    }

    fn update(&self, row: usize, change: impl FnOnce(&mut Found)) {
        let mut live = self.live.lock();
        if let Some(found) = live.found.get_mut(row) {
            change(found);
            live.changes.push(row);
        }
        drop(live);
        self.tell();
    }

    fn identity(&self, lead: &Lead) -> String {
        address::identity(&lead.method, &lead.url, &lead.body, &self.options)
    }

    /// Lists those of `leads` that are new, and has them fetched that may be. The seeds are those that no page led to.
    fn admit(&self, leads: Vec<Lead>, depth: u32, from: Option<Arc<str>>) {
        let Some(ctx) = self.ctx.upgrade() else { return };
        for lead in leads.into_iter().filter(|lead| is_token(&lead.method)) {
            let identity = self.identity(&lead);
            let mut live = self.live.lock();
            if live.is_over() {
                break;
            }
            if live.seen.contains(&identity) {
                continue;
            }
            if live.found.len() >= self.most || live.text >= MAX_TEXT {
                live.say(FULL);
                break;
            }
            live.seen.insert(identity);
            drop(live);
            let verdict = match self.judge(&ctx, &lead) {
                Verdict::Fetch if from.is_none() => Verdict::Seed,
                verdict => verdict,
            };
            self.list(Job { row: 0, number: 0, lead, depth, from: from.clone() }, verdict);
        }
        self.tell();
    }

    fn judge(&self, ctx: &SuiteContext, lead: &Lead) -> Verdict {
        let mut folders = self.folders.lock();
        let verdict = filter::verdict(&lead.url, &[self.site.host().into()], &folders, &self.options);
        if verdict != Verdict::Fetch {
            return verdict;
        }
        let target = split_url(&lead.url).map_or("", |(.., target)| target);
        let asked = HttpMessage::new(Bytes::bytes(&format!("GET {} HTTP/1.1\r\n\r\n", rooted(target))));
        if !HttpService::parse(&lead.url).is_some_and(|service| is_allowed(ctx, &service, &asked)) {
            return Verdict::OutOfScope;
        }
        if self.options.max_children != 0 {
            folders.add(&lead.url);
        }
        verdict
    }

    /// Adds a row for what `job` asks for, and lets the threads have it if it is to be fetched.
    fn list(&self, job: Job, verdict: Verdict) {
        let Job { lead, depth, .. } = &job;
        let fetched = matches!(verdict, Verdict::Seed | Verdict::Fetch);
        let found = Found { method: lead.method.clone(), url: lead.url.clone(), verdict, depth: *depth, entry: None, note: String::new() };
        let mut live = self.live.lock();
        if live.is_over() {
            return;
        }
        let row = live.found.len();
        live.text += lead.url.len() + lead.body.len();
        live.found.push(found);
        live.changes.push(row);
        if fetched {
            live.progress.total += 1;
            live.queue.push_back(Job { row, ..job });
            self.changed.notify_all();
        }
    }

    /// The request for `job`, which goes to `service`. Only one to the site of the start has what may be a credential.
    fn request(&self, job: &Job, service: &HttpService) -> HttpMessage {
        const ANYWHERE: [&str; 3] = ["User-Agent", "Accept", "Accept-Language"];
        const NO_BODY: [&str; 5] = ["GET", "CONNECT", "DELETE", "HEAD", "TRACE"];
        let Lead { method, url, body } = &job.lead;
        let target = rooted(split_url(url).map_or("", |(.., target)| target));
        let is = |names: &[&str], name: &str| names.iter().any(|n| n.eq_ignore_ascii_case(name));

        let port = if service.default_port() { String::new() } else { format!(":{}", service.port()) };
        let mut fields = vec![("Host".to_string(), format!("{}{port}", service.host()))];
        fields.extend(self.carried.iter().filter(|(name, _)| *service == self.site || is(&ANYWHERE, name)).cloned());
        // Of the start's own the client may not know every one.
        fields.push(("Accept-Encoding".into(), "gzip, deflate, br".into()));
        let mut set = |name: &str, value: String| {
            fields.retain(|(other, _)| !other.eq_ignore_ascii_case(name));
            fields.push((name.into(), value));
        };
        let cookies = self.live.lock().cookies.to(service, &target);
        if !cookies.is_empty() {
            set("Cookie", cookies);
        }
        if is(&["POST", "PUT"], method) {
            set("Content-Type", FORM.into());
        }
        if let Some(page) = job.from.as_deref().filter(|_| self.options.send_referer) {
            // The address of a page may hold a token, so another site gets no more than the name of this one, as from a browser.
            let elsewhere = HttpService::parse(page).filter(|from| from != service);
            set("Referer", elsewhere.map_or_else(|| page.into(), |from| format!("{}/", from.url())));
        }
        if !body.is_empty() || !is(&NO_BODY, method) {
            set("Content-Length", body.len().to_string());
        }
        set("Connection", if HttpClient::default_keep_alive() { "keep-alive" } else { "close" }.into());

        let fields: String = fields.iter().map(|(name, value)| format!("{name}: {value}\r\n")).collect();
        HttpMessage::new(Bytes::concat(&[&Bytes::bytes(&format!("{method} {target} HTTP/1.1\r\n{fields}\r\n")), body.as_bytes()]))
    }
}

/// The address where a crawl of `site` starts that is to go from `request`.
pub fn start_of(site: &HttpService, request: &HttpMessage) -> String {
    let target = Bytes::utf8(&request.request_target());
    let path = split_url(&target).map_or(&*target, |(.., path)| path).split('#').next().unwrap_or_default();
    format!("{}{}", site.url(), rooted(path))
}

/// Where a crawl looks without being led there: files that name others, in the root of the site or beside the start.
fn seeds(start: &str, options: &CrawlOptions) -> Vec<Lead> {
    let (site, target) = start.split_at(start.len() - split_url(start).map_or(0, |(.., target)| target.len()));
    let path = target.split('?').next().unwrap_or_default();
    let folder = path.rfind('/').map_or("/", |end| &path[..=end]);
    // Not in the folder of such a file itself, where a crawl may have started.
    let beside = |on: bool, own: &str| on && !folder.contains(own);
    [
        (options.robots, "/", "robots.txt"),
        (options.sitemap, "/", "sitemap.xml"),
        (beside(options.svn, ".svn/"), folder, ".svn/entries"),
        (beside(options.svn, ".svn/"), folder, ".svn/wc.db"),
        (beside(options.git, ".git/"), folder, ".git/index"),
        (beside(options.ds_store, ".DS_Store/"), folder, ".DS_Store"),
    ]
    .into_iter()
    .filter(|(on, ..)| *on)
    .map(|(_, folder, file)| Lead::get(format!("{site}{folder}{file}")))
    .collect()
}

/// Whether the suite's scope lets `request` go. Without a scope everything may, but for what the user took out of it.
fn is_allowed(ctx: &SuiteContext, service: &HttpService, request: &HttpMessage) -> bool {
    // The strictest mode: what may go over HTTP/1 may go over any.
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

/// The headers of the start that others have too, with a browser's name if it has none.
fn carried(start: &HttpMessage) -> Vec<(String, String)> {
    let mut fields: Vec<(String, String)> = Vec::new();
    for line in start.header_lines() {
        if let Some((name, value)) = line.split_once(':').map(|(name, value)| (name, Bytes::trim(value))).filter(|(name, value)| is_field(name, value) && is_carried(name)) {
            fields.push((name.into(), value.into()));
        }
    }
    if start.header("User-Agent").is_none() {
        fields.insert(0, ("User-Agent".into(), USER_AGENT.into()));
    }
    fields
}

/// Whether a header is about more than one request: not about its method, its body, its connection, a proxy, or the copy of the
/// page that the browser had. The crawl writes some of its own.
fn is_carried(name: &str) -> bool {
    const PARTS: [&str; 4] = ["content-", "if-", "proxy-", "sec-websocket-"];
    const OWN: [&str; 16] = [
        "accept-encoding",
        "connection",
        "cookie",
        "expect",
        "host",
        "http2-settings",
        "keep-alive",
        "range",
        "referer",
        "te",
        "trailer",
        "transfer-encoding",
        "upgrade",
        "x-http-method",
        "x-http-method-override",
        "x-method-override",
    ];
    let name = name.to_lowercase();
    !PARTS.iter().any(|part| name.starts_with(part)) && !OWN.contains(&name.as_str())
}

/// Whether it makes one line of a header, whoever wrote it.
fn is_field(name: &str, value: &str) -> bool {
    is_token(name) && !value.contains(['\r', '\n', '\0'])
}

/// The cookies of a crawl. Each goes only to the scheme, host and port that it came from, so that none leaves HTTPS.
#[derive(Default)]
struct Cookies(Vec<Cookie>);

struct Cookie {
    service: HttpService,
    name: String,
    /// The name and the value, as they came.
    pair: String,
    /// Empty for one of the start: nothing says where that belongs, so it goes to the whole site.
    path: String,
}

impl Cookies {
    /// Those that `start` has.
    fn of(start: &HttpMessage, service: &HttpService) -> Self {
        let fields = start.headers("Cookie");
        let pairs = fields.iter().flat_map(|field| field.split(';')).map(Bytes::trim).filter(|pair| !pair.is_empty() && is_field("Cookie", pair));
        let cookie = |pair: &str| Cookie { service: service.clone(), name: pair.split('=').next().unwrap_or_default().into(), pair: pair.into(), path: String::new() };
        Cookies(pairs.map(cookie).collect())
    }

    /// Does what `field` says, a Set-Cookie header in the answer to `asked` on `service`.
    fn set(&mut self, service: &HttpService, asked: &str, field: &str) {
        let mut parts = field.split(';').map(Bytes::trim);
        let pair = parts.next().unwrap_or_default();
        let name = pair.split_once('=').map_or("", |(name, _)| Bytes::trim(name));
        if name.is_empty() || pair.len() > MAX_COOKIE || !is_field("Cookie", pair) {
            return;
        }
        let mut path = asked.rfind('/').filter(|end| *end > 0).map_or("/", |end| &asked[..end]);
        let (mut age, mut expires) = (None, None);
        for (key, value) in parts.filter_map(|part| part.split_once('=')) {
            match Bytes::trim(key).to_ascii_lowercase().as_str() {
                "path" if value.starts_with('/') && value.len() <= MAX_COOKIE => path = value,
                "max-age" => age = value.parse::<i64>().ok(),
                // Some write the date with dashes.
                "expires" => expires = DateTime::parse_from_rfc2822(&value.replace('-', " ")).ok(),
                _ => {}
            }
        }
        // How long it lasts beyond now does not matter to a crawl.
        let is_over = age.map_or_else(|| expires.is_some_and(|at| at <= Utc::now()), |age| age <= 0);
        self.0.retain(|old| !(old.service == *service && old.name == name && (old.path.is_empty() || old.path == path)));
        if !is_over && self.0.len() < MAX_COOKIES {
            self.0.push(Cookie { service: service.clone(), name: name.into(), pair: pair.into(), path: path.into() });
        }
    }

    /// The Cookie header for `target` on `service`; empty when there are none.
    fn to(&self, service: &HttpService, target: &str) -> String {
        let path = target.split('?').next().unwrap_or_default();
        let is_in = |folder: &str| path.strip_prefix(folder).is_some_and(|rest| folder.is_empty() || folder.ends_with('/') || rest.is_empty() || rest.starts_with('/'));
        self.0.iter().filter(|c| c.service == *service && is_in(&c.path)).map(|c| c.pair.as_str()).collect::<Vec<_>>().join("; ")
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::AtomicBool;
    use std::sync::mpsc;

    use super::*;
    use crate::core::{MessageStoreListener, ScopeRule};

    /// A server on this computer, which goes on until the tests end.
    struct Site {
        service: HttpService,
        asked: Arc<Mutex<Vec<HttpMessage>>>,
    }

    impl Site {
        fn new(answer: impl Fn(&HttpMessage) -> String + Send + Sync + 'static) -> Self {
            Self::at("127.0.0.1", answer).unwrap()
        }

        fn at(host: &str, answer: impl Fn(&HttpMessage) -> String + Send + Sync + 'static) -> Option<Self> {
            let listener = TcpListener::bind(format!("{host}:0")).ok()?;
            let site = Site { service: HttpService::new(host, listener.local_addr().unwrap().port().into(), false), asked: Arc::default() };
            let (asked, answer) = (Arc::clone(&site.asked), Arc::new(answer));
            thread::spawn(move || {
                for mut stream in listener.incoming().flatten() {
                    let (asked, answer) = (Arc::clone(&asked), Arc::clone(&answer));
                    thread::spawn(move || {
                        let (mut raw, mut buffer) = (Vec::new(), [0; 4096]);
                        let request = loop {
                            let n = stream.read(&mut buffer).unwrap_or(0);
                            raw.extend_from_slice(&buffer[..n]);
                            let request = HttpMessage::new(raw.clone());
                            let length = request.header("Content-Length").map_or(0, |length| length.parse().unwrap());
                            if n == 0 || (raw.windows(4).any(|end| end == b"\r\n\r\n") && request.body().len() >= length) {
                                break request;
                            }
                        };
                        asked.lock().push(request.copy());
                        let _ = stream.write_all(answer(&request).as_bytes());
                    });
                }
            });
            Some(site)
        }

        fn url(&self, path: &str) -> String {
            format!("{}{path}", self.service.url())
        }

        /// `GET /` and so on, sorted.
        fn asked(&self) -> Vec<String> {
            let mut asked: Vec<_> = self.asked.lock().iter().map(|request| format!("{} {}", request.method(), request.request_target())).collect();
            asked.sort();
            asked
        }

        /// The one request for `target`.
        fn request(&self, target: &str) -> HttpMessage {
            let asked: Vec<_> = self.asked.lock().iter().filter(|request| request.request_target() == target).cloned().collect();
            assert_eq!(asked.len(), 1, "{target}");
            asked[0].copy()
        }

        fn crawl(&self, crawls: &Crawls, path: &str, options: CrawlOptions) -> Arc<Crawl> {
            crawls.start(self.service.clone(), &get(path), options).unwrap()
        }
    }

    fn answer(head: &str, body: &str) -> String {
        format!("HTTP/1.1 {head}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
    }

    fn page(body: &str) -> String {
        answer("200 OK\r\nContent-Type: text/html", body)
    }

    fn links(to: &[&str]) -> String {
        page(&to.iter().map(|to| format!("<a href='{to}'>x</a>")).collect::<String>())
    }

    fn missing() -> String {
        answer("404 Not Found\r\nContent-Type: text/plain", "nothing here")
    }

    /// Each day links to the next.
    fn calendar(request: &HttpMessage) -> String {
        thread::sleep(Duration::from_millis(5));
        let day: u32 = request.path().rsplit('/').next().unwrap().parse().unwrap_or(0);
        links(&[&format!("/day/{}", day + 1)])
    }

    fn get(path: &str) -> HttpMessage {
        HttpMessage::new(format!("GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").into())
    }

    /// Without a look at files that the start does not lead to.
    fn plain() -> CrawlOptions {
        CrawlOptions { robots: false, sitemap: false, ..Default::default() }
    }

    /// A pool with one request at a time.
    fn one_at_a_time(name: &str) -> String {
        let pool = ResourcePool::new(name);
        pool.set_concurrent(1);
        pool.set_throttle_on(true);
        ResourcePool::add(Arc::new(pool));
        name.into()
    }

    fn suite() -> (Arc<SuiteContext>, Arc<Crawls>) {
        let ctx = SuiteContext::new();
        let crawls = Crawls::new(&ctx);
        (ctx, crawls)
    }

    /// The path of each row, what became of it and why.
    fn rows(crawl: &Crawl) -> Vec<(String, Verdict, i32, String)> {
        let row = |found: Found| {
            let path = found.url.strip_prefix(&crawl.site.url()).unwrap_or(&found.url).to_string();
            (format!("{} {path}", found.method), found.verdict, found.entry.map_or(0, |entry| entry.status()), found.note)
        };
        let mut rows: Vec<_> = crawl.found(0).into_iter().map(row).collect();
        rows.sort_by(|a, b| a.0.cmp(&b.0));
        rows
    }

    fn until(what: impl Fn() -> bool) {
        let began = Instant::now();
        while !what() {
            assert!(began.elapsed() < Duration::from_secs(10), "it never came");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_site_is_fetched_once_and_each_row_says_what_became_of_it() {
        let site = Site::new(|request| match request.path().as_str() {
            "/" => page(
                "<a href='/a?y=2&x=1'>a</a> <a href='/a?x=1&y=2#there'>again</a> <a href='./'>here</a> <a href='/logout'>out</a> <a href='http://elsewhere.test/'>off</a>
                 <a href='ftp://127.0.0.1/file'>file</a> <a href='mailto:a@elsewhere.test'>mail</a> <a href='/moved'>moved</a> <a href='/away'>away</a> <a href='/no/'>no</a>
                 <a href='/picture'>picture</a> <a href='/gone'>gone</a>
                 <form action='/find'><input type=hidden name=q value=1></form> <form action='/save' method=post><input type=hidden name=n value=1></form>",
            ),
            "/a" => links(&["/", "/a?y=2&x=1", "/deep/er"]),
            "/moved" => answer("302 Found\r\nLocation: /target", ""),
            "/away" => answer("302 Found\r\nLocation: http://elsewhere.test/in", ""),
            "/picture" => answer("200 OK\r\nContent-Type: image/png", "\u{1}"),
            "/robots.txt" => answer("200 OK\r\nContent-Type: text/plain", "User-agent: *\nDisallow: /hidden/\n"),
            "/sitemap.xml" => {
                let xml = format!("<?xml version='1.0'?><urlset><url><loc>http://{}/mapped</loc></url></urlset>", request.header("Host").unwrap());
                answer("200 OK\r\nContent-Type: application/xml", &xml)
            }
            "/gone" => missing(),
            _ => page("<p>nothing more"),
        });
        let (ctx, crawls) = suite();
        let start = HttpMessage::new(b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 3\r\n\r\na=b".to_vec());
        let crawl = crawls.start(site.service.clone(), &start, CrawlOptions { exclude: vec![".*/no/.*".into()], ..Default::default() }).unwrap();
        crawl.wait();

        let (seed, fetch, nothing) = (Verdict::Seed, Verdict::Fetch, "");
        let expected = [
            ("GET /", seed, 200, nothing),
            ("GET /a?x=1&y=2", fetch, 200, nothing),
            ("GET /away", fetch, 302, nothing),
            ("GET /deep/er", fetch, 200, nothing),
            ("GET /find?q=1", fetch, 200, nothing),
            ("GET /gone", fetch, 404, nothing),
            ("GET /hidden/", fetch, 200, nothing),
            ("GET /logout", Verdict::Logout, 0, nothing),
            ("GET /mapped", fetch, 200, nothing),
            ("GET /moved", fetch, 302, nothing),
            ("GET /no/", Verdict::Excluded, 0, nothing),
            ("GET /picture", fetch, 200, "Not Text"),
            ("GET /robots.txt", seed, 200, nothing),
            ("GET /sitemap.xml", seed, 200, nothing),
            ("GET /target", fetch, 200, nothing),
            ("GET ftp://127.0.0.1/file", Verdict::Protocol, 0, nothing),
            ("GET http://elsewhere.test/", Verdict::OutOfScope, 0, nothing),
            ("GET http://elsewhere.test/in", Verdict::OutOfScope, 0, nothing),
            ("POST /save", fetch, 200, nothing),
        ];
        assert_eq!(rows(&crawl), expected.map(|(request, verdict, status, note)| (request.to_string(), verdict, status, note.to_string())));
        let sent: Vec<_> = expected.iter().filter(|(_, _, status, _)| *status != 0).map(|(request, ..)| request.to_string()).collect();
        assert_eq!(site.asked(), sent);

        assert_eq!((crawl.state(), crawl.note().as_str()), (CrawlState::Finished, ""));
        assert_eq!(crawl.progress(), Progress { done: sent.len(), total: sent.len() });
        let depths = |path: &str| crawl.found(0).into_iter().find(|found| found.url == site.url(path)).unwrap().depth;
        assert_eq!(["/", "/robots.txt", "/hidden/", "/a?x=1&y=2", "/deep/er", "/target"].map(depths), [0, 0, 1, 1, 2, 2]);
        // The history has the same exchanges, under the crawler's name.
        let entries = ctx.store().all();
        assert_eq!(entries.len(), sent.len());
        assert!(entries.iter().all(|entry| entry.tool() == TOOL && entry.remote_ip() == "127.0.0.1" && entry.has_response()));
        assert!(crawl.found(0).iter().filter_map(|found| found.entry.as_ref()).all(|entry| entries.iter().any(|e| Arc::ptr_eq(e, entry))));

        let post = site.request("/save");
        assert_eq!((post.body_text().as_str(), post.header("Content-Length").as_deref(), post.header("Content-Type").as_deref()), ("n=1", Some("3"), Some(FORM)));
        let first = site.request("/");
        assert_eq!((first.method().as_str(), first.body_text().as_str(), first.header("Content-Length"), first.header("Referer")), ("GET", "", None, None));
        assert!(first.header("User-Agent").unwrap().starts_with("Mozilla/5.0 ") && !first.header_text().to_lowercase().contains("rustsuite"));
        assert_eq!(site.request("/deep/er").header("Referer"), Some(site.url("/a?x=1&y=2")));
    }

    #[test]
    fn what_the_start_carries_goes_to_its_own_site_only() {
        let other = Site::new(|_| page(""));
        let to_other = other.url("/other");
        let site = Site::new(move |request| match request.path().as_str() {
            "/in" => {
                answer("200 OK\r\nContent-Type: text/html\r\nSet-Cookie: id=new; Path=/\r\nSet-Cookie: deep=1; Path=/in", &format!("<a href=/next>x</a><a href='{to_other}'>x</a>"))
            }
            _ => page(""),
        });
        let start = "GET /in?sid=secret HTTP/1.1\r\nHost: wrong\r\nCookie: id=old; mine=1\r\nAuthorization: Bearer t\r\nUser-Agent: Mine/1\r\nAccept: text/html\r\n\
                     Accept-Language: id\r\nX-Api-Key: k\r\nContent-Type: text/plain\r\nContent-Length: 0\r\nIf-None-Match: x\r\nIf-Modified-Since: y\r\nRange: bytes=0-1\r\n\
                     Referer: http://before.test/\r\nAccept-Encoding: zstd\r\nX-HTTP-Method-Override: DELETE\r\nProxy-Authorization: Basic p\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\r\n";
        for (accept_cookies, send_referer) in [(true, true), (false, false)] {
            site.asked.lock().clear();
            other.asked.lock().clear();
            let (_ctx, crawls) = suite();
            let options = CrawlOptions { accept_cookies, send_referer, ..plain() };
            let crawl = crawls.start(site.service.clone(), &HttpMessage::new(start.into()), options).unwrap();
            crawl.wait();
            assert_eq!(crawl.url(), site.url("/in?sid=secret"));

            let (first, next, away) = (site.request("/in?sid=secret"), site.request("/next"), other.request("/other"));
            let port = site.service.port();
            for request in [&first, &next] {
                assert_eq!(request.headers("Host"), [format!("127.0.0.1:{port}")]);
                for (name, value) in [("Authorization", "Bearer t"), ("User-Agent", "Mine/1"), ("Accept", "text/html"), ("Accept-Language", "id"), ("X-Api-Key", "k")] {
                    assert_eq!(request.headers(name), [value], "{name}");
                }
            }
            for request in [&first, &next, &away] {
                for name in ["Content-Type", "Content-Length", "If-None-Match", "If-Modified-Since", "Range", "X-HTTP-Method-Override", "Proxy-Authorization", "Upgrade"] {
                    assert_eq!(request.header(name), None, "{name}");
                }
                assert_eq!((request.headers("Connection"), request.headers("Accept-Encoding")), (vec!["close".into()], vec!["gzip, deflate, br".into()]));
            }
            assert_eq!(first.header("Cookie").as_deref(), Some("id=old; mine=1"));
            assert_eq!(next.header("Cookie").as_deref(), Some(if accept_cookies { "mine=1; id=new" } else { "id=old; mine=1" }));
            assert_eq!((away.header("Cookie"), away.header("Authorization"), away.header("X-Api-Key")), (None, None, None));
            assert_eq!((away.header("User-Agent").as_deref(), away.header("Accept-Language").as_deref()), (Some("Mine/1"), Some("id")));
            // The start's own address may hold a session.
            let referers = send_referer.then(|| (site.url("/in?sid=secret"), site.url("/")));
            assert_eq!((next.header("Referer"), away.header("Referer")), referers.unzip());
        }
    }

    #[test]
    fn a_cookie_goes_where_it_belongs_for_as_long_as_it_lasts() {
        let service = HttpService::new("a.test", 443, true);
        for (field, target, expected) in [
            ("b=2", "/x", "a=1; b=2"),
            ("a=2; Secure; HttpOnly", "/", "a=2"),
            ("b=2; path=/in", "/in", "a=1; b=2"),
            ("b=2; Path=/in", "/in/er?x", "a=1; b=2"),
            ("b=2; Path=/in", "/inner", "a=1"),
            ("b=2; Path=/in/", "/in", "a=1"),
            ("b=2; Path=x", "/", "a=1; b=2"),
            ("a=; Max-Age=0", "/", ""),
            ("a=gone; Expires=Thu, 01 Jan 1970 00:00:00 GMT", "/", ""),
            ("a=gone; expires=Thu, 01-Jan-1970 00:00:00 GMT", "/", ""),
            ("a=2; Expires=Thu, 01 Jan 1970 00:00:00 GMT; Max-Age=60", "/", "a=2"),
            ("a=2; Expires=whenever", "/", "a=2"),
            ("=2", "/", "a=1"),
            ("b", "/", "a=1"),
            ("", "/", "a=1"),
            ("b=2\rX: y", "/", "a=1"),
        ] {
            let mut cookies = Cookies::of(&HttpMessage::new(b"GET / HTTP/1.1\r\nCookie: a=1;\r\n\r\n".to_vec()), &service);
            cookies.set(&service, "/file", field);
            assert_eq!(cookies.to(&service, target), expected, "{field}");
            for elsewhere in [HttpService::new("a.test", 443, false), HttpService::new("a.test", 8443, true), HttpService::new("b.test", 443, true)] {
                assert_eq!(cookies.to(&elsewhere, target), "");
            }
        }
        // Without a path it is for the folder of the page that set it.
        let mut cookies = Cookies::default();
        cookies.set(&service, "/in/page", "b=2");
        assert_eq!([cookies.to(&service, "/in/x"), cookies.to(&service, "/")], ["b=2", ""]);
        (0..2 * MAX_COOKIES).for_each(|i| cookies.set(&service, "/", &format!("c{i}=1")));
        cookies.set(&service, "/", &format!("b={}", "x".repeat(MAX_COOKIE)));
        assert_eq!((cookies.0.len(), cookies.to(&service, "/in/x").contains("b=2")), (MAX_COOKIES, true));
    }

    #[test]
    fn nothing_is_sent_out_of_the_scope() {
        let site = Site::new(|request| match request.path().as_str() {
            "/app/" => links(&["/app/in", "/out", "/app/not/this", "/app/%6eot/that", "/app/late"]),
            _ => page(""),
        });
        let (ctx, crawls) = suite();
        ctx.scope().include_mut().push(ScopeRule::prefix(&site.url("/app/"), false).unwrap());
        ctx.scope().exclude_mut().push(ScopeRule::prefix(&site.url("/app/not"), false).unwrap());
        for path in ["/", "/out", "/app/not/this", "/app/../out"] {
            let refused = crawls.start(site.service.clone(), &get(path), CrawlOptions::default()).err().unwrap();
            assert!(refused.contains("out of the project's scope"), "{refused}");
        }
        let crawl = site.crawl(&crawls, "/app/", CrawlOptions::default());
        crawl.wait();
        assert_eq!(site.asked(), ["GET /app/", "GET /app/in", "GET /app/late"]);
        let out: Vec<_> = rows(&crawl).into_iter().filter(|row| row.1 == Verdict::OutOfScope).map(|row| row.0).collect();
        assert_eq!(out, ["GET /app/%6eot/that", "GET /app/not/this", "GET /out", "GET /robots.txt", "GET /sitemap.xml"]);
        assert_eq!(crawl.progress(), Progress { done: 3, total: 3 });

        // What is excluded stays so when nothing is included.
        site.asked.lock().clear();
        ctx.scope().include_mut().clear();
        site.crawl(&crawls, "/app/", plain()).wait();
        assert_eq!(site.asked(), ["GET /app/", "GET /app/in", "GET /app/late", "GET /out"]);
    }

    #[test]
    fn the_scope_is_asked_again_before_each_request() {
        let (go, wait) = mpsc::channel::<()>();
        let wait = Mutex::new(wait);
        let site = Site::new(move |request| match request.path().as_str() {
            "/" => links(&["/slow", "/late", "https://127.0.0.1:1/late"]),
            "/slow" => {
                let _ = wait.lock().recv();
                page("")
            }
            _ => page(""),
        });
        let probed = Arc::new(AtomicBool::new(false));
        let probe = Arc::clone(&probed);
        NetworkConfig::set_http2_probe(Some(Arc::new(move |_| probe.swap(true, Ordering::SeqCst))));
        let (ctx, crawls) = suite();
        let crawl = site.crawl(&crawls, "/", CrawlOptions { pool: one_at_a_time("crawl scope"), ..plain() });
        until(|| site.asked().contains(&"GET /slow".into()));
        ctx.scope().include_mut().push(ScopeRule::prefix(&site.url("/slow"), false).unwrap());
        go.send(()).unwrap();
        crawl.wait();
        assert_eq!(site.asked(), ["GET /", "GET /slow"]);
        assert_eq!(rows(&crawl)[1], ("GET /late".into(), Verdict::OutOfScope, 0, String::new()));
        // Not even asked which HTTP it speaks.
        assert_eq!((rows(&crawl)[3].1, probed.load(Ordering::SeqCst)), (Verdict::OutOfScope, false));
        NetworkConfig::set_http2_probe(None);
    }

    #[test]
    fn depth_and_children_have_limits() {
        let site = Site::new(calendar);
        let (_ctx, crawls) = suite();
        let crawl = site.crawl(&crawls, "/day/1", CrawlOptions { max_depth: 3, ..plain() });
        crawl.wait();
        assert_eq!(site.asked(), ["GET /day/1", "GET /day/2", "GET /day/3", "GET /day/4"]);
        assert_eq!(rows(&crawl).pop().unwrap(), ("GET /day/4".into(), Verdict::Fetch, 200, "Max Depth".into()));
        assert_eq!(crawl.note(), TOO_DEEP);

        site.asked.lock().clear();
        let crawl = site.crawl(&crawls, "/day/1", CrawlOptions { max_depth: 0, max_children: 5, ..plain() });
        crawl.wait();
        // As in ZAP, one more than the limit.
        assert_eq!((site.asked().len(), rows(&crawl).pop().unwrap().1), (6, Verdict::Excluded));
    }

    #[test]
    fn a_site_without_an_end_is_left_at_the_limits_of_time_and_room() {
        let site = Site::new(calendar);
        let (_ctx, crawls) = suite();
        let endless = CrawlOptions { max_depth: 0, ..plain() };
        let began = Instant::now();
        let crawl = crawls.begin(site.service.clone(), &get("/day/1"), endless.clone(), Some(Duration::from_millis(200)), MAX_FOUND).unwrap();
        crawl.wait();
        assert!(began.elapsed() < Duration::from_secs(3) && site.asked().len() > 1);
        assert_eq!((crawl.state(), crawl.note().as_str()), (CrawlState::Finished, TIME_IS_UP));

        // Not the same site: the first crawl may have a request under way.
        let site = Site::new(calendar);
        let crawl = crawls.begin(site.service.clone(), &get("/day/1"), endless, None, 20).unwrap();
        crawl.wait();
        assert_eq!((crawl.state(), crawl.note().as_str(), crawl.found(0).len(), site.asked().len()), (CrawlState::Finished, FULL, 20, 20));
        // Links to what is known already leave nothing out.
        let site = Site::new(|_| links(&["/", "/a"]));
        let crawl = crawls.begin(site.service.clone(), &get("/"), plain(), None, 2).unwrap();
        crawl.wait();
        assert_eq!((crawl.found(0).len(), crawl.note().as_str()), (2, ""));
        let timed = crawls.start(site.service.clone(), &get("/"), CrawlOptions { max_minutes: 2, ..plain() }).unwrap();
        assert!(timed.until.unwrap().duration_since(began).as_secs() >= 120);
    }

    #[test]
    fn a_crawl_can_be_paused_resumed_and_stopped() {
        let site = Site::new(calendar);
        let (ctx, crawls) = suite();
        let crawl = site.crawl(&crawls, "/day/1", CrawlOptions { max_depth: 0, ..plain() });
        let sent = || site.asked.lock().len();
        // What was under way is answered by then.
        let settle = || {
            thread::sleep(Duration::from_millis(50));
            until(|| ctx.store().size() == sent());
        };
        until(|| sent() > 3);
        crawl.pause();
        assert_eq!(crawl.state(), CrawlState::Paused);
        settle();
        let before = sent();
        thread::sleep(Duration::from_millis(100));
        assert_eq!(sent(), before);
        crawl.resume();
        assert_eq!(crawl.state(), CrawlState::Running);
        until(|| sent() > before + 3);

        crawl.pause();
        crawl.stop();
        crawl.wait();
        settle();
        let before = sent();
        crawl.resume();
        crawl.pause();
        thread::sleep(Duration::from_millis(100));
        assert_eq!((sent(), crawl.state()), (before, CrawlState::Stopped));
        assert!(crawl.live.lock().queue.is_empty());
        assert_eq!(crawls.all().len(), 1);
        crawls.remove(crawl.id());
        assert!(crawls.all().is_empty());
    }

    #[test]
    fn a_stop_does_not_wait_for_a_slow_page() {
        for (remove, forget) in [(false, false), (false, true), (true, true)] {
            let (go, wait) = mpsc::channel::<()>();
            let wait = Mutex::new(wait);
            let site = Site::new(move |_| {
                let _ = wait.lock().recv();
                links(&["/next"])
            });
            let (ctx, crawls) = suite();
            let crawl = site.crawl(&crawls, "/slow", plain());
            until(|| site.asked().len() == 1);
            let began = Instant::now();
            if remove {
                crawls.remove(crawl.id());
            }
            if forget {
                crawls.clear()
            } else {
                crawl.stop()
            }
            crawl.wait();
            assert!(began.elapsed() < Duration::from_secs(1));
            assert_eq!((crawl.state(), crawl.progress()), (CrawlState::Stopped, Progress { done: 0, total: 1 }));

            // What was sent is in the history all the same, unless another project has taken its place.
            go.send(()).unwrap();
            until(|| crawl.progress().done == 1);
            assert_eq!(ctx.store().size(), usize::from(!forget));
            assert_eq!(rows(&crawl), [("GET /slow".into(), Verdict::Seed, 200, "Not read, as the crawl was over".into())]);
            assert_eq!(site.asked(), ["GET /slow"]);
        }
    }

    #[test]
    fn the_time_limit_does_not_wait_for_a_slow_page() {
        let (go, wait) = mpsc::channel::<()>();
        let wait = Mutex::new(wait);
        let site = Site::new(move |_| {
            let _ = wait.lock().recv();
            page("")
        });
        let (_ctx, crawls) = suite();
        // The one thread waits for the page, so none looks at the clock.
        let options = CrawlOptions { pool: one_at_a_time("crawl time"), ..plain() };
        let crawl = crawls.begin(site.service.clone(), &get("/"), options, Some(Duration::from_millis(100)), MAX_FOUND).unwrap();
        until(|| crawl.state() == CrawlState::Finished);
        crawl.wait();
        assert_eq!((crawl.progress().done, crawl.note().as_str()), (0, TIME_IS_UP));
        go.send(()).unwrap();
    }

    #[test]
    fn a_listener_may_call_back_in() {
        let site = Site::new(calendar);
        let (_ctx, crawls) = suite();
        let calls = Arc::new(AtomicU64::new(0));
        let (counted, weak) = (Arc::clone(&calls), Arc::downgrade(&crawls));
        crawls.listen(move || {
            // More would be one call in another without an end.
            assert!(counted.fetch_add(1, Ordering::SeqCst) < 100);
            for crawl in weak.upgrade().iter().flat_map(|crawls| crawls.all()) {
                crawl.pause();
                crawl.stop();
            }
        });
        let crawl = site.crawl(&crawls, "/day/1", plain());
        assert_eq!(crawl.state(), CrawlState::Stopped);
        let before = calls.load(Ordering::SeqCst);
        crawls.remove(crawl.id());
        crawls.remove(crawl.id());
        // The list is another, though the crawl was over.
        assert!(calls.load(Ordering::SeqCst) > before);
        until(|| Arc::strong_count(&crawl) == 1);
        assert!(calls.load(Ordering::SeqCst) < 100);
    }

    #[test]
    fn a_crawl_stops_with_what_it_belongs_to() {
        let site = Site::new(calendar);
        let endless = CrawlOptions { max_depth: 0, ..plain() };
        let (_ctx, crawls) = suite();
        let crawl = site.crawl(&crawls, "/", endless.clone());
        drop(crawls);
        assert_eq!(crawl.state(), CrawlState::Stopped);

        let (ctx, crawls) = suite();
        let (running, paused) = (site.crawl(&crawls, "/", endless.clone()), site.crawl(&crawls, "/", endless));
        paused.pause();
        drop(ctx);
        running.wait();
        paused.wait();
        assert_eq!([running.state(), paused.state()], [CrawlState::Stopped; 2]);
        assert_eq!(crawls.start(site.service.clone(), &get("/"), plain()).err().unwrap(), "The project is closed.");
    }

    #[test]
    fn a_page_cannot_write_more_than_the_request_it_leads_to() {
        let (go, wait) = mpsc::channel::<()>();
        let wait = Mutex::new(wait);
        let site = Site::new(move |request| {
            if request.path() == "/" {
                let _ = wait.lock().recv();
            }
            page("")
        });
        let (_ctx, crawls) = suite();
        let crawl = site.crawl(&crawls, "/", plain());
        let lead = |method: &str, path: &str| Lead { method: method.into(), ..Lead::get(site.url(path)) };
        let leads = vec![lead("GET /x HTTP/1.1\r\nX", "/no"), Lead { body: "\u{e9}=1".into(), ..lead("PUT", "/put") }];
        crawl.admit(leads, 1, Some("http://127.0.0.1/".into()));
        go.send(()).unwrap();
        crawl.wait();
        assert_eq!(site.asked(), ["GET /", "PUT /put"]);
        assert_eq!(crawl.progress(), Progress { done: 2, total: 2 });
        let put = site.request("/put");
        let field = |name: &str| put.headers(name).join("|");
        assert_eq!(["Host", "Content-Length", "Content-Type"].map(field), [format!("127.0.0.1:{}", site.service.port()), "4".into(), FORM.into()]);
        assert_eq!(put.body(), "\u{e9}=1".as_bytes());

        for (method, body, length) in [
            ("POST", "", Some("0")),
            ("POST", "foo=bar", Some("7")),
            ("POST", "foo=bar&bar=foo", Some("15")),
            ("GET", "", None),
            ("DELETE", "", None),
            ("HEAD", "", None),
            ("TRACE", "", None),
        ] {
            let job = Job { row: 0, number: 0, lead: Lead { body: body.into(), ..lead(method, "/x") }, depth: 1, from: None };
            assert_eq!(crawl.request(&job, &site.service).header("Content-Length").as_deref(), length, "{method} {body}");
        }
    }

    #[test]
    fn a_failure_is_told_in_its_row_and_not_recorded() {
        let site = Site::new(|request| {
            if request.path() == "/" {
                links(&["/broken", "/fine"])
            } else if request.path() == "/broken" {
                String::new()
            } else {
                page("")
            }
        });
        let (ctx, crawls) = suite();
        let crawl = site.crawl(&crawls, "/", plain());
        crawl.wait();
        let rows_of = rows(&crawl);
        assert!(rows_of[1].0 == "GET /broken" && rows_of[1].2 == 0 && !rows_of[1].3.is_empty(), "{rows_of:?}");
        assert_eq!((crawl.state(), crawl.progress(), ctx.store().size()), (CrawlState::Finished, Progress { done: 3, total: 3 }, 2));

        let closed = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let crawl = crawls.start(HttpService::new("127.0.0.1", closed.into(), false), &get("/"), plain()).unwrap();
        crawl.wait();
        assert!(crawl.found(0)[0].note.contains("failed to connect"));
        assert_eq!((crawl.state(), ctx.store().size()), (CrawlState::Finished, 2));
    }

    #[test]
    fn an_answer_that_asks_for_it_slows_the_crawl_down() {
        let site = Site::new(|request| match request.path().as_str() {
            "/" => links(&["/busy", "/then"]),
            "/busy" => answer("429 Too Many Requests\r\nContent-Type: text/html", ""),
            _ => page(""),
        });
        let (_ctx, crawls) = suite();
        let began = Instant::now();
        site.crawl(&crawls, "/", CrawlOptions { pool: one_at_a_time("crawl throttle"), ..plain() }).wait();
        assert_eq!(site.asked(), ["GET /", "GET /busy", "GET /then"]);
        assert!(began.elapsed() >= Duration::from_secs(1));
    }

    #[test]
    fn a_view_can_follow_the_changes() {
        let site = Site::new(|request| if request.path() == "/" { links(&["/a", "/b", "/logout"]) } else { page("") });
        let (_ctx, crawls) = suite();
        let calls = Arc::new(AtomicU64::new(0));
        let counted = Arc::clone(&calls);
        crawls.listen(move || {
            counted.fetch_add(1, Ordering::SeqCst);
            panic!("a listener may do that");
        });
        let crawl = site.crawl(&crawls, "/", plain());
        let (mut since, mut view) = (0, Vec::<Found>::new());
        loop {
            let over = crawl.live.lock().is_over();
            let (next, changed) = crawl.changes(since);
            for (row, found) in changed {
                match view.get_mut(row) {
                    Some(old) => *old = found,
                    None => {
                        assert_eq!(row, view.len());
                        view.push(found);
                    }
                }
            }
            since = next;
            if over {
                break;
            }
        }
        let seen = |rows: &[Found]| rows.iter().map(|row| (row.url.clone(), row.entry.as_ref().map(|entry| entry.number()))).collect::<Vec<_>>();
        assert_eq!((seen(&view), view.len()), (seen(&crawl.found(0)), 4));
        assert_eq!((crawl.changes(since).1.len(), crawl.changes(usize::MAX).1.len(), crawl.found(3).len(), crawl.found(9).len()), (0, 0, 1, 0));
        assert!(calls.load(Ordering::SeqCst) > 4);
    }

    #[test]
    fn a_panic_ends_neither_the_crawl_nor_its_count() {
        struct Panics;
        impl MessageStoreListener for Panics {
            fn entry_added(&self, e: &Arc<LogEntry>) {
                assert!(e.request_path() != "/bad", "on purpose");
            }
            fn entry_updated(&self, _: &Arc<LogEntry>) {}
        }
        let site = Site::new(|request| if request.path() == "/" { links(&["/bad", "/good"]) } else { page("") });
        let (ctx, crawls) = suite();
        ctx.store().add_listener(Arc::new(Panics));
        let crawl = site.crawl(&crawls, "/", CrawlOptions { pool: one_at_a_time("crawl panic"), ..plain() });
        crawl.wait();
        assert_eq!((crawl.state(), crawl.progress()), (CrawlState::Finished, Progress { done: 3, total: 3 }));
        assert_eq!(rows(&crawl)[1].3, "The crawler failed here.");
    }

    #[test]
    fn a_start_that_cannot_be_crawled_is_refused_in_words() {
        let (_ctx, crawls) = suite();
        let service = |host: &str| HttpService::new(host, 80, false);
        for (host, path, exclude, expected) in [
            ("a.test", "/", "(", "This is not a regular expression: ("),
            ("a.test", "/x", ".*/x", "The start is one of the addresses that the crawl is to leave alone: http://a.test/x"),
            ("a.test", "/login", ".*/login", "The start is one of the addresses that the crawl is to leave alone: http://a.test/login"),
            ("", "/", "", "This is not an address that can be crawled: http:///"),
            ("a b", "/", "", "This is not an address that can be crawled: http://a b/"),
        ] {
            let options = CrawlOptions { exclude: vec![exclude.into()], ..Default::default() };
            assert_eq!(crawls.start(service(host), &get(path), options).err().as_deref(), Some(expected));
        }
        assert!(crawls.all().is_empty());
    }

    #[test]
    fn the_start_is_fetched_as_it_was_chosen() {
        let site = Site::new(|_| links(&["/login?a=1&b=2&sid=other", "/login?b=2&a=1"]));
        let (_ctx, crawls) = suite();
        for (target, sent, rows) in
            [("/login?b=2&sid=mine&a=1", "GET /login?b=2&sid=mine&a=1", 1), ("http://x/login?b=2&a=1#there", "GET /login?b=2&a=1", 1), ("/a\u{c3}\u{a9}", "GET /a%C3%A9", 2)]
        {
            site.asked.lock().clear();
            let crawl = crawls.start(site.service.clone(), &HttpMessage::new(Bytes::bytes(&format!("GET {target} HTTP/1.1\r\n\r\n"))), plain()).unwrap();
            crawl.wait();
            assert_eq!((site.asked(), crawl.found(0).len()), (vec![sent.to_string()], rows), "{target}");
        }
    }

    #[test]
    fn the_case_of_the_host_does_not_count() {
        let site = Site::new(|request| if request.path() == "/" { links(&["/robots.txt", "/sitemap.xml", "/"]) } else { page("") });
        let (_ctx, crawls) = suite();
        crawls.start(HttpService::new("LocalHost", site.service.port(), false), &get("/"), CrawlOptions::default()).unwrap().wait();
        assert_eq!(site.asked(), ["GET /", "GET /robots.txt", "GET /sitemap.xml"]);
    }

    #[test]
    fn an_ipv6_host_is_written_in_brackets() {
        let Some(site) = Site::at("[::1]", |request| if request.path() == "/" { links(&["next"]) } else { page("") }) else { return };
        let (_ctx, crawls) = suite();
        site.crawl(&crawls, "/", plain()).wait();
        assert_eq!(site.request("/next").header("Host"), Some(format!("[::1]:{}", site.service.port())));
    }

    #[test]
    fn a_crawl_looks_for_files_that_name_others() {
        let all = CrawlOptions { svn: true, git: true, ds_store: true, ..Default::default() };
        let seeds = |start: &str, options: &CrawlOptions| {
            let site = HttpService::parse(start).unwrap().url();
            seeds(start, options).into_iter().map(|lead| lead.url.strip_prefix(&site).unwrap().to_string()).collect::<Vec<_>>()
        };
        assert_eq!(seeds("https://a.test:8443/b/c?d=/e/", &all), ["/robots.txt", "/sitemap.xml", "/b/.svn/entries", "/b/.svn/wc.db", "/b/.git/index", "/b/.DS_Store"]);
        assert_eq!(seeds("http://a.test/.svn/x", &all), ["/robots.txt", "/sitemap.xml", "/.svn/.git/index", "/.svn/.DS_Store"]);
        assert_eq!(seeds("http://a.test/.git/index", &all), ["/robots.txt", "/sitemap.xml", "/.git/.svn/entries", "/.git/.svn/wc.db", "/.git/.DS_Store"]);
        assert_eq!(seeds("http://a.test/", &CrawlOptions { robots: false, ..Default::default() }), ["/sitemap.xml"]);
    }
}
