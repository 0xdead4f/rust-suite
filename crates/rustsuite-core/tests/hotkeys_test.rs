use rustsuite_core::core::Settings;
use rustsuite_core::ui::{HotkeyFocus, HotkeyFrame, HotkeyMenuItem, HotkeyMenuSupplier, Hotkeys, HotkeysAction, KeyPress, KeyStroke};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::{Mutex, MutexGuard};

const VK_R: i32 = 0x52;
const VK_B: i32 = 0x42;
const VK_BACK_SPACE: i32 = 0x08;
const VK_CONTROL: i32 = 0x11;

/// The settings store is the process's: the cases that read or change bindings take turns.
fn serial() -> MutexGuard<'static, ()> {
    static SERIAL: Mutex<()> = Mutex::new(());
    SERIAL.lock().unwrap_or_else(|e| e.into_inner())
}

fn press(code: i32, ctrl: bool, shift: bool) -> KeyPress {
    KeyPress { code, ctrl, shift, ..KeyPress::default() }
}

fn action(name: &str) -> &'static HotkeysAction {
    Hotkeys::ACTIONS.iter().find(|a| a.name == name).unwrap()
}

#[test]
fn a_key_press_is_named_as_the_settings_page_shows_it() {
    assert_eq!(Hotkeys::text(&press(VK_R, true, false)).as_deref(), Some("Ctrl+R"));
    assert_eq!(Hotkeys::text(&press(VK_B, true, true)).as_deref(), Some("Ctrl+Shift+B"));
    assert_eq!(Hotkeys::text(&press(VK_BACK_SPACE, true, false)).as_deref(), Some("Ctrl+Backspace"));
    assert!(Hotkeys::text(&press(VK_R, false, false)).is_none(), "a key without Control is not a hotkey");
    assert!(Hotkeys::text(&press(VK_CONTROL, true, false)).is_none(), "nor is Control on its own");
}

#[test]
fn every_default_binding_is_a_keystroke_and_no_two_actions_share_one() {
    let mut seen = HashSet::new();
    let mut names = HashSet::new();
    for a in Hotkeys::ACTIONS {
        assert!(names.insert(a.name), "listed twice: {}", a.name);
        if a.def.is_empty() {
            continue;
        }
        assert!(Hotkeys::key_stroke(a.def).is_some(), "{} has a default that is not a keystroke: {}", a.name, a.def);
        assert!(seen.insert(a.def), "{} is the default of two actions, the second being {}", a.def, a.name);
    }
    assert_eq!(Hotkeys::ACTIONS.len(), 132, "every action of the reference that a kept tool offers");
}

#[test]
fn a_rebound_action_answers_to_its_new_key_and_not_its_old_one() {
    let _turn = serial();
    let s = Settings::in_memory();
    assert_eq!(Hotkeys::bound(Some(&s), "Ctrl+R").map(|a| a.name), Some("Send to Repeater"), "the default");
    s.set("hotkey.Send to Repeater", "Ctrl+Shift+Y");
    assert!(Hotkeys::bound(Some(&s), "Ctrl+R").is_none(), "the old key is free");
    assert_eq!(Hotkeys::bound(Some(&s), "Ctrl+Shift+Y").map(|a| a.name), Some("Send to Repeater"), "the new key");
    s.remove("hotkey.Send to Repeater"); // settings outlive the object, so leave them as they were
    assert_eq!(Hotkeys::bound(Some(&s), "Ctrl+R").map(|a| a.name), Some("Send to Repeater"), "and back to the default once the binding is removed");
}

/// A component inside another that offers a context menu: the focus sees its ancestor's menu.
struct Inner<'a> {
    host_menu: Option<&'a dyn Fn() -> Option<Vec<HotkeyMenuItem>>>,
}

impl HotkeyFocus for Inner<'_> {
    fn menus(&self) -> Vec<HotkeyMenuSupplier<'_>> {
        self.host_menu.iter().map(|m| Box::new(*m) as HotkeyMenuSupplier<'_>).collect()
    }
}

