//! The syntax colouring of the Pretty view, as runs over its text. Offsets are UTF-8 bytes.

use crate::core::{Bytes, Debug, HttpMessage};
use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SyntaxColour {
    Text,
    Name,
    Param,
    Value,
    Tag,
    /// Comments and declarations.
    Comment,
    String,
    Number,
}

/// A later run overrides an earlier one where they overlap.
pub type SyntaxRun = (Range<usize>, SyntaxColour);

/// A quoted string in a JSON body; `end` is one past the closing quote.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JsonSpan {
    pub start: usize,
    pub end: usize,
}

#[derive(Clone, Debug, Default)]
pub struct SyntaxRuns {
    len: usize,
    runs: Vec<SyntaxRun>,
}

impl SyntaxRuns {
    pub fn new(len: usize) -> SyntaxRuns {
        SyntaxRuns { len, runs: Vec::new() }
    }

    /// Ignored when the range is empty or runs past the text.
    pub fn style(&mut self, off: usize, len: usize, colour: SyntaxColour) {
        if len == 0 || off + len > self.len {
            return;
        }
        self.runs.push((off..off + len, colour));
    }

    /// Sorted and non-overlapping, later runs on top; bytes no run covers are left out.
    pub fn flatten(&self) -> Vec<SyntaxRun> {
        // ponytail: one colour slot per byte; fine up to MAX_DECORATE_CHARS, which bounds colouring.
        let mut at: Vec<Option<SyntaxColour>> = vec![None; self.len];
        for (r, c) in &self.runs {
            at[r.clone()].fill(Some(*c));
        }
        let mut out: Vec<SyntaxRun> = Vec::new();
        for (i, c) in at.into_iter().enumerate() {
            let Some(c) = c else { continue };
            match out.last_mut() {
                Some((r, last)) if r.end == i && *last == c => r.end = i + 1,
                _ => out.push((i..i + 1, c)),
            }
        }
        out
    }
}

fn ch(s: &str, i: usize) -> char {
    s[i..].chars().next().unwrap_or('\0')
}

fn next(s: &str, i: usize) -> usize {
    i + ch(s, i).len_utf8()
}

/// `None` when the text is longer than `MAX_DECORATE_CHARS` UTF-16 units; all plain when
/// `highlight` is off.
pub fn syntax_runs(text: &str, message: &HttpMessage, highlight: bool) -> Option<SyntaxRuns> {
    if text.len() > super::MessageEditorModel::MAX_DECORATE_CHARS && text.encode_utf16().count() > super::MessageEditorModel::MAX_DECORATE_CHARS {
        return None;
    }
    let mut runs = SyntaxRuns::new(text.len());
    runs.style(0, text.len(), SyntaxColour::Text);
    if !highlight {
        return Some(runs);
    }
    let (body_start, sep) = match text.find("\r\n\r\n") {
        Some(i) => (Some(i), 4),
        None => (text.find("\n\n"), 2),
    };
    let header_end = body_start.unwrap_or(text.len());

    let mut pos = 0;
    let mut first = true;
    while pos < header_end {
        let eol = text[pos..].find('\n').map(|i| pos + i).filter(|&e| e <= header_end).unwrap_or(header_end);
        let line_end = eol;
        if first {
            // The start line is plain; a request's query string has its names and values coloured.
            if let Some(q) = text[pos..].find('?').map(|i| pos + i)
                && message.is_request()
                && q > pos
                && q < line_end
            {
                let to = text[q..].find(' ').map(|i| q + i).filter(|&sp| sp > q && sp < line_end).unwrap_or(line_end);
                colour_pairs(&mut runs, text, q + 1, to, '&');
            }
            first = false;
        } else if let Some(colon) = text[pos..].find(':').map(|i| pos + i)
            && colon > pos
            && colon < line_end
        {
            runs.style(pos, colon - pos, SyntaxColour::Name);
            if text[pos..colon].eq_ignore_ascii_case("Cookie") {
                colour_pairs(&mut runs, text, colon + 1, line_end, ';');
            }
        }
        pos = eol + 1;
    }

    if let Some(start) = body_start {
        let body_from = start + sep;
        let body = &text[body_from.min(text.len())..];
        let ct = message.content_type();
        if ct.contains("x-www-form-urlencoded") {
            colour_pairs(&mut runs, text, body_from, text.len(), '&');
        } else {
            colour_body(&mut runs, body_from, body, &ct);
        }
    }
    Some(runs)
}

