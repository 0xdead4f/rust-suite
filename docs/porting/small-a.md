# Port notes: small-a

Java files: src/opensuite/repeater/RepeaterTool.java (non-Swing logic: tabs, TabState, history, send/cancel/redirects, target/protocol/settings override, sequence/parallel send, state), src/opensuite/repeater/RepeaterSettingsPanel.java (keys, defaults, blocks, restore)

## API

The rustsuite-core module is `repeater`. Its mod.rs re-exports everything with `pub use <file>::*`, and it contains no GPUI code.

REPEATER:
- `RepeaterSettingsPanel`: key consts, FOLLOW_VALUES/LABELS, CHECKS, BLOCKS (RepeaterSettingsBlock{title, description, keys}), `default_of(key)`, `restore(&Settings, &block)`.
- `RepeaterTool::new(ctx, RepeaterListener)` with `RepeaterListener = Arc<dyn Fn(RepeaterEvent)+Send+Sync>`. Events are `Sent(Box<SendOutcome>)` and `DefaultMode(tab_id, HttpMode)`, raised on worker threads.
- RepeaterTool tabs: `request_tabs`, `tab`/`tab_mut`, `index_of(id)`, `count`, `new_blank_tab`, `new_tab(svc, req, title) -> usize`, `rename_tab`, `duplicate_tab`.
- RepeaterTool closing: `close_tab`, `close_other_tabs`, `close_tabs_to_the_left`/`close_tabs_to_the_right`, `can_reopen`, `reopen_closed` (CLOSED_MAX=20), `tab_menu(i) -> Vec<Option<(TabAction, enabled)>>`.
- RepeaterTool sending: `send(i)`, `send_all_in_parallel`, `send_all_in_sequence(send_on_ui: Fn(u64) -> Option<SendWorker>)` on the \"repeater-sequence\" thread.
- RepeaterTool events, state and intro: `handle_unlogged(RepeaterEvent) -> Option<Box<SendOutcome>>` (call on the UI thread, then `SendOutcome::log`), `save_state`/`restore_state(Vec<RepeaterTabState>)`, intro (`tabs()`, `intro_shown`, `close_intro`; key repeater.introHidden), static `write_history`.
- `RepeaterTab` state: `id`, `title`/`host`/`port`/`ssl`/`request` pub fields, `response`, `status`, `length_label`, `can_send`, `can_cancel`, `worker`.
- RepeaterTab protocol and target: `mode`/`set_mode`/`version_chip`, `apply_default_mode`, `target_known`/`target_label`/`service`/`use_target`, `target_dialog() -> TargetDialog{host, override_sni, port, https; set_https}`, `apply_target`.
- RepeaterTab settings: `setting(key)`/`on(key)` (tab, then project, then default), `set_override`, `restore_global_defaults`, `custom_timeout_item`, `set_custom_timeout`.
- RepeaterTab sending: `send() -> Result<SendWorker, SendRefused{NoTarget, InvalidPort}>` (\"repeater-send\" thread), `cancel`, `apply_outcome`.
- RepeaterTab history: `history`, `history_pos`, `navigate(dir)`, `prev_enabled`/`next_enabled`, `history_label`, `history_menu(dir)`, `save_entire_history(&Path)`.
- `SendWorker` (Clone): `is_cancelled`, `is_finished`, `join`.
- New `HttpClient` tabs spawn \"repeater-http2-default\" when secure and NetworkConfig HTTP2_DEFAULT is on.

## What the UI layer must do

The Repeater UI crate (crates/tools/repeater) must:

1. Implement ToolModule: name, tab, save/restore of state (convert to and from serde_json Value), and the sink registrations. The \"repeater\" sink calls RepeaterTool::new_tab(svc, req, None) and selects the tab.

2. Forward callbacks through the UI bridge to the UI thread:
   - RepeaterEvent, then RepeaterTool::handle.

3. For Repeater \"Send all in sequence\", provide send_on_ui: a closure that runs on the UI thread and blocks the sequence thread until it returns (invokeAndWait). It should call tool.send(index_of(id)) and return that tab's worker().

4. When send() or send_all_in_parallel returns SendRefused::NoTarget, show the target dialog (TargetDialog::TITLE / NOTE, prefilled from target_dialog()), call apply_target, then send again. InvalidPort follows the Java error path.

5. The UI owns tab-strip state: the \"+\" tab, selection, and close marks, which show only when count() > 1. Rename uses RENAME_PROMPT. The tab context menu comes from tab_menu(i). The tool menu is the first 11 RepeaterTab::SETTINGS_ITEMS, then the Action submenu, then RepeaterTool::MENU_ACTIONS. The custom timeout uses TIMEOUT_CHOICES / TIMEOUT_PROMPT. SAVE_HISTORY uses a file chooser, then save_entire_history.

6. The Settings > Tools > Repeater page is built from RepeaterSettingsPanel::BLOCKS / CHECKS / FOLLOW_* / TIMEOUT_LABEL, with restore(settings, block) behind each block's restore button.

## Deviations from the Java

- Q1 (spec fix): RepeaterTool restore_state keeps the UI-owned "+" tab. The tab counter becomes max(counter, the largest numeric tab title), so new tabs carry on numbering.
- Q3 (spec fix): Cancel is immediate. The tab shows "Failed: cancelled" and the worker's late result is dropped (SendWorker::is_cancelled).
- Models are plain core structs that UI views own (&mut self), and threads report through listener callbacks. The core has no ToolModule impls for these tools; the UI tool crates must implement them.
- RepeaterTool::send_all_in_parallel starts every tab that can be sent and returns (tab id, Err(SendRefused::NoTarget)) for tabs without a target, for the UI to configure afterwards. Java instead showed each target dialog modally inside the loop, before starting the later tabs.
- Repeater send results come back as RepeaterEvent::Sent(Box<SendOutcome>), boxed to satisfy clippy large_enum_variant, and go to RepeaterTool::handle. That logs the exchange to the store and site map even when its tab has closed (unless cancelled), matching Java's still-running SwingWorker.
- The Repeater "+" tab and tab selection belong to the UI. RepeaterTool::count() ignores tabs titled "+".
- Saved state uses serde types or bytes for the UI to turn into serde_json Values: RepeaterTabState {title, host, port, secure, req, resp} with #[serde(default)].
- When a repeater send's thread panics, Debug::error is called with None: a panic payload is not an Error object. The text shown is the send's failure text.

## Open issues

- Q2 kept: RepeaterTool's "Override SNI" flag (TargetDialog.override_sni) is stored but never used, as in Java.
- No Java tests exist for opensuite.repeater.RepeaterTool or RepeaterSettingsPanel. repeater_tool_test.rs is Rust-only.
- repeater_tool_test::an_https_tab_takes_http2_when_the_server_speaks_it installs a NetworkConfig::set_http2_probe stub and deliberately does not reset it, because resetting races with other tests. The stub stays process-wide for that test binary.
- repeater_tool_test::all_tabs_go_in_sequence_or_in_parallel takes about 5 s. Its stand-in UI thread waits out a 2 s idle receive timeout. The test is deterministic, just slow.

## Tests

- Rust-only, repeater_tool_test.rs (16; no Java test exists for RepeaterTool): write_history_separates_exchanges_with_a_rule, settings_come_from_the_tab_then_the_project_then_the_default, the_tab_menu_and_the_custom_timeout, the_target_label_dialog_and_service, a_send_needs_a_target_and_a_port, a_send_shows_the_response_and_is_logged, redirects_followed_are_counted_in_the_status, a_failed_send_shows_the_engine_error_only, cancel_gives_up_at_once_and_drops_the_result, history_is_pushed_navigated_and_listed, tabs_are_numbered_closed_reopened_and_restored, the_state_round_trips_and_the_numbers_carry_on, the_intro_can_be_hidden_for_good, an_https_tab_takes_http2_when_the_server_speaks_it, all_tabs_go_in_sequence_or_in_parallel, a_closed_tab_still_logs_its_send

## Shared changes

- crates/rustsuite-core/src/core/java_text.rs (core group, additive only): new `pub fn java_group_thousands(n: i64) -> String`, for Java %,d. Nothing existing was changed.
