use rustsuite_core::core::{Bytes, HttpClient, HttpClientOptions, HttpMessage, HttpMode, HttpService};

#[test]
fn the_default_send_mode_is_raw_http_1() {
    assert_eq!(HttpClientOptions::new().mode, HttpMode::Http1, "default mode");
}

#[test]
fn an_http_2_send_to_a_closed_port_returns_an_error_not_an_exception() {
    let svc = HttpService::new("127.0.0.1", 1, false); // nothing listening
    let req = HttpMessage::new(Bytes::bytes("GET / HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n"));
    let mut opt = HttpClientOptions::new();
    opt.mode = HttpMode::Http2;
    let r = HttpClient::new().send(&svc, &req, &opt);
    assert!(!r.ok(), "send to a closed port is not ok");
    assert!(!r.error.is_empty(), "an error message is set");
}

#[test]
fn mode_labels_read_cleanly_for_the_ui() {
    assert_eq!(HttpMode::Http2.to_string(), "HTTP/2", "http2 label");
    assert_eq!(HttpMode::Auto.to_string(), "auto", "auto label");
}
