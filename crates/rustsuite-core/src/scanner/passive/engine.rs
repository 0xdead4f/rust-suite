//! The passive scanner: what the tools record goes through the passive rules, on threads of its own.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Weak};
use std::thread;
use std::time::Duration;

use parking_lot::{Condvar, Mutex};

use super::{RULES, Rule};
use crate::core::{CopyOnWriteList, Debug, LogEntry, MessageStoreListener, Settings, SuiteContext};
use crate::crawler;
use crate::issues::Issues;
use crate::scanner::{Exchange, Hit, Maturity, Threshold};

/// Those whose traffic is what a browser or the user would send. The Intruder and the agent try out things that would raise
/// more than there is.
const TOOLS: [&str; 3] = ["proxy", "repeater", crawler::TOOL];

/// A larger response is not read, packed or unpacked.
const MAX_BYTES: usize = 8 << 20;

impl Rule {
    fn key(&self) -> String {
        format!("scanner.rule.{}", self.id)
    }

    /// `None` when it is off, as one is that is not a release unless the user turns it on.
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

pub struct PassiveScanner {
    shared: Arc<Shared>,
    listener: Arc<dyn MessageStoreListener>,
}

struct Shared {
    ctx: Weak<SuiteContext>,
    queue: Mutex<Queue>,
    more: Condvar,
    listeners: CopyOnWriteList<dyn Fn() + Send + Sync>,
}

#[derive(Default)]
struct Queue {
    waiting: VecDeque<Arc<LogEntry>>,
    /// The numbers of those that were queued or came with the project, and how long the response was then: a note on one does not
    /// bring it back, but the rest of a stream does.
    known: HashMap<i32, usize>,
    /// Those being scanned. One that has left the history meanwhile is not on it any more.
    working: Vec<Arc<LogEntry>>,
    closed: bool,
}

impl PassiveScanner {
    /// Whether new traffic is scanned.
    pub const ENABLED: &'static str = "scanner.passive";
    /// Whether a scope that is set limits what is scanned.
    pub const IN_SCOPE: &'static str = "scanner.passive.scope";

    pub fn new(ctx: &Arc<SuiteContext>) -> Self {
        let shared = Arc::new(Shared { ctx: Arc::downgrade(ctx), queue: Mutex::default(), more: Condvar::new(), listeners: CopyOnWriteList::default() });
        let threads = thread::available_parallelism().map_or(1, |n| (n.get() / 4).clamp(1, 4));
        for _ in 0..threads {
            let shared = shared.clone();
            if let Err(e) = thread::Builder::new().name("passive-scan".into()).spawn(move || shared.work()) {
                Debug::log(&format!("no thread for the passive scanner: {e}"));
            }
        }
        let listener: Arc<dyn MessageStoreListener> = Arc::new(Traffic(shared.clone()));
        ctx.store().add_listener(listener.clone());
        PassiveScanner { shared, listener }
    }

    /// `f` is called on any thread, after each exchange that was scanned.
    pub fn listen(&self, f: impl Fn() + Send + Sync + 'static) {
        self.shared.listeners.add(Arc::new(f));
    }

    /// Scan `entries` now, those too that were scanned before. Gives how many there are to scan.
    pub fn scan(&self, entries: &[Arc<LogEntry>]) -> usize {
        let Some(ctx) = self.shared.ctx.upgrade() else { return 0 };
        let mut queue = self.shared.queue.lock();
        let before = queue.waiting.len();
        for e in entries.iter().filter(|e| fit(e) && wanted(&ctx, e)) {
            queue.known.insert(e.number(), e.response_body_bytes());
            queue.waiting.push_back(e.clone());
        }
        self.shared.more.notify_all();
        queue.waiting.len() - before
    }

    /// How many exchanges are still to be scanned.
    pub fn left(&self) -> usize {
        let queue = self.shared.queue.lock();
        queue.waiting.len() + queue.working.len()
    }
}

impl Drop for PassiveScanner {
    fn drop(&mut self) {
        let mut queue = self.shared.queue.lock();
        queue.closed = true;
        queue.waiting.clear();
        self.shared.more.notify_all();
        drop(queue);
        if let Some(ctx) = self.shared.ctx.upgrade() {
            ctx.store().remove_listener(&self.listener);
        }
    }
}

struct Traffic(Arc<Shared>);

impl MessageStoreListener for Traffic {
    fn entry_added(&self, e: &Arc<LogEntry>) {
        self.0.offer(e);
    }

    /// The response may have come only now.
    fn entry_updated(&self, e: &Arc<LogEntry>) {
        self.0.offer(e);
    }

