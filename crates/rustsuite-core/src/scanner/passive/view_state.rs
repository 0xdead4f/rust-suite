//! Rules on the state that ASP.NET and JavaServer Faces keep in the page, and what reads ASP.NET's.

use std::collections::HashMap;
use std::fmt::{Arguments, Write as _};
use std::io::Read as _;
use std::net::Ipv4Addr;
use std::sync::LazyLock;

use base64::Engine as _;
use base64::engine::general_purpose::{GeneralPurpose, NO_PAD};
use flate2::read::GzDecoder;
use indexmap::IndexSet;
use memchr::memmem;
use regex::Regex;

use super::Rule;
use crate::core::Bytes;
use crate::scanner::{Confidence, Exchange, Hit, Html, Kind, Maturity, Severity, Threshold};

pub static RULES: &[Rule] = &[
    Rule { id: 10032, name: "Viewstate", maturity: Maturity::Release, check: view_state },
    Rule { id: 90001, name: "Insecure JSF ViewState", maturity: Maturity::Release, check: jsf_view_state },
];

/// How much the compressed view states of one page may unpack to.
const MAX_UNPACKED: u64 = 16 << 20;
/// How deep the objects of a view state may be in one another.
const MAX_DEPTH: usize = 200;

const VIEW_STATE: Kind = Kind {
    id: "10032",
    name: "Viewstate",
    risk: Severity::Medium,
    confidence: Confidence::Firm,
    description: "",
    solution: "Verify the provided information isn't confidential.",
    references: &[],
    cwe: 642,
    wasc: 14,
};

static ADDRESSES: Kind = Kind {
    id: "10032-1",
    name: "Potential IP Addresses Found in the Viewstate",
    description: "Potential IP addresses were found being serialized in the viewstate field.",
    ..VIEW_STATE
};

static EMAILS: Kind =
    Kind { id: "10032-2", name: "Emails Found in the Viewstate", description: "Email addresses were found being serialized in the viewstate field.", ..VIEW_STATE };

static OLD_VERSION: Kind = Kind {
    id: "10032-3",
    name: "Old Asp.Net Version in Use",
    risk: Severity::Low,
    description: "This website uses ASP.NET version 1.0 or 1.1.",
    solution: "Ensure the engaged framework is still supported by Microsoft.",
    ..VIEW_STATE
};

static NO_MAC_UNSURE: Kind = Kind {
    id: "10032-4",
    name: "Viewstate without MAC Signature (Unsure)",
    confidence: Confidence::Tentative,
    description: "This website uses ASP.NET's Viewstate but maybe without any MAC.",
    ..NO_MAC_SURE
};

static NO_MAC_SURE: Kind = Kind {
    id: "10032-5",
    name: "Viewstate without MAC Signature (Sure)",
    risk: Severity::High,
    description: "This website uses ASP.NET's Viewstate but without any MAC.",
    solution: "Ensure the MAC is set for all pages on this website.",
    references: &["https://learn.microsoft.com/en-us/previous-versions/msp-n-p/ff649308(v=pandp.10)"],
    ..VIEW_STATE
};

static SPLIT: Kind = Kind {
    id: "10032-6",
    name: "Split Viewstate in Use",
    risk: Severity::Info,
    confidence: Confidence::Tentative,
    description: "This website uses ASP.NET's Viewstate and its value is split into several chunks.",
    solution: "None - this may be a deliberate tuning of the configuration as this isn't the default setting.",
    ..VIEW_STATE
};

static JSF: Kind = Kind {
    id: "90001",
    name: "Insecure JSF ViewState",
    risk: Severity::Medium,
    confidence: Confidence::Tentative,
    description: "The response at the following URL contains a ViewState value that has no cryptographic protections.",
    solution: "Secure VIEWSTATE with a MAC specific to your environment.",
    references: &["https://www.trustwave.com/hubfs/21158977/Web/Library/Advisories_txt/14213_twsl2010-001.txt"],
    cwe: 642,
    wasc: 14,
};

