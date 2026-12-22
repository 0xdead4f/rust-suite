# Port notes: ui-intr-b

Java files: src/opensuite/intruder/IntruderTool.java (the tool, its `AttackTab`, the tab strip and
menus, `new IntruderTool()` → `tool(ctx)`), ResultsWindow.java (the detached results window),
AttackFilterDialog.java (the capture and view filters), AttackConfigDialog.java (the "ignore
errors?" prompt before an attack), IntruderSettingsPanel.java (Settings > Tools > Intruder). The
row a result makes, the sort order, the files written, the saved state and the checks before an
attack starts are `rustsuite_core::intruder::ResultsWindow` / `IntruderTool`, ported in the core
scope. Spec 14, 15 (15.4 layout), 17, 18, 19, 21, 22–25.

Builds on ui-intr-a (the attack-configuration views) and the core intruder scope. The results
window reuses `PositionsPanel`, `PayloadsPanel`, `OptionsPanel`, `TargetPanel` (ui-intr-a) and
`ResourcePoolPanel`, `MessagePair`, `MessageEditor`, `side_dock`, `tab_strip`, `settings_dialog`
(rustsuite-ui).

## API

### Crate `rustsuite-intruder` (`crates/tools/intruder`)

`pub fn tool(ctx: &Arc<SuiteContext>) -> Box<dyn ToolUi>` — Java `new IntruderTool()`, the
constructor the app's bootstrap calls. Builds `IntruderUi::new(Intruder::new(ctx))`.

Intruder (intruder_tool.rs), the core half (`ToolModule`, `Send + Sync`):
- `Intruder::new(ctx) -> Arc<Self>`.
- `ToolModule`: `name() == "intruder"`; `init` turns on custom payload lists and registers the
  "send to Intruder" sink; `save_state` / `restore_state` round-trip the open tabs: title, target,
  marked request, Host header tick and the attack configuration as JSON text
  (`IntruderTool::save_state` / `saved_tabs` / `saved_config`). Rows without a configuration, from
  older projects, still open; one from an untrusted project loses its payload file paths.

IntruderUi (intruder_tool.rs), the UI half (`ToolUi`):
- `IntruderUi::new(core)`.
- `tabs(window, cx)` builds the page; `menus()` is the Intruder menu.

IntruderView (intruder_tool.rs), the page entity:
- `start_attack(source: AttackSource, window, cx)`: materialises the attack (payload processing,
  grep, options, pool) and opens a results window with a running `AttackEngine`. HTTP/2 is probed
  off the UI thread when the target is secure and the settings prefer it.

AttackSource (intruder_tool.rs): the panes an attack starts from (target, positions, payloads,
options, pool). `config(cx) -> BTreeMap` and `apply_config(&map, window, cx)` save/restore a tab's
whole configuration (Copy/Save/Load attack config).

ResultsWindow (results_window.rs), the detached per-attack window:
- `ResultsWindow::new(suite, title, extra_names, extra_classes, saved, window, cx)`.
- `sink() -> Arc<dyn AttackWindow>`: the engine reports to it from its threads; a burst of results
  is taken in one go (Java `invokeLater`).
- Feed it: `set_total(total, cx)`, `add_results(Vec<Result>, cx)`, `finished(window, cx)`,
  `auto_paused(n, cx)`.
- Controls: `set_pause_control(f)`, `set_on_close(f)`, `set_save_to_project(bool)`.
- Give it the attack (for the Positions tab, the side dock and Attack > Repeat):
  `set_attack(attack_type, &svc, marked, update_host, config, again, window, cx)`.
- Filters: `set_filter(capture, AttackFilter, cx)`, `set_apply_capture(on, cx)`.
- Readers (used by the headless tests): `title()`,
  `column_titles(cx)`, `shown_rows(cx)`, `results(cx)`.
- Free fns: `results_window::open(suite, title, extra_names, extra_classes, saved, cx, init)
  -> Option<Entity<ResultsWindow>>` (a new OS window sized as Java sizes it), `open_saved(suite,
  window, cx)` (file chooser), `show_saved(suite, &Path, window, cx) -> Option<Entity<..>>`.

attack_filter_dialog.rs:
- `ask(capture, &AttackFilter, window, cx, then)`: the capture filter's dialog (four groups,
  "Save settings") or the view filter's (three groups, "Apply"). `then(chosen, window, cx)` runs
  with the filter chosen; Cancel/Escape run nothing. Enter is the default button.

attack_config_dialog.rs:
- `ignore(&errors, window, cx, then)`: the "some payload positions/target are not set — continue?"
  prompt. `then(ignored, window, cx)`.

intruder_settings_panel.rs:
- `settings_page(&Arc<Settings>, window, cx) -> SettingsPage`: Settings > Tools > Intruder (side
  panel layout, automatic payload placement, new-tab configuration, close-result-windows
  behaviour). Registered for the "Intruder" category by `Intruder::init`.

