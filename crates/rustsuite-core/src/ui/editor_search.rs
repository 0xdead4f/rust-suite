//! The footer search and hover decoding. Offsets are UTF-8 bytes.

use super::convert::Convert;
use super::editor_charset::TextCharset;
use crate::core::java_regex;
use std::sync::LazyLock;

pub type TextRange = (usize, usize);

/// Plain terms are literal and overlapping matches all count; a regex that does not compile finds
/// nothing, and an empty match is skipped.
pub fn find_all(text: &str, term: &str, case_sensitive: bool, regex: bool) -> Vec<TextRange> {
    let mut out = Vec::new();
    if term.is_empty() {
        return out;
    }
    if regex {
        let Some(re) = java_regex(term, !case_sensitive, false) else { return out };
        let (mut rs, mut pos) = (0, 0);
        while let Ok(Some(m)) = re.find_from_pos(&text[rs..], pos - rs) {
            let (s, e) = (rs + m.start(), rs + m.end());
            if e > s {
                out.push((s, e));
                pos = e;
            } else if e >= text.len() {
                break;
            } else {
                rs = e + text[e..].chars().next().map_or(1, char::len_utf8);
                pos = rs;
            }
        }
        return out;
    }
    if case_sensitive {
        let mut from = 0;
        while let Some(k) = text[from..].find(term) {
            let s = from + k;
            out.push((s, s + term.len()));
            from = s + text[s..].chars().next().map_or(1, char::len_utf8);
        }
        return out;
    }
    let (hay, map) = lower_with_map(text);
    let (want, _) = lower_with_map(term);
    let mut from = 0;
    while let Some(k) = hay[from..].find(&want) {
        let s = from + k;
        out.push((map[s], map[s + want.len()]));
        from = s + hay[s..].chars().next().map_or(1, char::len_utf8);
    }
    out
}

/// `text` lower-cased char by char, with the byte offset in `text` each lowered byte came from, and
/// `text.len()` after the last.
fn lower_with_map(text: &str) -> (String, Vec<usize>) {
    let mut lower = String::with_capacity(text.len());
    let mut map = Vec::with_capacity(text.len() + 1);
    for (i, c) in text.char_indices() {
        for l in c.to_lowercase() {
            lower.push(l);
            map.extend(std::iter::repeat_n(i, l.len_utf8()));
        }
    }
    map.push(text.len());
    (lower, map)
}

static URL_ESCAPE: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new("%[0-9A-Fa-f]{2}").expect("static pattern"));
static ENTITY: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new("&(#[0-9]+|#[xX][0-9A-Fa-f]+|[A-Za-z]+);").expect("static pattern"));
static BASE64: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new("^[A-Za-z0-9+/_-]+={0,2}$").expect("static pattern"));

/// What a selection decodes to: URL encoding first, then HTML entities, then Base64 that comes out
/// as readable text. `None` when it is plain, or is under 3 or over 4096 UTF-16 units.
pub fn hover_decode(selection: Option<&str>) -> Option<String> {
    let sel = selection?.trim();
    let len = sel.encode_utf16().count();
    if !(3..=4096).contains(&len) {
        return None;
    }
    let text = |b: Vec<u8>| TextCharset::unlabelled(&b).decode(&b);
    if URL_ESCAPE.is_match(sel) {
        let d = text(Convert::url_decode(sel, TextCharset::UTF8));
        if d != sel {
            return Some(d);
        }
    }
    if ENTITY.is_match(sel) {
        let d = Convert::html_decode(sel);
        if d != sel {
            return Some(d);
        }
    }
    if len >= 8 && len % 4 != 1 && BASE64.is_match(sel) {
        let d = text(if sel.contains(['-', '_']) { Convert::base64_url_decode(sel)? } else { Convert::base64_decode(sel)? });
        if !d.is_empty() && d.chars().all(|c| matches!(c, '\n' | '\r' | '\t' | ' '..='~')) {
            return Some(d);
        }
    }
    None
}
