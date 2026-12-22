//! The editor's right-click menu, and the suite hotkeys as they reach the editor.

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::component::input::{
    Copy, Cut, DeleteToNextWordEnd, DeleteToPreviousWordStart, MoveEnd, MoveHome, MoveToNextWord, MoveToPreviousWord, Paste, Redo, SelectAll, SelectToEndOfLine,
    SelectToNextWordEnd, SelectToPreviousWordStart, SelectToStartOfLine, Undo,
};
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::*;

use std::sync::Arc;

use rustsuite_core::core::{Settings, SuiteContext};
use rustsuite_core::ui::{EditorAction, EditorMenuEntry, EditorMenuIcon, HotkeyFocus, HotkeyMenuItem, HotkeyMenuSupplier, Hotkeys, KeyStroke, MenuAccel, MessageActions};

use super::MessageEditor;
use crate::glyphs::{self, Glyph};
use crate::theme::palette;
use crate::ui::text;

fn icon(kind: EditorMenuIcon) -> Glyph {
    let c = palette().icon;
    match kind {
        EditorMenuIcon::Sparkle => glyphs::sparkle(15.0, c),
        EditorMenuIcon::Swap => glyphs::swap(15.0, c),
        EditorMenuIcon::Scissors => glyphs::scissors(15.0, c),
        EditorMenuIcon::Clipboard => glyphs::clipboard(15.0, c),
        EditorMenuIcon::Copy => glyphs::copy(15.0, c),
        EditorMenuIcon::Save => glyphs::save(15.0, c),
    }
}

/// "⌘X" on macOS, "Ctrl+Shift+B" elsewhere; `None` when the hotkey is bound to nothing.
pub(super) fn accel_text(accel: &MenuAccel, settings: Option<&Settings>) -> Option<String> {
    match accel {
        MenuAccel::Mask(c) => Some(keys_text(if cfg!(target_os = "macos") { KeyStroke::META } else { KeyStroke::CTRL }, &c.to_ascii_uppercase().to_string())),
        MenuAccel::Hotkey(name) => key_stroke_text(&Hotkeys::key_stroke(&Hotkeys::binding_of(settings, name))?),
    }
}

/// A key press as a menu shows it: the modifier symbols then the key on macOS ("⌘X"),
/// "Ctrl+Shift+B" elsewhere. `None` for a key without a name.
pub fn key_stroke_text(ks: &KeyStroke) -> Option<String> {
    Some(keys_text(ks.modifiers, &Hotkeys::key_name(ks.code)?))
}

fn keys_text(mods: i32, key: &str) -> String {
    let names = [(KeyStroke::CTRL, "⌃", "Ctrl"), (KeyStroke::ALT, "⌥", "Alt"), (KeyStroke::SHIFT, "⇧", "Shift"), (KeyStroke::META, "⌘", "Meta")];
    let held = names.iter().filter(|(bit, _, _)| mods & bit != 0);
    if cfg!(target_os = "macos") { held.map(|(_, sym, _)| *sym).chain([key]).collect() } else { held.map(|(_, _, name)| *name).chain([key]).collect::<Vec<_>>().join("+") }
}

/// A row of a menu without icons, with its key, if it has one, at the right. Those of the agent stand out.
pub fn keyed_row(label: impl Into<SharedString>, accel: Option<String>) -> PopupMenuItem {
    let label = label.into();
    let marked = [MessageActions::ASK_AI, MessageActions::AI_SCAN].contains(&&*label);
    row(label, accel, marked)
}

fn row(label: SharedString, accel: Option<String>, marked: bool) -> PopupMenuItem {
    if accel.is_none() && !marked {
        return PopupMenuItem::new(label);
    }
    let (name, accel) = (label.clone(), accel.map(SharedString::from));
    PopupMenuItem::element(move |_, _| {
        let sparkle = marked.then(|| glyphs::sparkle(14.0, palette().accent));
        let label = div().flex().items_center().gap(px(6.)).children(sparkle).child(text(label.clone()));
        div().flex().flex_1().justify_between().gap(px(24.)).child(label).children(accel.clone().map(|a| div().text_color(palette().muted).child(text(a))))
    })
    .accessibility_label(name)
}

/// Adds the rows for `tools`, some of [`MessageActions::EXCHANGE`], as the first of a menu that has no model of its own.
/// Nothing for those there are not. `hand` gives what the menu is about to the tool named; the owner of the menu also
/// runs it for the key of "Ask AI" ([`asks_ai`]).
pub fn exchange_rows(mut menu: PopupMenu, ctx: &SuiteContext, tools: &[&'static str], hand: impl Fn(&'static str, &mut App) + 'static) -> PopupMenu {
    let (sinks, hand) = (ctx.sink_names(), Rc::new(hand));
    let there: Vec<_> = tools.iter().copied().filter(|t| sinks.iter().any(|s| s == t)).collect();
    for tool in &there {
        let (tool, hand, label) = (*tool, hand.clone(), MessageActions::send_label(tool));
        let key = accel_text(&MenuAccel::Hotkey(label.clone()), Some(ctx.settings()));
        menu = menu.item(keyed_row(label, key).on_click(move |_, _, cx| hand(tool, cx)));
    }
    if there.is_empty() { menu } else { menu.separator() }
}

/// Whether `e` is the key bound to "Ask AI".
pub fn asks_ai(ctx: &SuiteContext, e: &KeyDownEvent) -> bool {
    let pressed = crate::ui::key_press(&e.keystroke).and_then(|p| Hotkeys::text(&p));
    pressed.and_then(|p| Hotkeys::bound(Some(ctx.settings()), &p)).is_some_and(|a| a.name == MessageActions::ASK_AI)
}