fn view_state(e: &Exchange, threshold: Threshold, hits: &mut Vec<Hit>) {
    let Some((value, split)) = view_state_field(e.html()) else { return };
    // What the version starts with, and what it writes for an object that is null.
    let (null, old) = match value.as_bytes() {
        [b'/', b'w', ..] => (b'd', false),
        [b'd', b'D', ..] => (b'>', true),
        _ => return,
    };
    let Some(state) = base64_decode_dangling(value.as_bytes()) else { return };
    let state = String::from_utf8_lossy(&state);
    let units: Vec<u16> = state.encode_utf16().collect();
    // The last two objects are null. By default the 20 characters of the MAC are after them.
    let nulls = [u16::from(null); 2];
    let Some(before_mac) = units.len().checked_sub(22).and_then(|at| units.get(at..at + 2)) else { return };
    match (before_mac == nulls, units.ends_with(&nulls)) {
        (false, true) => hits.push(NO_MAC_SURE.hit()),
        (with, last) if with == last && threshold == Threshold::Low => hits.push(NO_MAC_UNSURE.hit()),
        _ => {}
    }
    if old {
        hits.push(OLD_VERSION.hit());
    }
    for (kind, found) in [(&EMAILS, emails(&state)), (&ADDRESSES, addresses(&state))] {
        if !found.is_empty() {
            hits.push(kind.hit().other(format!("[{}]", found.into_iter().collect::<Vec<_>>().join(", "))));
        }
    }
    if split {
        hits.push(SPLIT.hit());
    }
}

/// The view state, put together if it is in several fields, and whether it was. Of fields with the same name the last counts.
fn view_state_field(html: &Html) -> Option<(String, bool)> {
    // ASP.NET 1.1 has tags with only a name.
    let others = html.all().filter(|e| e.name() != "input" && e.attr("name").is_some_and(|n| n.starts_with("__")));
    let fields: HashMap<String, Option<String>> = html
        .elements("input")
        .chain(others)
        .filter_map(|e| Some((e.attr("id").or_else(|| e.attr("name"))?, e)))
        .filter(|(name, _)| name.starts_with("__VIEWSTATE"))
        .map(|(name, e)| (name, e.attr("value")))
        .collect();
    let field = |name: &str| fields.get(name)?.as_deref();
    let mut value = field("__VIEWSTATE")?.to_string();
    if !fields.contains_key("__VIEWSTATEFIELDCOUNT") {
        return Some((value, false));
    }
    let count: i32 = field("__VIEWSTATEFIELDCOUNT")?.parse().ok()?;
    for i in 1..count {
        value += field(&format!("__VIEWSTATE{i}"))?;
    }
    Some((value, true))
}

fn emails(state: &str) -> IndexSet<&str> {
    static EMAIL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i-u)[A-Z0-9._%+-]+@[A-Z0-9.-]+\.[A-Z]{2,4}").expect("static pattern"));
    EMAIL.find_iter(state).map(|m| m.as_str()).collect()
}

/// Dotted quads that are not part of a longer run of numbers and dots, nor the version of an assembly, as in `Version=12.0.0.0`.
fn addresses(state: &str) -> IndexSet<&str> {
    static NUMBERS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[0-9]+(?:\.[0-9]+)*").expect("static pattern"));
    NUMBERS.find_iter(state).filter(|m| !state[..m.start()].ends_with("Version=")).map(|m| m.as_str()).filter(|n| n.parse::<Ipv4Addr>().is_ok()).collect()
}

const BASE64: GeneralPurpose = GeneralPurpose::new(&base64::alphabet::STANDARD, NO_PAD.with_decode_allow_trailing_bits(true));

/// Base64 whose padding is whole or not there at all. What else is in it than its alphabet is not skipped.
pub(super) fn base64_decode(text: &[u8]) -> Option<Vec<u8>> {
    let (data, padding) = split_padding(text);
    matches!((data.len() % 4, padding), (0, 0) | (2, 0 | 2) | (3, 0 | 1)).then(|| BASE64.decode(data).ok())?
}

/// As [`base64_decode`], but the last character may be one too many, or padding that is not whole.
fn base64_decode_dangling(text: &[u8]) -> Option<Vec<u8>> {
    let (data, padding) = split_padding(text);
    let whole = match (data.len() % 4, padding, data) {
        (0 | 2, 1, _) => data,
        (1, 0, [whole @ .., last]) if last.is_ascii_alphanumeric() || matches!(last, b'+' | b'/') => whole,
        _ => return base64_decode(text),
    };
    BASE64.decode(whole).ok()
}

