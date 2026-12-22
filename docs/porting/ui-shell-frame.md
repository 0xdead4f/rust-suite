# Port notes: ui-shell-frame

Java files: `src/opensuite/ui/SuiteFrame.java` (the main window), `TitleBar.java`,
`CommandPalette.java`, the dispatcher half of `Hotkeys.java`
(`Hotkeys.install`), the window half of `HelpActions.java`, and what `Main`
does to show the main window (sizing, the macOS `Desktop` handlers). Spec: ui-shell.md 1.3, 1.4, 2.4, 2.5, 2.10, 2.27, 2.28, 2.33 and
3.1 to 3.8. The rules (hotkey store and `perform`, the help texts and checks, window size, restart
arguments) were already in `rustsuite_core` (`ui::Hotkeys`, `ui::HelpActions`,
`ui::SystemFacts`, `ui::Main`, `ui::Restart`, `ui::UiScale`).

Rust: `crates/rustsuite/src/frame/` (module `rustsuite::frame`), tests `crates/rustsuite/tests/frame_test.rs` and
`tabbed_pane_listener_test.rs`.

Reused, not rewritten: the side dock, the empty states and the tool intros are rustsuite-ui's
(`side_dock`, `empty_state`, `tool_intro`) and show inside the tools' own pages; the inner tab
rows are rustsuite-ui's `FlatTabs` with `settings_dialog::strip_tab` (settings launchers);
`ui/Coalescer` is `rustsuite_ui::bridge::Coalescer` (not ported again); the exit prompt, the
text-size restart question, the status sink and autosave are the project scope's
(`rustsuite::project`).

## API

- `frame::open(&ctx, tools, proxy_server, cx) -> Result<(AnyWindowHandle, Entity<SuiteFrame>)>`:
  what `new SuiteFrame(ctx, TITLE)`, the `register`s, `buildUi()`, the sizing and `setVisible`
  did. It:
  - sets the traffic and WebSocket caps and the connection timeouts and keeps them following
    their settings, and installs the platform-authentication prompter;
  - opens the window: `Main::window_size` of the primary work area (1280x860 at most, centred,
    maximised when it fills it), 640x400 at least, the suite icon, the title
    `"RustSuite <version> - <project>"`; merged title bar per `ui.mergeTitleBar` (default
    `!Os::MAC`): client decorations and the in-window `TitleBar`, otherwise the desktop's title
    bar over an in-window menu strip;
  - makes the frame the shell (`install_shell`), routes `project::set_status` to the status
    line, starts autosave, binds the keys (`hotkeys::bind_keys`, `command_palette::bind_keys`), installs
    the hotkey dispatcher and (macOS) the application menu, sends the close box, Cmd+Q and
    RustSuite > Exit to `project::confirm_exit`, keeps the title on the project file, and
    focuses the frame.
- `ProxyServerFn` (`Arc<dyn Fn() -> Option<Arc<ProxyServer>> + Send + Sync>`). Used by Open browser, the browser health check.
- `SuiteFrame` (the view):
  - `new(ctx, tools, proxy_server, window, cx)` (what `open` builds; tests build it directly);
  - reading: `context()`, `menus() -> Rc<Vec<TopMenu>>`, `main_window()`, `tab_titles()` (raw,
    with dots), `tool_titles(cx) -> Vec<(tool, inner titles)>`, `inner_tabs(i)`,
    `bottom_showing()`, `command_palette()`, `selected_tool()`;
  - `select_tool(name)`, `select_tab(tool, tab)`, `select_index(i)`, `go_to(i, inner)`;
  - `badge_tool(name)` (" •" unless shown);
  - `toggle_bottom(EVENT_LOG)`, `restore_default_layout()`,
    `relaunch_scaled(scale, window, cx)`, `open_palette(window, cx)`.
- `install_shell(&frame, window, cx)`: the frame as `rustsuite_ui::shell::Shell`:
  `selected_tool` (readable at any time from any thread through `shell::selected_tool`),
  `select_tool`, `select_tab`, `badge`, `launch_browser` (rustsuite-proxy's
  `browser_setup::launch_browser` with the `ProxyServerFn`), `main_window`.
- `InnerTabs`: a tool's several tabs (`titles`, `selected`, `select`, `select_title`).
- `suite_frame::{MERGE_TITLE_BAR, TITLE_ACTIONS, EVENT_LOG, title_actions,
  ask_login}`.
- `title_bar::{TitleBar, HEIGHT, title_x, resize_edges}` (3.2); `menus::{TopMenu, Entry, bar,
  fill, hotkey_items, MenuTitle, Run}` (3.3); `tool_row::{ToolRow, tab_width, first_visible,
  plain_title, capitalise, DOT, TAB_ROW_RESERVE}` (3.4); `status_bar::StatusBar` (3.5); `command_palette::{CommandPalette, Entry, Go, Closed,
  entries, filter, position, hotkey_for, bind_keys}` (3.8);
  `help::{show_proxy_help, show_diagnostics,
  show_browser_health, clean_from_computer}`; `hotkeys::{install, bind_keys, install_app_menu,
  editor_action, menu_key, FRAME_CONTEXT, CAPTURING}` and the actions `OpenCommandPalette`,
  `IncreaseTextSize`, `DecreaseTextSize`, `ResetTextSize`, `About`, `OpenSettings`, `Quit`.