#[test]
fn an_action_is_carried_out_by_the_menu_item_of_its_name_wherever_the_focus_is_inside() {
    let _turn = serial();
    let sent = Rc::new(Cell::new(0));
    let menu = {
        let sent = Rc::clone(&sent);
        move || {
            let item = {
                let sent = Rc::clone(&sent);
                // case and the ellipsis do not matter
                HotkeyMenuItem::item("Send to repeater...", move || sent.set(sent.get() + 1))
            };
            let mut off = {
                let sent = Rc::clone(&sent);
                HotkeyMenuItem::item("Send to Intruder", move || sent.set(sent.get() + 100))
            };
            off.enabled = false;
            Some(vec![HotkeyMenuItem::item("Something else", || {}), HotkeyMenuItem::menu("Send", vec![item]), off])
        }
    };
    let inner = Inner { host_menu: Some(&menu) };
    let repeater = Hotkeys::bound(Some(&Settings::in_memory()), "Ctrl+R").unwrap();
    let intruder = Hotkeys::bound(Some(&Settings::in_memory()), "Ctrl+I").unwrap();
    assert!(Hotkeys::perform(repeater, Some(&inner), None) && sent.get() == 1, "the item ran once, got {}", sent.get());
    assert!(!Hotkeys::perform(intruder, Some(&inner), None) && sent.get() == 1, "a disabled item is not run");
    assert!(!Hotkeys::perform(repeater, Some(&Inner { host_menu: None }), None), "with no menu on offer nothing happens");
}

/// A text field with its caret and selection, which carries out its own editor actions.
struct Field {
    text: String,
    caret: Cell<usize>,
    selection: Cell<(usize, usize)>,
}

impl HotkeyFocus for Field {
    fn run_editor_action(&self, kit: &str) -> bool {
        match kit {
            "caret-next-word" => {
                let rest = &self.text[self.caret.get()..];
                let word = rest.find(char::is_whitespace).unwrap_or(rest.len());
                let gap = rest[word..].find(|c: char| !c.is_whitespace()).unwrap_or(rest.len() - word);
                self.caret.set(self.caret.get() + word + gap);
                true
            }
            "select-all" => {
                self.selection.set((0, self.text.len()));
                true
            }
            _ => false,
        }
    }
}

impl Field {
    fn selected_text(&self) -> &str {
        let (a, b) = self.selection.get();
        &self.text[a..b]
    }
}

#[test]
fn a_text_field_carries_out_the_editing_actions_itself() {
    let f = Field { text: "one two three".into(), caret: Cell::new(0), selection: Cell::new((0, 0)) };
    let next = action("Go to next word");
    let all = action("Select all");
    assert!(Hotkeys::perform(next, Some(&f), None) && f.caret.get() == 4, "the caret moved a word, to {}", f.caret.get());
    assert!(Hotkeys::perform(all, Some(&f), None) && f.selected_text() == "one two three", "everything is selected");
}

#[test]
fn a_binding_parses_to_its_keystroke() {
    let b = Hotkeys::key_stroke("Ctrl+Shift+B").unwrap();
    assert_eq!((b.code, b.modifiers), (VK_B, KeyStroke::CTRL | KeyStroke::SHIFT));
    assert_eq!(Hotkeys::key_stroke("Ctrl+Backspace").map(|k| k.code), Some(VK_BACK_SPACE));
    assert_eq!(Hotkeys::key_stroke("ctrl+equals").map(|k| k.code), Some(0x3D), "case does not matter");
    assert!(Hotkeys::key_stroke("").is_none() && Hotkeys::key_stroke("  ").is_none(), "blank: none");
    assert!(Hotkeys::key_stroke("+").is_none(), "only plus signs: none");
    assert!(Hotkeys::key_stroke("Ctrl+Nonsense").is_none(), "no such key");
    // Every binding the settings page can record parses back to the key it was made from.
    for key in ["a", "z", "0", "9", "backspace", "delete", "enter", "space", "up", "f5", "f13", "pageup", "-", "=", "[", "'"] {
        let code = Hotkeys::key_code(key).unwrap();
        let text = Hotkeys::text(&press(code, true, true)).unwrap();
        assert_eq!(Hotkeys::key_stroke(&text).map(|k| k.code), Some(code), "{key} as {text}");
    }
    assert_eq!(Hotkeys::key_code("!"), Hotkeys::key_code("1"), "Shift with a digit is still the digit's key");
    assert!(Hotkeys::key_code("nonsense").is_none());
}

