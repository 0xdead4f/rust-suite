//! A parameter's value offsets must slice the same bytes back out of the raw message: Intruder's
//! auto-marking and the inspector rely on it.

use rustsuite_core::core::{Bytes, HttpMessage, Param, ParamType};
use std::time::{Duration, Instant};

fn req(headers: &str, body: &str) -> HttpMessage {
    HttpMessage::new(Bytes::bytes(&format!("{}\r\n\r\n{body}", headers.replace('\n', "\r\n"))))
}

fn find(ps: &[Param], kind: ParamType, name: &str, value: &str) -> Option<Param> {
    ps.iter().find(|p| p.kind() == kind && p.name() == name && p.value() == value).cloned()
}

fn present(m: &HttpMessage, kind: ParamType, name: &str, value: &str) {
    let p = find(&m.parameters(), kind, name, value).unwrap_or_else(|| panic!("{kind} parameter {name}={value}: expected a value but was null"));
    let sliced = Bytes::str(&Bytes::slice(m.raw(), p.value_start(), p.value_end()));
    assert_eq!(sliced, value, "value offsets of {name} slice the raw bytes");
}

/// Runs `f` on a 256 KB stack, where unbounded recursion overflows and aborts the run. Returns what
/// panicked, if anything.
fn probe(f: impl FnOnce() + Send + 'static) -> Option<String> {
    const STACK_BYTES: usize = 256 * 1024;
    const TIMEOUT: Duration = Duration::from_millis(30_000);
    let h = std::thread::Builder::new().name("small-stack-probe".into()).stack_size(STACK_BYTES).spawn(f).unwrap();
    let deadline = Instant::now() + TIMEOUT;
    while !h.is_finished() {
        assert!(Instant::now() < deadline, "probe did not finish in {} ms", TIMEOUT.as_millis());
        std::thread::sleep(Duration::from_millis(5));
    }
    h.join().err().map(|e| format!("{e:?}"))
}

#[test]
fn json_objects_nesting_and_scalar_types_are_parsed_with_exact_offsets() {
    let m = req("POST /api HTTP/1.1\nHost: t.example\nContent-Type: application/json", "{\"user\":\"admin\",\"age\":30,\"active\":true,\"nested\":{\"token\":\"abc\"}}");
    present(&m, ParamType::Json, "user", "admin");
    present(&m, ParamType::Json, "age", "30");
    present(&m, ParamType::Json, "active", "true");
    present(&m, ParamType::Json, "token", "abc"); // nested object key
}

#[test]
fn json_array_elements_share_the_arrays_key() {
    let m = req("POST /api HTTP/1.1\nHost: t.example\nContent-Type: application/json", "{\"ids\":[\"one\",\"two\"]}");
    present(&m, ParamType::Json, "ids", "one");
    present(&m, ParamType::Json, "ids", "two");
}

#[test]
fn hostile_nesting_depth_cannot_overflow_the_parse() {
    let deep = format!("{}1{}", "[[".repeat(50_000), "]]".repeat(50_000));
    let m = req("POST /api HTTP/1.1\nHost: t.example\nContent-Type: application/json", &deep);
    let escaped = probe(move || {
        m.parameters();
    });
    assert!(escaped.is_none(), "expected nothing escaped the bounded walk: {escaped:?}");
    // Content before the depth cutoff is still reported.
    let shallow =
        req("POST /api HTTP/1.1\nHost: t.example\nContent-Type: application/json", &format!("{{\"user\":\"admin\",\"deep\":{}1{}}}", "[[".repeat(50_000), "]]".repeat(50_000)));
    present(&shallow, ParamType::Json, "user", "admin");
}

#[test]
fn json_is_detected_by_shape_when_the_content_type_is_absent() {
    let m = req("POST /api HTTP/1.1\nHost: t.example", "{\"k\":\"v\"}");
    present(&m, ParamType::Json, "k", "v");
}

#[test]
fn xml_element_text_and_attributes_are_parsed_with_exact_offsets() {
    let m = req("POST /api HTTP/1.1\nHost: t.example\nContent-Type: text/xml", "<root><id>42</id><user name=\"bob\">hello</user></root>");
    present(&m, ParamType::Xml, "id", "42");
    present(&m, ParamType::Xml, "user", "hello");
    present(&m, ParamType::Xml, "name", "bob"); // attribute
}

#[test]
fn xml_comments_and_declarations_are_skipped() {
    let m = req("POST /api HTTP/1.1\nHost: t.example\nContent-Type: application/xml", "<?xml version=\"1.0\"?><!-- x=\"y\" --><a>v</a>");
    assert!(find(&m.parameters(), ParamType::Xml, "a", "v").is_some(), "element a: expected a value but was null");
    let pi = find(&m.parameters(), ParamType::Xml, "version", "1.0");
    assert!(pi.is_none(), "PI pseudo-attr not parsed: expected null but was <{pi:?}>");
}

#[test]
fn multipart_form_fields_are_parsed_with_exact_offsets() {
    let body =
        "--B\r\nContent-Disposition: form-data; name=\"username\"\r\n\r\nalice\r\n".to_string() + "--B\r\nContent-Disposition: form-data; name=\"role\"\r\n\r\nadmin\r\n--B--\r\n";
    let m = req("POST /api HTTP/1.1\nHost: t.example\nContent-Type: multipart/form-data; boundary=B", &body);
    present(&m, ParamType::Multipart, "username", "alice");
    present(&m, ParamType::Multipart, "role", "admin");
}

#[test]
fn existing_url_cookie_and_form_parsing_is_unchanged() {
    let m = req("POST /s?q=hi HTTP/1.1\nHost: t.example\nCookie: sid=xyz\nContent-Type: application/x-www-form-urlencoded", "a=1&b=2");
    present(&m, ParamType::Url, "q", "hi");
    present(&m, ParamType::Cookie, "sid", "xyz");
    present(&m, ParamType::Body, "a", "1");
    present(&m, ParamType::Body, "b", "2");
}

#[test]
fn a_malformed_json_body_does_not_hang_or_throw() {
    let m = req("POST /api HTTP/1.1\nHost: t.example\nContent-Type: application/json", "{\"user\":\"admin\",\"broken\":");
    present(&m, ParamType::Json, "user", "admin"); // what parsed before the break still shows
}

#[test]
fn a_cookies_place_is_found_past_a_header_whose_name_ends_like_its_own() {
    let m = req("GET / HTTP/1.1\nX-Cookie: aaaaaaa\nCookie: s=1", "");
    let params = m.parameters();
    let p = params.iter().find(|p| p.name() == "s").unwrap();
    assert_eq!(&m.raw()[p.value_start()..p.value_end()], b"1");
}

#[test]
fn a_file_part_goes_by_its_name_not_its_file_name() {
    let m = req(
        "POST /api HTTP/1.1\nHost: t.example\nContent-Type: multipart/form-data; boundary=B",
        "--B\r\nContent-Type: text/x; name=\"no\"\r\nContent-Disposition: form-data; filename=\"a.png\"; name=\"avatar\"\r\n\r\nx\r\n--B--\r\n",
    );
    present(&m, ParamType::Multipart, "avatar", "x");
}
