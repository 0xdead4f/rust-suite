use parking_lot::{ReentrantMutex, RwLock};
use rand::Rng;
use std::cell::RefCell;
use std::fmt;
use std::sync::{Arc, LazyLock};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DelayMode {
    #[default]
    Fixed,
    Random,
    Increment,
}

#[derive(Clone, Debug)]
struct PoolState {
    name: String,
    limit_concurrent: bool,
    concurrent: i32,
    delay_on: bool,
    delay_ms: i32,
    delay_mode: DelayMode,
    increment_ms: i32,
    throttle_on: bool,
    throttle_429: bool,
    throttle_503: bool,
    throttle_other: String,
}

/// How many requests a task may have in flight at once, and how it paces them. Pools are edited in
/// place: call [`ResourcePool::changed`] afterwards so the views refresh.
#[derive(Debug)]
pub struct ResourcePool {
    state: RwLock<PoolState>,
}

impl ResourcePool {
    pub const DEFAULT_NAME: &'static str = "Default resource pool";

    pub fn new(name: &str) -> ResourcePool {
        ResourcePool {
            state: RwLock::new(PoolState {
                name: name.to_string(),
                limit_concurrent: true,
                concurrent: 10,
                delay_on: false,
                delay_ms: 0,
                delay_mode: DelayMode::Fixed,
                increment_ms: 0,
                throttle_on: false,
                throttle_429: true,
                throttle_503: false,
                throttle_other: String::new(),
            }),
        }
    }

    pub fn default_pool() -> ResourcePool {
        let p = ResourcePool::new(Self::DEFAULT_NAME);
        p.state.write().throttle_on = true;
        p
    }

    pub fn name(&self) -> String {
        self.state.read().name.clone()
    }
    pub fn set_name(&self, n: &str) {
        self.state.write().name = n.to_string();
    }
    pub fn limit_concurrent(&self) -> bool {
        self.state.read().limit_concurrent
    }
    pub fn set_limit_concurrent(&self, b: bool) {
        self.state.write().limit_concurrent = b;
    }
    pub fn concurrent(&self) -> i32 {
        self.state.read().concurrent
    }
    pub fn set_concurrent(&self, n: i32) {
        self.state.write().concurrent = n.max(1);
    }
    pub fn delay_on(&self) -> bool {
        self.state.read().delay_on
    }
    pub fn set_delay_on(&self, b: bool) {
        self.state.write().delay_on = b;
    }
    pub fn delay_ms(&self) -> i32 {
        self.state.read().delay_ms
    }
    pub fn set_delay_ms(&self, ms: i32) {
        self.state.write().delay_ms = ms.max(0);
    }
    pub fn delay_mode(&self) -> DelayMode {
        self.state.read().delay_mode
    }
    pub fn set_delay_mode(&self, m: DelayMode) {
        self.state.write().delay_mode = m;
    }
    pub fn increment_ms(&self) -> i32 {
        self.state.read().increment_ms
    }
    pub fn set_increment_ms(&self, ms: i32) {
        self.state.write().increment_ms = ms.max(0);
    }
    pub fn throttle_on(&self) -> bool {
        self.state.read().throttle_on
    }
    pub fn set_throttle_on(&self, b: bool) {
        self.state.write().throttle_on = b;
    }
    pub fn throttle_429(&self) -> bool {
        self.state.read().throttle_429
    }
    pub fn set_throttle_429(&self, b: bool) {
        self.state.write().throttle_429 = b;
    }
    pub fn throttle_503(&self) -> bool {
        self.state.read().throttle_503
    }
    pub fn set_throttle_503(&self, b: bool) {
        self.state.write().throttle_503 = b;
    }
    pub fn throttle_other(&self) -> String {
        self.state.read().throttle_other.clone()
    }
    pub fn set_throttle_other(&self, s: Option<&str>) {
        self.state.write().throttle_other = s.unwrap_or("").to_string();
    }

    pub fn effective_concurrent(&self) -> i32 {
        let s = self.state.read();
        if s.limit_concurrent { s.concurrent } else { 50 }
    }

