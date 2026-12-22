use super::{CopyOnWriteList, Debug, LogEntry, ProjectStore};
use parking_lot::{Condvar, Mutex, ReentrantMutex};
use std::cell::RefCell;
use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

pub trait MessageStoreListener: Send + Sync {
    fn entry_added(&self, e: &Arc<LogEntry>);
    fn entry_updated(&self, e: &Arc<LogEntry>);
    /// The whole history was replaced: rebuild from `all` in one go, which keeps a large restore fast.
    fn reloaded(&self, _all: &[Arc<LogEntry>]) {}
}

/// The history of every exchange any tool makes. Listeners are told under the lock, which is
/// re-entrant, so they may call back into the store.
pub struct MessageStore {
    /// Held while a change reaches the list and the disk queue, and while the store is switched.
    changing: ReentrantMutex<()>,
    inner: ReentrantMutex<RefCell<Vec<Arc<LogEntry>>>>,
    listeners: CopyOnWriteList<dyn MessageStoreListener>,
    // When set, one background thread writes each entry's messages to disk and drops them from the heap.
    disk: TrafficDisk<(Change, Arc<LogEntry>)>,
    /// The last number the project held when it was opened.
    opened_at: AtomicI32,
}

#[derive(Clone, Copy)]
enum Change {
    Add,
    Update,
    Remove,
}

impl Default for MessageStore {
    fn default() -> Self {
        MessageStore::new()
    }
}

impl MessageStore {
    pub fn new() -> MessageStore {
        MessageStore {
            changing: ReentrantMutex::default(),
            inner: ReentrantMutex::default(),
            listeners: CopyOnWriteList::default(),
            disk: TrafficDisk::new("traffic-offload", |store, (change, e): &(Change, Arc<LogEntry>)| {
                if let Err(ex) = persist(store, *change, e) {
                    Debug::log(&format!("could not persist entry {}: {ex}", e.number()));
                }
            }),
            opened_at: AtomicI32::new(0),
        }
    }

    /// The file is deleted by [`close_store`](Self::close_store).
    pub fn use_disk_store(&self, dir: &Path) {
        if let Err(e) = self.disk.use_disk_store(dir, "traffic-") {
            Debug::log(&format!("could not open disk body store; keeping traffic in memory: {e}"));
        }
    }