pub(super) fn build(menu: PopupMenu, editor: WeakEntity<MessageEditor>, window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
    let Some(ed) = editor.upgrade() else { return menu };
    let (entries, settings) = {
        let e = ed.read(cx);
        (e.model.build_menu(&e.menu_env(cx)), e.model.context().map(|c| c.settings().clone()))
    };
    fill(menu, &entries, &editor, settings, window, cx)
}

fn fill(
    mut menu: PopupMenu,
    entries: &[EditorMenuEntry],
    editor: &WeakEntity<MessageEditor>,
    settings: Option<Arc<Settings>>,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    for entry in entries {
        menu = match entry {
            EditorMenuEntry::Separator => menu.separator(),
            EditorMenuEntry::Item(item) => {
                let row = row(item.label.clone().into(), item.accel.as_ref().and_then(|a| accel_text(a, settings.as_deref())), false);
                let row = match item.icon {
                    Some(kind) => row.icon(icon(kind).icon()),
                    None => row,
                };
                let row = match item.checked {
                    Some(on) => row.checked(on),
                    None => row,
                };
                let (action, editor) = (item.action.clone(), editor.clone());
                menu.item(row.on_click(move |_, window, cx| {
                    let _ = editor.update(cx, |e, cx| e.run_action(&action, window, cx));
                }))
            }
            EditorMenuEntry::Submenu { label, enabled: true, entries } => {
                let (entries, editor, settings) = (entries.clone(), editor.clone(), settings.clone());
                menu.submenu(label.clone(), window, cx, move |m, window, cx| fill(m, &entries, &editor, settings.clone(), window, cx))
            }
            EditorMenuEntry::Submenu { label, enabled: false, .. } => {
                let empty = PopupMenu::build(window, cx, |m, _, _| m);
                menu.item(PopupMenuItem::submenu(label.clone(), empty).disabled(true))
            }
        };
    }
    menu
}

/// An editor kit of the focused text, or a menu item's action.
#[derive(Clone)]
pub(super) enum Chosen {
    Kit(String),
    Action(EditorAction),
}

struct Focus {
    /// The focus is in a text; `editable_text` when that is an editable Pretty or Raw view, which
    /// alone take the `rustsuite-*` kits.
    text: bool,
    editable_text: bool,
    menu: Vec<EditorMenuEntry>,
    chosen: Rc<RefCell<Option<Chosen>>>,
}

impl HotkeyFocus for Focus {
    fn run_editor_action(&self, kit: &str) -> bool {
        // The search is the whole editor's, so it goes from the hex view or the Inspector too.
        if !kit.starts_with("rustsuite-search") && (!self.text || (kit.starts_with("rustsuite-") && !self.editable_text)) {
            return false;
        }
        *self.chosen.borrow_mut() = Some(Chosen::Kit(kit.to_string()));
        true
    }

    fn menus(&self) -> Vec<HotkeyMenuSupplier<'_>> {
        vec![Box::new(|| Some(hotkey_items(&self.menu, &self.chosen)))]
    }
}

/// Choosing an item records its action.
fn hotkey_items(entries: &[EditorMenuEntry], chosen: &Rc<RefCell<Option<Chosen>>>) -> Vec<HotkeyMenuItem> {
    entries
        .iter()
        .filter_map(|e| match e {
            EditorMenuEntry::Separator => None,
            EditorMenuEntry::Item(item) => {
                let (action, chosen) = (item.action.clone(), chosen.clone());
                Some(HotkeyMenuItem::item(&item.label, move || *chosen.borrow_mut() = Some(Chosen::Action(action.clone()))))
            }
            EditorMenuEntry::Submenu { label, enabled, entries } => {
                let mut m = HotkeyMenuItem::menu(label, hotkey_items(entries, chosen));
                m.enabled = *enabled;
                Some(m)
            }
        })
        .collect()
}

/// `None` when the key is not a hotkey or nothing here carries it out.
pub(super) fn hotkey(editor: &MessageEditor, e: &KeyDownEvent, text: bool, editable_text: bool, cx: &App) -> Option<Chosen> {
    let press = crate::ui::key_press(&e.keystroke)?;
    let settings = editor.model.context().map(|c| c.settings().clone());
    let action = Hotkeys::bound(settings.as_deref(), &Hotkeys::text(&press)?)?;
    let chosen = Rc::new(RefCell::new(None));
    let focus = Focus { text, editable_text, menu: editor.model.build_menu(&editor.menu_env(cx)), chosen: chosen.clone() };
    if !Hotkeys::perform(action, Some(&focus), None) {
        return None;
    }
    chosen.take()
}

pub fn kit_action(kit: &str) -> Option<Box<dyn Action>> {
    Some(match kit {
        "copy-to-clipboard" => Box::new(Copy),
        "cut-to-clipboard" => Box::new(Cut),
        "paste-from-clipboard" => Box::new(Paste),
        "select-all" => Box::new(SelectAll),
        "caret-next-word" => Box::new(MoveToNextWord),
        "caret-previous-word" => Box::new(MoveToPreviousWord),
        "selection-next-word" => Box::new(SelectToNextWordEnd),
        "selection-previous-word" => Box::new(SelectToPreviousWordStart),
        "caret-end-paragraph" => Box::new(MoveEnd),
        "caret-begin-paragraph" => Box::new(MoveHome),
        "selection-end-paragraph" => Box::new(SelectToEndOfLine),
        "selection-begin-paragraph" => Box::new(SelectToStartOfLine),
        "delete-next-word" => Box::new(DeleteToNextWordEnd),
        "delete-previous-word" => Box::new(DeleteToPreviousWordStart),
        "rustsuite-undo" => Box::new(Undo),
        "rustsuite-redo" => Box::new(Redo),
        _ => return None,
    })
}
