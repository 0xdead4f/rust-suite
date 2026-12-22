//! Opens the browser through the proxy, fetching RustSuite's own first when the machine has none.

use super::browser_flags::BrowserFlags;
use super::browser_installer::BrowserInstaller;
use super::embedded_browser::EmbeddedBrowser;
use super::proxy_server::ProxyServer;
use crate::core::SuiteContext;
use crate::core::network_config::os_message;
use std::cell::Cell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub struct BrowserSetup;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpenResult {
    Opened,
    /// No browser, but one can be fetched: ask, then [`fetch`](BrowserSetup::fetch) and
    /// [`open_fetched`](BrowserSetup::open_fetched).
    Fetch,
    Warning(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fetched {
    Cancelled,
    Failed(String),
    Done,
}

impl BrowserSetup {
    pub const OPEN_TITLE: &'static str = "Open browser";
    pub const OPEN_QUESTION: &'static str = "RustSuite's browser is not installed.\nDownload it now? The download is about 250 MB and is required only once.";
    /// The first is the default.
    pub const CHOICES: [&'static str; 2] = ["Download", "Cancel"];
    pub const PROGRESS_TITLE: &'static str = "Downloading browser";
    pub const STARTING: &'static str = "Starting";
    pub const CANCEL: &'static str = "Cancel";
    pub const CANCELLING: &'static str = "Cancelling";

    pub fn open(ctx: &SuiteContext, server: &ProxyServer) -> OpenResult {
        let relax = ctx.settings().get_bool(BrowserFlags::RELAX_KEY, true);
        match EmbeddedBrowser::launch(server, Some("http://rustsuite/"), relax) {
            None => {
                ctx.alert("proxy", &format!("launched browser through the proxy, {}", BrowserFlags::describe(relax)));
                OpenResult::Opened
            }
            Some(err) if err == EmbeddedBrowser::NO_BROWSER && BrowserInstaller::supported() => OpenResult::Fetch,
            Some(err) if err == EmbeddedBrowser::NO_BROWSER => {
                OpenResult::Warning(format!("No Chromium-based browser was found, and the bundled browser supports {} only.", BrowserInstaller::PLATFORMS))
            }
            Some(err) => OpenResult::Warning(err),
        }
    }

    /// An error is a warning to show; no alert is raised on this path.
    pub fn open_fetched(ctx: &SuiteContext, server: &ProxyServer) -> Option<String> {
        EmbeddedBrowser::launch(server, Some("http://rustsuite/"), ctx.settings().get_bool(BrowserFlags::RELAX_KEY, true))
    }

    /// Runs on a thread of its own. `shown` gets the step and the bar (`None` while the size is unknown, else
    /// 0..=1000), never after a cancel; `done` comes last, after the alert for a fetched browser.
    pub fn fetch(ctx: Arc<SuiteContext>, cancelled: Arc<AtomicBool>, shown: impl Fn(&str, Option<i32>) + Send + 'static, done: impl FnOnce(Fetched) + Send + 'static) {
        let _ = std::thread::Builder::new().name("browser-download".into()).spawn(move || {
            let last = Cell::new(None::<Instant>);
            let progress = |what: &str, got: i64, total: i64| {
                if last.get().is_some_and(|t| t.elapsed() < Duration::from_millis(100)) && got != total {
                    return; // ten updates a second is plenty
                }
                last.set(Some(Instant::now()));
                if !cancelled.load(Ordering::SeqCst) {
                    shown(&Self::step(what, got, total), (total > 0).then(|| (got * 1000 / total) as i32));
                }
            };
            let failure = BrowserInstaller::install(&EmbeddedBrowser::install_dir(), &progress, &|| cancelled.load(Ordering::SeqCst)).err();
            done(if cancelled.load(Ordering::SeqCst) {
                Fetched::Cancelled
            } else if let Some(e) = failure {
                Fetched::Failed(format!("The browser could not be downloaded: {}", os_message(&e)))
            } else {
                ctx.alert("proxy", "downloaded RustSuite's browser");
                Fetched::Done
            });
        });
    }

    fn step(what: &str, got: i64, total: i64) -> String {
        if total > 0 { format!("{what}: {} of {} MB", got / 1_000_000, total / 1_000_000) } else { what.to_string() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_reads_in_whole_megabytes() {
        assert_eq!(BrowserSetup::step("Downloading browser", 12_500_000, 250_999_999), "Downloading browser: 12 of 250 MB");
        assert_eq!(BrowserSetup::step("Unpacking", -1, -1), "Unpacking");
    }
}
