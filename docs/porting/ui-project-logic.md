# Port notes: ui-project-logic

Java files: src/opensuite/ui/StateIO.java (all of it: v7 single-file project, cheap saves, atomic temp-file move, compaction, autosave, async open, trust rules, refusal of Java-serialized/v6 files), src/opensuite/ui/RecentProjects.java, src/opensuite/ui/AutoBackup.java, src/opensuite/ui/Restart.java, src/opensuite/ui/ExitPrompt.java (texts and question; overlay painting left to the view), src/opensuite/ui/FormState.java (Swing walk replaced by the FormComponent trait), src/opensuite/ui/Hotkeys.java (actions, bindings, parsing, dispatch), src/opensuite/ui/HelpActions.java (diagnostics, browser health, clean from computer), src/opensuite/ui/ProjectSizeDialog.java (the report: rows, cells, human sizes, note), src/opensuite/ui/Main.java (launch logic: before_ui, context, after_frame, project argument, startup dialog choices, window size), src/opensuite/ui/LibraryDialog.java (the store and the table rows), src/opensuite/ui/SettingsDialog.java (pure part: pages, categories, tree/filter, restore defaults, save/load, sizes), java.util.Properties store/load semantics (as ui::JavaProperties, used by FormState and SettingsDialog)

## API

All of this is glob-re-exported from `rustsuite_core::ui`.

**StateIO** (state_io.rs) — the v7 single-file project `.rsuite` (OLD_EXT `.otrap`).
- Consts: EXT, OLD_EXT, INSTALL_ID="suite.installId", ALWAYS_TRUST="startup.trustProjects", OVERRIDABLE=["auth.","upstream.","socks.","tls.client."].
- Titles and texts: SAVE_TITLE, RESTORE_TITLE, OVERWRITE_QUESTION, CONFIRM_TITLE, ERROR_TITLE, OPENING_TITLE.
- Names and files: is_project_name(&str), default_project_file_name(), with_extension(&Path), save_dialog_file(ctx), save_chosen(ctx,&Path)->Result<PathBuf,String>.
- Texts: restored(ctx,n,&Path)->String, error_text(&io::Error), reading_text(&Path).
- Saving: autosave(&Arc<SuiteContext>, Option<OnSaved>) where OnSaved=Box<dyn FnOnce(u64)+Send>, save_before_restart(ctx)->io::Result<()>, save(ctx,&Path), save_with(ctx,&Path,Option<&SaveOptions>), save_or_bind, bind_new, session_state_bytes, write_all_to(ctx,&Arc<ProjectStore>,&SaveOptions).
- Opening: restore(ctx,&Path)->io::Result<usize>, open_v7, restore_v6 (refuses), restore_async(&Arc<SuiteContext>,&Path, done: FnOnce(io::Result<usize>)+Send)->io::Result<JoinHandle>.
- Trust: install_id(&Settings), trust_once(Option<&Path>), trusted(ctx, saved), harmless(saved), project_settings(all), apply_session_state(ctx,&[u8]).
- SaveOptions::from_settings(ctx).

**RecentProjects**
- store(), load()/load_from(&Path)->Vec<RecentProjectsEntry>, record(Option<&str>,Option<&Path>)/record_in, escape, unescape, base_name. The list keeps at most 20 entries.

**AutoBackup**
- Settings keys: AUTO="backup.auto", MINUTES="backup.minutes", IN_SCOPE="backup.inScopeOnly", PROGRESS="backup.progress", DELETE_ON_EXIT="backup.deleteOnExit". PROGRESS_TITLE.
- file_for(&Path) (adds .bak), start(&Arc<SuiteContext>) (thread 'auto-backup', 20 s tick), due(&Settings,on_disk,last,now), set_progress_window(Option<ProgressWindow>) where ProgressWindow=Arc<dyn Fn(&str,&str)->Box<dyn FnOnce()+Send>+Send+Sync>, back_up(ctx)->io::Result<Option<PathBuf>>, on_clean_exit(ctx).

**ExitPrompt and Restart**
- ExitPrompt: risk(unsaved)->String; exit_question(&str)->ExitQuestion; CANCEL, SCRIM_ALPHA=110.
- Restart: cost(change,temporary,has_contents), arguments(&[String],Option<&Path>), arguments_for(ctx), question(ctx,change)->ExitQuestion, go(ctx, apply) (saves first).

**JavaProperties** (java_properties.rs)
- new, set_property, get_property, put_all, string_property_names, size, store(Option<&str>)->String, load(&str)->io::Result<Self>.

