# Port notes: ui-shell-project

Java files (view halves; the rules and texts were already in `rustsuite_core::ui`):
src/opensuite/ui/ProjectStartupDialog.java, ProjectSizeDialog.java, ExitPrompt.java, the project
flows of SuiteFrame.java (title, status line, autosave timer, Project menu, renameProject,
saveProjectCopy, confirmExit, exitNow), StateIO.java (saveDialog, restoreDialog, restoreAsync's
progress window and error box), Main.java (what the startup choice and a command-line project
do), Restart.java (`ask`) and AutoBackup.java (its progress window).

Rust: `crates/rustsuite/src/project/` (module `rustsuite::project`), tests
`crates/rustsuite/tests/project_*_test.rs`.

## API

- `project::init(cx)`: once, after `rustsuite_ui::init`, before the first window. Registers the
  `ExitPromptLayer` Root plugin (the question layer of every window opened later) and installs
  `AutoBackup::set_progress_window`.
- `project_startup_dialog::show(title, recents, always_trust, cx, done)
  -> Result<(AnyWindowHandle, Entity<ProjectStartupDialog>)>`. Opens its own window centred on
  the screen. `done(Some(StartupChoice))` comes on Next once the checks pass. `done(None)` comes
  on Cancel or the close box, after the window has gone.
  - `StartupChoice { mode: Mode, file: Option<PathBuf>, project_name, trust_file }`.
  - `Mode::{Temporary, New, Open}`.
  - Also `short_date(millis)` ("d/M/yyyy"), `LABEL_W`, `WELCOME`.
  - Methods: `apply_defaults`, `mode`, `select`, `choice`.
  - Element ids: `startup-temporary|new|open`, `startup-name`, `startup-new-file`,
    `startup-open-file`, `startup-choose-new|open`, `startup-trust`,
    `startup-cancel`, `startup-next`, `startup-recents`, `("recent-th", i)`.
- `startup::start_chosen(ctx, choice, window, cx)`: `Main::started`, then by mode:
  - New: `Main::create_chosen` in the background; a failure shows a box titled "New project".
  - Open: `Main::open_chosen` behind the "Opening project" progress window.
  - Temporary: nothing.
- `startup::open_project_from_arg(ctx, file, window, cx)`: `Main.openProjectFromArg`, as if the
  dialog had chosen the file: Open when it exists, New when it does not, never trusted.
