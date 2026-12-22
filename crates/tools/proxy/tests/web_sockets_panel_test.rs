//! One test: the relays' interceptor and the live connection list are process-wide.

mod common;

use std::io::Read as _;
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use common::{act, bounds, click, has, shown, suite};
use gpui_kit::test::{ClickOptions, TestQueryExt as _, TestWindowExt};
// Not `gpui_kit::*`: its `test` would shadow `#[test]`.
use gpui_kit::{AnyWindowHandle, App, AppContext as _, Entity, MouseButton, TestAppContext, Window, px, size};
use rustsuite_core::core::{Bytes, HttpMessage, HttpService, MessageSink, WebSocketMessage, WsDirection, WsOp};
use rustsuite_core::proxy::{WebSocketConnection, WsDecision};
use rustsuite_proxy::web_sockets_panel::{COLUMNS, NOTE, WebSocketsPanel};
use rustsuite_ui::testing;

fn frame(conn: i32, dir: WsDirection, op: WsOp, payload: &[u8]) -> Arc<WebSocketMessage> {
    Arc::new(WebSocketMessage::new(conn, "chat.example", dir, op, payload.to_vec(), false))
}

/// Two connected ends, on every OS.
fn socket_pair() -> (TcpStream, TcpStream) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let a = TcpStream::connect(l.local_addr().unwrap()).unwrap();
    (a, l.accept().unwrap().0)
}

fn rows(cx: &mut TestAppContext, view: &Entity<WebSocketsPanel>) -> (Vec<String>, Vec<Vec<String>>) {
    view.read_with(cx, |v, cx| v.table().read(cx).dump(cx))
}

