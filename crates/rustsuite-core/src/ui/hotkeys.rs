//! The actions that can have a hotkey, their bindings, and carrying one out: by the menu item of
//! its name in the focus's context menu, then in the menu bar, so a new menu item needs no wiring
//! here. Text editing and tool switching have no menu item and are handled directly.

use crate::core::Settings;
use std::panic::{AssertUnwindSafe, catch_unwind};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HotkeysAction {
    pub name: &'static str,
    pub category: &'static str,
    /// Such as `Ctrl+R`; empty for none.
    pub def: &'static str,
    /// The mark shown beside the action on the settings page, or empty.
    pub icon: &'static str,
}

const fn act(name: &'static str, category: &'static str, def: &'static str, icon: &'static str) -> HotkeysAction {
    HotkeysAction { name, category, def, icon }
}

/// A key's code (see [`Hotkeys::key_code`]) and the modifiers held.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeyPress {
    pub code: i32,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    /// Command on a Mac.
    pub meta: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyStroke {
    pub code: i32,
    /// [`KeyStroke::SHIFT`], [`KeyStroke::CTRL`], ... added up.
    pub modifiers: i32,
}

impl KeyStroke {
    pub const SHIFT: i32 = 1;
    pub const CTRL: i32 = 2;
    pub const META: i32 = 4;
    pub const ALT: i32 = 8;
}

/// A menu item as the dispatcher searches it.
pub struct HotkeyMenuItem {
    pub text: String,
    pub enabled: bool,
    /// `None` for an item that runs something. Only those can match.
    pub submenu: Option<Vec<HotkeyMenuItem>>,
    pub action: Option<Box<dyn Fn()>>,
}

impl HotkeyMenuItem {
    pub fn item(text: &str, action: impl Fn() + 'static) -> HotkeyMenuItem {
        HotkeyMenuItem { text: text.to_string(), enabled: true, submenu: None, action: Some(Box::new(action)) }
    }

    pub fn menu(text: &str, items: Vec<HotkeyMenuItem>) -> HotkeyMenuItem {
        HotkeyMenuItem { text: text.to_string(), enabled: true, submenu: Some(items), action: None }
    }
}

/// A context menu offered by the focus or one of its ancestors, built only when asked.
pub type HotkeyMenuSupplier<'a> = Box<dyn Fn() -> Option<Vec<HotkeyMenuItem>> + 'a>;

pub trait HotkeyFocus {
    /// Run the text component's own editor action of this name ([`Hotkeys::editing`]); false when
    /// it has none.
    fn run_editor_action(&self, _kit: &str) -> bool {
        false
    }
    /// The focus's own first, then each ancestor's up to its window.
    fn menus(&self) -> Vec<HotkeyMenuSupplier<'_>> {
        Vec::new()
    }
    /// The menu bar of the focus's window, when it has one. For a focus in the main frame
    /// [`HotkeyFrame::menu_bar`] is searched first.
    fn window_menu_bar(&self) -> Option<Vec<HotkeyMenuItem>> {
        None
    }
    fn in_main_frame(&self) -> bool {
        false
    }
}

pub trait HotkeyFrame {
    /// Built when asked, so the items and their enable states are current.
    fn menu_bar(&self) -> Option<Vec<HotkeyMenuItem>>;
    /// Select the tool tab named `tool`, in any case, and its inner tab `sub`; false when no tab matched.
    fn select_tool(&self, tool: &str, sub: Option<&str>) -> bool;
    fn to_front(&self);
    fn open_settings(&self);
}

pub struct Hotkeys;

