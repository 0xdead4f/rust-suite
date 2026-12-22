//! The kinds of setting a page holds, and how a control is tied to a settings key.

use crate::core::Settings;

/// Whose setting a block is; the settings window's filter shows a page by the kinds it holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    User,
    Project,
    Both,
}

impl Kind {
    pub fn badges(self) -> &'static [&'static str] {
        match self {
            Kind::User => &["User setting"],
            Kind::Project => &["Project setting"],
            Kind::Both => &["User setting", "Project setting"],
        }
    }
}

/// An override for the project stays on, and the user's values it hides are left alone.
pub fn clear_prefix(s: &Settings, prefix: &str) {
    for k in s.keys() {
        if k.starts_with(prefix) && !Settings::is_switch(&k) {
            s.remove(&k);
        }
    }
}

pub fn radio_index(values: &[&str], current: &str) -> Option<usize> {
    values.iter().position(|v| *v == current)
}

/// The last whose text is the stored one.
pub fn combo_index(items: &[&str], current: &str) -> Option<usize> {
    items.iter().rposition(|v| *v == current)
}

/// `None` leaves the key as it was.
pub fn number_value(text: &str) -> Option<i32> {
    crate::core::Bytes::trim(text).parse::<i32>().ok()
}
