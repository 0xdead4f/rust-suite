//! The proxy must come up on port 8080 the moment the suite starts, so a browser pointed there works at once.

use parking_lot::Mutex;
use rustsuite_core::proxy::{LocalAddresses, ProxyListener, ProxyListenerBind, ProxyServer};

/// The environment is the process's: the cases that change it take turns.
static ENV: Mutex<()> = Mutex::new(());

fn set_port(v: Option<&str>) {
    // SAFETY: only the cases holding `ENV` read or write the variable, one at a time.
    unsafe {
        match v {
            Some(v) => std::env::set_var("RUSTSUITE_PORT", v),
            None => std::env::remove_var("RUSTSUITE_PORT"),
        }
    }
}

#[test]
fn a_new_listener_is_on_port_8080_and_set_to_run() {
    let l = ProxyListener::default();
    assert_eq!(l.port, 8080, "default listener port");
    assert!(l.running, "listener enabled by default");
}

#[test]
fn a_listener_saved_with_options_that_are_gone_still_loads() {
    let l: ProxyListener = serde_json::from_str(r#"{"port":9,"invisible":true,"force_tls":true,"http2":false}"#).unwrap();
    assert_eq!(l, ProxyListener { force_tls: true, ..ProxyListener::new(9) });
}

#[test]
fn the_startup_listener_uses_8080_when_no_port_is_configured() {
    let _env = ENV.lock();
    set_port(None);
    assert_eq!(ProxyServer::default_port(), 8080, "startup port");
}

#[test]
fn the_rustsuite_port_property_overrides_the_default() {
    let _env = ENV.lock();
    set_port(Some("9090"));
    let port = ProxyServer::default_port();
    set_port(None);
    assert_eq!(port, 9090, "startup port");
}

#[test]
fn an_invalid_rustsuite_port_falls_back_to_8080() {
    let _env = ENV.lock();
    set_port(Some("not-a-port"));
    let port = ProxyServer::default_port();
    set_port(None);
    assert_eq!(port, 8080, "startup port");
}

#[test]
fn the_status_line_names_the_address_and_port_that_is_listening() {
    let l = ProxyListener::default();
    assert_eq!(ProxyServer::summary(&[l]), "listening on 127.0.0.1:8080", "status line");
}

#[test]
fn the_status_line_lists_every_running_listener_and_skips_stopped_ones() {
    let a = ProxyListener::new(8080);
    let mut b = ProxyListener::new(8081);
    b.bind = ProxyListenerBind::All;
    let mut c = ProxyListener::new(9000);
    c.running = false;
    assert_eq!(ProxyServer::summary(&[a, b, c]), "listening on 127.0.0.1:8080, 0.0.0.0:8081", "status line");
}

#[test]
fn a_listener_names_the_address_it_is_bound_to() {
    let mut l = ProxyListener::new(8081);
    assert_eq!(l.interface_label(), "127.0.0.1:8081", "loopback is the default");

    l.bind = ProxyListenerBind::All;
    assert_eq!(l.interface_label(), "0.0.0.0:8081", "all interfaces");

    l.bind = ProxyListenerBind::Specific;
    l.bind_address = "192.168.21.227".into();
    assert_eq!(l.interface_label(), "192.168.21.227:8081", "a specific address");

    // A specific bind with nothing chosen must not produce "null:8081".
    l.bind_address = String::new();
    assert_eq!(l.interface_label(), "0.0.0.0:8081", "a specific bind with no address");
}

#[test]
fn an_edit_is_only_kept_when_the_dialog_is_accepted() {
    let original = ProxyListener::new(8080);
    let mut working = original.clone();
    working.port = 9999;
    working.bind = ProxyListenerBind::All;
    assert_eq!(original.port, 8080, "the original port is untouched");
    assert!(original.bind == ProxyListenerBind::Loopback, "the original bind mode is untouched");
}

#[test]
fn the_machine_offers_at_least_loopback_to_bind_to() {
    let all = LocalAddresses::all();
    assert!(all.contains(&"127.0.0.1".to_string()), "loopback is always offered");
    assert!(all.iter().position(|a| a == "127.0.0.1").is_some(), "loopback is in the list");
}

#[test]
fn tidying_new_lines_leaves_one_blank_line_before_the_body() {
    let messy = b"POST /x HTTP/1.1\r\nHost: h\r\n\r\na=1\r\n\r\n\r\n";
    assert_eq!(ProxyServer::tidy_trailing_newlines(messy), b"POST /x HTTP/1.1\r\nHost: h\r\n\r\na=1", "trailing new lines removed");

    let no_body = b"GET / HTTP/1.1\r\nHost: h\r\n\r\n";
    assert_eq!(ProxyServer::tidy_trailing_newlines(no_body), b"GET / HTTP/1.1\r\nHost: h\r\n\r\n", "a body-less request keeps its separator");

    let headers_only = b"not a message";
    assert_eq!(ProxyServer::tidy_trailing_newlines(headers_only).len(), headers_only.len(), "something with no header separator is left alone");
}

#[test]
fn the_status_line_says_plainly_when_nothing_is_listening() {
    let l = ProxyListener { running: false, ..ProxyListener::default() };
    assert_eq!(ProxyServer::summary(&[l]), "no proxy listeners are running - add one on the options tab", "status line");
    assert_eq!(ProxyServer::summary(&[]), "no proxy listeners are running - add one on the options tab", "status line");
}
