use crate::core::split_rows;
use crate::ui::{Eol, text_lines};
use std::any::Any;

/// The most payloads a single set will materialise.
pub const CAP: i32 = 100_000;
pub(crate) const CAP_USIZE: usize = CAP as usize;

/// A source of payload strings for one payload set.
pub trait PayloadGenerator: Any + Send + Sync {
    /// As it appears in the combo, with its leading space.
    fn label(&self) -> &'static str;

    /// Capped at [`CAP`].
    fn generate(&self) -> Vec<String>;

    /// -1 when the count is unknown or unbounded.
    fn count(&self) -> i32;

    /// The base items that the character and case substitutions work from; the rest ignore them.
    fn set_base(&mut self, _base: Vec<String>) {}
}

pub(crate) fn parse_trimmed(text: &str) -> Option<i32> {
    crate::core::Bytes::trim(text).parse::<i32>().ok()
}

pub(crate) fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

/// An unpaired surrogate becomes U+FFFD.
pub(crate) fn from_units(u: &[u16]) -> String {
    String::from_utf16_lossy(u)
}

/// Malformed UTF-8 is replaced.
pub fn read_file_lines(path: &std::path::Path) -> std::io::Result<Vec<String>> {
    let bytes = std::fs::read(path)?;
    Ok(text_lines(&String::from_utf8_lossy(&bytes)))
}

/// Trailing empty lines dropped; `""` gives `[""]`.
pub fn split_lines(text: &str) -> Vec<String> {
    split_rows(&Eol::lf(text), "\n").into_iter().map(String::from).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_split_at_every_line_end() {
        assert_eq!(text_lines("a\r\nb\rc\n"), vec!["a", "b", "c"]);
        assert_eq!(text_lines("a\n\nb"), vec!["a", "", "b"]);
        assert!(text_lines("").is_empty());
        assert_eq!(split_lines(""), vec![""]);
        assert!(split_lines("\n").is_empty());
        assert_eq!(split_lines("a\r\n\nb\n\n"), vec!["a", "", "b"]);
        assert_eq!(split_lines("x"), vec!["x"]);
    }
}
