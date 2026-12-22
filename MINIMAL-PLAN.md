# Plan: minimal RustSuite (Proxy, Repeater, Intruder, Target)

Goal: a lightweight suite with only **Proxy**, **Repeater**, **Intruder** and **Target (site map + scope)**,
plus the shell those four tools need.

**Done.** Later additions: the Agent tool with its settings page (20 pages now) and the MCP server. This file
stays as the record of the cut.

## Where things are

| What | Path |
|---|---|
| Full pre-cut backup (no `target/`) | `../rust-suite-backup/rust-suite-pre-minimal-2026-12-08.tar.gz` |
| Unpacked pre-cut tree (read-only reference, for salvage and original line numbers) | `../rust-suite-backup/orig/` |
| Per-area edit plans (trims by file, item and original line) | `../rust-suite-backup/minimal-cut/plan-{A..H}-*.json` |
| Raw output of the 12 read-only mapping agents | `../rust-suite-backup/minimal-cut/map.json`, `perfile.json` |

Rollback: delete the tree and extract the tarball. The project has no git repository.

**Backup gap (found 2026-12-09):** the pre-cut tarball and `orig/` have no `crates/tools/target/` and no
`crates/rustsuite-core/src/target/` (the `target/` exclude matched both Target source folders). The pre-cut
Target sources are lost. `../rust-suite-backup/rust-suite-mid-phase1-20261209-1053.tar.gz` holds the live tree
mid-Phase-1 (Target tool crate already edited, core `src/target/` partly edited), built with
`find . -path ./target -prune -o -print | tar -czf OUT --no-recursion -T -` (BSD tar's `--exclude` matches any path component).

## Status: iteration 1 (done, does not compile yet)

- Rust lines: 204,630 → 101,376. Most of the trimming is still to do.
- **Deleted from disk:**
  - core modules: dashboard, engine, scanner, extensions, script, session, oast, collaborator,
    sequencer, decoder, comparer, csrf, clickjack, discover, discovery, engagement, organizer, logger,
    report, spider, websocket;
  - 15 tool crates, `rustsuite-gate`, `xtask`;
  - 69 core tests, `tests/common`, 3 golden folders;
  - dead files in core/core, core/ui, core/proxy and core/target, and in `rustsuite-ui`;
  - every `examples/` dir;
  - `archive/`, `CONTRACT.md`, the fetch scripts, `.cargo/config.toml`, `docs/extensions.md`,
    16 `docs/porting` notes, the check-updates script and workflow.
- **Manifests:**
  - The workspace is down to core, ui, app and 4 tool crates.
  - Core has no `pkg-*` features. It lost `rhai`, `aes`, `rsa`, `time`, `libz-sys`, `windows-sys`, `rustsuite-gate`
    and the `fake-nuclei` bin.
  - The app depends on 4 tool crates.
- **Moved:** `spider/cdp.rs` → `core/cdp.rs`, re-exported as `rustsuite_core::core::{Cdp, JsonError, JsonKind, JsonValue}`.
  The imports in `body_encoding.rs` and `new_tab_page.rs` point at the new path.
- `core/lib.rs` and `core/mod.rs` list only what is kept.

## Status: iteration 2 (2026-12-09)

- Phase 1 (edit wave, agents A-H): done. Gate sweep of `crates/` and the non-code files: every remaining hit
  is legitimate (TLS sessions, cert issuers, file extensions, Intruder's attack engine, link discovery, scope text).
- Phase 2 (build-fix): `cargo check --workspace --all-targets` passes with 0 errors and 0 warnings. The only
  fixes needed were the Proxy history `SendTo` arm and a doubled separator in Target's `node_menu`.
- Per-agent reports and the deleted/rewritten-assertion ledger: scratchpad `phase1-reports.md` (copied into the
  Phase 7 report).
- Phase 3 (tests): 712 passed, 1 fixed (library kind "scope" → "intruder-attack"). Phase 4: clippy clean,
  `--locked` build OK, Cargo.lock 976 → 927 packages.
- Phase 5 (review): 15 confirmed findings, 3 rejected, all dead code or stale docs/sizing, none behavioural
  (CDP client, chromedriver download, theme writers, sandbox probe, `drop_body`, API.md, example-only helpers,
  ResourcePoolPanel `what`, ThemeRow name, no pre-cut project test, pools table width, hotkey mark arms,
  top-level settings page). Not yet fixed: parked while the message editor's eye and `\n` buttons were fixed
  (user request, 2026-12-09). Full list: `../rust-suite-backup/minimal-cut/phase5-review.json`.

## Decisions

**Kept:**
- **Proxy:** intercept, history, WebSockets, match/replace, TLS pass-through, upstream proxies, listeners,
  CA, the embedded "Open browser" with its downloader, and the start page.
- **Repeater.**
- **Intruder:** resource pools, the library dialog for attack configs, and the tool intro.
- **Target:** site map, scope, and the "Save items" export.
- **Shell:** main window, project open/save/auto-backup, settings, hotkeys, command palette, search window,
  message editor.
- **Event log:** `core::Alert`, `ctx.alert()` and `AlertsPanel` are the suite's event log, not scan alerts.
- **Also:** HTTP/2 client, platform auth, traffic logging.
- **Tab order:** Target, Proxy, Intruder, Repeater.

**Removed (every remaining reference must go):**
- **Scanning and issues:** Dashboard, the scan engine and scanner, issues of every kind (including
  "Record an issue", ManualIssue and issue evidence marks).
- **Extensions:** extensions, Rhai, custom actions, and the `ExtensionCaller`/`StandIn` plumbing.
- **Session handling:** rules, macros, the **cookie jar**, and the `HttpClient` session hook.
- **Other tools:** Collaborator/OAST, Sequencer, Decoder, Comparer, CSRF and Clickjack PoC, Discover, content
  discovery, and the engagement tools. That includes **both** compare-site-maps implementations (the
  engagement window and the Target wizard).
- **Background features:** Organizer, the Logger tool, reports and the report wizard, the spider, the REST API,
  scan tasks, task schedule, rule progress and site progress, and the passive-crawl switch (link discovery
  stays always on).

**Also dropped as non-minimal:**
- the theme editor (loading custom themes stays);
- the memory meter;
- the performance log and memory-limit file (Settings > Suite > Performance);
- the freeze watch and the EDT watchdog;
- the dev preview harness and examples;
- Settings > Suite > Updates (a stub);
- `Launch` delete-on-exit and `TEMP_CUSTOM`.

## Shared names (all agents must use exactly these)

1. **`CopyOnWriteList<T>`:** moves to `core/copy_on_write_list.rs` and stays `crate::core::CopyOnWriteList`.
   The rest of `extension_caller.rs` is deleted. `ExtensionCaller::admit(x)` becomes `x`, and `withdraw`
   becomes a plain remove.
2. **Row sorting:** `SortKey` and `RowSorter` move from core `ui/issues_panel.rs` to `ui/row_sorter.rs`
   (`rustsuite_core::ui::{RowSorter, SortKey}`). `IssuesPanel::filter_of` and `keeps` become associated fns of
   `pub struct TableSearch` in the same file. The rest of `issues_panel.rs` is deleted.
3. **HTML escape:** `Advisory::esc` becomes `pub fn esc_html(s: &str) -> String` in core `ui/text.rs`
   (`crate::ui::text::esc_html`).
4. **Project URL:** core `ui/unbuilt.rs` shrinks to `pub struct Unbuilt;` plus `Unbuilt::PROJECT_URL`. In
   `rustsuite-ui`, `unbuilt.rs` keeps only `pub fn open_project`.
5. **Save items:** the export code is salvaged from `orig/.../report/export.rs` and `report/text.rs` into the new
   `core/src/target/save_items.rs`. It is `pub struct SaveItems` with the same items-related fns and consts
   `report::Export` had, reachable as `rustsuite_core::target::SaveItems`. The report-wizard half of
   `tools/target/src/export.rs` goes.
6. **Dates:** `java_date_string` and its helpers move into `core/java_text.rs`. `report::text::group3` becomes
   the identical `core::java_group_thousands`.
7. **Project files:** the snapshot keeps all 7 positional slots (`check_snapshot(block, 7)`). The session,
   organizer, issues and tasks slots are written as `null` and ignored on read, so old `.rsuite` files still
   open. Saved state for a removed tool is dropped on restore.
8. **`SuiteContext`:**
   - Removed: `sessions`, `collaborator`, scripts, `organizer`, `issues` with its listeners, `tasks` with the
     scan launcher and scan window, `rest_api`, count listeners, held extension states,
     `proxy_port`/`ca_spki`/`browser_binary`, and all extension plumbing.
   - Kept: settings, `store`, `ws_store`, alerts, scope, the tools registry, sinks, resource pools, network
     config, and the HTTP gate.
9. **`HttpClientOptions`:** loses `session` and `session_tool`. `HttpClient::send` becomes the gate check plus
   `send_following_redirects`.
10. **Settings:** exactly 19 pages, in this order:
    - Tools: Proxy, Intruder, Repeater, Browser.
    - Project: Scope, **Resource pools** (the old Tasks page cut down to its pools section), Automatic backup,
      Logging.
    - Network: Connections, DNS, TLS, HTTP.
    - User interface: Side panel, Message editor, Hotkeys, Display.
    - Suite: Temporary files location, Startup behavior, Shutdown behavior.

    `CATEGORIES` is `[General, Proxy, Intruder, Repeater, Browser, Project, Suite]`. In `path_for`, Tasks and
    Resource pools map to `Project > Resource pools`, and Suite maps to `Suite > Startup behavior`.
    There is no Configuration library page; the `LibraryDialog` widget stays.
11. **Traffic logging:** `TrafficLog::TOOLS = ["all-tools","proxy","intruder","repeater"]`. The app's Logging
    `NAMES` must have 4 matching labels.
12. **`ToolHost`:** this trait (extension-only) is deleted, and `Shell` stops requiring it.
13. **Send to:** only Repeater and Intruder. The engagement and session-macro sinks go. `Hotkeys::ACTIONS`
    drops entries for removed features and keeps "Send to Repeater" and "Send to Intruder".
14. **Shared enums:** for `EditorMenuIcon`, `EditorActionOutcome`, `EditorAction`, `HistoryMenuAction`,
    `TargetEffect`, `TargetEvent`, `TargetAction`, `TargetTool::TABS` (3 → 2: Site map, Scope) and `RuleKind`,
    the core owner removes the variant and the UI owner removes the matching arm. In Intruder, `RuleKind` loses
    "Invoke extension" and the collaborator rule, and an unknown rule kind in an old saved config is **skipped**
    on load, not loaded as Prefix.
15. **Feature gates:** no `cfg(feature = "pkg-…")` may remain.

**Style:**
- Delete; don't stub, tombstone or comment out code.
- Fix doc comments that describe removed features.
- No unrelated refactors.
- Use `/usr/bin/grep`: the shell's `grep` follows `.gitignore`, which hides `crates/tools/target/`.

## Next iteration

### Phase 1: edit wave (8 parallel agents, no cargo, each owns its files)

| Agent | Owns | Main work |
|---|---|---|
| A | `core/src/core/` | `suite_context` (~430 lines out); `extension_caller` → `copy_on_write_list`; session hook out of `http_client`; `launch` (temp flag, delete-on-exit, perf log, memory file, `issues=`/`tasks=` columns); `log_entry::response_for_scanning`; `java_text` (drop `java_mime_base64_decode`, add `java_date_string`); `network_config` date; audit cap in `message_store`/`project_options`; extension tool state and `sink()` in `project_object_filter`/`tool_module`; `settings`/`web_socket_store` plumbing; `traffic_log` tools |
| B | `core/src/ui/` | `state_io` (null slots); `editor_menu` (scan, removed send-tos, collaborator payload, record issue, engagement, extension providers); `hotkeys` (~52 of 185 entries out); `settings_dialog` (19 pages); `main.rs` (engine, extension, REST, perf and pause-tasks steps); `row_sorter`, `esc_html` and `Unbuilt` stub; `library_dialog` kinds; `project_size_dialog`; `message_actions`, `help_actions` |
| C | core `proxy/`, `target/`, `intruder/`, `repeater/` | `proxy_server` (`ScanHook`, scan ports, session hook); `proxy_tool` publish fields; `history_context_menu` (scan, engagement, record issue, removed sends); `browser_setup` scan readiness; `target_tool` (~330 lines: issues pane and listener, report, scan, record issue, engagement, compare, passive crawl); new `save_items.rs`; Intruder `payload_processor` rule kinds + skip unknown; `attack_engine`/`repeater_tool` session fields |
| D | `crates/rustsuite-ui/` | `lib.rs` modules and `init` (no `report_wizard`); `ToolHost` out of `tool.rs`/`shell.rs`; `message_editor` (ManualIssue, RecordIssue, collaborator icon, custom-actions dock); `table_layout_menu` extension test; `about_dialog` Nuclei line; `unbuilt`; `tool_icons`/`glyphs` entries; tests |
| E | `crates/tools/{proxy,target,intruder,repeater}/` | proxy `history_context_menu` match, `browser_setup` scan path, `browser_settings_panel` text; target: Issues tab, `TABS` (2), report/record/compare effects, `items_table` issues pane + `TableSearch`, `export.rs` → `SaveItems`, `parking_lot` → dev-dep; intruder collaborator hook and rule cards; repeater custom-actions dock tab; tests |
| F | `crates/rustsuite/` | `main.rs` `EngineGuardian`; `bootstrap` (4 tools, no extension loader or engagement/session sinks); `app.rs` (ZapEngine, extension lifecycle, `delete_files_on_exit`); `frame/suite_frame` (scanner special case, sessions/config-library/advisory/audit-cap setup, All-issues dock, menu entries, memory meter, freeze watch, watchdog); `status_bar`; menus/command palette/help/hotkeys; settings pages (`tool_pages`, `project_pages`, `suite_pages`, `interface_pages` theme editor, `settings_dialog::build_page`); `project/*` pause-tasks; tests (`settings_dialog_test` tree, `app_main_test`) |
| G | `crates/rustsuite-core/tests/` | ~18 trims: `suite_context_registry`, `project_file`, `project_slim`, `message_store_disk`, `target_tool`, `ui_project_logic`, `issue_panels` → row sorter + alerts, `scope_panels`, `message_editor_model`, `settings_pages`, `hotkeys` (count), `exit_prompt`, `restart`, `payload_processor` (count), `new_tab_page` (engine case), `export` (`SaveItems`), `launch` (perf), `history_context_menu`; keep the `NumberSorter` and pair-sink cases from deleted tests |
| H | everything else | `release.sh`, `package-*.sh`, `publish.sh`, `install-desktop.sh` (drop nuclei/xtask/engine bundling); `ci.yml` and the app workflows; `tools/smoke-test-*` (they wait on the REST API: switch to waiting on the proxy port or delete); `tools/versions` (drop NUCLEI and gate pins, keep CHROMIUM and APPIMAGE); `PORTING.md`, `NOTICE.md`, `API.md`, `GUIDE.md`, `.gitignore` (`/engine/`), mixed `docs/porting` notes |

**Gate:** a `/usr/bin/grep` sweep of kept code for removed names (engine, nuclei, zap, issue, extension, rhai,
session hook, collaborator, oast, sequencer, decoder, comparer, csrf, clickjack, discover, engagement,
organizer, report, spider, scan task, rest api, `pkg-`) finds only hits that are allowed and explained.

### Phase 2: build-fix, in dependency order

core lib → (core tests ‖ `rustsuite-ui`) → (tools/proxy ‖ intruder ‖ repeater) → tools/target (it depends on
tools/proxy) → app.

A fixer may not edit crates upstream of the one it owns. If it needs an upstream item, it reports back.

**Gate:** `cargo check --workspace --all-targets` passes with **0 errors and 0 warnings**. Dead code left behind by
the cut is deleted, not `#[allow]`ed.

### Phase 3: tests

Run `./test.sh` and fix failures: count assertions, golden files, and the settings tree.

**Gate:** all tests pass, with a list of every deleted or rewritten assertion and the reason.

### Phase 4: lint and lock

- `cargo clippy --workspace --all-targets -- -D warnings`.
- Refresh `Cargo.lock`, then confirm `cargo build --locked -p rustsuite` (CI uses `--locked`).

### Phase 5: adversarial review (parallel reviewers, then fix what is confirmed)

1. Leftover references and dead code.
2. Kept-tool behaviour, compared with `orig/`:
   - "Open response in browser" (the ResponseStager install must survive);
   - the event log still shows proxy bind and TLS errors;
   - "Send to" lists only Repeater and Intruder;
   - Intruder threads and delay still come from resource pools.
3. Project compatibility: a project saved by the **pre-cut** build opens in the new one.
4. Settings: all 19 pages render, palette paths resolve, and stale hotkeys/settings keys are ignored.

### Phase 6: run it

- `./build.sh` then `./run.sh`, and take a screenshot of each tool.
- Send `curl -x 127.0.0.1:8080` traffic and confirm it appears in Proxy history and the Target site map.
- Send a request from Repeater.
- Run a short Intruder attack against a local server.

### Phase 7: report

Lines, crates and dependency count before and after, release binary size, and build time. Optional:
`cargo clean`, since `target/` is 211 GB and still holds artifacts of the deleted crates.

## Open choices (current default in bold)

- **Embedded "Open browser": keep.** Dropping it would remove about 3.3k lines and the `zip`, `tiny-skia`,
  `url` and `tungstenite` crates; the browser would then be set up by hand.
- **Tab order: Target, Proxy, Intruder, Repeater.** The alternative is your order: Proxy, Repeater, Intruder, Target.
- **Cookie jar: lose it** along with session handling. The alternative is a small standalone cookie jar for
  Repeater and Intruder.
- **REST API: delete.** Its only surviving endpoint would be `/history`.
- **`docs/porting` notes: keep** the ones for kept features as they are. The alternative is deleting the whole folder.
