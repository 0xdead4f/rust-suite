//! A copy of the project file, written beside it on a timer.

use super::state_io::panic_text;
use super::{SaveOptions, StateIO};
use crate::core::{Debug, Settings, SuiteContext};
use parking_lot::Mutex;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, LazyLock};

/// Shows the progress window of a backup (title, text) and returns what closes it.
pub type ProgressWindow = Arc<dyn Fn(&str, &str) -> Box<dyn FnOnce() + Send> + Send + Sync>;

pub struct AutoBackup;

static STARTED: AtomicBool = AtomicBool::new(false);
static LAST_RUN: LazyLock<AtomicI64> = LazyLock::new(|| AtomicI64::new(now()));
static PROGRESS_WINDOW: Mutex<Option<ProgressWindow>> = Mutex::new(None);

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

impl AutoBackup {
    pub const AUTO: &'static str = "backup.auto";
    pub const MINUTES: &'static str = "backup.minutes";
    pub const IN_SCOPE: &'static str = "backup.inScopeOnly";
    pub const PROGRESS: &'static str = "backup.progress";
    pub const DELETE_ON_EXIT: &'static str = "backup.deleteOnExit";
    pub const PROGRESS_TITLE: &'static str = "Automatic backup";

    /// Beside the project, with ".bak" added.
    pub fn file_for(project: &Path) -> PathBuf {
        let name = project.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        project.with_file_name(format!("{name}.bak"))
    }

    /// The timer does nothing while the setting is off or the project is temporary.
    pub fn start(ctx: &Arc<SuiteContext>) {
        if STARTED.swap(true, Ordering::SeqCst) {
            return;
        }
        let ctx = Arc::clone(ctx);
        LazyLock::force(&LAST_RUN);
        let spawned = std::thread::Builder::new().name("auto-backup".into()).spawn(move || {
            loop {
                std::thread::sleep(std::time::Duration::from_millis(20_000));
                if !Self::due(ctx.settings(), ctx.project_file().is_some(), LAST_RUN.load(Ordering::SeqCst), now()) {
                    continue;
                }
                LAST_RUN.store(now(), Ordering::SeqCst);
                let failure = match Debug::catch(|| Self::back_up(&ctx)) {
                    Ok(Ok(_)) => continue,
                    Ok(Err(e)) => anyhow::Error::from(e),
                    Err(p) => anyhow::anyhow!(panic_text(&*p)),
                };
                Debug::error("automatic backup failed", Some(failure.as_ref()));
                ctx.alert("suite", &format!("Automatic backup failed: {failure}"));
            }
        });
        if spawned.is_err() {
            STARTED.store(false, Ordering::SeqCst);
        }
    }

    pub fn due(s: &Settings, on_disk: bool, last: i64, now: i64) -> bool {
        if !on_disk || !s.get_bool(Self::AUTO, false) {
            return false;
        }
        let minutes = s.get_int(Self::MINUTES, 30).max(1);
        now - last >= i64::from(minutes) * 60_000
    }

    pub fn set_progress_window(w: Option<ProgressWindow>) {
        *PROGRESS_WINDOW.lock() = w;
    }

    /// `None` for a temporary project.
    pub fn back_up(ctx: &SuiteContext) -> io::Result<Option<PathBuf>> {
        let _turn = StateIO::hold(); // or a rename while it waits would leave a backup of the old name
        let Some(project) = ctx.project_file() else { return Ok(None) };
        let target = Self::file_for(&project);
        let o = SaveOptions { in_scope_only: ctx.settings().get_bool(Self::IN_SCOPE, false), ..SaveOptions::from_settings(ctx) };
        let window = PROGRESS_WINDOW.lock().clone();
        let close = match window {
            Some(show) if ctx.settings().get_bool(Self::PROGRESS, false) => {
                let name = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                Some(show(Self::PROGRESS_TITLE, &format!("Backing up the project to {name}...")))
            }
            _ => None,
        };
        let saved = StateIO::save_with(ctx, &target, &o);
        if let Some(close) = close {
            close();
        }
        saved.map(|()| Some(target))
    }

    /// On a clean exit the project itself has just been saved, so the backup may go.
    pub fn on_clean_exit(ctx: &SuiteContext) {
        if let Some(project) = ctx.project_file()
            && ctx.settings().get_bool(Self::DELETE_ON_EXIT, false)
        {
            let _ = crate::core::os::remove_file(Self::file_for(&project));
        }
    }
}
