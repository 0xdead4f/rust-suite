//! Text and requests put into another form. Nothing is sent.

use serde::Deserialize;
use serde_json::json;

use super::traffic::{entry, written};
use super::{Effect, Run, Tool, object, parse};
use crate::core::{BodyEncoding, BodyEncodingKind, Bytes};
use crate::intruder::payload_rules::{PayloadRules, hex_decode};
use crate::ui::{ConvertKind, MessageActions, MessageEditorModel, TextCharset};

const HEX_ENCODE: &str = "Encode as ASCII hex";
const HEX_DECODE: &str = "Decode as ASCII hex";

pub(super) fn tools() -> Vec<Tool> {
    let mut ways: Vec<String> = ConvertKind::GROUPS.iter().flat_map(|(_, kinds)| *kinds).map(|k| k.label().into()).collect();
    ways.extend([HEX_ENCODE.into(), HEX_DECODE.into()]);
    ways.extend(PayloadRules::hashes());
    vec![
        Tool::new(
            "transform",
            Effect::Reads,
            "Encode, decode or hash text exactly. Text is taken as UTF-8; a hash and bytes that are not text come back as hex. Read a JWT by decoding each of its parts with Base64 URL-decode.",
            object(json!({"text": {"type": "string"}, "how": {"type": "string", "enum": ways}}), &["text", "how"]),
            |_, args| transform(&parse(args)?),
        ),
        Tool::new(
            "convert_request",
            Effect::Reads,
            "Put a request into another form and get it back, without sending it: either a recorded one, by number, or one by url and request. method turns a GET into a POST with the query as its body, and any other method into a GET; form, multipart and json change the encoding of the body; curl gives the command that sends it.",
            object(
                json!({
                    "number": {"type": "integer"},
                    "url": {"type": "string", "description": "Scheme, host and port, such as https://example.com:8443"},
                    "request": {"type": "string", "description": "The raw HTTP/1.1 request"},
                    "to": {"type": "string", "enum": ["method", "form", "multipart", "json", "curl"]},
                }),
                &["to"],
            ),
            |run, args| convert_request(run, &parse(args)?),
        ),
    ]
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Transform {
    text: String,
    how: String,
}

fn transform(a: &Transform) -> Result<String, String> {
    let out = match a.how.as_str() {
        HEX_ENCODE => Some(Bytes::to_hex(a.text.as_bytes()).into_bytes()),
        HEX_DECODE => hex_decode(&a.text).map(|bytes| Bytes::bytes(&bytes)),
        // The rules take a string of bytes, one character each.
        how if PayloadRules::hashes().iter().any(|h| h == how) => Some(PayloadRules::hash(&Bytes::str(a.text.as_bytes()), how).into_bytes()),
        how => {
            let kind = ConvertKind::GROUPS.iter().flat_map(|(_, kinds)| *kinds).find(|k| k.label() == how);
            kind.ok_or_else(|| format!("{how} is not a way to transform text."))?.apply(&a.text, TextCharset::UTF8)
        }
    };
    let out = out.ok_or_else(|| format!("{} does not fit this text.", a.how))?;
    Ok(String::from_utf8(out).unwrap_or_else(|e| format!("Not text. As hex: {}", Bytes::to_hex(e.as_bytes()))))
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum To {
    Method,
    Form,
    Multipart,
    Json,
    Curl,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConvertRequest {
    number: Option<i32>,
    url: Option<String>,
    request: Option<String>,
    to: To,
}

fn convert_request(run: &Run, a: &ConvertRequest) -> Result<String, String> {
    let (service, mut request) = match (a.number, &a.url, &a.request) {
        (Some(n), None, None) => {
            let e = entry(run, n)?;
            (e.service().clone(), e.request().ok_or("That request was not recorded.")?.copy())
        }
        (None, Some(url), Some(request)) => written(url, request.as_bytes())?,
        _ => return Err("Give either number, or url and request.".into()),
    };
    let encoding = match a.to {
        To::Curl => return Ok(MessageActions::curl(Some(&service), &request)),
        To::Method => {
            let mut editor = MessageEditorModel::new(None, MessageEditorModel::REQUEST, true);
            editor.set_message(Some(service), Some(request), None);
            editor.toggle_method();
            return Ok(String::from_utf8_lossy(editor.message().raw()).into_owned());
        }
        To::Form => BodyEncodingKind::Form,
        To::Multipart => BodyEncodingKind::Multipart,
        To::Json => BodyEncodingKind::Json,
    };
    if !BodyEncoding::convert(&mut request, encoding, &BodyEncoding::new_boundary()) {
        return Err("The request has no body, has that encoding already, or has a body that cannot be read as names and values.".into());
    }
    Ok(String::from_utf8_lossy(request.raw()).into_owned())
}
