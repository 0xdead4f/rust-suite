use super::payload_generator::{from_units, units};
use super::payload_processor::PayloadProcessor;
use crate::core::{Bytes, java_regex_cached, lenient_base64_decode};
use crate::ui::Convert;
use std::fmt::Write as _;
use std::sync::LazyLock;

/// What the payload processing rules do to a payload. A payload is bytes in Latin-1, one character a
/// byte; positions and lengths count UTF-16 units.
pub struct PayloadRules;

const URL_KEY: &str = " \"#$%&+,/:;<=>?@[\\]^`{|}";

static HTML_ENTITY: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new("&(#[xX][0-9a-fA-F]+|#[0-9]+|lt|gt|amp|quot|apos|nbsp);").expect("entity pattern"));

impl PayloadRules {
    pub const CASES: [&'static str; 4] = ["To lower case", "To upper case", "To Propername", "To ProperName"];

    pub const ENCODINGS: [&'static str; 13] = [
        "URL-encode key characters",
        "URL-encode all characters",
        "URL-encode all characters (Unicode)",
        "HTML-encode key characters",
        "HTML-encode all characters",
        "HTML-encode all characters (numeric entities)",
        "HTML-encode all characters (hex entities)",
        "Base64-encode",
        "Encode as ASCII hex",
        "Convert to JavaScript constructed string",
        "Convert to Microsoft SQL Server constructed string",
        "Convert to Oracle constructed string",
        "Convert to MySQL constructed string",
    ];

    pub const DECODINGS: [&'static str; 4] = ["URL-decode", "HTML-decode", "Base64-decode", "Decode as ASCII hex"];

    pub const RAW: [&'static str; 2] = ["Append preprocessed payload", "Prepend preprocessed payload"];

    /// In name order.
    pub fn hashes() -> Vec<String> {
        DIGESTS.iter().map(|s| s.to_string()).collect()
    }

    /// What lies outside the payload is left out.
    pub fn substring(s: &str, from: i32, length: i32) -> String {
        let u = units(s);
        let len = u.len() as i64;
        let start = i64::from(from).clamp(0, len);
        let end = start.max((start + i64::from(length.max(0))).min(len));
        from_units(&u[start as usize..end as usize])
    }

    /// The end is `from` characters back from the payload's end, and the length runs back from there.
    pub fn reverse_substring(s: &str, from: i32, length: i32) -> String {
        let u = units(s);
        let end = (u.len() as i64 - i64::from(from.max(0))).max(0);
        let start = (end - i64::from(length.max(0))).max(0);
        from_units(&u[start as usize..end as usize])
    }

    pub fn modify_case(s: &str, option: &str) -> String {
        let i = Self::CASES.iter().position(|c| *c == option).map_or(-1, |i| i as i32);
        PayloadProcessor::apply_case(s, i + 1)
    }

    pub fn match_replace(s: &str, regex: &str, with: &str) -> String {
        if regex.is_empty() {
            return s.to_string();
        }
        let Some(re) = java_regex_cached(regex, false, false) else { return s.to_string() };
        match re.try_replacen(s, 0, fancy_regex::NoExpand(with)) {
            Ok(out) => out.into_owned(),
            Err(_) => s.to_string(),
        }
    }

    pub fn encode(s: &str, how: &str) -> String {
        let mut out = String::with_capacity(s.len() * 4);
        let u = units(s);
        match how {
            "URL-encode key characters" => {
                for &c in &u {
                    if !(0x20..=0x7E).contains(&c) || URL_KEY.contains(char::from(c as u8)) {
                        let _ = write!(out, "%{:02x}", c & 0xFF);
                    } else {
                        out.push(char::from(c as u8));
                    }
                }
            }
            "URL-encode all characters" => u.iter().for_each(|c| {
                let _ = write!(out, "%{:02x}", c & 0xFF);
            }),
            "URL-encode all characters (Unicode)" => return Convert::url_encode_all_u(s),
            "HTML-encode key characters" => {
                for c in s.chars() {
                    match named(c) {
                        Some(n) => out.push_str(n),
                        None => out.push(c),
                    }
                }
            }
            "HTML-encode all characters" => u.iter().for_each(|&c| match char::from_u32(u32::from(c)).and_then(named) {
                Some(n) => out.push_str(n),
                None => {
                    let _ = write!(out, "&#x{c:x};");
                }
            }),
            "HTML-encode all characters (numeric entities)" => return Convert::html_encode_all(s),
            "HTML-encode all characters (hex entities)" => return Convert::html_encode_hex(s),
            "Base64-encode" => return Convert::base64_encode(s),
            "Encode as ASCII hex" => u.iter().for_each(|c| {
                let _ = write!(out, "{:02x}", c & 0xFF);
            }),
            "Convert to JavaScript constructed string" => return Convert::construct_js(s),
            "Convert to Microsoft SQL Server constructed string" => return Convert::construct_mssql(s),
            "Convert to Oracle constructed string" => return Convert::construct_oracle(s),
            "Convert to MySQL constructed string" => return Convert::construct_mysql(s),
            _ => out.push_str(s),
        }
        out
    }

    /// A payload that is not in the encoding named comes back as it was.
    pub fn decode(s: &str, how: &str) -> String {
        let decoded = match how {
            "URL-decode" => url_decode(s),
            "Base64-decode" => lenient_base64_decode(s.trim()).map(|b| Bytes::str(&b)),
            "Decode as ASCII hex" => hex_decode(s),
            "HTML-decode" => html_decode(s),
            _ => None,
        };
        decoded.unwrap_or_else(|| s.to_string())
    }

    pub fn hash(s: &str, algorithm: &str) -> String {
        match digest(algorithm, &Bytes::bytes(s)) {
            Some(d) => Bytes::to_hex(&d),
            None => s.to_string(),
        }
    }
}

fn named(c: char) -> Option<&'static str> {
    match c {
        '<' => Some("&lt;"),
        '>' => Some("&gt;"),
        '&' => Some("&amp;"),
        '"' => Some("&quot;"),
        '\'' => Some("&apos;"),
        _ => None,
    }
}

/// As Latin-1; `None` when an escape is malformed.
pub(crate) fn url_decode(s: &str) -> Option<String> {
    let c: Vec<char> = s.chars().collect();
    let n = c.len();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < n {
        match c[i] {
            '+' => {
                out.push(' ');
                i += 1;
            }
            '%' => {
                let mut cur = '%';
                while i + 2 < n && cur == '%' {
                    let hex: String = c[i + 1..i + 3].iter().collect();
                    let v = i32::from_str_radix(&hex, 16).ok()?;
                    if v < 0 {
                        return None;
                    }
                    out.push(char::from(v as u8));
                    i += 3;
                    if i < n {
                        cur = c[i];
                    }
                }
                if i < n && cur == '%' {
                    return None;
                }
            }
            other => {
                out.push(other);
                i += 1;
            }
        }
    }
    Some(out)
}

/// White space is skipped; `None` when it is not hex.
pub(crate) fn hex_decode(s: &str) -> Option<String> {
    let h: Vec<u8> = s
        .chars()
        .filter(|c| !matches!(c, ' ' | '\t' | '\n' | '\u{0B}' | '\u{0C}' | '\r'))
        .map(|c| if c.is_ascii_hexdigit() { Some(c as u8) } else { None })
        .collect::<Option<_>>()?;
    if !h.len().is_multiple_of(2) {
        return None;
    }
    let mut out = String::with_capacity(h.len() / 2);
    for pair in h.chunks(2) {
        let v = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
        out.push(char::from(v));
    }
    Some(out)
}

/// A numeric entity becomes one UTF-16 unit; `None` where its number overflows an `i32`.
fn html_decode(s: &str) -> Option<String> {
    let mut out: Vec<u16> = Vec::with_capacity(s.len());
    let mut last = 0;
    for caps in HTML_ENTITY.captures_iter(s) {
        let m = caps.get(0)?;
        out.extend(s[last..m.start()].encode_utf16());
        let e = &caps[1];
        match e {
            "lt" => out.push(u16::from(b'<')),
            "gt" => out.push(u16::from(b'>')),
            "amp" => out.push(u16::from(b'&')),
            "quot" => out.push(u16::from(b'"')),
            "apos" => out.push(u16::from(b'\'')),
            "nbsp" => out.push(0xA0),
            _ => {
                let v = if matches!(e.as_bytes()[1], b'x' | b'X') { i32::from_str_radix(&e[2..], 16).ok()? } else { e[1..].parse::<i32>().ok()? };
                out.push(v as u16);
            }
        }
        last = m.end();
    }
    out.extend(s[last..].encode_utf16());
    Some(from_units(&out))
}

const DIGESTS: [&str; 13] = ["MD2", "MD5", "SHA-1", "SHA-224", "SHA-256", "SHA-384", "SHA-512", "SHA-512/224", "SHA-512/256", "SHA3-224", "SHA3-256", "SHA3-384", "SHA3-512"];

/// The name is matched without regard to case, with its short aliases.
fn digest(algorithm: &str, data: &[u8]) -> Option<Vec<u8>> {
    use sha2::Digest;
    fn run<D: Digest>(data: &[u8]) -> Vec<u8> {
        D::digest(data).to_vec()
    }
    Some(match algorithm.to_ascii_uppercase().as_str() {
        "MD2" => run::<md2::Md2>(data),
        "MD5" => run::<md5::Md5>(data),
        "SHA-1" | "SHA" | "SHA1" => run::<sha1::Sha1>(data),
        "SHA-224" | "SHA224" => run::<sha2::Sha224>(data),
        "SHA-256" | "SHA256" => run::<sha2::Sha256>(data),
        "SHA-384" | "SHA384" => run::<sha2::Sha384>(data),
        "SHA-512" | "SHA512" => run::<sha2::Sha512>(data),
        "SHA-512/224" | "SHA512/224" => run::<sha2::Sha512_224>(data),
        "SHA-512/256" | "SHA512/256" => run::<sha2::Sha512_256>(data),
        "SHA3-224" => run::<sha3::Sha3_224>(data),
        "SHA3-256" => run::<sha3::Sha3_256>(data),
        "SHA3-384" => run::<sha3::Sha3_384>(data),
        "SHA3-512" => run::<sha3::Sha3_512>(data),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_digest_on_offer_runs() {
        for name in PayloadRules::hashes() {
            assert_ne!(PayloadRules::hash("abc", &name), "abc", "{name}");
        }
        assert_eq!(PayloadRules::hash("abc", "sha-1"), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(PayloadRules::hash("abc", "MD2"), "da853b0d3f88d99b30283a69e6ded6bb");
        assert_eq!(PayloadRules::hash("abc", "SHA3-256"), "3a985da74fe225b2045c172d6bd390bd855f086e3e9d525b46bfe24511431532");
        assert_eq!(PayloadRules::hash("abc", "nope"), "abc");
    }

    #[test]
    fn decoders_and_cuts_at_their_edges() {
        assert_eq!(url_decode("%+f"), Some("\u{0F}".to_string()));
        assert_eq!(url_decode("%-1"), None);
        assert_eq!(url_decode("a%4"), None);
        assert_eq!(url_decode("a+b%41"), Some("a bA".to_string()));
        assert_eq!(PayloadRules::decode("&#65601;&nbsp;", "HTML-decode"), "A\u{a0}");
        assert_eq!(PayloadRules::decode("&#x1FFFFFFFF;", "HTML-decode"), "&#x1FFFFFFFF;");
        assert_eq!(PayloadRules::decode("61 62\n63", "Decode as ASCII hex"), "abc");
        assert_eq!(PayloadRules::decode(" aGk= ", "Base64-decode"), "hi");
        assert_eq!(PayloadRules::substring("abcdef", -5, 2), "ab");
        assert_eq!(PayloadRules::reverse_substring("abcdef", 9, 2), "");
        assert_eq!(PayloadRules::match_replace("aaa", "(", "x"), "aaa");
        assert_eq!(PayloadRules::match_replace("a$b", "\\$", "$1"), "a$1b");
    }
}
