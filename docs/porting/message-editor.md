# Port notes: message-editor

Java files: src/opensuite/ui/MessageEditor.java (GPUI half; the logic is MessageEditorModel in rustsuite-core), src/opensuite/ui/HexView.java (GPUI half; cell model is rustsuite_core::ui::HexView), src/opensuite/ui/LineGutter.java, src/opensuite/ui/CurrentLine.java, src/opensuite/ui/MessagePair.java, src/opensuite/ui/MessageActions.java (UI half: clip, openResponseInBrowser D7/D12, request in browser D8), src/opensuite/ui/EditorKeys.java (UI half: Ctrl+D delete line, undo/redo keys, URL-encode as you type)

## API

Module `rustsuite_ui::message_editor` (all on the UI thread; entities created with `cx.new`).

**`MessageEditor` (Entity, implements Render)**
- Constructor: `new(ctx: Option<Arc<SuiteContext>>, flags: i32, editable: bool, window, cx)`. `flags` is `MessageEditorModel::REQUEST` (1), `RESPONSE` (2) or both. With a ctx the editor follows the views, Inspector and dock settings live through a Settings listener.
- Messages:
  - `set_message(svc: Option<HttpService>, m: Option<HttpMessage>, related: Option<HttpMessage>, cx)`
  - `show_request(&LogEntry, cx)` (shows a copy) and `show_response(&LogEntry, cx)`
  - `message() -> &HttpMessage`, `bytes() -> &[u8]`
- Views: `select_view(name, cx)` and `dock_side() -> DockSide`.
- Context menu:
  - `build_menu(cx: &App) -> Vec<EditorMenuEntry>`
- Selection: `selected_text(cx) -> String`, `selection(cx) -> Range<usize>` (byte offsets), `text_state(EditorText) -> &Entity<EditorState>`.
- Setup:
  - `set_title_trailing(Fn(&mut Window, &mut App) -> AnyElement, cx)`
  - `set_hide_when_empty(bool, cx)`
  - `pair_with(&Entity<MessageEditor>, cx)`: a response editor describes the request editor in its Inspector
  - `detach_dock(cx) -> bool`: the owner then draws `dock_element(cx) -> AnyElement` and calls `set_dock_room(width)`
  - `set_inspector_only(cx)`
- Hooks:
  - `set_change_listener(Fn(&mut Window, &mut App))`: called after every user edit or message-changing action, deferred
  - `set_history_saver(Fn(&mut Window, &mut App))`: enables 'Save entire history'
  - `set_target_setter(Fn(Option<HttpService>, &mut Window, &mut App))`: used by 'Paste URL as request'
  - `set_tool_docs(Option<&str>)`
  - `set_related_response(Fn(&App) -> Option<HttpMessage>)`
- Send-to: menu actions go through `MessageEditorModel::perform` to `SuiteContext::send_to(tool, svc, req, resp, mode)`, the core sinks; the UI only handles clipboard, file, dialog and browser outcomes.

**Other items in `message_editor`**
- `enum DockPanel { Inspector, Notes }`.
- Re-exports:
  - `search_bar(id, &Entity<InputState>) -> SearchBar`, the footer bar builder (`.tip`, `.on_help`, `.on_settings(popup)`, `.on_prev`, `.on_next`, `.count(el)`), with `SettingsPopup`.
  - `clip(&str, &mut App)`.
  - `open_response_in_browser(svc, req, resp, window, cx)` and `open_request_in_browser(svc, req, window, cx)`.
  - `ResponseStager { running_port: Arc<dyn Fn() -> Option<i32> + Send + Sync>, stage_show: StageShow }`, a gpui Global.

**`rustsuite_ui::message_pair::MessagePair` (Entity)**
- `new(req: Entity<MessageEditor>, resp: Entity<MessageEditor>, cx)` wires the related response, pairing, layout pill and detached dock.
- `show(Option<&LogEntry>, cx)`, `set_blank(bool, cx)`, `set_blank_background(Hsla, cx)`.
- `set_mode(0 side by side | 1 stacked | 2 tabs, cx)`.
- `request()` and `response()`.

**Other widgets**
- `rustsuite_ui::hex_view::HexView` (Entity): `new(editable, cx)`, `set_data(Vec<u8>, cx)`, `on_commit(Fn(row, col, String, &mut Window, &mut App))`.
- `rustsuite_ui::line_gutter::LineGutter::new(&Entity<EditorState>).numbers(Option<Vec<usize>>).editable(bool)` is an element.
- `rustsuite_ui::current_line::install(&Entity<EditorState>, editable) -> impl IntoElement` is the band drawn under an editor.

## What the UI layer must do

- **Proxy tool UI:** once its server exists, it must call `cx.set_global(message_editor::ResponseStager { running_port, stage_show })`. Without it, 'Show response in browser' always shows D7 ('no proxy listener running').
- **Repeater, Intruder and other tools:** wire as needed:
  - `set_change_listener` (dirty or tab state)
  - `set_target_setter` ('Paste URL as request' retargets the tool; without it the request just changes)
  - `set_history_saver` ('Save entire history')
  - `set_tool_docs("Repeater")`
  - `set_related_response`, when not using MessagePair
- **Views pairing a request and a response** (Proxy history, Target site map, results windows): create both editors (REQUEST editable or not, RESPONSE read-only), then `cx.new(|cx| MessagePair::new(req, resp, cx))`, and call `pair.show(Some(&entry), cx)` or `show(None)` for blank. Results windows use `set_blank_background(palette().bg, cx)`. The pair draws the response's dock at its outer edge and passes its width for the 900 px auto-open rule.
- **Standalone response editors** draw their own dock. Use `set_inspector_only` where Java did.
- **Send-to targets:** the receiving tools (repeater, intruder) must register their SuiteContext sinks for `send_to`.
- **HexView** can be embedded alone: `cx.new(|cx| HexView::new(editable, cx))`, then `set_data` and `on_commit`.
- **Intruder's positions panel** can reuse `message_editor::search_bar`.