pub fn colour_body(runs: &mut SyntaxRuns, base: usize, body: &str, ct: &str) {
    colour_body_with(runs, base, body, ct, colour_json);
}

/// With the JSON colourer substitutable for tests. Colouring is decoration: a colourer that panics
/// is contained and logged, and the body shows uncoloured.
pub fn colour_body_with(runs: &mut SyntaxRuns, base: usize, body: &str, ct: &str, json: impl FnOnce(&mut SyntaxRuns, usize, &str)) {
    let result = catch_unwind(AssertUnwindSafe(|| {
        let t = Bytes::trim(body);
        if ct.contains("json") || t.starts_with('{') || t.starts_with('[') {
            json(runs, base, body);
        } else if ct.contains("xml") || ct.contains("html") || t.starts_with('<') {
            colour_markup(runs, base, body);
        }
    }));
    if let Err(e) = result {
        let msg = e.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| e.downcast_ref::<String>().cloned()).unwrap_or_else(|| "panic".to_string());
        Debug::error(&format!("syntax colouring aborted; body shown uncoloured: {msg}"), None);
    }
}

/// A linear walk: an opening quote closes at the next quote a backslash has not escaped, and an
/// unterminated final string ends the walk.
pub fn json_string_spans(body: &str) -> Vec<JsonSpan> {
    let b = body.as_bytes();
    let n = b.len();
    let mut out = Vec::new();
    let mut i = 0;
    while i < n {
        if b[i] != b'"' {
            i += 1;
            continue;
        }
        let start = i;
        i += 1;
        let mut closed = false;
        while i < n {
            let c = b[i];
            if c == b'\\' {
                i += 2;
                continue;
            }
            i += 1;
            if c == b'"' {
                closed = true;
                break;
            }
        }
        if !closed {
            break;
        }
        out.push(JsonSpan { start, end: i });
    }
    out
}

/// Keys (a string followed by a colon) as names, other strings as strings, and the numbers outside
/// them.
pub fn colour_json(runs: &mut SyntaxRuns, base: usize, body: &str) {
    let b = body.as_bytes();
    let strings = json_string_spans(body);
    for span in &strings {
        let mut after = span.end;
        while after < b.len() && char::is_whitespace(ch(body, after)) {
            after = next(body, after);
        }
        let key = after < b.len() && b[after] == b':';
        runs.style(base + span.start, span.end - span.start, if key { SyntaxColour::Name } else { SyntaxColour::String });
    }
    let mut si = 0;
    let mut i = 0;
    while i < b.len() {
        let Some(end) = number_at(b, i) else {
            i += 1;
            continue;
        };
        // Digits inside a quoted string are text, not a number.
        while si < strings.len() && strings[si].end <= i {
            si += 1;
        }
        if !(si < strings.len() && strings[si].start <= i) {
            runs.style(base + i, end - i, SyntaxColour::Number);
        }
        i = end;
    }
}

/// `None` when the char before is one of `[A-Za-z0-9_"]`.
fn number_at(b: &[u8], i: usize) -> Option<usize> {
    if i > 0 && (b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_' || b[i - 1] == b'"') {
        return None;
    }
    let digits = |from: usize| (from..b.len()).find(|&k| !b[k].is_ascii_digit()).unwrap_or(b.len());
    let mut j = if b[i] == b'-' { i + 1 } else { i };
    let end = digits(j);
    if end == j {
        return None;
    }
    j = end;
    if j + 1 < b.len() && b[j] == b'.' && b[j + 1].is_ascii_digit() {
        j = digits(j + 1);
    }
    if j < b.len() && (b[j] == b'e' || b[j] == b'E') {
        let k = if j + 1 < b.len() && (b[j + 1] == b'+' || b[j + 1] == b'-') { j + 2 } else { j + 1 };
        let e = digits(k.min(b.len()));
        if e > k {
            j = e;
        }
    }
    Some(j)
}

