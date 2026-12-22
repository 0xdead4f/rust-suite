use std::fmt::Write as _;

/// Helpers for raw bytes, and for text with one char per byte (Latin-1).
pub struct Bytes;

impl Bytes {
    pub const CRLF: &'static [u8] = b"\r\n";
    pub const CRLF2: &'static [u8] = b"\r\n\r\n";

    /// An empty pattern is never found.
    pub fn index_of(data: &[u8], pattern: &[u8]) -> Option<usize> {
        Self::index_of_from(data, pattern, 0)
    }

    pub fn index_of_from(data: &[u8], pattern: &[u8], from: usize) -> Option<usize> {
        if pattern.is_empty() || from >= data.len() {
            return None;
        }
        memchr::memmem::find(&data[from..], pattern).map(|i| i + from)
    }

    pub fn index_of_ignore_case(data: &[u8], pattern: &[u8], from: usize) -> Option<usize> {
        if pattern.is_empty() || from >= data.len() {
            return None;
        }
        data[from..].windows(pattern.len()).position(|w| w.eq_ignore_ascii_case(pattern)).map(|i| i + from)
    }

    pub fn concat(parts: &[&[u8]]) -> Vec<u8> {
        parts.concat()
    }

    /// Clamped to the array.
    pub fn slice(data: &[u8], from: usize, to: usize) -> Vec<u8> {
        let a = from.min(data.len());
        let b = to.min(data.len()).max(a);
        data[a..b].to_vec()
    }

    /// Latin-1 maps bytes to chars one to one, so round trips are lossless.
    pub fn str(b: &[u8]) -> String {
        b.iter().map(|&c| c as char).collect()
    }

    /// A char above U+00FF becomes `?`.
    pub fn bytes(s: &str) -> Vec<u8> {
        s.chars().map(|c| u8::try_from(c).unwrap_or(b'?')).collect()
    }

    /// Text whose chars are bytes, read as the UTF-8 those bytes may be.
    pub fn utf8(s: &str) -> String {
        String::from_utf8_lossy(&Self::bytes(s)).into_owned()
    }

    pub fn is_printable_text(data: &[u8], limit: usize) -> bool {
        data.iter().take(limit).all(|&v| matches!(v, 9 | 10 | 13 | 32..=126))
    }

    pub fn to_hex(b: &[u8]) -> String {
        let mut sb = String::with_capacity(b.len() * 2);
        for x in b {
            let _ = write!(sb, "{x:02x}");
        }
        sb
    }

    /// Strips every char at or below U+0020, and no other white space, unlike `str::trim`.
    pub fn trim(s: &str) -> &str {
        s.trim_matches(|c: char| c <= ' ')
    }
}