/// Runs the UI in real time until `done`: the relays are threads of their own.
fn wait(cx: &mut TestAppContext, what: &str, mut done: impl FnMut(&mut TestAppContext) -> bool) {
    let start = Instant::now();
    loop {
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        assert!(start.elapsed() < Duration::from_secs(10), "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(5));
    }
}

fn relay(view: &Entity<WebSocketsPanel>, cx: &mut TestAppContext, f: Arc<WebSocketMessage>) -> JoinHandle<WsDecision> {
    let interceptor = view.read_with(cx, |v, _| v.interceptor());
    thread::spawn(move || interceptor.intercept(f))
}

/// Presses `button` until the relay has its decision: it may not be waiting yet when the frame shows.
fn decide(cx: &mut TestAppContext, w: AnyWindowHandle, button: &str, t: JoinHandle<WsDecision>) -> WsDecision {
    let start = Instant::now();
    while !t.is_finished() {
        assert!(start.elapsed() < Duration::from_secs(10), "the relay takes the decision");
        act(cx, w, |window, cx| click(window, cx, button, 0));
        thread::sleep(Duration::from_millis(5));
    }
    cx.run_until_parked();
    t.join().unwrap()
}

fn label_shown(cx: &mut TestAppContext, w: AnyWindowHandle, label: &str) -> bool {
    cx.update_window(w, |_, window, cx| has(window, cx, label)).unwrap()
}

fn shows(window: &mut Window, cx: &mut App, part: &str) -> bool {
    shown(window, cx).iter().any(|t| t.contains(part))
}

#[gpui_kit::test]
fn frames_are_listed_held_sent_and_cleared(cx: &mut TestAppContext) {
    // Relay threads reach the view from outside the test executor.
    cx.executor().allow_parking();
    let (ctx, _server) = suite();
    let (w, view) = {
        let ctx = ctx.clone();
        testing::open(cx, size(px(1100.), px(700.)), move |window, cx| cx.new(|cx| WebSocketsPanel::new(&ctx, window, cx)))
    };
    cx.run_until_parked();

    // The card's title and paragraph are plain text, which the test support does not list.
    assert!(view.read_with(cx, |v, _| v.is_empty()));
    act(cx, w, |window, cx| {
        assert!(has(window, cx, "Open browser"), "{:?}", shown(window, cx));
        assert!(!has(window, cx, "History"));
    });

    for f in [frame(1, WsDirection::C2S, WsOp::Text, b"hello"), frame(1, WsDirection::S2C, WsOp::Text, b"world"), frame(2, WsDirection::S2C, WsOp::Binary, &[1, 2, 255])] {
        ctx.ws_store().add(&f);
    }
    cx.run_until_parked();
    assert!(!view.read_with(cx, |v, _| v.is_empty()));
    let (headers, r) = rows(cx, &view);
    assert_eq!(headers, COLUMNS.to_vec());
    assert_eq!(
        r,
        vec![
            vec!["3", "#2", "server->client", "BINARY", "3", "0102ff"],
            vec!["2", "#1", "server->client", "TEXT", "5", "world"],
            vec!["1", "#1", "client->server", "TEXT", "5", "hello"],
        ]
    );
    act(cx, w, |window, cx| {
        for s in ["History", "Intercept", "Clear", "Replay:", "Connection", "Send frame"] {
            assert!(has(window, cx, s), "{s:?} is missing from {:?}", shown(window, cx));
        }
        click(window, cx, "world", 0);
    });
    assert_eq!(view.read_with(cx, |v, cx| v.viewer().read(cx).value().to_string()), "world");

    // "Ask AI" takes the text of every frame chosen; a right click chooses the one under it.
    type Asked = Arc<Mutex<Vec<(String, String)>>>;
    let asked = Asked::default();
    let heard = asked.clone();
    let sink: Arc<dyn MessageSink> = Arc::new(move |_: Option<&HttpService>, _: Option<&HttpMessage>, text: Option<&HttpMessage>, caption: Option<&str>| {
        heard.lock().unwrap().push((Bytes::str(text.unwrap().raw()), caption.unwrap().to_string()));
    });
    ctx.register_sink("agent", sink);
    let world = || ("world".to_string(), "WebSocket frame from chat.example".to_string());
    act(cx, w, |window, cx| window.press("ctrl-shift-a", cx));
    assert_eq!(std::mem::take(&mut *asked.lock().unwrap()), [world()]);
    act(cx, w, |window, cx| {
        let at = bounds(window, cx, "hello")[0].center() - window.find("table-inner").bounds().origin;
        window.click_with_options("table-inner", ClickOptions::new().with_offset(at).with_button(MouseButton::Right), cx);
    });
    act(cx, w, |window, cx| {
        let at = window.find_by_label("Ask AI").bounds().center() - window.find("popup-menu").bounds().origin;
        window.click_at("popup-menu", at, cx);
    });
    assert_eq!(std::mem::take(&mut *asked.lock().unwrap()), [("hello".to_string(), "WebSocket frame to chat.example".to_string())]);
    act(cx, w, |window, cx| click(window, cx, "world", 0));

    // The selection goes with its row.
    act(cx, w, |window, cx| click(window, cx, "#", 0));
    assert_eq!(rows(cx, &view).1.iter().map(|r| r[0].clone()).collect::<Vec<_>>(), ["1", "2", "3"]);
    assert_eq!(view.read_with(cx, |v, cx| v.viewer().read(cx).value().to_string()), "world");
    act(cx, w, |window, cx| click(window, cx, "#", 0));

    // A new frame keeps the selection on its row.
    ctx.ws_store().add(&frame(2, WsDirection::C2S, WsOp::Text, b"again"));
    cx.run_until_parked();
    assert_eq!(rows(cx, &view).1[0][5], "again");
    assert_eq!(view.read_with(cx, |v, cx| v.viewer().read(cx).value().to_string()), "world");

    // With no live connection, an alert.
    act(cx, w, |window, cx| click(window, cx, "Send frame", 0));
    assert!(ctx.alerts().iter().any(|a| a.tool == "websockets" && a.message == "no live connection selected"));

    act(cx, w, |window, cx| click(window, cx, "Intercept", 0));
    act(cx, w, |window, cx| {
        for s in ["Intercept WebSocket frames", "Forward", "Drop", "No frame held"] {
            assert!(has(window, cx, s), "{s:?} is missing from {:?}", shown(window, cx));
        }
        assert!(shows(window, cx, NOTE.trim()), "{:?}", shown(window, cx));
    });

    // While the box is clear, a frame goes on at once.
    assert_eq!(relay(&view, cx, frame(7, WsDirection::C2S, WsOp::Text, b"ping")).join().unwrap(), WsDecision::forward());

    act(cx, w, |window, cx| click(window, cx, "Intercept WebSocket frames", 0));
    assert!(WebSocketConnection::intercepting());
    let t = relay(&view, cx, frame(7, WsDirection::C2S, WsOp::Text, b"ping"));
    wait(cx, "the frame shows", |cx| label_shown(cx, w, "#7  C2S  TEXT  4 bytes"));
    act(cx, w, |window, cx| {
        assert_eq!(view.read(cx).edit_area().read(cx).value().to_string(), "ping");
        let area = view.read(cx).edit_area().clone();
        area.update(cx, |a, cx| a.set_value("pong!", window, cx));
    });
    assert_eq!(decide(cx, w, "Forward", t), WsDecision::edit(b"pong!".to_vec()));
    wait(cx, "the frame is cleared", |cx| label_shown(cx, w, "no frame held"));

    let t = relay(&view, cx, frame(7, WsDirection::S2C, WsOp::Text, b"bye"));
    wait(cx, "the frame shows", |cx| label_shown(cx, w, "#7  S2C  TEXT  3 bytes"));
    assert_eq!(decide(cx, w, "Drop", t), WsDecision::drop());

    // Bytes that are not text cannot be read back from the editor.
    let t = relay(&view, cx, frame(7, WsDirection::S2C, WsOp::Text, b"A\xffB\r\n"));
    wait(cx, "the frame shows", |cx| label_shown(cx, w, "#7  S2C  TEXT  5 bytes"));
    assert_eq!(decide(cx, w, "Forward", t), WsDecision::forward(), "untouched");
    wait(cx, "the frame is cleared", |cx| label_shown(cx, w, "no frame held"));

    // A binary frame is shown as hex and goes on as captured.
    let t = relay(&view, cx, frame(8, WsDirection::S2C, WsOp::Binary, &[0xde, 0xad, 0x01]));
    wait(cx, "the frame shows", |cx| label_shown(cx, w, "#8  S2C  BINARY  3 bytes"));
    assert_eq!(view.read_with(cx, |v, cx| v.edit_area().read(cx).value().to_string()), "dead01");
    assert_eq!(decide(cx, w, "Forward", t), WsDecision::forward());
    wait(cx, "the frame is cleared", |cx| label_shown(cx, w, "no frame held"));

    // Clearing the box lets the frame held and the one queued behind it go on.
    let held = relay(&view, cx, frame(8, WsDirection::S2C, WsOp::Text, b"held"));
    wait(cx, "the frame shows", |cx| label_shown(cx, w, "#8  S2C  TEXT  4 bytes"));
    let queued = relay(&view, cx, frame(9, WsDirection::S2C, WsOp::Text, b"queued"));
    act(cx, w, |window, cx| click(window, cx, "Intercept WebSocket frames", 0));
    assert!(!WebSocketConnection::intercepting());
    wait(cx, "both relays go on", |_| held.is_finished() && queued.is_finished());
    assert_eq!((held.join().unwrap(), queued.join().unwrap()), (WsDecision::forward(), WsDecision::forward()));

    let (client_end, client_side) = socket_pair();
    let (mut server_end, server_side) = socket_pair();
    let conn = WebSocketConnection::new(
        ctx.clone(),
        Some(HttpService::new("chat.example", 80, false)),
        "/",
        Box::new(client_side.try_clone().unwrap()),
        Box::new(server_side.try_clone().unwrap()),
        None,
    );
    let running = {
        let conn = conn.clone();
        thread::spawn(move || {
            let mut client_in = client_side;
            conn.run(&mut client_in, Box::new(server_side));
        })
    };
    wait(cx, "the connection is listed", |cx| view.read_with(cx, |v, _| v.connections().len() == 1));
    act(cx, w, |window, cx| click(window, cx, "History", 0));
    act(cx, w, |window, cx| {
        assert!(Arc::ptr_eq(&view.read(cx).connections()[0], &conn), "the combo lists it (and has it chosen)");
        let field = view.read(cx).send_field().clone();
        field.update(cx, |f, cx| f.set_value("hi there", window, cx));
        click(window, cx, "Send frame", 0);
    });
    let mut sent = [0u8; 14];
    server_end.read_exact(&mut sent).unwrap();
    assert_eq!(sent[0], 0x81, "a final text frame");
    wait(cx, "the injected frame is listed", |cx| rows(cx, &view).1.first().is_some_and(|r| r[3] == "TEXT (edited)"));
    let _ = client_end.shutdown(Shutdown::Both);
    let _ = server_end.shutdown(Shutdown::Both);
    running.join().unwrap();
    wait(cx, "the connection is gone", |cx| view.read_with(cx, |v, _| v.connections().is_empty()));

    act(cx, w, |window, cx| click(window, cx, "Clear", 0));
    assert!(rows(cx, &view).1.is_empty());
    assert!(ctx.ws_store().all().is_empty());
    assert!(view.read_with(cx, |v, _| v.is_empty()));
    act(cx, w, |window, cx| assert!(has(window, cx, "Open browser") && !has(window, cx, "History"), "{:?}", shown(window, cx)));
}