- `suite_frame` (re-exported from `project`):
  - Title: `window_title(ctx)` ("RustSuite - NAME"), `project_label(f)`. The frame keeps it
    in the title bar (`SuiteFrame::keep_title`, the context's one project-file listener).
  - Status line: `set_status_sink(sink, cx)`, `set_status(Option<&str>, cx)` (deferred; `None`
    is " ").
  - Autosave: `saved_status(time, size)`, `start_autosave(ctx, cx)` (every 30 s,
    `AUTOSAVE_INTERVAL`).
  - Project actions: `rename_project`, `save_project_copy` (`CopyChoices::new/apply`).
  - Exit: `confirm_exit`, `exit_now`.
  - Consts: `NO_CONFIRM_CLOSE` = "suite.noConfirmClose", `RENAME_TITLE`, `COPY_TITLE`.
- `state_io`:
  - Dialogs: `save_dialog`, `restore_dialog` (RustSuite > Save state / Restore state, and
    Project > Import project file), `restore_async(ctx, file, window, cx, on_done)`.
  - Progress: `progress_window(title, text, min_w, closable, near, cx)`, `ProgressView`,
    `busy_bar()`.
  - JOptionPane helpers: `confirm`, `confirm_or` (No/Yes, Enter = Yes), `lines(text)` (one
    label per line, a blank line is a font-size+2 gap).
- `project_size_dialog::show(ctx, window, cx)` counts in the background, then calls
  `open(rows, note, window, cx)`.
- `exit_prompt`:
  - Asking: `ask(window, cx, ExitQuestion, on_yes, on_no)` and
    `ask_exit(window, cx, risk, on_exit)`. Only one question at a time; a second request is
    ignored.
  - Querying: `is_asking(window, cx)`.
  - Ids: `exit-prompt`, `exit-prompt-card`, `exit-prompt-cancel`, `exit-prompt-yes`.
- `restart::ask(window, cx, ctx, change, apply, refused)`: the ExitPrompt with
  `Restart::question`. Yes saves the project in the background (`StateIO::save_before_restart`),
  then runs `apply`. A failed save asks whether to restart anyway; No runs `refused`.

## Wiring (what the app must do)

1. Before the first window: `rustsuite_ui::init(cx)`, then `rustsuite::project::init(cx)`.
2. Starting a project:
   - With no project on the command line: `project_startup_dialog::show(&Main::title(),
     RecentProjects::load(), always_trust, cx, done)`. Take the defaults from
     `Main::startup_defaults(ctx.settings())`.
   - In `done`: `None` means quit. `Some(choice)` means open the main window, then
     `startup::start_chosen(&ctx, choice, window, cx)` inside it.
   - With `Main::project_arg(&Main::launch_args())` set: skip the dialog and call
     `startup::open_project_from_arg` once the main window is up.
3. Main window:
   - `project::set_status_sink(|text, cx| /* status label */, cx)`.
   - `project::start_autosave(&ctx, cx)`.
   - `window.on_window_should_close(cx, |window, cx| { project::confirm_exit(&ctx, window, cx); false })`.
     Route the quit command and RustSuite > Exit to `confirm_exit` as well.
4. Menus:
   - RustSuite > Save state calls `project::save_dialog`; Restore state calls
     `project::restore_dialog`.
   - The Project menu is the frame's (`SuiteFrame::build_menus`): Project settings >, Rename,
     Save copy, Import project file, separator, Project size.
5. Text-size change: `restart::ask(window, cx, &ctx, "the new text size", apply, refused)`.
   - `apply` stores the setting and relaunches `std::env::current_exe()` with
     `Restart::arguments_for(&ctx)` (Java: `UiScale.changeTo(scale, Restart.arguments(ctx))`).
   - `refused` puts the control back.
6. AutoBackup is started by `Main::after_frame`. Its progress window appears through the hook
   that `init` installed.

Threading: saves, renames, copies, the project-size count, restore and autosave all run off the
UI thread. Results come back through `async_channel` or background tasks. No lock is held while
calling out.

## Shared changes

- `rustsuite-ui/src/ui.rs`, `OptionDialog`:
  - New `default_button(index)`: the button Enter chooses when it is not the filled one (the
    `JOptionPane` initial value, such as Yes of a YES_NO question).
  - Enter's answer is now deferred until the dialog has closed, as a click's already was.
    Before, a dialog opened by the answer (for example Rename's "already exists" warning) was
    the one the close took away.
  - Tests: `crates/rustsuite-ui/tests/option_dialog_test.rs` (5).
- `crates/rustsuite/Cargo.toml`: added `async-channel`, `chrono` (clock), and a dev-dependency
  on rustsuite-ui with `test-support`.
- `crates/rustsuite/src/lib.rs`: `pub mod project;`.

## Deviations

- Short dates are fixed "d/M/yyyy" instead of the locale's SHORT style.
- JOptionPanes are in-window gpui-component dialogs.
- Work Java ran on the event thread now runs in the background: saves, renames, copies, the
  project-size count, and Restart's save before `apply`.
- The recent-projects table re-fits its columns to the viewport width as JTable AUTO_RESIZE
  does (preferred 130/330/130, minimum 15). A column the user dragged is re-fitted on the next
  width change.
- Window sizes are computed rather than packed.
- GridBag's fallback to minimum sizes, for a window narrower than preferred, is not reproduced:
  the fields and the table shrink instead.
- The autosave status always shows seconds (HH:MM:SS). Java's `LocalTime.withNano(0)` printed
  10:15 at 10:15:00.
- The backup progress window is not waited for.
- `init` must run before any window opens: ExitPrompt panics in a window without its layer.
- ExitPrompt keys: Space presses the focused button; Escape works while the focus is in the
  layer.
- Rename uses its own "Input" dialog ([Cancel][OK], OK the default, text selected).
  `ui::input_dialog_with` orders [OK][Cancel], which is not JOptionPane's macOS order.
- The Save copy dialog width is computed.
- Message text uses one label per line with the font's height as line height.
- `shut_down` runs the tools' shutdown in the background, then `cx.quit()`.
- Table cells ellipsize clipped text.

## Tests

- `crates/rustsuite/tests/project_startup_dialog_test.rs` (10).
- `crates/rustsuite/tests/project_exit_test.rs` (7). These are the UI counterparts of
  ExitPromptTest and RestartTest, whose logic is tested in core.
- `crates/rustsuite/tests/project_flows_test.rs` (12).
- `project::project_startup_dialog::tests` (4): the column fitting.

The tests never call `RecentProjects::record` paths (they would write
`~/.rustsuite/recent-projects.tsv`), and they use `Settings::in_memory()`.

## Visual check

Each view was checked in light; the startup dialog also in dark and narrow; the startup dialog
without recents, and project size, also in dark.
- Fixed after the captures:
  - The clipped "Last Accessed" column, by re-fitting the columns.
  - Clipped cells without an ellipsis.
  - The 31px blank-line gap (now 27 = 14 + 13).
  - The vanished "already exists" warning, through the OptionDialog Enter deferral.

## Open issues

- In the shared `OptionDialog`, the "x" close button takes the first focus ring. Its message
  line height is 18, not 14; this port's dialogs pass `lines()` and are fine.
- gpui-component's table paints stripe rows below the last row of the recent-projects and
  project-size tables.
- gpui-component dialog titles and PopupMenu labels are not recorded as test text. The tests
  check them through MenuItem roles or not at all; the titles were checked visually.
- No test covers the startup dialog's close box (the test window has no close simulation).
- The rename path that succeeds records the recent project, so it is untested headless.
