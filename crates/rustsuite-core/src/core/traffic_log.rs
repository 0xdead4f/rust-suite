use super::{Debug, HttpMessage, HttpService, LogEntry, MessageStoreListener, Settings};
use chrono::{Local, TimeZone};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Weak, mpsc};

type Job = Box<dyn FnOnce() + Send>;

/// Settings > Project > Logging: requests and responses written to log files, one per tick box.
pub struct TrafficLog {
    settings: Arc<Settings>,
    /// One thread writes, in order, so the threads that carry traffic never wait for the disk.
    writer: Mutex<Option<mpsc::Sender<Job>>>,
    request_done: Mutex<Done>,
    response_done: Mutex<Done>,
    last_error: Arc<Mutex<String>>,
}

/// The entries already logged, held weakly.
#[derive(Default)]
struct Done {
    entries: HashMap<usize, Weak<LogEntry>>,
    prune_at: usize,
}

impl Done {
    /// Whether it was not there yet. A `Weak` keeps the allocation, so the address is not reused.
    fn add(&mut self, e: &Arc<LogEntry>) -> bool {
        let key = Arc::as_ptr(e) as usize;
        if self.entries.contains_key(&key) {
            return false;
        }
        self.entries.insert(key, Arc::downgrade(e));
        if self.entries.len() > self.prune_at {
            self.entries.retain(|_, w| w.strong_count() > 0);
            self.prune_at = (self.entries.len() * 2).max(1024);
        }
        true
    }
}

const RULE: &str = "======================================================\r\n";

impl TrafficLog {
    /// By the name their settings use.
    pub const TOOLS: [&'static str; 4] = ["all-tools", "proxy", "intruder", "repeater"];

    pub fn key(tool: &str, response: bool) -> String {
        format!("logging.{tool}{}", if response { ".responses" } else { ".requests" })
    }

    pub fn file_key(tool: &str, response: bool) -> String {
        Self::key(tool, response) + ".file"
    }

    pub fn new(settings: Arc<Settings>) -> TrafficLog {
        TrafficLog {
            settings,
            writer: Mutex::new(None),
            request_done: Mutex::new(Done::default()),
            response_done: Mutex::new(Done::default()),
            last_error: Arc::new(Mutex::new(String::new())),
        }
    }

    fn log(&self, e: &Arc<LogEntry>) {
        if !self.any_on() {
            return;
        }
        let tool = e.tool();
        if self.request_done.lock().add(e) {
            let req = e.request();
            self.write(tool, false, Some(e.service()), e.time(), &e.remote_ip(), req.as_deref());
        }
        if let Some(resp) = e.response().filter(|r| r.length() > 0)
            && self.response_done.lock().add(e)
        {
            let now = chrono::Utc::now().timestamp_millis();
            self.write(tool, true, Some(e.service()), now, &e.remote_ip(), Some(&resp));
        }
    }

    fn any_on(&self) -> bool {
        Self::TOOLS.iter().any(|t| self.settings.get(&Self::key(t, false), "false") == "true" || self.settings.get(&Self::key(t, true), "false") == "true")
    }

    fn write(&self, tool: &str, response: bool, svc: Option<&HttpService>, when: i64, ip: &str, message: Option<&HttpMessage>) {
        let Some(message) = message else { return };
        for t in ["all-tools", tool] {
            if self.settings.get(&Self::key(t, response), "false") != "true" {
                continue;
            }
            let path = self.settings.get(&Self::file_key(t, response), "");
            if path.trim().is_empty() {
                continue;
            }
            let block = Self::block(svc, when, ip, message);
            let last_error = Arc::clone(&self.last_error);
            self.execute(Box::new(move || append(PathBuf::from(path), &block, &last_error)));
        }
    }

    fn block(svc: Option<&HttpService>, when: i64, ip: &str, message: &HttpMessage) -> Vec<u8> {
        let at = Local.timestamp_millis_opt(when).single().unwrap_or_else(Local::now);
        let mut head = String::from(RULE);
        head.push_str(&at.format("%-I:%M:%S %p").to_string());
        head.push_str("  ");
        head.push_str(&svc.map(HttpService::url).unwrap_or_default());
        if !ip.is_empty() {
            head.push_str(&format!("  [{ip}]"));
        }
        head.push_str("\r\n");
        head.push_str(RULE);
        let mut out = head.into_bytes();
        out.extend_from_slice(message.raw());
        out.extend_from_slice(format!("\r\n{RULE}\r\n\r\n").as_bytes());
        out
    }

    fn execute(&self, job: Job) {
        let mut writer = self.writer.lock();
        if writer.is_none() {
            let (tx, rx) = mpsc::channel::<Job>();
            let started = std::thread::Builder::new().name("traffic-log".into()).spawn(move || {
                for job in rx {
                    job();
                }
            });
            if started.is_err() {
                return;
            }
            *writer = Some(tx);
        }
        if let Some(tx) = writer.as_ref() {
            let _ = tx.send(job);
        }
    }

    /// Wait for the writes queued so far.
    pub fn flush(&self) {
        let (tx, rx) = mpsc::channel();
        self.execute(Box::new(move || {
            let _ = tx.send(());
        }));
        let _ = rx.recv();
    }
}

impl MessageStoreListener for TrafficLog {
    fn entry_added(&self, e: &Arc<LogEntry>) {
        self.log(e);
    }

    fn entry_updated(&self, e: &Arc<LogEntry>) {
        self.log(e);
    }
}

fn append(f: PathBuf, block: &[u8], last_error: &Mutex<String>) {
    let written = OpenOptions::new().create(true).append(true).open(&f).and_then(|mut out| out.write_all(block));
    if let Err(ex) = written {
        // Once per file and cause, not once per request.
        let what = format!("{}: {ex}", f.display());
        let mut last = last_error.lock();
        if what != *last {
            *last = what;
            Debug::error(&format!("could not write the traffic log {}", f.display()), Some(&ex));
        }
    }
}
