use parking_lot::Mutex;
use rustsuite_core::core::{ProjectStore, WebSocketMessage, WebSocketStore, WebSocketStoreListener, WsDirection, WsOp};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// A frame whose 1000 byte payload identifies it.
fn frame(i: usize) -> Arc<WebSocketMessage> {
    let text = format!("{i:04} {}", "x".repeat(995));
    Arc::new(WebSocketMessage::new(1, "example.com", WsDirection::S2C, WsOp::Text, text.into_bytes(), false))
}

fn await_offload(store: &WebSocketStore) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while store.resident_bytes() > 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> TempDir {
        static N: AtomicUsize = AtomicUsize::new(0);
        let d = std::env::temp_dir().join(format!("{tag}{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        std::fs::create_dir_all(&d).unwrap();
        TempDir(d)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Default)]
struct Removed(Mutex<Vec<Arc<WebSocketMessage>>>);

impl WebSocketStoreListener for Removed {
    fn message_added(&self, _m: &Arc<WebSocketMessage>) {}
    fn message_removed(&self, m: &Arc<WebSocketMessage>) {
        self.0.lock().push(Arc::clone(m));
    }
}

fn holds(all: &[Arc<WebSocketMessage>], m: &Arc<WebSocketMessage>) -> bool {
    all.iter().any(|x| Arc::ptr_eq(x, m))
}

#[test]
fn past_the_cap_the_oldest_frames_go_first_with_listeners_told() {
    let store = WebSocketStore::new();
    let removed = Arc::new(Removed::default());
    store.add_listener(removed.clone());
    store.set_cap_bytes(2500); // two frames of 1000 bytes fit, three do not
    let (f1, f2, f3, f4) = (frame(1), frame(2), frame(3), frame(4));
    store.add(&f1);
    store.add(&f2);
    assert_eq!(removed.0.lock().len(), 0, "within the cap nothing is dropped");
    store.add(&f3);
    assert_eq!(removed.0.lock().len(), 1, "one frame dropped");
    assert!(Arc::ptr_eq(&removed.0.lock()[0], &f1), "the oldest frame");
    store.add(&f4);
    assert_eq!(removed.0.lock().len(), 2, "the next oldest goes next");
    assert!(Arc::ptr_eq(&removed.0.lock()[1], &f2), "in arrival order");
    assert_eq!(store.size(), 2, "the window keeps the newest two");
    let all = store.all();
    assert!(!holds(&all, &f1), "the dropped frame is gone");
    assert!(holds(&all, &f3) && holds(&all, &f4), "the newest frames stay");
    assert!(store.resident_bytes() <= 2500, "payload bytes within the cap");
}

#[test]
fn zero_keeps_everything_lowering_the_cap_trims_at_once() {
    let store = WebSocketStore::new();
    let removed = Arc::new(Removed::default());
    store.add_listener(removed.clone());
    store.set_cap_bytes(0);
    for i in 0..20 {
        store.add(&frame(i));
    }
    assert_eq!(store.size(), 20, "no cap keeps everything");
    store.set_cap_bytes(2500);
    assert_eq!(store.size(), 2, "trimmed to fit");
    assert_eq!(removed.0.lock().len(), 18, "listeners told about every dropped frame");
    let window = store.recent(2);
    assert_eq!(window.len(), 2, "the window is the newest frames");
    assert!(window[0].text().starts_with("0018"), "oldest of the kept window first");
    assert!(window[1].text().starts_with("0019"), "the newest last");
}

#[test]
fn a_disk_backed_store_spills_payloads_and_keeps_every_frame() {
    let dir = TempDir::new("ws-cols-");
    let store = WebSocketStore::new();
    store.use_disk_store(&dir.0);
    let removed = Arc::new(Removed::default());
    store.add_listener(removed.clone());
    let (a, b) = (frame(1), frame(2));
    let a_payload = a.payload();
    store.add(&a);
    store.add(&b);
    await_offload(&store);

    assert!(a.offloaded() && b.offloaded(), "the payloads moved to disk");
    assert_eq!(store.size(), 2, "disk-backed frames are never dropped");
    assert_eq!(removed.0.lock().len(), 0, "nothing dropped while payloads can spill");
    assert_eq!(store.resident_bytes(), 0, "no payload bytes left in the heap");

    // Offloaded frames cost no heap, so even a cap of one byte drops nothing.
    store.set_cap_bytes(1);
    store.add(&frame(3));
    await_offload(&store);
    assert_eq!(store.size(), 3, "a cap never drops spilled frames");
    assert_eq!(removed.0.lock().len(), 0, "still nothing dropped");

    assert_eq!(a.length(), 1000, "length from the snapshot");
    assert!(a.preview().starts_with("0001"), "preview from the snapshot");
    assert_eq!(a.payload(), a_payload, "payload reloads byte-exact");
    assert!(b.text().starts_with("0002"), "text reloads on demand");
    store.close_store();
}

#[test]
fn concurrent_adds_and_reads_are_safe_capped_or_not() {
    const THREADS: usize = 4;
    const PER_THREAD: usize = 3000;
    let store = WebSocketStore::new();
    store.set_cap_bytes(0);
    let failures = std::thread::scope(|s| {
        let adders: Vec<_> = (0..THREADS)
            .map(|_| {
                s.spawn(|| {
                    for i in 0..PER_THREAD {
                        store.add(&frame(i));
                        if (i & 255) == 0 && store.size() >= 5 {
                            // A reader racing the writers.
                            assert_eq!(store.recent(5).len(), 5, "the window reads whole");
                            assert!(store.get(store.size() - 1).is_some(), "a point lookup");
                            store.all();
                        }
                    }
                })
            })
            .collect();
        adders.into_iter().map(|t| t.join()).filter(Result::is_err).count()
    });
    assert_eq!(failures, 0, "no concurrent add/read failures");
    assert_eq!(store.size(), THREADS * PER_THREAD, "every frame landed");

    store.set_cap_bytes(1_000_000); // a thousand 1000-byte frames
    std::thread::scope(|s| {
        for _ in 0..THREADS {
            s.spawn(|| {
                for i in 0..PER_THREAD {
                    store.add(&frame(i));
                }
            });
        }
    });
    assert!(store.resident_bytes() <= 1_000_000, "capped under concurrency");
    assert_eq!(store.size() as i64 * 1000, store.resident_bytes(), "the accounting matches the frames kept");
}

#[test]
fn frame_records_reopen_from_a_project_store_byte_exact() {
    let dir = TempDir::new("ws-round-");
    let f = dir.0.join("frames.store");
    let store = WebSocketStore::new();
    store.use_store(Arc::new(ProjectStore::new(&f, 8 * 1024 * 1024).unwrap()));
    let (a, b, c) = (frame(1), frame(2), frame(3));
    let (a_payload, c_payload) = (a.payload(), c.payload());
    store.add(&a);
    store.add(&b);
    store.add(&c);
    await_offload(&store);
    let first = a.text();
    let second = b.text();
    store.close_store();

    let reopened = Arc::new(ProjectStore::new(&f, 8 * 1024 * 1024).unwrap());
    let mut frames = Vec::new();
    let mut collect = |kind: u8, _offset: i64, data: Option<Vec<u8>>| {
        if kind != ProjectStore::WS {
            return;
        }
        frames.push(WebSocketMessage::from_index(&data.unwrap(), &reopened).unwrap());
    };
    reopened.scan(Some(&mut collect)).unwrap();
    assert_eq!(frames.len(), 3, "every frame index reopened");
    assert_eq!(frames[0].text(), first, "order and payload preserved");
    assert_eq!(frames[1].text(), second, "the middle frame preserved");
    assert_eq!(frames[0].payload(), a_payload, "payload reloads byte-exact");
    assert_eq!(frames[2].payload(), c_payload, "the last frame too");
    assert!(frames[0].preview().starts_with("0001"), "the snapshot travels with it");
    reopened.close().unwrap();
}

#[test]
fn the_preview_collapses_whitespace_and_cuts_at_120_units() {
    let make = |op, p: Vec<u8>| WebSocketMessage::new(1, "h", WsDirection::S2C, op, p, false).preview();
    assert_eq!(make(WsOp::Text, b"a \t\r\n b".to_vec()), "a b");
    let long = make(WsOp::Text, format!("{}  {}", "x".repeat(118), "y".repeat(1 << 20)).into_bytes());
    assert_eq!(long, format!("{} y...", "x".repeat(118)), "120 units, then \"...\"");
    assert_eq!(make(WsOp::Binary, vec![0xab; 60]), "ab".repeat(60), "60 bytes of hex fit");
    assert_eq!(make(WsOp::Binary, vec![0xab; 1 << 20]), format!("{}...", "ab".repeat(60)));
}
