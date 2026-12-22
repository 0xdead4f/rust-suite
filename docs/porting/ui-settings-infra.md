# Port notes: ui-settings-infra

Java files: src/opensuite/ui/Sections.java, src/opensuite/ui/OptionsPage.java, src/opensuite/ui/settings/SettingsPage.java, src/opensuite/ui/settings/KeyedTable.java, src/opensuite/ui/settings/CheckTable.java, src/opensuite/ui/FileChooser.java, src/opensuite/ui/ScopeEditor.java, src/opensuite/ui/ResourcePoolPanel.java, src/opensuite/ui/LibraryDialog.java (view half: pick() picker and write() error dialog; the store half was already in main's core ui/library_dialog.rs from another agent and is reused)

## API

LOGIC (rustsuite-core, everything re-exported from rustsuite_core::ui):
- list_selection: ListSelection (Swing press rules, `press_at` below the rows, Up/Down/select-all `key`), SelectionMode.
- settings_page: Kind {User, Project, Both} with badges(), clear_prefix(&Settings, prefix), number_value, radio_index, combo_index, user_home.
- keyed_table: KeyedRows (parse/serialize, loaded, pasted, move_row, form row), KEYED_DEFAULT_BUTTONS, KEYED_MIN_HEIGHT, choice_match, is_password_column.
- check_table: trait CheckRows { count, name, has, get, set, locked, fixed, move_row }, CHECK_TABLE_* constants, column state and press logic.
- file_chooser: ChooserConfig (JFileChooser state), FileFilter, ChooserEntry, list_folder, accept, empty_text, size_of, root_name, places, PressCounter, APPROVE_OPTION, CANCEL_OPTION, read_all_lines.
- Scope panels: scope_editor (cells, add_url, commit, seed), resource_pool_panel (value, cells, new pool).
- None of this uses GPUI.

VIEWS (rustsuite-ui), all on the UI thread:
- sections: MARGIN, ROW_GAP, gutter(), fill, text, text_above, caption, gap, column, rule, page, page_with_rules, badge(text, on), badges(texts, lit: Option<usize>), section(title, desc) -> Section, with_arrow(id, table, width_at11, height), beside_table(buttons, table).
- options_page: OptionsPage::new(id); section(title, parts) -> usize; section_full(title, description, second: Option<Build>, trailing: Option<Build>, parts) -> usize; sections(), set_second(i, Option<Build>), has_second, set_trailing, has_trailing, set_page_insets, set_min_width, add_section(Build), scroll_to_top(), element(window, cx) -> AnyElement.
- Part (one row of a section): Part::note(text) (a first note becomes the description when none is given), Part::text, Part::toggle(check or radio element), Part::with(|window, cx| element), Part::element(e: Clone, e.g. an Entity), Part::Gap(px), Part::Lift(px), Part::Toggle(Build), Part::Override { .. }.
- Row helpers: field_row(label, field: Build, suffix: Option<&str>) lines its labels up per section; of(e) / build(f) make a Build; indent(e, px); row_element(..).

HOW A TOOL DECLARES A SETTINGS PAGE (`use rustsuite_ui::settings::settings_page::{self as sp, SettingsPage, Kind}; use rustsuite_ui::options_page::{Part, field_row, of};`):
```
let s = ctx.settings(); let mut page = SettingsPage::new("proxy-settings");
let lines = sp::check(&s, "editor.lines", true, "Show line numbers", cx);
let size = sp::number(&s, "editor.size", 13, 4, window, cx).sized(64.);
let theme = sp::combo(&s, "editor.theme", &["light","dark"], "light", window, cx);
let restore: ui::Callback = Rc::new(move |window, cx| { sp::clear_prefix(&s2, "editor."); lines2.set_selected(true); size2.set_text("13", window, cx); });
page.block("Message editor", Kind::User, Some("description"), Some(restore), vec![Part::toggle(lines), field_row("Font size:", of(size), Some("pixels")), field_row("Theme:", of(theme), None)]);
```
- Kind::Both blocks put sp::override_row(&s, key, cx) (returns a Part) among their parts. Its switch lights the "User setting" or "Project setting" badge.
- Radios: let r = sp::radios(&s, key, def, &values, &labels); then Part::Toggle(Rc::new(move |_,_| r.radio(i).into_any_element())). Also radio_group(caption, between, items) and group_rule().
- Paths: let p = sp::path_row(&s, key, def, folder, "Choose file ...", window, cx) (or sp::path(.., width, ..)); then Part::with(move |_, cx| p.row("id", cx)). It opens the FileChooser.
- Layout helpers: sp::line(height, parts), sp::labelled(label, items), sp::strut(w).
- page.restore_mark() before a block shows the restore arrow instead of the gear.
- Show the page with cx.new(|_| page), an Entity<SettingsPage> that implements Render, or page.element(window, cx) through Deref to OptionsPage. page.kinds(), page.block_titles() and page.restore_all(window, cx) are what the Settings window uses.
- Bound handles: BoundCheck { is_selected, set_selected, set_enabled }, BoundText { text, set_text, state, sized }, BoundRadios { selected, select, set_enabled, radio(i), items }, BoundCombo { element }, PathParts { row, button }. They are Clone and RenderOnce. A check and the override switch follow their key; text, number, radios and combo store on every change. Their listeners go away with the last handle.

TABLES:
- settings::keyed_table::KeyedTable::new(id, &settings, key, &cols, height, &buttons, window, cx), with builders .adder(|sink: RowSink, window, cx| ..), .size(w, h), .buttons(width, pitch, gap), .widths(&[..], cx), .hide(col, cx), .choices(col, &values), .on_open(|row, window, cx| ..), then .into_entity(window, cx) -> Entity<KeyedTable> for Part::element. reload(cx) is available.
- settings::check_table::CheckTable::new(rows: Rc<dyn CheckRows>, first, &ticks, &widths_i32), placed with cx.new(..) as Part::element.

OTHER COMPONENTS:
- FileChooser::new() / starting_in(&str) / starting_at(Option<&Path>). It derefs to ChooserConfig, which has JFileChooser's setters and getters: set_dialog_title, set_file_selection_mode, set_file_filter, set_selected_file, selected_file... Also set_accessory(Option<Build>). Show it with .show_open_dialog / .show_save_dialog / .show_dialog(Some(approve)) as (window, cx, |result, &fc, window, cx| ..). file_chooser::read_lines_then(path, window, cx, |view, Result<Vec<String>,String>, window, cx| ..) reads a file off the UI thread.
- scope_editor: ScopeEditor::new(&ctx, &scope, window, cx) or ::with_key(&ctx, &scope, advanced_key, single, window, cx), as an entity; refresh(cx). scope_editor::prefix_dialog(window, cx, include, editing: Option<ScopeRule>, |rule, window, cx| ..).
- resource_pool_panel::ResourcePoolPanel::new(what, window, cx), as an entity; selected(cx) -> Arc<ResourcePool> (registers a new pool), concurrency(cx).
- library_dialog: pick(window, cx, kind, title, |name, window, cx| ..), write(kind, name, text, window, cx) and a re-export of LibraryDialog.

THREADING: core events reach the views through bridge::connect posters: the scope listener, the ResourcePool listener and settings keys followed by bound checks. Every file or store read is spawned on cx.background_executor() and applied in this.update / update_in, with generation counters so stale results are dropped.

## What the UI layer must do

Wiring the UI layer still has to do:
- **SettingsDialog window (the other agent's settings_dialog.rs):** build every Java `extends SettingsPage` pane as `cx.new(|_| SettingsPage)`. Restore defaults finds it by downcasting AnyView to Entity<SettingsPage> and calling restore_all(window, cx). Map SettingsPage::kinds() (rustsuite_core::ui::Kind {User, Project, Both}) onto its own SettingsPageKind pill filter. Use block_titles() for search. Decorate card sections through OptionsPage's index API (sections(), set_second, set_trailing, has_second, has_trailing) instead of JPanel client properties.
- **Tool settings pages** (InterfacePages, NetworkPages, ProjectPages, SuitePages, ToolPages, HotkeysPage) are not built yet. They should use SettingsPage::block plus the sp:: binding helpers, KeyedTable and CheckTable, as in api_summary.
- **Project > Scope:** a ScopeEditor entity over ctx.scope().
- **Intruder:** host ResourcePoolPanel as an entity, and read selected(cx) on OK.
- **FileChooser callers:** each of the 22 Java callers of FileChooser must pass a `done` callback instead of reading a return value. A Swing accessory becomes set_accessory(Some(Build)).
- **Dialogs:** all open in the caller's window, so a caller needs a &mut Window (a view's window, or shell::with_main_window).
- **Async content and the locked screen:** with the screen locked only the first frame draws. Rows that load in the background (LibraryPicker, the FileChooser listing) and the chooser's brand icon (decoded asynchronously) are empty in such screenshots.

## Deviations from the Java

- FileChooser opens its own non-modal GPUI window (900x580, min 640x400, centred on the owner). show_open_dialog, show_save_dialog and show_dialog(approve_text) take a completion callback done(result: i32 APPROVE_OPTION/CANCEL_OPTION, &FileChooser, window, cx) instead of blocking and returning. Reason: GPUI has no nested modal loop and the UI thread must not block (GUIDE 18).
- FileChooser lists, filters and sorts the folder on the background executor, with a generation counter so a stale listing is dropped. The empty card shows no text until the first listing arrives, so 'This folder is empty.' never flashes for a full folder. Java lists synchronously.
- FileChooser: the double-press interval is a fixed 500 ms (there is no AWT desktop property). 'New folder' asks for the name in an in-window input dialog.
- The modal JDialogs (ScopeEditor.prefixDialog, LibraryDialog.pick, KeyedTable's Add/Edit form and confirm questions) are in-window gpui dialogs. They hand the result to a `done` callback; Cancel, Escape and the close box call nothing. prefix_dialog keeps Java's behaviour of staying open with the Info message on a bad prefix.
- File and store IO runs off the UI thread. 'Load ...' in ScopeEditor and KeyedTable reads the lines in the background (file_chooser::read_lines_then, or window.spawn). LibraryPicker reloads and deletes in the background. Java does this synchronously, in the constructor for reload(), so here the table fills one frame later.
- LibraryDialog: the store (dir, names, read, write, rows, kind_label, COLUMNS, SAVE_TITLE) is main's existing core rustsuite_core::ui::LibraryDialog, written by another agent. My earlier duplicate store and its test were dropped. The UI module re-exports it and adds write(), which shows the error dialog, and pick().
- ScopeEditor removes its ctx scope listener when dropped (Java never removes it). ResourcePool has no remove_listener in core, so ResourcePoolPanel's listener stays registered and its bridge poster stops delivering once the view is gone.
- Multi-row selection (Swing MULTIPLE_INTERVAL) exists where Java has it: ScopeEditor rule tables; the FileChooser selects one row at a time. The other tables use DataTable single selection, as Java does.
- OptionsPage and SettingsPage sections are addressed by the index that section()/block() return; set_second, set_trailing, has_second and has_trailing take that index instead of a JPanel. Java's setWheelStep is not ported, since GPUI scrolling has no unit increment. Pages scroll to the top when shown, through scroll_to_top().
- Swing sizes are approximated. JTextArea(6, 50) is 50 x mono 'm' width + 12 by 6 lines x font height + 8. A combo's natural width is the widest item + 36.
- BoundText::set_text stores the key itself, because InputState::set_value does not emit Change.
- KeyedTable.adder takes Fn(RowSink, window, cx) and is asynchronous, so an adder can open a dialog before giving the row, instead of a Supplier<String[]>. Restore actions are ui::Callback (window, cx) instead of Runnable.

## Open issues

- ResourcePool (core) has no remove_listener, so each ResourcePoolPanel leaves one dead listener in ResourcePool's list after it closes. That needs a core API change, which this scope did not own.
- Not visually verified because the screen was locked (only the first frame draws): content that loads asynchronously (FileChooser listing, LibraryPicker rows) and interactive states (hover, the gear popup menu, the 'Show more rows' arrow toggle, the advanced ScopeEditor entry row). Their logic is covered by the core tests.
- Java's SettingsPagesTest (tests/opensuite/ui/SettingsPagesTest.java) belongs to the SettingsDialog scope and is not ported here.
- The settings pages built on this infrastructure are not part of this scope: InterfacePages, NetworkPages, ProjectPages, ProjectExtras, SuitePages, ToolPages, HotkeysPage.

## Tests

- No Java test in tests/rustsuite covers these classes (a grep for FileChooser, KeyedTable, CheckTable, ScopeEditor, ResourcePoolPanel, LibraryDialog, OptionsPage, Sections and SettingsPage finds nothing; SettingsPagesTest belongs to the SettingsDialog scope). These are new Rust tests for the core logic:
- settings_infra_test: keyed_rows_load_pads_short_lines_and_drops_extra_cells, keyed_rows_serialize_ends_each_row_and_flattens_newlines, keyed_rows_tab_inside_a_cell_shifts_the_columns, keyed_rows_blank_paste_and_load_use_the_first_data_column, keyed_rows_move_keeps_within_the_table, keyed_rows_form_row_keeps_locked_cells_and_the_enabled_tick, keyed_rows_store_round_trips_through_settings, keyed_table_form_helpers <- KeyedTable storage format, buttons and form (spec 6)
- settings_infra_test: check_table_widths_grow_a_ninth_per_pixel, check_table_column_state_ignores_fixed_and_missing_cells, check_table_header_press_sets_or_clears_the_column, check_table_row_press_flips_near_the_box_and_selects_elsewhere, check_table_move_refuses_locked_rows <- CheckTable (spec 7)
- settings_infra_test: settings_page_clear_prefix_removes_only_that_prefix, settings_page_binding_rules <- SettingsPage clearPrefix, number, radios and combo rules (spec 5)
- settings_infra_test: list_selection_follows_swing_presses <- Swing ListSelectionModel press rules used by the multi-select tables
- file_chooser_test: size_of_rounds_half_up_with_a_point, root_name_drops_the_trailing_separator, extension_filter_admits_folders_and_listed_extensions, set_file_filter_adds_a_second_choice_to_the_list, titles_and_approve_words_follow_the_mode, start_folder_prefers_the_suggested_files_folder_then_the_given_one, set_selected_file_moves_the_current_directory_to_its_folder, listing_sorts_folders_first_then_by_column, list_folder_filters_hidden_kinds_and_narrowing_text, accept_follows_the_typed_name, accept_expands_a_leading_tilde, java_file_normalises_separators, type_ahead_wraps_after_the_selection, two_presses_on_one_row_open_it, places_list_home_its_folders_the_last_folder_and_the_roots, steps_run_from_the_root_down, new_folder_is_made_once <- FileChooser (spec 33)
- scope_panels_test: prefix_table_cells_describe_the_rule, prefix_dialog_titles_and_answers, add_url_enables_a_prefix_already_listed, commit_keeps_untouched_patterns_and_drops_the_prefix, seeding_from_a_prefix_writes_the_equivalent_regexes <- ScopeEditor (spec 15)
- scope_panels_test: resource_pool_panel_values_cells_and_new_pools <- ResourcePoolPanel value(), cells and selected() (spec 20)

## Shared changes

- crates/rustsuite-core/src/ui/mod.rs: appended `pub mod X;` + `pub use X::*;` for list_selection, settings_page, keyed_table, check_table, file_chooser, scope_editor, resource_pool_panel. library_dialog was already there from another agent and is unchanged.
- crates/rustsuite-ui/src/lib.rs: added `pub mod` file_chooser, library_dialog, options_page, resource_pool_panel, scope_editor, sections, settings, kept alphabetical in the existing block.
- No Cargo.toml or Cargo.lock changes, no new dependencies, no core-group fixes.
