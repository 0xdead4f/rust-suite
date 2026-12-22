# UI port: the proxy's shared views (scope proxy-shared)

Crate `rustsuite-proxy` (`crates/tools/proxy`), plus the menu logic in `rustsuite-core`. This scope
covers the views that the Proxy tool and other tools share: the history table, its right-click
menu, the filter dialog, the browser setup windows, the "Open response in browser" hook and the
code-drawn icons. The tool itself (`pub fn tool`, the tabs and the history panel around the table)
belongs to the ProxyTool agent.

## Java ported

| Java | Rust |
|---|---|
| `HistoryModel` as a `JTable` (spec 2.11, 3.3 table part); `ProxyTool.HistoryPanel`'s table setup (`styleTable`, the moved columns, `exactWidths`, `NumberSorter`, # descending) | `history_model::{HistoryTable, HistoryRows, HistorySelected, VIEW_ORDER}` |
| `HistoryContextMenu` (2.25, 3.4, 4.8): the entries and the window-free actions | `rustsuite_core::proxy::HistoryContextMenu` (`history_context_menu.rs`) |
| `HistoryContextMenu`: install, the popup, the dialogs and windows | `history_context_menu::{HistoryContextMenu, HistoryTableRows}` |
| `FilterDialog` (2.26, 3.5) | `filter_dialog::{FilterDialog, FilterGroups}` |
| `BrowserSetup`'s windows (2.19, 3.12); `SuiteFrame.launchBrowser`; `EmbeddedBrowser.onStartFailure`; `MessageActions.proxyServer` | `browser_setup::{install, launch_browser, open, fetch_then, Download, NOT_RUNNING}` |
| `ProxyTool.switchIcon`, `globeIcon`, `trafficLights` (3.14) | `icons::{switch_icon, globe, traffic_lights}` |

`HistoryModel`'s rows and filtering and `BrowserSetup`'s finding, launching and fetching were
already in core. This scope added `HistoryModel::fire_data_changed` (Java `fireTableDataChanged`).

## API

### Core: `rustsuite_core::proxy` (`history_context_menu.rs`, glob re-exported)

- `HistoryContextMenu::entries(ctx, sel, with_model, with_remover) -> Vec<HistoryMenuEntry>`: the
  menu for the selected entries, in the reference order. An entry is `Heading(url)`,
  `Item(HistoryMenuItem{label, accel, action, swatch})`, `Submenu{label, entries}` or
  `Separator`. No entries give an empty list.
- `HistoryMenuAction`: what each item does. `SendPart` says which part a "Send to" sends.
  `HIGHLIGHTS` holds the ten Highlight rows (colour and name) and `Swatch` describes one.
- `HistoryContextMenu::accelerator(settings, label, default)`: the key an item shows. It is shown
  only where the action is bound, or where its default key is free.
- Actions that need no window:
  - `add_to_scope`, `remove_from_scope`, `send_to(tool, part)`, `highlight`, `add_to_site_map`;
  - `urls` (the copy formats), `curl`, `links`;
  - `item_bytes` and `save_item(path) -> Result<(), String>`.

### UI: crate `rustsuite-proxy`

- `history_model::HistoryTable`, a view.
  - `HistoryTable::new(ctx, model, window, cx)`: the HTTP history table. Columns in `VIEW_ORDER`
    at Java's exact widths, sorted on # descending (a header click reverses it), with the
    right-click menu installed.
  - `HistoryTable::plain(model, window, cx)`: the table of "Show new history window". Model
    order, 75px columns, no sorter, no menu.
  - `table()` (the `TableState`, for a layout menu) and `selected(cx)`.
  - It emits `HistorySelected(Option<Arc<LogEntry>>)` when the first selected row's entry
    changes (`RowSelection.watch`), with `None` when the selection is cleared.
  - Mouse: click, Cmd/Ctrl-click (toggle) and Shift-click (extend), as a JTable. Keys: Up and
    Down (Shift extends), Cmd/Ctrl+A selects every row.
- `history_context_menu::HistoryContextMenu`.
  - `new(ctx, model)` is for a table over a `HistoryModel`. It removes entries through the model
    and offers "Show new history window" and "Clear history".
  - `with_resolver(ctx)` is for any other table of entries (no Delete).
  - `install(element, &table_state, entry_at) -> impl IntoElement` wraps the element that holds
    the table. Call it in each render. The table's delegate implements `HistoryTableRows`
    (`selected_rows`, `select_row`). `entry_at(&delegate, view_row)` is Java's resolver.
  - A right click selects the row under the pointer, unless that row is already selected, then
    opens the menu. A key bound in Settings > Hotkeys runs the item of that name.
