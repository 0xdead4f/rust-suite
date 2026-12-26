//! Rules on what a message gives away without meaning to: hashes, times, card numbers, serialized objects.

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::sync::LazyLock;

use chrono::{DateTime, Local, Months, Utc};
use memchr::memmem;
use regex::{Captures, Regex};

use super::{Rule, view_state};
use crate::core::{Bytes, HttpMessage};
use crate::scanner::{Confidence, Exchange, Hit, Html, Kind, Maturity, Severity, Threshold};
use crate::ui::Convert;

pub static RULES: &[Rule] = &[
    Rule { id: 10057, name: USER_NAME.name, maturity: Maturity::Release, check: user_name },
    Rule { id: 10062, name: CARD.name, maturity: Maturity::Release, check: cards },
    Rule { id: 10094, name: BASE64.name, maturity: Maturity::Alpha, check: base64 },
    Rule { id: 10096, name: "Timestamp Disclosure", maturity: Maturity::Release, check: timestamps },
    Rule { id: 10097, name: "Hash Disclosure", maturity: Maturity::Release, check: hashes },
    Rule { id: 90002, name: SERIALIZED.name, maturity: Maturity::Release, check: serialized },
];

/// How much XML the view states of one page may be written as.
const MAX_XML: usize = 8 << 20;

fn regex(re: &str) -> Regex {
    Regex::new(re).expect("static pattern")
}

/// The headers of a message, but for those named in `without`.
fn fields(message: &HttpMessage, without: &[&str]) -> Vec<(String, String)> {
    let lines = message.header_lines();
    let fields = lines.iter().filter_map(|l| l.split_once(':')).map(|(name, value)| (Bytes::trim(name), Bytes::trim(value)));
    fields.filter(|(name, _)| !without.iter().any(|w| w.eq_ignore_ascii_case(name))).map(|(name, value)| (name.into(), value.into())).collect()
}

/// [`fields`] as one text.
fn head(message: &HttpMessage, without: &[&str]) -> String {
    fields(message, without).iter().map(|(name, value)| format!("{name}: {value}\r\n")).collect()
}

static TIMESTAMP: Kind = Kind {
    id: "10096",
    name: "Timestamp Disclosure - Unix",
    risk: Severity::Low,
    confidence: Confidence::Tentative,
    description: "A timestamp was disclosed by the application/web server. - Unix",
    solution: "Manually confirm that the timestamp data is not sensitive, and that the data cannot be aggregated to disclose exploitable patterns.",
    references: &["https://cwe.mitre.org/data/definitions/200.html"],
    cwe: 497,
    wasc: 13,
};

/// Headers that are there to tell a time.
const TIMED: [&str; 11] =
    ["Keep-Alive", "Cache-Control", "ETag", "Age", "Strict-Transport-Security", "Report-To", "NEL", "Expect-CT", "RateLimit-Reset", "X-RateLimit-Reset", "X-Rate-Limit-Reset"];

fn timestamps(e: &Exchange, threshold: Threshold, hits: &mut Vec<Hit>) {
    // Shorter numbers are from before 2001, and often colors.
    static SECONDS: LazyLock<Regex> = LazyLock::new(|| regex(r"(?-u)\b(?:1\d|2[0-2])\d{8}\b"));
    if e.is_font() || (threshold == Threshold::High && e.is_javascript()) {
        return;
    }
    let now = Utc::now();
    let years = match threshold {
        Threshold::Low => None,
        Threshold::Medium => Some(10),
        Threshold::High => Some(1),
    };
    let range = years.map(|y| Months::new(12 * y)).map(|span| now - span..now + span);
    let headers = fields(&e.response, &TIMED);
    for (name, text) in headers.iter().map(|(n, v)| (n.as_str(), v.as_str())).chain([("", e.body())]) {
        for found in SECONDS.find_iter(text).filter(|m| !text[m.end()..].starts_with('%')) {
            // Those after January 2038 are no timestamps of 32 bits.
            let Some(time) = found.as_str().parse::<i32>().ok().and_then(|s| DateTime::from_timestamp(s.into(), 0)) else { continue };
            if range.as_ref().is_none_or(|r| r.contains(&time)) {
                let other = format!("{}, which evaluates to: {}.", found.as_str(), time.with_timezone(&Local).format("%Y-%m-%d %H:%M:%S"));
                hits.push(TIMESTAMP.hit().param(name).evidence(found.as_str()).other(other));
            }
        }
    }
}

macro_rules! hash {
    ($number:literal, $name:literal, $risk:ident, $confidence:ident) => {
        Kind {
            id: concat!("10097-", $number),
            name: concat!("Hash Disclosure - ", $name),
            risk: Severity::$risk,
            confidence: Confidence::$confidence,
            description: concat!("A hash was disclosed by the web server. - ", $name),
            solution: "Ensure that hashes that are used to protect credentials or other resources are not leaked by the web server or database. There is typically no requirement for password hashes to be accessible to the web browser.",
            references: &["https://openwall.info/wiki/john/sample-hashes"],
            cwe: 497,
            wasc: 13,
        }
    };
}

static HASHES: [(Kind, &str); 15] = [
    (hash!("1", "LanMan / DES", High, Certain), r"(?i-u)\$LM\$[a-f0-9]{16}"),
    (hash!("2", "Kerberos AFS DES", High, Certain), r"(?i-u)\$K4\$[a-f0-9]{16},"),
    (hash!("3", "OpenBSD Blowfish", High, Certain), r"(?i-u)\$2[ay]\$05\$[a-z0-9+\-_./=]{53}"),
    (hash!("4", "MD5 Crypt", High, Certain), r"(?-u)\$1\$[./0-9A-Za-z]{0,8}\$[./0-9A-Za-z]{22}"),
    (hash!("5", "SHA-256 Crypt", High, Certain), r"(?-u)\$5\$(?:rounds=[0-9]+\$)?[./0-9A-Za-z]{0,16}\$[./0-9A-Za-z]{43}"),
    (hash!("6", "SHA-512 Crypt", High, Certain), r"(?-u)\$6\$(?:rounds=[0-9]+\$)?[./0-9A-Za-z]{0,16}\$[./0-9A-Za-z]{86}"),
    (hash!("7", "BCrypt", High, Certain), r"(?-u)\$2a?\$[0-9]{2}\$[./0-9A-Za-z]{53}"),
    (hash!("8", "NTLM", High, Certain), r"(?-u)\$(?:3\$|NT)\$[0-9a-f]{32}"),
    (hash!("9", "Salted SHA-1", Low, Tentative), r"(?-u)\b[0-9A-F]{48}\b"),
    (hash!("10", "SHA-512", Low, Tentative), r"(?i-u)\b[0-9a-f]{128}\b"),
    (hash!("11", "SHA-384", Low, Tentative), r"(?i-u)\b[0-9a-f]{96}\b"),
    (hash!("12", "SHA-256", Low, Tentative), r"(?i-u)\b[0-9a-f]{64}\b"),
    (hash!("13", "SHA-224", Low, Tentative), r"(?i-u)\b[0-9a-f]{56}\b"),
    (hash!("14", "SHA-1", Low, Tentative), r"(?i-u)\b[0-9a-f]{40}\b"),
    (hash!("15", "MD4 / MD5", Low, Tentative), r"(?i-u)(?:jsessionid=)?\b[0-9a-f]{32}\b"),
];

