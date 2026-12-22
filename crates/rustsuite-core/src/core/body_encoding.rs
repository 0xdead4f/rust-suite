use super::{Bytes, HttpMessage};
use indexmap::IndexMap;
use serde_json::{json, value::RawValue};
use std::fmt::Write as _;
use std::time::{SystemTime, UNIX_EPOCH};

/// Switches a request body between URL-encoded, multipart and JSON encoding: a filter that
/// inspects one form often misses the others.
pub struct BodyEncoding;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BodyEncodingKind {
    Form,
    Multipart,
    Json,
}

const FORM: &str = "application/x-www-form-urlencoded";

impl BodyEncoding {
    pub fn is_multipart(req: &HttpMessage) -> bool {
        req.header("Content-Type").is_some_and(|ct| ct.to_ascii_lowercase().starts_with("multipart/form-data"))
    }

    /// A body is a form when its Content-Type says nothing else.
    pub fn kind_of(req: &HttpMessage) -> BodyEncodingKind {
        if Self::is_multipart(req) {
            return BodyEncodingKind::Multipart;
        }
        if req.header("Content-Type").is_some_and(|ct| ct.to_lowercase().contains("json")) { BodyEncodingKind::Json } else { BodyEncodingKind::Form }
    }

    /// Convert the body in place, with its Content-Type and Content-Length. A body that is missing,
    /// already in that encoding or unreadable is left alone. Returns whether the message changed.
    pub fn convert(req: &mut HttpMessage, target: BodyEncodingKind, boundary: &str) -> bool {
        if !req.is_request() || req.body().is_empty() {
            return false;
        }
        let from = Self::kind_of(req);
        if from == target {
            return false;
        }
        let fields = match from {
            BodyEncodingKind::Multipart => {
                let ct = req.header("Content-Type");
                Self::parse_multipart(&req.body_text(), Self::boundary_of(ct.as_deref()).as_deref())
            }
            BodyEncodingKind::Json => Self::parse_json(&req.body_text()),
            BodyEncodingKind::Form => Some(form_fields(&req.body_text())),
        };
        let Some(fields) = fields else { return false };
        let body = match target {
            BodyEncodingKind::Form => {
                req.set_header("Content-Type", FORM);
                form_body(&fields)
            }
            BodyEncodingKind::Multipart => {
                req.set_header("Content-Type", &format!("multipart/form-data; boundary={boundary}"));
                multipart_body(&fields, boundary)
            }
            BodyEncodingKind::Json => {
                req.set_header("Content-Type", "application/json");
                let members: Vec<String> = fields.iter().map(|(n, v)| format!("{}:{}", json!(n), json!(v))).collect();
                format!("{{{}}}", members.join(","))
            }
        };
        req.set_body(&Bytes::bytes(&body));
        req.update_content_length();
        true
    }

    /// The top-level names and values of a JSON object, or `None` when the body
    /// is not one. A string gives its text, null gives "", anything else its source text.
    pub(crate) fn parse_json(body: &str) -> Option<Vec<(String, String)>> {
        let members: IndexMap<String, &RawValue> = serde_json::from_str(body).ok()?;
        let text = |v: &str| match v {
            "null" => Some(String::new()),
            v if v.starts_with('"') => serde_json::from_str(v).ok(),
            v => Some(v.to_string()),
        };
        members.into_iter().map(|(k, v)| Some((k, text(v.get())?))).collect()
    }

    /// A boundary unlikely to occur in a form value.
    pub fn new_boundary() -> String {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64);
        format!("----RustSuiteFormBoundary{nanos:x}")
    }

    pub(crate) fn boundary_of(content_type: Option<&str>) -> Option<String> {
        let ct = content_type?;
        let i = ct.to_ascii_lowercase().find("boundary=")?;
        let mut b = Bytes::trim(&ct[i + 9..]);
        if let Some(semi) = b.find(';') {
            b = Bytes::trim(&b[..semi]);
        }
        if b.len() >= 2 && b.starts_with('"') && b.ends_with('"') {
            b = &b[1..b.len() - 1];
        }
        (!b.is_empty()).then(|| b.to_string())
    }

    pub(crate) fn parse_multipart(body: &str, boundary: Option<&str>) -> Option<Vec<(String, String)>> {
        let delim = format!("--{}", boundary?);
        let mut at = body.find(&delim)?;
        let mut out = Vec::new();
        loop {
            let start = at + delim.len();
            if body[start..].starts_with("--") {
                break; // closing delimiter
            }
            let Some(next) = body[start..].find(&delim).map(|k| start + k) else {
                break;
            };
            let mut part = &body[start..next];
            if let Some(p) = part.strip_prefix("\r\n") {
                part = p;
            } else if let Some(p) = part.strip_prefix('\n') {
                part = p;
            }
            let (gap, skip) = match part.find("\r\n\r\n") {
                Some(g) => (Some(g), 4),
                None => (part.find("\n\n"), 2),
            };
            if let Some(gap) = gap {
                let head = &part[..gap];
                let mut value = &part[gap + skip..];
                if let Some(v) = value.strip_suffix("\r\n") {
                    value = v;
                } else if let Some(v) = value.strip_suffix('\n') {
                    value = v;
                }
                if let Some(name) = attribute(head, "name") {
                    out.push((name, value.to_string()));
                }
            }
            at = next;
        }
        Some(out)
    }
}