#[test]
fn a_menu_item_matches_without_case_or_ellipsis_and_a_submenu_never_does() {
    let menu = vec![HotkeyMenuItem::menu("Send to Repeater", vec![HotkeyMenuItem::item("Deeper", || {})]), HotkeyMenuItem::item("  SEND TO REPEATER\u{2026}  ", || {})];
    assert_eq!(Hotkeys::find(&menu, "Send to Repeater").map(|i| i.text.as_str()), Some("  SEND TO REPEATER\u{2026}  "));
    assert_eq!(Hotkeys::find(&menu, "deeper").map(|i| i.text.as_str()), Some("Deeper"), "depth first");
    assert!(Hotkeys::find(&menu, "Elsewhere").is_none());
}

/// The main window, recording what it was asked to do.
#[derive(Default)]
struct Frame {
    tools: Vec<&'static str>,
    selected: RefCell<Vec<(String, Option<String>)>>,
    fronted: Cell<i32>,
    settings: Cell<i32>,
}

impl HotkeyFrame for Frame {
    fn menu_bar(&self) -> Option<Vec<HotkeyMenuItem>> {
        None
    }
    fn select_tool(&self, tool: &str, sub: Option<&str>) -> bool {
        let known = self.tools.iter().any(|t| t.eq_ignore_ascii_case(tool));
        if known {
            self.selected.borrow_mut().push((tool.to_string(), sub.map(str::to_string)));
        }
        known
    }
    fn to_front(&self) {
        self.fronted.set(self.fronted.get() + 1);
    }
    fn open_settings(&self) {
        self.settings.set(self.settings.get() + 1);
    }
}

#[test]
fn a_go_to_action_selects_the_tool_and_its_inner_tab_and_takes_the_key_only_when_one_matched() {
    let frame = Frame { tools: vec!["proxy", "repeater"], ..Frame::default() };
    assert!(Hotkeys::perform(action("Go to Proxy > HTTP history"), None, Some(&frame)));
    assert!(Hotkeys::perform(action("Go to Repeater"), None, Some(&frame)));
    assert_eq!(*frame.selected.borrow(), vec![("Proxy".to_string(), Some("HTTP history".to_string())), ("Repeater".to_string(), None)]);
    assert_eq!(frame.fronted.get(), 2, "the window comes to the front");
    assert!(!Hotkeys::perform(action("Go to Intruder"), None, Some(&frame)), "no such tab: the key is left alone");
    assert_eq!(frame.fronted.get(), 2);
    assert!(!Hotkeys::perform(action("Go to next tab"), None, Some(&frame)), "not a tool");
    assert!(Hotkeys::perform(action("Open settings window"), None, Some(&frame)) && frame.settings.get() == 1);
    assert!(!Hotkeys::perform(action("Open settings window"), None, None), "no window, nothing to open");
}

/// A focus in the main window, whose menus are drawn in its title bar.
struct InMainFrame;

impl HotkeyFocus for InMainFrame {
    fn in_main_frame(&self) -> bool {
        true
    }
}

/// The main window with a menu model of its own, wherever it is drawn.
struct MenuFrame(Rc<Cell<i32>>);

impl HotkeyFrame for MenuFrame {
    fn menu_bar(&self) -> Option<Vec<HotkeyMenuItem>> {
        let ran = Rc::clone(&self.0);
        Some(vec![HotkeyMenuItem::menu("History", vec![HotkeyMenuItem::item("Clear history", move || ran.set(ran.get() + 1))])])
    }
    fn select_tool(&self, _tool: &str, _sub: Option<&str>) -> bool {
        false
    }
    fn to_front(&self) {}
    fn open_settings(&self) {}
}

#[test]
fn a_hotkey_reaches_the_main_menu_wherever_it_is_drawn() {
    let ran = Rc::new(Cell::new(0));
    let frame = MenuFrame(Rc::clone(&ran));
    let clear = action("Clear history");
    assert!(Hotkeys::perform(clear, Some(&InMainFrame), Some(&frame)) && ran.get() == 1, "from the main window");
    assert!(Hotkeys::perform(clear, Some(&Inner { host_menu: None }), Some(&frame)) && ran.get() == 2, "from another");
    assert!(Hotkeys::perform(clear, None, Some(&frame)) && ran.get() == 3, "with no focus");
}
