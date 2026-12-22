//! What the Help menu's entries do: the diagnostics, the browser health check and removing the
//! suite's files.

use super::UiScale;
use crate::agent;
use crate::core::{Launch, Os, SuiteContext, VERSION, os};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HelpActionsCheck {
    pub name: String,
    pub ok: bool,
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SystemFacts {
    pub version: String,
    pub rust: String,
    /// What draws the window.
    pub runtime: String,
    pub os_name: String,
    pub os_version: String,
    pub os_arch: String,
    pub processors: usize,
    /// The process's resident memory.
    pub used_mb: u64,
    /// The machine's memory.
    pub limit_mb: u64,
    pub headless: bool,
    /// `None` when it could not be told.
    pub screen: Option<(i32, i32)>,
    pub scale: String,
    pub temp_dir: String,
    pub browser_found: bool,
}

impl SystemFacts {
    pub fn current(headless: bool, screen: Option<(i32, i32)>, browser_found: bool) -> SystemFacts {
        const MB: u64 = 1024 * 1024;
        let mut sys = sysinfo::System::new();
        sys.refresh_memory();
        let pid = sysinfo::Pid::from_u32(std::process::id());
        sys.refresh_processes_specifics(sysinfo::ProcessesToUpdate::Some(&[pid]), sysinfo::ProcessRefreshKind::new().with_memory());
        let used = sys.process(pid).map_or(0, |p| p.memory());
        SystemFacts {
            version: VERSION.to_string(),
            rust: format!("{} build", if cfg!(debug_assertions) { "debug" } else { "release" }),
            runtime: "native".to_string(),
            // `name` is the kernel's on a Mac, while `os_version` is macOS's.
            os_name: if Os::MAC { "macOS".to_string() } else { sysinfo::System::name().unwrap_or_else(|| std::env::consts::OS.to_string()) },
            os_version: sysinfo::System::os_version().unwrap_or_default(),
            os_arch: std::env::consts::ARCH.to_string(),
            processors: std::thread::available_parallelism().map_or(1, |n| n.get()),
            used_mb: used / MB,
            limit_mb: sys.total_memory() / MB,
            headless,
            screen,
            scale: if UiScale::chosen() { format!("{:?}", UiScale::desired()) } else { "1".to_string() },
            temp_dir: Launch::temp_dir().to_string_lossy().into_owned(),
            browser_found,
        }
    }
}

pub struct HelpActions;

impl HelpActions {
    pub const DIAGNOSTICS_TITLE: &'static str = "Diagnostics";
    pub const BROWSER_HEALTH_TITLE: &'static str = "Browser health check";
    pub const CLEAN_TITLE: &'static str = "Clean RustSuite from computer";
    pub const CLEAN_DONE: &'static str = "RustSuite's data has been removed. The application will now close.";

    /// Nothing about the project or its targets: the text is meant for a problem report.
    pub fn diagnostics(f: &SystemFacts) -> String {
        let mut sb = String::new();
        sb.push_str(&format!("RustSuite {}\n", f.version));
        sb.push_str(&format!("Rust: {}\n", f.rust));
        sb.push_str(&format!("Runtime: {}\n", f.runtime));
        sb.push_str(&format!("Operating system: {} {} ({})\n", f.os_name, f.os_version, f.os_arch));
        sb.push_str(&format!("Processors: {}\n", f.processors));
        sb.push_str(&format!("Memory: {} MB used, {} MB limit\n", f.used_mb, f.limit_mb));
        sb.push_str(&format!("Headless: {}\n", f.headless));
        if !f.headless
            && let Some((w, h)) = f.screen
        {
            sb.push_str(&format!("Screen: {w} x {h}\n"));
        }
        sb.push_str(&format!("Display scale: {}\n", f.scale));
        sb.push_str(&format!("Temporary files: {}\n", f.temp_dir));
        sb.push_str(&format!("Browser: {}\n", if f.browser_found { "found" } else { "not found" }));
        sb
    }

    pub fn browser_health(binary: Option<&str>, listener_running: bool, ca_ready: bool) -> Vec<HelpActionsCheck> {
        let check = |name: &str, ok: bool, detail: &str| HelpActionsCheck { name: name.to_string(), ok, detail: detail.to_string() };
        let runnable = binary.is_some_and(|b| is_executable(Path::new(b)));
        vec![
            check("Browser found", binary.is_some(), binary.unwrap_or("Browser not installed. Open browser downloads the RustSuite browser on first use.")),
            check("Browser can be started", runnable, if runnable { "The file is executable." } else { "The browser file is missing or not executable." }),
            check(
                "Proxy listener running",
                listener_running,
                if listener_running { "A proxy listener is available to receive browser traffic." } else { "No listener is running. Start one in Settings > Tools > Proxy." },
            ),
            check("CA certificate ready", ca_ready, if ca_ready { "HTTPS traffic can be intercepted." } else { "The CA certificate could not be read." }),
        ]
    }

    pub fn clean_home() -> PathBuf {
        std::env::home_dir().unwrap_or_else(|| PathBuf::from(".")).join(".rustsuite")
    }

    /// The warning the owner confirms by typing the word.
    pub fn clean_prompt(home: &Path) -> String {
        format!(
            "This removes RustSuite's data from this computer and closes the application:\n\n  \
             - all user settings\n  \
             - the CA certificate and its key (browsers that trust it will require the new certificate)\n  \
             - the AI Agent's keys, MCP servers and skills\n  \
             - the configuration library and saved items in {}\n\n\
             Project files saved elsewhere are not affected. This cannot be undone.\n\n\
             Type CLEAN to confirm.",
            home.display()
        )
    }

    pub fn clean_confirmed(typed: Option<&str>) -> bool {
        typed.is_some_and(|t| t.trim_matches(|c: char| c <= ' ') == "CLEAN")
    }

    /// Project files are the owner's and are not touched. The error names what is left.
    pub fn clean_from_computer(ctx: &SuiteContext, home: &Path) -> Result<(), String> {
        // Nothing may write to the folder once it is gone.
        ctx.each_tool("shut down", |t| t.shutdown());
        // Windows deletes no file that is open.
        ctx.close_stores();
        // The settings file lives in the folder, and removing a setting writes it again. What the
        // project overrides goes before that, or the user's own values stay behind it.
        ctx.settings().restore(&[]);
        for k in ctx.settings().keys() {
            ctx.settings().remove(&k);
        }
        let mut left = Vec::new();
        for file in agent::moved_files() {
            remove_all(&file, &mut left);
        }
        // std's removal stops at the first failure; the walk then deletes the rest and keeps count.
        if os::remove_dir_all(home).is_err_and(|e| e.kind() != ErrorKind::NotFound) {
            remove_all(home, &mut left);
        }
        if left.is_empty() { Ok(()) } else { Err(Self::clean_left_text(&left, remove_after_exit(&left))) }
    }

    /// `at_exit` when they are deleted once RustSuite has ended.
    pub fn clean_left_text(left: &[PathBuf], at_exit: bool) -> String {
        const SHOWN: usize = 10;
        let mut t = String::from(if at_exit {
            "RustSuite's data has been removed, except for these files, which are in use. They are deleted once RustSuite and its browser have closed:\n"
        } else {
            "RustSuite's data has been removed, except for these files, which could not be deleted. Delete them yourself:\n"
        });
        for p in left.iter().take(SHOWN) {
            t += &format!("\n  {}", p.display());
        }
        if left.len() > SHOWN {
            t += &format!("\n  and {} more", left.len() - SHOWN);
        }
        t + "\n\nThe application will now close."
    }
}

/// Deletes `p` and what it holds, as far as it can; what stays goes into `left`.
fn remove_all(p: &Path, left: &mut Vec<PathBuf>) {
    let before = left.len();
    let dir = std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir());
    if dir && let Ok(entries) = std::fs::read_dir(p) {
        for e in entries.flatten() {
            remove_all(&e.path(), left);
        }
    }
    let removed = if dir { std::fs::remove_dir(p) } else { os::remove_file(p) };
    if removed.is_err_and(|e| e.kind() != ErrorKind::NotFound) && left.len() == before {
        left.push(p.to_path_buf());
    }
}

/// On Windows a hidden PowerShell deletes these once this process has ended, which also ends its
/// browser. Whether it started.
fn remove_after_exit(left: &[PathBuf]) -> bool {
    #[cfg(windows)]
    {
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
        let script = format!(
            "Wait-Process -Id {} -ErrorAction Ignore; $left = $env:RUSTSUITE_CLEAN -split '\\|'; \
             foreach ($i in 1..30) {{ Remove-Item -LiteralPath $left -Recurse -Force -ErrorAction Ignore; \
             $left = @($left | Where-Object {{ Test-Path -LiteralPath $_ }}); if (!$left) {{ break }}; Start-Sleep 1 }}",
            std::process::id()
        );
        // No Windows file name holds a "|".
        let left = left.iter().map(|p| p.as_os_str()).collect::<Vec<_>>().join(std::ffi::OsStr::new("|"));
        os::command(Path::new(&root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe"))
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .env("RUSTSUITE_CLEAN", left)
            .spawn()
            .is_ok()
    }
    #[cfg(not(windows))]
    {
        let _ = left;
        false
    }
}

/// On Windows any file there is.
fn is_executable(p: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(p) else { return false };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        true
    }
}