impl Hotkeys {
    pub const ACTIONS: &'static [HotkeysAction] = &[
        act(super::MessageActions::ASK_AI, "Send", "Ctrl+Shift+A", "sparkle"),
        act("Send to Repeater", "Send", "Ctrl+R", "send"),
        act("Send to Intruder", "Send", "Ctrl+I", "send"),
        act("Add to scope", "Scope", "", "plus"),
        act("Remove from scope", "Scope", "", "minus"),
        act("Copy URL", "Export", "", "copy"),
        act("Copy as curl command (bash)", "Export", "", "copy"),
        act("Copy links in response", "Export", "", "copy"),
        act("Delete item(s)", "Edit", "", "trash"),
        act("Save message to file", "Export", "", "save"),
        act("Save Repeater tab history", "Export", "", "save"),
        act("Add to site map", "Send", "", "sitemap"),
        act("Open response in browser", "Open in browser", "", "globe"),
        act("Open request in browser (original session)", "Open in browser", "", "globe"),
        act("Open request in browser (current session)", "Open in browser", "", "globe"),
        act("Add notes", "Annotate", "", "note"),
        act("Add highlight", "Annotate", "", "plus"),
        act("Add payload position", "Payload positions", "", ""),
        act("Backspace word", "Edit", "Ctrl+Backspace", ""),
        act("Base64 URL-decode", "Edit", "", ""),
        act("Base64 URL-encode", "Edit", "", ""),
        act("Base64-decode", "Edit", "Ctrl+Shift+B", ""),
        act("Base64-encode", "Edit", "Ctrl+B", ""),
        act("Change method", "Edit", "", ""),
        act("Change request method", "Edit", "", ""),
        act("Clear highlight", "Annotate", "", ""),
        act("Clear history", "History", "", ""),
        act("Clear log", "History", "", ""),
        act("Clear payload positions", "Payload positions", "", ""),
        act("Close all tabs", "Close", "", ""),
        act("Close all tabs in group", "Group management", "", ""),
        act("Close other tabs", "Close", "", ""),
        act("Close other tabs in group", "Group", "", ""),
        act("Close tab", "Tab", "", ""),
        act("Close tabs to the left", "Close", "", ""),
        act("Close tabs to the right", "Close", "", ""),
        act("Collapse branch", "Branch", "", ""),
        act("Copy", "Edit", "Ctrl+C", ""),
        act("Copy name", "Edit", "", ""),
        act("Copy prettified", "Edit", "Ctrl+Alt+C", ""),
        act("Cut", "Edit", "Ctrl+X", ""),
        act("Define extract grep from response", "Attack results", "", ""),
        act("Delete line", "Edit", "Ctrl+D", ""),
        act("Delete word", "Edit", "Ctrl+Delete", ""),
        act("Detach tab", "Tab management", "", ""),
        act("Done", "Annotate", "", ""),
        act("Drop", "Intercept", "", ""),
        act("Drop all intercepted messages", "Intercept", "", ""),
        act("Drop intercepted message", "Intercept", "", ""),
        act("Duplicate tab", "Tab", "", ""),
        act("Edit and resend", "WebSocket", "", ""),
        act("Edit group", "Group", "", ""),
        act("Expand branch", "Branch", "", ""),
        act("Expand requested items", "Branch", "", ""),
        act("Export as EML", "Export", "", ""),
        act("Export CSV", "Export", "", ""),
        act("For this directory", "Don't intercept requests", "", ""),
        act("For this file extension", "Don't intercept requests", "", ""),
        act("Form URL-encoded", "Edit", "", ""),
        act("Forward", "Intercept", "", ""),
        act("Forward all intercepted messages", "Intercept", "", ""),
        act("Forward intercepted message", "Intercept", "Ctrl+F", ""),
        act("Forward intercepted request and intercept the response", "Intercept", "", ""),
        act("From this host", "Don't intercept requests", "", ""),
        act("From this IP address", "Don't intercept responses", "", ""),
        act("Go back in tab history", "Table navigation", "", ""),
        act("Go forward in tab history", "Table navigation", "", ""),
        act("Go previous paragraph (with selection)", "Edit", "Ctrl+Shift+Up", ""),
        act("Go to Proxy > Match and replace", "Switch tab", "", ""),
        act("Go to AI Agent", "Switch tab", "", ""),
        act("Go to Intruder", "Switch tab", "Ctrl+Shift+1", ""),
        act("Go to item in site map", "Go to source", "", ""),
        act("Go to next paragraph", "Edit", "Ctrl+Down", ""),
        act("Go to next paragraph (with text selection)", "Edit", "Ctrl+Shift+Down", ""),
        act("Go to next tab", "Tab", "Ctrl+Equals", ""),
        act("Go to next word", "Edit", "Ctrl+Right", ""),
        act("Go to next word (with text selection)", "Edit", "Ctrl+Shift+Right", ""),
        act("Go to previous paragraph", "Edit", "Ctrl+Up", ""),
        act("Go to previous tab", "Tab", "Ctrl+Minus", ""),
        act("Go to previous word", "Edit", "Ctrl+Left", ""),
        act("Go to previous word (with text selection)", "Edit", "Ctrl+Shift+Left", ""),
        act("Go to Proxy", "Switch tab", "Ctrl+Shift+P", ""),
        act("Go to Proxy > HTTP history", "Switch tab", "", ""),
        act("Go to Proxy > Intercept", "Switch tab", "", ""),
        act("Go to Proxy > WebSockets history", "Switch tab", "", ""),
        act("Go to Repeater", "Switch tab", "Ctrl+Shift+R", ""),
        act("Go to Repeater tab", "Go to source", "", ""),
        act("Multipart", "Edit", "", ""),
        act("New group", "Move to group", "", ""),
        act("New HTTP tab", "Create", "", ""),
        act("New Intruder tab", "Create", "", ""),
        act("New tab group", "Add tab to group", "", ""),
        act("New WebSocket tab", "Create", "", ""),
        act("Next search result in editor", "Edit", "Ctrl+Period", ""),
        act("Open command palette", "Open", "Ctrl+K", ""),
        act("Open Event log", "Open", "", ""),
        act("Open search window", "Open", "", ""),
        act("Open settings window", "Open", "", ""),
        act("Paste", "Edit", "Ctrl+V", ""),
        act("Previous search result in editor", "Edit", "Ctrl+Comma", ""),
        act("Redo", "Edit", "Ctrl+Y", ""),
        act("Scrolling view", "Tab view settings", "", ""),
        act("Search", "Open", "", ""),
        act("Search in editor", "Edit", "Ctrl+S", ""),
        act("Search tab names", "Tab", "", ""),
        act("Select all", "Edit", "Ctrl+A", ""),
        act("Select response view", "Edit", "", ""),
        act("Send", "Send", "", ""),
        act("Send Repeater request", "Repeater", "Ctrl+Space", ""),
        act("Set introspection query", "API definitions", "", ""),
        act("Set legacy introspection query", "API definitions", "", ""),
        act("Show new history window", "Window", "", ""),
        act("To this IP address", "Don't intercept responses", "", ""),
        act("Toggle between last-used body encodings", "Edit", "", ""),
        act("Toggle display non-printable characters", "Edit", "", ""),
        act("Toggle hide uninteresting headers", "Edit", "", ""),
        act("Toggle interception on/off", "Intercept", "Ctrl+T", ""),
        act("Toggle line wrapping", "Edit", "", ""),
        act("Toggle live URL-encoding", "Edit", "", ""),
        act("Toggle prettify", "Edit", "", ""),
        act("Toggle side panel", "Open", "", ""),
        act("Toggle tab view", "Tab view settings", "", ""),
        act("Undo", "Edit", "Ctrl+Z", ""),
        act("Ungroup tabs", "Group management", "", ""),
        act("URL-decode", "Edit", "Ctrl+Shift+U", ""),
        act("URL-encode all characters", "Edit", "", ""),
        act("URL-encode all characters (Unicode)", "Edit", "", ""),
        act("URL-encode key characters", "Edit", "Ctrl+U", ""),
        act("URL-encode key characters (Unicode)", "Edit", "", ""),
        act("With this content type", "Don't intercept responses", "", ""),
        act("With this response code", "Don't intercept responses", "", ""),
        act("Wrapped view", "Tab view settings", "", ""),
    ];

    /// Actions a text component carries out itself, by the name of its editor action.
    const EDITING: [(&'static str, &'static str); 20] = [
        ("Copy", "copy-to-clipboard"),
        ("Cut", "cut-to-clipboard"),
        ("Paste", "paste-from-clipboard"),
        ("Select all", "select-all"),
        ("Go to next word", "caret-next-word"),
        ("Go to previous word", "caret-previous-word"),
        ("Go to next word (with text selection)", "selection-next-word"),
        ("Go to previous word (with text selection)", "selection-previous-word"),
        ("Go to next paragraph", "caret-end-paragraph"),
        ("Go to previous paragraph", "caret-begin-paragraph"),
        ("Go to next paragraph (with text selection)", "selection-end-paragraph"),
        ("Go previous paragraph (with selection)", "selection-begin-paragraph"),
        ("Delete word", "delete-next-word"),
        ("Backspace word", "delete-previous-word"),
        ("Undo", "rustsuite-undo"),
        ("Redo", "rustsuite-redo"),
        ("Delete line", "rustsuite-delete-line"),
        ("Search in editor", "rustsuite-search"),
        ("Next search result in editor", "rustsuite-search-next"),
        ("Previous search result in editor", "rustsuite-search-previous"),
    ];

    pub fn editing(name: &str) -> Option<&'static str> {
        Self::EDITING.iter().find(|(n, _)| *n == name).map(|(_, kit)| *kit)
    }

    pub fn key(a: &HotkeysAction) -> String {
        format!("hotkey.{}", a.name)
    }

    /// As text such as Ctrl+Shift+B; empty for none.
    pub fn binding(s: Option<&Settings>, a: &HotkeysAction) -> String {
        match s {
            None => a.def.to_string(),
            Some(s) => s.get(&Self::key(a), a.def),
        }
    }

    pub fn binding_of(s: Option<&Settings>, name: &str) -> String {
        Self::ACTIONS.iter().find(|a| a.name.eq_ignore_ascii_case(name)).map(|a| Self::binding(s, a)).unwrap_or_default()
    }

    /// The keystroke of a binding's text, or `None` when it has none.
    pub fn key_stroke(binding: &str) -> Option<KeyStroke> {
        let mut parts = binding.rsplit('+');
        let code = named_code(parts.next()?)?;
        let mut modifiers = 0;
        for p in parts {
            modifiers |= match p.to_ascii_lowercase().as_str() {
                "ctrl" => KeyStroke::CTRL,
                "shift" => KeyStroke::SHIFT,
                "alt" => KeyStroke::ALT,
                "meta" => KeyStroke::META,
                _ => return None,
            };
        }
        Some(KeyStroke { code, modifiers })
    }

    /// A key press as binding text, or `None` when it is not a hotkey (no Control, or a modifier on
    /// its own). Command counts as Control, so a binding always says `Ctrl`.
    pub fn text(e: &KeyPress) -> Option<String> {
        if !e.ctrl && !e.meta {
            return None;
        }
        let key = Self::key_name(e.code)?;
        Some(format!("Ctrl+{}{}{key}", if e.shift { "Shift+" } else { "" }, if e.alt { "Alt+" } else { "" }))
    }

    /// `None` for a modifier on its own.
    pub fn key_name(code: i32) -> Option<String> {
        match code {
            0x30..=0x39 | 0x41..=0x5A => Some(char::from(code as u8).to_string()),
            0x70..=0x7B => Some(format!("F{}", code - 0x70 + 1)),
            0xF000..=0xF00B => Some(format!("F{}", code - 0xF000 + 13)),
            _ => KEYS.iter().find(|(c, _)| *c == code).map(|(_, name)| name.to_string()),
        }
    }

    /// The code of a key by the name GPUI gives it. Shift with a digit may come as its symbol on a US
    /// layout (`!` for 1); that is the digit's key too.
    pub fn key_code(gpui_key: &str) -> Option<i32> {
        let k = gpui_key.to_lowercase();
        let mut chars = k.chars();
        if let (Some(c), None) = (chars.next(), chars.next()) {
            let code = match c {
                'a'..='z' => c.to_ascii_uppercase() as i32,
                '0'..='9' => c as i32,
                ')' => 0x30,
                '!' => 0x31,
                '@' => 0x32,
                '#' => 0x33,
                '$' => 0x34,
                '%' => 0x35,
                '^' => 0x36,
                '&' => 0x37,
                '*' => 0x38,
                '(' => 0x39,
                ' ' => 0x20,
                ',' | '<' => 0x2C,
                '-' | '_' => 0x2D,
                '.' | '>' => 0x2E,
                '/' | '?' => 0x2F,
                ';' | ':' => 0x3B,
                '=' | '+' => 0x3D,
                '[' | '{' => 0x5B,
                '\\' | '|' => 0x5C,
                ']' | '}' => 0x5D,
                '`' | '~' => 0xC0,
                '\'' | '"' => 0xDE,
                _ => return None,
            };
            return Some(code);
        }
        if let Some(code) = k.strip_prefix('f').and_then(f_key) {
            return Some(code);
        }
        Some(match k.as_str() {
            "backspace" => 0x08,
            "tab" => 0x09,
            "enter" => 0x0A,
            "escape" => 0x1B,
            "space" => 0x20,
            "pageup" => 0x21,
            "pagedown" => 0x22,
            "end" => 0x23,
            "home" => 0x24,
            "left" => 0x25,
            "up" => 0x26,
            "right" => 0x27,
            "down" => 0x28,
            "delete" => 0x7F,
            "insert" => 0x9B,
            "shift" => 0x10,
            "control" => 0x11,
            "alt" => 0x12,
            "platform" | "cmd" | "meta" => 0x9D,
            _ => return None,
        })
    }

    pub fn bound(s: Option<&Settings>, binding: &str) -> Option<&'static HotkeysAction> {
        Self::ACTIONS.iter().find(|a| binding.eq_ignore_ascii_case(&Self::binding(s, a)))
    }

    /// Carry an action out for the component with the focus; false when nothing here can.
    pub fn perform(a: &HotkeysAction, focus: Option<&dyn HotkeyFocus>, frame: Option<&dyn HotkeyFrame>) -> bool {
        let name = a.name;
        if let Some(f) = focus
            && let Some(kit) = Self::editing(name)
            && f.run_editor_action(kit)
        {
            return true;
        }
        if let Some(f) = focus {
            for menu in f.menus() {
                // A menu that fails to build counts as no menu.
                let built = catch_unwind(AssertUnwindSafe(&menu)).ok().flatten();
                if let Some(root) = built
                    && click(Self::find(&root, name))
                {
                    return true;
                }
            }
        }
        let window_bar = match focus {
            None => frame.and_then(|f| f.menu_bar()),
            // The main frame's menus are searched wherever they are drawn, the title bar included.
            Some(f) if f.in_main_frame() => frame.and_then(|fr| fr.menu_bar()).or_else(|| f.window_menu_bar()),
            Some(f) => f.window_menu_bar(),
        };
        if let Some(bar) = &window_bar
            && click(Self::find(bar, name))
        {
            return true;
        }
        if let Some(frame) = frame {
            let in_frame = focus.is_none_or(|f| f.in_main_frame());
            if !in_frame
                && let Some(bar) = frame.menu_bar()
                && click(Self::find(&bar, name))
            {
                return true;
            }
            if name.starts_with("Go to ") && !["tab", "item", "paragraph", "word"].iter().any(|w| name.contains(w)) {
                let tool = &name[6..];
                // When no tab matched, the key is left alone.
                let (tool, sub) = match tool.find(" > ") {
                    Some(at) => (&tool[..at], Some(&tool[at + 3..])),
                    None => (tool, None),
                };
                if !frame.select_tool(tool, sub) {
                    return false;
                }
                frame.to_front();
                return true;
            }
            if name == "Open settings window" {
                frame.open_settings();
                return true;
            }
        }
        false
    }

    /// The first item of this name, depth first, compared without case or a trailing ellipsis. A
    /// submenu itself never matches.
    pub fn find<'m>(root: &'m [HotkeyMenuItem], name: &str) -> Option<&'m HotkeyMenuItem> {
        let want = plain(name);
        for child in root {
            if child.submenu.is_none() && want == plain(&child.text) {
                return Some(child);
            }
            if let Some(items) = &child.submenu
                && let Some(deeper) = Self::find(items, name)
            {
                return Some(deeper);
            }
        }
        None
    }
}

