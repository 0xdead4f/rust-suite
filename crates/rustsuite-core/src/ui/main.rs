//! The start of the application, less its windows.

use super::{AutoBackup, RecentProjects, SaveOptions, StateIO, UiScale, file_name};
use crate::core::{Debug, Launch, Migration, NetworkConfig, Settings, SuiteContext, os};
use parking_lot::RwLock;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub struct Main;

static LAUNCH_ARGS: RwLock<Vec<String>> = RwLock::new(Vec::new());

impl Main {
    pub const VERSION: &'static str = crate::core::VERSION;
    /// Title of the error box of [`create_chosen`](Self::create_chosen).
    pub const NEW_PROJECT_TITLE: &'static str = "New project";

    pub fn title() -> String {
        crate::core::title()
    }

    pub fn launch_args() -> Vec<String> {
        LAUNCH_ARGS.read().clone()
    }

    pub fn set_launch_args(args: &[String]) {
        *LAUNCH_ARGS.write() = args.to_vec();
    }

    /// Everything `main` did before the first window: settings kept under the product's former
    /// name come across, a chosen scale goes to X11, the arguments are kept, failures on every
    /// thread are caught and logged (`--debug` logs to a file too), the data folder is made
    /// private, and the temporary folder and the network options at start are applied.
    pub fn before_ui(args: &[String]) {
        Migration::run();
        UiScale::apply_to_windows();
        Self::set_launch_args(args);
        Debug::install_uncaught_handler();
        Debug::keep_errors_on_disk();
        // It holds the CA key, secrets and recorded traffic.
        if let Err(e) = os::private_dir(Self::home()) {
            Debug::error(&format!("could not make {} private", Self::home().display()), Some(&e));
        }
        if args.iter().any(|a| a == "--debug") {
            Debug::enable();
        }
        Debug::log(&format!("main() starting, args=[{}]", args.join(", ")));
        Debug::log(&format!("temporary files in {}", Launch::apply_temp_dir(&Settings::new())));
        NetworkConfig::apply_startup(&Settings::new());
    }

    pub fn home() -> PathBuf {
        std::env::home_dir().unwrap_or_default().join(".rustsuite")
    }

    /// On unix, `quit` runs at the first SIGTERM, SIGHUP or SIGINT, and the second ends the process
    /// at once. Elsewhere nothing.
    pub fn on_quit_signal(quit: impl FnOnce() + Send + 'static) {
        #[cfg(unix)]
        {
            use std::task::Poll;
            use tokio::signal::unix::{SignalKind, signal};
            let started = tokio::runtime::Builder::new_current_thread().enable_io().build().and_then(|rt| {
                // Registered before this returns, so no signal falls to the default action after it.
                let signals = {
                    let _in = rt.enter();
                    [SignalKind::terminate(), SignalKind::hangup(), SignalKind::interrupt()].map(signal).into_iter().collect::<io::Result<Vec<_>>>()?
                };
                std::thread::Builder::new().name("quit-signals".into()).spawn(move || {
                    let mut signals = signals;
                    let mut next = || rt.block_on(std::future::poll_fn(|cx| if signals.iter_mut().any(|s| s.poll_recv(cx).is_ready()) { Poll::Ready(()) } else { Poll::Pending }));
                    next();
                    quit();
                    next();
                    std::process::exit(1);
                })
            });
            if let Err(e) = started {
                Debug::error("could not listen for quit signals", Some(&e));
            }
        }
        #[cfg(not(unix))]
        let _ = quit;
    }

    /// Bodies and WebSocket payloads are kept on disk, not in memory, so a long session stays bounded.
    pub fn create_context(home: &Path) -> Arc<SuiteContext> {
        Debug::log("creating SuiteContext and SuiteFrame");
        let ctx = SuiteContext::new();
        ctx.store().use_disk_store(&home.join("traffic"));
        ctx.ws_store().use_disk_store(&home.join("ws-traffic"));
        ctx
    }

    pub fn after_frame(ctx: &Arc<SuiteContext>) {
        AutoBackup::start(ctx);
    }

    /// The ideal size, never larger than the work area; true when even that fills it, so the window
    /// starts maximised.
    pub fn window_size(work_width: i32, work_height: i32) -> (i32, i32, bool) {
        let w = work_width.min(1280);
        let h = work_height.min(860);
        (w, h, w >= work_width - 8 && h >= work_height - 8)
    }

    pub fn startup_defaults(s: &Settings) -> bool {
        s.get_bool(StateIO::ALWAYS_TRUST, true)
    }

    /// The first argument that is not a flag and names a project file.
    pub fn project_arg(args: &[String]) -> Option<PathBuf> {
        args.iter().find(|a| !a.starts_with("--") && StateIO::is_project_name(a)).map(PathBuf::from)
    }

    pub fn started(ctx: &SuiteContext) {
        ctx.alert("suite", &format!("RustSuite {} started", Self::VERSION));
    }

    /// The session is bound to the new file, so every exchange streams to disk and saves stay cheap.
    pub fn create_chosen(ctx: &SuiteContext, project_file: &Path, project_name: Option<&str>) -> Result<(), String> {
        match StateIO::bind_new(ctx, project_file, &SaveOptions::from_settings(ctx)) {
            Ok(()) => {
                RecentProjects::record(project_name, Some(project_file));
                ctx.alert("suite", &format!("New project: {}", file_name(project_file)));
                Ok(())
            }
            Err(e) => Err(format!("Could not create the project file:\n{e}")),
        }
    }

    /// `trusted` is for this open only. The error is the opening thread's, which could not be started.
    pub fn open_chosen(
        ctx: &Arc<SuiteContext>,
        project_file: &Path,
        project_name: Option<&str>,
        trust: bool,
        done: impl FnOnce(io::Result<usize>) + Send + 'static,
    ) -> io::Result<()> {
        if trust {
            StateIO::trust_once(Some(project_file));
        }
        let c = Arc::clone(ctx);
        let file = project_file.to_path_buf();
        let name = project_name.map(str::to_string);
        StateIO::restore_async(ctx, project_file, move |r| {
            if let Ok(n) = &r {
                RecentProjects::record(name.as_deref(), Some(&file));
                c.alert("suite", &format!("Opened project {} ({n} items)", file_name(&file)));
            }
            done(r);
        })?;
        Ok(())
    }

    pub fn failure_text(t: &dyn std::fmt::Display) -> String {
        format!("Failed to start: {t}")
    }
}
