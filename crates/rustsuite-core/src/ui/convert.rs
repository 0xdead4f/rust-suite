//! The "Convert selection" transforms. URL and Base64 forms stand for bytes; the others take
//! characters as UTF-16 units, and a lone surrogate in a result becomes U+FFFD.

use super::editor_charset::TextCharset;
use crate::core::{Bytes, LENIENT_BASE64, lenient_base64_decode};
use base64::engine::GeneralPurpose;
use base64::{Engine, alphabet};

pub struct Convert;

fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

impl Convert {
    /// The characters significant in a URL, encoded by the "key characters" options.
    pub const URL_KEY: &'static str = " \"<>#%{}|\\^~[]`&=+?;/:@$,'";

    /// The bytes `s` stands for: `%XX` one, anything else (`%uXXXX` is a UTF-16 unit) its own in `cs`.
    /// `+` is kept.
    pub fn url_decode(s: &str, cs: TextCharset) -> Vec<u8> {
        let b = s.as_bytes();
        let hex = |at: usize, n: usize| {
            let digits = s.get(at..at + n).filter(|d| d.bytes().all(|c| c.is_ascii_hexdigit()))?;
            u16::from_str_radix(digits, 16).ok()
        };
        let unicode = |at: usize| if b[at..].starts_with(b"%u") || b[at..].starts_with(b"%U") { hex(at + 2, 4) } else { None };
        let mut out = Vec::with_capacity(b.len());
        let mut i = 0;
        while i < b.len() {
            let mut units = Vec::new();
            while let Some(u) = unicode(i) {
                units.push(u);
                i += 6;
            }
            if !units.is_empty() {
                out.extend(cs.encode(&String::from_utf16_lossy(&units)));
            } else if b[i] == b'%'
                && let Some(v) = hex(i + 1, 2)
            {
                out.push(v as u8);
                i += 3;
            } else {
                let end = b[i + 1..].iter().position(|&c| c == b'%').map_or(b.len(), |k| i + 1 + k);
                out.extend(cs.encode(&s[i..end]));
                i = end;
            }
        }
        out
    }

    pub fn url_encode_key_u(s: &str) -> String {
        s.encode_utf16().map(|c| if Self::kept(c) { char::from(c as u8).to_string() } else { format!("%u{c:04x}") }).collect()
    }
    pub fn url_encode_all_u(s: &str) -> String {
        s.encode_utf16().map(|c| format!("%u{c:04x}")).collect()
    }

    fn kept(c: u16) -> bool {
        (0x20..0x7f).contains(&c) && !Self::URL_KEY.contains(char::from(c as u8))
    }

    pub fn url_encode(data: &[u8], key_only: bool) -> String {
        data.iter().map(|&b| if key_only && Self::kept(u16::from(b)) { char::from(b).to_string() } else { format!("%{b:02x}") }).collect()
    }

    pub fn html_encode_key(s: &str) -> String {
        s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
    }

    pub fn html_encode_all(s: &str) -> String {
        s.encode_utf16().map(|c| format!("&#{c};")).collect()
    }

    pub fn html_encode_hex(s: &str) -> String {
        s.encode_utf16().map(|c| format!("&#x{c:x};")).collect()
    }

    /// Numeric entities, the names of Latin-1 and a few more; an entity that does not decode is left as it is.
    pub fn html_decode(s: &str) -> String {
        let u = units(s);
        let mut b = Vec::with_capacity(u.len());
        let mut i = 0;
        while i < u.len() {
            let c = u[i];
            if c != u16::from(b'&') {
                b.push(c);
                i += 1;
                continue;
            }
            // No entity is longer, and a text of many `&` must not be searched to its end for each.
            let semi = (i..u.len().min(i + 13)).find(|&k| u[k] == u16::from(b';'));
            let decoded = semi.and_then(|semi| decode_entity(&String::from_utf16_lossy(&u[i + 1..semi])).map(|d| (d, semi)));
            match decoded {
                Some((d, semi)) => {
                    b.push(d);
                    i = semi + 1;
                }
                None => {
                    b.push(c);
                    i += 1;
                }
            }
        }
        String::from_utf16_lossy(&b)
    }