/// Base64 without the `=` at its end, and how many there are.
fn split_padding(text: &[u8]) -> (&[u8], usize) {
    let padding = text.iter().rev().take_while(|b| **b == b'=').count();
    (&text[..text.len() - padding], padding)
}

fn jsf_view_state(e: &Exchange, _: Threshold, hits: &mut Vec<Hit>) {
    if !e.is_text() {
        return;
    }
    let mut room = MAX_UNPACKED;
    for input in e.html().elements("input") {
        let Some(id) = input.attr("id").filter(|id| id.to_lowercase().contains("javax.faces.viewstate")) else { continue };
        let Some(value) = input.attr("value") else { continue };
        // The state is on the server: this is only its id, as in `_id16683` or `123:456`.
        if value.starts_with('_') || value.contains(':') {
            return;
        }
        if names_java(&value, &mut room) {
            hits.push(JSF.hit().other(format!("JSF ViewState [{id}] is insecure.")));
        }
    }
}

/// Whether the names of Java's classes can be read in a view state, which may be compressed. `room` is what may still be unpacked.
fn names_java(value: &str, room: &mut u64) -> bool {
    let state = base64_decode(value.as_bytes()).and_then(|state| {
        if state.len() < 4 || !state.starts_with(&[0x1f, 0x8b]) {
            return Some(state);
        }
        let mut unpacked = Vec::new();
        let read = GzDecoder::new(state.as_slice()).take(*room).read_to_end(&mut unpacked);
        *room = room.saturating_sub(unpacked.len() as u64);
        read.is_ok().then_some(unpacked)
    });
    memmem::find(state.as_deref().unwrap_or(value.as_bytes()), b"java").is_some()
}

/// The objects of an ASP.NET view state as XML, and whether a MAC protects it. `None` for what is not one, and when `room`,
/// which is how much may still be written, runs out.
pub(super) fn to_xml(state: &[u8], room: &mut usize) -> Option<(String, bool)> {
    let mut decoder = Decoder { data: state.strip_prefix(&[0xff, 1])?, xml: "<?xml version=\"1.0\" ?>\n<viewstate>\n".into(), depth: 1, room };
    decoder.put(format_args!("<encrypted>false</encrypted>\n"))?;
    decoder.object()?;
    // What is left is the MAC.
    let mac = decoder.data;
    if mac.is_empty() {
        decoder.put(format_args!("<hmac>false</hmac>\n"))?;
    } else {
        let kind = match mac.len() {
            16 => "HMAC-MD5",
            20 => "HMAC-SHA0/HMAC-SHA1",
            32 => "HMAC-SHA256",
            48 => "HMAC-SHA384",
            64 => "HMAC-SHA512",
            _ => "HMAC-UNKNOWN",
        };
        decoder.put(format_args!("<hmac>true</hmac>\n"))?;
        decoder.put(format_args!("<hmactype>{kind}</hmactype>\n"))?;
        decoder.put(format_args!("<hmaclength>{}</hmaclength>\n", mac.len()))?;
        decoder.put(format_args!("<hmacvalue>0x{}</hmacvalue>\n", Bytes::to_hex(mac)))?;
    }
    Some((decoder.xml + "</viewstate>\n", !mac.is_empty()))
}

struct Decoder<'a> {
    /// What is not read yet.
    data: &'a [u8],
    xml: String,
    depth: usize,
    room: &'a mut usize,
}

