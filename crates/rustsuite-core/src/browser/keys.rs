//! The keys of the keyboard as the browser wants them named.

use crate::core::Os;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub alt: bool,
    pub control: bool,
    pub meta: bool,
    pub shift: bool,
}

impl Modifiers {
    pub(super) fn bits(self) -> u8 {
        u8::from(self.alt) | u8::from(self.control) << 1 | u8::from(self.meta) << 2 | u8::from(self.shift) << 3
    }

    /// Whether the key is for a command: ⌘ on a Mac, elsewhere Ctrl.
    pub fn command(self) -> bool {
        if Os::MAC { self.meta } else { self.control }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Key {
    pub(super) key: String,
    pub(super) code: String,
    pub(super) number: u32,
    /// What it types; empty for one that types nothing.
    pub(super) text: String,
}

/// The names in the suite's own key events, in the browser's, the key's number, and what it types.
const NAMED: [(&str, &str, u32, &str); 15] = [
    ("enter", "Enter", 13, "\r"),
    ("tab", "Tab", 9, ""),
    ("escape", "Escape", 27, ""),
    ("backspace", "Backspace", 8, ""),
    ("delete", "Delete", 46, ""),
    ("insert", "Insert", 45, ""),
    ("up", "ArrowUp", 38, ""),
    ("down", "ArrowDown", 40, ""),
    ("left", "ArrowLeft", 37, ""),
    ("right", "ArrowRight", 39, ""),
    ("home", "Home", 36, ""),
    ("end", "End", 35, ""),
    ("pageup", "PageUp", 33, ""),
    ("pagedown", "PageDown", 34, ""),
    ("space", "Space", 32, " "),
];
const SIGNS: [(char, &str, u32); 11] = [
    (';', "Semicolon", 186),
    ('=', "Equal", 187),
    (',', "Comma", 188),
    ('-', "Minus", 189),
    ('.', "Period", 190),
    ('/', "Slash", 191),
    ('`', "Backquote", 192),
    ('[', "BracketLeft", 219),
    ('\\', "Backslash", 220),
    (']', "BracketRight", 221),
    ('\'', "Quote", 222),
];

/// On a Mac, with ⌘ if true, else with ⌥: what a key does, and what it does with Shift.
const MAC: [(&str, bool, &str, &str); 8] = [
    ("ArrowLeft", true, "moveToLeftEndOfLine", "moveToLeftEndOfLineAndModifySelection"),
    ("ArrowRight", true, "moveToRightEndOfLine", "moveToRightEndOfLineAndModifySelection"),
    ("ArrowUp", true, "moveToBeginningOfDocument", "moveToBeginningOfDocumentAndModifySelection"),
    ("ArrowDown", true, "moveToEndOfDocument", "moveToEndOfDocumentAndModifySelection"),
    ("Backspace", true, "deleteToBeginningOfLine", "deleteToBeginningOfLine"),
    ("ArrowLeft", false, "moveWordLeft", "moveWordLeftAndModifySelection"),
    ("ArrowRight", false, "moveWordRight", "moveWordRightAndModifySelection"),
    ("Backspace", false, "deleteWordBackward", "deleteWordBackward"),
];

impl Key {
    /// The key `name`: a character, or a name such as Enter, ArrowDown, pageup or F5. `typed` is what it types with the
    /// modifiers held, where that is not the character itself.
    pub fn named(name: &str, typed: Option<&str>) -> Option<Key> {
        let make = |key: &str, code: &str, number, text: &str| Some(Key { key: key.into(), code: code.into(), number, text: text.into() });
        if name == " " {
            return make(" ", "Space", 32, " ");
        }
        if let Some((_, key, number, text)) = NAMED.iter().find(|(ours, theirs, ..)| name.eq_ignore_ascii_case(ours) || name.eq_ignore_ascii_case(theirs)) {
            return make(if *key == "Space" { " " } else { key }, key, *number, text);
        }
        let mut chars = name.chars();
        if let (Some(c), None) = (chars.next(), chars.next()) {
            let text = typed.map_or_else(|| c.to_string(), str::to_string);
            let upper = c.to_ascii_uppercase();
            return match SIGNS.iter().find(|(sign, ..)| *sign == c) {
                Some((_, code, number)) => make(&text, code, *number, &text),
                None if c.is_ascii_alphabetic() => make(&text, &format!("Key{upper}"), upper.into(), &text),
                None if c.is_ascii_digit() => make(&text, &format!("Digit{c}"), c.into(), &text),
                // Of another layout: the character says it all.
                None => make(&text, "", 0, &text),
            };
        }
        let f = name.strip_prefix(['f', 'F'])?.parse::<u32>().ok().filter(|n| (1..=12).contains(n))?;
        make(&format!("F{f}"), &format!("F{f}"), 111 + f, "")
    }

    /// One written with its modifiers, such as Control+A or Shift+Tab.
    pub fn combined(text: &str) -> Option<(Key, Modifiers)> {
        let mut held = Modifiers::default();
        // The last part is the key; it may itself be a plus.
        let (before, last) = match text.strip_suffix('+') {
            Some(before) => (before, "+"),
            None => text.rsplit_once('+').unwrap_or(("", text)),
        };
        for part in before.split('+').filter(|part| !part.is_empty()) {
            match part.trim().to_ascii_lowercase().as_str() {
                "alt" | "option" => held.alt = true,
                "control" | "ctrl" => held.control = true,
                "meta" | "cmd" | "command" => held.meta = true,
                "shift" => held.shift = true,
                _ => return None,
            }
        }
        let last = if last.trim().is_empty() { last } else { last.trim() };
        let typed = held.shift.then(|| last.to_uppercase()).filter(|_| last.chars().count() == 1);
        Some((Key::named(last, typed.as_deref())?, held))
    }

    /// The editing the system does for this key where the browser has windows; the hidden one is told.
    pub(super) fn editing(&self, held: Modifiers) -> Option<&'static str> {
        if Os::MAC
            && let Some((.., command, selecting)) = MAC.iter().find(|(key, meta, ..)| *key == self.code && (*meta, !*meta) == (held.meta, held.alt))
        {
            return Some(if held.shift { selecting } else { command });
        }
        if !held.command() || held.alt {
            return None;
        }
        match (self.code.as_str(), held.shift) {
            ("KeyA", false) => Some("selectAll"),
            ("KeyX", false) => Some("cut"),
            ("KeyZ", false) => Some("undo"),
            ("KeyZ", true) => Some("redo"),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_known_by_either_name_and_with_what_is_held() {
        let of = |name: &str| Key::named(name, None).map(|k| (k.key, k.code, k.number, k.text));
        let key = |key: &str, code: &str, number, text: &str| Some((key.to_string(), code.to_string(), number, text.to_string()));
        assert_eq!(of("down"), key("ArrowDown", "ArrowDown", 40, ""));
        assert_eq!(of("arrowdown"), of("down"));
        assert_eq!(of("space"), key(" ", "Space", 32, " "));
        assert_eq!(of("a"), key("a", "KeyA", 65, "a"));
        assert_eq!(of("f5"), key("F5", "F5", 116, ""));
        assert_eq!(of("é"), key("é", "", 0, "é"));
        assert!(of("F13").is_none() && of("nothing").is_none() && of("").is_none());
        let (tab, held) = Key::combined("Shift+Tab").unwrap();
        assert!(tab.key == "Tab" && held == Modifiers { shift: true, ..Modifiers::default() });
        assert_eq!(Key::combined("Control++").unwrap().0.text, "+");
        assert_eq!(Key::combined("Shift+a").unwrap().0.text, "A");
        assert!(Key::combined("Hyper+a").is_none());
    }
}
