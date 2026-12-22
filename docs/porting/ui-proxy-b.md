# UI port: proxy settings panels and dialogs (scope proxy-b)

Crate `rustsuite-proxy` (`crates/tools/proxy`). This scope covers the proxy's settings pages, panels
and dialogs. The tool itself (tabs, intercept, history) belongs to the ProxyTool agent.

## Java ported

| Java | Rust |
|---|---|
| `ProxyTool.OptionsPanel` (Settings > Proxy) | `options_panel::options_panel` |
| `ListenersPanel` | `listeners_panel::ListenersPanel` |
| `ListenerDialog` | `listener_dialog::{show, show_tab}` |
| `CertificateActions` (the dialogs; logic is `rustsuite_core::proxy::CertificateActions`) | `certificate_actions::{import_export, regenerate}` |
| `InterceptRulesPanel` | `intercept_rules_panel::InterceptRulesPanel` |
| `InterceptRuleDialog` | `intercept_rule_dialog::show` |
| `TlsPassThroughPanel` | `tls_pass_through_panel::TlsPassThroughPanel` |
| `MatchReplacePanel` (the tab, and `block(server, ws)`) | `match_replace_panel::{MatchReplacePanel, MatchReplaceRules, block}` |
| `UpstreamProxyPanel` | `upstream_proxy_panel::UpstreamProxyPanel` |
| `BrowserSettingsPanel` | `browser_settings_panel::browser_settings_panel` |

The crate-private parts shared by the panels are in `settings_parts`:

- the table (`Rows`), which reads its rows live from core;
- the one listeners-changed hook per server;
- `watch`, a settings listener dropped together with its view;
- `off_thread`, which runs core work in the background and returns to the UI thread.

## API

- `options_panel(ctx: &Arc<SuiteContext>, server: &Arc<ProxyServer>, window, cx: &mut App) -> Entity<SettingsPage>`.
  - It builds the whole Settings > Proxy page: 11 blocks, in Java's order, with Java's kinds and restorers.
  - Its minimum width is 969, as in Java.
  - It only stores switches under `proxy.opt.*` (`ProxyTool::OPTIONS`) and `http.unpackGzip`, plus the two radio keys `ProjectOptions::OUT_OF_SCOPE_CHOICE` and `ProxyTool::INTERCEPT_STARTUP`.
- `browser_settings_panel(ctx, cx: &mut App) -> Entity<OptionsPage>`: Settings > Browser.
- `MatchReplacePanel::new(server, window, cx)`: the "Match and replace" tab view, used as `cx.new(|cx| MatchReplacePanel::new(&server, window, cx))`.
- `match_replace_panel::block(server, ws, window, cx) -> Entity<MatchReplaceRules>`: one rules block (HTTP, or WebSocket when `ws`). `MatchReplaceRules` has `add`, `edit`, `remove` and `restore_defaults`.
- `UpstreamProxyPanel::new(ctx, window, cx)`: the upstream proxy rules, for Settings > Network > Connections. It has `add`, `edit` and `remove`.
- `ListenersPanel::new(ctx, server, window, cx)`, with `add_listener`, `edit_selected` and `remove_selected`.
- `InterceptRulesPanel::new(server, response, on: BoundCheck, window, cx)`, with `add`, `edit` and `remove`.
- `TlsPassThroughPanel::new(ctx, window, cx)`, with `add`, `edit`, `remove` and `paste`.
- Dialogs. Each takes a completion callback; `done` runs deferred, after the dialog has closed.
  - `listener_dialog::show(existing, title, window, cx, done)`, and `show_tab(.., tab, ..)` to open it at a given tab.
  - `intercept_rule_dialog::show(existing, response, first, window, cx, done)`.
  - `certificate_actions::import_export(ctx, server, window, cx)` and `regenerate(ctx, server, window, cx)`.

## Wiring

### ProxyTool agent (`ToolUi::tabs` of the proxy tool)

1. Call `ProxyTool::bind_options()` once the server exists. In Java, building the options page did this; here the page only stores settings.
2. Register Settings > Proxy:
   `settings_dialog::register("Proxy", move |window, cx| options_panel(&ctx, &server, window, cx).into(), cx)`.
3. Register Settings > Browser:
   `settings_dialog::register("Browser", move |_, cx| browser_settings_panel(&ctx, cx).into(), cx)`.
4. Add the tab `Tab::new("Match and replace", cx.new(|cx| MatchReplacePanel::new(&server, window, cx)))`.
5. When the server cannot be made, Java shows the note: "The proxy could not start: {msg}. Resolve the problem and restart RustSuite."

### Settings agent (Network > Connections)

Put `Part::element(cx.new(|cx| UpstreamProxyPanel::new(&ctx, window, cx)))` in the "Upstream proxy servers" block, of `Kind::Both`, with Java's description.

### Other requirements

- Nothing else needs installing.
- The panels run under the suite's own UI layer; `rustsuite_ui::init` must have run.

## Deviations from Java (and why)

- **Listener start/stop.** Starting and stopping a listener (from the Running box, Add, Edit and Remove) runs on a background thread, and the outcome comes back on the UI thread. Java bound and closed sockets on the EDT, but the UI thread here must never block. The "Failed to start proxy service ..." message is unchanged.
- **CertificateActions.** Export, import and regeneration run off the UI thread. Java's modal loop of pages becomes pages that open each other from their answers:
  - "Back", or closing a later page, shows the first page again with the choice kept;
  - a warning leads back to the page that raised it, with its fields kept.