**Hotkeys**
- ACTIONS: &[HotkeysAction] (each with name/category/default binding); CAPTURING.
- Bindings: editing(name), key(a), binding(Option<&Settings>,a), binding_of(s,name), key_stroke(&str)->Option<KeyStroke> (KeyStroke::SHIFT/CTRL/META/ALT... masks), bound(s,binding)->Option<&'static HotkeysAction>.
- Keys: text(&KeyPress)->Option<String>, key_name(code), key_code(gpui_key)->Option<i32>, VK_UNDEFINED.
- Dispatch: perform(a, Option<&dyn HotkeyFocus>, Option<&dyn HotkeyFrame>)->bool; find(&[HotkeyMenuItem], name). HotkeyMenuItem::item(text, Fn()) / ::menu(text, items).
- Traits: HotkeyFocus {run_editor_action, menus, window_menu_bar, in_main_frame}; HotkeyFrame {menu_bar, select_tool(tool, sub)->bool, to_front, open_settings}.

**HelpActions**
- Titles: DIAGNOSTICS_TITLE, BROWSER_HEALTH_TITLE, CLEAN_TITLE, CLEAN_DONE.
- Diagnostics: SystemFacts::current(headless, screen, browser_found); diagnostics(&SystemFacts)->String.
- Browser health: browser_health(binary:Option<&str>, listener_running, ca_ready)->Vec<HelpActionsCheck>.
- Clean: delete_tree(Option<&Path>)->io::Result<usize>, clean_home(), clean_prompt(&Path), clean_confirmed(Option<&str>), clean_from_computer(ctx,&Path)->Result<(),String>.

**ProjectSizeDialog**
- TITLE, COLUMNS, WIDTHS; rows(ctx)->Vec<ProjectSizeRow> (with total()), human(i64), cells(&row)->[String;5], note(ctx,&rows).

**Main**
- VERSION, NEW_PROJECT_TITLE; title(), launch_args()/set_launch_args().
- Startup: before_ui(args), home(), create_context(&Path)->Arc<SuiteContext> (disk stores), after_frame(&Arc<SuiteContext>,&Path) (AutoBackup::start).
- Window: window_size(w,h)->(w,h,maximised).
- Projects: startup_defaults(&Settings)->trust, project_arg(args)->Option<PathBuf>, started(ctx), create_chosen(ctx,&Path,name)->Result<(),String>, open_chosen(ctx,&Path,name,trust,done).
- failure_text(&dyn Display).

**LibraryDialog**
- COLUMNS, BUILT_IN, CUSTOM, SAVE_TITLE; dir(kind), names(kind), read(kind,name), write(kind,name,text)->Result<(),String>, rows(kind,custom,query)->Vec<[String;4]>, kind_label(kind). Each has an `_in(dir, ...)` variant.

**SettingsDialog**
- TITLE, MANAGE, PAGES[19] (SettingsDialogPage {name, section, kinds, category...}; path()).
- Navigation: not_registered(cat), path_for(Option<&str>), go_path.
- Tree: build_every_page(FnMut(&page)->Result<bool,String>)->Vec<String> (failures), matches_kind, tree(query, Option<SettingsPageKind>, built)->Vec<SettingsTreeNode>, section_badge, SECTION_GEAR_TIP.
- Defaults: restore_defaults(built:(path,Option<&dyn Fn()>), prefixes)->String.
- Files: suggested_file(kind), save(ctx,&Path,kind), load(ctx,&Path)->Result<String,String>.
- Sizes: left_width(font_growth), window_size(sw,sh,font_growth).

**Threading.** Every done/on_saved callback runs on the worker thread that produced it, never on the UI thread. The worker threads are 'project-autosave', 'project-restore' and 'auto-backup'.

## What the UI layer must do

The UI crate (GPUI) must still build these views over the logic.

**Views to build**
1. **Settings window**
   - Tree from SettingsDialog::tree, with the search box and the kind pills, a breadcrumb, section badges and the gear tip.
   - Every real page in SettingsDialog::PAGES; build_every_page must succeed for each (this is the Java SettingsPagesTest panes).
   - The 'Manage global settings' menu: save and load through SettingsDialog::save/load, and restore defaults through restore_defaults with each built page's restore closure. Show the returned text in a 'Restore defaults' box.
   - The sizes from left_width/window_size.
2. **Startup project dialog**
   - Temporary, new or open, with defaults from Main::startup_defaults.
   - Then Main::create_chosen (error box titled NEW_PROJECT_TITLE) or Main::open_chosen (progress window titled StateIO::OPENING_TITLE with reading_text; on failure, error_text in a box titled ERROR_TITLE), then Main::started.