- `filter_dialog::FilterDialog::open(title, &filter, site_map, groups, on_apply, window, cx) ->
  Entity<FilterDialog>`.
  - `on_apply(HistoryFilter, FilterGroups, window, cx)` runs on Apply, and on Apply & close or
    Enter.
  - `edited(cx)` returns the filter as the controls stand.
  - `FilterGroups = Vec<(title, Vec<(label, ticked)>)>`.
- `browser_setup`:
  - `install(server_getter, cx)`, once at start (see Wiring).
  - `launch_browser(&ctx, Option<Arc<ProxyServer>>, window, cx)`: `SuiteFrame.launchBrowser`.
  - `open(&ctx, server, window, cx)`: `BrowserSetup.open`.
  - `fetch_then(ctx, title, question, then, window, cx)`: the download question, then the
    "Downloading browser" window.
  - `NOT_RUNNING`: the warning shown when there is no proxy.
- `icons::{switch_icon(on), globe(), traffic_lights()}`: `rustsuite_ui` `Glyph`s.

## Wiring

1. At application start, after `rustsuite_ui::init`, call
   `rustsuite_proxy::browser_setup::install(move || <the proxy tool's server>, cx)`.
   - It sets the `rustsuite_ui::message_editor::ResponseStager` global: "Open response in
     browser" stages through `ProxyServer::stage_show` and uses the running listener's port.
   - It also sets `EmbeddedBrowser::set_on_start_failure`: a browser that quits early shows a
     warning "Open browser".
2. `Shell::launch_browser` calls `browser_setup::launch_browser(&ctx, server, window, cx)`.
3. ProxyTool's history panel:
   - Create the table with `cx.new(|cx| HistoryTable::new(&ctx, &model, window, cx))`.
   - Subscribe to `HistorySelected` to fill the message pair.
   - The filter bar's button opens
     `FilterDialog::open("HTTP history filter", &filter, false, Vec::new(), on_apply, window, cx)`.
     `on_apply` stores the filter and calls the model's `set_filter`.
4. Other tables of entries (for example the site map) call
   `HistoryContextMenu::with_resolver(&ctx).install(div().id(..), &table_state, entry_at)`.
   Their delegate implements `HistoryTableRows`.
5. Icons: `rustsuite_proxy::icons::*`.

## Deviations from Java (and why)

- **Columns do not fit the viewport.** Java's fit-to-viewport resize is not emulated. The history
  table keeps its exact widths and scrolls sideways.
- **The filter dialog is an overlay in the main window**, not a separate window.
  - Its width is clamped to the window. In a narrow window the grid scrolls sideways.
  - The frame draws the title and a close cross.
  - The focus starts on the dialog, not on the first box.
  - Enter is handled by the view (`setDefaultButton`). Esc does nothing, as in Java's `JDialog`.
- **The filter is handed back.** Java edited the live filter `f` and then ran `onApply`. Here
  `on_apply` receives the edited filter and groups.
- **Site map with groups.** Java put both "Folders" and the first group in the same grid cell, so
  they overlapped. Here the site map shows only "Folders". No caller passes both.
- **No popup for no entries.** Java showed an empty popup.
- **Menu height.** The menu may be as tall as the window. gpui-component limits menus to half the
  window, and a `JPopupMenu` shows every item.
- **Clicked submenus.** A submenu opened by a click (rather than by hovering) gets its first row
  selected, which is gpui-component's behaviour.
- **Highlight rows.** The rows show their colour, and a hover tint stands in for Swing's armed
  item.
- **Accelerators** are shown the way the message editor shows them (Mac symbols on macOS).
- **"Request in browser".** `cx.open_url` cannot report a failure, so the clipboard message
  appears only when the URL cannot be parsed.
- **Off the UI thread.** Finding, launching and relaunching the browser and "Save item" run in
  the background.
- **Download window.** It draws its own determinate bar. The indeterminate bar is gpui-component's
  `Progress`.
- **Model listener.** The table's listener stays on the model after the table is dropped, as in
  Java. It is marked `ponytail:`.
- **Table keys.** Only Up, Down and select-all are handled. JTable's Home/End and Page Up/Down
  are not.
- **Icons** are public functions. In Java they were private to `ProxyTool`.
- **Question width.** The download question wraps its long line. The suite's `OptionDialog` is a
  fixed `em(420)` wide, while Java's option pane fits its text.

## Shared changes