    /// Go over to another project: `store`, which holds `entries`, in place of this history. The old
    /// store is drained, and closed by calling what this returns.
    pub(crate) fn open(&self, store: Arc<ProjectStore>, entries: &[Arc<LogEntry>]) -> impl FnOnce() + '_ {
        let _changing = self.changing.lock();
        let last = entries.iter().map(|e| e.number()).fold(0, i32::max);
        LogEntry::count_from(last);
        self.opened_at.store(last, Ordering::SeqCst);
        let close = self.disk.switch(store);
        self.replace_all(entries);
        close
    }

    /// Add what another project held, under numbers of this one. Listeners get one `reloaded` rather
    /// than an event per entry. Returns how many entries have a message that could not be read.
    pub(crate) fn add_all(&self, entries: &[Arc<LogEntry>]) -> usize {
        let mut unread = 0;
        for e in entries {
            e.renumber();
            unread += usize::from(!e.recall());
            self.disk.submit((Change::Add, Arc::clone(e)), e.bytes());
        }
        let _changing = self.changing.lock();
        self.replace_all(&[self.all(), entries.to_vec()].concat());
        unread
    }

    /// Go on recording into `store`, where each of `moved` takes over the place of the copy
    /// beside it. What was recorded, marked or removed since that copy was made is written
    /// there too. The old store is drained, and closed by calling what this returns.
    pub(crate) fn move_to(&self, store: Arc<ProjectStore>, moved: Vec<(Arc<LogEntry>, Arc<LogEntry>)>) -> impl FnOnce() + '_ {
        let _changing = self.changing.lock();
        let close = self.disk.switch(store);
        let now = self.all();
        let mut left: HashSet<_> = now.iter().map(Arc::as_ptr).collect();
        for (e, copy) in moved {
            let marked = e.adopt(&copy);
            if !left.remove(&Arc::as_ptr(&e)) {
                self.disk.submit((Change::Remove, e), 0);
            } else if marked {
                self.disk.submit((Change::Update, e), 0);
            }
        }
        for e in now.into_iter().filter(|e| left.contains(&Arc::as_ptr(e))) {
            e.recall();
            let bytes = e.bytes();
            self.disk.submit((Change::Add, e), bytes);
        }
        close
    }

    /// The disk store backing recorded bodies, or `None` when traffic is kept in memory.
    pub fn disk_store(&self) -> Option<Arc<ProjectStore>> {
        self.disk.store()
    }

    /// Drains the store and closes it, which a WebSocket store may share: see
    /// [`SuiteContext::close_stores`](super::SuiteContext::close_stores).
    pub fn close_store(&self) {
        self.disk.close();
    }

    pub(crate) fn drain(&self) {
        self.disk.drain();
    }

    pub fn add(&self, e: &Arc<LogEntry>) {
        let _changing = self.changing.lock();
        // Made before this project was opened: its number is one an entry here may have.
        if e.number() <= self.opened_at.load(Ordering::SeqCst) {
            e.renumber();
        }
        {
            let guard = self.inner.lock();
            guard.borrow_mut().push(Arc::clone(e));
            // Under the lock, so listeners see entries in list order.
            for l in self.listeners.snapshot().iter() {
                l.entry_added(e);
            }
        }
        // Outside the lock: a disk that cannot keep up slows the recording thread instead of growing the heap.
        self.disk.submit((Change::Add, Arc::clone(e)), e.bytes());
    }

    /// Call it after every change to a recorded entry, notes and highlights included: it writes the
    /// entry to the project file again and tells the listeners.
    pub fn updated(&self, e: &Arc<LogEntry>) {
        // An item known only from a link has no record.
        if e.number() == 0 {
            return;
        }
        {
            let _changing = self.changing.lock();
            // One of a project that was open before is not written into this one.
            let ours = self.inner.lock().borrow().iter().rev().any(|x| Arc::ptr_eq(x, e));
            if ours {
                self.disk.submit((Change::Update, Arc::clone(e)), e.bytes());
            }
        }
        for l in self.listeners.snapshot().iter() {
            l.entry_updated(e);
        }
    }

    pub fn all(&self) -> Vec<Arc<LogEntry>> {
        self.inner.lock().borrow().clone()
    }

    pub fn size(&self) -> usize {
        self.inner.lock().borrow().len()
    }

    pub fn get(&self, i: usize) -> Option<Arc<LogEntry>> {
        self.inner.lock().borrow().get(i).cloned()
    }

    pub fn remove(&self, e: &Arc<LogEntry>) {
        let _changing = self.changing.lock();
        let removed = {
            let guard = self.inner.lock();
            let mut st = guard.borrow_mut();
            match st.iter().position(|x| Arc::ptr_eq(x, e)) {
                Some(i) => {
                    st.remove(i);
                    true
                }
                None => false,
            }
        };
        if removed {
            self.disk.submit((Change::Remove, Arc::clone(e)), 0);
        }
    }

    pub fn replace_all(&self, list: &[Arc<LogEntry>]) {
        let copy = {
            let guard = self.inner.lock();
            let mut st = guard.borrow_mut();
            *st = list.to_vec();
            st.clone()
        };
        for l in self.listeners.snapshot().iter() {
            l.reloaded(&copy);
        }
    }

    pub fn add_listener(&self, l: Arc<dyn MessageStoreListener>) {
        self.listeners.add(l);
    }

    pub fn remove_listener(&self, l: &Arc<dyn MessageStoreListener>) {
        self.listeners.remove(l);
    }
}

/// A body that arrives after its entry was added is written with the update.
fn persist(store: &Arc<ProjectStore>, change: Change, e: &LogEntry) -> io::Result<()> {
    match change {
        Change::Add => {
            e.offload(store)?;
            store.append(ProjectStore::ENTRY, &e.index_bytes()?)?;
        }
        Change::Update => {
            if e.bodies_resident() {
                e.offload(store)?; // a later-arriving body is written now
            }
            store.append(ProjectStore::ENTRY, &e.index_bytes()?)?;
        }
        Change::Remove => {
            store.append(ProjectStore::TOMBSTONE, &e.number().to_be_bytes())?;
        }
    }
    Ok(())
}

/// The project store and the single thread that moves recorded traffic to it. A byte budget bounds
/// what is unwritten, so a slow disk slows recording instead of growing the heap.
pub(crate) struct TrafficDisk<T: Send + 'static> {
    thread_name: &'static str,
    apply: Apply<T>,
    current: Mutex<Option<Attached<T>>>,
    temp: Mutex<Vec<PathBuf>>,
}

/// Logs its own failure.
type Apply<T> = Arc<dyn Fn(&Arc<ProjectStore>, &T) + Send + Sync>;
/// The store in use and the writer feeding it.
pub(crate) type Attached<T> = (Arc<ProjectStore>, Arc<Writer<T>>);

/// One store's writer thread (Java's `Offloader`).
pub(crate) struct Writer<T> {
    /// Dropped to close: the thread ends once the queue is empty.
    tx: Mutex<Option<mpsc::Sender<(T, i64)>>>,
    gate: Arc<Gate>,
    /// Disconnected once the thread has finished.
    finished: Mutex<mpsc::Receiver<()>>,
}

struct Gate {
    pending_bytes: Mutex<i64>,
    cv: Condvar,
    running: AtomicBool,
}

const PENDING_CAP: i64 = 64 * 1024 * 1024;
const SYNC_INTERVAL: Duration = Duration::from_millis(2000);

