mod common;

use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use common::{act, click, free_port, has, shown, suite, type_into};
use gpui_kit::test::TestWindowExt;
// Not `gpui_kit::*`: its `test` would shadow `#[test]`.
use gpui_kit::{AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _, TestAppContext, Window, div, point, px, size};
use rustsuite_core::core::{Bytes, HttpMessage, HttpService, LogEntry, ToolModule};
use rustsuite_core::proxy::{ProxyListener, ProxyTool};
use rustsuite_proxy::history_panel::{HELP_TEXT, HistoryPanel};
use rustsuite_ui::testing;

const STARTING: &str = "Filter settings: Hiding CSS and image content; hiding specific extensions";
const ALL: &str = "Filter settings: Showing all items";

fn entry(tool: &str, host: &str, path: &str, mime: &str) -> Arc<LogEntry> {
    let e = LogEntry::new(tool, HttpService::new(host, 443, true), HttpMessage::new(Bytes::bytes(&format!("GET {path} HTTP/1.1\r\nHost: {host}\r\n\r\n"))));
    e.set_response(HttpMessage::new(Bytes::bytes(&format!("HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\n\r\nbody"))));
    Arc::new(e)
}

fn count(cx: &mut TestAppContext, view: &Entity<HistoryPanel>) -> usize {
    view.read_with(cx, |v, _| v.model().row_count())
}

fn button(cx: &mut TestAppContext, view: &Entity<HistoryPanel>) -> String {
    view.read_with(cx, |v, _| v.button_text().to_string())
}

fn origin() -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    thread::spawn(move || {
        let (mut s, _) = l.accept().unwrap();
        let (mut got, mut buf) = (Vec::new(), [0u8; 4096]);
        while !got.windows(4).any(|w| w == b"\r\n\r\n") {
            let n = s.read(&mut buf).unwrap();
            if n == 0 {
                break;
            }
            got.extend_from_slice(&buf[..n]);
        }
        s.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello").unwrap();
    });
    port
}