## Deviations from the Java

- Text views use gpui-component EditorState and Editor. Built-in line numbers, folding, search, context menu, auto-close, smart indent and indent guides are off; tabs are hard with size 4. LineGutter and CurrentLine are custom elements because the gutter numbers only `\n` lines and Pretty uses the model's line map, which the built-in numbers cannot follow.
- Undo follows the spec's decided mapping (§0.3, Q24). Loads and view syncs use set_value, which clears history and emits no Change event. A change the model makes to the message itself (Change request method, Change body encoding, Inspector Add) goes through replace_all, as one undo step (`take_as_edit`). Colouring never enters history, and the undo limit is gpui-base's rather than UndoManager(500). Swing's loads-in-history artefact is not reproduced.
- The Change event from a programmatic replace_all is ignored by comparing it with a per-view expected value, because GPUI delivers Change after the update and a Java-style `updating` flag cannot suppress it.
- Search matches are drawn with RangeDecorationCollections, and syntax colours with a TextDecorationCollection. The model finds the matches again whenever the text changes, by an edit or a new message, so the count and the marks follow the text; the arrows keep their place. Only the active view's highlights are replaced.
- scrollToFirstMatch waits one frame after layout. The scroll is the display row times the line height, a whole-line approximation of modelToView.
- The Inspector auto-open decision (820 wide, or 900 beside a pair) is made in render. It uses widths a canvas measured on the previous frame, with the pair's width passed in through set_dock_room, instead of HierarchyListener or componentResized.
- Suite hotkeys are dispatched by the editor's own capture key listener through Hotkeys::perform. A key either selects a menu item by its label or maps an editor kit to the gpui-component input action. This replaces InputMap/ActionMap and key-context bindings. Keys the Input binds itself (cmd-c, cmd-x, cmd-v, cmd-z) are handled by the Input first.
- Cut and Paste menu actions use the system clipboard plus replacing the selection, instead of Swing's TransferHandler. The change listener and the history saver are run via window.defer.
- The settings watcher is one listener per editor on its Settings, removed on Drop, instead of Java's static weak LIVE/WATCHED sets.
- The view tabs are drawn by hand in the ReserveTabUI style (tab text colours, 3px accent underline) rather than with gpui-component TabBar. The toolbar is a flex sibling rather than a JLayeredPane overlay.
- Table views (Headers, params, cookies, attributes) and the Inspector tables are div tables. Columns cannot be resized or reordered.
- Editor paddings come from gpui-component's xsmall size, not from Swing insets.
- Menu accelerators are drawn as text at the right of the item: ⌘X style on macOS, Ctrl+Shift+B style elsewhere. PopupMenu collapses consecutive separators (Q23 where the widget allows). A disabled submenu is a disabled item holding an empty menu.
- Dialogs D1–D12 are gpui-component in-window modal overlays (GUIDE §20). The 'Show response in browser' dialog D12 is modal, not a modeless JDialog.
- Inspector Add (D3) rewrites the message through the model and reloads the view, so it is not an undoable text edit as it was in Swing.
- HexView:
  - the grid is fitted to the width by the 70 / 26×16 / 160 ratios;
  - the header height is approximated as font height + 9;
  - Ctrl+C does not copy the cell selection;
  - typing into a cell appends the key to the cell's current text, as Swing's cell editor does;
  - text too long for a cell ends with '…' where Swing shows '...'.
- The Render view uses gpui-component TextView::html: page CSS is not applied, the `<title>` element is removed before rendering (Swing never shows it, the TextView would), every network and image load is blocked (Q19), and link clicks do nothing.
- Q13 fixed as the spec decided: Ctrl+D deletes the line in the LF document, using a char-wise common prefix and a selection replace.
- The current-line band is a canvas under the editor that covers the caret's single visual row, found with range_to_bounds.
- The hover-decode tooltip is a custom tooltip view: bold 'Decoded:' then the text, truncated to 300 characters. The selection is decoded again on each mouse move inside it (marked with a ponytail comment).
- MessagePair modes 0 and 1 use ui::split, with a new split per mode change so the divider returns to the middle. Mode 2 uses FlatTabs.

## Open issues

- Inspector auto-open (open by itself at ≥820 px, or ≥900 px beside a pair) was not seen on screen. The screen was locked, and GPUI draws only the first two frames of a covered window, while the decision takes effect on the third. A debug print showed the decision inputs were correct (editor width 500, pair width 1280, so it opens). The Inspector and Notes flyouts, Hex, Render, Raw and table views were checked in runs that forced them open, in light and dark. Recheck auto-open on an unlocked screen.
- Not exercised visually, because a locked screen takes no input:
  - the right-click and Actions menus
  - suite hotkeys
  - the hover-decode tooltip
  - search stepping and the search options popup
  - dialogs D1–D12
  - hex cell editing
  - the Inspector drill dialog and Add
  - the MessagePair layout pill (modes 1 and 2)
  - the dock-side pill

## Shared changes

- crates/rustsuite-ui/src/lib.rs: added `pub mod current_line;`, `pub mod hex_view;`, `pub mod line_gutter;`, `pub mod message_editor;`, `pub mod message_pair;` in alphabetical order (targeted Edit, not a whole-file copy)
- No Cargo.toml changes, no new dependencies, no rustsuite-core changes.