fn click(item: Option<&HotkeyMenuItem>) -> bool {
    let Some(item) = item.filter(|i| i.enabled) else { return false };
    if let Some(run) = &item.action {
        run();
    }
    true
}

fn plain(s: &str) -> String {
    let mut t = s.trim().to_lowercase();
    while t.ends_with('.') || t.ends_with('\u{2026}') {
        t.pop();
        let kept = t.trim_end_matches(char::is_whitespace).len();
        t.truncate(kept);
    }
    t
}

/// F1 to F24, given the number.
fn f_key(n: &str) -> Option<i32> {
    match n.parse::<i32>().ok()? {
        n @ 1..=12 => Some(0x70 + n - 1),
        n @ 13..=24 => Some(0xF000 + n - 13),
        _ => None,
    }
}

/// A key by its name in a binding, in any case.
fn named_code(name: &str) -> Option<i32> {
    match name.as_bytes() {
        [c] if c.is_ascii_alphanumeric() => Some(i32::from(c.to_ascii_uppercase())),
        [b'f' | b'F', ..] => f_key(&name[1..]),
        _ => KEYS.iter().find(|(_, n)| n.eq_ignore_ascii_case(name)).map(|(code, _)| *code),
    }
}

/// The keys besides the letters, the digits, F1 to F24 and the modifiers: code, and name in a binding.
const KEYS: &[(i32, &str)] = &[
    (0x08, "Backspace"),
    (0x09, "Tab"),
    (0x0A, "Enter"),
    (0x1B, "Escape"),
    (0x20, "Space"),
    (0x21, "Page_up"),
    (0x22, "Page_down"),
    (0x23, "End"),
    (0x24, "Home"),
    (0x25, "Left"),
    (0x26, "Up"),
    (0x27, "Right"),
    (0x28, "Down"),
    (0x2C, "Comma"),
    (0x2D, "Minus"),
    (0x2E, "Period"),
    (0x2F, "Slash"),
    (0x3B, "Semicolon"),
    (0x3D, "Equals"),
    (0x5B, "Open_bracket"),
    (0x5C, "Back_slash"),
    (0x5D, "Close_bracket"),
    (0x7F, "Delete"),
    (0x9B, "Insert"),
    (0xC0, "Back_quote"),
    (0xDE, "Quote"),
];