#[gpui_kit::test]
fn the_history_is_filtered_searched_and_followed(cx: &mut TestAppContext) {
    // Connection threads reach the view from outside the test executor.
    cx.executor().allow_parking();
    let (ctx, server) = suite();
    let tool = ProxyTool::new();
    let (w, view) = {
        let (ctx, tool, server) = (ctx.clone(), tool.clone(), server.clone());
        testing::open(cx, size(px(1280.), px(800.)), move |window, cx| cx.new(|cx| HistoryPanel::new(&ctx, &tool, &server, window, cx)))
    };
    cx.run_until_parked();

    assert_eq!(button(cx, &view), STARTING);
    act(cx, w, |window, cx| assert!(has(window, cx, "Filter on") && has(window, cx, "URL"), "{:?}", shown(window, cx)));

    let entries = [
        entry("proxy", "a.example", "/index.html", "text/html"),
        entry("proxy", "a.example", "/style.css", "text/css"),
        entry("proxy", "a.example", "/logo.png", "image/png"),
        entry("proxy", "b.example", "/api/users?id=1", "application/json"),
        entry("repeater", "r.example", "/elsewhere", "text/html"),
    ];
    ctx.store().replace_all(&entries);
    cx.run_until_parked();
    assert_eq!(count(cx, &view), 2);

    act(cx, w, |window, cx| type_into(window, cx, "history-url-search", "users"));
    cx.run_until_parked();
    assert_eq!(count(cx, &view), 1);
    assert_eq!(tool.history_filter().url_search, "users");

    act(cx, w, |window, cx| click(window, cx, "Filter on", 0));
    assert_eq!(count(cx, &view), 4);
    assert_eq!(button(cx, &view), ALL);

    // A scope change leaves it off.
    ctx.scope_changed();
    cx.run_until_parked();
    assert_eq!(count(cx, &view), 4);
    assert_eq!(button(cx, &view), ALL);

    // The next search switches the filter back on.
    act(cx, w, |window, cx| type_into(window, cx, "history-url-search", ""));
    cx.run_until_parked();
    assert_eq!(count(cx, &view), 2);
    assert_eq!(button(cx, &view), STARTING);
    act(cx, w, |window, cx| click(window, cx, "Filter on", 0));
    assert_eq!(button(cx, &view), ALL);
    act(cx, w, |window, cx| click(window, cx, "Filter on", 0));
    assert_eq!(count(cx, &view), 2);

    act(cx, w, |window, cx| click(window, cx, "/index.html", 0));
    let request = view.read_with(cx, |v, cx| v.pair().read(cx).request().read(cx).bytes().to_vec());
    assert_eq!(request, entries[0].request().expect("a request").raw().to_vec());

    // The table shades a hovered row by its own background, so the selection's fill is a layer of its own
    // over the whole row.
    act(cx, w, |window, cx| {
        let y = common::bounds(window, cx, "/index.html")[0].center().y;
        let row = (0..2usize).find(|&i| window.find(("history", i)).bounds().top() <= y && y < window.find(("history", i)).bounds().bottom()).expect("the selected row");
        window.hover(("history", row), cx);
        assert_eq!(window.within(("history", row)).find("row-fill").bounds(), window.find(("history", row)).bounds());
    });

    act(cx, w, |window, cx| window.click("history-about", cx));
    act(cx, w, |window, cx| {
        assert!(has(window, cx, "HTTP history"), "the dialog's title");
        assert!(shown(window, cx).iter().any(|t| t.contains(&HELP_TEXT[..30])), "{:?}", shown(window, cx));
        click(window, cx, "OK", usize::MAX);
    });

    // A restored filter is in force at once.
    let saved = {
        let other = ProxyTool::new();
        other.history_filter().show_all();
        other.save_state().expect("the filter is saved")
    };
    tool.restore_state(saved);
    cx.run_until_parked();
    assert_eq!(button(cx, &view), ALL);
    assert_eq!(count(cx, &view), 4);
    assert!(tool.history_filter().scope.is_some(), "the live scope again");

    let mut l = ProxyListener::new(free_port());
    assert!(server.start(&mut l), "a listener on a free port");
    let port = origin();
    let mut client = TcpStream::connect(("127.0.0.1", l.port as u16)).unwrap();
    client.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    write!(client, "GET http://127.0.0.1:{port}/live.html HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n").unwrap();
    let mut answer = Vec::new();
    let _ = client.read_to_end(&mut answer);
    assert!(answer.ends_with(b"hello"), "{}", String::from_utf8_lossy(&answer));
    let start = Instant::now();
    while count(cx, &view) < 5 {
        assert!(start.elapsed() < Duration::from_secs(10), "the exchange is listed");
        thread::sleep(Duration::from_millis(10));
        cx.run_until_parked();
    }
    server.stop_all();
}

/// As a tab does: it draws its page only while it is in front.
struct Tab(Entity<HistoryPanel>, bool);

impl Render for Tab {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().children(self.1.then(|| self.0.clone()))
    }
}

#[gpui_kit::test]
fn the_divider_stays_where_it_was_put_while_another_tab_is_in_front(cx: &mut TestAppContext) {
    let (ctx, server) = suite();
    let (w, tab) = testing::open(cx, size(px(1280.), px(800.)), move |window, cx| {
        let panel = cx.new(|cx| HistoryPanel::new(&ctx, &ProxyTool::new(), &server, window, cx));
        cx.new(|_| Tab(panel, true))
    });
    // The first one down: the other stands between the two editors.
    let divider = |cx: &mut TestAppContext| {
        cx.run_until_parked();
        act(cx, w, |window, cx| {
            window.render_frame(cx);
            window.find_all(("resizable-handle", 0usize))[0].bounds().center()
        })
    };
    let e = entry("proxy", "a.example", "/index.html", "text/html");
    tab.update(cx, |t, cx| t.0.update(cx, |p, cx| p.pair().clone().update(cx, |p, cx| p.show(Some(&e), cx))));
    let first = divider(cx);
    act(cx, w, |window, cx| window.drag(first, first + point(px(0.), px(100.)), cx));
    let put = divider(cx);
    assert!(put.y - first.y > px(90.), "dragged from {first:?} to {put:?}");

    for shown in [false, true] {
        tab.update(cx, |t, cx| {
            t.1 = shown;
            cx.notify();
        });
        cx.run_until_parked();
    }
    assert_eq!(divider(cx), put);
}
