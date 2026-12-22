//! The request/response editor every tool shows. What it shows and does is
//! [`MessageEditorModel`]'s; this view binds the widgets to it.

mod actions;
mod dock;
mod inspector;
mod menu;
mod render;
mod search_bar;

pub use actions::{ResponseStager, clip, open_request_in_browser, open_response_in_browser};
pub use menu::{asks_ai, exchange_rows, key_stroke_text, keyed_row, kit_action};
pub use search_bar::{SearchBar, SettingsMenu, SettingsPopup, search_bar};

use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::{
    Copy, Cut, Editor, EditorState, Enter, InputEditsEvent, InputEvent, InputHitArea, InputState, RangeDecoration, RangeDecorationCollection, RangeDecorationStyle, Redo,
    RopeExt as _, TabSize, TextDecoration, TextDecorationCollection,
};
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use rustsuite_core::core::{HttpMessage, HttpService, LogEntry, SettingsWatch, SuiteContext};
use rustsuite_core::ui::{
    ControlView, DockSide, EditorAction, EditorActionOutcome, EditorKeys, EditorMenuEntry, EditorMenuEnv, EditorText, Eol, InspectorSection, MessageEditorModel, SettingsEffect,
    SyntaxColour, file_error_text, hover_decode, line_end_marks,
};

use crate::bridge;
use crate::current_line;
use crate::file_chooser::FileChooser;
use crate::glyphs::{self, Cap, Glyph, IconButton, Join};
use crate::hex_view::HexView;
use crate::line_gutter::LineGutter;
use crate::theme::flat_table::{self, th};
use crate::theme::{self, palette};
use crate::ui::{self, Callback, DialogKind, UiFont as _};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DockPanel {
    Inspector,
    Notes,
}

type Trailing = Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>;
type TargetSetter = Rc<dyn Fn(Option<HttpService>, &mut Window, &mut App)>;
type NotesKeeper = Rc<dyn Fn(&str, &mut App)>;

/// The index of a text view in the per-view arrays.
fn ix(view: EditorText) -> usize {
    match view {
        EditorText::Pretty => 0,
        EditorText::Raw => 1,
    }
}

