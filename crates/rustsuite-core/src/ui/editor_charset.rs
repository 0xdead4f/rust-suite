//! How message bytes become text and back, and the line ends of the Pretty view, whose text has an LF
//! for each.

use crate::core::{Bytes, HttpMessage};
use encoding_rs::{EncoderResult, Encoding};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextCharset {
    /// Every byte one char, so anything round-trips.
    Latin1,
    /// Chosen only when every byte is below 0x80.
    Ascii,
    Enc(&'static Encoding),
}

/// WHATWG would read these as windows-1252.
const LATIN1: &[&str] = &[
    "iso-8859-1",
    "iso8859_1",
    "iso_8859_1",
    "iso_8859-1",
    "iso_8859-1:1987",
    "latin1",
    "l1",
    "8859_1",
    "cp819",
    "ibm819",
    "ibm-819",
    "819",
    "csisolatin1",
    "iso-ir-100",
    "iso8859-1",
];
const ASCII: &[&str] = &[
    "us-ascii",
    "ascii",
    "iso646-us",
    "us",
    "ascii7",
    "646",
    "iso_646.irv:1983",
    "iso_646.irv:1991",
    "cp367",
    "ibm367",
    "csascii",
    "default",
    "iso-ir-6",
    "ansi_x3.4-1986",
    "ansi_x3.4-1968",
];

impl TextCharset {
    pub const UTF8: TextCharset = TextCharset::Enc(encoding_rs::UTF_8);

    /// `None` for UTF-16 too: the head of a message is ASCII, so no message is all UTF-16.
    pub fn for_name(label: &str) -> Option<TextCharset> {
        let low = label.to_ascii_lowercase();
        let is = |names: &[&str]| names.contains(&low.as_str());
        if is(LATIN1) {
            return Some(TextCharset::Latin1);
        }
        if is(ASCII) {
            return Some(TextCharset::Ascii);
        }
        // WHATWG would trim white space.
        if label.trim() != label {
            return None;
        }
        Encoding::for_label_no_replacement(label.as_bytes())
            .filter(|e| ![encoding_rs::X_USER_DEFINED, encoding_rs::UTF_16BE, encoding_rs::UTF_16LE].contains(e))
            .map(TextCharset::Enc)
    }

    /// The declared charset when the message's bytes are all valid in it, else that of
    /// [`Self::unlabelled`].
    pub fn of(m: &HttpMessage) -> TextCharset {
        TextCharset::declared(m).filter(|cs| cs.is_valid(m.raw())).unwrap_or_else(|| TextCharset::unlabelled(m.raw()))
    }

    pub fn declared(m: &HttpMessage) -> Option<TextCharset> {
        TextCharset::for_name(&m.charset_name())
    }

    /// The body as a browser reads it: in its byte-order mark's charset, else the one declared.
    pub fn body_text(m: &HttpMessage) -> String {
        match Encoding::for_label(m.charset_name().as_bytes()) {
            Some(e) => e.decode(m.body()).0.into_owned(),
            None => TextCharset::unlabelled(m.body()).decode(m.body()),
        }
    }

    /// UTF-8 for bytes valid there, otherwise ISO-8859-1, whose decode never replaces anything an
    /// edit would write back.
    pub fn unlabelled(raw: &[u8]) -> TextCharset {
        if TextCharset::UTF8.is_valid(raw) { TextCharset::UTF8 } else { TextCharset::Latin1 }
    }

    /// Whether `raw` decodes in this charset with nothing malformed or unmappable.
    pub fn is_valid(self, raw: &[u8]) -> bool {
        match self {
            TextCharset::Latin1 => true,
            TextCharset::Ascii => raw.is_ascii(),
            TextCharset::Enc(e) => e.decode_without_bom_handling_and_without_replacement(raw).is_some(),
        }
    }

    /// Bytes that are not valid come out as U+FFFD; [`Self::of`] never picks such a charset.
    pub fn decode(self, raw: &[u8]) -> String {
        match self {
            TextCharset::Latin1 | TextCharset::Ascii => Bytes::str(raw),
            TextCharset::Enc(e) => e.decode_without_bom_handling(raw).0.into_owned(),
        }
    }

    /// A char the charset cannot hold goes in as its UTF-8 bytes, so it is never lost.
    pub fn encode(self, text: &str) -> Vec<u8> {
        let mut out = Vec::with_capacity(text.len() + 16);
        let utf8 = |out: &mut Vec<u8>, c: char| out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
        match self {
            TextCharset::Latin1 | TextCharset::Ascii => {
                let top = if self == TextCharset::Ascii { '\u{7f}' } else { '\u{ff}' };
                for c in text.chars() {
                    if c <= top { out.push(c as u8) } else { utf8(&mut out, c) }
                }
            }
            TextCharset::Enc(e) if e == encoding_rs::UTF_8 => out.extend_from_slice(text.as_bytes()),
            TextCharset::Enc(e) => {
                let mut enc = e.new_encoder();
                let mut rest = text;
                loop {
                    let room = enc.max_buffer_length_from_utf8_without_replacement(rest.len()).unwrap_or(rest.len() * 4 + 16);
                    out.reserve(room);
                    let (res, read) = enc.encode_from_utf8_to_vec_without_replacement(rest, &mut out, true);
                    rest = &rest[read..];
                    match res {
                        EncoderResult::InputEmpty => break,
                        EncoderResult::Unmappable(c) => utf8(&mut out, c),
                        EncoderResult::OutputFull => {}
                    }
                }
            }
        }
        out
    }
}

/// What an LF of the Pretty text stands for in the message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Eol {
    Lf,
    Cr,
    CrLf,
}

impl Eol {
    pub fn as_str(self) -> &'static str {
        match self {
            Eol::Lf => "\n",
            Eol::Cr => "\r",
            Eol::CrLf => "\r\n",
        }
    }

    pub fn lf(text: &str) -> String {
        text.replace("\r\n", "\n").replace('\r', "\n")
    }

    /// The text with an LF for each line end, and what each stands for.
    pub fn split(text: &str) -> (String, Vec<Eol>) {
        let mut ends = Vec::new();
        let mut bytes = text.bytes().peekable();
        while let Some(b) = bytes.next() {
            match b {
                b'\n' => ends.push(Eol::Lf),
                b'\r' => ends.push(if bytes.next_if_eq(&b'\n').is_some() { Eol::CrLf } else { Eol::Cr }),
                _ => {}
            }
        }
        (Self::lf(text), ends)
    }

    /// [`Self::split`] undone.
    pub fn join(text: &str, ends: &[Eol]) -> String {
        let mut out = String::with_capacity(text.len() + ends.len());
        for (i, line) in text.split('\n').enumerate() {
            if i > 0 {
                out.push_str(ends.get(i - 1).map_or("\n", |e| e.as_str()));
            }
            out.push_str(line);
        }
        out
    }
}