/// The `attr="..."` value in a part's headers.
pub(crate) fn attribute(head: &str, attr: &str) -> Option<String> {
    let lower = head.to_ascii_lowercase();
    let key = format!("{attr}=\"");
    let mut i = 0;
    while let Some(k) = lower[i..].find(&key).map(|k| i + k) {
        // "name=" must not be the tail of "filename=".
        if lower[..k].chars().next_back().is_none_or(|c| !(c.is_alphabetic() || c.is_ascii_digit())) {
            let vs = k + key.len();
            return head[vs..].find('"').map(|e| head[vs..vs + e].to_string());
        }
        i = k + key.len();
    }
    None
}

fn form_fields(body: &str) -> Vec<(String, String)> {
    body.split('&')
        .filter(|p| !p.is_empty())
        .map(|pair| match pair.find('=') {
            None => (decode(pair), String::new()),
            Some(eq) => (decode(&pair[..eq]), decode(&pair[eq + 1..])),
        })
        .collect()
}

fn form_body(fields: &[(String, String)]) -> String {
    fields.iter().map(|(n, v)| format!("{}={}", encode(n), encode(v))).collect::<Vec<_>>().join("&")
}

fn multipart_body(fields: &[(String, String)], boundary: &str) -> String {
    let mut sb = String::new();
    for (n, v) in fields {
        let _ = write!(sb, "--{boundary}\r\nContent-Disposition: form-data; name=\"{}\"\r\n\r\n{v}\r\n", n.replace('"', "%22"));
    }
    let _ = write!(sb, "--{boundary}--\r\n");
    sb
}

fn encode(s: &str) -> String {
    let mut sb = String::new();
    for c in Bytes::bytes(s) {
        if c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.' | b'~') {
            sb.push(c as char);
        } else if c == b' ' {
            sb.push('+');
        } else {
            let _ = write!(sb, "%{c:02X}");
        }
    }
    sb
}

fn decode(s: &str) -> String {
    let cs: Vec<char> = s.chars().collect();
    let hex = |k: usize| cs.get(k).and_then(|c| c.to_digit(16));
    let mut sb = String::new();
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        if c == '+' {
            sb.push(' ');
        } else if let (true, Some(h), Some(l)) = (c == '%', hex(i + 1), hex(i + 2)) {
            sb.push(char::from((h * 16 + l) as u8));
            i += 2;
        } else {
            sb.push(c);
        }
        i += 1;
    }
    sb
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_members_are_read_in_order_and_numbers_as_written() {
        let p = |s: &str| BodyEncoding::parse_json(s);
        let kv = |v: &[(&str, &str)]| Some(v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<Vec<_>>());
        assert_eq!(p(r#" {"a":1.5e3,"b":null,"c":[1,{"x":true}],"d":"q\"A","a":"z"} "#), kv(&[("a", "z"), ("b", ""), ("c", r#"[1,{"x":true}]"#), ("d", "q\"A")]));
        assert_eq!(p("{}"), kv(&[]));
        for bad in ["[1,2", "", "{", r#"{"a":1,}"#, r#"{"a":01x}"#, r#"{"a":1e}"#, r#"{"a":"\x"}"#, r#"{"a":[1,]}"#, r#"{"a":tru}"#, r#"{"a":1} tail"#, r#"{"a":"\ud800"}"#] {
            assert_eq!(p(bad), None, "{bad}");
        }
        let deep = format!("{}1{}", "[".repeat(100_000), "]".repeat(100_000));
        assert_eq!(p(&format!("{{\"a\":{deep}}}")), kv(&[("a", &deep)]));
    }

    #[test]
    fn codecs() {
        assert_eq!(decode("a+b%2x%41%4"), "a b%2xA%4");
        assert_eq!(encode("a b&é~"), "a+b%26%E9~");
        assert_eq!(BodyEncoding::boundary_of(Some("multipart/form-data; BOUNDARY=\"x y\"; a=b")), Some("x y".into()));
        assert_eq!(attribute("Content-Disposition: form-data; filename=\"f\"; name=\"n\"", "name"), Some("n".into()));
    }
}
