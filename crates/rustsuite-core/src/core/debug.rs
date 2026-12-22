use super::VERSION;
use chrono::Local;
use parking_lot::Mutex;
use std::cell::Cell;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

/// Diagnostic logging. With `--debug`, every line goes to the console and to a dated file under
/// `~/.rustsuite/logs/`; without it, only errors are kept.
///
/// A glob import of `crate::core::*` shadows the prelude's `Debug` trait with this.
pub struct Debug;

static ENABLED: AtomicBool = AtomicBool::new(false);
static KEEP_ERRORS: AtomicBool = AtomicBool::new(false);
static STATE: Mutex<State> = Mutex::new(State { file: None, log_path: None });

struct State {
    file: Option<File>,
    log_path: Option<PathBuf>,
}

thread_local! {
    static CATCHING: Cell<u32> = const { Cell::new(0) };
}

const NL: &str = if cfg!(windows) { "\r\n" } else { "\n" };

const ERRORS_MAX: u64 = 512 * 1024;

fn logs_dir() -> PathBuf {
    std::env::home_dir().unwrap_or_default().join(".rustsuite").join("logs")
}

fn timestamp() -> String {
    Local::now().format("%H:%M:%S%.3f").to_string()
}

/// Errors are ignored: there is nowhere left to report them.
fn println(f: &mut impl Write, text: &str) {
    for l in text.lines() {
        let _ = write!(f, "{l}{NL}");
    }
}

/// `eprintln!` would panic on a write error.
fn err_println(text: &str) {
    println(&mut std::io::stderr().lock(), text);
}

fn trace_of(ex: &dyn std::error::Error) -> String {
    let mut s = ex.to_string();
    let mut cause = ex.source();
    while let Some(c) = cause {
        s.push_str(&format!("\nCaused by: {c}"));
        cause = c.source();
    }
    s
}

impl Debug {
    pub fn enabled() -> bool {
        ENABLED.load(Ordering::SeqCst)
    }

    pub fn log_file() -> Option<PathBuf> {
        STATE.lock().log_path.clone()
    }

    /// Log every panic on every thread.
    pub fn install_uncaught_handler() {
        std::panic::set_hook(Box::new(|info| {
            if CATCHING.try_with(Cell::get).unwrap_or(0) > 0 {
                return; // caught by its caller
            }
            let t = std::thread::current();
            let trace = format!("{info}\n{}", std::backtrace::Backtrace::force_capture());
            Self::write_error(&format!("uncaught exception in thread '{}'", t.name().unwrap_or("<unnamed>")), Some(&trace));
        }));
    }

    /// `catch_unwind` whose panics the hook of [`Debug::install_uncaught_handler`] leaves to the caller.
    pub fn catch<R>(f: impl FnOnce() -> R) -> std::thread::Result<R> {
        CATCHING.with(|c| c.set(c.get() + 1));
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
        CATCHING.with(|c| c.set(c.get() - 1));
        r
    }

    pub fn enable() {
        let mut failure = None;
        {
            let mut st = STATE.lock();
            if ENABLED.load(Ordering::SeqCst) {
                return;
            }
            ENABLED.store(true, Ordering::SeqCst);
            let dir = logs_dir();
            let opened = std::fs::create_dir_all(&dir).and_then(|()| {
                let path = dir.join(format!("rustsuite-{}.log", Local::now().format("%Y%m%d-%H%M%S")));
                st.log_path = Some(path.clone());
                OpenOptions::new().create(true).append(true).open(path)
            });
            match opened {
                Ok(f) => st.file = Some(f),
                Err(e) => failure = Some(e),
            }
        }
        if let Some(e) = failure {
            err_println(&format!("[debug] could not open log file: {e}"));
        }
        Self::log("debug logging enabled");
        if let Some(p) = Self::log_file() {
            Self::log(&format!("log file: {}", p.display()));
        }
        Self::log(&format!("RustSuite {VERSION} | {} {}", std::env::consts::OS, std::env::consts::ARCH));
    }

    pub fn log(msg: &str) {
        if !Self::enabled() {
            return;
        }
        let line = format!("[{}] {msg}", timestamp());
        err_println(&line);
        if let Some(f) = STATE.lock().file.as_mut() {
            println(f, &line);
        }
    }

    /// Always prints, so failures are never silent.
    pub fn error(msg: &str, ex: Option<&dyn std::error::Error>) {
        Self::write_error(msg, ex.map(trace_of).as_deref());
    }

    fn write_error(msg: &str, trace: Option<&str>) {
        let line = format!("[{}] ERROR: {msg}", timestamp());
        err_println(&line);
        if let Some(t) = trace {
            err_println(t);
        }
        let mut st = STATE.lock();
        if let Some(f) = st.file.as_mut() {
            println(f, &line);
            if let Some(t) = trace {
                println(f, t);
            }
        } else if KEEP_ERRORS.load(Ordering::SeqCst) {
            keep(&line, trace);
        }
    }

    /// Off in tests.
    pub fn keep_errors_on_disk() {
        KEEP_ERRORS.store(true, Ordering::SeqCst);
    }
}

/// Without `--debug`, errors go to one small file, started afresh when it grows large. Called with
/// `STATE` held.
fn keep(line: &str, trace: Option<&str>) {
    let dir = logs_dir();
    if std::fs::create_dir_all(&dir).is_err() {
        return; // the console still has it
    }
    let f = dir.join("errors.log");
    let fresh = std::fs::metadata(&f).ok().is_none_or(|m| m.len() > ERRORS_MAX);
    let mut opts = OpenOptions::new();
    opts.create(true);
    if fresh {
        opts.write(true).truncate(true);
    } else {
        opts.append(true);
    }
    let Ok(mut out) = opts.open(&f) else { return };
    println(&mut out, &format!("{} {line}", Local::now().format("%Y-%m-%d")));
    if let Some(t) = trace {
        println(&mut out, t);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panic_is_marked_caught_only_inside_catch() {
        let depth = || CATCHING.with(Cell::get);
        assert_eq!(Debug::catch(depth).unwrap(), 1);
        assert!(Debug::catch(|| panic!("handled by the caller")).is_err());
        assert_eq!(depth(), 0);
    }
}
