//! The `key=value` text that Settings > Save and Load settings write and read.

use indexmap::IndexMap;
use std::io;

/// Keys and values in the order they were first put.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Properties {
    entries: IndexMap<String, String>,
}

const NL: &str = if cfg!(windows) { "\r\n" } else { "\n" };

impl Properties {
    pub fn new() -> Properties {
        Properties::default()
    }

    pub fn set_property(&mut self, key: &str, value: &str) {
        self.entries.insert(key.to_string(), value.to_string());
    }

    pub fn get_property(&self, key: &str) -> Option<&str> {
        self.entries.get(key).map(String::as_str)
    }

    pub fn put_all(&mut self, pairs: &[(String, String)]) {
        for (k, v) in pairs {
            self.set_property(k, v);
        }
    }

    pub fn string_property_names(&self) -> Vec<String> {
        self.entries.keys().cloned().collect()
    }

    pub fn size(&self) -> usize {
        self.entries.len()
    }

    /// A date line follows the comment. Characters above `~` are written as they are, except in the
    /// comment, where those above U+00FF become `\uXXXX`.
    pub fn store(&self, comments: Option<&str>) -> String {
        let mut out = String::new();
        if let Some(c) = comments {
            write_comments(&mut out, c);
        }
        out.push('#');
        out.push_str(&chrono::Local::now().format("%a %b %d %H:%M:%S %Z %Y").to_string());
        out.push_str(NL);
        for (k, v) in &self.entries {
            out.push_str(&save_convert(k, true));
            out.push('=');
            out.push_str(&save_convert(v, false));
            out.push_str(NL);
        }
        out
    }

    /// `#` and `!` comment lines, `=`, `:` or white space between key and value, lines continued by an
    /// odd number of trailing backslashes. A later key replaces an earlier one; a malformed `\uXXXX` fails.
    pub fn load(text: &str) -> io::Result<Properties> {
        let mut p = Properties::new();
        for line in logical_lines(text) {
            let limit = line.len();
            let (mut key_len, mut value_start, mut has_sep, mut preceding_backslash) = (0, limit, false, false);
            while key_len < limit {
                let c = line[key_len];
                if (c == '=' || c == ':') && !preceding_backslash {
                    value_start = key_len + 1;
                    has_sep = true;
                    break;
                } else if (c == ' ' || c == '\t' || c == '\x0c') && !preceding_backslash {
                    value_start = key_len + 1;
                    break;
                }
                preceding_backslash = c == '\\' && !preceding_backslash;
                key_len += 1;
            }
            while value_start < limit {
                let c = line[value_start];
                if c != ' ' && c != '\t' && c != '\x0c' {
                    if !has_sep && (c == '=' || c == ':') {
                        has_sep = true;
                    } else {
                        break;
                    }
                }
                value_start += 1;
            }
            let key = load_convert(&line[..key_len])?;
            let value = load_convert(&line[value_start..])?;
            p.set_property(&key, &value);
        }
        Ok(p)
    }
}

impl IntoIterator for Properties {
    type Item = (String, String);
    type IntoIter = indexmap::map::IntoIter<String, String>;
    fn into_iter(self) -> Self::IntoIter {
        self.entries.into_iter()
    }
}

fn write_comments(out: &mut String, comments: &str) {
    out.push('#');
    let chars: Vec<char> = comments.chars().collect();
    let len = chars.len();
    let mut current = 0;
    while current < len {
        let c = chars[current];
        if c as u32 > 0xFF {
            push_unicode(out, c);
        } else if c == '\n' || c == '\r' {
            out.push_str(NL);
            if c == '\r' && current != len - 1 && chars[current + 1] == '\n' {
                current += 1;
            }
            if current == len - 1 || (chars[current + 1] != '#' && chars[current + 1] != '!') {
                out.push('#');
            }
        } else {
            out.push(c);
        }
        current += 1;
    }
    out.push_str(NL);
}

/// One `\uXXXX` for each UTF-16 unit.
fn push_unicode(out: &mut String, c: char) {
    let mut units = [0u16; 2];
    for u in c.encode_utf16(&mut units) {
        out.push_str(&format!("\\u{u:04X}"));
    }
}

fn save_convert(s: &str, escape_space: bool) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for (x, c) in s.chars().enumerate() {
        match c {
            '\\' => out.push_str("\\\\"),
            ' ' => {
                if x == 0 || escape_space {
                    out.push('\\');
                }
                out.push(' ');
            }
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\x0c' => out.push_str("\\f"),
            '=' | ':' | '#' | '!' => {
                out.push('\\');
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    out
}

fn load_convert(s: &[char]) -> io::Result<String> {
    let mut out = String::with_capacity(s.len());
    let mut units: Vec<u16> = Vec::new();
    let mut i = 0;
    while i < s.len() {
        let c = s[i];
        i += 1;
        if c != '\\' || i >= s.len() {
            flush_units(&mut out, &mut units);
            if c != '\\' {
                out.push(c);
            }
            continue;
        }
        let e = s[i];
        i += 1;
        if e == 'u' {
            let hex: String = s.get(i..i + 4).map(|h| h.iter().collect()).unwrap_or_default();
            let unit = (hex.len() == 4)
                .then(|| u16::from_str_radix(&hex, 16).ok())
                .flatten()
                .filter(|_| hex.chars().all(|h| h.is_ascii_hexdigit()))
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "Malformed \\uxxxx encoding."))?;
            units.push(unit);
            i += 4;
            continue;
        }
        flush_units(&mut out, &mut units);
        out.push(match e {
            't' => '\t',
            'r' => '\r',
            'n' => '\n',
            'f' => '\x0c',
            other => other,
        });
    }
    flush_units(&mut out, &mut units);
    Ok(out)
}

/// Units are gathered so that a surrogate pair decodes to its character.
fn flush_units(out: &mut String, units: &mut Vec<u16>) {
    if !units.is_empty() {
        out.extend(char::decode_utf16(units.drain(..)).map(|r| r.unwrap_or('\u{FFFD}')));
    }
}

/// Comments and blank lines left out, continued lines joined with the next one's leading space skipped.
fn logical_lines(text: &str) -> Vec<Vec<char>> {
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len();
    let is_space = |c: char| c == ' ' || c == '\t' || c == '\x0c';
    let is_eol = |c: char| c == '\n' || c == '\r';
    let mut out = Vec::new();
    let mut i = 0;
    while i < n {
        while i < n && is_space(chars[i]) {
            i += 1;
        }
        if i >= n {
            break;
        }
        if is_eol(chars[i]) {
            i += 1;
            continue;
        }
        if chars[i] == '#' || chars[i] == '!' {
            while i < n && !is_eol(chars[i]) {
                i += 1;
            }
            continue;
        }
        let mut line = Vec::new();
        loop {
            let start = i;
            while i < n && !is_eol(chars[i]) {
                i += 1;
            }
            line.extend_from_slice(&chars[start..i]);
            let backslashes = line.iter().rev().take_while(|c| **c == '\\').count();
            if backslashes % 2 == 0 {
                break;
            }
            line.pop();
            if i >= n {
                break;
            }
            i += if chars[i] == '\r' && i + 1 < n && chars[i + 1] == '\n' { 2 } else { 1 };
            while i < n && is_space(chars[i]) {
                i += 1;
            }
        }
        out.push(line);
    }
    out
}
