//! Putting a payload into one parameter of a request. The parameters come from [`HttpMessage::parameters`], which gives the
//! byte offsets of each value, so a payload replaces just that span and the rest of the request stays as it was.

use url::form_urlencoded::byte_serialize;

#[cfg(test)]
use crate::core::Bytes;
use crate::core::{HttpMessage, Param, ParamType};

/// The request with `param`'s value replaced by `payload`, encoded as its place needs so that the server reads back what the
/// rule meant, and the Content-Length put right where the body changed.
pub fn inject(request: &HttpMessage, param: &Param, payload: &str) -> HttpMessage {
    splice(request, param, &encode(param.kind(), payload))
}

/// As [`inject`], but `payload` goes in exactly as it is, for a rule that has already encoded it or wants none.
pub fn inject_raw(request: &HttpMessage, param: &Param, payload: &str) -> HttpMessage {
    splice(request, param, payload)
}

fn splice(request: &HttpMessage, param: &Param, value: &str) -> HttpMessage {
    let raw = request.raw();
    // The offsets are into this request; a crafted one could still be out of order, so clamp.
    let end = param.value_end().min(raw.len());
    let start = param.value_start().min(end);
    let mut out = Vec::with_capacity(raw.len() - (end - start) + value.len());
    out.extend_from_slice(&raw[..start]);
    out.extend_from_slice(value.as_bytes());
    out.extend_from_slice(&raw[end..]);
    let mut message = HttpMessage::new(out);
    // Only a body change moves the Content-Length; a header line stays its own length.
    if matches!(param.kind(), ParamType::Body | ParamType::Json | ParamType::Xml | ParamType::Multipart) {
        message.update_content_length();
    }
    message
}

/// `payload` as it must be written in a value of this kind to come back unchanged at the server.
fn encode(kind: ParamType, payload: &str) -> String {
    match kind {
        ParamType::Url | ParamType::Body => byte_serialize(payload.as_bytes()).collect(),
        ParamType::Cookie => percent(payload, |b| b <= b' ' || matches!(b, b'"' | b',' | b';' | b'\\' | b'%') || b >= 0x7f),
        ParamType::Json => json_string(payload),
        ParamType::Xml => xml_text(payload),
        // A multipart value and a header value are written as they are.
        ParamType::Multipart | ParamType::Header => payload.into(),
    }
}

/// `text` with every byte for which `escape` holds written as `%XX`.
fn percent(text: &str, escape: impl Fn(u8) -> bool) -> String {
    let mut out = String::with_capacity(text.len());
    for &b in text.as_bytes() {
        if escape(b) {
            out.push_str(&format!("%{b:02X}"));
        } else {
            out.push(b as char);
        }
    }
    out
}

/// The inside of a JSON string: the span a JSON parameter gives is between the quotes, so only these need escaping.
fn json_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// XML text, with the five characters that would otherwise start markup written as entities.
fn xml_text(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

/// The value that `request` now has for the parameter named `name`, read back from the sent bytes. For tests.
#[cfg(test)]
pub(crate) fn value_of(request: &HttpMessage, name: &str) -> Option<String> {
    request.parameters().into_iter().find(|p| p.name() == name).map(|p| {
        let raw = request.raw();
        Bytes::str(&raw[p.value_start()..p.value_end()])
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(head_body: &str) -> HttpMessage {
        HttpMessage::new(head_body.replace('\n', "\r\n").into_bytes())
    }

    /// The parameter named `name`, from the request.
    fn param(request: &HttpMessage, name: &str) -> Param {
        request.parameters().into_iter().find(|p| p.name() == name).expect("a parameter by that name")
    }

    #[test]
    fn a_query_value_is_replaced_and_url_encoded() {
        let r = request("GET /p?id=1&q=x HTTP/1.1\nHost: a\n\n");
        let out = inject(&r, &param(&r, "id"), "' OR '1'='1");
        assert!(Bytes::str(out.raw()).starts_with("GET /p?id=%27+OR+%27"), "{}", Bytes::str(out.raw()));
        // The other parameter is untouched, and reads back as the payload decodes.
        assert_eq!(value_of(&out, "q").as_deref(), Some("x"));
        assert_eq!(param(&out, "id").value(), "%27+OR+%27"[..].to_string() + "1%27%3D%271");
    }

    #[test]
    fn a_form_body_value_is_replaced_and_the_length_is_put_right() {
        let r = request("POST /login HTTP/1.1\nHost: a\nContent-Type: application/x-www-form-urlencoded\nContent-Length: 11\n\nuser=a&pw=b");
        let out = inject(&r, &param(&r, "pw"), "<script>");
        assert_eq!(out.header("Content-Length").as_deref(), Some(out.body().len().to_string().as_str()));
        assert!(Bytes::str(out.body()).ends_with("pw=%3Cscript%3E"), "{}", Bytes::str(out.body()));
    }

    #[test]
    fn a_json_string_value_is_escaped_not_url_encoded() {
        let r = request("POST / HTTP/1.1\nHost: a\nContent-Type: application/json\nContent-Length: 20\n\n{\"name\":\"bob\",\"n\":1}");
        let out = inject(&r, &param(&r, "name"), "a\"b");
        assert!(Bytes::str(out.body()).contains("\"name\":\"a\\\"b\""), "{}", Bytes::str(out.body()));
    }

    #[test]
    fn a_raw_injection_keeps_the_payload_byte_for_byte() {
        let r = request("GET /p?id=1 HTTP/1.1\nHost: a\n\n");
        let out = inject_raw(&r, &param(&r, "id"), "1 AND 1=1");
        assert!(Bytes::str(out.raw()).starts_with("GET /p?id=1 AND 1=1 HTTP/1.1"), "{}", Bytes::str(out.raw()));
    }

    #[test]
    fn a_cookie_value_is_percent_encoded_for_the_characters_a_cookie_forbids() {
        let r = request("GET / HTTP/1.1\nHost: a\nCookie: sid=abc\n\n");
        let out = inject(&r, &param(&r, "sid"), "a;b c");
        assert_eq!(value_of(&out, "sid").as_deref(), Some("a%3Bb%20c"));
    }
}
