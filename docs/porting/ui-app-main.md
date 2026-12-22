# Port notes: ui-app-main

Java files: src/opensuite/ui/Main.java (`main`, `showMain`, `projectArg`, `openProjectFromArg`,
`handleStartupFailure`: the part on the event thread; the rest was already
`rustsuite_core::ui::Main`) and src/opensuite/ui/Bootstrap.java (`registerTools`). Spec:
ui-shell.md 1.3, 1.4, 2.1 and 2.2.

Rust: `crates/rustsuite/src/main.rs` (the program), `crates/rustsuite/src/app.rs`
(`rustsuite::app`), `crates/rustsuite/src/bootstrap.rs` (`rustsuite::bootstrap`). Tests:
`crates/rustsuite/tests/app_main_test.rs`.

## API

- `main.rs`: on Windows the program has no console (`windows_subsystem = "windows"`). The
  arguments are read lossily as UTF-8. `Main::before_ui(&args)` prepares the start, then the app
  runs with `rustsuite::app::run()`.
- `rustsuite::app::run()`: `Main.main` from its `invokeLater` on. It sets up
  `rustsuite_ui::init` and `rustsuite::project::init`, then starts in the loop's first turn (the
  launch callback is not an update, so what the start defers would otherwise wait). The start
  does the following, in order:
  1. `Main::create_context(&Main::home())`;
  2. `Main::after_frame` (AutoBackup);
  3. `bootstrap::register_tools`;
  4. `settings::install`;
  5. `browser_setup::install` with the proxy tool's server;
  6. the quit hook;
  7. `start` with `Main::project_arg(&Main::launch_args())`.
- `rustsuite::app::start(ctx, registered, project, cx)`: everything from the tools on, and the
  seam the tests drive. The two paths:
  - With `project`, the main window opens, then `startup::open_project_from_arg` runs inside it.
  - Without one, the startup dialog (`project_startup_dialog::show`) opens with
    `Main::title()`, `RecentProjects::load()` and `Main::startup_defaults`. When it is left:
    - Cancel or its close box: `cx.quit()`.
    - Next: the main window, then `startup::start_chosen` inside it (which raises
      "RustSuite VERSION started").
- `rustsuite::bootstrap::Registered { tools, proxy_server }`. Its fields:
  - the tools, in tab order;
  - the proxy tool's server function, for `frame::open` and `browser_setup::install`.
- `rustsuite::bootstrap::register_tools(&ctx) -> Registered`: `Bootstrap.registerTools`. It
  makes the tools: target, proxy (`ProxyUi::new`, its core kept for the server), intruder,
  repeater.

## Java's startup sequence, step by step

