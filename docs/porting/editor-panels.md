# Port notes: editor-panels

Java files: src/opensuite/ui/SearchWindow.java, src/opensuite/ui/AlertsPanel.java

## API

CORE (rustsuite_core::ui, all re-exported from ui/mod.rs, no GPUI):

- `TableSearch` (unit struct, ui/row_sorter.rs): filter_of(text) -> Option<String>, keeps(row, q).
- `SortKey{column, ascending}` and `RowSorter` (ui/row_sorter.rs; DefaultRowSorter: MAX_SORT_KEYS=3, toggle_sort_order(col), sort_keys(), view(rows, keep) -> Vec<model row> (natural NumberSorter order, ties keep model order), order(rows, cell) (the same order, reading only the sorted columns' cells, once per row), carry(selection, old_view, new_view) -> ListSelection).
- `AlertsPanel` (unit struct): COLUMNS ["Time","Tool","Message"], WIDTHS, CLEAR, value_at(alerts, r, c) (newest first), time_text(ms), message_text(&Alert) ("[n]  " repeat prefix).

UI (rustsuite_ui):

- `search_window::open(ctx: &Arc<SuiteContext>, near: Option<&Window>, cx: &mut App) -> Result<(AnyWindowHandle, Entity<SearchWindow>)>` opens a 1000x700 window titled "Search". `SearchWindow::new(ctx, window, cx)`. Enter in the term field or Go runs the search on a background task. The 2 s dynamic-update loop is a spawn_in timer. Selecting a row loads the request and response viewers (MessageEditor REQUEST/RESPONSE, read-only, not paired).
- `alerts_panel::AlertsPanel::new(ctx, window, cx)`. An AlertListener (any thread) goes through bridge::connect, then the table refreshes, clears its selection and scrolls to the top. The Clear button calls ctx.clear_alerts(). The listener is removed on Drop.

Threading: core listeners may fire on any thread and are bridged to the UI thread. Searching and message loading run on cx.background_executor(). Nothing blocks the UI thread on store I/O.

## What the UI layer must do

Shell (SuiteFrame) still has to do the following:

1. Menu item "Search" and the command "Open search window" must call `rustsuite_ui::search_window::open(&ctx, Some(window), cx)`.
2. Mount `cx.new(|cx| AlertsPanel::new(&ctx, window, cx))` as "Event log".

Checked visually with screenshots: the event log ('[2]  ' repeat prefix, newest first, Clear) and the Search window (Search/Locations groups, results, '1 result'/'4 results', a selected row filling both viewers).

## Deviations from the Java

- SearchWindow and AlertsPanel tables use gpui-component's built-in single-row selection (TableEvent::SelectRow/ClearSelection). JTable also allows Ctrl/Shift multi-select, but neither panel uses more than the lead row.
- There is no Ctrl+C copy of table rows (Swing's default JTable TransferHandler) in the two tables.
- SearchWindow: the search and the loading of the selected row's request/response run on background tasks. Only the latest run and the latest selection are applied; stale ones are dropped. The spec allows this.
- SearchWindow Q10 fixed as the spec says: an invalid regex shows the 'Search' error dialog 'Invalid regex: <term>' and refreshes the table to 0 rows. The count label is left unchanged.
- SearchWindow 'Dynamic update' ticks every 2 s (DYNAMIC_PERIOD_MS) while the window's entity is alive, standing in for isShowing(). It re-runs when the store size differs from `searched`, using SearchWindow::should_rerun in core.
- SearchWindow count label: the initial text goes through sentence() like Ui.label, so it reads '0 Results'. Later updates are raw setText ('1 result' / 'N results'). This Java quirk is kept.
- Column widths: flat_table::distribute_widths sets the preferred and minimum widths but does not fit the columns to the table (no AUTO_RESIZE_ALL_COLUMNS in the shared foundation). The SearchWindow table leaves free space on the right.

## Open issues

- The column auto-fit of Ui.distributeWidths (JTable.AUTO_RESIZE_ALL_COLUMNS) is missing from the shared theme/flat_table foundation. SearchWindow and AlertsPanel tables do not stretch to the full width.
- The shell wiring for SearchWindow (SuiteFrame menu 'Search' / command 'Open search window') and AlertsPanel ('Event log') belongs to the SuiteFrame port.
- There are no GPUI-level automated tests for the views (no gpui test-support harness in rustsuite-ui). The panels' logic is covered by the core RowSorter and event-log tests and search_window_test.rs, and the views were checked by screenshots.

## Tests

- rustsuite-core tests (new Rust tests, no Java test exists for these classes): a_click_on_a_title_sorts_by_it_and_a_second_turns_it_round, rows_sort_naturally_and_ties_keep_model_order, the_selection_follows_its_rows_to_their_new_places, the_event_log_lists_the_newest_first, the_context_counts_a_repeated_alert_on_the_last_one
- SearchWindowTest: already ported before this task in rustsuite-core/tests/search_window_test.rs (1 test, passes)

## Shared changes

- crates/rustsuite-core/src/ui/mod.rs: appended `pub mod alerts_panel; pub use alerts_panel::*;`
- crates/rustsuite-core/src/ui/number_sorter.rs: real performance bug fixed minimally. The number regex was compiled on every call, which is twice per comparison while sorting. It is now a `static NUMBER: LazyLock<regex::Regex>` with the same pattern, so behaviour is unchanged. `NaturalKey` holds a cell worked out once (blank, number, or text with its lower case), so `RowSorter` sorts without parsing a cell per comparison; `row_sorter_test.rs` checks it orders as `natural` does.
- crates/rustsuite-ui/src/lib.rs: added `pub mod alerts_panel; pub mod search_window;` in alphabetical order
- No Cargo.toml changes.
