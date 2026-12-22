//! The Render view of the message editor, with a real browser where there is one: it draws what was recorded and sends
//! nothing until it is told to.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use gpui_kit::base::test_support::texts;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{AnyWindowHandle, AppContext, TestAppContext, px, size};
use rustsuite_core::core::{HttpMessage, HttpService, SuiteContext, ToolModule};
use rustsuite_core::proxy::{EmbeddedBrowser, ProxyServer};
use rustsuite_core::ui::MessageEditorModel;
use rustsuite_ui::message_editor::MessageEditor;
use rustsuite_ui::testing;

struct Proxy(Arc<ProxyServer>);

impl ToolModule for Proxy {
    fn name(&self) -> String {
        "proxy".into()
    }
    fn proxy_server(&self) -> Option<Arc<ProxyServer>> {
        Some(self.0.clone())
    }
}

struct Closes(Arc<ProxyServer>, std::path::PathBuf);

impl Drop for Closes {
    fn drop(&mut self) {
        self.0.browser().close();
        let _ = std::fs::remove_dir_all(&self.1);
    }
}

fn wait(cx: &mut TestAppContext, window: AnyWindowHandle, text: &str) {
    let began = Instant::now();
    loop {
        cx.run_until_parked();
        let shown: Vec<String> = cx
            .update_window(window, |_, w, cx| {
                w.render_frame(cx);
                texts(w).iter().map(|t| t.text().to_string()).collect()
            })
            .expect("render");
        if shown.iter().any(|t| t.contains(text)) {
            return;
        }
        assert!(began.elapsed() < Duration::from_secs(20), "no {text} in {shown:?}");
        std::thread::sleep(Duration::from_millis(10));
        // The pause before it is drawn.
        cx.executor().advance_clock(Duration::from_millis(50));
    }
}

#[gpui_kit::test]
fn a_response_is_drawn_and_what_is_missing_waits_for_the_user(cx: &mut TestAppContext) {
    if EmbeddedBrowser::find_binary().is_none() {
        return eprintln!("skipped: no browser is installed");
    }
    cx.executor().allow_parking();
    let asked = Arc::new(AtomicUsize::new(0));
    let site = TcpListener::bind("127.0.0.1:0").expect("listen");
    let service = HttpService::new("127.0.0.1", site.local_addr().expect("a port").port().into(), false);
    let counts = asked.clone();
    std::thread::spawn(move || {
        for mut stream in site.incoming().flatten() {
            let _ = stream.read(&mut [0; 4096]);
            counts.fetch_add(1, Ordering::SeqCst);
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/css\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        }
    });
    let ctx = SuiteContext::new();
    let dir = std::env::temp_dir().join(format!("rustsuite-render-{}", std::process::id()));
    let server = ProxyServer::new(&ctx, &dir).expect("a proxy");
    ctx.register_tool(Arc::new(Proxy(server.clone())));
    let _closes = Closes(server, dir);
    let (window, editor) =
        testing::open(cx, size(px(900.), px(500.)), |window, cx| cx.new(|cx| MessageEditor::new(Some(ctx.clone()), MessageEditorModel::RESPONSE, false, window, cx)));
    let request = HttpMessage::new(b"GET /shop HTTP/1.1\r\nHost: x\r\n\r\n".to_vec());
    let set = |cx: &mut TestAppContext, kind: &str, body: &str| {
        let response = HttpMessage::new(format!("HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\r\n{body}", body.len()).into_bytes());
        editor.update(cx, |e, cx| {
            e.set_message(Some(service.clone()), Some(response), Some(request.clone()), cx);
            e.select_view("Render", cx);
        });
    };
    set(cx, "text/html", "<title>Shop</title><link rel=stylesheet href=/new.css><h1>Lamp</h1>");
    wait(cx, window, "1 part was never recorded. Loading it sends a request to 127.0.0.1.");
    assert_eq!(asked.load(Ordering::SeqCst), 0, "nothing is sent by looking at it");
    cx.update_window(window, |_, w, cx| {
        assert!(w.try_find("web-page").is_some() && w.try_find("editor-wrap").is_none(), "a page, and no buttons for text");
        w.click("editor-render-load", cx);
    })
    .expect("click");
    wait(cx, window, "Requested 1 through the proxy. Scripts are off.");
    let began = Instant::now();
    while asked.load(Ordering::SeqCst) == 0 {
        assert!(began.elapsed() < Duration::from_secs(10), "it is requested");
        std::thread::sleep(Duration::from_millis(10));
    }

    set(cx, "text/html", "<h1>Plain</h1>");
    wait(cx, window, "Drawn from what was recorded, with nothing sent.");
    set(cx, "application/json", "{\"a\": 1}");
    wait(cx, window, "This response is JSON");
    set(cx, "text/csv", "name;price");
    wait(cx, window, "A browser saves this kind of response");
    wait(cx, window, "name;price");
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    // Intercept shows requests in the same editor.
    let post = HttpMessage::new(b"POST /shop HTTP/1.1\r\nHost: x\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: 5\r\n\r\nq=who".to_vec());
    editor.update(cx, |e, cx| e.set_message(Some(service.clone()), Some(post), None, cx));
    wait(cx, window, "q=who");
    assert!(cx.update_window(window, |_, w, _| w.try_find("editor-render-open").is_none()).expect("find"), "it is no response to open");
    set(cx, "application/json", "{\"a\": 1}");
    wait(cx, window, "This response is JSON");
    cx.update_window(window, |_, w, cx| w.click("editor-render-pretty", cx)).expect("click");
    wait(cx, window, "Inspector");
    assert!(cx.update_window(window, |_, w, _| w.try_find("web-page").is_none()).expect("find"));
}
