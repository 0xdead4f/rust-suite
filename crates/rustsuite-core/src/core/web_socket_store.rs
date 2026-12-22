use super::message_store::TrafficDisk;
use super::{CopyOnWriteList, Debug, ProjectOptions, ProjectStore, WebSocketMessage};
use parking_lot::ReentrantMutex;
use std::cell::RefCell;
use std::collections::HashSet;
use std::io;
use std::path::Path;
use std::sync::{Arc, Weak};

pub trait WebSocketStoreListener: Send + Sync {
    fn message_added(&self, m: &Arc<WebSocketMessage>);
    fn message_removed(&self, _m: &Arc<WebSocketMessage>) {}
    /// The whole history was replaced: rebuild from `all` in one go, which keeps a large restore fast.
    fn reloaded(&self, _all: &[Arc<WebSocketMessage>]) {}
}

type Shared = ReentrantMutex<RefCell<Frames>>;

/// Every WebSocket frame. With a disk store attached, payloads move to it on a background thread;
/// without one, the oldest frames are dropped past [the cap](Self::set_cap_bytes).
pub struct WebSocketStore {
    /// Held while a frame reaches the list and the disk queue, and while the store is switched.
    changing: ReentrantMutex<()>,
    inner: Arc<Shared>,
    listeners: CopyOnWriteList<dyn WebSocketStoreListener>,
    disk: TrafficDisk<Arc<WebSocketMessage>>,
}

struct Frames {
    all: Vec<Arc<WebSocketMessage>>,
    cap_bytes: i64,
    bytes: i64,
}

impl Default for WebSocketStore {
    fn default() -> Self {
        WebSocketStore::new()
    }
}

impl WebSocketStore {
    pub fn new() -> WebSocketStore {
        let inner = Arc::new(ReentrantMutex::new(RefCell::new(Frames { all: Vec::new(), cap_bytes: ProjectOptions::DEFAULT_WS_MEMORY_MB as i64 * 1024 * 1024, bytes: 0 })));
        let owner: Weak<Shared> = Arc::downgrade(&inner);
        let disk = TrafficDisk::new("ws-offload", move |store, m: &Arc<WebSocketMessage>| match persist(store, m) {
            Ok(()) => {
                if let Some(owner) = owner.upgrade() {
                    let guard = owner.lock();
                    guard.borrow_mut().bytes -= m.length() as i64;
                }
            }
            Err(ex) => Debug::log(&format!("could not persist a websocket frame: {ex}")),
        });
        WebSocketStore { changing: ReentrantMutex::new(()), inner, listeners: CopyOnWriteList::default(), disk }
    }

    /// The file is deleted by [`close_store`](Self::close_store).
    pub fn use_disk_store(&self, dir: &Path) {
        if let Err(e) = self.disk.use_disk_store(dir, "ws-") {
            Debug::log(&format!("could not open disk frame store; keeping frames in memory: {e}"));
        }
    }

    /// Drains and closes the previous store; frames still pointing at it lose their payloads, so move
    /// them first.
    pub fn use_store(&self, store: Arc<ProjectStore>) {
        self.disk.use_store(store);
    }

