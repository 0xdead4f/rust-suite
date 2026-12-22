# Port notes: ui-target-a

Java files: src/opensuite/target/TargetTool.java (the Swing half: `tabs()`, `buildSiteMap` with the
out-of-scope banner, the URL view / Crawl paths view switch, the filter bar and its "Site map
filter" dialog, the site map tree with site icons and scope muting, the Contents table with its
search and layout menu, the request and response pair, the tree's and the Contents' context
menus, the secondary "Site map" window, `buildScope`). The logic is `rustsuite_core::target`
(docs/porting/target.md). Spec: target-report.md 2.1 to 2.7, 3, 5 and 9.

## API

Crate `rustsuite-target` (crates/tools/target):

- `tool(ctx: &Arc<SuiteContext>) -> Box<dyn ToolUi>`: Java `new TargetTool()`.
- `TargetUi` (target_tool.rs), the tool for the shell:
  - `TargetUi::new(ctx)`: the core half (`TargetTool::new()`), not yet initialised.
  - `core() -> &Arc<TargetTool>`, `page() -> Rc<RefCell<Option<Entity<SiteMapView>>>>` (the site
    map page once `tabs()` made it).
  - `ToolUi`: `module()` is the core; `tabs()` returns "Site map" (`SiteMapView`) and "Scope"
    (`ScopeTab`), titles from `TargetTool::TABS`;
    `always_tabbed()` is `TargetTool::ALWAYS_TABBED`.
- `SiteMapView` (target_tool.rs), the site map page, also the secondary window's content:
  - `new(ctx, core, window, cx)`; `refresh(cx)` pulls the tree, the Contents and the filter label
    from the core at once.
  - `tree() -> &Entity<RowTree>`, `items() -> &Entity<TableState<ItemsRows>>`,
    `search() -> &Entity<InputState>`, `pair() -> &Entity<MessagePair>`, `filter_label()`,
    `open_filter(window, cx)` (the filter button), `perform(TargetAction, window, cx)` (a menu item: the core's part, then the
    returned `TargetEffect`).
- `ScopeTab` (target_tool.rs): `new(ctx, core, window, cx)`; the "Target scope" section with the
  gear ("Restore defaults") and the shared `ScopeEditor`.
- `ItemsRows` (items_table.rs): the Contents table's delegate (`entry_at`, `selected_row`,
  `shown`, `set_items`, `set_search`, `sort_by`); also `HistoryTableRows` for the history menu.
- `export` (export.rs): `save_items_dialog`, the `TargetEffect::SaveItemsDialog` effect, over
  `rustsuite_core::target::SaveItems`.
- Element ids for tests (`.test_support()` where a test clicks them): target-filter,
  target-views, target-banner, target-help, site-map-split, contents-split, contents-table,
  contents-node-menu, scope-gear.

## Wiring

- The shell makes the tool with `rustsuite_target::tool(&ctx)`, registers `ui.module()` with
  `ctx.register_tool`, calls `module.init(&ctx)` before `ui.tabs(window, cx)`, and hosts the two
  tabs tabbed even when alone (`always_tabbed()`).
- Traffic reaches the site map through the context: `ctx.site_map_changed(&entry)` per exchange
  (joins on the next 120 ms tick) and `ctx.site_map_reloaded(&all)` on a project load.
- Core events come in through `rustsuite_ui::bridge::connect`, so the view is updated on the UI
  thread; the 120 ms sync timer is the view's. The view drops its core listener and its settings
  listener on drop, and a secondary window's core is closed (Q10).
- "Send to" items go through `ctx.send_to`, so the receiving tools must have registered their
  sinks. The new site map window is opened with `rustsuite_ui::windows`.
- Nothing else is installed: no globals, no settings category.

## Deviations from the Java

- Modal Swing dialogs became gpui-component dialogs over the owner window ("Site map filter", the
  warnings) with callbacks; file choosers answer through `FileChooser` callbacks.
- Spec fixes taken: Q1 (the Contents selection maps the view row to the model row), Q4 (over a
  Contents row the node's menu or else the proxy history menu, never both), Q10 (the secondary
  window's core is closed with its view). Kept: Q2 (no sorter until the first search keystroke),
  Q3 (the search also matches the Params column's `true`/`false`), Q9 (Expand branch expands the
  lead selection).
- Additions for the tests only: `TargetUi::page`, `SiteMapView::open_filter` and the read
  accessors listed under API.

## Open issues

- Nothing in the assigned scope is left undone.

## Tests

crates/tools/target/tests/target_test.rs (headless; no Java test covers this UI, all new):

- the_tree_builds_from_seeded_traffic_with_java_labels_and_order: traffic joins on the 120 ms
  tick, hosts as `host[:port]` in first-seen order, the default filter hides the 404 and the CSS,
  the expanded labels and order, the first host selected, and the crawl paths view's full-path
  rows.
- the_filter_hides_entries: the default filter's label and hidden rows, the filter button opens
  "Site map filter" with "Hide empty folders", an applied filter shows everything and relabels the
  bar, and the Contents search keeps only matching rows.
- choosing_a_node_fills_the_contents_and_the_editors: a host's Contents rows and its first exchange
  in the request and response editors, and a Contents row choosing its exchange.
- the_menus_of_the_tree_and_the_contents: the host menu's heading and items, "Add to scope"
  putting the host in scope, and the Contents row's node menu shown alone (Q4).
- the_scope_tab_restores_defaults: the section's texts and the gear's one item emptying the scope.

## Visual check

Captured light and dark at 1280x800 and narrow at 900x640: the site map page (view switch,
filter bar, tree with padlocks, folder, cog and page icons and muted linked items, Contents,
request and response), the crawl paths view with the out-of-scope banner, the Scope tab, the
"Site map filter" dialog and the secondary "Site map" window, against the layout in spec 2.1 to
2.7. Still different: the points under Deviations.

## Shared changes

- crates/tools/target/Cargo.toml: added `rustsuite-proxy = { path = "../proxy" }` (FilterDialog,
  HistoryContextMenu) and `[dev-dependencies] rustsuite-ui = { path = "../../rustsuite-ui", features = ["test-support"] }`.
- crates/rustsuite-ui/src/theme/flat_tabbed_pane.rs: `FlatTabs::wrap()` (a `wrap` field, default
  off, laying the tab row out with `flex_wrap_reverse`); other callers are unchanged.
- crates/tools/target/src/lib.rs: main's one-line placeholder replaced by the module list, the doc
  line kept and extended.
