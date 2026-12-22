//! Rust-only coverage of the Intruder attack engine: the worker pool expands a sniper
//! attack, substitutes payloads into the marked request, sends each to a local server,
//! records history and feeds the results window — with a baseline request first.

use rustsuite_core::core::{Bytes, DelayMode, HttpMode, HttpService, ResourcePool, Settings, SuiteContext};
use rustsuite_core::intruder::{AttackEngine, AttackType, AttackWindow, Options, ResponseGrep, Result as AttackResult};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

static TURN: Mutex<()> = Mutex::new(());

fn turn() -> MutexGuard<'static, ()> {
    TURN.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Default)]
struct Collector {
    results: Mutex<Vec<AttackResult>>,
    total: Mutex<usize>,
    done: Mutex<bool>,
    cv: Condvar,
}

impl Collector {
    fn wait_until_finished(&self) {
        let mut done = self.done.lock().unwrap();
        while !*done {
            let (g, _) = self.cv.wait_timeout(done, std::time::Duration::from_secs(10)).unwrap();
            done = g;
        }
    }
}

impl AttackWindow for Collector {
    fn set_total(&self, total: usize) {
        *self.total.lock().unwrap() = total;
    }
    fn add_result(&self, result: AttackResult) {
        self.results.lock().unwrap().push(result);
    }
    fn finished(&self) {
        *self.done.lock().unwrap() = true;
        self.cv.notify_all();
    }
    fn auto_paused(&self, _number: i32) {}
}