pub struct MessageEditor {
    model: MessageEditorModel,
    pretty: Entity<EditorState>,
    raw: Entity<EditorState>,
    hex: Entity<HexView>,
    search: Entity<InputState>,
    notes: Entity<EditorState>,
    /// The history entry on show and the notes of it that the Notes pane holds.
    entry: Option<(Arc<LogEntry>, Option<String>)>,
    /// What is on show is only known from a link to it.
    link: bool,
    /// The entry's notes changed since they were last written to the project.
    notes_unwritten: bool,
    /// Writes them once typing pauses.
    notes_pause: Option<Task<()>>,
    /// Given the Notes pane's text after each change, when the owner keeps the notes.
    notes_keeper: Option<NotesKeeper>,
    /// The Pretty text's colours.
    syntax: TextDecorationCollection,
    /// Search matches, in Pretty and Raw.
    found: [RangeDecorationCollection; 2],
    /// The `\n` button's escapes, in Pretty and Raw.
    escapes: [RangeDecorationCollection; 2],
    /// Under the `\n` button a view shows escapes in place of control chars; the offsets the model
    /// and the widget exchange go through it.
    views: [ControlView; 2],
    /// Under the `\n` button: the text after the edits just told, for the `Change` that follows
    /// (the widget's own text has escapes, which are not what was typed).
    edited: [Option<String>; 2],
    /// Under the `\n` button: the caret (in the text) when an edit left the widget showing other
    /// than the text's escapes, so it is shown again.
    reshow: [Option<usize>; 2],
    /// The model revision each text view shows.
    shown: [u64; 2],
    recolour: bool,
    repaint: bool,
    /// The palette the syntax colours and the highlights were made in; another one on show makes
    /// them again.
    painted: &'static theme::Palette,
    /// A caret owed to the active text.
    caret: Option<usize>,
    /// The active text is to scroll to its first match once its new text is laid out.
    scroll_to_match: bool,
    laid_out: bool,
    /// Moves each time the message may have changed.
    generation: u64,
    hex_generation: u64,
    render_cache: Option<(u64, SharedString)>,
    drawn: Option<render::Drawn>,
    /// Whether it draws the response once the browser is there.
    awaits_browser: bool,
    wrap_lines: bool,
    show_newlines: bool,
    title_trailing: Option<Trailing>,
    /// The editor beside this one that shows the response.
    related_response: Option<WeakEntity<MessageEditor>>,
    paired: Option<WeakEntity<MessageEditor>>,
    change_listener: Option<Callback>,
    history_saver: Option<Callback>,
    target_setter: Option<TargetSetter>,
    inspector_only: bool,
    dock_detached: bool,
    open_panel: Option<DockPanel>,
    dock_room: Option<f32>,
    width: f32,
    /// The Inspector's selected row: its section's title and its index.
    inspector_row: Option<(&'static str, usize)>,
    selected_part: Option<usize>,
    hover: Option<SharedString>,
    _settings_watch: Option<SettingsWatch>,
    _subs: Vec<Subscription>,
}

impl MessageEditor {
    /// `flags` is [`MessageEditorModel::REQUEST`], [`MessageEditorModel::RESPONSE`] or both. With a
    /// context the editor follows its settings.
    pub fn new(ctx: Option<Arc<SuiteContext>>, flags: i32, editable: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let text = |wrap: bool, window: &mut Window, cx: &mut App| {
            cx.new(|cx| {
                EditorState::new(window, cx)
                    .line_number(false)
                    .folding(false)
                    .searchable(false)
                    .context_menu(false)
                    .soft_wrap(wrap)
                    .tab_size(TabSize { tab_size: 4, hard_tabs: true })
                    .auto_close(false)
                    .smart_indent(false)
                    .indent_guides(false)
            })
        };
        let (pretty, raw, notes) = (text(true, window, cx), text(true, window, cx), text(false, window, cx));
        let syntax = pretty.update(cx, |s, cx| s.create_decorations_collection(Vec::new(), cx));
        let found = [&pretty, &raw].map(|s| s.update(cx, |s, cx| s.create_range_decorations_collection(Vec::new(), cx)));
        let escapes = [&pretty, &raw].map(|s| s.update(cx, |s, cx| s.create_range_decorations_collection(Vec::new(), cx)));
        let search = cx.new(|cx| ui::search_state(window, cx));
        let hex = cx.new(|cx| HexView::new(editable, cx));
        let me = cx.entity().downgrade();
        hex.update(cx, |h, _| {
            h.on_commit(move |row, col, text, window, cx| {
                let _ = me.update(cx, |e, cx| {
                    if e.model.hex_commit(row, col, &text) {
                        e.message_changed(window, cx);
                    }
                });
            })
        });
        let changed = |view: EditorText| {
            move |e: &mut Self, _: &Entity<EditorState>, ev: &InputEvent, window: &mut Window, cx: &mut Context<Self>| {
                if matches!(ev, InputEvent::Change) {
                    e.on_text_changed(view, window, cx);
                }
            }
        };
        // Told before the `Change`: what each edit replaced.
        let edits = |view: EditorText| move |e: &mut Self, _: &Entity<EditorState>, ev: &InputEditsEvent, _: &mut Window, _: &mut Context<Self>| e.on_edits(view, ev);
        let subs = vec![
            cx.subscribe_in(&pretty, window, changed(EditorText::Pretty)),
            cx.subscribe_in(&pretty, window, edits(EditorText::Pretty)),
            cx.subscribe_in(&raw, window, changed(EditorText::Raw)),
            cx.subscribe_in(&raw, window, edits(EditorText::Raw)),
            cx.subscribe_in(&search, window, |e: &mut Self, s, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    let term = s.read(cx).value();
                    e.model.set_search_text(&term);
                    e.repaint = true;
                    cx.notify();
                }
            }),
            cx.subscribe(&notes, |e: &mut Self, _, ev: &InputEvent, cx| match ev {
                InputEvent::Change => e.save_notes(cx),
                InputEvent::Blur => e.write_notes(),
                _ => {}
            }),
            cx.on_app_quit(|e: &mut Self, _| {
                e.write_notes();
                std::future::ready(())
            }),
        ];
        let settings_watch = ctx.as_ref().map(|c| {
            let poster = bridge::connect(cx, |e: &mut Self, effects: Vec<SettingsEffect>, cx| e.apply_settings(&effects, cx));
            c.settings().watch(move |key| {
                if let Some(effect) = MessageEditorModel::settings_effect(key) {
                    poster.post(effect);
                }
            })
        });
        MessageEditor {
            model: MessageEditorModel::new(ctx, flags, editable),
            pretty,
            raw,
            hex,
            search,
            notes,
            entry: None,
            link: false,
            notes_unwritten: false,
            notes_pause: None,
            notes_keeper: None,
            syntax,
            found,
            escapes,
            views: Default::default(),
            edited: [None, None],
            reshow: [None, None],
            shown: [0, 0],
            recolour: false,
            repaint: false,
            painted: palette(),
            caret: None,
            scroll_to_match: false,
            laid_out: false,
            generation: 1,
            hex_generation: 0,
            render_cache: None,
            drawn: None,
            awaits_browser: false,
            wrap_lines: true,
            show_newlines: false,
            title_trailing: None,
            related_response: None,
            paired: None,
            change_listener: None,
            history_saver: None,
            target_setter: None,
            inspector_only: false,
            dock_detached: false,
            open_panel: None,
            dock_room: None,
            width: 0.0,
            inspector_row: None,
            selected_part: None,
            hover: None,
            _settings_watch: settings_watch,
            _subs: subs,
        }
    }

    pub fn set_title_trailing(&mut self, trailing: impl Fn(&mut Window, &mut App) -> AnyElement + 'static, cx: &mut Context<Self>) {
        self.title_trailing = Some(Rc::new(trailing));
        cx.notify();
    }

    /// Only the heading shows while the message is empty.
    pub fn set_hide_when_empty(&mut self, on: bool, cx: &mut Context<Self>) {
        self.model.set_hide_when_empty(on);
        cx.notify();
    }

    /// This response editor's Inspector describes `request`'s message too.
    pub fn pair_with(&mut self, request: &Entity<MessageEditor>, cx: &mut Context<Self>) {
        self.paired = Some(request.downgrade());
        cx.notify();
    }

    /// The owner draws the dock, through [`Self::dock_element`]. False for an editor without one.
    pub fn detach_dock(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.has_dock() {
            return false;
        }
        self.dock_detached = true;
        cx.notify();
        true
    }

    /// The strip shows only while the flyout is closed.
    pub fn set_inspector_only(&mut self, cx: &mut Context<Self>) {
        self.inspector_only = true;
        cx.notify();
    }

    /// Told after every edit and every change an action makes.
    pub fn set_change_listener(&mut self, f: impl Fn(&mut Window, &mut App) + 'static) {
        self.change_listener = Some(Rc::new(f));
    }

    /// For an editor that shows no history entry: the Notes pane holds `text`, and `keep` is given
    /// each change of it.
    pub fn keep_notes(&mut self, text: &str, keep: impl Fn(&str, &mut App) + 'static, window: &mut Window, cx: &mut Context<Self>) {
        self.notes.update(cx, |s, cx| s.set_value(text.to_string(), window, cx));
        self.notes_keeper = Some(Rc::new(keep));
        cx.notify();
    }

    /// Run by "Save entire history".
    pub fn set_history_saver(&mut self, saver: impl Fn(&mut Window, &mut App) + 'static) {
        self.history_saver = Some(Rc::new(saver));
        self.model.set_history_saver(true);
    }

    /// Told the service of a URL pasted as the request.
    pub fn set_target_setter(&mut self, f: impl Fn(Option<HttpService>, &mut Window, &mut App) + 'static) {
        self.target_setter = Some(Rc::new(f));
    }

    /// Adds the documentation of `tool` to the menu.
    pub fn set_tool_docs(&mut self, tool: Option<&str>) {
        self.model.set_tool_docs(tool);
    }

    /// The response shown beside this request editor.
    pub fn set_related_response(&mut self, editor: WeakEntity<MessageEditor>) {
        self.related_response = Some(editor);
    }

    /// Where the message goes now.
    pub fn set_service(&mut self, svc: HttpService) {
        self.model.set_service(svc);
    }

    /// `related` is the request that `m` answers.
    pub fn set_message(&mut self, svc: Option<HttpService>, m: Option<HttpMessage>, related: Option<HttpMessage>, cx: &mut Context<Self>) {
        self.model.set_message(svc, m, related);
        self.write_notes();
        self.entry = None;
        self.link = false;
        self.owe_scroll_to_match();
        self.refresh(cx);
    }

    /// Another message in place of the one being edited, as one edit for the user to undo.
    pub fn replace_message(&mut self, svc: HttpService, m: HttpMessage, window: &mut Window, cx: &mut Context<Self>) {
        self.model.replace_message(svc, m);
        self.message_changed(window, cx);
    }

    pub fn show_request(&mut self, e: &Arc<LogEntry>, cx: &mut Context<Self>) {
        self.model.show_request(e);
        self.set_entry(e);
        self.owe_scroll_to_match();
        self.refresh(cx);
    }

    pub fn show_response(&mut self, e: &Arc<LogEntry>, cx: &mut Context<Self>) {
        self.model.show_response(e);
        self.set_entry(e);
        self.owe_scroll_to_match();
        self.refresh(cx);
    }

    fn set_entry(&mut self, e: &Arc<LogEntry>) {
        self.link = e.tool() == "link";
        if self.entry.as_ref().is_none_or(|(shown, _)| !Arc::ptr_eq(shown, e)) {
            self.write_notes();
            // A link the Target tool only found is not in the history: its notes would go nowhere.
            self.entry = (!self.link).then(|| (e.clone(), None));
        }
    }

    pub fn message(&self) -> &HttpMessage {
        self.model.message()
    }

    pub fn bytes(&self) -> &[u8] {
        self.model.bytes()
    }

    pub fn dock_side(&self) -> DockSide {
        self.model.dock_side()
    }

    pub fn select_view(&mut self, name: &str, cx: &mut Context<Self>) {
        self.model.select_view(name);
        self.view_changed(cx);
    }

    pub fn build_menu(&self, cx: &App) -> Vec<EditorMenuEntry> {
        self.model.build_menu(&self.menu_env(cx))
    }

    /// Each row acts on this editor; the Repeater moves them into its tool menu.
    pub fn fill_menu(this: &Entity<Self>, menu: PopupMenu, window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
        menu::build(menu, this.downgrade(), window, cx)
    }

    pub fn selected_text(&self, cx: &App) -> String {
        let view = self.model.active_text();
        if self.views[ix(view)].is_plain() {
            return self.active_state().read(cx).selected_text().to_string();
        }
        self.model_text(view).get(self.selection(cx)).unwrap_or_default().to_string()
    }

    /// Byte offsets into the active text.
    pub fn selection(&self, cx: &App) -> Range<usize> {
        let r = self.active_state().read(cx).selected_range();
        let v = &self.views[ix(self.model.active_text())];
        v.to_model(r.start, false)..v.to_model(r.end, true)
    }

    pub fn text_state(&self, view: EditorText) -> &Entity<EditorState> {
        match view {
            EditorText::Pretty => &self.pretty,
            EditorText::Raw => &self.raw,
        }
    }

    /// The width the dock's owner lays it out beside, for opening it automatically.
    pub fn set_dock_room(&mut self, width: f32) {
        self.dock_room = Some(width);
    }

    fn has_dock(&self) -> bool {
        self.model.flags() & MessageEditorModel::RESPONSE != 0
    }

    fn active_state(&self) -> &Entity<EditorState> {
        self.text_state(self.model.active_text())
    }

    fn owe_scroll_to_match(&mut self) {
        self.scroll_to_match = true;
        self.laid_out = false;
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        self.repaint = true;
        cx.notify();
    }

    /// The change listener runs after this update, so it may read the editor.
    fn message_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh(cx);
        if let Some(f) = self.change_listener.clone() {
            window.defer(cx, move |window, cx| f(window, cx));
        }
    }

    fn view_changed(&mut self, cx: &mut Context<Self>) {
        self.selected_part = None;
        self.refresh(cx);
    }

    fn select_index(&mut self, index: usize, cx: &mut Context<Self>) {
        self.model.select_index(index);
        self.view_changed(cx);
    }

    fn apply_settings(&mut self, effects: &[SettingsEffect], cx: &mut Context<Self>) {
        if effects.contains(&SettingsEffect::Views) && self.model.apply_view_settings() {
            self.view_changed(cx);
        }
        if effects.contains(&SettingsEffect::Headers) {
            self.model.apply_hidden_settings();
            self.refresh(cx);
        }
        cx.notify();
    }

    fn on_text_changed(&mut self, view: EditorText, window: &mut Window, cx: &mut Context<Self>) {
        let i = ix(view);
        let value = self.edited[i].take().unwrap_or_else(|| self.text_state(view).read(cx).value().to_string());
        self.model.on_edit(view, value);
        if let Some(at) = self.reshow[i].take() {
            self.shown[i] = u64::MAX;
            self.caret = Some(at);
        }
        if view == EditorText::Pretty {
            self.recolour = true;
        }
        self.message_changed(window, cx);
    }

    /// Each edit, in the text's offsets, before its `Change`: hidden headers follow it, and under
    /// the `\n` button the text takes it as typed (an edit that cuts into an escape takes its whole
    /// char).
    fn on_edits(&mut self, view: EditorText, ev: &InputEditsEvent) {
        let i = ix(view);
        for (edit, after) in ev.edits() {
            let shown = if self.show_newlines { &self.views[i].text } else { self.model_text(view) };
            if *after == *shown {
                // A text the model changed itself.
                self.edited[i] = self.show_newlines.then(|| self.model_text(view).to_string());
                continue;
            }
            let new = after.slice(edit.start_byte..edit.new_end_byte).to_string();
            let (start, end) = (self.views[i].to_model(edit.start_byte, false), self.views[i].to_model(edit.old_end_byte, true));
            let base = self.show_newlines.then(|| self.edited[i].take().unwrap_or_else(|| self.model_text(view).to_string()));
            self.model.replacing(view, start, end, &new);
            if let Some(mut text) = base {
                text.replace_range(start..end, &new);
                self.views[i] = ControlView::of(&text);
                if self.views[i].text != *after {
                    self.reshow[i] = Some(start + new.len());
                }
                self.edited[i] = Some(text);
            }
        }
    }

    /// From a view showing escapes, puts the text's own chars on the clipboard; false when the
    /// widget does the copying itself.
    fn copy_text(&mut self, view: EditorText, cx: &mut Context<Self>) -> bool {
        let sel = self.selected_text(cx);
        if self.views[ix(view)].is_plain() || sel.is_empty() {
            return false;
        }
        clip(&sel, cx);
        cx.stop_propagation();
        true
    }

    fn model_text(&self, view: EditorText) -> &str {
        match view {
            EditorText::Pretty => self.model.pretty_text(),
            EditorText::Raw => self.model.raw_text(),
        }
    }

    fn toggle_newlines(&mut self, cx: &mut Context<Self>) {
        let at = self.selection(cx).start;
        self.show_newlines = !self.show_newlines;
        self.shown = [u64::MAX; 2];
        self.caret = Some(at);
        cx.notify();
    }

    fn menu_env(&self, cx: &App) -> EditorMenuEnv {
        let beside = self.related_response.as_ref().and_then(WeakEntity::upgrade);
        let response = beside.as_ref().map(|e| &e.read(cx).model);
        EditorMenuEnv {
            selection: self.selected_text(cx),
            related_response: response.map(|m| m.message().clone()),
            answered: response.and_then(|m| m.service().cloned().zip(m.related_request().cloned())),
            entry: self.entry.as_ref().map(|(e, _)| e.clone()),
            link: self.link,
        }
    }

    fn run_action(&mut self, action: &EditorAction, window: &mut Window, cx: &mut Context<Self>) {
        let env = self.menu_env(cx);
        let outcome = self.model.perform(action, &env);
        self.outcome(outcome, window, cx);
    }

    /// What only the UI can do after an action.
    fn outcome(&mut self, outcome: EditorActionOutcome, window: &mut Window, cx: &mut Context<Self>) {
        use EditorActionOutcome as O;
        let editable = self.model.editable();
        match outcome {
            O::Done => cx.notify(),
            O::MessageChanged => self.message_changed(window, cx),
            O::Clipboard(s) => clip(&s, cx),
            O::ReplaceSelection(data) if editable => self.replace_with(&data, window, cx),
            O::Cut if editable => {
                let sel = self.selected_text(cx);
                if !sel.is_empty() {
                    clip(&sel, cx);
                    self.replace_selection("", window, cx);
                }
            }
            O::Paste if editable => {
                if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                    self.replace_selection(&text, window, cx);
                }
            }
            O::ReplaceSelection(_) | O::Cut | O::Paste => {}
            O::Info { title, text } => ui::message_dialog(window, cx, DialogKind::Info, title, text),
            O::PasteUrlAsRequest => {
                let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) else { return };
                match self.model.paste_url_as_request(&text) {
                    Err(text) => ui::message_dialog(window, cx, DialogKind::Info, MessageEditorModel::NOT_A_URL_TITLE, text),
                    Ok(svc) => {
                        if let Some(f) = self.target_setter.clone() {
                            window.defer(cx, move |window, cx| f(svc, window, cx));
                        }
                        self.owe_scroll_to_match();
                        self.message_changed(window, cx);
                    }
                }
            }
            O::SaveSelectedText(bytes) => save_file("Save selected text to file", bytes, window, cx),
            O::SaveItem(bytes) => save_file("Save item", bytes, window, cx),
            O::PasteFromFile => self.paste_from_file(window, cx),
            O::SaveEntireHistory => {
                if let Some(f) = self.history_saver.clone() {
                    window.defer(cx, move |window, cx| f(window, cx));
                }
            }
            O::OpenUrl(url) => cx.open_url(&url),
            O::OpenResponseInBrowser { service, request, response } => open_response_in_browser(service.as_ref(), request.as_ref(), response.as_ref(), window, cx),
        }
    }

    /// Replaces the selection (or inserts at the caret) as the user's edit.
    fn replace_selection(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = text.to_string();
        self.active_state().clone().update(cx, |s, cx| s.replace(text, window, cx));
    }

    /// Puts exactly these bytes of the message in place of the selection.
    fn replace_with(&mut self, data: &[u8], window: &mut Window, cx: &mut Context<Self>) {
        match self.model.text_for(data) {
            Some(text) => self.replace_selection(&text, window, cx),
            None => {
                self.caret = self.model.replace_bytes(self.selection(cx), data);
                self.message_changed(window, cx);
            }
        }
    }

    /// Read off the UI thread.
    fn paste_from_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        const TITLE: &str = "Paste text from file";
        let mut chooser = FileChooser::new();
        chooser.set_dialog_title(TITLE);
        let me = cx.entity().downgrade();
        chooser.show_open_dialog(window, cx, move |path, window, cx| {
            let Some(path) = path else { return };
            let Some(editor) = me.upgrade() else { return };
            editor.update(cx, |_, cx| {
                cx.spawn_in(window, async move |this, cx| {
                    let p = path.clone();
                    let read = cx.background_executor().spawn(async move { std::fs::read(&p) }).await;
                    let _ = this.update_in(cx, move |e, window, cx| match read {
                        Ok(data) => e.replace_with(&data, window, cx),
                        Err(err) => ui::message_dialog(window, cx, DialogKind::Error, TITLE, file_error_text(false, &err, &path.to_string_lossy())),
                    });
                })
                .detach();
            });
        });
    }

    /// As one edit, so one undo takes it back.
    fn delete_line(&mut self, view: EditorText, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.text_state(view).clone();
        let (text, caret) = {
            let s = state.read(cx);
            (s.value().to_string(), s.cursor())
        };
        let r = EditorKeys::delete_line(Some(&text), caret);
        let cut = text.len() - r.text.len();
        let start = text.char_indices().zip(r.text.chars()).find(|((_, a), b)| a != b).map_or(r.text.len(), |((i, _), _)| i);
        state.update(cx, |s, cx| {
            s.set_selected_range(start..start + cut, cx);
            s.replace("", window, cx);
            s.set_selected_range(r.caret..r.caret, cx);
        });
    }

    fn text_key(&mut self, view: EditorText, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = &e.keystroke.modifiers;
        if self.model.editable() && m.secondary(cx) && !m.alt {
            match (e.keystroke.key.as_str(), m.shift) {
                ("y", false) | ("z", true) => {
                    window.dispatch_action(Box::new(Redo), cx);
                    cx.stop_propagation();
                    return;
                }
                ("d", false) => {
                    self.delete_line(view, window, cx);
                    cx.stop_propagation();
                    return;
                }
                _ => {}
            }
        }
        let mut chars = e.keystroke.key_char.as_deref().unwrap_or("").chars();
        if let (Some(ch), None) = (chars.next(), chars.next())
            && let Some(enc) = self.model.encode_as_you_type(ch, m.control || m.alt || m.platform)
        {
            self.text_state(view).clone().update(cx, |s, cx| s.replace(enc, window, cx));
            cx.stop_propagation();
        }
    }

    fn hotkey(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let focused = |s: &Entity<EditorState>| s.read(cx).focus_handle(cx).contains_focused(window, cx);
        let (p, r) = (focused(&self.pretty), focused(&self.raw));
        let text = p || r || focused(&self.notes) || self.search.read(cx).focus_handle(cx).contains_focused(window, cx);
        let Some(chosen) = menu::hotkey(self, e, text, self.model.editable() && (p || r), cx) else { return };
        cx.stop_propagation();
        match chosen {
            menu::Chosen::Kit(kit) if kit == "rustsuite-delete-line" => self.delete_line(if p { EditorText::Pretty } else { EditorText::Raw }, window, cx),
            menu::Chosen::Kit(kit) if kit == "rustsuite-search" && self.model.views_visible() => self.search.update(cx, |s, cx| {
                s.focus(window, cx);
                s.select_all(window, cx);
            }),
            menu::Chosen::Kit(kit) if kit == "rustsuite-search-next" => self.step(1, window, cx),
            menu::Chosen::Kit(kit) if kit == "rustsuite-search-previous" => self.step(-1, window, cx),
            menu::Chosen::Kit(kit) => {
                if let Some(action) = menu::kit_action(&kit) {
                    window.dispatch_action(action, cx);
                }
            }
            menu::Chosen::Action(action) => self.run_action(&action, window, cx),
        }
    }

    /// The tooltip while the pointer rests inside the selection.
    fn hover_at(&mut self, view: EditorText, at: Point<Pixels>, cx: &mut Context<Self>) {
        let s = self.text_state(view).read(cx);
        let sel = s.selected_range();
        let inside = s.hit_test(at).is_some_and(|h| matches!(h.area, InputHitArea::Text { offset, .. } if sel.start <= offset && offset < sel.end));
        let tip = if inside && !self.model.hides_decoded_on_hover() {
            // ponytail: copied and decoded again on each move inside the selection; cache by
            // selection if it shows.
            hover_decode(Some(self.selected_text(cx).as_str())).map(|d| SharedString::from(ui::truncate(&d, 300)))
        } else {
            None
        };
        if tip != self.hover {
            self.hover = tip;
            cx.notify();
        }
    }

    /// `direction` is -1 for the previous match, 1 for the next.
    fn step(&mut self, direction: i32, window: &mut Window, cx: &mut Context<Self>) {
        let select = self.model.highlight_matches(direction).select;
        self.repaint = true;
        if let Some((start, end)) = select {
            let v = &self.views[ix(self.model.active_text())];
            let (start, end) = (v.to_shown(start), v.to_shown(end));
            self.active_state().clone().update(cx, |s, cx| {
                s.set_selected_range(start..end, cx);
                s.focus(window, cx);
            });
        }
        cx.notify();
    }

    fn sections(&self, cx: &App) -> Vec<InspectorSection> {
        match self.paired.as_ref().and_then(WeakEntity::upgrade) {
            Some(p) => {
                let p = p.read(cx);
                self.model.inspector_sections(Some((p.model.message(), p.model.editable())))
            }
            None => self.model.inspector_sections(None),
        }
    }

    /// Shows the texts the model loaded since the last frame; a load replaces the undo history too,
    /// unless it is an edit.
    fn sync_texts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let edited = self.model.take_as_edit().then(|| self.model.active_text());
        for view in [EditorText::Pretty, EditorText::Raw] {
            let (rev, text) = match view {
                EditorText::Pretty => (self.model.pretty_rev(), self.model.pretty_text()),
                EditorText::Raw => (self.model.raw_rev(), self.model.raw_text()),
            };
            if self.shown[ix(view)] == rev {
                continue;
            }
            self.shown[ix(view)] = rev;
            self.views[ix(view)] = if self.show_newlines { ControlView::of(text) } else { ControlView::default() };
            let text = SharedString::from(if self.show_newlines { self.views[ix(view)].text.clone() } else { text.to_string() });
            let as_edit = edited == Some(view);
            self.text_state(view).clone().update(cx, |s, cx| if as_edit { s.replace_all(text, window, cx) } else { s.set_value(text, window, cx) });
            if view == EditorText::Pretty {
                self.recolour = true;
            }
            self.repaint = true;
        }
    }

    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_texts(window, cx);
        if self.scroll_to_match {
            if self.laid_out {
                self.scroll_to_match = false;
                self.scroll_to_first_match(cx);
            } else {
                self.laid_out = true;
                window.request_animation_frame();
            }
        }
        if theme::switched(&mut self.painted) {
            self.recolour = true;
            self.repaint = true;
        }
        if std::mem::take(&mut self.recolour) {
            let p = palette();
            let colour = |c: SyntaxColour| match c {
                SyntaxColour::Text => p.code_text,
                SyntaxColour::Name => p.code_name,
                SyntaxColour::Param => p.code_param,
                SyntaxColour::Value => p.code_value,
                SyntaxColour::Tag => p.code_tag,
                SyntaxColour::Comment => p.code_comment,
                SyntaxColour::String => p.code_string,
                SyntaxColour::Number => p.code_number,
            };
            let runs = self.model.syntax().map(|r| r.flatten()).unwrap_or_default();
            let v = &self.views[ix(EditorText::Pretty)];
            let runs = runs
                .into_iter()
                .map(|(r, c)| TextDecoration::new(v.to_shown(r.start)..v.to_shown(r.end), HighlightStyle { color: Some(colour(c)), ..Default::default() }))
                .collect();
            self.syntax.set(runs, cx);
        }
        if std::mem::take(&mut self.repaint) {
            let h = self.model.highlights();
            let fill = |r: Range<usize>, c: Hsla| RangeDecoration::new(r).with_style(RangeDecorationStyle::Fill).with_color(c);
            let v = &self.views[ix(h.text)];
            let found = h.matches.iter().map(|&(s, e)| fill(v.to_shown(s)..v.to_shown(e), palette().highlight)).collect();
            self.found[ix(h.text)].set(found, cx);
            for i in 0..2 {
                let escapes = self.views[i].escapes().map(|r| fill(r, palette().muted.opacity(0.18))).collect();
                self.escapes[i].set(escapes, cx);
            }
        }
        if let Some(at) = self.caret.take() {
            let at = self.views[ix(self.model.active_text())].to_shown(at);
            self.active_state().clone().update(cx, |s, cx| s.set_selected_range(at..at, cx));
        }
        let term = self.model.search_text();
        if self.search.read(cx).value() != term {
            let term = SharedString::from(term.to_string());
            self.search.update(cx, |s, cx| s.set_value(term, window, cx));
        }
        if self.hex_generation != self.generation && self.model.selected_view() == Some("Hex") {
            self.hex_generation = self.generation;
            let bytes = self.model.bytes().to_vec();
            self.hex.update(cx, |h, cx| h.set_data(bytes, cx));
        }
        // Opening the Inspector automatically waits until the editor (and its pair) has a width.
        if self.has_dock() {
            let room = if self.dock_detached { self.dock_room.unwrap_or(self.width) } else { self.width };
            if self.width == 0.0 {
                window.request_animation_frame();
            } else if self.model.auto_open_inspector(true, self.width as i32, room as i32, self.dock_detached, self.open_panel.is_some()) {
                self.open_panel = Some(DockPanel::Inspector);
                window.request_animation_frame();
            }
        }
    }

    /// With the least scroll that shows it. Lines are display rows, wrapped lines counted.
    fn scroll_to_first_match(&mut self, cx: &mut Context<Self>) {
        let Some(offset) = self.model.scroll_to_first_match() else { return };
        self.repaint = true;
        let offset = self.views[ix(self.model.active_text())].to_shown(offset);
        self.active_state().clone().update(cx, |s, cx| {
            let Some(line_h) = s.line_height().map(|h| f64::from(f32::from(h))) else { return };
            let line = s.text().offset_to_point(offset.min(s.text().len())).row;
            let y = s.display_map().buffer_line_to_display_row(line) as f64 * line_h;
            let view_h = f64::from(f32::from(s.input_bounds().size.height));
            let top = -s.scroll_y_f64();
            let to = if y < top {
                y
            } else if y + line_h > top + view_h {
                y + line_h - view_h
            } else {
                return;
            };
            s.set_scroll_y_f64(-to, cx);
        });
    }

    fn title_bar(&self, window: &mut Window, cx: &mut App) -> Div {
        let p = palette();
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .w_full()
            .h(px(ui::roomy(40.0)))
            .pl(px(15.))
            .pr(px(10.))
            .pb(px(2.))
            .bg(p.content)
            .child(div().heading_font().text_color(p.text).child(self.model.title()))
            .children(self.title_trailing.as_ref().map(|f| f(window, cx)))
    }

    fn tab_row(&mut self, cx: &mut Context<Self>) -> Div {
        let p = palette();
        let g = ui::font_growth() as f32;
        let row_h = ui::font_height() + 18.0;
        let tb_h = ui::tall(22.0);
        let selected = self.model.selected_view();
        // Beside a drawing, in place of what is for text.
        let open = (selected == Some("Render") && !self.model.message().is_request()).then(|| self.render_in_browser(cx));
        let tabs = self.model.views().iter().enumerate().map(|(i, v)| {
            let on = selected == Some(*v);
            // 15px either side, given up (down to 4) before the title is cut when the row is
            // narrow.
            let w = ui::text_width(&theme::flat_tabbed_pane::shown_title(v), ui::font_size(), false, cx).ceil();
            div()
                .id(("editor-view-tab", i))
                .relative()
                .flex()
                .flex_shrink(1.)
                .justify_center()
                .items_center()
                .h(px(row_h))
                .w(px(w + 30.))
                .min_w(px(w + 8.))
                .cursor_pointer()
                .child(
                    div()
                        .relative()
                        .top(px(if g > 0.0 { 0.0 } else { 1.0 }))
                        .plain_font()
                        .line_height(px(ui::font_height()))
                        .text_color(if on { p.tab_text_on } else { p.tab_text })
                        .child(crate::ui::text(theme::flat_tabbed_pane::shown_title(v))),
                )
                .when(on, |d| d.child(div().absolute().left_0().right_0().bottom_0().h(px(3.)).bg(p.accent)))
                .on_mouse_down(MouseButton::Left, cx.listener(move |e, _, _, cx| e.select_index(i, cx)))
        });
        let me = cx.entity().downgrade();
        let box_side = 18.0 + g;
        let toggle = |id: &'static str, on: bool, tip: String, glyph: Glyph, f: fn(&mut MessageEditor, &mut Window, &mut Context<MessageEditor>)| {
            div()
                .id(id)
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .w(px(28.0 + g))
                .h(px(tb_h))
                .cursor_pointer()
                .map(|d| ui::tooltip(d, ui::tip(&tip)))
                .on_click(cx.listener(move |e, _, window, cx| f(e, window, cx)))
                .child(div().flex().items_center().justify_center().size(px(box_side)).rounded(px(3.5)).when(on, |d| d.bg(p.control)).child(glyph))
                .test_support()
        };
        let ink = |on: bool| if on { white() } else { p.text };
        // Over Pretty only, the one view it hides headers in.
        let hide = (selected == Some("Pretty")).then(|| {
            let on = self.model.hides_headers();
            let eye = Glyph::new("editor-eye-off", 16.0, 16.0, ink(on), |g| {
                g.stroke(1.2, Cap::Round, Join::Round)
                    .path("M1.5 8 Q8 1 14.5 8 Q8 15 1.5 8 Z", &[(1.5, 1.0), (14.5, 15.0)], false)
                    .ellipse(6.0, 6.0, 4.0, 4.0, false)
                    .line(2.5, 2.5, 13.5, 13.5);
            });
            let tip = match self.model.hidden_count() {
                0 if on => "No headers to hide".to_string(),
                0 => "Hide headers".to_string(),
                1 => "Show 1 hidden header".to_string(),
                n => format!("Show {n} hidden headers"),
            };
            toggle("editor-hide-headers", on, tip, eye, |e, _, cx| {
                e.model.toggle_hide_headers();
                e.view_changed(cx);
            })
        });
        let wrap_on = self.wrap_lines;
        let wrap = toggle("editor-wrap", wrap_on, "Word wrap".to_string(), glyphs::scaled(glyphs::wrap(14.0, ink(wrap_on))), |e, window, cx| e.toggle_wrap(window, cx));
        let marks_on = self.show_newlines;
        let newline =
            toggle("editor-show-newlines", marks_on, "Show non-printing characters".to_string(), Glyph::blank(18.0, 18.0).text("\\n", 12.0, false, ink(marks_on)), |e, _, cx| {
                e.toggle_newlines(cx)
            });
        let menu_owner = me.clone();
        let actions = IconButton::new("editor-actions", glyphs::hamburger(14.0, p.text))
            .tip("Actions")
            .p(px(0.))
            .w(px(26.0 + g))
            .h(px(tb_h))
            .dropdown_menu(move |m, window, cx| menu::build(m, menu_owner.clone(), window, cx));
        let toolbar = div().flex().flex_none().mt(px(((row_h - 3.0 - tb_h) / 2.0 + 1.0).max(0.0))).mr(px(4.)).children(hide).map(|d| match open {
            Some(open) => d.child(open),
            None => d.child(wrap).child(newline),
        });
        let toolbar = toolbar.child(actions);
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w_full()
            .bg(p.content)
            .child(div().flex().items_start().w_full().child(div().id("editor-view-tabs").flex().flex_1().min_w_0().pr(px(4.)).overflow_x_scroll().children(tabs)).child(toolbar))
            .child(div().w_full().h(px(1.)).bg(p.border))
    }

    fn toggle_wrap(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.wrap_lines = !self.wrap_lines;
        let on = self.wrap_lines;
        for s in [self.pretty.clone(), self.raw.clone()] {
            s.update(cx, |s, cx| s.set_soft_wrap(on, window, cx));
        }
        cx.notify();
    }

    fn text_view(&mut self, view: EditorText, cx: &mut Context<Self>) -> AnyElement {
        let p = palette();
        let state = self.text_state(view).clone();
        let editable = self.model.editable();
        let numbers = match view {
            EditorText::Pretty => self.model.pretty_numbers().map(<[usize]>::to_vec),
            EditorText::Raw => None,
        };
        let editor = Editor::new(&state)
            .appearance(false)
            .bordered(false)
            .readonly(!editable)
            .xsmall()
            .font_family(theme::mono_font_family(cx))
            .text_size(px(ui::font_size()))
            .line_height(px(ui::font_height()))
            .text_color(if view == EditorText::Pretty { p.code_text } else { p.text })
            .h_full();
        let hover = self.hover.clone();
        let marks = self.show_newlines.then(|| {
            // A CR is in the Raw text itself.
            let ends = if view == EditorText::Pretty { self.model.pretty_ends().to_vec() } else { Vec::new() };
            Self::control_layer(&state, ends, numbers.clone(), theme::mono_font_family(cx))
        });
        let body = div()
            .id(("editor-text", ix(view)))
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(current_line::install(&state, editable))
            .child(editor)
            .children(marks)
            .on_mouse_move(cx.listener(move |e, ev: &MouseMoveEvent, _, cx| e.hover_at(view, ev.position, cx)))
            .on_key_down(cx.listener(move |e, ev: &KeyDownEvent, window, cx| e.text_key(view, ev, window, cx)))
            // Under the `\n` button the widget's selection holds escapes: copy the text's own
            // chars.
            .capture_action(cx.listener(move |e, _: &Copy, _, cx| {
                e.copy_text(view, cx);
            }))
            .capture_action(cx.listener(move |e, _: &Cut, window, cx| {
                if e.copy_text(view, cx) && e.model.editable() {
                    e.replace_selection("", window, cx);
                }
            }))
            // The widget's own Enter adds an LF and the line's indent.
            .when(editable, |d| {
                d.capture_action(cx.listener(move |e, enter: &Enter, window, cx| {
                    if !enter.secondary {
                        let new = e.model.typed_line_end(view, e.selection(cx));
                        e.replace_selection(new, window, cx);
                        cx.stop_propagation();
                    }
                }))
            })
            .when_some(hover, |d, tip| d.tooltip(move |_, cx| cx.new(|_| DecodedTip(tip.clone())).into()));
        let me = cx.entity().downgrade();
        div()
            .flex()
            .size_full()
            .bg(p.content)
            .child(LineGutter::new(&state).numbers(numbers).editable(editable))
            .child(body)
            .context_menu(move |m, window, cx| menu::build(m, me.clone(), window, cx))
            .into_any_element()
    }

    /// Each line's end as a lozenge reading its escapes, painted from the editor's last layout. A
    /// break the formatting added (the next line unnumbered) gets none.
    fn control_layer(text: &Entity<EditorState>, ends: Vec<Eol>, numbers: Option<Vec<usize>>, family: SharedString) -> impl IntoElement {
        let text = text.clone();
        let layer = canvas(
            |_, _, _| {},
            move |bounds, _, window, cx| {
                let st = text.read(cx);
                let (Some(rows), Some(line_h)) = (st.visible_row_range(), st.line_height()) else { return };
                let (rope, lines) = (st.text(), st.text().lines_len());
                let ink = palette().muted;
                let size = px((ui::font_size() - 2.0).max(6.0));
                let mut drawn = Vec::new();
                for row in rows {
                    let start = rope.line_start_offset(row);
                    let lf = row + 1 < lines && rustsuite_core::ui::LineGutter::number(numbers.as_deref(), lines, row + 1) != 0;
                    // ponytail: the whole line is scanned each frame; scan only its visible part if
                    // a huge one-line body lags.
                    let mut after = px(f32::MIN);
                    let eol = ends.get(row).copied().unwrap_or(Eol::Lf);
                    for (at, label) in line_end_marks(&rope.slice_line(row).to_string(), lf, eol) {
                        let Some(b) = st.range_to_bounds(&(start + at..start + at)) else { continue };
                        let run = TextRun { len: label.len(), font: font(family.clone()), color: ink, background_color: None, underline: None, strikethrough: None };
                        let shaped = window.text_system().shape_line(label.into(), size, &[run], None);
                        let x = b.left().max(after) + px(1.);
                        after = x + shaped.width + px(4.);
                        drawn.push((Bounds::new(point(x, b.top() + px(2.)), gpui_kit::size(shaped.width + px(4.), line_h - px(4.))), shaped));
                    }
                }
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    for (lozenge, shaped) in drawn {
                        window.paint_quad(fill(lozenge, ink.opacity(0.14)).corner_radii(px(3.)));
                        let _ = shaped.paint(point(lozenge.left() + px(2.), lozenge.top()), lozenge.size.height, TextAlign::Left, None, window, cx);
                    }
                });
            },
        )
        .size_full();
        div().id("editor-control-marks").absolute().top_0().left_0().size_full().child(layer).test_support()
    }

    fn parts_view(&mut self, view: &'static str, cx: &mut Context<Self>) -> AnyElement {
        let p = palette();
        let rows = self.model.parts_rows(view);
        let wrap = self.model.view_wrap(view);
        let row_h = flat_table::row_height();
        let pad = |first: bool| flat_table::cell_paddings(first);
        let cell = |text: String, first: bool| {
            let d = div().pt(pad(first).top).pb(pad(first).bottom).pl(pad(first).left).pr(pad(first).right).min_w_0();
            let d = if first { d.w(px(220.)).flex_none() } else { d.flex_1() };
            let d = if wrap { d.whitespace_normal() } else { d.overflow_hidden().whitespace_nowrap().text_ellipsis() };
            d.child(text)
        };
        let header = div()
            .flex()
            .flex_none()
            .w_full()
            .h(px(flat_table::header_height()))
            .bg(p.header)
            .border_b_1()
            .border_color(p.border)
            .child(div().w(px(220.)).flex_none().h_full().pl(pad(true).left).border_r_1().border_color(p.border).child(th("parts-name", "Name", None)))
            .child(div().flex_1().h_full().pl(pad(false).left).border_r_1().border_color(p.border).child(th("parts-value", "Value", None)));
        let selected = self.selected_part;
        let body = rows.into_iter().enumerate().map(|(r, [name, value])| {
            div()
                .id(("parts-row", r))
                .flex()
                .w_full()
                .when(!wrap, |d| d.h(px(row_h)))
                .when(wrap, |d| d.min_h(px(row_h)))
                .bg(if selected == Some(r) {
                    p.accent_light
                } else if r % 2 == 1 {
                    ui::zebra()
                } else {
                    p.content
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |e, _, _, cx| {
                        e.selected_part = Some(r);
                        cx.notify();
                    }),
                )
                .child(cell(name, true))
                .child(cell(value, false))
        });
        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(p.content)
            .plain_font()
            .text_color(p.text)
            .child(header)
            .child(div().id(SharedString::from(format!("parts-body-{view}"))).flex_1().min_h_0().overflow_y_scroll().children(body))
            .into_any_element()
    }

    fn content(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.model.selected_view() != Some("Render") {
            self.drawn = None;
        }
        match self.model.selected_view() {
            Some("Pretty") | None => self.text_view(EditorText::Pretty, cx),
            Some("Raw") => self.text_view(EditorText::Raw, cx),
            Some("Hex") => self.hex.clone().into_any_element(),
            Some("Render") => self.render_view(window, cx),
            Some(view) => self.parts_view(view, cx),
        }
    }

    fn footer(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette();
        let me = cx.entity().downgrade();
        // Counted where it lies, not copied as `selected_text` would.
        let view = self.model.active_text();
        let units = if self.views[ix(view)].is_plain() {
            self.active_state().read(cx).selected_text().len_utf16()
        } else {
            self.model_text(view).get(self.selection(cx)).map_or(0, |t| t.encode_utf16().count())
        };
        let selection = MessageEditorModel::selection_label(units);
        let count = div()
            .flex()
            .when(units > 0, |d| d.gap(px(8.)))
            .plain_font()
            .child(div().text_color(p.muted).child(selection))
            .child(div().text_color(p.text).child(self.model.highlights().label.clone()));
        let step = |dir: i32| {
            let me = me.clone();
            move |window: &mut Window, cx: &mut App| {
                let _ = me.update(cx, |e, cx| e.step(dir, window, cx));
            }
        };
        let options = me.clone();
        search_bar("editor-search", &self.search)
            .tip(MessageEditorModel::SEARCH_TIP)
            .on_help(|window, cx| ui::message_dialog(window, cx, DialogKind::Info, MessageEditorModel::HELP_TITLE, MessageEditorModel::HELP_TEXT))
            .on_settings(move |_, cx| search_options(&options, cx))
            .on_prev(step(-1))
            .on_next(step(1))
            .count(count)
            .into_any_element()
    }
}

