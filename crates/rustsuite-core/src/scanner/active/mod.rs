//! The active rules: they send crafted requests to the targets the user picked and judge the answers. They are ported from
//! ZAP's active scan rules (see `NOTICE.md`), whose plugin ids they keep. An active scan sends to its targets only, so run it
//! only where you are allowed to test.

pub mod engine;
pub use engine::{ActiveScan, ActiveScanOptions, ActiveScanState, ActiveScanner, ActiveScans, Attack, Progress, Response};
mod inject;
pub use inject::{inject, inject_raw};
mod rules;

use std::sync::LazyLock;

use crate::core::ParamType;
use crate::scanner::Maturity;

/// The tool whose name an active scan's requests are recorded under. It is not one the passive scanner reads, so an attack is
/// not scanned again as if a browser had sent it.
pub const TOOL: &str = "scanner";

/// One of ZAP's active scan rules. It is called once for each parameter of a target whose kind is in [`places`](Self::places).
pub struct Rule {
    /// ZAP's plugin id.
    pub id: u32,
    pub name: &'static str,
    pub maturity: Maturity,
    /// The kinds of parameter it attacks.
    pub places: &'static [ParamType],
    pub scan: fn(&Attack, &crate::core::Param),
}

/// Every active rule, by its id.
pub static RULES: LazyLock<Vec<&'static Rule>> = LazyLock::new(|| {
    let mut all: Vec<&Rule> = rules::RULES.to_vec();
    all.sort_by_key(|r| r.id);
    all
});

/// The parameter kinds a rule attacks that are carried in the request as text a server reads back: query, form body, JSON, XML
/// and multipart. Not cookies, which few rules touch, and which a rule names on its own where it wants them.
pub const COMMON: &[ParamType] = &[ParamType::Url, ParamType::Body, ParamType::Json, ParamType::Xml, ParamType::Multipart];

#[cfg(test)]
pub(crate) mod testing {
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread;
    use std::time::{Duration, Instant};

    use super::engine::{ActiveScanOptions, ActiveScans};
    use super::{RULES, Rule};
    use crate::core::{HttpClient, HttpClientOptions, HttpMessage, HttpService, LogEntry, Settings, SuiteContext};
    use crate::issues::Issue;
    use crate::scanner::{Maturity, Severity};

    /// A tiny HTTP server that answers each request from `answer`, which is given the request line and the full request text.
    pub struct Site {
        pub host: String,
        pub port: i32,
        stop: Arc<AtomicBool>,
    }

    impl Site {
        /// Serves until dropped. `answer` returns the whole response (head and body), given the request bytes.
        pub fn serve(answer: impl Fn(&str) -> String + Send + Sync + 'static) -> Arc<Self> {
            let listener = TcpListener::bind("127.0.0.1:0").expect("a free port");
            let addr = listener.local_addr().unwrap();
            let stop = Arc::new(AtomicBool::new(false));
            let site = Arc::new(Site { host: addr.ip().to_string(), port: i32::from(addr.port()), stop: stop.clone() });
            listener.set_nonblocking(true).ok();
            let answer = Arc::new(answer);
            thread::spawn(move || {
                while !stop.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            let answer = answer.clone();
                            thread::spawn(move || handle(stream, answer.as_ref()));
                        }
                        Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => thread::sleep(Duration::from_millis(5)),
                        Err(_) => break,
                    }
                }
            });
            site
        }

        pub fn service(&self) -> HttpService {
            HttpService::new(self.host.clone(), self.port, false)
        }
    }

    impl Drop for Site {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
        }
    }

    fn handle(mut stream: TcpStream, answer: &(impl Fn(&str) -> String + ?Sized)) {
        stream.set_read_timeout(Some(Duration::from_millis(500))).ok();
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        // Read the head, and a body if Content-Length says there is one.
        loop {
            match stream.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    buf.extend_from_slice(&chunk[..n]);
                    if let Some(end) = find(&buf, b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&buf[..end]);
                        let want = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0)));
                        if buf.len() >= end + 4 + want.unwrap_or(0) {
                            break;
                        }
                    }
                }
                Err(_) => break,
            }
        }
        let request = String::from_utf8_lossy(&buf).to_string();
        let body = answer(&request);
        stream.write_all(body.as_bytes()).ok();
        stream.flush().ok();
    }

    fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
        haystack.windows(needle.len()).position(|w| w == needle)
    }

    /// Scans `request` against `site` with `rule` alone, and gives the findings it raised.
    pub fn scan_one(site: &Site, rule: &'static Rule, request: &str) -> Vec<Issue> {
        let _alone = lock();
        Settings::in_memory();
        let ctx = SuiteContext::new();
        // Only this rule is on.
        for r in RULES.iter() {
            r.set_threshold(ctx.settings(), (r.id == rule.id).then_some(crate::scanner::Threshold::Medium));
        }
        let service = site.service();
        let message = HttpMessage::new(request.replace('\n', "\r\n").into_bytes());
        // The baseline is the site's real answer to the untouched request, as the history would hold it.
        let answer = HttpClient::new().send(&service, &message, &HttpClientOptions::new());
        let target = Arc::new(LogEntry::new("proxy", service.clone(), message.copy()));
        target.set_response(answer.response.unwrap_or_else(|| HttpMessage::new(b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n".to_vec())));
        ctx.store().add(&target);
        let scans = ActiveScans::new(&ctx);
        let scan = scans.start(vec![target], ActiveScanOptions::default()).expect("the scan starts");
        let started = Instant::now();
        scan.wait();
        assert!(started.elapsed() < Duration::from_secs(30), "the scan runs on");
        let mut all: Vec<Issue> = ctx.issues().all();
        all.sort_by(|a, b| a.rule.cmp(&b.rule).then(a.finding.title.cmp(&b.finding.title)));
        all
    }

    /// Decode an `application/x-www-form-urlencoded` value, for a test server reading back what a rule injected.
    pub fn percent_decode(s: &str) -> String {
        let b = s.as_bytes();
        let mut out = String::new();
        let mut i = 0;
        while i < b.len() {
            if b[i] == b'%'
                && i + 2 < b.len()
                && let Ok(byte) = u8::from_str_radix(&s[i + 1..i + 3], 16)
            {
                out.push(byte as char);
                i += 3;
            } else {
                out.push(if b[i] == b'+' { ' ' } else { b[i] as char });
                i += 1;
            }
        }
        out
    }

    /// The tests here share the global settings.
    pub fn lock() -> parking_lot::MutexGuard<'static, ()> {
        static SETTINGS: parking_lot::Mutex<()> = parking_lot::Mutex::new(());
        SETTINGS.lock()
    }

    #[test]
    fn every_rule_has_a_sound_entry() {
        let mut ids = std::collections::HashSet::new();
        for rule in RULES.iter() {
            assert!(ids.insert(rule.id), "two rules share id {}", rule.id);
            assert!(!rule.name.is_empty() && !rule.places.is_empty(), "{}", rule.id);
            assert!(matches!(rule.maturity, Maturity::Release | Maturity::Beta | Maturity::Alpha));
            // The same risks the passive rules use.
            let _ = Severity::ALL;
        }
    }
}
