# Port notes: ui-shell-settings

Java files: src/opensuite/ui/SettingsDialog.java (the Settings window) and the built-in pages of
src/opensuite/ui/settings/: InterfacePages.java, NetworkPages.java, ProjectPages.java,
ProjectExtras.java, SuitePages.java, ToolPages.java and HotkeysPage.java. The rules (the page
list and tree, the search and pill filters, where a legacy category lands, restore, save and load,
the hotkey store) were already in `rustsuite_core::ui` (`SettingsDialog`, `Hotkeys`,
`MessageEditorModel`, `Launch`, ...); the blocks, tables and bound controls are
rustsuite-ui's settings infrastructure (docs/porting/ui-settings-infra.md).

Rust: `crates/rustsuite/src/settings/` (module `rustsuite::settings`), tests
`crates/rustsuite/tests/settings_dialog_test.rs` and `hotkeys_page_test.rs`.

## API

- `settings::install(&ctx, cx)`: makes this the window `rustsuite_ui::settings_dialog` opens
  (`SettingsWindow`: `open`, `restore_defaults`, `load`, `save`). After it,
  `rustsuite_ui::settings_dialog::open(near, category, cx)` and the "User settings" and
  "Project settings" menus work from anywhere.
- `settings_dialog`:
  - `SettingsDialog::new(ctx, built, category, window, cx)`: the window's view. Methods `go(category)`
    (Java `openGoto`), `show(path)`, and for tests `built()`, `shown()`, `tree()`.
    Element ids: `settings-dialog`, `settings-search`, `("settings-pill", i)`,
    `settings-tree-scroll`.
  - `current(cx) -> Option<(AnyWindowHandle, Entity<SettingsDialog>)>`: the window open now.
  - `Built { path, view, page }` and `BuiltList` (Java `built`/`lastBuilt`), `build_page`,
    `build_every_page(ctx, window, cx) -> Vec<String>` (failures; Java `buildEveryPage`),
    `restore_defaults(&built, prefixes, window, cx)`, `save(ctx, kind, ..)`, `load(ctx, ..)`.
- Pages, each `fn(ctx, [existing,] window, cx) -> Entity<SettingsPage>`:
  `interface_pages::{side_panel, message_editor, display}`, `hotkeys_page::hotkeys`,
  `network_pages::{connections, dns, tls, http}`,
  `project_pages::{scope, resource_pools, backup, logging}` (with `project_extras`'s three
  blocks), `suite_pages::{temp_files, startup, shutdown}`,
  `tool_pages::browser`. Also `hotkeys_page::{store_hotkey, HotkeyCapture,
  HotkeysModel}`, `interface_pages::{CHARSETS, TitleActions}`,
  `network_pages::{HostList, TlsList}`, `project_pages::PoolsTable`.

## Wiring

1. Once, after `rustsuite_ui::init(cx)` and once the context exists:
   `rustsuite::settings::install(&ctx, cx)`. `crates/rustsuite/src/main.rs` does not do this yet.
2. Tools register their panes as before (`rustsuite_ui::settings_dialog::register(category, ..)`):
   "Proxy", "Intruder", "Repeater", and "Browser" (appended under Tools > Browser after this scope's three blocks). A
   category with nothing registered shows "No settings registered for X.".
3. Open it from a menu or a button with `rustsuite_ui::settings_dialog::open(Some(window), Some("Network > TLS"), cx)`
   (or a legacy category such as "Proxy", "General"). Opening is deferred to the
   end of the update; from an app's launch callback, open from `cx.spawn`.
4. Nothing else: Network > Connections embeds the proxy crate's `UpstreamProxyPanel` in
   "Upstream proxy servers" (as ui-proxy-b.md asks).

Threading: Clear all, a host list's Load, the client certificate
and CA reads, and save and load run in the background and come back on the UI thread. No lock is
held while calling out.

## Shared changes

- `crates/rustsuite/src/lib.rs`: `pub mod settings;`.
- `rustsuite-core`:
  - `core/network_config.rs`: `NetworkConfig::ca_certificate_name(file)` (the CA table's name
    for a PEM or DER file) and `certificate_details(base64)` (the Server certificate dialog's
    text), with `signature_algorithm` and `ip_text`. Test: `tests/settings_certificates_test.rs` (2).
  - `core/stored_scope.rs` and `core/suite_context.rs`: the drop and streaming scopes are
    `Arc<Scope>` and `drop_scope()`/`streaming_scope()` return `&Arc<Scope>`, so the page's
    ScopeEditor edits the scope the context uses. Test added to `tests/drop_out_of_scope_test.rs`.
    `API.md`'s StoredScope line says so.
- `rustsuite-ui/src/options_page.rs`: `OptionsPage::set_extra_top(section, px)` (Java's compound
  top padding on a block). Test: `tests/options_page_test.rs` (1).

## Deviations

- Only a `SettingsPage`'s blocks have the badges and section gears (Java added them to any nested
  OptionsPage).
