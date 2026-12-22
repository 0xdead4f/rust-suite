//! Every listener started here is on a free port; the default one on 8080 is never bound.

mod common;

use common::{act, click, click_at, double_click, free_port, has, left_of, shown, suite, type_into};
// Not `gpui_kit::*`: its `test` would shadow `#[test]`.
use gpui_kit::{AppContext as _, TestAppContext, px, size};
use rustsuite_core::proxy::ProxyListener;
use rustsuite_proxy::listeners_panel::ListenersPanel;
use rustsuite_ui::testing;

#[gpui_kit::test]
fn the_table_opens_with_the_shipped_listener(cx: &mut TestAppContext) {
    let (ctx, server) = suite();
    let (w, _) = testing::open(cx, size(px(1280.), px(700.)), |window, cx| cx.new(|cx| ListenersPanel::new(&ctx, &server, window, cx)));
    act(cx, w, |window, cx| {
        let t = shown(window, cx);
        for s in [
            "Running",
            "Interface",
            "Redirect",
            "Certificate",
            "TLS Protocols",
            "Add",
            "Edit",
            "Remove",
            "Import / export CA certificate",
            "Regenerate CA certificate",
            "127.0.0.1:8080",
            "Per-host",
            "Default",
        ] {
            assert!(t.iter().any(|x| x == s), "{s:?} is missing from {t:?}");
        }
    });
    assert_eq!(*server.listeners(), vec![ProxyListener::new(ProxyListener::DEFAULT_PORT)], "one listener");
}

#[gpui_kit::test]
fn listeners_are_added_started_stopped_edited_and_removed(cx: &mut TestAppContext) {
    let (ctx, server) = suite();
    let (w, _) = testing::open(cx, size(px(1280.), px(800.)), |window, cx| cx.new(|cx| ListenersPanel::new(&ctx, &server, window, cx)));
    let port = free_port();
    let label = format!("127.0.0.1:{port}");

    act(cx, w, |window, cx| click(window, cx, "Add", 0));
    act(cx, w, |window, cx| {
        for s in [
            "Add proxy listener",
            "Binding",
            "Request handling",
            "Certificate",
            "TLS Protocols",
            "Bind to port:",
            "Bind to address:",
            "Loopback only",
            "All interfaces",
            "Specific address:",
        ] {
            assert!(has(window, cx, s), "{s:?} is missing from {:?}", shown(window, cx));
        }
        type_into(window, cx, "listener-port", &port.to_string());
    });
    act(cx, w, |window, cx| click(window, cx, "OK", usize::MAX));
    {
        let l = server.listeners();
        assert_eq!(l.len(), 2);
        assert_eq!((l[1].port, l[1].running), (port, true), "added on its port and started");
    }
    act(cx, w, |window, cx| assert!(has(window, cx, &label), "{:?}", shown(window, cx)));

    act(cx, w, |window, cx| {
        let p = left_of(window, cx, &label, 40.);
        click_at(window, p, 1, cx);
    });
    assert!(!server.listeners()[1].running, "stopped");
    act(cx, w, |window, cx| {
        let p = left_of(window, cx, &label, 40.);
        click_at(window, p, 1, cx);
    });
    assert!(server.listeners()[1].running, "started again");

    // A port another listener has is refused.
    act(cx, w, |window, cx| click(window, cx, "Add", 0));
    act(cx, w, |window, cx| type_into(window, cx, "listener-port", "8080"));
    act(cx, w, |window, cx| click(window, cx, "OK", usize::MAX));
    act(cx, w, |window, cx| assert!(has(window, cx, "A listener already exists on port 8080."), "{:?}", shown(window, cx)));
    act(cx, w, |window, cx| click(window, cx, "OK", usize::MAX));
    act(cx, w, |window, cx| click(window, cx, "Cancel", usize::MAX));
    assert_eq!(server.listeners().len(), 2, "not added");

    act(cx, w, |window, cx| double_click(window, cx, &label));
    act(cx, w, |window, cx| {
        assert!(has(window, cx, "Edit proxy listener"), "{:?}", shown(window, cx));
        click(window, cx, "Request handling", 0);
    });
    act(cx, w, |window, cx| {
        type_into(window, cx, "listener-redirect-host", " example.com ");
        type_into(window, cx, "listener-redirect-port", "443");
        click(window, cx, "Force use of TLS", 0);
    });
    // The tab, not the table's column of the same name under the dialog.
    act(cx, w, |window, cx| click(window, cx, "TLS Protocols", usize::MAX));
    act(cx, w, |window, cx| {
        assert!(has(window, cx, "Use the default protocols of the TLS library (OpenSSL)"));
        click(window, cx, "Use custom protocols", 0);
    });
    act(cx, w, |window, cx| click(window, cx, "OK", usize::MAX));
    {
        let l = &server.listeners()[1];
        assert_eq!((l.port, l.redirect_host.as_str(), l.redirect_port, l.force_tls), (port, "example.com", 443, true));
        assert_eq!(l.tls_protocols, "TLSv1.2, TLSv1.3", "the suggested protocols, now chosen");
        assert!(l.running, "restarted");
    }
    act(cx, w, |window, cx| {
        for s in ["example.com:443", "TLSv1.2, TLSv1.3"] {
            assert!(has(window, cx, s), "{s:?} is missing from {:?}", shown(window, cx));
        }
    });

    act(cx, w, |window, cx| click(window, cx, &label, 0));
    act(cx, w, |window, cx| click(window, cx, "Remove", 0));
    assert_eq!(*server.listeners(), vec![ProxyListener::new(ProxyListener::DEFAULT_PORT)]);
    act(cx, w, |window, cx| assert!(!has(window, cx, &label)));
}

#[gpui_kit::test]
fn a_port_that_cannot_be_is_refused_and_the_form_kept(cx: &mut TestAppContext) {
    let (ctx, server) = suite();
    server.listeners().clear();
    let (w, _) = testing::open(cx, size(px(1280.), px(800.)), |window, cx| cx.new(|cx| ListenersPanel::new(&ctx, &server, window, cx)));
    act(cx, w, |window, cx| click(window, cx, "Add", 0));
    act(cx, w, |window, cx| click(window, cx, "Request handling", 0));
    act(cx, w, |window, cx| {
        type_into(window, cx, "listener-redirect-host", "example.com");
        click(window, cx, "Binding", 0);
    });
    for port in ["http", "0", "65536"] {
        act(cx, w, |window, cx| type_into(window, cx, "listener-port", port));
        act(cx, w, |window, cx| click(window, cx, "OK", usize::MAX));
        act(cx, w, |window, cx| assert!(has(window, cx, "The port must be a number from 1 to 65535."), "{port}: {:?}", shown(window, cx)));
        act(cx, w, |window, cx| click(window, cx, "OK", usize::MAX));
        assert!(server.listeners().is_empty(), "{port}");
    }
    let port = free_port();
    act(cx, w, |window, cx| type_into(window, cx, "listener-port", &port.to_string()));
    act(cx, w, |window, cx| click(window, cx, "OK", usize::MAX));
    let l = server.listeners().first().cloned().expect("added");
    assert_eq!((l.port, l.redirect_host.as_str()), (port, "example.com"), "what was typed is still there");
    server.stop_all();
}
