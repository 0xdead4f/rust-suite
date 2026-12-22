# Port notes: ui-repeater

Java files: src/opensuite/repeater/RepeaterTool.java (the Swing half: the page and its intro, the numbered tab strip, `RepeaterTab`'s bars, editors and status line, the settings, history and version menus, "Configure target details", the rename prompt, "Save entire history", `menus()`/`fillMenu`, `tabs()`), src/opensuite/repeater/RepeaterSettingsPanel.java (Settings > Tools > Repeater). The logic is `rustsuite_core::repeater` (small-a). Spec: small-tools.md 2.1, 2.2, 3.1, 3.2, the repeater rows of 4, and 4.15.

## API

Crate `rustsuite-repeater` (crates/tools/repeater):

- `tool(ctx: &Arc<SuiteContext>) -> Box<dyn ToolUi>`: Java `new RepeaterTool()`.
- `Repeater` (repeater_tool.rs), the core half, `Send + Sync`, made as an `Arc`:
  - `Repeater::new(ctx) -> Arc<Repeater>`.
  - `model() -> MutexGuard<RepeaterTool>`: the tabs' model. Hold it briefly and call nothing under it that calls back into the Repeater.
  - `ToolModule`:
    - name is "repeater".
    - `init(ctx)` registers the "repeater" sink. "Send to Repeater" adds a tab to the model on the sender's thread and the page brings it to the front.
    - `save_state()` is a JSON array of `RepeaterTabState` (title, host, port, secure, request, response), or None with no tabs.
    - `restore_state(value)`: the saved tabs replace the open ones, the last in front.
- `RepeaterUi` (repeater_tool.rs), the UI half:
  - `RepeaterUi::new(core)`.
  - `page() -> Rc<RefCell<Option<Entity<RepeaterView>>>>`: the page once `tabs` made it (the tests drive it).
  - `ToolUi`:
    - `tabs()` registers Settings category "Repeater" and returns one tab, "repeater".
    - `menus()` is the "repeater" menu, built each time it opens: the front tab's settings rows, an "Action" submenu holding the request editor's right-click menu (`MessageEditor::fill_menu`), then the actions on every tab ("Send all tabs in sequence/parallel", ...).
- `RepeaterView` (repeater_tool.rs), the page:
  - `new(core, window, cx)`.
  - `selected() -> usize` and `select(index, cx)`.
  - `editors(index) -> Option<(request, response)>`, the tab's two `Entity<MessageEditor>`.
  - `tab_action(TabAction, index, window, cx)`: a row of the tab's right-click menu.
- `settings_page(settings, window, cx) -> SettingsPage` (repeater_settings_panel.rs): Java `new RepeaterSettingsPanel(s)`.
- Element ids for tests (`.test_support()` wrappers):
  - Page and strip: repeater-page, repeater-tabs.
  - Bar: repeater-send, repeater-gear, repeater-cancel, repeater-prev, repeater-next, repeater-target, repeater-version, repeater-help.
  - Target dialog: repeater-target-host, repeater-target-port, repeater-target-sni, repeater-target-https.
  - Settings: repeater-restore-defaults (the gear popup), repeater-stream-timeout (the Settings pane).
- Threading (GUIDE 21):
  - The model sits behind a `parking_lot::Mutex` in `Repeater`.
  - A send's worker hands its outcome to the model on its own thread (`RepeaterTool::handle_unlogged`), logs it once the lock is let go, then posts `Job::Changed` to the page through the `bridge::connect_in` poster.
  - "Send all tabs in sequence" runs on the core's "repeater-sequence" thread. For each tab it posts `Job::Send` to the page, waits on a channel for that tab's worker, then joins it.
  - "Save entire history" writes its file on the background executor.

## Wiring

- **Bootstrap:** the app calls `rustsuite_repeater::tool(&ctx)` and then, as for every tool (rustsuite-ui tool.rs):
  1. `ctx.register_tool(t.module())`;
  2. `t.module().init(&ctx)`, which installs the "repeater" sink;
  3. `t.tabs(window, cx)`, then `t.menus()`.

  crates/rustsuite already depends on the crate. Its main.rs does not call `tool()` yet.
- **Send to Repeater:** senders (the editors' "Send to Repeater", the Ctrl+R hotkey) call `ctx.send_to("repeater", svc, req, None, caption)`. The tab opens in front even if the page is not up yet: it is in the model, and the page shows it when made.
- **Settings:** the Settings window must list category "Repeater" under Tools. It is registered in `tabs()`, so `tabs` must run first.
- **Project files:** `save_state`/`restore_state` go through `ToolModule` as for every tool (Java ProjectFile). `restore_state` may come before or after `tabs()`.

## Deviations from the Java

- **Threads:**
  - A send's outcome goes into the model on the worker's thread, under the core's lock, and is logged once the lock is let go. Java posted it to the EDT with `invokeLater`. The page is then told to redraw.
  - The sink adds the tab on the sender's thread, not with `invokeLater`. The page brings it to the front when it runs the posted job.
- **Request edits:** an edit reaches the model through the editor's change listener. Edits in the hex view do not fire that listener, so the page pulls every editor's bytes into the model before a send, duplicate, close or "send all". Java read `reqEditor.bytes()` at those points. A hex-only edit reaches the saved state only at the next of those actions.
- **"Send all tabs in parallel":** every tab with a target is sent at once. Then each tab without one gets "Configure target details" in turn, and sends once OK has given it a host. Java's loop blocked on each modal dialog; GPUI dialogs do not block.
- **Dialogs:** the rename prompt, target dialog and custom timeout prompt act on the tab by its id, not its index. A tab closed while its dialog is open is left alone.
- **Tab settings popup (the gear):**
  - The head ("Repeater settings for this tab", then "Restore global defaults") is a gpui-component element row. It starts after the menu's 12px tick column, about 16px further right than Java's 10px.
  - The popup's width is computed from the two texts' widths plus the row chrome (`MENU_ROW_CHROME`), because an element row does not size the menu. Java packed its BorderLayout row.
- **Menu rows:** Java's `JRadioButtonMenuItem` rows (follow redirections, streaming timeout, HTTP version, the chip's menu) are checked rows with a tick, not a radio dot. gpui-component has no radio menu row.
- **Selection after close:** a close follows `JTabbedPane.removeTabAt`. The index stays, less one for each tab closed before it, and landing on "+" opens a blank tab.
- **Tests:** small `div().id(..).test_support()` wrappers sit round the bar's buttons, so tests can find them. Without the `test-support` feature they draw and do nothing.

## Open issues

- A user message asked "have you use ultra code?". It is ambiguous and was not acted on. No ultra code review was run on this scope.
- The app shell (crates/rustsuite main.rs, SuiteFrame) does not call `rustsuite_repeater::tool` yet. That is the shell's work.
- The Settings window used for the screenshots is a fixed 900x640. The fourth block ("Streaming responses") is below the fold there. It is covered by `the_settings_pane_shows_its_blocks_and_restores_them`.

## Tests

Headless GPUI tests in crates/tools/repeater/tests/repeater_test.rs, against a local `std::net::TcpListener` origin that answers "hello <path>":

- `send_to_a_local_origin_fills_the_response`:
  - Settings "Repeater" is registered.
  - The sink opens tab "2" in front.
  - Send gives "Done", "1/1", "N bytes | M millis" and the response in the right editor.
  - The send is logged once.
- `the_arrows_step_through_the_tab_history`:
  - Back and forward restore both editors. Forward at the end does nothing.
  - The step half opens no menu.
  - The back arrow's menu half lists "1. GET /first HTTP/1.1", and picking it steps back.
- `tabs_are_renamed_and_closed_as_the_strip_leaves_them`:
  - Rename through the prompt.
  - Close, with the selection as `removeTabAt` leaves it.
  - Close others; close on the last tab.
  - "Reopen closed tab" twice, with the numbering carrying on.
- `a_tab_with_no_target_asks_for_one_then_sends`: the blank tab shows "Target: Not specified". Send opens "Configure target details" on the request's Host header, and OK sends.
- `the_saved_tabs_come_back_in_another_repeater`: Java ProjectFileTest's "repeater tab state restored". The tabs are saved, then restored into a second Repeater, whose page shows them with the last in front.
- `the_settings_pane_shows_its_blocks_and_restores_them`:
  - Four project blocks with Java's titles, descriptions and labels.
  - The timeout field writes its setting.
  - Each block's restore puts back its keys and its controls.

Core test added in crates/rustsuite-core/tests/repeater_tool_test.rs: `an_unlogged_send_is_left_for_the_caller_to_log`.

Gates, run in main:
- `cargo build -p rustsuite-repeater --all-targets`.
- `cargo test -p rustsuite-repeater`: 6 passed.
- `cargo clippy -p rustsuite-repeater --all-targets -- -D warnings`: clean.
- `cargo test -p rustsuite-core --test repeater_tool_test`: 17 passed.
- `cargo clippy -p rustsuite-core --tests -- -D warnings`: clean.
- `cargo test -p rustsuite-ui`: all passed.
- `cargo clippy -p rustsuite-ui --all-targets -- -D warnings`: clean.

## Visual check

Compared with spec 3.1, 3.2 and 4.15:
- **Page:**
  - Light, dark, narrow (760x560) and 13px font.
  - The bar: Send (primary), gear in its grey square, Cancel, the two split arrows, "2/2"; then the bold target, pencil, hairline, "HTTP/1" chip and help.
  - Editors side by side; the status line with "Done" and the bytes/millis.
- **Tab states:**
  - The intro page.
  - A blank tab: Raw view, "Target: Not specified", no hairline or chip.
  - `back`: 1/2, with both editors restored.
  - `waiting`: Send disabled, Cancel enabled, "Waiting".
- **Dialogs:** "Configure target details" (note, Host:, Override SNI, Port:, Use HTTPS, OK/Cancel), the rename prompt, and the About dialog.
- **Menus:**
  - Gear popup: the head row with "Restore global defaults" at the right edge, then the override rows and submenus. It overflowed the menu at first; fixed with the computed min width.
  - Chip menu: HTTP/1 ticked, HTTP/2, HTTP/2 (no ALPN), auto.
  - Tab right-click menu: rows and enables as Java's. The tab is selected first.
  - History menu: did not open at first. The split button's menu trigger was laid out below the button; fixed in rustsuite-ui, see Shared changes. Now opens under the button's left edge, as Java's `show(button, 0, height)`.
- **Settings > Tools > Repeater:** light, dark and 13px. Connections, Message modification and Redirects (caption, four radios, two checks) each have their restore button; Streaming responses is below the fold.

What still differs is listed under the Deviations: the gear head's indent and the radio rows drawn as ticks.

## Shared changes

- **rustsuite-core** (src/repeater/repeater_tool.rs):
  - `SendOutcome::log` is pub.
  - `RepeaterTab::apply_outcome` applies a send's outcome; the caller then logs it.
  - New `RepeaterTool::handle_unlogged(event) -> Option<Box<SendOutcome>>`; the caller logs what it returns.
  - New `RepeaterTab::save_history(&[Snapshot], &Path)`; `save_entire_history` calls it. It saves a copied history off the UI thread.
  - Test `an_unlogged_send_is_left_for_the_caller_to_log`.
- **rustsuite-ui:**
  - message_editor/mod.rs: `MessageEditor::fill_menu(&Entity<Self>, PopupMenu, window, cx) -> PopupMenu`, Java `fillMenu`. It puts the editor's right-click menu into another menu.
  - ui.rs: `input_dialog_with(window, cx, title, prompt, initial, on_ok)`, Java `showInputDialog(parent, prompt, initial)`. The field opens on `initial` with all of it selected. `input_dialog` calls it with "".
  - split_button.rs: the menu trigger now covers the whole button in an absolute slot, and the step half stops its own presses. Before, the arrow's absolute trigger was laid out inside the dropdown's own container, below the button, so the menu never opened. The menu now hangs under the button's left edge, as Java's.
- **crates/tools/repeater/Cargo.toml:**
  - `serde_json = "1"`, for the saved state.
  - `[dev-dependencies] rustsuite-ui` with `features = ["test-support"]`.