- ProjectExtras' memory cap follows its setting through the frame's settings listener.
- A JSpinner is a field: invalid or out-of-range text keeps the old value, and there are no arrows.
- Work Java did on the event thread runs in the background (listed under Wiring).
- The scope listener holds the context weakly.
- JLists are drawn lists: `HostList`, several rows selectable; the italic placeholder is not
  drawn. The header lists have Paste and Load too, and refuse a name twice.
- The server certificate text is not selectable; alternative names of types 0, 3 and 5 are left
  out, and parse errors are the Rust parser's words.
- The character sets offered are the Java canonical names this build can decode.
- HTML labels are drawn as plain text.
- The hotkey capture is a focusable box; Tab, Enter and Escape go to the dialog. The hotkeys
  table's columns share the width in Java's proportions; the TLS custom boxes are `wide(width)`.
- Zebra striping is applied by showing the theme again (`theme::reload`); Java set
  `Table.alternateRowColor`.
- `.test_support()` is on the window, the hotkeys table and the hotkey capture, so tests find them.

Quirks kept, as the spec lists them: restore reaches only the pages built in this window; several
restores do not refresh their fields (Timeouts, Character sets, Temporary files, the font size);
TLS restore clears every `tls.*` key; Save writes the same snapshot for user and
project; Load does not refresh open pages.

## Tests

- `crates/rustsuite/tests/settings_dialog_test.rs` (7): every page builds, twice (Java
  SettingsPagesTest); every page opens from its row in Java's order, showing its breadcrumb and
  first block; the search and the pills
  filter the tree; Restore defaults restores the pages viewed; Escape closes; a category opens
  at its page and a second open raises the window.
- `crates/rustsuite/tests/hotkeys_page_test.rs` (6): OK stores one key for one action and the
  default as no setting; a double click asks and OK stores; a taken key is named and taken over;
  Clear and Reset to default; Enter edits the selected action; the search filters by name,
  category or hotkey, and restore brings back the defaults.
- `rustsuite-core`: `settings_certificates_test.rs` (2), one more in `drop_out_of_scope_test.rs`.
- `rustsuite-ui`: `options_page_test.rs` (1).

Tests use `Settings::in_memory()` and `SuiteContext::new()`, serialise on a lock (the in-memory
settings are process-wide) and remove the keys they set.

## Visual check

Every page was captured in light and compared with the spec's sizes (fields, tables, buttons,
indents and gaps measured on the 2x capture); Connections and Display also in dark, Connections
narrow (900 wide), the search "dns" and the restore box. Only the first frame draws on a locked
screen, so the lower blocks of long pages were checked by the headless tests, not by eye.

## Open issues

- `crates/rustsuite/src/main.rs` is still a stub; the app must call `settings::install`.
- Shared tables: a KeyedTable header clips "Enabled" at 46-48px without an ellipsis, DataTable
  cells clip without one, and an empty table shows an inbox icon.
- A page narrower than its tables clips them at the right; Java's `Ui.columnFitsFixedRows`
  scrolled sideways (rustsuite-ui's settings page).
