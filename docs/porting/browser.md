# Port notes: browser

Java files: src/opensuite/proxy/EmbeddedBrowser.java, src/opensuite/proxy/BrowserInstaller.java, src/opensuite/proxy/BrowserFlags.java, src/opensuite/proxy/BrowserSetup.java (logic only; its dialogs belong to the UI), src/opensuite/proxy/BrowserDesktopEntry.java, src/opensuite/proxy/BrowserWindowIcon.java, src/opensuite/proxy/NewTabPage.java, tests/opensuite/proxy/BrowserInstallerTest.java, tests/opensuite/proxy/NewTabPageTest.java (cases 1-2)

## API

Module `rustsuite_core::proxy`, all re-exported from proxy::*.

BrowserFlags (unit struct):
- consts RELAX_KEY="browser.relaxSecurity", STORE_DATA="browser.storeData", DATA_FOLDER="browser.dataFolder", NO_SANDBOX="browser.noSandbox", GPU="browser.gpu", LOG="browser.log", LOG_FOLDER="browser.logFolder"
- for_testing(relax: bool) -> Vec<String>
- default_data_folder() -> String; default_log_folder() -> String
- stores_data(Option<&Settings>) -> bool; data_folder(Option<&Settings>) -> PathBuf
- from_settings(Option<&Settings>) -> Vec<String>
- describe(relax) -> &'static str

EmbeddedBrowser (unit struct):
- consts NO_BROWSER, EARLY_EXIT_MS
- discovery: find_binary() -> Option<String>; refuses_sandbox(&str); available(); install_dir() -> PathBuf; fetched_root(&Path); tidy_old_install(&Path); runnable(&Path)
- start_failure(i32, Option<&str>) -> Option<String>
- launch(&dyn BrowserProxy, start_url: Option<&str>, relax: bool) -> Option<String> (None means it launched). It holds a global launch lock, picks the profile (stored or a throwaway temp one), clears caches, starts through NewTabPage::start or a plain spawn, and starts the "browser-exit" waiter thread.
- set_on_start_failure(Option<StartFailureHook>), where StartFailureHook = Arc<dyn Fn(&str) + Send + Sync>

trait BrowserProxy { fn running_port(&self) -> i32; fn spki_fingerprint(&self) -> Result<String, String>; fn settings(&self) -> Option<Arc<Settings>>; }

BrowserProcess (Arc): exit_value() -> Option<i32>; is_alive(); wait_for() -> i32; destroy().

BrowserInstaller:
- consts REVISION, CHROME_SHA256, MAC_REVISION, MAC_CHROME_SHA256, WIN_REVISION, WIN_CHROME_SHA256, PLATFORMS, LINUX/MAC/WINDOWS: BrowserBuild
- build() -> Option<BrowserBuild>; supported()
- install(&Path, &dyn InstallProgress, &dyn Fn() -> bool) -> io::Result<()>, which blocks: run it off the UI thread
- verify(&Path, &str) -> io::Result<()>; unzip(zip, dir, cancelled) -> io::Result<()>; runnable(&Path) -> io::Result<bool>
- trait InstallProgress { fn at(&self, step: &str, done: i64, total: i64) }, implemented for any Fn(&str, i64, i64)

NewTabPage:
- is_new_tab(Option<&str>); wrapped(&[String]) -> Vec<String>
- start(cmd, errors: &Path, start_page) -> Option<Arc<BrowserProcess>> (thread "rustsuite-new-tab"; "rustsuite-first-page" on Windows)

BrowserDesktopEntry: WM_CLASS="rustsuite-browser"; install() (Linux, quiet); icon(size) -> tiny_skia::Pixmap.

BrowserWindowIcon: watch(Arc<BrowserProcess>) (Linux with DISPLAY; thread "browser-icon"; python3 -I helper).

BrowserSetup:
- consts OPEN_TITLE="Open browser", OPEN_QUESTION, CHOICES=["Download", "Cancel"], PROGRESS_TITLE="Downloading browser", STARTING="Starting", CANCEL="Cancel", CANCELLING="Cancelling"
- open(&SuiteContext, &dyn BrowserProxy) -> OpenResult {Opened, Fetch, Warning(String)}, which raises the "proxy" alert on success
- open_fetched(&SuiteContext, &dyn BrowserProxy) -> Option<String>
- fetch(Arc<SuiteContext>, Arc<AtomicBool> cancelled, shown: Fn(&str, Option<i32> /*None = indeterminate, else 0..=1000*/), done: FnOnce(Fetched {Cancelled, Failed(String), Done})). It spawns "browser-download"; callbacks run on that thread. On Done it has already alerted "downloaded RustSuite's browser".

## What the UI layer must do