3. **Save/Open choosers**
   - Use StateIO::save_dialog_file and save_chosen.
   - The overwrite question (OVERWRITE_QUESTION / CONFIRM_TITLE) and the SAVE_TITLE / RESTORE_TITLE error boxes.
   - Open through restore_async, with the same progress window.
4. **Exit and restart**
   - ExitPrompt overlay: a scrim with alpha SCRIM_ALPHA and the ExitQuestion buttons.
   - Restart question from Restart::question. To restart, call StateIO::save_before_restart, then relaunch std::env::current_exe() with Restart::arguments_for(ctx).
5. **Help dialogs**
   - Diagnostics: text from HelpActions::diagnostics(SystemFacts::current(..)), with the options 'Copy to clipboard' / 'Close'.
   - Browser health: a table of the browser_health checks.
   - Clean from computer: prompt, typed confirmation through clean_confirmed, then clean_from_computer, then the CLEAN_DONE box and exit.
6. **Smaller dialogs and panels**
   - Project size dialog (rows/cells/note).
   - LibraryDialog chooser: the Built-in / Custom chips, Search, a table from rows(), Select / Close, double click chooses.
7. **Main window**
   - Size from Main::window_size.
   - Status bar after a save: 'Project saved at HH:MM:SS, <size> on disk'.

**Hooks the UI must implement**
- HotkeyFocus for the focused element and HotkeyFrame for the main window. Map GPUI keystrokes through Hotkeys::key_code into a KeyPress, then use Hotkeys::text, Hotkeys::bound and Hotkeys::perform. Bind both ctrl and cmd on macOS. Honour the CAPTURING flag while the key-capture field of the settings page is active.
- AutoBackup::set_progress_window, when backup.progress should show a window.

**Wiring at start**
1. Main::set_launch_args happens inside before_ui. Then build the window.
2. Main::create_context(Main::home()).
3. Main::after_frame(ctx, home), which starts AutoBackup.
4. If Main::project_arg finds a project, call create_chosen or open_chosen with it; otherwise show the startup dialog.
5. On a clean exit, call AutoBackup::on_clean_exit. Call StateIO::autosave from the UI's save timer, or on demand.

**Threading**
- Every callback (autosave on_saved, restore_async / open_* done) arrives off the UI thread; hop to the UI thread before touching views.
- Tools restore their state on the 'project-restore' thread, so views must refresh from the models afterwards.

## Deviations from the Java

