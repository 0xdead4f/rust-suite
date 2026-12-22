//! The attacks that have a window, for the agent to start, follow and steer beside the user.

use super::attack_engine::{AttackEngine, AttackWindow, Options};
use super::attack_type::AttackType;
use super::response_grep::ResponseGrep;
use super::result::Result as AttackResult;
use crate::core::{HttpMode, HttpService, ResourcePool, SuiteContext};
use parking_lot::{Mutex, MutexGuard};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, Weak};

/// The open Intruder, as the agent drives it. Not for the UI thread, which does what is asked here.
pub trait LiveIntruder: Send + Sync {
    /// Each tab's id, with its row as the project keeps it ([`IntruderTool::S_TITLE`](super::IntruderTool) and on).
    fn tabs(&self) -> Vec<(u64, [String; 5])>;

    /// Opens a tab of this row beside the others.
    fn open(&self, row: [String; 5]);

    /// Starts the attack in a window of its own. `None` when there can be no window.
    fn start(&self, plan: Plan) -> Option<Arc<Attack>>;
}

/// All that an attack needs to start.
pub struct Plan {
    pub svc: HttpService,
    pub marked: String,
    pub update_host: bool,
    pub type_: AttackType,
    pub positions: i32,
    /// For each payload set, or for each position.
    pub payloads: Vec<Vec<String>>,
    pub grep: ResponseGrep,
    pub options: Options,
    pub follow: bool,
    pub http2: bool,
    pub pool: Arc<ResourcePool>,
    /// The same as the panes hold it, for the attack's window.
    pub config: BTreeMap<String, String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Running,
    Paused,
    Stopped,
    Finished,
}

pub struct Progress {
    pub phase: Phase,
    /// The user paused it, so it is theirs to resume.
    pub held: bool,
    pub total: usize,
    pub results: Vec<AttackResult>,
}

/// Follows an attack for [`Attack::progress`] on its way to the window.
struct Log {
    progress: Mutex<Progress>,
    window: Arc<dyn AttackWindow>,
}

// The window is told under the lock, so that it hears of the changes in their order.
impl AttackWindow for Log {
    fn set_total(&self, total: usize) {
        let mut p = self.progress.lock();
        p.total = total;
        self.window.set_total(total);
    }

    fn add_result(&self, result: AttackResult) {
        let mut p = self.progress.lock();
        p.results.push(result.clone());
        self.window.add_result(result);
    }

    fn finished(&self) {
        let mut p = self.progress.lock();
        if p.phase == Phase::Stopped {
            return;
        }
        p.phase = Phase::Finished;
        self.window.finished();
    }

    fn auto_paused(&self, number: i32) {
        let mut p = self.progress.lock();
        if p.phase == Phase::Stopped {
            return;
        }
        (p.phase, p.held) = (Phase::Paused, true);
        self.window.auto_paused(number);
    }
}

pub struct Attack {
    pub number: i32,
    pub svc: HttpService,
    pub marked: String,
    pub type_: AttackType,
    /// The columns that the response matching adds.
    pub columns: Vec<String>,
    /// Held to the scope: the agent started it.
    pub in_scope_only: bool,
    log: Arc<Log>,
    engine: AttackEngine,
}

static NUMBER: AtomicI32 = AtomicI32::new(0);
/// A window holds its attack, so one that is closed takes its results with it.
static ATTACKS: Mutex<Vec<Weak<Attack>>> = Mutex::new(Vec::new());

impl Attack {
    /// For the next attack and its window's title.
    pub fn next_number() -> i32 {
        NUMBER.fetch_add(1, Ordering::SeqCst) + 1
    }

    pub fn start(number: i32, plan: Plan, mode: HttpMode, ctx: Arc<SuiteContext>, window: Arc<dyn AttackWindow>) -> Arc<Attack> {
        let Plan { svc, marked, type_, positions, payloads, grep, options, follow, pool, .. } = plan;
        let (columns, in_scope_only, threads) = (grep.column_names(), options.in_scope_only, pool.effective_concurrent().max(1));
        let log = Arc::new(Log { progress: Mutex::new(Progress { phase: Phase::Running, held: false, total: 0, results: Vec::new() }), window });
        let engine = AttackEngine::new(ctx, svc.clone(), marked.clone(), type_, positions, payloads, grep, threads, follow, pool, mode, log.clone(), options);
        let attack = Arc::new(Attack { number, svc, marked, type_, columns, in_scope_only, log, engine });
        let mut attacks = ATTACKS.lock();
        attacks.retain(|a| a.strong_count() > 0);
        attacks.push(Arc::downgrade(&attack));
        drop(attacks);
        attack.engine.start();
        attack
    }

    /// Hold it briefly: the attack waits.
    pub fn progress(&self) -> MutexGuard<'_, Progress> {
        self.log.progress.lock()
    }

    /// Does nothing once the attack is over. False when the agent would resume what the user paused.
    pub fn set_paused(&self, on: bool, by_user: bool) -> bool {
        let mut p = self.progress();
        if !on && !by_user && p.held {
            return false;
        }
        if matches!(p.phase, Phase::Running | Phase::Paused) {
            (p.phase, p.held) = if on { (Phase::Paused, by_user || p.held) } else { (Phase::Running, false) };
            self.engine.set_paused(on);
            self.log.window.paused(on);
        }
        true
    }

    /// Does nothing once the attack is over.
    pub fn stop(&self) {
        let mut p = self.progress();
        if matches!(p.phase, Phase::Running | Phase::Paused) {
            p.phase = Phase::Stopped;
            self.engine.stop();
            self.log.window.stopped();
        }
    }
}

/// Those whose windows are open, the oldest first.
pub fn attacks() -> Vec<Arc<Attack>> {
    ATTACKS.lock().iter().filter_map(Weak::upgrade).collect()
}

/// For another project: the attacks of this one end, and only their windows know of them.
pub fn forget_attacks() {
    let all = std::mem::take(&mut *ATTACKS.lock());
    all.iter().filter_map(Weak::upgrade).for_each(|a| a.stop());
}