impl<'a> Decoder<'a> {
    fn take(&mut self, n: i32) -> Option<&'a [u8]> {
        let (taken, rest) = self.data.split_at_checked(usize::try_from(n).ok()?)?;
        self.data = rest;
        Some(taken)
    }

    fn byte(&mut self) -> Option<u8> {
        self.take(1)?.first().copied()
    }

    /// Seven bits to a byte, the lowest first. The top bit says that there are more.
    fn number(&mut self) -> Option<i32> {
        let (mut n, mut shift) = (0, 0);
        loop {
            let b = self.byte()?;
            n |= i32::from(b & 0x7f).wrapping_shl(shift);
            shift = (shift + 7) % 32;
            if b & 0x80 == 0 {
                return Some(n);
            }
        }
    }

    fn put(&mut self, text: Arguments) -> Option<()> {
        let start = self.xml.len();
        for _ in 0..self.depth {
            self.xml.push_str("   ");
        }
        self.xml.write_fmt(text).ok()?;
        *self.room = self.room.saturating_sub(self.xml.len() - start);
        (*self.room > 0).then_some(())
    }

    /// An element with what `each` reads `count` times in it.
    fn all(&mut self, name: &str, size: Option<i32>, count: i32, each: fn(&mut Self) -> Option<()>) -> Option<()> {
        match size {
            Some(size) => self.put(format_args!("<{name} size=\"{size}\">\n"))?,
            None => self.put(format_args!("<{name}>\n"))?,
        }
        self.depth += 1;
        for _ in 0..count {
            each(self)?;
        }
        self.depth -= 1;
        self.put(format_args!("</{name}>\n"))
    }

    fn string(&mut self) -> Option<()> {
        let n = self.byte()?.cast_signed().into();
        let text = text(self.take(n)?);
        self.put(format_args!("<stringwithlength length=\"{n}\">{text}</stringwithlength>\n"))
    }

    fn object(&mut self) -> Option<()> {
        if self.depth > MAX_DEPTH {
            return None;
        }
        match self.byte()? {
            0x02 => {
                let n = self.number()?;
                self.put(format_args!("<uint32>{n}</uint32>\n"))
            }
            0x03 => {
                let n = self.number()?;
                self.all("booleanarray", Some(n), n, Self::object)
            }
            0x05 | 0x1e => {
                let n = self.number()?;
                let text = text(self.take(n)?);
                self.put(format_args!("<string>{text}</string>\n"))
            }
            // No line ends after this one, nor after the other two in hexadecimal.
            0x09 => {
                let color = Bytes::to_hex(self.take(4)?);
                self.put(format_args!("<rgba>0x{color}</rgba>"))
            }
            0x0b => {
                let (string, rest) = self.data.split_at_checked(memchr::memchr(0, self.data)?)?;
                self.data = rest.get(1..)?;
                let text = text(string);
                self.put(format_args!("<stringnullterminated>{text}</stringnullterminated>\n"))
            }
            0x0f => self.all("pair", None, 2, Self::object),
            0x10 => self.all("triple", None, 3, Self::object),
            0x15 => {
                let n = self.number()?;
                self.all("stringarray", Some(n), n, Self::string)
            }
            0x16 => {
                let n = self.number()?;
                self.all("objectarray", Some(n), n, Self::object)
            }
            0x18 => {
                let n = self.number()?;
                self.all("controlstate", Some(n), 2, Self::object)
            }
            0x1b => {
                let unit = Bytes::to_hex(self.take(12)?);
                self.put(format_args!("<unit>0x{unit}</unit>"))
            }
            0x1f => {
                let n = self.number()?;
                self.put(format_args!("<stringreference>{n}</stringreference>\n"))
            }
            0x24 => {
                let uuid = Bytes::to_hex(self.take(36)?);
                self.put(format_args!("<uuid>0x{uuid}</uuid>"))
            }
            0x64 => self.put(format_args!("<emptynode></emptynode>\n")),
            0x65 => self.put(format_args!("<emptystring></emptystring>\n")),
            0x66 => self.put(format_args!("<zero></zero>\n")),
            0x67 => self.put(format_args!("<boolean>true</boolean>\n")),
            0x68 => self.put(format_args!("<boolean>false</boolean>\n")),
            _ => None,
        }
    }
}

