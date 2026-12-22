use rustsuite_core::core::{Bytes, HttpMessage};

fn response(content_type: &str, body: &[u8]) -> HttpMessage {
    let head = Bytes::bytes(&format!("HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\n\r\n", body.len()));
    HttpMessage::new([head.as_slice(), body].concat())
}

#[test]
fn the_charset_is_read_off_the_content_type() {
    assert_eq!(response("text/javascript; charset=UTF-8", &[]).charset_name(), "UTF-8", "charset from a parameter");
    assert_eq!(response("text/html;charset=\"iso-8859-15\"", &[]).charset_name(), "iso-8859-15", "a quoted charset has its quotes taken off");
    assert_eq!(response("application/json", &[]).charset_name(), "", "no charset named");
}

#[test]
fn a_utf8_body_reads_as_the_text_that_was_sent() {
    let turkish = "berfin sönmez bursa / kasım ayı artış";
    let m = response("text/javascript; charset=UTF-8", turkish.as_bytes());
    let shown = String::from_utf8_lossy(m.raw());
    assert!(shown.contains(turkish), "expected the body reads back as it was sent");
    let as_latin1 = Bytes::str(m.raw());
    assert!(as_latin1.contains("sÃ¶nmez"), "expected reading UTF-8 as ISO-8859-1 is what produced the mojibake");
}

#[test]
fn bytes_that_are_not_valid_in_the_declared_charset_round_trip_anyway() {
    // Decoding it as UTF-8 would make an edit write back a replacement char.
    let bad = [0xFF, 0xFE, b'o', b'k'];
    let m = response("text/plain; charset=UTF-8", &bad);
    let latin1 = Bytes::str(m.raw());
    let back = Bytes::bytes(&latin1);
    assert!(m.raw() == back.as_slice(), "expected ISO-8859-1 round-trips every byte untouched");
}
