# Port notes: ui-editor-logic

Java files: src/opensuite/ui/MessageEditor.java (every non-Swing part: view model, lazy Pretty/Raw fill and write-back, charset, syntax colouring, footer search, hover decode, Inspector data, dock decisions, rewrites, buildMenu as a headless menu model + perform), src/opensuite/ui/PrettyPrint.java, src/opensuite/ui/Convert.java, src/opensuite/ui/EditorKeys.java (bindings, undo limit, deleteLine), src/opensuite/ui/MessageActions.java (curl, linksIn/resolve, request-in-browser, response real URL, addToSiteMap, dialog texts; platform calls left to UI), src/opensuite/ui/SearchWindow.java (search logic, options, row text, count label, dynamic-update rule), src/opensuite/ui/HexView.java (table model), src/opensuite/ui/LineGutter.java (numbering and width rule), mirrored (not owned): InterfacePages statics REQUEST_VIEWS/RESPONSE_VIEWS/INSPECTOR_WIDGETS/ordered/viewKey/inspectorKey/viewShownByDefault as MessageEditorModel associated items

## API

All in `rustsuite_core::ui` (glob re-exported). Plain data; no threads, no listeners. Text offsets are UTF-8 byte offsets.

MessageEditorModel (message_editor.rs), one per editor; GPUI owns it in an Entity.
- Consts: REQUEST=1, RESPONSE=2, MAX_DECORATE_CHARS=512K, MAX_DISPLAY_LINE_CHARS=8192, INSPECTOR_AUTO_OPEN_WIDTH=820.
- Dialog texts: HELP_*, READ_ONLY_*, NOT_A_URL_*, SEARCH_TIP, SEARCH_OPTIONS [(label, settings key)].
- InterfacePages mirrors: REQUEST_VIEWS, RESPONSE_VIEWS, INSPECTOR_WIDGETS, ordered_names, view_key, inspector_key, view_shown_by_default.
- Construction and message: new(ctx: Option<Arc<SuiteContext>>, flags, editable); title(); flags(); editable(); context(); set_context(); message(); service(); bytes(); related_request(); set_message(svc, Option<HttpMessage>, related); show_request(&LogEntry); show_response(&LogEntry); set_note()/note(); set_hide_when_empty()/views_visible(); charset() -> TextCharset; text_of(&m); pretty_text_of(&m); prettified(); replace_message_undoably(m) -> bool.
- Views: apply_view_settings() -> bool (tabs changed); views() -> &[&str]; selected_view(); view_wrap(view); select_index(i); select_view(name); active_text() -> EditorText{Pretty,Raw}.
- Pretty text: pretty_text() (LF-only document); pretty_ends() -> &[Eol] (what each LF stands for); pretty_rev(); pretty_numbers() -> Option<&[usize]> (gutter numbers); syntax() -> Option<&SyntaxRuns>.
- Raw text: raw_text() (CRs kept); raw_rev(); active_text_value() (getText(), EOL expanded).
- Edits and other views: on_edit(EditorText, String) is the user-edit write-back. parts_rows(view) -> Vec<[String;2]>; render_html(); hex_commit(row, col, text) -> bool.
- Search: search_text(); set_search_text(term) -> &Highlights; highlights(); search_option(key); highlight_matches(dir: -1|0|1) -> &Highlights{text, matches, label, select}; scroll_to_first_match() -> Option<usize>.
- Selection: highlight(Option<&str>) -> Option<usize>; selection_label(utf16_units) (static); hides_decoded_on_hover(); hover_tip(sel, pointer_inside) -> Option<html>; encode_as_you_type(ch, ctrl_alt_meta) -> Option<String>.
- Inspector: inspector_sections(paired: Option<(&HttpMessage, bool editable)>) -> Vec<InspectorSection{title, rows, open, wrap, protocol_http2}>; set_inspector_open(title, open); inspector_add_row(name, value) -> Result<(), &str>.
- Dock and settings: dock_side() -> DockSide{Left,Right}; set_side_chosen(side); auto_open_inspector(showing, width, room, detached, any_open) -> bool (decided once); settings_effect(key) -> Option<SettingsEffect{Views, Inspector, Dock}> (static).
- Tool hooks: set_history_saver(bool); set_tool_docs(Option<&str>).
- Rewrites: toggle_method(); change_body_encoding(BodyEncodingKind) -> bool; paste_url_as_request(clipboard) -> Result<Option<HttpService> (for the target setter), &str dialog text>; request_for(Option<&str>) -> Option<HttpMessage>; decode_file_text(&[u8]).
- Free fns: attribute_rows, param_rows, header_rows, parts_rows(view, &m), drill_decode(value).
- LineGutter::{lines(text), number(numbers, lines, line) -> usize (0 = none), digits(numbers, lines)}.

