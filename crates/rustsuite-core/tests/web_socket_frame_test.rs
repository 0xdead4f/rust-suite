//! Encode then read gives the payload back, masked and unmasked, across the three length encodings.

use rustsuite_core::proxy::WebSocketFrame;

fn round_trip(payload: &[u8], mask: bool) -> Vec<u8> {
    let wire = WebSocketFrame::encode(true, 1, payload, mask);
    WebSocketFrame::read(&mut wire.as_slice()).expect("read").expect("frame read back").payload
}

#[test]
fn a_masked_text_frame_round_trips_to_the_same_payload() {
    let p = "hello websocket".as_bytes();
    assert_eq!(round_trip(p, true), p, "masked round-trip");
}

#[test]
fn an_unmasked_frame_round_trips_to_the_same_payload() {
    let p = "server says hi".as_bytes();
    assert_eq!(round_trip(p, false), p, "unmasked round-trip");
}

#[test]
fn the_16_bit_and_64_bit_length_encodings_round_trip() {
    let medium: Vec<u8> = (0..1000).map(|i| (i & 0xFF) as u8).collect(); // the 126 / 16-bit length
    let large: Vec<u8> = (0..70000).map(|i| ((i * 7) & 0xFF) as u8).collect(); // the 127 / 64-bit length
    assert_eq!(round_trip(&medium, true), medium, "1000-byte masked");
    assert_eq!(round_trip(&large, false), large, "70000-byte unmasked");
}

#[test]
fn masking_actually_obscures_the_payload_on_the_wire() {
    let p = "secret".as_bytes();
    let wire = WebSocketFrame::encode(true, 1, p, true);
    assert!(!wire.windows(p.len()).any(|w| w == p), "masked payload present verbatim");
}