- `crates/rustsuite-core/src/proxy/mod.rs`: `pub mod history_context_menu; pub use history_context_menu::*;`.
- `crates/rustsuite-core/src/proxy/history_model.rs`: `HistoryModel::fire_data_changed`.
- `crates/tools/proxy/src/lib.rs`: the module lines `browser_setup`, `filter_dialog`,
  `history_context_menu`, `history_model` and `icons`.
- `crates/tools/proxy/Cargo.toml`: proxy-b had already added the same `rustsuite-ui`
  `test-support` dev-dependency, so nothing changed here.

## Tests

`crates/rustsuite-core/tests/history_context_menu_test.rs`. There are no Java tests for
these classes, so all of them are new:
- `one_entry_gets_every_item_in_the_reference_order`;
- `several_entries_speak_of_the_selection_and_a_table_without_the_model_drops_its_items`;
- `no_entry_gets_no_menu_and_an_entry_in_scope_offers_its_removal`;
- `a_key_is_shown_only_where_the_action_is_bound_or_its_default_is_free`;
- `the_highlight_rows_carry_their_colours_and_set_every_entry`;
- `sending_reaches_the_sinks`;
- `the_copy_formats_are_the_references`;
- `saving_an_item_says_what_java_said_when_it_cannot`;
- `the_model_tells_its_listeners_of_a_change_without_filtering_again`.

`crates/tools/proxy/tests/history_views_test.rs` (10 headless tests, `#[gpui_kit::test]`):
- `the_table_shows_the_seeded_entries_newest_first_in_javas_columns`: headers, order, cells, a
  live insertion sorted in, and a header click reversing the order.
- `rows_are_picked_as_a_jtable_picks_them_and_the_owner_is_told`: Cmd/Ctrl-click, Up, a click
  below the rows, and the `HistorySelected` events.
- `the_menu_offers_the_logics_items_for_one_row_and_for_several`: one row and several rows, the
  greyed title, the key shown, and "Delete item".
- `notes_are_typed_over_the_old_ones_and_shown`: the notes are pre-filled and selected, Enter
  keeps the new notes, and the table shows them.
- `no_row_gets_no_menu`: no row, a selected row with a click below the rows, and an empty table.
- `the_filter_dialog_hands_back_the_filter_then_the_edited_one`.
- `show_all_hide_all_revert_and_cancel_change_only_the_controls`.
- `enter_applies_and_closes_with_the_tables_own_groups`.
- `the_site_map_filter_offers_its_own_boxes`.
- `the_browser_warns_without_a_proxy_and_asks_before_a_download`: the warning, then the question
  (Cancel to the left of Download), and Cancel runs nothing.

## Visual check

Screenshots were taken in light and dark, and compared with spec 3.3, 3.4, 3.5, 3.12 and 3.14.

- **History table.** Java's view order and widths, the # descending mark, ticks, the default
  filter's summary in the bar, and the hidden CSS, JS and image rows match. It differs in having
  a horizontal scrollbar, because columns do not fit the viewport.
- **Menu**, for one row and for several. Items, omissions, the bold URL title, the keys and the
  separators match. The menu used to stop at half the window; it is now allowed the window's
  height.
- **Highlight submenu.** Ten rows labelled with the host, in the spec's colours, the first with a
  dashed border. This matches.
- **Item dialogs.** "Input" with "Notes:", "Clear history" (WARNING) and the "Proxy history" window
  (1000x600, model order, 75px) all match.
- **Filter dialog.** Normal, site map (four columns, annotation spanning two) and groups layouts,
  in light and dark, match. In an 800x600 window it was clipped; it now scrolls sideways. It also
  opened with the Hide field focused; the focus now starts on the dialog.
- **Browser setup.** The "not running" warning matches. The download question wraps its second
  line (the suite's dialog width).
- **Not captured.** The progress window was not captured, because it would start a real download
  of about 250 MB.

## Open issues

- **Progress window.** `Download` (`BrowserSetup` progress window) is not visually verified.
- **Fit to viewport.** The columns do not fit the viewport (the `Ui` fit-to-viewport hook that
  `exactWidths` relies on).
- **Shared `input_dialog_with`.** `rustsuite_ui::ui::input_dialog_with` (not this scope's file)
  orders "OK" before "Cancel". Java sets `OptionPane.isYesLast`, which shows Cancel then OK.
  "Add notes" here builds its own `OptionDialog` in Java's order.
- **Table keys.** Home/End and Page Up/Down are not handled by `HistoryTable`.
- **Listener removal.** `HistoryModel` has no `remove_listener`. A table's listener outlives the
  table.