/// gpui-component's HTML view would show the `<title>` as text.
fn without_title(html: String) -> String {
    let lower = html.to_ascii_lowercase();
    match (lower.find("<title"), lower.find("</title>")) {
        (Some(a), Some(b)) if a < b => format!("{}{}", &html[..a], &html[b + "</title>".len()..]),
        _ => html,
    }
}

/// Each tick is a global setting; without a context they are off and disabled.
fn search_options(me: &WeakEntity<MessageEditor>, cx: &mut App) -> AnyElement {
    let p = palette();
    let settings = me.upgrade().and_then(|e| e.read(cx).model.context().map(|c| c.settings().clone()));
    let ticks = MessageEditorModel::SEARCH_OPTIONS.iter().enumerate().map(|(i, (label, key))| {
        let on = settings.as_ref().is_some_and(|s| s.get_bool(key, false));
        let (settings, me, key) = (settings.clone(), me.clone(), *key);
        let disabled = settings.is_none();
        ui::check(("editor-search-option", i), label, on).disabled(disabled).on_change(move |v, _, cx| {
            if let Some(s) = &settings {
                s.set_bool(key, v);
            }
            let _ = me.update(cx, |e, cx| {
                e.model.highlight_matches(0);
                e.repaint = true;
                cx.notify();
            });
        })
    });
    div().flex().flex_col().bg(p.content).border_1().border_color(p.border).pt(px(4.)).pl(px(6.)).pb(px(4.)).pr(px(10.)).children(ticks).into_any_element()
}