    /// What a project brings is scanned only when asked for.
    fn reloaded(&self, all: &[Arc<LogEntry>]) {
        let there: HashSet<_> = all.iter().map(Arc::as_ptr).collect();
        let mut queue = self.0.queue.lock();
        queue.waiting.retain(|e| there.contains(&Arc::as_ptr(e)));
        queue.working.retain(|e| there.contains(&Arc::as_ptr(e)));
        queue.known = all.iter().filter(|e| e.has_response()).map(|e| (e.number(), e.response_body_bytes())).collect();
    }
}

/// Whether there is something in it to scan.
fn fit(e: &LogEntry) -> bool {
    e.number() > 0 && e.has_response() && e.response_body_bytes() <= MAX_BYTES
}

/// Whether the settings let it be scanned.
fn wanted(ctx: &SuiteContext, e: &LogEntry) -> bool {
    ctx.scope().is_empty() || !ctx.settings().get_bool(PassiveScanner::IN_SCOPE, true) || ctx.scope().is_entry_in_scope(e)
}

impl Shared {
    /// Called under the lock of the store.
    fn offer(&self, e: &Arc<LogEntry>) {
        if !TOOLS.contains(&e.tool()) || !fit(e) {
            return;
        }
        let Some(ctx) = self.ctx.upgrade() else { return };
        if !ctx.settings().get_bool(PassiveScanner::ENABLED, true) || !wanted(&ctx, e) {
            return;
        }
        let size = e.response_body_bytes();
        let mut queue = self.queue.lock();
        // A save may have cut it short.
        if queue.known.insert(e.number(), size).is_none_or(|was| was < size) {
            queue.waiting.push_back(e.clone());
            self.more.notify_one();
        }
    }

    fn work(&self) {
        while let Some(e) = self.next() {
            let ctx = self.ctx.upgrade();
            // While a project opens, its settings are still to come, and the findings to be emptied.
            while ctx.as_ref().is_some_and(|ctx| ctx.restoring()) {
                thread::sleep(Duration::from_millis(5));
            }
            let hits = ctx.as_ref().map(|ctx| scan(ctx.settings(), &e)).unwrap_or_default();
            let mut queue = self.queue.lock();
            // It is not there if another project was opened meanwhile, and none is until all is reported. Only one goes: another
            // thread may be at it too, for the rest of a stream.
            if let Some(i) = queue.working.iter().position(|w| Arc::ptr_eq(w, &e)) {
                queue.working.swap_remove(i);
                if let Some(ctx) = &ctx {
                    hits.into_iter().for_each(|hit| hit.report(ctx, &e));
                }
            }
            drop(queue);
            drop(ctx);
            self.listeners.snapshot().iter().for_each(|f| f());
        }
    }