1. Implement BrowserProxy for ProxyServer once it exists (proxy-model owner). running_port: the port of the first listener with running == true, else -1. spki_fingerprint: server.ca().spki_fingerprint(), with the error mapped to its message. settings: the server's settings.

2. Startup failures: at app start, call EmbeddedBrowser::set_on_start_failure(Some(hook)). The hook should forward into the GPUI bridge channel and show a warning dialog titled "Open browser" with the text verbatim. It is called on the "browser-exit" thread.

3. Opening the browser (SuiteFrame action and ProxyTool's launch button): call BrowserSetup::open(ctx, server).
   - Warning(t): show a warning dialog titled OPEN_TITLE.
   - Fetch: show an option dialog with OPEN_QUESTION, buttons CHOICES (default "Download"), title OPEN_TITLE. On Download, show a modeless dialog titled PROGRESS_TITLE: label STARTING, a progress bar 0..1000 (about 360x8 px), and a right-aligned Cancel button. Cancel and window-close both set the AtomicBool, disable the button and change the label to CANCELLING. Then call BrowserSetup::fetch with callbacks that forward to the UI. In `shown`, None means the bar is indeterminate.
   - On done: always close the dialog. Cancelled shows nothing. Failed(t) shows a warning titled with the question's title. Done for the open path calls BrowserSetup::open_fetched(ctx, server) and shows any error as a warning titled OPEN_TITLE.

6. HelpActions: "Browser: found/not found" comes from EmbeddedBrowser::available(); the health checks use find_binary.

7. BrowserSettingsPanel and the Settings > Tools > Browser page (ToolPages) are UI. Use BrowserFlags keys and defaults: RELAX_KEY default true; STORE_DATA default true; DATA_FOLDER default default_data_folder(); NO_SANDBOX default false; GPU default true; LOG default false; LOG_FOLDER default default_log_folder().

9. All core calls that start processes or download (launch, install, find_binary, which runs `which`) must not run on the GPUI main thread.

## Deviations from the Java

- EmbeddedBrowser.launch(ProxyServer, …) becomes `launch(&dyn BrowserProxy, Option<&str>, bool)`. ProxyServer does not exist in main yet, so the new trait BrowserProxy {running_port() -> i32 (-1 when none), spki_fingerprint() -> Result<String, String>, settings() -> Option<Arc<Settings>>} stands in for it. Java's two-argument overload (relax = true) is unused and was folded into the three-argument form.
- Java's Process becomes the new BrowserProcess (Arc, Mutex<Child>): exit_value, is_alive, wait_for (polls every 100 ms), and destroy, which sends SIGTERM like Java's destroy (TerminateProcess on Windows). Exit values follow Java: 128 + signal. onExit().thenRun becomes a thread named "browser-exit" that waits for the browser.
- onStartFailure (Java's default is a Swing warning dialog) becomes `EmbeddedBrowser::set_on_start_failure(Option<StartFailureHook>)`. With no hook set, the reason goes to Debug::log.
- The browser's startup log temp file is deleted when the browser ends. Java's extra deleteOnExit has no equivalent, so a file can be left behind if RustSuite itself exits first.
- deleteTree for the throwaway profile and the cache folders never follows symlinks, and removes dangling links. Java skips those and so can leave a temp profile behind.
- productDirs uses the running executable's folder and its parent where Java used the jar's folder (dist/ or build/) and the product root.
- BrowserInstaller unzips through the zip crate's central directory rather than Java's streaming ZipInputStream. The checks are the same (zip-slip text, "Cancelled.", runnable by ELF magic or #! then chmod +x for all). The Mac path still checks names first, then runs /usr/bin/ditto -x -k.
- The download uses the suite's hyper client over OpenSSL (http2_client::download_client), checked against the OS trust store, on a current-thread tokio runtime. Redirects follow java.net.http NORMAL: 301/302/303/307/308, at most 4, same scheme or to https, "Invalid redirection" when there is no Location. It goes through the suite's upstream or SOCKS proxy, else through `HTTPS_PROXY`; Java's used none. Error texts come from the deepest cause, with " (os error N)" removed.
- Nested Java types were renamed to avoid generic names in the `proxy::*` glob: BrowserInstaller.Build becomes BrowserBuild and BrowserInstaller.Progress becomes InstallProgress (blanket impl for Fn(&str, i64, i64)).
- NewTabPage: is_new_tab takes Option<&str>. The Windows debugging-socket channel uses tungstenite with a 200 ms read poll on a shared Mutex, so writers can interleave; the poll also notices the browser exiting (Java's onExit END). Java's global `static synchronized write` lock is a per-channel lock. Timeout and error texts in debug logs are Rust's, not Java exception names.
- mkfifo is run as the `mkfifo -m 600` command, as in Java. The child's stdin is /dev/null rather than an unused pipe.
- The Java2D icon is drawn with tiny-skia (anti-aliased, same geometry and colours, round caps) and PNGs are written by tiny-skia. Pixels are not byte-identical to Java2D.
- BrowserDesktopEntry runs its cache-refresh tools without waiting, as Java does, but reaps each one on a small thread (Rust does not reap children automatically).
- BrowserSetup has no Swing. open() returns OpenResult {Opened, Fetch, Warning(text)}, and fetch(ctx, cancelled, shown, done) runs the "browser-download" thread with the same 100 ms progress throttle and step texts, then reports Fetched {Cancelled, Failed(full dialog text), Done}. The cancelled check happens at the end of the thread rather than on the EDT.

## Open issues

- BrowserProxy is not yet implemented for ProxyServer: ProxyServer was not in main at merge time. Until someone implements it, nothing can call EmbeddedBrowser::launch or BrowserSetup::open/open_fetched.
- The Windows-only paths are compiled and tested on macOS but not run on Windows: start_by_port/serve_by_port (exercised here against a stand-in socket), system_browsers env-var candidates, and BrowserProcess::destroy via TerminateProcess.
- BrowserDesktopEntry::install and BrowserWindowIcon::watch (Linux/X11) are only unit-tested for icon data and the helper text; they were not run against a real desktop.

## Tests

- browser_installer_test::a_browser_fetched_by_an_earlier_version_is_moved_out_of_plain_sight_once <- BrowserInstallerTest "a browser fetched by an earlier version is moved out of plain sight, once"
- browser_installer_test::an_old_folder_holding_anything_else_is_kept <- "an old folder holding anything else is kept"
- browser_installer_test::a_browser_that_gives_up_as_it_starts_is_explained <- "a browser that gives up as it starts is explained"
- browser_installer_test::the_pinned_build_is_the_one_tools_versions_names <- "the pinned build is the one tools/versions names"
- browser_installer_test::a_download_that_does_not_match_its_checksum_is_refused <- "a download that does not match its checksum is refused"
- browser_installer_test::programs_come_out_runnable_and_nothing_lands_outside_the_folder <- "programs come out runnable and nothing lands outside the folder"
- browser_installer_test::a_macos_app_bundle_keeps_its_links_and_modes <- "a macOS app bundle keeps its links and modes" (cfg macos, like the Java Os.MAC guard)
- new_tab_page_test::the_browsers_own_new_tab_page_is_told_from_any_other_page <- NewTabPageTest "the browser's own new-tab page is told from any other page"
- new_tab_page_test::the_browser_is_started_with_a_private_channel_and_its_own_arguments_unchanged <- "the browser is started with a private channel and its own arguments unchanged"
- New Rust unit tests: embedded_browser::tests::{the_command_carries_the_proxy_the_ca_and_the_start_page_last, a_process_ends_with_javas_exit_values, spawn_failures_read_as_javas}; browser_installer::tests::{normalize_is_lexical_like_java, runnable_reads_the_first_bytes, the_reader_marks_programs_and_refuses_paths_outside, a_download_follows_a_redirect_and_reports_its_progress}; new_tab_page::tests::{a_new_tab_is_sent_to_the_start_page_over_the_pipes, a_new_tab_is_sent_to_the_start_page_over_the_debugging_socket, a_tab_that_moved_on_counts_again_and_a_page_is_tracked_once_live}; browser_desktop_entry::tests::the_icon_is_a_white_globe_on_an_orange_disc; browser_window_icon::tests::the_icon_property_is_each_size_then_its_argb_pixels; browser_setup::tests::progress_reads_in_whole_megabytes

## Shared changes

- crates/rustsuite-core/Cargo.toml: three deps were added in alphabetical order: `libc = "0.2"`, `tiny-skia = "0.12"` (already in Cargo.lock through gpui/resvg) and `zip = { version = "9", default-features = false, features = ["deflate-flate2"] }`. libc went in earlier, during the early merge; the others went in at the final merge, as targeted edits.
- crates/rustsuite-core/src/proxy/mod.rs: added `pub mod`/`pub use` pairs for browser_flags, embedded_browser, browser_installer, new_tab_page, browser_desktop_entry, browser_window_icon and browser_setup. These were targeted edits; no other agent's lines were in the file at the time.
- New file tools/versions at the repo root: a verbatim copy of the Java project's tools/versions, the single source of truth for pins. The pins test reads it from CARGO_MANIFEST_DIR/../../tools/versions.
- No core-group files were changed. Used core APIs: network_config::os_message (pub(crate)), Launch::temp_dir, Debug::log/error, SuiteContext::{settings, alert}, Settings, core::{Cdp::json_escape, JsonValue}.