- v6 zip projects and Java-serialized records (0xACED) are refused with StateIO's JAVA_RECORD message (InvalidClass) and the file is left untouched. There is no in-place migration because Rust cannot read Java serialization. A file that is neither a zip nor a store gives 'Input file is not in correct format'. Java's 'saved by a later version' alert and its 'could not migrate' log line can no longer be reached. `restore_v6` keeps its name but only refuses.
- Records are JSON read into fixed types, standing in for the ObjectInputFilter allowlist. A record over its bounds is InvalidClass ('filter status: REJECTED'). A record of another type is a plain decode error, not InvalidClass.
- Spec fix [Hotkeys]: 'Go to <Tool>' matches tools without case, also selects the inner tab after ' > ', and returns false (key not consumed, window not brought to front) when no tab matched.
- Spec fix [Hotkeys]: for a focus inside the main frame, the frame's menu model (HotkeyFrame::menu_bar) is searched first, wherever the menus are drawn (Java's getJMenuBar() was null while they sat in the title bar), then the window's menu bar.
- Spec fix [Hotkeys]: menus are built when asked (HotkeyMenuSupplier / menu_bar()), so items and their enable states are current.
- Hotkeys::key_stroke returns None for a binding made only of '+' signs; Java threw.
- Spec fix [HelpActions]: clean_from_computer removes every key in the settings store, and does so before deleting ~/.rustsuite. Java removed only the keys in its snapshot, and only after deleting the folder. clean_confirmed uses Java String.trim() semantics (chars <= ' ').
- Diagnostics say 'Rust: debug|release build' and runtime 'native' instead of JVM facts; memory figures come from sysinfo.
- Main::before_ui never relaunches for a memory limit or a UI scale, because the scale is always applied in-process (the theme reads it as its font size).
- Swing is replaced by traits, hooks and callbacks: HotkeyFocus / HotkeyFrame / HotkeyMenuItem (Hotkeys), the ProgressWindow hook (AutoBackup), done callbacks (restore_async, open_chosen, start_run) and builder closures (SettingsDialog::build_every_page / tree). Dialog texts and titles are public consts, or Strings returned for the view to show.
- JavaProperties keeps insertion order (Java's Hashtable order is unspecified). JavaProperties::store writes the date line with a numeric zone offset where Java wrote the zone's abbreviation.
- ProjectSizeDialog::human always uses '.' as the decimal separator; Java used the default locale. java_fixed reproduces Java's %.Nf HALF_UP rounding.
- Status bar text after a save is always 'Project saved at HH:MM:SS, <size> on disk' (spec fix: always HH:MM:SS).
- Threading: autosave runs on the thread 'project-autosave' and on_saved is called there. restore_async runs on 'project-restore' and done is called there. Tools restore their state on the restoring thread. The automatic backup ticks every 20 s on 'auto-backup'.
- Testability: `_in` / `_from` variants take explicit directories or files (RecentProjects::load_from/record_in, LibraryDialog::*_in).
- Test-side differences: fake tools stand in for target/intruder/repeater states; v6 test parts assert refusal; an over-deep JSON stands in for ResourcePool in the deserialization-reject test; Swing components are faked through the traits; trailing closeStore calls the Java tests did not need are dropped (close_store waits up to 1 s each); every test binary serializes its tests with a static Mutex and Settings::in_memory(), because settings, the LogEntry counter and the StateIO statics are process-wide; the trust test calls HttpClient::set_gate(None).

## Open issues

- ProjectSlimTest and ProjectFileTest use fake tool states. The real target, intruder and repeater ToolState round-trips through StateIO are untested until those packages are ported.
- SettingsPagesTest (every_page_in_the_tree_builds, a_page_is_built_fresh_each_time_it_is_shown) runs against builder closures. The UI crate must build every real page listed in SettingsDialog::PAGES and run build_every_page against them.
- v6 (.otrap zip) and Java-serialized projects are refused, not migrated. This is deliberate: Rust has no Java deserializer. It needs an external converter if old projects matter.
- MessageStore/WebSocketStore::close_store waits up to 1 s (the core writer thread uses recv_timeout(1s)). This slows saves that close stores and tests that reopen. It is a core-group issue, so I left it unchanged.
- Known small differences: JavaProperties::store writes a numeric zone offset on the date line, and ProjectSizeDialog::human always uses '.' as the decimal separator (Java followed the locale).

## Tests

- auto_backup_test::a_backup_is_due_only_for_a_disk_project_when_switched_on_after_the_interval <- AutoBackupTest
- auto_backup_test::the_backup_sits_beside_the_project_with_bak_added <- AutoBackupTest
- exit_prompt_test::nothing_to_lose_no_question <- ExitPromptTest
- exit_prompt_test::what_would_be_lost_is_said <- ExitPromptTest
- restart_test::the_question_says_what_the_restart_costs <- RestartTest
- restart_test::the_project_in_a_file_is_handed_to_the_next_start <- RestartTest
- restart_test::only_the_applications_own_arguments_are_replaced <- RestartTest
- recent_projects_test::escaping_a_field_and_reading_it_back_gives_the_same_text <- RecentProjectsTest
- recent_projects_test::projects_whose_paths_hold_a_tab_and_a_newline_come_back_from_the_list <- RecentProjectsTest (unix only)
- help_actions_test::diagnostics_name_the_build_the_runtime_and_the_memory_and_nothing_about_the_user <- HelpActionsTest
- help_actions_test::the_browser_check_fails_what_is_missing_and_passes_what_is_there <- HelpActionsTest
- help_actions_test::cleaning_removes_the_folder_and_everything_in_it_and_only_that <- HelpActionsTest
- project_trust_test::an_untrusted_file_brings_only_what_describes_the_project <- ProjectTrustTest
- project_trust_test::a_file_is_trusted_when_saved_here_when_trust_is_the_default_or_when_the_owner_says_so <- ProjectTrustTest
- project_trust_test::a_block_travels_with_the_project_only_while_its_override_switch_is_on <- ProjectTrustTest
- hotkeys_test::a_key_press_is_named_as_the_settings_page_shows_it <- HotkeysTest
- hotkeys_test::every_default_binding_is_a_keystroke_and_no_two_actions_share_one <- HotkeysTest
- hotkeys_test::a_rebound_action_answers_to_its_new_key_and_not_its_old_one <- HotkeysTest
- hotkeys_test::an_action_is_carried_out_by_the_menu_item_of_its_name_wherever_the_focus_is_inside <- HotkeysTest
- hotkeys_test::a_text_field_carries_out_the_editing_actions_itself <- HotkeysTest
- settings_pages_test::every_page_in_the_tree_builds <- SettingsPagesTest
- settings_pages_test::a_page_is_built_fresh_each_time_it_is_shown <- SettingsPagesTest
- project_slim_test::a_body_cap_cuts_large_responses_and_marks_them <- ProjectSlimTest
- project_slim_test::a_saved_copy_can_keep_in_scope_items_only_some_tools <- ProjectSlimTest
- project_file_test::a_bound_session_records_to_the_file_and_reopens_with_everything <- ProjectFileTest
- project_file_test::another_projects_history_is_read_for_a_comparison_and_a_site_map_deletion_is_kept <- ProjectFileTest (comparison part dropped)
- project_file_test::an_update_and_a_remove_survive_a_reopen <- ProjectFileTest
- project_file_test::websocket_frames_round_trip_through_a_save_and_reopen <- ProjectFileTest
- project_file_test::an_old_format_project_is_refused_with_a_clear_message_and_left_as_it_was <- ProjectFileTest 'an old-format project migrates to the single file on open' (refusal instead of migration)
- project_file_test::a_torn_tail_from_a_crash_is_dropped_the_rest_of_the_project_opens <- ProjectFileTest
- project_file_test::all_session_state_types_round_trip_through_the_object_input_filter <- ProjectFileTest
- project_file_test::project_deserialization_rejects_what_a_project_file_may_not_hold <- ProjectFileTest 'project deserialization rejects non-allowlisted classes'
- EXTRA help_actions_test::the_wipe_is_confirmed_by_typing_the_word
- EXTRA help_actions_test::cleaning_from_the_computer_removes_every_setting_and_the_folder
- EXTRA project_trust_test::trusting_a_file_once_covers_only_the_next_open_of_it
- EXTRA hotkeys_test::a_binding_parses_to_the_keystroke_java_gave_it
- EXTRA hotkeys_test::a_menu_item_matches_without_case_or_ellipsis_and_a_submenu_never_does
- EXTRA hotkeys_test::a_go_to_action_selects_the_tool_and_its_inner_tab_and_takes_the_key_only_when_one_matched
- EXTRA hotkeys_test::a_hotkey_reaches_the_main_menu_wherever_it_is_drawn
- EXTRA settings_pages_test::a_page_that_fails_is_named_with_what_went_wrong
- EXTRA settings_pages_test::a_legacy_category_lands_on_its_page
- EXTRA settings_pages_test::the_search_and_the_pills_narrow_the_tree
- EXTRA settings_pages_test::the_window_says_what_it_restored_and_grows_with_the_font
- EXTRA project_slim_test::the_sessions_own_project_is_written_as_its_settings_ask
- EXTRA ui_project_logic_test::properties_are_written_with_javas_escapes_and_read_back_whole
- EXTRA ui_project_logic_test::properties_are_read_as_java_reads_them
- EXTRA ui_project_logic_test::sizes_read_as_java_formats_them
- EXTRA ui_project_logic_test::the_size_report_breaks_the_session_down_by_tool
- EXTRA ui_project_logic_test::the_library_keeps_items_as_text_files_under_safe_names
- EXTRA ui_project_logic_test::the_launch_arguments_name_the_project_and_the_window_fits_the_screen
- EXTRA ui_project_logic_test::saving_under_a_chosen_name_adds_the_extension_and_binds_the_session
- EXTRA ui_project_logic_test::autosave_writes_a_bound_project_only_when_something_changed
- EXTRA ui_project_logic_test::the_automatic_backup_sits_beside_the_project_and_goes_on_a_clean_exit_when_asked
- EXTRA ui_project_logic_test::a_project_opens_in_the_background_and_says_how_many_items
- EXTRA ui_project_logic_test::settings_are_saved_to_and_loaded_from_a_properties_file

## Shared changes

- crates/rustsuite-core/src/ui/mod.rs: a targeted insert of 13 `pub mod X; pub use X::*;` pairs right after `pub use unbuilt::*;`, in this order: java_properties, form_state, recent_projects, state_io, hotkeys, help_actions, auto_backup, exit_prompt, restart, main, project_size_dialog, library_dialog, settings_dialog. The ui-editor-logic agent's lines (pretty_print to hex_view) are kept unchanged. There are no name collisions with its exports.
- No Cargo.toml changes: crc32fast, chrono, sysinfo, parking_lot and the others were already dependencies.
- No core-group file changes and no GPUI in core. API.md was left alone; it is the core group's file.