- Element ids for tests: `suite-frame`, `("tools", i)` (tool tabs), `("tools", "back"|"on")`,
  `inner-tabs`, `("menu", i)` (menu captions), `title-browser`, `title-palette`, `title-search`,
  `title-settings`, `status-event-log`, `dock-head`,
  `dock-close`, `command-palette`, `palette-field`, `("palette-row", i)`, `platform-auth`.

## Wiring (what the app must do)

1. Before the window: `rustsuite_ui::init(cx)`, then `rustsuite::project::init(cx)`;
   `rustsuite::settings::install(&ctx, cx)` (the Settings window, settings scope);
   `rustsuite_proxy::browser_setup::install(server_fn, cx)` with the proxy tool's server.
2. The tools, in this order: target, proxy, intruder, repeater. Keep the proxy's core
   (`ProxyUi::core()`) and pass `Arc::new(move || core.server())`.
3. `let (window, frame) = rustsuite::frame::open(&ctx, tools, proxy_server, cx)?;` then
   `Main::after_frame(&ctx, &home)` (AutoBackup), then the project start (`startup::start_chosen` or
   `startup::open_project_from_arg`, project scope).
4. Do not call again what `open` does: it keeps the title naming the project (the frame holds
   the context's one project-file listener); do not call `project::set_status_sink`,
   `project::start_autosave` or `on_window_should_close`.
5. A control that records a key as a new binding should carry the key context
   `hotkeys::CAPTURING` ("HotkeyCapture") or stop the keys' propagation (the settings scope's
   `HotkeyCapture` stops them); keys pressed there are not carried out.

Threading: the diagnostics, the browser health check and the wipe run in
the background; the platform-authentication prompt waits on its network thread while the main
window asks; no lock is held while calling out.

## Shared changes

- `crates/rustsuite/src/lib.rs`: `pub mod frame;`.

## Deviations

- Menus on macOS: Java never sets `apple.laf.useScreenMenuBar`, so its unmerged menus sit in the
  window under the native title bar; the port does the same (not `cx.set_menus` as the spec's
  GPUI note says). The macOS application menu carries only About, Settings... and Quit (the
  `Desktop` handlers).
- `secondary-` keys: GPUI's `Keystroke::parse` rejects them, so the fixed keys are bound as
  `cmd-` on macOS and `ctrl-` elsewhere.
- The hotkey dispatcher observes a key after GPUI has dispatched it and acts only on keys
  nothing took; Swing's dispatcher saw them first. Menu items a tool builds itself
  (`Entry::Built`) are not searched by `Hotkeys::perform`. An action `perform` does not carry out
  goes to `SuiteFrame::hotkey`: the command palette, next and previous tab on the inner tab row,
  then each tool's `ToolUi::hotkey` (send in Repeater, its tabs and Intruder's, interception).
- Palette: anchored under the console button; when the strip has none, under the strip's end
  (Java: 100,100 on the screen). The hotkey hints come from the bindings (`Hotkeys::binding`),
  so the Intruder hint is right. The selection is ACCENT_LIGHT with TEXT and MUTED (Java painted
  the icon and secondary text white on it). Cmd+K while the palette is open does nothing.
- Platform authentication: the host is not sentence-cased (spec quirk fixed); asked on the UI
  thread itself the prompter answers none instead of blocking.
- Help > Clean RustSuite from computer deletes off the UI thread.
- `flashTool` is not ported (Java has no caller).
- The bottom dock's divider is gpui-component's resizable handle.

## Tests

- `frame_test.rs`: `tools_take_their_tabs_in_order`, `clicking_a_tab_selects_its_tool`,
  `menus_hold_their_items`, `counts_and_unread_dots`, `the_palette_filters_and_goes`,
  `hotkeys_follow_their_bindings`, `the_status_links_open_the_bottom_dock`, and the pure ones
  `titles_carry_counts_and_dots`, `the_title_is_centred_and_gives_way`,
  `the_row_scrolls_to_the_selected_tab`, `the_icon_strip_follows_its_setting`,
  `the_palette_lists_and_filters`, `editing_hotkeys_map_to_the_fields_actions`.
- `tabbed_pane_listener_test.rs` (2), Java `TabbedPaneListenerTest`:
  `replacing_the_theme_leaves_one_listener_per_tab` ("replacing the UI takes its listeners off
  the pane") and `retired_tabs_leave_nothing_to_fire_later` ("retiring the UI leaves nothing
  attached to fire later"), for the tool row and `FlatTabs`.

## Visual check

Measured at 11px: menu strip 22+1, tool row 32+1 on CONTENT with the BG-filled selected
tab and 3px accent bar, status bar 40 with its top hairline, the icon strip 11px from the
right, the palette 658 wide with its 640x400 list right-aligned 4px under the console button,
the dock 320 high with its GRID-lined header. Fixed on the way: palette rows now span the list,
the menu strip's caption line height (it was 4px too tall). Still differs: Swing's look of the
menu popups and scroll arrows is gpui-component's. The palette closes when the window stops
being active (Java: on focus loss), so a capture taken while another window is active shows it
closed.

## Open issues

- `crates/rustsuite/src/main.rs` is still a stub: the wiring above is not done yet.
- A selection made before a window resize lands does not re-reveal its tab (as Swing).