### Shared additions

- `rustsuite_ui::resource_pool_panel::ResourcePoolPanel`: added `capture(cx) -> BTreeMap<String,
  String>` and `apply(&map, window, cx)` (Java `FormState.capture` / `apply`) so an attack tab's
  pool choice is part of its saved configuration. The chosen existing pool is not kept, as Java's
  `FormState` did not keep it.
- `rustsuite_core::intruder`: new modules `results_window` and `intruder_tool`, glob re-exported
  from `mod.rs` (the row/sort/CSV/saved-file/state rules — ported in the core scope).

## Wiring

- The app's bootstrap registers the tool with `rustsuite_intruder::tool(ctx)` and puts it in its
  `Vec<Box<dyn ToolUi>>`; the shell then calls `module().init(ctx)`, `tabs()` and `menus()`. The
  `rustsuite` app crate already declares `rustsuite-intruder` as a dependency (currently unused —
  no tool is assembled into a shell yet, the same state as every other tool).
- "Send to Intruder" from anywhere routes through the sink `Intruder::init` registers under
  `"intruder"`; posting a request opens (or reuses) a tab.
- Starting an attack opens a results window through `results_window::open` with a running
  `AttackEngine` whose reports arrive on `ResultsWindow::sink`. Nothing else need wire the window.

## Deviations

- The side dock's left/collapsed state (`SIDE_POSITION` / `SIDE_MODE`) is read from settings each
  render rather than captured in the `AttackTab` at construction as Java does. It is behaviourally
  identical: `side_dock` keeps its state keyed by tab id and applies `left`/`collapsed` only on the
  first render, which coincides with the tab's creation (a new tab is selected at once), so a later
  settings change never flips an existing tab — exactly Java's "fixed at construction".
- `too_many_arguments` is allowed with a comment on `ResultsWindow::set_attack`,
  `IntruderView::launch_attack` and `Result::*` (1:1 with the Java signatures).

## Tests

Headless UI tests (`crates/tools/intruder/tests/results_window_test.rs`, no Java equivalent — Java
tested through the live window):
- `seeded_results_fill_the_table_with_javas_columns` — a seeded attack fills the table; the shown
  columns are Java's defaults (Time of day, Response completed and Cookies hidden) and the rows are
  newest-first.
- `the_view_filter_hides_rows` — the view filter dialog with "4xx" unticked hides the 404 row and
  keeps the 200 row, without discarding either (the model still holds both).
- `saving_and_reopening_an_attack` — an attack written with `AttackFile::write` reopens through
  `results_window::show_saved` with its rows, its response-matching column and the title taken from
  the file.

Unit test (`intruder_tool.rs`): `the_selection_lands_as_jtabbedpane_leaves_it` covers `tab_landing`
— where the selection lands after tabs are closed, including the "+"-tab case that opens a new tab.

The core rules keep their tests: `rustsuite-core` `tests/intruder_results_window_test.rs` (7) and
`rustsuite-ui` `tests/resource_pool_state_test.rs` (1, the capture/apply round-trip). All green in
the main repo (`cargo test -p rustsuite-intruder`, `-p rustsuite-core --test
intruder_results_window_test`, `-p rustsuite-ui`); clippy clean with `-D warnings` on all targets.

## Visual check

Captured and compared against spec 15.4 / 17 / 18 / 21:
- Results window (light and dark): menu bar (Attack, Save), header (back, title, Attack/Save
  dropdowns, help), the "Results" tab, the capture- and view-filter bars with the "Apply capture
  filter" switch and the columns kebab, the table with Java's sentence-cased headers (Request …
  Comment plus the "Reflected" grep column), newest-first order, the Error and Timeout ticks
  (request 12 refused → Error ✓, request 8 → Timeout ✓), the request/response viewers below the
  22.55/77.45 vertical split (blank until a row is picked, as Java), and the "Finished" status with
  a full progress bar.
- View filter dialog: three groups (search term, status code, annotation), help at the left, Show
  all / Hide all / Revert changes / Cancel / Apply.
- Capture filter dialog: four groups (adds "response type", Discard items without responses), help
  at the right, "Save settings".
- With an attack: the Positions tab appears and the side dock (Payloads, Resource pool, Settings,
  gear) stands at the right, collapsed, as the results window opens it.
- Settings > Tools > Intruder: the four blocks (side panel layout, automatic payload placement,
  new-tab configuration, close-result-windows behaviour), each a User setting.

Nothing diverged from the spec in these captures.

## Open issues

- `IntruderView::close_tabs` is exercised only by the `tab_landing` unit test, not end-to-end: the
  intruder page (unlike the Repeater port's public `tab_action`) exposes no public tab-mutation
  seam, and the `tab_strip` close control is not marked for test lookup, so a UI-driven close test
  would need either a public method or a `test_support` marker. The landing arithmetic is identical
  to the Repeater port's `close`, which `repeater_test` covers end-to-end.
