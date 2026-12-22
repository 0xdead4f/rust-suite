//! User patterns such as scope rules, kept in `java.util.regex` syntax, over `fancy_regex`.

use fancy_regex::Regex;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock};

/// `\Q...\E`, with any `\E` in the text kept literal.
pub fn regex_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 4);
    out.push_str("\\Q");
    let mut rest = s;
    while let Some(i) = rest.find("\\E") {
        out.push_str(&rest[..i]);
        out.push_str("\\E\\\\E\\Q");
        rest = &rest[i + 2..];
    }
    out.push_str(rest);
    out.push_str("\\E");
    out
}

/// Each `\Q...\E` quote (to the end of the pattern when it is not closed) becomes the escaped text.
pub fn java_regex_syntax(re: &str) -> String {
    let mut out = String::with_capacity(re.len());
    let mut rest = re;
    while let Some(i) = rest.find('\\') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        match after.chars().next() {
            Some('Q') => {
                let quoted = &after[1..];
                let (lit, tail) = match quoted.find("\\E") {
                    Some(e) => (&quoted[..e], &quoted[e + 2..]),
                    None => (quoted, ""),
                };
                out.push_str(&regex::escape(lit));
                rest = tail;
            }
            Some(c) => {
                out.push('\\');
                out.push(c);
                rest = &after[c.len_utf8()..];
            }
            None => {
                out.push('\\');
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// `None` where it does not compile. With `whole` the pattern must match all of the text.
pub fn java_regex(re: &str, case_insensitive: bool, whole: bool) -> Option<Regex> {
    let body = java_regex_syntax(re);
    let flags = if case_insensitive { "(?i)" } else { "" };
    let full = if whole { format!(r"{flags}\A(?:{body})\z") } else { format!("{flags}{body}") };
    Regex::new(&full).ok()
}

/// For rules applied to every payload.
pub fn java_regex_cached(re: &str, case_insensitive: bool, whole: bool) -> Option<Arc<Regex>> {
    // Bits above JavaPattern's flags keep these keys apart from JavaPattern::cached's.
    let key = (1 << 31) | (u32::from(case_insensitive) << 30) | (u32::from(whole) << 29);
    memo_regex(key, re, || java_regex(re, case_insensitive, whole))
}

/// Compiled patterns by (flags, source), as a few are applied to every message.
/// ponytail: cleared wholesale past 256 entries; an LRU if more patterns are ever live at once.
pub(crate) fn memo_regex(flags: u32, re: &str, compile: impl FnOnce() -> Option<Regex>) -> Option<Arc<Regex>> {
    static MEMO: LazyLock<Mutex<HashMap<String, Option<Arc<Regex>>>>> = LazyLock::new(Mutex::default);
    let key = format!("{flags}\0{re}");
    if let Some(hit) = MEMO.lock().get(&key) {
        return hit.clone();
    }
    let compiled = compile().map(Arc::new);
    let mut memo = MEMO.lock();
    if memo.len() >= 256 {
        memo.clear();
    }
    memo.insert(key, compiled.clone());
    compiled
}

/// Backtracking past the limit is no match.
pub fn java_regex_hit(re: &Regex, text: &str) -> bool {
    re.is_match(text).unwrap_or(false)
}