/// Written off the UI thread; a failure is shown under the same title.
fn save_file(title: &'static str, bytes: Vec<u8>, window: &mut Window, cx: &mut App) {
    let mut chooser = FileChooser::new();
    chooser.set_dialog_title(title);
    chooser.show_save_dialog(window, cx, move |path, window, cx| {
        let Some(path) = path else { return };
        let handle = window.window_handle();
        cx.spawn(async move |cx| {
            let p = path.clone();
            let written = cx.background_executor().spawn(async move { std::fs::write(&p, bytes) }).await;
            if let Err(err) = written {
                let text = file_error_text(true, &err, &path.to_string_lossy());
                let _ = handle.update(cx, move |_, window, cx| ui::message_dialog(window, cx, DialogKind::Error, title, text));
            }
        })
        .detach();
    });
}

struct DecodedTip(SharedString);

impl Render for DecodedTip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = palette();
        div()
            .flex()
            .gap(px(4.))
            .bg(p.text)
            .text_color(p.bg)
            .pt(px(5.))
            .pb(px(5.))
            .pl(px(8.))
            .pr(px(8.))
            .plain_font()
            .child(div().bold_font().child("Decoded:"))
            .child(self.0.clone())
    }
}

impl Render for MessageEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync(window, cx);
        let p = palette();
        let visible = self.model.views_visible();
        let title = self.title_bar(window, cx);
        let note = self.model.note().map(|n| div().pt(px(3.)).pb(px(3.)).pl(px(8.)).pr(px(8.)).plain_font().text_color(p.muted).child(n.to_string()));
        let views = visible.then(|| {
            let tabs = self.tab_row(cx);
            let content = self.content(window, cx);
            div().flex().flex_col().flex_1().min_h_0().w_full().child(tabs).child(div().flex_1().min_h_0().w_full().child(content))
        });
        let footer = visible.then(|| self.footer(cx));
        let column = div().flex().flex_col().flex_1().min_w_0().h_full().bg(p.content).child(title).children(note).children(views).children(footer);
        let dock = (self.has_dock() && !self.dock_detached).then(|| self.dock_element(window, cx));
        let left = self.model.dock_side() == DockSide::Left;
        let me = cx.entity().downgrade();
        let measure = canvas(
            move |bounds, _, cx| {
                let _ = me.update(cx, |e, _| e.width = f32::from(bounds.size.width));
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        let (west, east) = if left { (dock, None) } else { (None, dock) };
        div()
            .id("message-editor")
            .relative()
            .flex()
            .size_full()
            .bg(p.content)
            .capture_key_down(cx.listener(|e, ev: &KeyDownEvent, window, cx| e.hotkey(ev, window, cx)))
            .child(measure)
            .children(west)
            .child(column)
            .children(east)
    }
}
