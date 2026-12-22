# Port notes: ui-intr-a

Java files: src/opensuite/intruder/PositionsPanel.java (with the attack-window variant, spec 9.6), TargetPanel.java, PayloadsPanel.java, PayloadSet.java (the panel), the panels of the twelve generators (SimpleListGenerator, RuntimeFileGenerator, NumbersGenerator, DatesGenerator, BruteForcerGenerator, NullPayloadsGenerator, CharacterSubstitutionGenerator, CaseSubstitutionGenerator, CustomIteratorGenerator, CharacterBlocksGenerator, CharacterFrobberGenerator, BitFlipperGenerator), PayloadProcessor.java (the panel and RuleDialog), ExpressionList.java, OptionsPanel.java (the pane). Test: tests/opensuite/intruder/IntruderOptionsTest.java (the UI half). Spec 4, 5, 6.4, 6.6, 8, 9, 10, 11, 20.

Not here: IntruderTool and its `AttackTab` (payloads intro, side dock, start attack, `pub fn tool`), ResultsWindow, AttackFilterDialog, AttackConfigDialog, IntruderSettingsPanel. The models these views edit were already in `rustsuite_core::intruder`.

## API

### Crate `rustsuite-intruder` (`crates/tools/intruder`)

Every view is a GPUI entity made with `cx.new(|cx| View::new(.., window, cx))`. A view whose configuration changes emits `rustsuite_intruder::Changed` (Java `fire()` / `onChange.run()`); subscribe with `cx.subscribe(&view, |_, _, _: &Changed, cx| ..)` or `cx.subscribe_in`.