impl<T: Send + 'static> TrafficDisk<T> {
    pub(crate) fn new(thread_name: &'static str, apply: impl Fn(&Arc<ProjectStore>, &T) + Send + Sync + 'static) -> Self {
        TrafficDisk { thread_name, apply: Arc::new(apply), current: Mutex::new(None), temp: Mutex::new(Vec::new()) }
    }

    pub(crate) fn store(&self) -> Option<Arc<ProjectStore>> {
        self.current.lock().as_ref().map(|(s, _)| Arc::clone(s))
    }

    /// With a 32 MB read cache.
    pub(crate) fn use_disk_store(&self, dir: &Path, prefix: &str) -> io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let path = loop {
            let p = dir.join(format!("{prefix}{}.store", rand::random::<u64>()));
            match std::fs::OpenOptions::new().write(true).create_new(true).open(&p) {
                Ok(_) => break p,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        };
        match ProjectStore::new(&path, 32 * 1024 * 1024) {
            Ok(s) => {
                self.temp.lock().push(path);
                self.use_store(Arc::new(s));
                Ok(())
            }
            Err(e) => {
                let _ = super::os::remove_file(&path);
                Err(e)
            }
        }
    }

    /// Attach `store` with a writer of its own; the old ones are returned as they are.
    fn attach(&self, store: Arc<ProjectStore>) -> Option<Attached<T>> {
        let writer = Arc::new(Writer::start(self.thread_name, Arc::clone(&store), Arc::clone(&self.apply)));
        self.current.lock().replace((store, writer))
    }

    /// Attach `store` and drain the old one. Call what this returns to close that, once no other
    /// store writes to it.
    pub(crate) fn switch(&self, store: Arc<ProjectStore>) -> impl FnOnce() + '_ {
        let old = self.attach(store);
        if let Some((_, w)) = &old {
            w.close();
        }
        move || {
            if let Some((s, _)) = old {
                self.retire(&s);
            }
        }
    }

    /// Attach `store`, then drain and close the old one.
    pub(crate) fn use_store(&self, store: Arc<ProjectStore>) {
        self.switch(store)();
    }

    /// Write what is queued, and take no more.
    pub(crate) fn drain(&self) {
        let cur = self.current.lock().clone();
        if let Some((_, w)) = cur {
            w.close();
        }
    }

    pub(crate) fn close(&self) {
        self.drain();
        if let Some(s) = self.store() {
            self.retire(&s);
        }
    }

    fn retire(&self, s: &ProjectStore) {
        let _ = s.close();
        let mut temp = self.temp.lock();
        if let Some(i) = temp.iter().position(|p| *p == s.path()) {
            let _ = super::os::remove_file(temp.remove(i));
        }
    }

    /// Waits while too much is still unwritten.
    pub(crate) fn submit(&self, task: T, bytes: i64) {
        let w = self.current.lock().as_ref().map(|(_, w)| Arc::clone(w));
        if let Some(w) = w {
            w.submit(task, bytes);
        }
    }
}

impl<T: Send + 'static> Writer<T> {
    fn start(name: &str, store: Arc<ProjectStore>, apply: Apply<T>) -> Writer<T> {
        let (tx, rx) = mpsc::channel::<(T, i64)>();
        let (done_tx, done_rx) = mpsc::channel::<()>();
        let gate = Arc::new(Gate { pending_bytes: Mutex::new(0), cv: Condvar::new(), running: AtomicBool::new(true) });
        let g = Arc::clone(&gate);
        std::thread::Builder::new()
            .name(name.to_string())
            .spawn(move || {
                let _done = done_tx;
                let mut last_sync = Instant::now();
                loop {
                    match rx.recv_timeout(Duration::from_secs(1)) {
                        Ok((task, bytes)) => {
                            apply(&store, &task);
                            *g.pending_bytes.lock() -= bytes;
                            g.cv.notify_all();
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                    if last_sync.elapsed() >= SYNC_INTERVAL {
                        if let Err(ex) = store.sync() {
                            Debug::log(&format!("project store sync failed: {ex}"));
                        }
                        last_sync = Instant::now();
                    }
                }
                let _ = store.sync();
            })
            .expect("could not start the traffic writer thread");
        Writer { tx: Mutex::new(Some(tx)), gate, finished: Mutex::new(done_rx) }
    }

    fn submit(&self, task: T, bytes: i64) {
        {
            let mut pending = self.gate.pending_bytes.lock();
            while self.gate.running.load(Ordering::SeqCst) && *pending > PENDING_CAP {
                self.gate.cv.wait(&mut pending);
            }
            *pending += bytes;
        }
        if let Some(tx) = &*self.tx.lock() {
            let _ = tx.send((task, bytes));
        }
    }

    pub(crate) fn close(&self) {
        self.gate.running.store(false, Ordering::SeqCst);
        {
            let _pending = self.gate.pending_bytes.lock();
            self.gate.cv.notify_all();
        }
        drop(self.tx.lock().take());
        // Wait generously for the queue to drain so a clean shutdown flushes
        // everything recorded; the queue is bounded, so this terminates well
        // within the bound even on a slow disk.
        let _ = self.finished.lock().recv_timeout(Duration::from_secs(30));
    }
}