/// A local HTTP/1 server that answers each request with `status` and records the target it saw.
fn serve(status: &'static str, paths: Arc<Mutex<Vec<String>>>, stop: Arc<AtomicBool>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    listener.set_nonblocking(true).unwrap();
    std::thread::spawn(move || {
        while !stop.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((mut sock, _)) => {
                    let paths = Arc::clone(&paths);
                    std::thread::spawn(move || {
                        let mut buf = [0u8; 4096];
                        let n = sock.read(&mut buf).unwrap_or(0);
                        let req = String::from_utf8_lossy(&buf[..n]);
                        if let Some(line) = req.lines().next()
                            && let Some(target) = line.split_whitespace().nth(1)
                        {
                            paths.lock().unwrap().push(target.to_string());
                        }
                        let _ = sock.write_all(format!("HTTP/1.1 {status}\r\nContent-Length: 5\r\n\r\nADMIN").as_bytes());
                        let _ = sock.flush();
                    });
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });
    port
}

#[test]
fn a_sniper_attack_runs_a_baseline_then_every_payload() {
    let _turn = turn();
    let _ = Settings::in_memory();
    let ctx = SuiteContext::new();
    let before = ctx.store().size();

    let paths = Arc::new(Mutex::new(Vec::new()));
    let stop = Arc::new(AtomicBool::new(false));
    let port = serve("200 OK", Arc::clone(&paths), Arc::clone(&stop));
    let svc = HttpService::new("127.0.0.1", i32::from(port), false);

    let marked = "GET /\u{A7}x\u{A7} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n".to_string();
    let payloads = vec![vec!["a".to_string(), "b".to_string(), "c".to_string()]];
    let window = Arc::new(Collector::default());
    let opts = Options { baseline_request: true, ..Default::default() };

    // One worker, so the baseline is request 0 and the payloads count up in order.
    let engine = AttackEngine::new(
        ctx.clone(),
        svc,
        marked,
        AttackType::Sniper,
        1,
        payloads,
        ResponseGrep::new(None, None, None),
        1,
        false,
        Arc::new(ResourcePool::new("at once")),
        HttpMode::Http1,
        window.clone() as Arc<dyn AttackWindow>,
        opts,
    );
    engine.start();
    window.wait_until_finished();
    stop.store(true, Ordering::SeqCst);

    assert_eq!(*window.total.lock().unwrap(), 4, "baseline plus three payloads");
    let mut results = window.results.lock().unwrap().clone();
    results.sort_by_key(|r| r.number);
    let numbers: Vec<i32> = results.iter().map(|r| r.number).collect();
    assert_eq!(numbers, vec![0, 1, 2, 3], "baseline is 0, payloads 1..3");
    assert!(results.iter().all(|r| r.status == 200), "every request answered 200");
    assert_eq!(results[0].payload.as_deref(), Some(""), "the baseline's label is empty");
    assert_eq!(results[1].payload.as_deref(), Some("a"), "the first payload");

    let mut seen = paths.lock().unwrap().clone();
    seen.sort();
    assert_eq!(seen, vec!["/a", "/b", "/c", "/x"], "every substitution reached the server");

    assert_eq!(ctx.store().size() - before, 4, "four entries added to history");
    let req0 = results[1].request.as_ref().unwrap();
    assert_eq!(Bytes::str(req0.raw()).lines().next().unwrap(), "GET /a HTTP/1.1", "payload substituted into the request");
}

#[test]
fn an_attack_kept_to_the_scope_carries_no_other_request_out_of_it() {
    let _turn = turn();
    let _ = Settings::in_memory();
    let ctx = SuiteContext::new();
    let (seen, stop) = (Arc::new(Mutex::new(Vec::new())), Arc::new(AtomicBool::new(false)));
    let far = HttpService::new("127.0.0.1", i32::from(serve("200 OK", Arc::clone(&seen), Arc::clone(&stop))), false);
    let moved = format!("307 Moved\r\nLocation: {}/ok", far.url());
    let near = HttpService::new("127.0.0.1", i32::from(serve(moved.leak(), Arc::default(), Arc::clone(&stop))), false);
    ctx.scope().include_url(&near, None, true);
    ctx.scope().include_url(&far, None, true);
    ctx.scope().exclude_url(&far, Some("/logout"), false);

    let plain = "POST /\u{A7}a\u{A7} HTTP/1.1\r\nHost: h\r\nContent-Length: 0\r\n\r\n";
    let hidden = "POST /\u{A7}a\u{A7} HTTP/1.1\r\nHost: h\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\nGET /logout HTTP/1.1\r\n\r\n";
    for (svc, marked, status, arrives) in [(&near, plain, 200, vec!["/ok"]), (&near, hidden, 307, vec![]), (&far, hidden, 0, vec![])] {
        let window = Arc::new(Collector::default());
        let engine = AttackEngine::new(
            ctx.clone(),
            svc.clone(),
            marked.to_string(),
            AttackType::Sniper,
            1,
            vec![vec!["b".to_string()]],
            ResponseGrep::new(None, None, None),
            1,
            true,
            Arc::new(ResourcePool::new("at once")),
            HttpMode::Http1,
            window.clone() as Arc<dyn AttackWindow>,
            Options { in_scope_only: true, baseline_request: false, ..Default::default() },
        );
        engine.start();
        window.wait_until_finished();
        assert_eq!(window.results.lock().unwrap()[0].status, status, "{marked}");
        assert_eq!(std::mem::take(&mut *seen.lock().unwrap()), arrives, "{marked}");
    }
    stop.store(true, Ordering::SeqCst);
}

#[test]
fn a_pool_paces_its_requests_by_its_settings_and_the_answers() {
    let p = ResourcePool::new("paced");
    p.set_delay_ms(100);
    p.set_increment_ms(30);
    assert_eq!(p.wait_ms(5, 0), 0, "the delay is off");
    p.set_delay_on(true);
    assert_eq!(p.wait_ms(5, 0), 100);
    p.set_delay_mode(DelayMode::Increment);
    assert_eq!([p.wait_ms(0, 0), p.wait_ms(5, 0)], [100, 250]);
    p.set_delay_mode(DelayMode::Random);
    let waits: Vec<i64> = (0..100).map(|_| p.wait_ms(5, 0)).collect();
    assert!(waits.iter().all(|w| (50..=150).contains(w)) && waits.iter().any(|w| *w != waits[0]), "{waits:?}");

    assert!(!p.throttles(429), "throttling is off");
    p.set_throttle_on(true);
    p.set_throttle_other(Some("420, 999"));
    assert_eq!([200, 420, 429, 503, 999].map(|code| p.throttles(code)), [false, true, true, false, true]);
    p.set_delay_on(false);
    assert_eq!([1, 2, 3, 60].map(|n| p.wait_ms(0, n)), [1000, 2000, 4000, 32000], "doubling, to a limit");
}

#[test]
fn an_attack_slows_down_when_told_of_too_many_requests() {
    let _turn = turn();
    let _ = Settings::in_memory();
    let stop = Arc::new(AtomicBool::new(false));
    let port = serve("429 Too Many Requests", Arc::default(), Arc::clone(&stop));
    let window = Arc::new(Collector::default());
    let engine = AttackEngine::new(
        SuiteContext::new(),
        HttpService::new("127.0.0.1", i32::from(port), false),
        "GET /\u{A7}x\u{A7} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n".to_string(),
        AttackType::Sniper,
        1,
        vec![vec!["a".to_string(), "b".to_string()]],
        ResponseGrep::new(None, None, None),
        1,
        false,
        Arc::new(ResourcePool::default_pool()),
        HttpMode::Http1,
        window.clone() as Arc<dyn AttackWindow>,
        Options::default(),
    );
    let t0 = std::time::Instant::now();
    engine.start();
    window.wait_until_finished();
    stop.store(true, Ordering::SeqCst);
    assert!(t0.elapsed() >= std::time::Duration::from_millis(1000), "took {:?}", t0.elapsed());
}