PositionsPanel (positions_panel.rs), the Positions view:
- `DEFAULT_REQUEST` (five positions).
- `new(window, cx)`.
- Wiring: `set_start_action(f)`, `hide_start(cx)` (the attack window's variant, spec 9.6), `set_target_row(view)` (the TargetPanel goes under the attack type), `set_append_placement(f)` (Auto § appends when `f()` is true).
- Request and markers: `set_request(svc, req, window, cx)` (text replaced, then Auto §), `marked_text(cx)`, `set_marked_text(Option<&str>, window, cx)`, `position_count(cx)`, `clear_positions(window, cx)`.
- Attack type: `attack_type()`, `set_attack_type(Option<AttackType>, window, cx)`.
- Emits Changed when the text changes (positions recounted) and when the attack type changes.

TargetPanel (target_panel.rs), the target row:
- `new`, `lock(cx)`, `text(cx)`, `set_text(Option<&str>, window, cx)`, `set(Option<&HttpService>, window, cx)`.
- `set_update_host_header(on, cx)`, `update_host_header()`, `service(cx) -> HttpService`.

PayloadsPanel (payloads_panel.rs), the Payloads pane:
- `MAX_SETS` (8). `new(window, cx)`.
- `set_attack(AttackType, positions, window, cx)`: the number of sets and the chooser rebuilt.
- `select_set(index, window, cx)`.
- `active_sets() -> Vec<Entity<PayloadSet>>` (the sets the attack draws from).
- `capture(cx) -> BTreeMap<String, String>` and `apply(&map, window, cx)` (call `set_attack` first).

PayloadSet (payload_set.rs), one set's panel:
- `new(index, window, cx)`.
- `model() -> Arc<Mutex<rustsuite_core::intruder::PayloadSet>>` (the parking_lot mutex the panels share).
- `count()`, `payloads(base)`, `materialise(base)` (the payloads and `originals(base)` from one generation), `uses_base()`, `set_base(Vec<String>)`.
- `capture(prefix, &mut map)`, `apply(prefix, &map, window, cx)`.
- Emits Changed when its type or any generator or rule changes.

generators.rs:
- One view per generator (`SimpleListGenerator`, …, `BitFlipperGenerator`), each emitting Changed. `PayloadSet` makes them; they are not made on their own.
- `labels()`: the type combo's labels.
- `set_custom_lists(f)`: where "Add from list..." looks for custom lists (`f() -> Option<PathBuf>`, asked each time the menu opens).

PayloadProcessor (payload_processor.rs):
- `PayloadProcessor::new(set, window, cx)` (PayloadSet makes it).
- `show_rule_dialog(existing: Option<&Rule>, window, cx, on_ok)`: RuleDialog as an in-window dialog. `on_ok(rule, window, cx)` runs when OK is chosen with a rule type; Cancel or Escape runs nothing.

ExpressionList (expression_list.rs): `new(&[&str], window, cx)`, `items(cx)`, `set(Vec<String>, cx)`, `add(&str, cx)`. Emits Changed.

OptionsPanel (options_panel.rs), the attack Settings pane:
- `new(window, cx)`.
- `apply_defaults(&Settings, cx)`.
- What an attack is started with: `follow_redirects()`, `prefers_http2(Option<&Settings>)`, `engine_options()`, `response_grep()`, `grep_expressions()`.
- `capture() -> BTreeMap` and `apply(&map, window, cx)`.
- `edit_extract(Option<usize>, window, cx)`: "Define extract grep item" for a new rule or for row n.

### Core: `rustsuite_core::intruder::panels` (new, glob re-exported)

The rules behind the views:
- `target_service(url)`, `strip_markers`, `position_count`, `marked_ranges`, `auto_place(text, append)`.
- `custom_lists(dir)`, `describe_extract`, `extract_row`.
- The attack configuration: `Config::{Out, In}` with `text`, `flag`, `number` and `list`; `payload_set_config(set, c, prefix)`; `options_config(o, c)`.

Other core changes: `OptionsPanel::extract_limit()`, and `payload_generator::read_file_lines` and `split_lines` are now `pub`.

### rustsuite-ui

`SearchBar::on_settings_menu(items)`: the cog opens a menu beneath itself (PositionsPanel's "Wrap lines" / "Clear payload positions"). Type `SettingsMenu` is re-exported from `message_editor`.

## Wiring (for IntruderTool)

These calls follow `IntruderTool.AttackTab` and `startAttack`.

On start:
- Call `generators::set_custom_lists(|| ..)`. It returns the Settings > Tools > Intruder lists directory when LISTS is "custom", else `None`.

When an attack tab is built:
- Make TargetPanel, PositionsPanel, PayloadsPanel, OptionsPanel and the ResourcePoolPanel ("attack").
- `positions.set_target_row(target)` and `positions.set_start_action(start)`.
- `positions.set_append_placement(|| settings AUTO_PLACE == "append")`.
- `options.apply_defaults(settings, cx)`.
- Subscribe to the positions' `Changed`. On each change, call `payloads.set_attack(positions.attack_type(), positions.position_count(cx), window, cx)`, then show the payloads pane or its intro. Make the same call once after building: nothing is emitted while PositionsPanel is made.

When an attack starts:
- Payload sets: `payloads.active_sets()`. Each set gives `materialise(base)` (payloads and originals), `uses_base()` and `set_base(..)`.
- Target: `target.service(cx)` and `target.update_host_header()`.
- Settings: `options.engine_options()`, `response_grep()`, `follow_redirects()` and `prefers_http2(Some(project settings))`.

Saving and restoring the configuration:
- `config()` is "attackType", then `payloads.capture(cx)` under "payloads/", the pool under "pool/", and `options.capture()` under "settings/".
- `applyConfig` restores in this order:
  1. `positions.set_attack_type(..)`.
  2. `payloads.set_attack(..)`.
  3. `payloads.apply(the "payloads/" sub-map)`.
  4. `options.apply(the "settings/" sub-map)`.

The attack window (spec 15.8) makes a second PositionsPanel with `target.lock(cx)` and `positions.hide_start(cx)`.

## Deviations

Configuration and selection:
- The configuration keys are this port's own, not Java FormState's. Spec 23.22 allows its own scheme if save and restore stay consistent. It round-trips, and the tests check this.
- Tables select one row. Java's extract Remove handled several.
- The PayloadsPanel "start attack" button and its `setStartAction` are not ported: Java never showed them.

Dialogs:
- RuleDialog and the extract editor are in-window dialogs with a completion callback, not modal windows.
- RuleDialog is 600+40g wide and at least 230+20g tall (Java fixed 300+20g).
- Enter on a focused combo opens its menu. In Java, Enter pressed the default button.

Rendering:
- Italic placeholders are drawn upright.
- Java's 25px wheel step (setWheelStep) is not ported: GPUI scrolls by the platform's step.
- Column widths are measured by a canvas pass.
- The editor's margin is the wrapper's padding.
- The Target tick's icon gap is 4 (Java 9).
- Character substitution cells are always-editable inputs.

Behaviour:
- "Add from list..." is a trigger whose menu is rebuilt each time it opens.
- The Numbers radios emit Changed.
- The runtime-file error text comes from the io error kind.
- A position counts as one line if it has no line break.
- Search folds case per character.
- Length counts UTF-16 units, as Java does.

Code shape:
- OptionsPanel keeps its model in `Rc<RefCell<..>>`, because OptionsPage builders run during render.
- `edit_extract` is public (Java private) so that the tool can open it.

## Open issues

- IntruderTool, AttackTab (EmptyState intro, side dock, resource pool), `pub fn tool`, ResultsWindow, AttackFilterDialog, AttackConfigDialog and IntruderSettingsPanel are left to the next scope.
- Test-only caveat: `test_support::texts` does not record Select titles, `ui::section` titles or Dialog titles. The tests check other recorded text instead.

## Tests

`cargo test -p rustsuite-intruder` runs 19 tests.

positions_panel_test:
- the_default_request_has_five_positions
- clear_takes_out_every_marker
- add_puts_an_empty_position_at_the_caret
- auto_marks_each_url_cookie_and_body_parameter
- the_attack_type_is_announced_when_it_changes

payloads_panel_test:
- the_sets_follow_the_attack_type_and_positions
- the_counts_are_the_set_on_screens
- a_configuration_round_trips

generators_test:
- an_item_typed_into_the_simple_list_is_a_payload
- the_numbers_panel_edits_its_range
- case_substitution_follows_its_ticks

rule_dialog_test:
- ok_waits_for_a_rule_type
- an_edited_rule_keeps_its_place
- the_enabled_title_switches_every_rule
- up_down_and_remove_work_on_the_selected_rule

intruder_options_test (the UI half of IntruderOptionsTest):
- a_new_attack_has_the_reference_defaults: engine defaults, grep list, redirections, reuse and auto-pause.
- the_http2_preference_is_the_projects_unless_overridden
- every_section_is_there_in_order
- the_controls_change_the_settings_and_a_configuration_puts_them_back

Core, `cargo test -p rustsuite-core --test intruder_panels_test`, 7 tests:
- target URL
- markers
- auto-place, replace and append
- custom lists
- extract rows
- the payload-set configuration round trip
- the settings configuration round trip

## Visual check

What was captured and checked against the spec:
- Light and dark themes, plus 760 px and 520 px wide windows.
- Every one of the twelve generator panels: labels, defaults and counts (Dates 366, Brute forcer 47988, Null 100, Character blocks 10).
- The processor table with the Enabled header tick, and the encoding row.
- Every Settings section in order with its marks, defaults and enabled states.
- RuleDialog empty and per type (Match/replace, Encode).
- The extract editor.

Known differences:
- When the tab is narrower than strip + 455 + 420 px (about 906 px), the dock starts closed (SideDock's room rule). This is how the 760 px capture shows.
- Settings in the 455 px dock is 500 px wide (min width) and scrolls sideways, as Java does.