    /// Of Latin-1 text its bytes, of other text its UTF-8.
    pub fn base64_encode(s: &str) -> String {
        let data = if s.chars().all(|c| c <= '\u{ff}') { Bytes::bytes(s) } else { s.as_bytes().to_vec() };
        base64::engine::general_purpose::STANDARD.encode(data)
    }

    /// Characters outside the alphabet are skipped.
    pub fn base64_decode(s: &str) -> Option<Vec<u8>> {
        let kept: String = s.chars().filter(|c| c.is_ascii_alphanumeric() || "+/=".contains(*c)).collect();
        lenient_base64_decode(&kept)
    }

    pub fn base64_url_decode(s: &str) -> Option<Vec<u8>> {
        GeneralPurpose::new(&alphabet::URL_SAFE, LENIENT_BASE64).decode(Bytes::trim(s)).ok()
    }

    /// `String.fromCharCode(97,98)`
    pub fn construct_js(s: &str) -> String {
        format!("String.fromCharCode({})", codes(s, "", "", ","))
    }
    /// `CHAR(97,98)`
    pub fn construct_mysql(s: &str) -> String {
        format!("CHAR({})", codes(s, "", "", ","))
    }
    /// `CHAR(97)+CHAR(98)`
    pub fn construct_mssql(s: &str) -> String {
        codes(s, "CHAR(", ")", "+")
    }
    /// `CHR(97)||CHR(98)`
    pub fn construct_oracle(s: &str) -> String {
        codes(s, "CHR(", ")", "||")
    }
}

fn codes(s: &str, pre: &str, post: &str, sep: &str) -> String {
    s.encode_utf16().map(|c| format!("{pre}{c}{post}")).collect::<Vec<_>>().join(sep)
}

/// The names of the characters from U+00A0 to U+00FF.
const LATIN1: [&str; 96] = [
    "nbsp", "iexcl", "cent", "pound", "curren", "yen", "brvbar", "sect", "uml", "copy", "ordf", "laquo", "not", "shy", "reg", "macr", "deg", "plusmn", "sup2", "sup3", "acute",
    "micro", "para", "middot", "cedil", "sup1", "ordm", "raquo", "frac14", "frac12", "frac34", "iquest", "Agrave", "Aacute", "Acirc", "Atilde", "Auml", "Aring", "AElig", "Ccedil",
    "Egrave", "Eacute", "Ecirc", "Euml", "Igrave", "Iacute", "Icirc", "Iuml", "ETH", "Ntilde", "Ograve", "Oacute", "Ocirc", "Otilde", "Ouml", "times", "Oslash", "Ugrave",
    "Uacute", "Ucirc", "Uuml", "Yacute", "THORN", "szlig", "agrave", "aacute", "acirc", "atilde", "auml", "aring", "aelig", "ccedil", "egrave", "eacute", "ecirc", "euml",
    "igrave", "iacute", "icirc", "iuml", "eth", "ntilde", "ograve", "oacute", "ocirc", "otilde", "ouml", "divide", "oslash", "ugrave", "uacute", "ucirc", "uuml", "yacute",
    "thorn", "yuml",
];

/// One UTF-16 unit.
fn decode_entity(ent: &str) -> Option<u16> {
    // The low 16 bits of a possibly signed value.
    if let Some(hex) = ent.strip_prefix("#x").or_else(|| ent.strip_prefix("#X")) {
        return i32::from_str_radix(hex, 16).ok().map(|v| v as u16);
    }
    if let Some(dec) = ent.strip_prefix('#') {
        return dec.parse::<i32>().ok().map(|v| v as u16);
    }
    Some(match ent {
        "lt" => '<',
        "gt" => '>',
        "amp" => '&',
        "quot" => '"',
        "apos" => '\'',
        _ => return LATIN1.iter().position(|name| *name == ent).map(|at| 0xA0 + at as u16),
    } as u16)
}