    /// Waits for one. `None` when the scanner is gone.
    fn next(&self) -> Option<Arc<LogEntry>> {
        let mut queue = self.queue.lock();
        loop {
            if queue.closed {
                return None;
            }
            if let Some(e) = queue.waiting.pop_front() {
                queue.working.push(e.clone());
                return Some(e);
            }
            self.more.wait(&mut queue);
        }
    }
}

/// What the rules that are on find in it.
fn scan(settings: &Settings, e: &LogEntry) -> Vec<Hit> {
    let mut hits = Vec::new();
    let Ok(Some(exchange)) = Debug::catch(|| Exchange::of(e)) else { return hits };
    if exchange.header("Content-Encoding").is_some() && exchange.body().len() > MAX_BYTES {
        return hits;
    }
    for rule in RULES.iter() {
        let Some(threshold) = rule.threshold(settings) else { continue };
        // One rule that fails takes no other with it.
        if Debug::catch(|| (rule.check)(&exchange, threshold, &mut hits)).is_err() {
            Debug::log(&format!("passive rule {} failed on #{}", rule.id, e.number()));
        }
    }
    // An issue has only so many places, and some rules raise something for every number on a page.
    let mut seen: HashMap<_, usize> = HashMap::new();
    hits.retain(|hit| {
        let n = seen.entry((hit.kind.id, hit.name.clone())).or_default();
        *n += 1;
        *n <= Issues::MAX_PLACES
    });
    hits
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;
    use crate::core::{HttpMessage, HttpService};

    /// The settings are those of all tests here.
    static SETTINGS: Mutex<()> = Mutex::new(());
    const PAGE: &str = "HTTP/1.1 200 OK\r\nX-Powered-By: PHP/5.4.1\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<p>Hello</p>";
    const POWERED_BY: &str = "10037";

    fn sent(ctx: &SuiteContext, tool: &str, host: &str, response: Option<&str>) -> Arc<LogEntry> {
        let request = HttpMessage::new(format!("GET / HTTP/1.1\r\nHost: {host}\r\n\r\n").into_bytes());
        let e = Arc::new(LogEntry::new(tool, HttpService::new(host, 80, false), request));
        if let Some(response) = response {
            e.set_response(HttpMessage::new(response.as_bytes().to_vec()));
        }
        ctx.store().add(&e);
        e
    }

    /// The hosts that the rule on X-Powered-By found something on, once all is scanned.
    fn found(ctx: &SuiteContext, scanner: &PassiveScanner) -> Vec<String> {
        let started = Instant::now();
        while scanner.left() > 0 {
            assert!(started.elapsed() < Duration::from_secs(20), "it goes on for ever");
            thread::sleep(Duration::from_millis(2));
        }
        let all = ctx.issues().all();
        let mut hosts: Vec<_> = all.iter().filter(|i| i.rule.as_deref() == Some(POWERED_BY)).map(|i| HttpService::parse(&i.finding.url).unwrap().host().to_string()).collect();
        hosts.sort();
        hosts
    }

    #[test]
    fn what_a_browser_or_the_user_sends_is_scanned_once_it_is_answered() {
        let _alone = SETTINGS.lock();
        Settings::in_memory();
        let ctx = SuiteContext::new();
        let scanner = PassiveScanner::new(&ctx);
        for tool in ["proxy", "repeater", crawler::TOOL, "intruder", "agent"] {
            sent(&ctx, tool, tool, Some(PAGE));
        }
        let late = sent(&ctx, "proxy", "late", None);
        assert_eq!(found(&ctx, &scanner), ["crawler", "proxy", "repeater"]);
        late.set_response(HttpMessage::new(PAGE.as_bytes().to_vec()));
        ctx.store().updated(&late);
        assert_eq!(found(&ctx, &scanner), ["crawler", "late", "proxy", "repeater"]);

        ctx.issues().clear();
        late.set_notes("Look at this");
        ctx.store().updated(&late);
        assert!(found(&ctx, &scanner).is_empty(), "a note does not bring it back");
        // As the rest of a stream does.
        late.set_response(HttpMessage::new(format!("{PAGE} and more").into_bytes()));
        ctx.store().updated(&late);
        assert_eq!(found(&ctx, &scanner), ["late"]);
        ctx.issues().clear();
        assert_eq!(scanner.scan(&ctx.store().all()), 6);
        assert_eq!(found(&ctx, &scanner), ["agent", "crawler", "intruder", "late", "proxy", "repeater"], "asked to, it scans all there is");
    }

    #[test]
    fn the_settings_and_the_scope_say_what_is_scanned() {
        let _alone = SETTINGS.lock();
        Settings::in_memory();
        let ctx = SuiteContext::new();
        let scanner = PassiveScanner::new(&ctx);
        let rule = RULES.iter().find(|r| r.id.to_string() == POWERED_BY).unwrap();
        let s = ctx.settings();
        s.set_bool(PassiveScanner::ENABLED, false);
        sent(&ctx, "proxy", "a", Some(PAGE));
        s.set_bool(PassiveScanner::ENABLED, true);
        rule.set_threshold(s, None);
        sent(&ctx, "proxy", "b", Some(PAGE));
        assert!(found(&ctx, &scanner).is_empty());
        rule.set_threshold(s, Some(Threshold::Low));
        assert_eq!(rule.threshold(s), Some(Threshold::Low));
        ctx.scope().include_url(&HttpService::new("c", 80, false), None, true);
        sent(&ctx, "proxy", "c", Some(PAGE));
        sent(&ctx, "proxy", "d", Some(PAGE));
        assert_eq!(found(&ctx, &scanner), ["c"]);
        s.set_bool(PassiveScanner::IN_SCOPE, false);
        sent(&ctx, "proxy", "e", Some(PAGE));
        assert_eq!(found(&ctx, &scanner), ["c", "e"]);
        for key in [PassiveScanner::ENABLED, PassiveScanner::IN_SCOPE, &rule.key()] {
            s.remove(key);
        }
    }

    #[test]
    fn a_rule_that_is_not_a_release_is_off_unless_it_is_turned_on() {
        let _alone = SETTINGS.lock();
        Settings::in_memory();
        let ctx = SuiteContext::new();
        for rule in RULES.iter() {
            assert_eq!(rule.threshold(ctx.settings()), (rule.maturity == Maturity::Release).then_some(Threshold::Medium), "{}", rule.id);
        }
    }

    #[test]
    fn its_threads_end_with_it() {
        let ctx = SuiteContext::new();
        let scanner = PassiveScanner::new(&ctx);
        let shared = Arc::downgrade(&scanner.shared);
        drop(scanner);
        let started = Instant::now();
        while shared.strong_count() > 0 {
            assert!(started.elapsed() < Duration::from_secs(20));
            thread::sleep(Duration::from_millis(2));
        }
    }
}