fn hashes(e: &Exchange, threshold: Threshold, hits: &mut Vec<Hit>) {
    static PATTERNS: LazyLock<Vec<(&Kind, Regex)>> = LazyLock::new(|| HASHES.iter().map(|(kind, re)| (kind, regex(re))).collect());
    let mut look = |message: &HttpMessage, body: &str| {
        let head = head(message, &[]);
        for (kind, pattern) in PATTERNS.iter().filter(|(kind, _)| threshold == Threshold::Low || kind.confidence == Confidence::Certain) {
            // The id of a session is as long as a hash.
            let found = [head.as_str(), body].into_iter().flat_map(|text| pattern.find_iter(text)).filter(|m| !m.as_str().starts_with(['j', 'J']));
            hits.extend(found.map(|m| kind.hit().evidence(m.as_str())));
        }
    };
    look(&e.request, e.request_body());
    if e.is_text() && (threshold == Threshold::Low || !e.is_javascript()) {
        look(&e.response, e.body());
    }
}

static CARD: Kind = Kind {
    id: "10062",
    name: "PII Disclosure",
    risk: Severity::High,
    confidence: Confidence::Firm,
    description: "The response contains Personally Identifiable Information, such as CC number, SSN and similar sensitive data.",
    solution: "Check the response for the potential presence of personally identifiable information (PII), ensure nothing sensitive is leaked by the application.",
    references: &[],
    cwe: 359,
    wasc: 13,
};

const CARDS: [(&str, &str); 7] = [
    ("American Express", r"(?-u)\b(?:3[47][0-9]{13})\b"),
    ("DinersClub", r"(?-u)\b(?:3(?:0[0-5]|[68][0-9])[0-9]{11})\b"),
    ("Discover", r"(?-u)\b(?:6(?:011|5[0-9]{2})(?:[0-9]{12}))\b"),
    ("Jcb", r"(?-u)\b(?:(?:2131|1800|35\d{3})\d{11})\b"),
    ("Maestro", r"(?-u)\b(?:(?:5[0678]\d\d|6304|6390|67\d\d)\d{8,15})\b"),
    ("Mastercard", r"(?-u)\b(?:(?:5[1-5][0-9]{2}|222[1-9]|22[3-9][0-9]|2[3-6][0-9]{2}|27[01][0-9]|2720)[0-9]{12})\b"),
    ("Visa", r"(?-u)\b(?:4[0-9]{12})(?:[0-9]{3})?\b"),
];

fn cards(e: &Exchange, threshold: Threshold, hits: &mut Vec<Hit>) {
    static NUMBERS: LazyLock<Regex> = LazyLock::new(|| regex(r"(?-u)(?:\d{3,}[\t\n\f\r ]*)+"));
    static PATTERNS: LazyLock<Vec<(&str, Regex)>> = LazyLock::new(|| CARDS.iter().map(|(card, re)| (*card, regex(re))).collect());
    let low = threshold == Threshold::Low;
    let document = (e.is_html() || e.is_json() || e.is_xml()) && !e.has_type(&["pdf"]) && !e.path_ends(&[".pdf"]);
    if e.is_css() || e.is_image() || !(low || document) {
        return;
    }
    let texts: Vec<Cow<str>> = if low {
        vec![without_styles(e.html()).into()]
    } else {
        let scripts = e.html().elements("script").map(|s| s.outer().into());
        std::iter::once(visible_text(e.html()).into()).chain(scripts).collect()
    };
    for text in &texts {
        for found in NUMBERS.find_iter(text) {
            let number = without_space(found.as_str());
            // No card has fewer digits, or more.
            if !(12..=19).contains(&number.len()) {
                continue;
            }
            // With three characters on each side, but for those the text starts with.
            let (start, end) = (found.start(), found.end());
            let from = text[..start].char_indices().rev().nth(2).map(|(i, _)| i).filter(|i| *i > 0).unwrap_or(start);
            let to = text[end..].char_indices().nth(3).map_or(text.len(), |(i, _)| end + i);
            let around = without_space(&text[from..to]);
            if !low && around.contains('_') {
                continue;
            }
            for (card, _) in PATTERNS.iter().filter(|(_, re)| re.is_match(&number)) {
                // Part of a decimal. ZAP looks no further then.
                if !low && around.contains('.') {
                    return;
                }
                if passes_luhn(&number) && !is_scientific(&around) {
                    hits.push(CARD.hit().evidence(found.as_str()).other(format!("Credit Card Type detected: {card}")));
                }
            }
        }
    }
}

fn without_space(text: &str) -> String {
    text.split_ascii_whitespace().collect()
}

/// Whether the last of these digits checks the others.
fn passes_luhn(digits: &str) -> bool {
    let sum: u32 = digits.bytes().rev().map(|b| u32::from(b.wrapping_sub(b'0'))).enumerate().map(|(i, d)| if i % 2 == 1 { d * 2 / 10 + d * 2 % 10 } else { d }).sum();
    sum.is_multiple_of(10)
}

/// Whether it has an exponent, as in `8.46e-47`.
fn is_scientific(text: &str) -> bool {
    let number: String = text.chars().filter(|c| c.is_ascii_digit() || matches!(c, 'e' | 'E' | '-')).collect();
    number.contains(['e', 'E']) && number.parse::<f32>().is_ok()
}

