# UI port: the Proxy tool (scope proxy-a)

Crate `rustsuite-proxy` (`crates/tools/proxy`). This scope is the Proxy tool itself:
- its tabs, with the "Proxy settings" launcher;
- Intercept, HTTP history and WebSockets history;
- the Settings panes "Proxy" and "Browser" (the panels are proxy-b's);
- the out-of-scope logging question.

The core half is `rustsuite_core::proxy::ProxyTool` (see `proxy-server.md`). It makes and starts the server at `init`, and holds the history filter and the logging flag.

## Java ported

| Java | Rust |
|---|---|
| `ProxyTool.tabs()`, `askOutOfScope()`, the failure tab and pane | `proxy_tool::{ProxyUi, TABS, tabs, failed, ask_out_of_scope, out_of_scope_dialog}` |
| `ProxyTool.InterceptPanel` | `intercept_panel::InterceptPanel` |
| `ProxyTool.NoListenersBanner` | `InterceptPanel`'s band (`no_listeners_banner`, `enable`) |
| `ProxyTool.HistoryPanel` | `history_panel::HistoryPanel` |
| `opensuite.websocket.WebSocketsPanel` (and its `HistoryModel`) | `web_sockets_panel::{WebSocketsPanel, FrameRows, Interceptor}` |
| `ProxyTool.menus()` (`null`) | `ToolUi::menus` left at its default: no menus |

## API

- `rustsuite_proxy::tool(ctx: &Arc<SuiteContext>) -> Box<dyn ToolUi>`: the tool, for the app's bootstrap (GUIDE §21).
- `proxy_tool`:
  - `ProxyUi::new(ctx)` and `core() -> &Arc<ProxyTool>`.
    - `ToolUi::tabs` uses the server `init` made, or makes one now (`ProxyTool::retry_server`).
    - When neither works, it shows the failure tab.
  - `tabs(ctx, tool, server, window, cx) -> Vec<Tab>` makes these tabs, in the order of `TABS`: Intercept, HTTP history, WebSockets history, Match and replace, and the "Proxy settings" launcher (Settings at "Proxy"). It also:
    - calls `bind_options()`;
    - installs the out-of-scope prompt;
    - registers Settings > "Proxy" (`options_panel`) and "Browser" (`browser_settings_panel`).
  - `failed(why, cx) -> Vec<Tab>` makes one tab, "proxy", with the note. Settings > Proxy shows the same note.
  - `ask_out_of_scope(tool, window, cx)` asks the question only when `should_ask_out_of_scope()` still holds.
  - `out_of_scope_dialog(window, cx, on_answer(stop, always, window, cx))`: closing the dialog answers nothing.
- `intercept_panel`:
  - `InterceptPanel::new(ctx, server, window, cx)`.
  - `editor()`, `current()`, `is_on()`.
  - `toggle(cx)`, `resolve(InterceptAction, cx)`.
  - Consts: `HELP_TEXT`, `NO_LISTENERS`, `OPEN_BROWSER_TIP`, `IDLE_ON_TEXT`, `IDLE_OFF_TEXT`.
- `history_panel`:
  - `HistoryPanel::new(ctx, tool, server, window, cx)`.
  - `model()`, `pair()`, `button_text()`.
  - `apply_filter(cx)`, `set_filter_on(on, cx)`, `open_filter(window, cx)`.
  - Consts: `HELP_TEXT`, `SHOWING_ALL`.
- `web_sockets_panel`:
  - `WebSocketsPanel::new(ctx, window, cx)`.
  - `interceptor()`, `table()`, `viewer()`, `edit_area()`, `send_field()`, `connections()`, `is_empty()`.
  - `clear(window, cx)`, `replay(cx)`, `set_tab(0|1, cx)`, `set_intercepting(on, cx)`, `resolve_forward(cx)`, `resolve(WsDecision)`.
  - Consts: `COLUMNS`, `NOTE`, `EMPTY_TITLE`, `EMPTY_TEXT`, `NO_FRAME_HELD`.

## Wiring

1. `rustsuite_ui::init(cx)` must have run: the views post through `bridge`.
2. At start, the app does the following:
   - `let ui = rustsuite_proxy::tool(&ctx);`
   - `ctx.register_tool(ui.module());`
   - `ui.module().init(&ctx);`

   `init` makes the server (the CA lives under `~/.rustsuite/ca`), starts every listener and publishes the port, the CA SPKI and the browser. `ToolModule::shutdown` stops them.
3. Give `ui` to the shell, which calls `tabs(window, cx)` once.
   - Draw each inner tab with `settings_dialog::strip_tab`.
   - Choose tabs with `settings_dialog::launch`, so "Proxy settings" opens Settings instead of showing a page.
4. `tabs` installs, with nothing more for the app to do:
   - the intercept queue's presenter;
   - the server's observer (the HTTP history);
   - `set_filter_restored`;
   - the out-of-scope prompt;
   - the process-wide `WebSocketConnection` interceptor and live listener;
   - the two Settings panes.
5. Some of this only works once the shell is in place:
   - "Proxy settings", the band's Enable fallback and More > Proxy settings need an installed `SettingsWindow`. Without one, `settings_dialog::open` does nothing.
   - The out-of-scope question needs `shell::with_main_window`, that is, an installed shell with a main window.
   - The WebSockets empty card's "Open browser" calls `shell::launch_browser`. The shell implements it with `browser_setup::launch_browser` (proxy-shared wiring 2).
6. `browser_setup::install(move || <server>, cx)` is the app's job, as `ui-proxy-shared.md` (Wiring 1) says. An app that needs the server builds the tool itself instead of calling `tool(&ctx)`:
   - `let proxy = rustsuite_proxy::proxy_tool::ProxyUi::new(&ctx);`
   - `let core = proxy.core().clone();`
   - `rustsuite_proxy::browser_setup::install(move || core.server(), cx);`
   - then `Box::new(proxy) as Box<dyn ToolUi>`.

## Deviations from Java (and why)

- **The band's Enable starts the listeners on a background thread** (`settings_parts::off_thread`).
  - Java bound the sockets on the EDT. The UI thread must never block here.
  - The listener list is written back as each one starts. Settings opens at "Tools > Proxy" afterwards if none is running, as in Java.
- **The Settings panes are built afresh for each Settings window.** Java registered one `OptionsPanel` instance. A GPUI view belongs to one window, so it cannot be reused. `bind_options()` does what building Java's page did.
- **`ProxyTool::set_intercepting` takes the server**, as an associated fn: `ProxyTool::set_intercepting(&server, on)`. Java's `InterceptPanel` holds the server, not the tool. The behaviour is the same.
- **The Intercept tab sets no observer.** Java's `InterceptPanel` installed a no-op `ProxyServer.Observer`, which `HistoryPanel`, built right after it, replaced. Rust installs only the history's observer, so the end state is the same.
- **At narrow widths the status label ("Request to ...") is clipped** where the left group runs out of room. Swing's `BorderLayout` would overlap the left and right groups instead.
- **The launcher tab has no accessible description.** Java set it to "Proxy settings. Listeners, interception, ...". `rustsuite_ui::settings_dialog::launcher` takes no note, and the description is never visible.
- **The help and question dialogs are in-window overlays** (`ui::message_dialog`, `OptionDialog`), not separate windows. This is GUIDE §20, the same as every port.
- **WebSockets "Send frame" picks the connection by its label** ("#id host"). Ids are unique, so this matches Java's object identity.
- Kept on purpose (Java quirks, see `proxy-server.md`):
  - every Forward is an edit (9);
  - "Drop all" drops only the message shown (10);
  - "Forward all" leaves the message on screen (11);
  - the Action button is never shown (13);
  - a URL search puts the filter back in force while "Filter on" shows off (15);
  - after a frame `clearHeld` writes a lowercase "no frame held".
- The StartOn race is also as Java: with interception "always", a message presented before the toggle's own idle job is cleared. The server only holds once intercepting, so this does not happen with real traffic.

## Shared changes

- `crates/rustsuite-core/src/proxy/proxy_tool.rs`:
  - `set_intercepting(&self, on)` became `set_intercepting(server: &ProxyServer, on)`. It had no callers outside its own test.
  - The test `each_option_drives_its_switch_and_the_answers_reach_the_settings` was updated and passes.
- `crates/tools/proxy/src/lib.rs`: adds `history_panel`, `intercept_panel`, `proxy_tool`, `web_sockets_panel` and `pub fn tool(ctx)`.
- `crates/tools/proxy/src/listeners_panel.rs` (proxy-b's): `write_back` became `pub(crate)`, so Enable writes back the running flag.
- Docs: `proxy-server.md` gives the new `set_intercepting` signature.

## Tests (`crates/tools/proxy/tests`, headless)

All of them start their own server through `tests/common::suite()`. They never call `ProxyTool::ca_dir()` or `init`, and every listener uses a free port.

- `intercept_panel_test::messages_are_held_shown_and_released`:
  - the band and Enable;
  - the toggle drives the server and `INTERCEPT_LAST`;
  - a held request shows "Request to http://example.com";
  - Forward carries the editor's bytes; Drop;
  - Forward all and Drop all (quirks 10 and 11);
  - the More menu ends with "Proxy settings";
  - switching off releases what is held;
  - help;
  - `INTERCEPT_STARTUP=always` starts with interception on.
- `history_panel_test::the_history_is_filtered_searched_and_followed`:
  - the starting filter's words;
  - a restored store goes through the filter;
  - the URL search;
  - Filter on/off and quirk 15;
  - a row click shows its request;
  - help;
  - a restored filter;
  - a live exchange through a listener to a local origin.
- `web_sockets_panel_test::frames_are_listed_held_sent_and_cleared`:
  - the empty card;
  - rows newest first, the viewer, the # sort, and the selection kept;
  - the "no live connection selected" alert;
  - the Intercept tab: held, edited and forwarded, dropped, a binary frame as hex, and the box cleared;
  - Send frame into a live connection, with the "(edited)" row;
  - Clear.
- `proxy_tool_test`:
  - `the_tabs_come_in_order_with_the_settings_panes`;
  - `a_proxy_that_could_not_start_says_why`;
  - `the_out_of_scope_question_is_answered` (Yes, tick + No, Escape, no server);
  - `the_tool_is_the_proxy`.
- Java has no tests for these classes. `ProxyOptionsTest` (intercept at startup) is ported in core.

## Visual check

- Captured in light, dark and narrow (760x560):
  - Intercept off, Intercept on;
  - a held request with the band, and the held request narrow;
  - HTTP history;
  - WebSockets history (full, empty, Intercept, narrow);
  - the out-of-scope question;
  - Settings > Proxy.
- Compared with spec 3.1, 3.2, 3.3, 3.7 and 3.9: toolbar sizes and gaps, labels, tooltips, idle cards, the band, the filter bar, the WebSockets bars, the note, the dialog text and button order. All match.
- Fixed during the check:
  - The WebSockets columns now fill their box as a JTable does (`flat_table::fit_widths`). Before, "server->client" was cut.
- Still differs:
  - The narrow toolbar clips the status label (see Deviations).
  - The question's default button (Yes) is not drawn differently from No. This comes from `OptionDialog` in rustsuite-ui.

## Open issues

- rustsuite-ui: `settings_dialog::launcher` has no accessible note, and `OptionDialog`'s default button looks like the others.
- `WebSocketConnection` has no way to remove a live listener. A WebSockets view that is closed keeps a dead poster, which does no harm. If the tab ever comes and goes, add `remove_live_listener` (marked `ponytail:` in `web_sockets_panel.rs`).
- `FrameRows` sorts every row again for each batch (`ponytail:`). If histories grow to tens of thousands of frames, insert rows by position instead.
- No ultra (multi-agent cloud) code review was run on this scope. It was checked with build, tests (also under `test.sh`'s environment), clippy `-D warnings` and screenshots.