| Java (spec 1.3 / 1.4) | Rust |
|---|---|
| 2-4, 7-8: Migration, launchArgs, uncaught handler, `--debug`, temp dir, NetworkConfig, "entering EDT" | `Main::before_ui` (core), from `main.rs` |
| 5-6: memory and scale relaunch | none (`UiScale` is always applied); `--print-scale`, which served the launcher, is gone |
| SOCKS `Authenticator` | core `NetworkConfig::socks_login` (no global authenticator in Rust) |
| 9.1 "creating SuiteContext and SuiteFrame", disk stores | `Main::create_context` in `app::launch` |
| 9.4 AutoBackup | `Main::after_frame` in `app::launch`, before the dialog as in Java |
| 9.5 "registering tools", `Bootstrap.registerTools` | `bootstrap::register_tools` in `app::launch` |
| 9.5 "building UI (frame.buildUi)", `buildUi()` | `app::show_main`: `frame::open` |
| 9.6 size and maximise | `frame::open` (`Main::window_size` of the primary screen's work area) |
| 9.7 showMain: "showing main window (WxH)", toFront, "main window is visible" | `app::show_main` (the size is the window's content size); `cx.activate(true)` |
| 9.8 project argument | `app::start` with `project`: `show_main`, then `startup::open_project_from_arg` |
| 9.9 startup dialog, "startup dialog closed: proceeded=P mode=M", exit(0) on cancel, showMain, started alert, NEW/OPEN/TEMPORARY | `app::start` without `project`; the mode is logged with Java's enum names |
| 10 failure: `Debug.error("startup failed while building the UI", t)`, "Failed to start: " + t titled "error", exit(1) | `app::fail`: logged and printed, with no box; `app::guarded` sends a panic there |
| 1.4 exit: confirmExit, exitNow, tools' shutdown, AutoBackup.onCleanExit, exit(0) | `project::confirm_exit` / `exit_now` (project scope), then `cx.quit()` |
| JVM shutdown hooks at `System.exit` | `cx.on_app_quit` in `app::launch`. It runs once GPUI has closed the windows: `close_store()` of both stores |

## Wiring: every app-level item in docs/porting, and where it is done

| Item (doc) | Done in |
|---|---|
| `rustsuite_ui::init`, then `project::init`, before any window (ui-shell-frame, ui-shell-project) | `app::run` |
| `settings::install(&ctx, cx)` (ui-shell-settings) | `app::launch` |
| `browser_setup::install(server, cx)`: ResponseStager, browser start failure (ui-proxy-shared 1, ui-proxy-a 6) | `app::launch`, with `Registered::proxy_server` |
| `Shell::launch_browser` (ui-proxy-shared 2) | `frame` (FrameShell) |
| Tools in tab order: target, proxy, intruder, repeater (ui-shell-frame 2, ui-repeater, ui-intr-b, ui-target-a) | `bootstrap::register_tools`; `frame::open` enters, initialises and tabs them |
| Proxy built with `ProxyUi::new`, its core kept for the server (ui-proxy-a 6) | `bootstrap::register_tools` |
| `frame::open`, then `Main::after_frame`, then the project start (ui-shell-frame 3) | `app` (`after_frame` runs before the dialog, as Java's did; see Deviations) |
| Startup dialog, `start_chosen`, `open_project_from_arg` (ui-shell-project 2) | `app::start` |
| Title, status sink, autosave, close box, quit, Exit (ui-shell-project 3) | `frame::open` |
| `MessageStore`/`WebSocketStore::close_store()` at exit (API.md) | `app` quit hook, and before exit(1) |
| `NetworkConfig::apply_startup` once at launch (tls.md) | `Main::before_ui` (core); `NetworkConfig::bind` is `SuiteContext::new`'s |
| `windows_subsystem = "windows"` (packaging.md) | `main.rs` |
| `--debug` | `Main::before_ui` |
| PlatformAuth prompter; HttpClient timeouts; store caps | `frame::open` |
| AutoBackup start; its progress window; `on_clean_exit` | `Main::after_frame`; `project::init`; `project::exit_now` |
| Intruder `generators::set_custom_lists` (ui-intr-a) | the intruder tool's `init` |
| `ProxyTool::bind_options` (ui-proxy-b) | the proxy tool |

## Shared changes

- `crates/rustsuite/src/lib.rs`: `pub mod app; pub mod bootstrap;`.

## Deviations

- The order around the startup dialog follows the spec's GPUI mapping (2.1): the dialog opens
  first and the main window after it. The main window opens only after the dialog, so the
  following happen after the dialog rather than before it as in Java:
  - the tools' `init`: the proxy starts listening, and the sinks the tools own are registered;
  - the tabs.

  The tools are still made before the dialog. So is `after_frame` (AutoBackup), as in Java.
- No macOS application menu while the startup dialog is up, so Cmd+Q does nothing there. Java's
  quit handler, set by the SuiteFrame constructor, exited. Cancel and the close box quit.
- The "opening project from the command line" log line comes after "main window is visible"
  rather than before "showing main window": `startup::open_project_from_arg` writes it, and it
  runs once the window is up.
- "showing main window (WxH)" logs the window's content size (Java: the frame's size). With
  the menus unmerged on macOS, the native title bar is outside it.
- A failed start, by an error or a panic, shows no "error" box, because GPUI shows no more
  windows once an update has unwound. Instead:
  1. It is logged with `Debug::error("startup failed while building the UI: ...")`. A Windows
     build has no console, so there the log is the only place that says why.
  2. "Failed to start: ..." is printed.
  3. The exit hooks run and the process exits with status 1.
- `System.exit` ran Java's shutdown hooks on SIGINT and SIGTERM too. Here a signal ends the
  process without the quit hook, and the temporary stores stay.
- No memory or scale relaunch. `UiScale` is applied in-process, so neither ever triggers.

## Tests

`cargo test -p rustsuite --test app_main_test`. The tests run headless, with settings in memory
and a scratch HOME.

- `the_tools_take_bootstraps_order`: the real tools in tab order (target, proxy, intruder,
  repeater); no proxy server before the proxy starts.
- `without_a_project_the_startup_dialog_comes_first`: over stand-in tools, only the dialog
  opens. There is no main window, and no tool is entered yet.
- `cancel_opens_no_main_window`: the dialog goes, no main window opens, and there is no
  "started" alert.
- `next_opens_the_main_window_and_says_the_suite_started`: the main window, the tools entered
  in order with their tabs drawn, "RustSuite VERSION started", and a temporary project.
- `a_project_on_the_command_line_skips_the_dialog`: only the main window opens. The file is
  created and bound, "New project: NAME" is raised, and there is no "started" alert.

## Visual check

The real binary was run (`target/debug/rustsuite`, debug build) with HOME set to a scratch
folder. Each window was captured on its first frame, because the screen was locked.

- Startup dialog, light and dark (`RUSTSUITE_THEME=dark`): it is titled "RustSuite dev" and
  matches the dialog's spec. Its recent projects list the files the runs below created.
- Main window from a project argument, light: the title is "RustSuite dev - shot", and these
  were checked:
  - the menus: RustSuite, Project, Intruder, Repeater, View, Help;
  - the tabs: Target, Proxy, Intruder, Repeater;
  - the status bar;
  - Proxy > HTTP history in dark.
- The failure box, forced once with a temporary knob that was not merged: a 386x131 window
  titled "error", with the error mark, "Failed to start: <error>" and OK at the right.
- Nothing stopped the app from starting, so nothing needed fixing in this scope. The debug
  log of a start reads, in order:
  1. "main() starting"
  2. "scale already applied"
  3. "temporary files in"
  4. "entering EDT"
  5. "creating SuiteContext and SuiteFrame"
  6. "registering tools"
  7. "showing startup project dialog", or with a project: "building UI", "showing main
     window", "main window is visible", "opening project from the command line".
- Not this scope's: on the first frame the tables of Target > Site map and Proxy > HTTP history
  have their scroll bar part way down the pane. With a locked screen no second frame could be
  taken to see whether it settles.

## Open issues

- The rename to RustSuite is pending; the app still says RustSuite and `~/.rustsuite`.
- Settings > Network > TLS still reads "...ciphers of your Java installation". GUIDE 19 asks for
  the port's words (OpenSSL); that is the network pages' text.
- The quit hook could not be watched in the real app, because a locked screen allows no
  clicks. It is GPUI's documented `on_app_quit` order (windows closed first, then the futures
  polled), read from gpui-pre 0.3.15.
