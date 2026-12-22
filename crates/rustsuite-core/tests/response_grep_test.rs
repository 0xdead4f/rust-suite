use rustsuite_core::core::{Bytes, HttpMessage};
use rustsuite_core::intruder::{CellValue, Extract, Match, PAYLOAD_COLUMN, Payloads, ResponseGrep};
use std::collections::HashMap;

fn resp() -> HttpMessage {
    HttpMessage::new(Bytes::bytes(
        "HTTP/1.1 200 OK\r\nServer: Demo\r\nSet-Cookie: sid=abc123; Path=/\r\n\r\n\
         <html><input name=\"csrf\" value=\"TOK99\"> Welcome admin, SQL Error near admin\nnext</html>",
    ))
}

fn sent(items: &[Option<&str>]) -> Vec<Option<String>> {
    items.iter().map(|o| o.map(str::to_string)).collect()
}

fn delim(start: &str, end: &str, cs: bool, no_headers: bool, max: i32) -> Extract {
    Extract::new("", start, end, "", cs, no_headers, max)
}

fn expr(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

#[test]
fn simple_grep_match_is_case_insensitive_by_default_and_literal() {
    let g = ResponseGrep::new(Some(Match::simple(expr(&["sql error", "missing", "a.c"]))), None, None);
    let v = g.evaluate(Some(&resp()), None);
    assert_eq!(v[0], CellValue::Bool(true), "matches ignoring case");
    assert_eq!(v[1], CellValue::Bool(false), "absent expression");
    assert_eq!(v[2], CellValue::Bool(false), "a dot is literal in a simple match");
}

#[test]
fn grep_match_honours_case_regex_and_header_exclusion() {
    let cs = ResponseGrep::new(Some(Match { expressions: expr(&["sql error"]), regex: false, case_sensitive: true, exclude_headers: false }), None, None);
    assert_eq!(cs.evaluate(Some(&resp()), None)[0], CellValue::Bool(false), "case sensitive miss");
    let re = ResponseGrep::new(Some(Match { expressions: expr(&["sid=[a-z]+\\d+", "("]), regex: true, case_sensitive: false, exclude_headers: false }), None, None);
    assert_eq!(re.evaluate(Some(&resp()), None)[0], CellValue::Bool(true), "regex match");
    assert_eq!(re.evaluate(Some(&resp()), None)[1], CellValue::Bool(false), "a bad regex never matches");
    let body = ResponseGrep::new(Some(Match { expressions: expr(&["Server: Demo"]), regex: false, case_sensitive: false, exclude_headers: true }), None, None);
    assert_eq!(body.evaluate(Some(&resp()), None)[0], CellValue::Bool(false), "headers excluded");
}

#[test]
fn grep_extract_takes_the_text_between_two_delimiters() {
    let g = ResponseGrep::new(
        None,
        Some(vec![
            delim("value=\"", "\"", false, false, 100),
            delim("WELCOME ", "", false, false, 5),
            delim("WELCOME ", "", true, false, 100),
            delim("Set-Cookie: ", ";", false, true, 100),
        ]),
        None,
    );
    let v = g.evaluate(Some(&resp()), None);
    assert_eq!(v[0], CellValue::Str("TOK99".into()), "between start and end");
    assert_eq!(v[1], CellValue::Str("admin".into()), "to end of line, capped at the maximum length");
    assert_eq!(v[2], CellValue::Str(String::new()), "case sensitive start not found");
    assert_eq!(v[3], CellValue::Str(String::new()), "header value not visible when headers are excluded");
}

#[test]
fn grep_extract_by_regex_takes_the_first_group() {
    let g = ResponseGrep::new(None, Some(vec![Extract::new("session", "", "", "sid=(\\w+)", false, false, 0), Extract::new("", "", "", "TOK\\d+", false, false, 0)]), None);
    let v = g.evaluate(Some(&resp()), None);
    assert_eq!(v[0], CellValue::Str("abc123".into()), "first capture group");
    assert_eq!(v[1], CellValue::Str("TOK99".into()), "whole match when the pattern has no group");
    assert_eq!(g.column_names(), expr(&["session", "TOK\\d+"]), "captions fall back to the expression");
}

#[test]
fn grep_payloads_counts_reflections_of_the_submitted_payloads() {
    let g = ResponseGrep::new(None, None, Some(Payloads::new(true, false, false, false)));
    assert_eq!(g.evaluate(Some(&resp()), Some(&sent(&[Some("ADMIN"), None])))[0], CellValue::Int(2), "counted ignoring case");
    assert_eq!(g.evaluate(Some(&resp()), Some(&sent(&[Some("admin"), Some("admin")])))[0], CellValue::Int(2), "a repeated payload is counted once");
    let cs = ResponseGrep::new(None, None, Some(Payloads::new(true, true, false, false)));
    assert_eq!(cs.evaluate(Some(&resp()), Some(&sent(&[Some("ADMIN")])))[0], CellValue::Int(0), "case sensitive");

    let r = HttpMessage::new(Bytes::bytes("HTTP/1.1 200 OK\r\n\r\nq=a%26b and a&b, a&b"));
    let mut pre = ResponseGrep::new(None, None, Some(Payloads::new(true, false, false, true)));
    pre.set_originals(HashMap::from([("a%26b".to_string(), "a&b".to_string())]));
    assert_eq!(pre.evaluate(Some(&r), Some(&sent(&[Some("a%26b")])))[0], CellValue::Int(2), "pre-encoded");
    let mut sent_form = ResponseGrep::new(None, None, Some(Payloads::new(true, false, false, false)));
    sent_form.set_originals(HashMap::from([("a%26b".to_string(), "a&b".to_string())]));
    assert_eq!(sent_form.evaluate(Some(&r), Some(&sent(&[Some("a%26b")])))[0], CellValue::Int(1), "exactly as sent");
    assert_eq!(pre.evaluate(Some(&r), Some(&sent(&[Some("plain")])))[0], CellValue::Int(0), "not encoded, looked for as it is");
}

#[test]
fn columns_line_up_with_the_values_and_survive_a_missing_response() {
    let g = ResponseGrep::new(Some(Match::simple(expr(&["x"]))), Some(vec![delim("a", "b", false, false, 10)]), Some(Payloads::new(true, false, false, false)));
    assert_eq!(g.column_names(), expr(&["x", "a", PAYLOAD_COLUMN]), "column order");
    let c = g.column_classes();
    use rustsuite_core::intruder::ColumnClass;
    assert!(c[0] == ColumnClass::Boolean && c[1] == ColumnClass::String && c[2] == ColumnClass::Integer, "column types");
    let v = g.evaluate(None, Some(&sent(&[Some("p")])));
    assert_eq!(v[0], CellValue::Bool(false), "no response, no match");
    assert_eq!(v[1], CellValue::Str(String::new()), "no response, nothing extracted");
    assert_eq!(v[2], CellValue::Int(0), "no response, no reflections");
    assert_eq!(ResponseGrep::new(None, None, None).column_count(), 0, "no analysis, no columns");
}