/// `name=value` pairs split on `separator` (`&` in a query or form, `;` in a Cookie header).
/// Separators and `=` stay plain.
pub fn colour_pairs(runs: &mut SyntaxRuns, text: &str, from: usize, to: usize, separator: char) {
    let to = to.min(text.len());
    let mut i = from;
    while i < to {
        let end = text[i..].find(separator).map(|k| i + k).filter(|&e| e <= to).unwrap_or(to);
        let mut start = i;
        while start < end && char::is_whitespace(ch(text, start)) {
            start = next(text, start);
        }
        let mut stop = end;
        while stop > start {
            let Some(last) = text[..stop].chars().next_back() else { break };
            if !char::is_whitespace(last) {
                break;
            }
            stop -= last.len_utf8();
        }
        match text[start..].find('=').map(|k| start + k).filter(|&eq| eq < stop) {
            None => runs.style(start, stop - start, SyntaxColour::Param),
            Some(eq) => {
                runs.style(start, eq - start, SyntaxColour::Param);
                runs.style(eq + 1, stop - eq - 1, SyntaxColour::Value);
            }
        }
        i = end + 1;
    }
}

pub fn colour_markup(runs: &mut SyntaxRuns, base: usize, body: &str) {
    let b = body.as_bytes();
    let n = b.len();
    let ws = |j: usize| char::is_whitespace(ch(body, j));
    let mut i = 0;
    while i < n {
        let Some(lt) = body[i..].find('<').map(|k| i + k) else { break };
        if body[lt..].starts_with("<!--") {
            let end = body[lt..].find("-->").map_or(n, |k| lt + k + 3);
            runs.style(base + lt, end - lt, SyntaxColour::Comment);
            i = end;
            continue;
        }
        if lt + 1 < n && (b[lt + 1] == b'!' || b[lt + 1] == b'?') {
            let end = body[lt..].find('>').map_or(n, |k| lt + k + 1);
            runs.style(base + lt, end - lt, SyntaxColour::Comment);
            i = end;
            continue;
        }
        let mut j = lt + 1;
        if j < n && b[j] == b'/' {
            j += 1;
        }
        let name_start = j;
        while j < n && {
            let c = ch(body, j);
            c.is_alphanumeric() || c == '-' || c == ':' || c == '_'
        } {
            j = next(body, j);
        }
        if j == name_start {
            i = lt + 1; // a bare '<' in text
            continue;
        }
        runs.style(base + name_start, j - name_start, SyntaxColour::Tag);
        while j < n && b[j] != b'>' {
            if ws(j) || b[j] == b'/' {
                j = next(body, j);
                continue;
            }
            let an = j;
            while j < n && !ws(j) && b[j] != b'=' && b[j] != b'>' && b[j] != b'/' {
                j = next(body, j);
            }
            if j > an {
                runs.style(base + an, j - an, SyntaxColour::Param);
            } else {
                j = next(body, j);
                continue;
            }
            if j < n && b[j] == b'=' {
                j += 1;
                let vs = j;
                if j < n && (b[j] == b'"' || b[j] == b'\'') {
                    let quote = b[j];
                    j = b[j + 1..].iter().position(|&c| c == quote).map_or(n, |k| j + 1 + k + 1);
                    // The quotes stay plain. An unclosed value stops before the last char.
                    let stop = if j == n { body[..n].char_indices().next_back().map_or(0, |(k, _)| k) } else { j - 1 };
                    if stop > vs + 1 {
                        runs.style(base + vs + 1, stop - vs - 1, SyntaxColour::Value);
                    }
                } else {
                    while j < n && !ws(j) && b[j] != b'>' {
                        j = next(body, j);
                    }
                    runs.style(base + vs, j - vs, SyntaxColour::Value);
                }
            }
        }
        i = j + 1;
    }
}