    /// As [`MessageStore::open`](super::MessageStore::open).
    pub(crate) fn open(&self, store: Arc<ProjectStore>, frames: &[Arc<WebSocketMessage>]) -> impl FnOnce() + '_ {
        let _changing = self.changing.lock();
        let close = self.disk.switch(store);
        self.replace_all(frames);
        close
    }

    /// Go on recording into `store`, where each of `moved` takes over the place of the copy
    /// beside it; a frame recorded since is written there too. The old store is drained, and
    /// closed by calling what this returns.
    pub(crate) fn move_to(&self, store: Arc<ProjectStore>, moved: Vec<(Arc<WebSocketMessage>, WebSocketMessage)>) -> impl FnOnce() + '_ {
        let _changing = self.changing.lock();
        let close = self.disk.switch(store);
        let now = self.all();
        let mut left: HashSet<_> = now.iter().map(Arc::as_ptr).collect();
        for (m, copy) in moved {
            m.adopt(&copy);
            left.remove(&Arc::as_ptr(&m));
        }
        let left: Vec<_> = now.into_iter().filter(|m| left.contains(&Arc::as_ptr(m))).collect();
        for m in &left {
            m.recall();
        }
        {
            let guard = self.inner.lock();
            let mut st = guard.borrow_mut();
            st.bytes = resident(&st.all);
        }
        for m in left {
            let bytes = m.length() as i64;
            self.disk.submit(m, bytes);
        }
        close
    }

    /// The disk store backing frame payloads, or `None` when frames are kept in memory.
    pub fn disk_store(&self) -> Option<Arc<ProjectStore>> {
        self.disk.store()
    }

    /// Drains the store and closes it: see [`SuiteContext::close_stores`](super::SuiteContext::close_stores).
    pub fn close_store(&self) {
        self.disk.close();
    }

    pub(crate) fn drain(&self) {
        self.disk.drain();
    }

    pub fn add(&self, m: &Arc<WebSocketMessage>) {
        let _changing = self.changing.lock();
        {
            let guard = self.inner.lock();
            let evicted = {
                let mut st = guard.borrow_mut();
                st.all.push(Arc::clone(m));
                st.bytes += m.length() as i64;
                self.evict(&mut st)
            };
            // Under the lock, so listeners see frames in list order.
            for l in self.listeners.snapshot().iter() {
                l.message_added(m);
            }
            self.tell_removed(&evicted);
        }
        // Outside the lock: a slow disk slows the relay instead of growing the heap.
        self.disk.submit(Arc::clone(m), m.length() as i64);
    }

    fn tell_removed(&self, evicted: &[Arc<WebSocketMessage>]) {
        for x in evicted {
            for l in self.listeners.snapshot().iter() {
                l.message_removed(x);
            }
        }
    }

    /// Frames already on disk are never dropped: they take no heap.
    fn evict(&self, st: &mut Frames) -> Vec<Arc<WebSocketMessage>> {
        let mut out = Vec::new();
        if self.disk.store().is_some() || st.cap_bytes <= 0 || st.bytes <= st.cap_bytes {
            return out;
        }
        let mut i = 0;
        while i < st.all.len() && st.bytes > st.cap_bytes {
            if st.all[i].offloaded() {
                i += 1;
                continue;
            }
            let x = st.all.remove(i);
            st.bytes -= x.length() as i64;
            out.push(x);
        }
        out
    }

    /// 0 keeps everything.
    pub fn set_cap_bytes(&self, cap: i64) {
        let guard = self.inner.lock();
        let evicted = {
            let mut st = guard.borrow_mut();
            st.cap_bytes = cap;
            self.evict(&mut st)
        };
        self.tell_removed(&evicted);
    }

    pub fn resident_bytes(&self) -> i64 {
        self.inner.lock().borrow().bytes
    }

    /// One copy of every frame, oldest first: for saving and restoring, not for a view.
    pub fn all(&self) -> Vec<Arc<WebSocketMessage>> {
        self.inner.lock().borrow().all.clone()
    }

    /// The newest `max` frames, oldest first: what a view draws, without copying the whole history.
    pub fn recent(&self, max: usize) -> Vec<Arc<WebSocketMessage>> {
        let guard = self.inner.lock();
        let st = guard.borrow();
        let n = st.all.len();
        let from = if max == 0 { n } else { n.saturating_sub(max) };
        st.all[from..].to_vec()
    }

    pub fn get(&self, i: usize) -> Option<Arc<WebSocketMessage>> {
        self.inner.lock().borrow().all.get(i).cloned()
    }

    pub fn size(&self) -> usize {
        self.inner.lock().borrow().all.len()
    }

    pub fn clear(&self) {
        let guard = self.inner.lock();
        let mut st = guard.borrow_mut();
        st.all.clear();
        st.bytes = 0;
    }

    /// Listeners get one `reloaded` rather than an event per frame.
    pub fn replace_all(&self, list: &[Arc<WebSocketMessage>]) {
        let copy = {
            let guard = self.inner.lock();
            let mut st = guard.borrow_mut();
            st.all = list.to_vec();
            st.bytes = resident(&st.all);
            st.all.clone()
        };
        for l in self.listeners.snapshot().iter() {
            l.reloaded(&copy);
        }
    }

    pub fn add_listener(&self, l: Arc<dyn WebSocketStoreListener>) {
        self.listeners.add(l);
    }

    pub fn remove_listener(&self, l: &Arc<dyn WebSocketStoreListener>) {
        self.listeners.remove(l);
    }
}

/// The payload bytes of `frames` held in the heap.
fn resident(frames: &[Arc<WebSocketMessage>]) -> i64 {
    frames.iter().filter(|m| !m.offloaded()).map(|m| m.length() as i64).sum()
}

/// Write one frame: its payload record, then its index record.
fn persist(store: &Arc<ProjectStore>, m: &WebSocketMessage) -> io::Result<()> {
    m.offload(store)?;
    store.append(ProjectStore::WS, &m.index_bytes()?)?;
    Ok(())
}