/// The page as it was sent, without its style elements and attributes.
fn without_styles(html: &Html) -> String {
    static STYLE: LazyLock<Regex> = LazyLock::new(|| regex(r#"(?i)([\s"'/])style\s*=\s*(?:"[^"]*"|'[^']*'|[^\s>]*)"#));
    let text = html.text();
    let (mut kept, mut at) = (String::with_capacity(text.len()), 0);
    for e in html.all() {
        let whole = e.range();
        kept.push_str(&text[at..whole.start]);
        at = if e.name() == "style" {
            whole.end
        } else {
            kept.push_str(&STYLE.replace(e.start_tag(), "$1"));
            whole.start + e.start_tag().len()
        };
    }
    kept + &text[at..]
}

/// What a reader sees of the page: each tag, comment, script and style is a space.
fn visible_text(html: &Html) -> String {
    // Markup that breaks off goes to the end, so that nothing is searched twice for where it closes.
    static MARKUP: LazyLock<Regex> = LazyLock::new(|| regex(r"(?s)<!--.*?(?:-->|\z)|<!\[CDATA\[.*?(?:\]\]>|\z)|<[/!?][^>]*(?:>|\z)|&#?[0-9A-Za-z]{1,10};"));
    let text = html.text();
    let (mut seen, mut at) = (String::with_capacity(text.len()), 0);
    let mut add = |part: &str| {
        seen.push_str(&MARKUP.replace_all(part, |m: &Captures| if m[0].starts_with('&') { Convert::html_decode(&m[0]) } else { " ".into() }));
        seen.push(' ');
    };
    for e in html.all() {
        let whole = e.range();
        add(&text[at..whole.start]);
        at = if matches!(e.name(), "script" | "style") { whole.end } else { whole.start + e.start_tag().len() };
    }
    add(&text[at..]);
    seen.split_whitespace().collect::<Vec<_>>().join(" ")
}

static USER_NAME: Kind = Kind {
    id: "10057",
    name: "Username Hash Found",
    risk: Severity::Info,
    confidence: Confidence::Certain,
    description: "A hash of a username ({0}) was found in the response. This may indicate that the application is subject to an Insecure Direct Object Reference (IDOR) vulnerability. Manual testing will be required to see if this discovery can be abused.",
    solution: "Use per user or session indirect object references (create a temporary mapping at time of use). Or, ensure that each use of a direct object reference is tied to an authorization check to ensure the user is authorized for the requested object.",
    references: &["https://wstg.owasp.org/v4.1/4-Web_Application_Security_Testing/05-Authorization_Testing/04-Testing_for_Insecure_Direct_Object_References/"],
    cwe: 284,
    wasc: 2,
};

/// User names that many sites have, with their hashes.
const USER_NAMES: [(&str, [(&str, &str); 6]); 2] = [
    (
        "Admin",
        [
            ("SHA256", "c1c224b03cd9bc7b6a86d77f5dace40191766c485cd55dc48caf9ac873335d6f"),
            ("SHA1", "4e7afebcfbae000b22c7c85e5560f89a2a0280b4"),
            ("SHA384", "cb25ed2781626b3ab0c1de865e7cc7e6db8908f6d6046d96a284c8f95e1edee6da77588358648e0508a7725f1a777778"),
            ("MD2", "7bf4bda0e6b908b916362161be15a92f"),
            ("SHA512", "887375daec62a9f02d32a63c9e14c7641a9a8a42e4fa8f6590eb928d9744b57bb5057a1d227e4d40ef911ac030590bbce2bfdb78103ff0b79094cee8425601f5"),
            ("MD5", "e3afed0047b08059d0fada10f400c1e5"),
        ],
    ),
    (
        "admin",
        [
            ("SHA256", "8c6976e5b5410415bde908bd4dee15dfb167a9c873fc4bb8a81f6f2ab448a918"),
            ("SHA1", "d033e22ae348aeb5660fc2140aec35850c4da997"),
            ("SHA384", "9ca694a90285c034432c9550421b7b9dbd5c0f4b6673f05f6dbce58052ba20e4248041956ee8c9a2ec9f10290cdc0782"),
            ("MD2", "3e3e6b0e5c1c68644fc5ce3cf060211d"),
            ("SHA512", "c7ad44cbad762a5da0a452f9e854fdc1e0e7a52a38015f23f3eab1d80b931dd472634dfac71cd34ebc35d16ab7fb8a90c81f975113d6c7538dc69dd8de9077ec"),
            ("MD5", "21232f297a57a5a743894a0e4a801fc3"),
        ],
    ),
];

fn user_name(e: &Exchange, _: Threshold, hits: &mut Vec<Hit>) {
    if !e.is_text() {
        return;
    }
    let texts = [e.response_head(), e.body()].map(|text| (text, text.to_ascii_lowercase()));
    for (user, kind, hash) in USER_NAMES.iter().flat_map(|(user, hashes)| hashes.iter().map(move |(kind, hash)| (user, kind, hash))) {
        if let Some(found) = texts.iter().find_map(|(text, lower)| memmem::find(lower.as_bytes(), hash.as_bytes()).map(|at| &text[at..at + hash.len()])) {
            let hit = USER_NAME.hit().evidence(found).other(format!("The hash was an {kind}, with value: {found}"));
            hits.push(Hit { description: USER_NAME.description.replace("{0}", user).into(), ..hit });
        }
    }
}

static SERIALIZED: Kind = Kind {
    id: "90002",
    name: "Java Serialization Object",
    risk: Severity::Medium,
    confidence: Confidence::Firm,
    description: "Java Serialization seems to be in use. If not correctly validated, an attacker can send a specially crafted object. This can lead to a dangerous \"Remote Code Execution\". A magic sequence identifying JSO has been detected (Base64: rO0AB, Raw: 0xac, 0xed, 0x00, 0x05).",
    solution: "Deserialization of untrusted data is inherently dangerous and should be avoided.",
    references: &["https://www.oracle.com/java/technologies/javase/seccodeguide.html#8"],
    cwe: 502,
    wasc: 0,
};

/// What a serialized object starts with, in Base64.
const OBJECT: &str = "rO0AB";

fn serialized(e: &Exchange, _: Threshold, hits: &mut Vec<Hit>) {
    let is_object = |value: &str| value.starts_with(OBJECT) || value.starts_with("%C2%AC%C3%AD%00%05");
    let header = |(name, value): &(String, String)| is_object(value).then(|| format!("[Name={name}, Value={value}]"));
    // The bytes themselves, which may be compressed, or those same bytes as Latin-1.
    let body = |message: &HttpMessage, text: &str| {
        let raw = message.body().starts_with(&[0xac, 0xed, 0, 5]) || text.starts_with("\u{ac}\u{ed}\0\u{5}");
        (raw || text.starts_with(OBJECT)).then(String::new)
    };

    let query = e.request.query();
    let mut found: Vec<String> = query.split('&').filter(|p| p.split('=').nth(1).is_some_and(is_object)).map(|_| String::new()).collect();
    found.extend(fields(&e.request, &[]).iter().filter_map(header));
    let sent = e.request.headers("Cookie");
    let sent: BTreeSet<_> = sent.iter().flat_map(|line| line.split(';')).filter_map(cookie).collect();
    found.extend(sent.into_iter().filter(|(_, value)| is_object(value)).map(|(name, value)| format!("{name}=\"{value}\"")));
    found.extend(body(&e.request, e.request_body()));

    found.extend(fields(&e.response, &[]).iter().filter_map(header));
    for line in [e.headers("Set-Cookie"), e.headers("Set-Cookie2")].concat() {
        let Some((name, value)) = line.split(';').find(|part| !part.is_empty()).and_then(cookie) else { continue };
        let value = ['"', '\''].into_iter().find_map(|quote| value.strip_prefix(quote)?.strip_suffix(quote)).unwrap_or(value);
        if is_object(value) {
            found.push(format!("{name}={value}"));
        }
    }
    found.extend(body(&e.response, e.body()));
    hits.extend(found.into_iter().map(|evidence| SERIALIZED.hit().evidence(evidence)));
}

/// A name that a cookie may have, and its value.
fn cookie(text: &str) -> Option<(&str, &str)> {
    let (name, value) = text.split_once('=')?;
    let name = Bytes::trim(name);
    let allowed = !name.is_empty() && !name.starts_with('$') && name.bytes().all(|b| b.is_ascii_graphic() && !matches!(b, b',' | b';'));
    allowed.then_some((name, Bytes::trim(value)))
}

static ASP_NET_STATE: Kind = Kind {
    id: "10094-1",
    name: "ASP.NET ViewState Disclosure",
    description: "An ASP.NET ViewState was disclosed by the application/web server.",
    solution: "Manually confirm that the ASP.NET ViewState does not leak sensitive information, and that the data cannot be aggregated/used to exploit other vulnerabilities.",
    references: &["https://learn.microsoft.com/en-us/previous-versions/bb386448(v=vs.140)", "https://projects.webappsec.org/w/page/13246936/Information%20Leakage"],
    ..BASE64
};

static ASP_NET_STATE_WITHOUT_MAC: Kind = Kind {
    id: "10094-2",
    name: "ASP.NET ViewState Integrity",
    risk: Severity::High,
    description: "The application does not use a Message Authentication Code (MAC) to protect the integrity of the ASP.NET ViewState, which can be tampered with by a malicious client.",
    solution: "Ensure that all ASP.NET ViewStates are protected from tampering, by using a MAC, generated using a secure algorithm, and a secret key on the server side. This is the default configuration on modern ASP.NET installation, by may be over-ridden programmatically, or via the ASP.NET configuration.",
    references: &[
        "https://learn.microsoft.com/en-us/previous-versions/bb386448(v=vs.140)",
        "https://www.jardinesoftware.net/2012/02/06/asp-net-tampering-with-event-validation-part-1/",
    ],
    cwe: 642,
    ..BASE64
};

static BASE64: Kind = Kind {
    id: "10094-3",
    name: "Base64 Disclosure",
    risk: Severity::Info,
    confidence: Confidence::Firm,
    description: "Base64 encoded data was disclosed by the application/web server. Note: in the interests of performance not all base64 strings in the response were analyzed individually, the entire response should be looked at by the analyst/security team/developer(s).",
    solution: "Manually confirm that the Base64 data does not leak sensitive information, and that the data cannot be aggregated/used to exploit other vulnerabilities.",
    references: &["https://projects.webappsec.org/w/page/13246936/Information%20Leakage"],
    cwe: 319,
    wasc: 13,
};

fn base64(e: &Exchange, threshold: Threshold, hits: &mut Vec<Hit>) {
    static ENCODED: LazyLock<Regex> = LazyLock::new(|| regex(r"(?-u)[a-zA-Z0-9+\\/\-_]{30,}={0,2}"));
    let mut room = MAX_XML;
    let head = head(&e.response, &["ETag", "Authorization", "X-ChromeLogger-Data", "X-ChromePhp-Data"]);
    for found in [head.as_str(), e.body()].into_iter().flat_map(|text| ENCODED.find_iter(text)).map(|m| m.as_str()) {
        let Some(data) = view_state::base64_decode(found.replace('-', "+").replace('_', "/").as_bytes()) else { continue };
        // Not one digit in 30 characters has a chance of less than 1%, no small or no capital letter far less.
        if ![u8::is_ascii_digit, u8::is_ascii_lowercase, u8::is_ascii_uppercase].iter().all(|is| found.bytes().any(|b| is(&b))) {
            continue;
        }
        let state = if found.contains(['-', '_']) { None } else { view_state::to_xml(&data, &mut room) };
        if let Some((xml, protected)) = state {
            hits.push(ASP_NET_STATE.hit().evidence(xml.as_str()));
            if !protected {
                hits.push(ASP_NET_STATE_WITHOUT_MAC.hit().evidence(xml));
            }
        } else {
            hits.push(BASE64.hit().evidence(found).other(String::from_utf8_lossy(&data)));
        }
        if threshold != Threshold::Low {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read as _;

    use super::super::testing::{exchange, hits_at};
    use super::*;
    use crate::core::HttpService;
    use Threshold::{High, Low, Medium};

    const GET: &str = "GET https://www.example.com/test/ HTTP/1.1\n\n";
    const EVERY: [Threshold; 3] = [Low, Medium, High];

    fn raised(id: u32, threshold: Threshold, request: &str, response: &str) -> Vec<Hit> {
        hits_at(RULES.iter().find(|r| r.id == id).unwrap(), threshold, request, response)
    }

    fn evidence(hits: &[Hit]) -> Vec<&str> {
        hits.iter().map(|h| h.evidence.as_str()).collect()
    }

    fn typed(content_type: &str, body: &str) -> String {
        format!("HTTP/1.1 200 OK\nServer: Apache-Coyote/1.1\nContent-Type: {content_type}\n\n{body}")
    }

    /// The seconds since 1970 that many months from now.
    fn months(n: i32) -> String {
        let (now, span) = (Utc::now(), Months::new(n.unsigned_abs()));
        if n < 0 { now - span } else { now + span }.timestamp().to_string()
    }

    #[test]
    fn timestamps_are_told_from_other_numbers() {
        let raised = |threshold, text: &str| {
            let hits = raised(10096, threshold, GET, &format!("HTTP/1.1 200 OK\n\n{{\"date\":{text}}}"));
            assert!(hits.iter().all(|h| h.param.is_empty()));
            evidence(&hits).join(" ")
        };
        for text in [
            "00000000",
            "000000000",
            "0000000000",
            "0.33333333%",
            "0.33333333em",
            "0.33333333rem",
            "1.1592500000000001",
            "000000000000000000000000000000001",
            "a{color:#00000042!important;background-color:transparent!important}",
            "111111111",
            "222222222",
            "999999999",
            "1234567890",
            "1111111111",
            "2147483648",
            "2222222222",
            "3333333333",
            "9876543210",
            "10000000000",
        ] {
            assert_eq!(raised(Medium, text), "", "{text}");
        }
        assert_eq!((raised(Medium, &format!("{}%", months(0))), raised(Low, "2147483648")), (String::new(), String::new()));
        // In ten years at the most, and before 2038.
        let future = months(120).parse::<i64>().unwrap().min(i32::MAX.into()) - 1;
        for (text, at_medium, at_high) in [
            (months(0), true, true),
            (months(-6), true, true),
            (months(6), true, true),
            (months(-36), true, false),
            (months(36), true, false),
            (months(-9 * 12), true, false),
            (future.to_string(), true, false),
            ("1000000000".into(), false, false),
        ] {
            let expected = |raised: bool| if raised { text.as_str() } else { "" };
            assert_eq!([raised(Low, &text), raised(Medium, &text), raised(High, &text)], [&text, expected(at_medium), expected(at_high)], "{text}");
        }
        assert_eq!(raised(High, "2147483647"), "");
        for (one, other, at_high) in [(months(6), months(18), 0), (months(-18), months(-6), 1)] {
            let both = format!("{one},\"endDate\":\"{other}\"");
            assert_eq!((raised(Medium, &both), raised(High, &both)), (format!("{one} {other}"), [&one, &other][at_high].clone()));
        }
    }

    #[test]
    fn a_timestamp_says_where_it_is_and_when() {
        let hits = raised(10096, Low, GET, "HTTP/1.1 200 OK\nx-timestamp: 1704114087\n\n");
        let time = DateTime::from_timestamp(1_704_114_087, 0).unwrap().with_timezone(&Local).format("%Y-%m-%d %H:%M:%S");
        assert_eq!(hits, [TIMESTAMP.hit().param("x-timestamp").evidence("1704114087").other(format!("1704114087, which evaluates to: {time}."))]);
        assert_eq!((TIMESTAMP.name, TIMESTAMP.cwe), ("Timestamp Disclosure - Unix", 497));
    }

    #[test]
    fn timestamps_do_not_count_everywhere() {
        let time = months(-6);
        for header in TIMED.into_iter().chain(["nel", "AGE", "etaG"]) {
            assert_eq!(raised(10096, Medium, GET, &format!("HTTP/1.1 200 OK\n{header}: {time}\n\n")), [], "{header}");
        }
        for name in ["font.woff", "font.woff2", "font.ttf", "font.otf"] {
            assert_eq!(raised(10096, Medium, &format!("GET http://example.com/{name} HTTP/1.1\n\n"), &format!("HTTP/1.1 200 OK\n\n{time}")), [], "{name}");
        }
        for font in ["font/ttf", "font/otf", "font/woff", "font/woff2"] {
            assert_eq!(raised(10096, Medium, GET, &typed(font, &time)), [], "{font}");
        }
        assert_eq!(EVERY.map(|t| raised(10096, t, GET, &typed("javascript", &time)).len()), [1, 1, 0]);
    }

    #[test]
    fn hashes_are_known_by_their_form() {
        for (hash, kinds) in [
            ("$LM$299BD128C1101FD6", vec![1]),
            ("$K4$aabbccdd11223344,", vec![2]),
            ("$2a$05$bvIG6Nmid91Mu9RcmmWZfO5HJIMCT8riNW0hEp8f6/FuA2/mHZFpe", vec![3, 7]),
            ("$2y$05$bvIG6Nmid91Mu9RcmmWZfO5HJIMCT8riNW0hEp8f6/FuA2/mHZFpe", vec![3]),
            ("$1$O3JMY.Tw$AdLnLjQ/5jXF9.MTp3gHv/", vec![4]),
            ("$5$MnfsQ4iN$ZMTppKN16y/tIsUYs/obHlhdP.Os80yXhTurpBMUbA5", vec![5]),
            ("$5$rounds=5000$usesomesillystri$KqJWpanXZHKq2BOB43TSaYhEWsQ1Lr5QNyPCDH/Tp.6", vec![5]),
            ("$6$zWwwXKNj$gLAOoZCjcr8p/.VgV/FkGC3NX7BsXys3KHYePfuIGMNjY83dVxugPYlxVg/evpcVEJLT/rSwZcDMlVVf/bhf.1", vec![6]),
            ("$6$rounds=5000$usesomesillystri$D4IrlXatmP7rx3P3InaxBeoomnAihCKRVQP22JZ6EY47Wc6BkroIuUUBOov1i.S5KPgErtP/EN5mcO.ChWQW21", vec![6]),
            ("$2$05$bvIG6Nmid91Mu9RcmmWZfO5HJIMCT8riNW0hEp8f6/FuA2/mHZFpe", vec![7]),
            ("0E6A48F765D0FFFFF6247FA80D748E615F91DD0C7431E4D9", vec![9]),
            ("cf83e1357eefb8bdf1542850d66d8007d620e4050b5715dc83f4a921d36ce9ce47d0d13c5d85f2b0ff8318d2877eec2f63b931bd47417a81a538327af927da3e", vec![10]),
            ("38b060a751ac96384cd9327eb1b1e36a21fdb71114be07434c0cc7bf63f6e1da274edebfe76f65fbd51ad2f14898b95b", vec![11]),
            ("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855", vec![12]),
            ("d14a028c2a3a2bc9476102bb288234c415a2b01f828ea62ac5b3e42f", vec![13]),
            ("da39a3ee5e6b4b0d3255bfef95601890afd80709", vec![14]),
            ("DD6433D07B73FC14A2A4D03C5A8FAA90", vec![15]),
            ("cc03e747a6afbbcbf8be7668acfebee5", vec![15]),
            ("mm6433d07b73fc14a2a4d03c5a8faa90", vec![]),
        ] {
            let response = typed("text/html", &format!("{{\"hash\": \"{hash}\"}}"));
            let hits = raised(10097, Low, GET, &response);
            let expected: Vec<Hit> = kinds.iter().map(|k| HASHES[k - 1].0.hit().evidence(hash)).collect();
            assert_eq!(hits, expected, "{hash}");
            // The sure ones need no low threshold.
            let sure = kinds.iter().filter(|k| **k < 9).count();
            assert_eq!([Medium, High].map(|t| raised(10097, t, GET, &response).len()), [sure; 2], "{hash}");
        }
        for prefix in ["$NT$", "$3$$"] {
            let hits = raised(10097, Medium, GET, &typed("text/html", &format!("{prefix}7f8fe03093cc84b267b109625f6bbf4b")));
            assert_eq!(hits.iter().map(|h| h.kind.id).collect::<Vec<_>>(), ["10097-8"]);
        }
        for (i, (kind, _)) in HASHES.iter().enumerate() {
            assert_eq!((kind.id, kind.cwe), (format!("10097-{}", i + 1).as_str(), 497));
        }
        assert_eq!(HASHES[14].0.name, "Hash Disclosure - MD4 / MD5");
    }

    #[test]
    fn hashes_are_found_in_headers_requests_and_text() {
        let hash = "cc03e747a6afbbcbf8be7668acfebee5";
        let cookie = |name: &str| format!("HTTP/1.1 200 OK\nContent-Type: text/html\nSet-Cookie: {name}={hash}\n\n");
        assert_eq!(evidence(&raised(10097, Low, GET, &cookie("userid"))), [hash]);
        assert_eq!(raised(10097, Low, GET, &cookie("JSessionID")), []);
        assert_eq!(raised(10097, Low, GET, &typed("image/jpeg", hash)), []);
        let request = format!("POST /{hash} HTTP/1.1\nHost: x\nX-Hash: {hash}\n\nhash={hash}");
        assert_eq!(evidence(&raised(10097, Low, &request, "HTTP/1.1 200 OK\n\n")), [hash; 2]);
        // Both a sure one and one that is not.
        let script = typed("text/javascript", "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFEFFFFEE37 $LM$299BD128C1101FD6");
        assert_eq!(EVERY.map(|t| raised(10097, t, GET, &script).len()), [2, 0, 0]);
    }

    #[test]
    fn every_kind_of_card_is_found() {
        for (card, number) in [
            ("American Express", "370695954010459"),
            ("American Express", "370 6959 5401 0459"),
            ("DinersClub", "30538761461899"),
            ("Discover", "6011377412263580"),
            ("Jcb", "3589738566381370"),
            ("Maestro", "6762355337694692"),
            ("Mastercard", "5264810966944441"),
            ("Mastercard", "5264 8109 66944441"),
            ("Visa", "4716186978544330"),
            ("Visa", "4716 1869 7854 4330"),
        ] {
            let hits = raised(10062, Medium, GET, &typed("application/json", &format!("{{\"cc\": \"{number}\"}}")));
            assert_eq!(hits, [CARD.hit().evidence(number).other(format!("Credit Card Type detected: {card}"))]);
        }
        assert_eq!((CARD.name, CARD.confidence, CARD.cwe, CARD.wasc), ("PII Disclosure", Confidence::Firm, 359, 13));
    }

    #[test]
    fn what_only_looks_like_a_card_is_none() {
        let html = |text: &str| typed("text/html", &format!("{{\"cc\": \"{text}\"}}"));
        // At a low, a medium and a high threshold.
        for (text, expected) in [
            ("8.46786664623715e-47", [0, 0, 0]),
            ("2.14111111111111111e-2", [0, 0, 0]),
            ("2.41111111111111111e-2", [0, 0, 0]),
            ("2.41111111111111111e2", [0, 0, 0]),
            ("2.4111111111111111e2", [0, 0, 0]),
            ("2.4111111111111111", [1, 0, 0]),
            ("1121.4111111111111111.John Smith.808", [1, 0, 0]),
            ("1121,4111111111111111,John Smith,808", [1, 1, 1]),
            ("4111111111111112", [0, 0, 0]),
            // A decimal ends the search.
            ("2.4111111111111111, 4111111111111111", [2, 0, 0]),
            ("\u{20ac}4111111111111111\u{20ac}\u{20ac}\u{20ac}\u{20ac}", [1, 1, 1]),
        ] {
            assert_eq!(EVERY.map(|t| raised(10062, t, GET, &html(text)).len()), expected, "{text}");
        }
        let numbers: String = (1..=15_000).map(|n| format!("{n}\n")).collect();
        assert_eq!(EVERY.map(|t| raised(10062, t, GET, &typed("text/html", &numbers)).len()), [0; 3]);
    }

    #[test]
    fn cards_are_looked_for_in_documents() {
        let get = |path: &str| format!("GET http://example.com/{path} HTTP/1.1\n\n");
        for (path, content_type, expected) in [
            ("generate/", "application/json", [1, 1, 1]),
            ("generate/", "application/xml", [1, 1, 1]),
            ("generate/", "text/html", [1, 1, 1]),
            ("generate/", "text/plain", [1, 0, 0]),
            ("generate/", "application/javascript", [1, 0, 0]),
            ("generate/", "application/pdf", [1, 0, 0]),
            ("test.pdf", "text/html", [1, 0, 0]),
            ("test.PDF", "text/html", [1, 0, 0]),
            ("image.gif", "text/html", [0, 0, 0]),
            ("assets/image", "image/gif", [0, 0, 0]),
            ("styles.css", "text/html", [0, 0, 0]),
            ("assets/styles", "text/css", [0, 0, 0]),
        ] {
            let found = EVERY.map(|t| raised(10062, t, &get(path), &typed(content_type, "{\"cc\": \"4111 1111 1111 1111\"}")));
            assert_eq!(found.each_ref().map(Vec::len), expected, "{path} {content_type}");
            assert!(found.iter().flatten().all(|h| h.evidence == "4111 1111 1111 1111"));
        }
    }

    #[test]
    fn cards_are_looked_for_in_what_a_reader_sees_and_in_scripts() {
        let hidden = "<html><body><script>var data = '{\"identifier\": \"GRID_LAYOUT_4743251660071187\"}';</script>
            <img id=\"GRID_LAYOUT_4743251660071187\" src=\"image.png\"></img>
            <H1 class=\"GRID_LAYOUT_4743251660071187\">Heading One</H1>
            <!-- Example comment GRID_LAYOUT_4743251660071187 --><H1>Heading One</H1>
            </body></html>";
        let script =
            |cc: &str| format!("<html><head><script>var data = '{{\"cc\": \"{cc}\"}}';</script></head><body><H1>Example heading</H1>Totally wonderful content.</body></html>");
        let styled = "<h1 style=\"color:blue;margin-left:85.36370249136206%\">A Blue Heading</h1>";
        for (body, expected) in [
            (hidden, [4, 0, 0]),
            (&script("4743251660071187"), [1, 1, 1]),
            (&script("FOO_4743251660071187"), [1, 0, 0]),
            (styled, [0, 0, 0]),
            (&format!("{styled}\r\nCC: 4743251660071187"), [1, 1, 1]),
            ("<STYLE>4743251660071187</STYLE><p STYLE='4743251660071187' style = 4743251660071187>", [1, 0, 0]),
            ("<p title=4743251660071187><![CDATA[<i>4743251660071187]]><!-- > 4743251660071187", [3, 0, 0]),
            ("<b>4743</b>&#50;516&nbsp;6007</i> 1187", [0, 1, 1]),
        ] {
            let found = EVERY.map(|t| raised(10062, t, GET, &typed("text/html", body)));
            assert_eq!(found.each_ref().map(Vec::len), expected, "{body}");
            assert!(found.iter().flatten().all(|h| without_space(&h.evidence).starts_with("4743251660071187")));
        }
    }

    #[test]
    fn a_hash_of_a_user_name_is_found() {
        let (md5, sha256) = ("21232f297a57a5a743894a0e4a801fc3", "8c6976e5b5410415bde908bd4dee15dfb167a9c873fc4bb8a81f6f2ab448a918");
        let page = |header: &str, body: &str| format!("HTTP/1.1 200 OK\nContent-Type: text/html\nX-Test-Thing: {header}\n\nSome text <h1>Some Title Element</h1>{body}");
        for (response, expected) in [
            (page("", ""), vec![]),
            // Of "Guest".
            (page("", "<i>adb831a7fdd83dd1e2a309ce7591dff8</i>"), vec![]),
            (page("", "<i>21232F297A57A5a743894A0E4A801Fc3</i>"), vec!["21232F297A57A5a743894A0E4A801Fc3"]),
            (page("", &format!("<b>{sha256}</b>")), vec![sha256]),
            (page("", &format!("<b>{md5}</b><b>adb831a7fdd83dd1e2a309ce7591dff8</b><br>{sha256}</b>")), vec![sha256, md5]),
            (page(md5, "<p>Lorem ipsum dolor sit amet</p>"), vec![md5]),
            (page(md5, md5).replace("text/html", "image/jpeg"), vec![]),
        ] {
            assert_eq!(evidence(&raised(10057, Medium, GET, &response)), expected, "{response}");
        }
        for (user, hashes) in USER_NAMES {
            for (kind, hash) in hashes {
                let hits = raised(10057, Medium, GET, &page("", hash));
                assert_eq!((hits.len(), hits[0].other.as_str()), (1, format!("The hash was an {kind}, with value: {hash}").as_str()));
                assert!(hits[0].description.starts_with(&format!("A hash of a username ({user}) was found")));
            }
        }
        assert_eq!((USER_NAME.risk, USER_NAME.confidence, USER_NAME.cwe, USER_NAME.wasc), (Severity::Info, Confidence::Certain, 284, 2));
    }

    #[test]
    fn serialized_objects_are_found_everywhere() {
        let base64 = "rO0ABXNyAApIJEFuT2JqZWN0AAAAAAAAAAECAAB4cA==";
        let escaped = "%C2%AC%C3%AD%00%05sr%00%0AH%24AnObject%00%00%00%00%00%00%00%01%02%00%00xp";
        let file = "Content-Type: application/octet-stream\nContent-Disposition: attachment; filename=\"jso.bin\"";
        let ok = "HTTP/1.1 200 OK\n\n";
        let cases = [
            ("GET / HTTP/1.1\nX-Custom-Info: NOPE\nCookie: NOPE=NOPE\n\n".to_string(), "HTTP/1.1 200 OK\nX-Custom-Info: NOPE\nSet-Cookie: NOPE=NOPE\n\n".to_string(), None),
            (GET.into(), format!("HTTP/1.1 200 OK\nX-Custom-Info: {base64}\n\n"), Some(format!("[Name=X-Custom-Info, Value={base64}]"))),
            (GET.into(), format!("HTTP/1.1 200 OK\nSet-Cookie: CRUNCHY={base64}\n\n"), Some(format!("CRUNCHY={base64}"))),
            (GET.into(), format!("HTTP/1.1 200 OK\nSet-Cookie: CRUNCHY=\"{base64}\"; Path=/\n\n"), Some(format!("CRUNCHY={base64}"))),
            (GET.into(), format!("HTTP/1.1 200 OK\n{file}\n\n{base64}"), Some(String::new())),
            (format!("GET /some_action?q={escaped}&p=&m HTTP/1.1\n\n"), ok.into(), Some(String::new())),
            (format!("GET /some_action?q={base64}&p=&m HTTP/1.1\n\n"), ok.into(), Some(String::new())),
            (format!("GET / HTTP/1.1\nX-Custom-Info: {escaped}\n\n"), ok.into(), Some(format!("[Name=X-Custom-Info, Value={escaped}]"))),
            (format!("GET / HTTP/1.1\nX-Custom-Info: {base64}\n\n"), ok.into(), Some(format!("[Name=X-Custom-Info, Value={base64}]"))),
            (format!("GET / HTTP/1.1\nCookie: CRUNCHY={escaped}\n\n"), ok.into(), Some(format!("CRUNCHY=\"{escaped}\""))),
            (format!("GET / HTTP/1.1\nCookie: a=b; CRUNCHY={base64}\n\n"), ok.into(), Some(format!("CRUNCHY=\"{base64}\""))),
            (format!("GET / HTTP/1.1\n{file}\n\n{base64}"), ok.into(), Some(String::new())),
        ];
        for (request, response, expected) in cases {
            let expected: Vec<Hit> = expected.map(|e| SERIALIZED.hit().evidence(e)).into_iter().collect();
            assert_eq!(raised(90002, Medium, &request, &response), expected, "{request}{response}");
        }
        assert_eq!((SERIALIZED.risk, SERIALIZED.confidence, SERIALIZED.cwe, SERIALIZED.wasc), (Severity::Medium, Confidence::Firm, 502, 0));
    }

    #[test]
    fn a_body_may_be_a_serialized_object_as_it_is() {
        let object = b"\xac\xed\x00\x05sr\x00\x0aH$AnObject\x00\x00\x00\x00\x00\x00\x00\x01\x02\x00\x00xp".as_slice();
        let mut packed = Vec::new();
        flate2::read::GzEncoder::new(object, flate2::Compression::fast()).read_to_end(&mut packed).unwrap();
        let message = |head: &str, body: &[u8]| HttpMessage::new([head.as_bytes(), b"\r\n\r\n", body].concat());
        let (post, ok) = ("POST / HTTP/1.1", "HTTP/1.1 200 OK");
        for (sent, head, received, expected) in
            [(object, ok, b"".as_slice(), 1), (b"", ok, object, 1), (b"", "HTTP/1.1 200 OK\r\nContent-Encoding: gzip", &packed, 1), (b"", ok, b"\xac\xed\x00", 0)]
        {
            let e = Exchange::new(HttpService::new("x", 80, false), message(post, sent), message(head, received));
            let mut hits = Vec::new();
            serialized(&e, Medium, &mut hits);
            assert_eq!(hits.len(), expected);
        }
    }

    #[test]
    fn base64_is_found_but_not_in_every_header() {
        let content = "W/\"45cd-7MlSATHznbvb7qdGT+/VL6oqXM\"";
        let page = |header: &str| format!("HTTP/1.1 200 Ok\n{header}: {content}\n\n");
        for header in ["ETag", "etag", "ETAG", "Authorization", "X-ChromeLogger-Data", "X-ChromePhp-Data"] {
            assert_eq!(raised(10094, Medium, GET, &page(header)), [], "{header}");
        }
        assert_eq!(evidence(&raised(10094, Medium, GET, &page("example"))), ["45cd-7MlSATHznbvb7qdGT+/VL6oqXM"]);
    }

    #[test]
    fn base64_may_be_a_view_state() {
        let signed = "/wEPDwUJODczNjQ5OTk0D2QWAgIDD2QWAgIFDw8WAh4EVGV4dAUWSSBMb3ZlIERvdG5ldEN1cnJ5LmNvbWRkZMHbBY9JqBTvB5/6kXnY15AUSAwa";
        let unsigned = "/wEFGEEgdGV4dCBvZiAyNCBjaGFyYWN0ZXJzLg==";
        let text = "QSB0ZXh0IHRoYXQgaXMgbG9uZyBlbm91Z2gu";
        let ids = |threshold, body: &str| raised(10094, threshold, GET, &typed("text/html", body)).iter().map(|h| h.kind.id).collect::<Vec<_>>();
        for (body, expected) in [
            (signed, &["10094-1"][..]),
            (unsigned, &["10094-1", "10094-2"]),
            (text, &["10094-3"]),
            // Too short, not whole, without a digit, a small or a capital letter.
            ("QSB0ZXh0IHRoYXQgaXMg", &[]),
            ("QSB0ZXh0IHRoYXQgaXMgbG9uZyBlbm91Z=", &[]),
            ("thisIsAVeryLongNameWithoutAnyDigitInIt", &[]),
            ("0123456789abcdef0123456789abcdef", &[]),
            ("0123456789ABCDEF0123456789ABCDEF", &[]),
        ] {
            assert_eq!([ids(Low, body), ids(Medium, body), ids(High, body)], [expected; 3], "{body}");
        }
        let all = format!("{text} {unsigned} {signed}");
        assert_eq!((ids(Low, &all), ids(Medium, &all)), (vec!["10094-3", "10094-1", "10094-2", "10094-1"], vec!["10094-3"]));
        let hits = raised(10094, Low, GET, &typed("text/html", &all));
        assert_eq!((hits[0].evidence.as_str(), hits[0].other.as_str()), (text, "A text that is long enough."));
        assert!(hits[1].evidence.contains("<string>A text of 24 characters.</string>") && hits[1].evidence == hits[2].evidence);
        let kinds = [&ASP_NET_STATE, &ASP_NET_STATE_WITHOUT_MAC, &BASE64].map(|k| (k.name, k.risk, k.confidence, k.cwe, k.wasc));
        let (info, high, firm) = (Severity::Info, Severity::High, Confidence::Firm);
        let expected = [("ASP.NET ViewState Disclosure", info, firm, 319, 13), ("ASP.NET ViewState Integrity", high, firm, 642, 13), ("Base64 Disclosure", info, firm, 319, 13)];
        assert_eq!(kinds, expected);
    }

    #[test]
    fn markup_that_breaks_off_is_searched_once() {
        let started = std::time::Instant::now();
        assert_eq!(visible_text(&Html::new("a</&amp;".repeat(1 << 18))), "a");
        assert!(started.elapsed().as_secs() < 30, "{:?}", started.elapsed());
    }

    #[test]
    fn a_hostile_page_takes_no_longer_than_another() {
        let started = std::time::Instant::now();
        for part in [
            "<",
            "</",
            "<!--",
            "<!-->",
            "<![CDATA[>",
            "&",
            "411 ",
            "4111111111111111 ",
            "1700000000%",
            "/wEW/wEW",
            "$5$rounds=1",
            "a@a.aa",
            "<p style=",
            "<style>",
            "jsessionid=",
            "<input id=__VIEWSTATE>",
        ] {
            let e = exchange(GET, &typed("text/html", &part.repeat(1 << 15)));
            for rule in RULES.iter().chain(view_state::RULES) {
                for threshold in [Low, Medium] {
                    (rule.check)(&e, threshold, &mut Vec::new());
                }
            }
        }
        assert!(started.elapsed().as_secs() < 30, "{:?}", started.elapsed());
    }
}