Menu (editor_menu.rs).
- model.build_menu(&EditorMenuEnv{selection: String, related_response: Option<HttpMessage>}) -> Vec<EditorMenuEntry>.
- EditorMenuEntry is Separator | Item(EditorMenuItem{label, action: EditorAction, accel: Option<MenuAccel{Mask(char), Hotkey(String)}>, icon: Option<EditorMenuIcon{Swap, Scissors, Clipboard, Copy, Save}>, checked: Option<bool>}) | Submenu{label, enabled, entries}. Helpers: label(), icon(), EditorMenuEntry::item(label, action).
- find_item(menu, label) searches the top level.
- model.perform(&EditorAction, &env) -> EditorActionOutcome; model.perform_label(label, &env) -> Option<outcome>.
- EditorAction: SendTo(sink), OpenResponseInBrowser, RequestInBrowser, ChangeRequestMethod, Cut, PasteUrlAsRequest, Copy, CopyPrettified, SaveSelectedText, Paste, PasteFromFile, ToggleUrlEncodeAsYouType, Convert(ConvertKind), ChangeBodyEncoding(kind), SaveEntireHistory, CopyUrl, CopyAsCurl, CopyLinksInResponse, SaveItem, AddToSiteMap, Documentation.
- EditorActionOutcome: Done, MessageChanged, Clipboard(String), ReplaceSelection(String), Cut, Paste, Info{title, text}, PasteUrlAsRequest, SaveSelectedText(Vec<u8>), PasteFromFile, SaveItem(Vec<u8>), SaveEntireHistory, OpenUrl(String), OpenResponseInBrowser{service, request, response}.
- ConvertKind::{GROUPS, label(), apply(s) -> Option<String>}; file_error_text(write, &io::Error, path).

Lower-level modules.
- editor_charset: TextCharset{Latin1, Ascii, Enc(&Encoding)} with for_name, of(&m) (the declared charset when the bytes are valid in it, else UTF-8 when they are valid UTF-8, else Latin-1), is_valid, decode, encode (a char the charset cannot hold goes in as UTF-8, never '?'); Eol{Lf, Cr, CrLf} with as_str, lf, split and join. A line typed in the head ends in CRLF; in the body it ends as the line it splits (a last line with no end yet as the line above, the first in an LF); the body's other line ends stay as they are.
- editor_syntax: SyntaxColour{Text, Name, Param, Value, Tag, Comment, String, Number} (map to Theme.CODE_*); SyntaxRuns{new, style, flatten() -> sorted non-overlapping Vec<(Range, SyntaxColour)>}; syntax_runs(text, &m, highlight); colour_body(_with); colour_json; colour_markup; colour_pairs; json_string_spans -> Vec<JsonSpan{start, end}>.
- editor_search: find_all(text, term, case, regex) -> Vec<TextRange>; hover_decode.
- PrettyPrint::{MAX_CHARS, wrap_long_lines, message, source_lines, json, markup, css, js}. Past Java: CSS and JavaScript bodies are set out too; markup honours HTML's implied end tags (not in XML), keeps CDATA, pre and textarea whole and puts a declaration on its own line; empty JSON containers stay `{}`/`[]` and JSON lines each start a line; the cap is 4 000 000 chars.
- Convert::{URL_KEY, url_decode, url_encode_key/_all/_key_u/_all_u, html_encode_key/_all/_hex, html_decode, base64_encode, base64_decode -> Option, base64_url_encode, base64_url_decode -> Option, construct_js/_mysql/_mssql/_oracle}.
- EditorKeys::delete_line(Option<&str>, caret) -> EditorKeysResult{text, caret}.
- HexView::{COLUMNS=18, row_count, column_name, value_at, is_cell_editable, set_value_at}.
- MessageActions::{NO_LISTENER_*, SHOW_RESPONSE_*, REQUEST_IN_BROWSER_TITLE, curl, links_in, resolve, request_in_browser -> Result<Option<url>, dialog text>, response_real_url, add_to_site_map}.
- text::esc_html(s) (Java Advisory.esc).
- SearchWindow::{TITLE, COLUMNS, OPTION_LABELS, DYNAMIC_PERIOD_MS=2000, wanted, run(&ctx, term, &SearchOptions) -> Result<(Vec<Arc<LogEntry>>, Option<searched>), String>, matches, row_values, count_label, should_rerun}. SearchOptions is 9 bools; Default ticks the four location boxes.