fn text(string: &[u8]) -> String {
    let text = String::from_utf8_lossy(string);
    if text.contains(['<', '>', '&']) { format!("<![CDATA[{text}]]>") } else { text.into_owned() }
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use base64::engine::general_purpose::STANDARD;

    use super::super::testing::{hits, hits_at};
    use super::*;
    use Threshold::{High, Low, Medium};

    const GET: &str = "GET http://example.com/ HTTP/1.1\n\n";
    const SIGNED: &str = "/wEPDwUJODczNjQ5OTk0D2QWAgIDD2QWAgIFDw8WAh4EVGV4dAUWSSBMb3ZlIERvdG5ldEN1cnJ5LmNvbWRkZMHbBY9JqBTvB5/6kXnY15AUSAwa";

    fn page(body: &str) -> String {
        format!("HTTP/1.1 200 OK\nContent-Type: text/html;charset=UTF-8\n\n{body}")
    }

    /// The kinds that an ASP.NET page raises, and the first one's other information.
    fn raised(threshold: Threshold, body: &str) -> (Vec<&'static str>, String) {
        let found = hits_at(&RULES[0], threshold, GET, &page(body));
        (found.iter().map(|h| h.kind.id).collect(), found.first().map(|h| h.other.clone()).unwrap_or_default())
    }

    fn field(value: &str) -> String {
        format!("<input name=\"__VIEWSTATE\" value=\"{value}\">")
    }

    /// [`SIGNED`] with `text` in the string that is in it.
    fn with_text(text: &str) -> String {
        let mut state = STANDARD.decode(SIGNED).unwrap();
        state.splice(40..40, text.bytes());
        field(&STANDARD.encode(state))
    }

    #[test]
    fn a_view_state_shows_its_version_its_mac_and_whether_it_is_split() {
        let split = "<input type=\"hidden\" name=\"__VIEWSTATEFIELDCOUNT\" id=\"__VIEWSTATEFIELDCOUNT\" value=\"3\" />\
            <input type=\"hidden\" name=\"__VIEWSTATE\" id=\"__VIEWSTATE\" value=\"/wEPDwUKLTk2Njk3OTQxNg9kFgICAw9kFgICCQ88\" />\
            <input type=\"hidden\" name=\"__VIEWSTATE1\" id=\"__VIEWSTATE1\" value=\"KwANAGQYAQUJR3JpZFZpZXcxD2dk4sjERFfnDXV/\" />";
        let whole = format!("{split}<input type=\"hidden\" name=\"__VIEWSTATE2\" id=\"__VIEWSTATE2\" value=\"hMFGAL10HQUnZbk=\" />");
        let unsure = field("/wEPDWUKMTkwNjc4NTIwMWRkaKrolbpTKYmPUNsab597kh8iOBU=");
        let cases: &[(Threshold, &str, &[&str])] = &[
            (Medium, "", &[]),
            (Medium, "<input name=\"__specialstate\">", &[]),
            (Medium, "<input name=\"__specialstate\" value=\"bm90dmFsaWQ=\">", &[]),
            (Low, &unsure, &["10032-4"]),
            (Medium, &unsure, &[]),
            (High, &unsure, &[]),
            (Medium, &field("/wEPDWUKMTkwNjc4NTIwwEPDWUKMTkwNjc4NTIwMWRkaMWRka"), &["10032-5"]),
            (Medium, &field("dDPDWUKMTkwNjc4NTIwMWRkaKrolbpTKYmPUNsab597kh8iOBU="), &["10032-3"]),
            (Medium, &field(SIGNED), &[]),
            (Medium, &whole, &["10032-6"]),
            // One of its parts is not there.
            (Low, split, &[]),
            (Low, &field("/w=="), &[]),
            (Low, &field("/wE\u{e9}"), &[]),
        ];
        for (threshold, body, expected) in cases {
            assert_eq!(raised(*threshold, body).0, *expected, "{threshold:?} {body}");
        }
    }

    #[test]
    fn the_kinds_of_view_state_say_what_they_are() {
        let expected = [
            (&ADDRESSES, "10032-1", "Potential IP Addresses Found in the Viewstate", Severity::Medium, Confidence::Firm),
            (&EMAILS, "10032-2", "Emails Found in the Viewstate", Severity::Medium, Confidence::Firm),
            (&OLD_VERSION, "10032-3", "Old Asp.Net Version in Use", Severity::Low, Confidence::Firm),
            (&NO_MAC_UNSURE, "10032-4", "Viewstate without MAC Signature (Unsure)", Severity::High, Confidence::Tentative),
            (&NO_MAC_SURE, "10032-5", "Viewstate without MAC Signature (Sure)", Severity::High, Confidence::Firm),
            (&SPLIT, "10032-6", "Split Viewstate in Use", Severity::Info, Confidence::Tentative),
        ];
        for (kind, id, name, risk, confidence) in expected {
            assert_eq!((kind.id, kind.name, kind.risk, kind.confidence, kind.cwe, kind.wasc), (id, name, risk, confidence, 642, 14));
        }
    }

    #[test]
    fn a_view_state_shows_the_addresses_in_it() {
        for (text, kind, found) in [
            ("test@test.com", "10032-2", "[Itest@test.com]"),
            ("127.0.0.1", "10032-1", "[127.0.0.1]"),
            ("Data Source=10.1.2.3;", "10032-1", "[10.1.2.3]"),
            ("server 192.168.0.255.", "10032-1", "[192.168.0.255]"),
            ("0.0.0.0", "10032-1", "[0.0.0.0]"),
            ("255.255.255.255", "10032-1", "[255.255.255.255]"),
            ("1.1.1.1, 2.2.2.2, 1.1.1.1", "10032-1", "[1.1.1.1, 2.2.2.2]"),
        ] {
            assert_eq!(raised(Medium, &with_text(text)), (vec![kind], found.to_string()), "{text}");
        }
        for text in [
            "Microsoft.SharePoint, Version=12.0.0.0, Culture=neutral",
            "System.Web, Version=4.0.0.0, Culture=neutral",
            "999.999.999.999",
            "256.1.1.1",
            "192.168.1.300",
            "1.2.3.4.5",
            "10.0.0.01",
        ] {
            assert_eq!(raised(Medium, &with_text(text)).0, [""; 0], "{text}");
        }
    }

    fn gzip(data: &[u8]) -> Vec<u8> {
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(data).unwrap();
        gz.finish().unwrap()
    }

    #[test]
    fn a_jsf_view_state_that_names_java_is_insecure() {
        let input = |id: &str, value: &str| format!("<input type='hidden' id='{id}' value='{value}'/>");
        let html = |inputs: &str| page(&format!("<html><head></head><body>{inputs}</body></html>"));
        let plain = STANDARD.encode("insecureValue_java");
        let packed = STANDARD.encode(gzip(b"insecureValue_java"));
        let state = "javax.faces.viewstate";
        let many = format!("{}{}{}{}", input("input1", "input1"), input("input3", "input3"), input(state, &packed), input("input4", "input4"));
        for (response, expected) in [
            (page(""), None),
            (html(&input(state, "_id1231")), None),
            (html(&input(state, &STANDARD.encode(gzip(b"secureValue")))), None),
            (html(&input(state, "123:123")), None),
            (html(&input(state, &plain)), Some(state)),
            (html(&input(state, &packed)), Some(state)),
            (html(&input("j_id1:javax.faces.ViewState:0", &packed)), Some("j_id1:javax.faces.ViewState:0")),
            (html(&many), Some(state)),
            // Not Base64, and Base64 of what only starts as gzip does.
            (html(&input(state, "java.lang.String")), Some(state)),
            (html(&input(state, &STANDARD.encode(b"\x1f\x8bjava"))), None),
            (html(&input(state, &plain)).replace("text/html", "image/png"), None),
        ] {
            let found = hits(&RULES[1], GET, &response);
            let expected: Vec<Hit> = expected.map(|id| JSF.hit().other(format!("JSF ViewState [{id}] is insecure."))).into_iter().collect();
            assert_eq!(found, expected, "{response}");
        }
        assert_eq!((JSF.risk, JSF.confidence, JSF.cwe, JSF.wasc), (Severity::Medium, Confidence::Tentative, 642, 14));
    }

    #[test]
    fn view_states_that_unpack_to_too_much_are_cut() {
        let mut room = 100;
        let packed = STANDARD.encode(gzip(&[b"java".as_slice(), &[0; 200]].concat()));
        assert!(names_java(&packed, &mut room) && room == 0 && !names_java(&packed, &mut room));
    }

    #[test]
    fn base64_is_read_strictly() {
        for (text, length) in [("", 0), ("YQ", 1), ("YQ==", 1), ("YR==", 1), ("YWI", 2), ("YWI=", 2), ("YWJj", 3)] {
            assert_eq!(base64_decode(text.as_bytes()).map(|d| d.len()), Some(length), "{text}");
        }
        for text in ["A", "=", "YQ=", "YWI==", "YWJj=", "YQ===", "YWJjZA=x", "YW\nJj", "YW-_", "\u{e9}\u{e9}"] {
            assert_eq!(base64_decode(text.as_bytes()), None, "{text}");
        }
        for (text, length) in [("YWJjZ", Some(3)), ("YWJj=", Some(3)), ("YQ=", Some(1)), ("YWJj ", None), ("YWJj\u{e9}", None), ("YWI=x", None), ("YWJj==", None)] {
            assert_eq!(base64_decode_dangling(text.as_bytes()).map(|d| d.len()), length, "{text}");
        }
    }

    #[test]
    fn a_view_state_is_written_as_xml() {
        let objects = b"\xff\x01\x0f\x10\x02\x85\x01\x05\x03a<b\x1e\x01c\x16\x06\x15\x02\x01x\x02&y\x18\x05\x64\x65\x03\x02\x67\x68\x66\x1f\x02\x0bzz\0";
        let expected = "<?xml version=\"1.0\" ?>
<viewstate>
   <encrypted>false</encrypted>
   <pair>
      <triple>
         <uint32>133</uint32>
         <string><![CDATA[a<b]]></string>
         <string>c</string>
      </triple>
      <objectarray size=\"6\">
         <stringarray size=\"2\">
            <stringwithlength length=\"1\">x</stringwithlength>
            <stringwithlength length=\"2\"><![CDATA[&y]]></stringwithlength>
         </stringarray>
         <controlstate size=\"5\">
            <emptynode></emptynode>
            <emptystring></emptystring>
         </controlstate>
         <booleanarray size=\"2\">
            <boolean>true</boolean>
            <boolean>false</boolean>
         </booleanarray>
         <zero></zero>
         <stringreference>2</stringreference>
         <stringnullterminated>zz</stringnullterminated>
      </objectarray>
   </pair>
";
        assert_eq!(to_xml(objects, &mut (1 << 20)), Some((format!("{expected}   <hmac>false</hmac>\n</viewstate>\n"), false)));
        for (length, kind) in [(16, "MD5"), (20, "SHA0/HMAC-SHA1"), (32, "SHA256"), (48, "SHA384"), (64, "SHA512"), (3, "UNKNOWN")] {
            let mac = "ab".repeat(length);
            let end = format!("   <hmac>true</hmac>\n   <hmactype>HMAC-{kind}</hmactype>\n   <hmaclength>{length}</hmaclength>\n   <hmacvalue>0x{mac}</hmacvalue>\n</viewstate>\n");
            assert_eq!(to_xml(&[objects, vec![0xab; length].as_slice()].concat(), &mut (1 << 20)), Some((format!("{expected}{end}"), true)));
        }
        for (object, length, name) in [(0x09, 4, "rgba"), (0x1b, 12, "unit"), (0x24, 36, "uuid")] {
            let (xml, protected) = to_xml(&[&[0xff, 1, object], vec![7; length].as_slice()].concat(), &mut (1 << 20)).unwrap();
            assert!(!protected && xml.contains(&format!("   <{name}>0x{}</{name}>   <hmac>", "07".repeat(length))), "{xml}");
        }
    }

    #[test]
    fn what_is_not_a_view_state_is_not_written() {
        let deep = [b"\xff\x01".as_slice(), &[0x0f; 100_000]].concat();
        let long = [b"\xff\x01\x16\xff\xff\xff\xff\x07".as_slice(), &[0x64; 100_000]].concat();
        for state in [
            b"".as_slice(),
            b"\xff",
            b"\xff\x01",
            b"\xff\x02\x64",
            b"\xff\x01\x99",
            b"\xff\x01\x05\xff\xff\xff\xff\xff\xff",
            b"\xff\x01\x05\x09a",
            b"\xff\x01\x15\x01\xff",
            b"\xff\x01\x0babc",
            &deep,
            &long,
        ] {
            assert_eq!(to_xml(state, &mut (1 << 20)), None);
        }
        // What one that is cut has written counts for the next.
        let mut room = 100;
        assert_eq!([(); 2].map(|_| to_xml(b"\xff\x01\x16\x03\x64\x64\x64", &mut room)), [None, None]);
        assert_eq!(room, 0);
    }
}