- **Tables read live from core.** They are not model snapshots: the rules, listeners and upstream rules are read on each render. Changes from elsewhere therefore show at the next redraw.
  - The TLS table keeps Java's model: it reloads only when its settings key changes, and the reload drops the selection.
  - The upstream table clones the rule list on each read (marked with a `ponytail:` note).
- **Listeners-changed hook.** Core keeps every `onListenersChanged` hook for good, and a page is rebuilt for each Settings window. So each server gets one hook that fans out to the views still alive. The list is thread-local to the UI thread.
- **Master note.** "Master interception is turned off" refreshes when the panel is made and when the listeners change, as in Java. It does not refresh when interception is toggled.
- **TLS prompt.** It is a dialog with the prompt above one field, as `JOptionPane.showInputDialog` was. On OK, an edit writes into the entries as they are at that moment, so an entry auto-added while the dialog was open is kept.
- **Dialog widths.** They are computed from the widest label plus the field columns, where Java packed the dialog. The listener dialog keeps Java's 700x430 tabs.
- **Check-row heights.** The match/replace scope switch is 21px high and the TLS auto-add switch 20px, as the reference lays them out.
- **Empty tables.** They show their bare viewport, as a JTable does, not gpui-component's empty-state icon.
- **No keyboard row navigation.** The tables have no arrow-key selection; mouse selection, Shift/Cmd-click (TLS table) and double-click to edit match Java.
- **Local addresses.** `LocalAddresses::all()` is read on the UI thread when the listener dialog opens, as Java did; it is a quick interface listing.

## Shared changes

- `crates/rustsuite-ui/src/ui.rs` (`OptionDialog::show`): the dialog title is drawn through `ui::text`, so headless tests can read it. It looks the same.
- `crates/rustsuite-ui/src/theme/flat_table.rs` (`th`): a column title is drawn through `ui::text`, for the same reason. It looks the same.
- `crates/tools/proxy/Cargo.toml`: added the `[dev-dependencies]` entry `rustsuite-ui` with `test-support`.
- `crates/tools/proxy/src/lib.rs`: added the module lines.

## Tests (`crates/tools/proxy/tests`, headless)

- **`match_replace_panel_test`**:
  - the tab opens with the shipped rules, and the first row sits under the header;
  - HTTP rules are added through the dialog, edited by double-click, ticked in place, moved Up/Down, removed, and restored to defaults;
  - a WebSocket rule with a blank match is dropped, the default direction is used, the scope switch sets the server option, and restore clears the rules.
- **`listeners_panel_test`**:
  - the shipped listener 127.0.0.1:8080 is shown, Running, Per-host, Default;
  - add on a free port starts the listener;
  - the Running box stops and restarts it;
  - a duplicate port is refused, and so is a port that is not a number;
  - edit covers redirect, invisible and custom protocols, and the listener restarts;
  - remove works.
- **`intercept_rules_panel_test`**:
  - both chains open as shipped, with no operator on the first row;
  - the master note goes once interception is on and the listeners change;
  - the first rule is stored with "or" and a trimmed condition;
  - choosing "protocol" resets the relationships and greys and empties the condition;
  - the operator choice is stored;
  - edit keeps the enabled flag;
  - the tick, Up/Down (bounded) and Remove (needs a selection) work.
- **`tls_pass_through_panel_test`**:
  - add reduces a URL to host:port;
  - edit offers the selected entry;
  - Edit with nothing selected adds, and a blank answer is ignored;
  - paste adds one entry per line, case-insensitive duplicates skipped;
  - Shift-click selects several entries and Remove removes them;
  - external changes show;
  - the auto-add switch is stored and follows its setting.
- **`upstream_proxy_panel_test`**:
  - add, edit (a bad port keeps the old one; a user name makes the rule Basic), "*" for a blank pattern, the Enabled tick, Up/Down and Remove all work;
  - every change is saved, checked by reloading the settings.
- **`options_panel_test`**:
  - block titles and kinds;
  - every `ProxyTool::OPTIONS` switch shows its Java default, and a click stores the other value;
  - the highlight switch stays greyed until "Unhide" is on;
  - `http.unpackGzip`;
  - both radio groups and `restore_all`;
  - the out-of-scope switch is the inverse of `LOG_OUT_OF_SCOPE` and follows it.
- **`browser_settings_panel_test`**: relax is on by default, and clicks store false then true.
- **`certificate_actions_test`**:
  - first page texts;
  - Next with no choice shows the page again;
  - the keystore password is required, and its warning leads back to the page; Back keeps the choice;
  - both files are required to import;
  - a keystore import needs a file, then a password;
  - Cancel ends the flow;
  - regenerate asks first, and on OK removes the store.

ProxyOptionsTest and ProxyDefaultsTest are ported in core.

## Visual check

Screenshots were taken of:

- Settings > Proxy, Browser and Connections;
- every dialog;
- light, dark, and narrow (760x560).

- Compared with spec 3.6, 3.8, 3.10, 3.11 and 3.13 and sections 2.23 to 2.34: titles, texts, button columns, table columns and widths, the master note, check indents and enable rules all match.
- Fixed during the check:
  - the empty-table icon.
- Still differs:
  - Filler stripes under the last row appear only after the first redraw. This is the shared table's behaviour.

## Open issues

None in this scope. For the ProxyTool and Settings agents, see Wiring above.