    /// Milliseconds a worker waits before the task's next request, when `sent` have gone before it:
    /// the delay, and a back-off that doubles with each answer in a row (`throttled`) that asked for one.
    pub fn wait_ms(&self, sent: i32, throttled: u32) -> i64 {
        let s = self.state.read();
        let delay = i64::from(s.delay_ms);
        let delay = match s.delay_mode {
            _ if !s.delay_on => 0,
            DelayMode::Fixed => delay,
            DelayMode::Random => rand::rng().random_range(delay / 2..=delay + delay / 2),
            DelayMode::Increment => delay + i64::from(s.increment_ms) * i64::from(sent),
        };
        let back_off = if throttled == 0 { 0 } else { 1000 << (throttled - 1).min(5) };
        delay + back_off
    }

    /// Whether a response with this status asks for a slower pace.
    pub fn throttles(&self, status: i32) -> bool {
        let s = self.state.read();
        let listed = || s.throttle_other.split(|c: char| !c.is_ascii_digit()).any(|code| code.parse() == Ok(status));
        s.throttle_on && (status == 429 && s.throttle_429 || status == 503 && s.throttle_503 || listed())
    }

    pub fn request_delay_text(&self) -> String {
        let s = self.state.read();
        if !s.delay_on {
            return String::new();
        }
        format!("{} ms", s.delay_ms)
    }
    pub fn random_delay_text(&self) -> String {
        let s = self.state.read();
        if s.delay_on && s.delay_mode == DelayMode::Random { "Yes" } else { "" }.to_string()
    }
    pub fn delay_increment_text(&self) -> String {
        let s = self.state.read();
        if s.delay_on && s.delay_mode == DelayMode::Increment { format!("{} ms", s.increment_ms) } else { String::new() }
    }
    pub fn auto_throttle_text(&self) -> String {
        if self.state.read().throttle_on { "Yes" } else { "No" }.to_string()
    }

    pub fn all() -> Vec<Arc<ResourcePool>> {
        REGISTRY.lock().borrow().clone()
    }

    pub fn by_name(name: &str) -> Arc<ResourcePool> {
        let g = REGISTRY.lock();
        let pools = g.borrow();
        by_name_or_none(&pools, name).unwrap_or_else(|| Arc::clone(&pools[0]))
    }

    pub fn add(p: Arc<ResourcePool>) {
        let g = REGISTRY.lock();
        {
            let mut pools = g.borrow_mut();
            let name = p.name();
            let base = if name.trim().is_empty() { "Resource pool".to_string() } else { name };
            let mut n = base.clone();
            let mut i = 2;
            while by_name_or_none(&pools, &n).is_some() {
                n = format!("{base} {i}");
                i += 1;
            }
            p.set_name(&n);
            pools.push(p);
        }
        Self::changed();
    }

    pub fn remove(p: &Arc<ResourcePool>) {
        if p.name() == Self::DEFAULT_NAME {
            return;
        }
        let g = REGISTRY.lock();
        {
            let mut pools = g.borrow_mut();
            if let Some(i) = pools.iter().position(|x| Arc::ptr_eq(x, p)) {
                pools.remove(i);
            }
        }
        Self::changed();
    }

    /// `r` is told of each change until it returns false.
    pub fn add_listener(r: Arc<dyn Fn() -> bool + Send + Sync>) {
        LISTENERS.lock().borrow_mut().push(r);
    }

    /// Called with the registry still held; it is reentrant, so a listener may read it.
    pub fn changed() {
        LISTENERS.lock().borrow_mut().retain(|l| l());
    }
}

impl fmt::Display for ResourcePool {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.state.read().name)
    }
}

fn by_name_or_none(pools: &[Arc<ResourcePool>], name: &str) -> Option<Arc<ResourcePool>> {
    pools.iter().find(|p| p.state.read().name == name).cloned()
}

// Reentrant, so a listener run from `add` may call `all`.
static REGISTRY: LazyLock<ReentrantMutex<RefCell<Vec<Arc<ResourcePool>>>>> = LazyLock::new(|| ReentrantMutex::new(RefCell::new(vec![Arc::new(ResourcePool::default_pool())])));
type Listener = Arc<dyn Fn() -> bool + Send + Sync>;
static LISTENERS: LazyLock<ReentrantMutex<RefCell<Vec<Listener>>>> = LazyLock::new(|| ReentrantMutex::new(RefCell::new(Vec::new())));