Threading: every method is synchronous on the caller's thread. perform() calls sinks (ctx.send_to) inline. SearchWindow::run may be moved to a background executor (ctx is Arc).

## What the UI layer must do

What the GPUI MessageEditor must still build on this model:

1. Views
- Hold MessageEditorModel in an Entity. Render the tab row from views() and selected_view(); a click calls select_index.
- Keep one InputState each for Pretty and Raw. Reload one (caret to 0) whenever pretty_rev or raw_rev changes, and never call on_edit for those model-driven reloads (Java's `updating` guard).
- On a user edit, call on_edit(EditorText, full text), then fire the change listener and message listeners (messageChanged). Then refresh the paired response editor's Inspector.
- Raw must count only '\n' as line breaks (§0.3). Gutter: LineGutter::lines/number/digits; width = charWidth('0')×digits+7. Paint nothing for empty read-only text.
- Hex view: a table over HexView with hex_commit.
- Table views: parts_rows(view) with view_wrap.
- Render view: render_html() in an HTML renderer that blocks network loads.
- Syntax colours: SyntaxRuns.flatten() mapped to Theme.CODE_*. Re-read after each edit and load.

2. Search bar
- Search field: set_search_text on change; arrows call highlight_matches(±1) and select h.select with focus.
- Paint h.matches in Theme.HIGHLIGHT. Show h.label and selection_label(units selected).
- Options cog: toggle the SEARCH_OPTIONS settings keys (disabled without ctx), then highlight_matches(0).
- After set_message, once laid out, call scroll_to_first_match().
- Hover tip: hover_decode(selection) while the pointer is inside it, unless hides_decoded_on_hover() (hover_tip without its HTML).
- Key handler: encode_as_you_type(ch, mods); on Some, stop propagation and replace the selection.
- With the platform modifier: Z undoes, Y or Shift+Z redoes, D runs delete_line on the active InputState.

3. Toolbar and dialogs
- The eye (over Pretty only) hides the headers listed under 'User interface > Message editor', as `hide_header_lines`; edits keep them where they stood (`replacing`). The `\n` button shows each char below 0x20 inside a line as its escape in the text, so it takes room (`ControlView`, which maps offsets both ways for colours, search, selection, copy and edits), and paints each line end after its text (`line_end_marks`). Word wrap, the eye and `\n` are view state.
- Dialog texts are the model's consts.

4. Inspector and side dock
- Response editor: inspector_sections(Some((req_editor.message(), req_editor.editable()))) when paired. Rebuild on set_message, edits of either editor, and SettingsEffect::Inspector.
- Section open state goes through set_inspector_open. Add-row dialog D3 calls inspector_add_row (Err gives the D2 text). The drill dialog D4 shows drill_decode(value).
- Dock side: dock_side() and set_side_chosen. Call auto_open_inspector on resize.
- The Notes panel (the notes of the history entry on show, written through `MessageStore::updated` once typing pauses, the pane loses focus, another entry shows or the app quits; else notes its owner keeps through `keep_notes`, as a Repeater tab does; no panel without either), setInspectorOnly and detachDock are UI-only.
- Keep a weak registry of editors per Settings and dispatch settings_effect(key): Views → apply_view_settings; Dock → re-dock.

5. Context menu
- On right-click (Pretty/Raw), the toolbar Actions button and hotkeys, build EditorMenuEnv{selection: the active InputState's selected text, related_response: the paired response editor's message() for a request editor in a MessagePair}. Render build_menu(env): PLAIN labels, icons 15px in Theme.ICON, accelerators right-aligned, disabled submenus.
- Resolve MenuAccel::Hotkey(label) through the Hotkeys port (bindingOf + keyStroke; 'Ctrl' means Control even on macOS). MenuAccel::Mask(c) is cmd/ctrl + c.
- On a click: call perform(&item.action, &env) and act on the outcome:
  - MessageChanged → reload and fire the change listener.
  - Clipboard → cx.write_to_clipboard.
  - ReplaceSelection → replace through the InputState as a user edit.
  - Cut / Paste → InputState ops.
  - Info → modal information dialog.
  - PasteUrlAsRequest → read clipboard text, call paste_url_as_request: Ok(svc) → call the tool's target setter with svc, then fire the change listener; Err(text) → D6.
  - SaveSelectedText(bytes) and SaveItem(bytes) → rfd save chooser titled 'Save selected text to file' / 'Save item'; on error, an ERROR dialog with file_error_text(true, ..).
  - PasteFromFile → rfd open chooser 'Paste text from file', then decode_file_text and replace the selection; errors via file_error_text(false, ..).
  - SaveEntireHistory → run the tool's saver.
  - OpenUrl → cx.open_url.
  - OpenResponseInBrowser → nothing without a response. Otherwise D7 (MessageActions::NO_LISTENER_*) when no proxy listener runs, else stage the response bytes in the proxy under MessageActions::response_real_url and show the modeless D12 dialog (SHOW_RESPONSE_TITLE/TEXT, read-only URL field, Copy and Close buttons).
- Repeater's Action submenu and the Proxy intercept popup reuse build_menu.

6. Other windows and wiring
- MessagePair: three layout modes (side by side, stacked, tabs), the layout pill on the response title bar, the detached dock at the pair's outer edge, and the env wiring above.
- SearchWindow: a window titled 'Search' with the term field, the 9 option boxes (OPTION_LABELS), a table of COLUMNS from row_values, count_label, D14 on Err(text), and a 2 s timer calling should_rerun. Show the selected entry in a request/response MessagePair.
- CurrentLine caret band and tooltip style are UI only.

## Deviations from the Java

- Offsets: every text offset or range (TextRange, Highlights, SyntaxRun, JsonSpan, carets) is a UTF-8 byte offset for GPUI, not a UTF-16 index. User-visible counts and limits stay in UTF-16 units: selection label, hover 3..4096, MAX_DECORATE_CHARS, wrap 8192, PrettyPrint 4_000_000. Algorithms branch on ASCII, so offsets carry over. A caret is never put inside a char (Java could land between surrogates).
- PrettyPrint.wrap_long_lines never splits a surrogate pair. index_of_ignore_case lowers per char and keeps the original indexes. java_letter_or_digit approximates Character.isLetterOrDigit by BMP alphabetic/numeric (marked ponytail:).
- Convert works on UTF-16 units like Java, but converts back with from_utf16_lossy: a lone surrogate in a result becomes U+FFFD.
- Plain case-insensitive search lowers per char (Locale.ROOT, without the final-sigma context) and maps match offsets back to the original text. Java reported offsets in the lowered string, which drift after length-changing chars. Regex search uses fancy_regex, whose case-insensitivity is Unicode-aware; Java's CASE_INSENSITIVE is ASCII-only.
- Charset: encoding_rs treats windows-1252 0x81/0x8D/0x8F/0x90/0x9D as valid (WHATWG), where Java would fall back to Latin-1. Latin-1 and ASCII aliases are handled by hand. UTF-16 is not offered: a message's head is ASCII, so the whole message never decodes as UTF-16; Render still reads a UTF-16 body.
- Quirks: Q13 fixed (delete_line works on the LF text). Q25 fixed (highlight(term) offset is on the LF text; Java drifted on CRLF). Q10 fixed (SearchWindow::run on an invalid regex returns Err and the UI shows the table empty; Java left it unrefreshed). Q32 dropped (the private duplicate asCurl). Q11 replicated (stale lastMatchPos after a search with no hits), as are Q28 (EOL comparison reloads Pretty), Q29 (toggleMethod) and Q31 (the Selection widget renders nothing). Q19: render_html sanitises like Java, but blocking network loads is left to the UI's renderer.
- MessageEditorJsonTest A/B: Rust aborts on stack overflow, so the control runs a per-character recursion in a child copy of the test binary and asserts it died with 'overflowed its stack'. The containment case uses a panicking colourer, since Rust can contain only panics (catch_unwind). The pretty-print and colouring guards likewise catch panics, not StackOverflowError.
- Context menu: build_menu returns data (EditorMenuEntry) instead of a JPopupMenu. Two inputs Java read from the live component come in through EditorMenuEnv: the related-response supplier (related_response) and the active selection (selection). Java's item lambdas captured req/resp when the menu was built; perform() recomputes them from the state at click time.
- Send-to hands the sink references to the editor's message instead of fresh copies. A sink that keeps a message clones it.
- Accelerators: MenuAccel::Hotkey(label) is left for the UI to resolve through the Hotkeys port (Hotkeys is not in core), and MenuAccel::Mask(c) means the platform menu key.
- InterfacePages statics are mirrored as MessageEditorModel associated items. The class is not in this scope, and keeping them off the ui glob avoids name clashes.
- capitalise copies Java's Character.toUpperCase(char) by taking the full mapping only when it gives one BMP char (so 'ß' stays 'ß'), marked ponytail:.
- Java has no 'whole word' search option (only Case sensitive, Regex, Auto-scroll), so none was added.
- Hex edits change the message's bytes through hex_commit (Java shared the byte array with the table). Nothing else is told, as in Java.
- replace_message_undoably returns true when the UI must apply the text as one undoable edit. The model has already loaded it and taken m's bytes.

## Open issues

- Not ported (outside this scope list or Swing-only): AlertsPanel.java, MessagePair.java, CurrentLine.java.
- Hotkeys is not in core. MenuAccel::Hotkey(label) needs the Hotkeys port (Hotkeys.bindingOf/keyStroke, default bindings Send to Repeater Ctrl+R, Send to Intruder Ctrl+I, Copy prettified Ctrl+Alt+C).
- Open response in browser: core has no ProxyServer stage_show or running-listener lookup yet. The UI or the proxy port must provide them; the model returns EditorActionOutcome::OpenResponseInBrowser{service, request, response}.
- InterfacePages (rustsuite.ui.settings) is mirrored locally: MessageEditorModel::REQUEST_VIEWS/RESPONSE_VIEWS/INSPECTOR_WIDGETS/ordered_names/view_key/inspector_key/view_shown_by_default. Once the settings port lands, these should delegate to it.
- The settings watcher (MessageEditor.watchSettings, a static weak registry) is the UI's; MessageEditorModel::settings_effect(key) says what each key requires.

## Tests

- editor_keys_test::delete_line_removes_the_carets_line_and_its_newline <- EditorKeysTest 'delete-line removes the caret's line and its newline'
- editor_keys_test::delete_line_on_the_first_and_last_lines <- EditorKeysTest 'delete-line on the first and last lines'
- editor_keys_test::delete_line_keeps_the_column_clamped_to_the_new_line_length <- EditorKeysTest 'delete-line keeps the column, clamped to the new line length'
- editor_keys_test::delete_line_copes_with_a_single_line_and_empty_text <- EditorKeysTest 'delete-line copes with a single line and empty text'
- editor_menu_test::a_request_shown_beside_a_response_offers_what_is_done_with_the_response_and_the_marked_items_carry_icons <- EditorMenuTest 'a request shown beside a response offers what is done with the response, and the marked items carry icons'
- editor_menu_test::an_editable_request_has_the_references_editing_and_saving_items_in_its_order <- EditorMenuTest 'an editable request has the reference's editing and saving items, in its order'
- editor_menu_test::a_host_or_a_url_becomes_a_get_for_it_other_text_does_not <- EditorMenuTest 'a host or a URL becomes a GET for it; other text does not'
- editor_search_test::a_plain_term_is_found_with_or_without_regard_to_case <- EditorSearchTest 'a plain term is found with or without regard to case'
- editor_search_test::a_regex_finds_its_matches_and_a_broken_one_finds_nothing <- EditorSearchTest 'a regex finds its matches and a broken one finds nothing'
- editor_search_test::a_selection_decodes_from_url_entity_and_base64_forms <- EditorSearchTest 'a selection decodes from URL, entity and Base64 forms'
- message_editor_json_test::pairs_off_keys_and_values <- MessageEditorJsonTest 'pairs off keys and values'
- message_editor_json_test::honours_escaped_quotes_and_backslashes <- MessageEditorJsonTest 'honours escaped quotes and backslashes'
- message_editor_json_test::unterminated_final_string_yields_nothing_after_it <- MessageEditorJsonTest 'unterminated final string yields nothing after it'
- message_editor_json_test::a_1_mb_string_value_walks_without_overflowing <- MessageEditorJsonTest 'a 1 MB string value walks without overflowing'
- message_editor_json_test::alternating_escapes_walk_without_overflowing <- MessageEditorJsonTest 'alternating escapes walk without overflowing'
- message_editor_json_test::full_json_colouring_holds_on_a_small_stack <- MessageEditorJsonTest 'full json colouring holds on a small stack'
- message_editor_json_test::a_huge_digit_run_colours_without_overflowing <- MessageEditorJsonTest 'a huge digit run colours without overflowing'
- message_editor_json_test::a_huge_quoted_attribute_colours_without_overflowing <- MessageEditorJsonTest 'a huge quoted attribute colours without overflowing'
- message_editor_json_test::ab_control_the_retired_regex_still_overflows_a_small_stack (+ #[ignore]d helper ab_control_child, run in a child process) <- MessageEditorJsonTest 'A/B control: the retired regex still overflows a small stack'
- message_editor_json_test::ab_containment_colour_body_swallows_the_same_overflow <- MessageEditorJsonTest 'A/B containment: colourBody swallows the same overflow'
- pretty_print_test::pretty_lines_are_numbered_by_the_messages_own_lines <- PrettyPrintTest 'pretty lines are numbered by the message's own lines'
- pretty_print_test::a_very_long_line_is_broken_for_display_only <- PrettyPrintTest 'a very long line is broken for display only'
- pretty_print_test::json_is_indented_one_member_per_line_with_no_space_after_the_colon <- PrettyPrintTest 'JSON is indented one member per line with no space after the colon'
- pretty_print_test::json_strings_keep_their_spaces_brackets_and_escaped_quotes <- PrettyPrintTest 'JSON strings keep their spaces, brackets and escaped quotes'
- pretty_print_test::empty_json_containers_stay_whole_and_json_lines_each_start_a_line <- PrettyPrintTest 'an empty JSON object opens and closes on separate lines' (changed: kept whole, as Burp shows it)
- pretty_print_test::unbalanced_or_non_json_text_is_returned_unchanged <- PrettyPrintTest 'unbalanced or non-JSON text is returned unchanged'
- pretty_print_test::a_style_sheet_is_set_out_one_declaration_to_a_line <- PrettyPrintTest 'a style sheet is set out one declaration to a line'
- pretty_print_test::nested_rules_comments_and_urls_survive_the_setting_out <- PrettyPrintTest 'nested rules, comments and urls survive the setting out'
- pretty_print_test::markup_nests_tags_and_puts_text_on_its_own_line <- PrettyPrintTest 'markup nests tags and puts text on its own line'
- pretty_print_test::a_gt_inside_a_quoted_attribute_does_not_end_the_tag <- PrettyPrintTest 'a '>' inside a quoted attribute does not end the tag'
- pretty_print_test::script_content_is_kept_as_written <- PrettyPrintTest 'script content is kept as written'
- pretty_print_test::a_whole_message_keeps_its_head_and_formats_only_the_body <- PrettyPrintTest 'a whole message keeps its head and formats only the body'
- search_window_test::a_negative_search_keeps_what_the_term_is_not_in <- SearchWindowTest 'a negative search keeps what the term is not in'
- EXTRA (no Java case): editor_keys_test::delete_line_keeps_the_column_in_chars_not_bytes; editor_search_test::offsets_are_bytes_of_the_text_searched, an_empty_regex_match_moves_the_region_on_one_char
- EXTRA message_editor_model_test: convert_functions_match_java, a_message_is_read_in_the_charset_it_declares_when_its_bytes_are_valid_there, links_resolve_as_java_resolves_them_and_curl_reproduces_the_request, the_settings_choose_views_inspector_widgets_and_search_options, an_editable_request_beside_an_empty_response_lists_every_request_section, colouring_marks_names_pairs_and_json_parts, a_hex_cell_takes_the_low_byte_of_what_is_typed, the_text_views_fill_lazily_and_write_back_with_the_messages_line_ends (incl. LineGutter), the_search_steps_through_matches_and_marks_find_evidence, the_search_window_keeps_entries_the_term_is_in, the_menus_actions_do_what_their_items_say

## Shared changes

- crates/rustsuite-core/src/ui/mod.rs: appended 11 `pub mod X; pub use X::*;` pairs (pretty_print, convert, editor_keys, editor_charset, editor_syntax, editor_search, editor_menu, message_editor, message_actions, search_window, hex_view) with a targeted Edit; existing lines untouched.
- No Cargo.toml change: encoding_rs, fancy-regex, regex, parking_lot and base64 were already regular dependencies of rustsuite-core.
