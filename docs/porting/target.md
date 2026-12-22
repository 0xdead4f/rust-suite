# Port notes: target

Java files: opensuite/target/SiteMap.java, opensuite/target/LinkFinder.java, opensuite/target/TargetTool.java (non-Swing logic: tree model, filter, scope muting, crawl paths view, Contents rows, context menus and their actions, second window)

## API

Module `rustsuite_core::target`, every item re-exported at the module root:
- `SiteMap` (new/root/node/entries/is_linked/add_linked/add/remove/clear/key), `NodeKey`, `SiteMapNode {label,is_host,service,path,entry,children}`.
- `LinkFinder::{links(Option<&str>,Option<&str>), resolve, path_on, MAX_CHARS, MAX_LINKS}`.
- `TargetTool`: `new() -> Arc<Self>` and `new_window(ctx)` (secondary). Implements ToolModule (name \"target\"; init registers site map and scope hooks; shutdown = close; save_state/restore_state = HistoryFilter JSON). Methods: set_listener(Option<Arc<dyn Fn(TargetEvent)>>), close, build_site_map, sync_tick()->bool, reload_site_map, tree()->Vec<TargetTreeRow{key,text,icon,muted,unrequested,children}>, selection, show_tree_selection(&[NodeKey]), tree_branch, node_of, items()->Vec<TargetItem{entry,linked}>, value_at(&LogEntry,col) (static), filter/filter_label/apply_filter, crawl_paths_view/set_crawl_paths_view, restore_scope_defaults, tree_menu/node_menu/many_menu/contents_menu -> Vec<TargetMenuItem>, perform(TargetAction) -> Option<TargetEffect>. Plus many label/size consts and free fn `stamp(ms)`.
- `TargetEvent`: SyncPending, Tree, Items{first}, Filter.
Threading: context listeners may call in on any thread. TargetTool holds one parking_lot Mutex, and events go out only after it is released. The view should post each TargetEvent to its own thread.

## What the UI layer must do

TargetTool view (UI half; ToolUi with always_tabbed = TargetTool::ALWAYS_TABBED):
- Tabs from TABS: Site map, Scope.
- Call `build_site_map()` when the page is built.
- On SyncPending, start a 120 ms timer (unless one is running) that calls `sync_tick()` until it returns false.
- On Tree, render `tree()` in a RowTree keyed by NodeKey and select `selection()`. Host icons are padlocks: closed and dark for https, open and red for http. Muted rows draw the icon at alpha 110 with MUTED text when unselected; unrequested rows use MUTED text when unselected. The UI keeps expansion.
- Send tree selection changes to `show_tree_selection`.
- On Items{first}, show `items()`: select row 0 when first is true, else keep the view row if still in range. Linked rows use MUTED text. Columns come from ITEM_COLUMNS/ITEM_WIDTHS and cells from `TargetTool::value_at`. Q1: map view rows to model rows by index.
- On Filter, relabel the filter button with `filter_label()`. The filter dialog (title FILTER_DIALOG, site-map variant with hide empty folders) edits `filter()` and its OK calls `apply_filter`.
- Build the segmented view switch from VIEWS and call `set_crawl_paths_view(index == 1)`. Also build the Table layout menu, the HELP popover and the OutOfScopeBanner.
- Splits: 291 + 23*growth; resize weights 0.7, 0.273 and 0.4.
- Context menus: on right-click call `tree_menu(clicked, selection)` or `contents_menu(entry)`. If contents_menu returns None, fall back to the proxy history menu. Render TargetMenuItem (Heading is bold with the padlock when secure is Some). On click call `perform(action)` and handle the returned TargetEffect: Clip goes to the clipboard; SaveItemsDialog to `SaveItems` (rustsuite_core::target, Java Export.saveItemsDialog); Expand(keys) and ExpandBranch (expand `tree_branch(lead)`); ShowResponseInBrowser/RequestInBrowser to MessageActions; ViewMode(i) sets the request/response pair mode; NewWindow opens `TargetTool::new_window(ctx)` in a window titled WINDOW_TITLE at WINDOW_SIZE and calls `close()` when the window goes; OpenUrl goes to AboutDialog.open.
- Scope tab: SCOPE_TITLE, SCOPE_TEXT, and a gear (SCOPE_SETTINGS) whose one item, RESTORE_DEFAULTS, calls `restore_scope_defaults()` with no confirmation, plus the scope rule panels.

## Deviations from the Java

- SiteMap: Java `Node` references became `NodeKey` handles into an arena owned by the map. A removed node leaves the arena, so its key reads as None afterwards (Java's identity map just went stale). The linked set is an identity set keyed by the entry's address, and it holds the Arc so the address cannot be reused while in the set.
- Java `null` parameters became `Option` (LinkFinder::links(Option<&str>, Option<&str>)).
- TargetTool is split between core and UI. Core keeps the tree's shape (which nodes are shown and in what order), the selection, the Contents rows and the menus as data (`TargetMenuItem`/`TargetAction`). `perform` does the core's part and returns a `TargetEffect` for the UI. Swing listeners became `TargetEvent`s, sent only after the tool's lock is released. Tree expansion state is left to the UI's RowTree, keyed by NodeKey row ids.
- TargetTool sync timer: each queued entry posts `SyncPending`; the UI runs the 120 ms timer and calls `sync_tick()` until it returns false. This replaces Java's start-if-not-running timer field and avoids a race.
- TargetTool::build_site_map first drains entries queued before the page existed (in Java the timer only ran once the page was built).
- TargetTool::restore_state accepts the saved filter by serde deserialization of HistoryFilter instead of Java's `instanceof HistoryFilter`. Anything else is ignored, as in Java.
- toTreeNode/selectedNode (dead code in Java) were not ported.
- stamp(ms) (Java `HH:mm:ss d MMM yyyy`) uses chrono Local time with English month names, ignoring the JVM default locale.
- Spec fixes taken (marked 'fix' in the spec): Q4 contents_menu returns the node's menu or None, never both menus. Q5 new traffic in the crawl paths view rebuilds the shape. Q10 close() removes the listeners init() registered (Java leaked the secondary window's).
- Kept quirks (spec says keep): Q2, Q3, Q6 (new nodes are appended at the end of their parent's rows), Q7, Q8, Q9 (Expand branch uses the lead selection, through tree_branch), Q11b, Q12, Q20, Q23.

## Open issues

- TargetTool has no Java test; its Rust tests are new.
- Nothing else is left undone in the assigned scope.

## Tests

- link_finder_test::href_src_and_action_values_are_resolved_against_the_page <- LinkFinderTest "href, src and action values are resolved against the page"
- link_finder_test::fragments_are_dropped_and_repeats_collapse <- LinkFinderTest "fragments are dropped and repeats collapse"
- link_finder_test::non_web_schemes_are_ignored <- LinkFinderTest "non-web schemes are ignored"
- link_finder_test::queries_are_kept_entities_decoded_and_default_ports_omitted <- LinkFinderTest "queries are kept, entities decoded and default ports omitted"
- link_finder_test::an_attribute_name_inside_another_word_is_not_a_link <- LinkFinderTest "an attribute name inside another word is not a link"
- link_finder_test::path_on_gives_the_path_only_for_the_same_origin <- LinkFinderTest "pathOn gives the path only for the same origin"
- link_finder_test::bad_input_gives_no_links <- LinkFinderTest "bad input gives no links"
- link_finder_test extras (Rust only): a_bare_query_resolves_against_the_base_directory, dot_dot_above_the_root_is_kept, a_host_with_an_underscore_is_dropped, a_pipe_in_the_path_is_dropped, the_link_count_is_capped
- target_tool_test (Rust only; TargetTool has no Java test): traffic_joins_the_tree_on_the_sync_tick_and_the_first_host_is_selected, the_crawl_paths_view_hangs_every_requested_item_off_its_host, the_filter_hides_rows_and_travels_with_the_project, scope_mutes_rows_outside_it_and_the_menu_toggles_it, the_node_menus_read_as_the_reference, menu_items_do_their_part_and_leave_the_rest_to_the_view, a_second_window_mirrors_the_map_and_reports_nothing, a_seen_request_joins_at_once_and_a_reload_replaces_the_map, a_stamp_reads_as_time_then_date

## Shared changes

- crates/rustsuite-core/Cargo.toml: added `indexmap` (already in Cargo.lock as 2.14.2, so no new download).
- src/target/mod.rs: the one-line placeholder in main was replaced by my module list, with the same doc line.
- No other shared files were touched.
