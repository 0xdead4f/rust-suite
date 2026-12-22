//! With a real browser, where the machine has one: what is tested here is mostly what it does.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::mpsc;

use super::*;
use crate::core::{HttpService, SuiteContext};

const SHOP: &str = r#"<title>Shop</title><style>body{font:16px sans-serif}#over{position:fixed;left:0;top:300px;width:400px;height:60px;background:#fff}</style>
<h1>Lamp</h1><p>It is <b>bright</b>.</p><script>document.write('<p>'+navigator.webdriver+'</p>')</script><p style="display:none">hidden words</p>
<form method=post action=/cart><label>Quantity <input name=qty value=1></label><input type=password name=pw value=secret>
<select name=size onchange="this.value=='s'&&confirm('Small?')"><option value=s>Small<option value=l>Large</select><button>Add to cart</button></form>
<a href="http://elsewhere.test/away">Away</a> <a href=/window target=_blank>Window</a> <button onclick="document.title=confirm('Sure?')">Ask</button>
<button style="position:absolute;left:10px;top:310px">Under</button><div id=over>Cookies!</div>
<img src="http://elsewhere.test/pixel.png"><img src=/lamp.png alt="A lamp"><iframe src=/framed style="position:absolute;right:0;top:0;height:60px"></iframe>"#;

/// Answers every request with a page, and tells what was asked.
fn shop() -> (HttpService, mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tell, asked) = mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let tell = tell.clone();
            std::thread::spawn(move || {
                let mut stream = stream;
                let mut buf = vec![0; 65536];
                let mut got = String::new();
                while !got.contains("\r\n\r\n") {
                    match stream.read(&mut buf) {
                        Ok(n) if n > 0 => got.push_str(&String::from_utf8_lossy(&buf[..n])),
                        _ => return,
                    }
                }
                let _ = tell.send(got.clone());
                let body = match got.split(' ').nth(1).unwrap() {
                    "/" => SHOP.to_string(),
                    "/window" => "<title>Window</title>a new window".into(),
                    "/framed" => "<p>framed words<button>Framed</button><iframe srcdoc='<p>inner words'></iframe>".into(),
                    "/cart" => format!("<title>Cart</title><h1>In the cart</h1><pre>{}</pre>", got.split("\r\n\r\n").nth(1).unwrap()),
                    _ => String::new(),
                };
                let status = if got.starts_with("GET /nothing") { "204 No Content" } else { "200 OK" };
                let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Type: text/html\r\nSet-Cookie: who=me\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            });
        }
    });
    (HttpService::new("127.0.0.1", port.into(), false), asked)
}

struct Suite {
    ctx: Arc<SuiteContext>,
    server: Arc<ProxyServer>,
    dir: PathBuf,
}

impl Drop for Suite {
    fn drop(&mut self) {
        self.server.browser().close();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// None where there is no browser to test with.
fn suite() -> Option<Suite> {
    if EmbeddedBrowser::find_binary().is_none() {
        eprintln!("skipped: no browser is installed");
        return None;
    }
    let ctx = SuiteContext::new();
    let dir = temp_dir_in(&std::env::temp_dir(), "rustsuite-browser-test").unwrap();
    let server = ProxyServer::new(&ctx, &dir).unwrap();
    Some(Suite { ctx, server, dir })
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let began = Instant::now();
    while !done() {
        assert!(began.elapsed() < Duration::from_secs(10), "{what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The number that stands before the element with this text.
fn number(text: &str, of: &str) -> u64 {
    let line = text.lines().find(|l| l.starts_with('[') && l.contains(of)).unwrap_or_else(|| panic!("no {of} in\n{text}"));
    line[1..line.find(']').unwrap()].parse().unwrap()
}

#[test]
fn a_page_is_opened_read_and_used_within_the_scope() {
    let Some(suite) = suite() else { return };
    let (shop, asked) = shop();
    let never = || false;
    let chat = suite.server.browser().chat("a");
    let url = format!("{}/", shop.url());
    assert_eq!(chat.outside(&url).as_deref(), Some("127.0.0.1"), "nothing is in scope yet");
    suite.ctx.scope().include_url(&shop, None, true);
    assert!(chat.outside(&url).is_none() && chat.open("file:///etc/passwd", None).is_err());

    let me = Agent { chat: "a".into(), name: None };
    let page = chat.open(&url, Some(me.clone())).unwrap();
    assert!(page.settle(&never));
    let now = page.now();
    assert_eq!((now.title.as_str(), now.url.as_str(), now.loading, now.back), ("Shop", url.as_str(), false, false));
    let text = page.read().unwrap().text;
    assert!(text.contains("# Lamp\nIt is bright.") && !text.contains("hidden words") && !text.contains("secret"), "{text}");
    assert!(
        text.contains("text box \"Quantity\" = \"1\"") && text.contains("(filled in)") && text.contains("\"Small\" of Small | Large") && text.contains("[picture: A lamp]"),
        "{text}"
    );
    // A frame is read with it, but for a reader who may not see its address: neither that nor what stands in it.
    assert!(text.contains("framed words") && text.contains("inner words"), "{text}");
    let less = page.read_where(|url| !url.ends_with("/framed")).unwrap().text;
    assert!(less.contains("It is bright.") && less.contains("/framed:\n(not in scope, so not shown here)"), "{less}");
    assert!(!less.contains("framed words") && !less.contains("inner words") && !less.contains("\"Framed\""), "{less}");
    assert_eq!(page.element(number(&text, "\"Framed\"")).unwrap().url, format!("{url}framed"));
    // Kept from it, and said.
    until("the picture from elsewhere is blocked", || chat.blocked().iter().any(|b| b.host == "elsewhere.test" && b.kinds.get("picture") == Some(&1)));
    let port = chat.port().unwrap();
    let recorded = || suite.ctx.store().all().iter().filter(|e| e.listener_port() == port).map(|e| e.url()).collect::<Vec<_>>();
    assert!(recorded().contains(&url) && !recorded().iter().any(|u| u.contains("elsewhere")), "{:?}", recorded());

    // A picture of it, at the sharpness of the screen, and no more than are taken.
    page.show(600, 500);
    let mut frame = None;
    until("a picture of the page", || {
        frame = page.frame().filter(|f| f.width == 600.);
        frame.is_some()
    });
    let jpeg = frame.unwrap().jpeg;
    let at = jpeg.windows(2).position(|w| w == [0xff, 0xc0]).unwrap();
    assert_eq!((u16::from_be_bytes([jpeg[at + 7], jpeg[at + 8]]), u16::from_be_bytes([jpeg[at + 5], jpeg[at + 6]])), (1200, 1000));

    // What lies under something else is not clicked.
    assert!(page.click(number(&text, "Under")).unwrap_err().contains("Cookies!"));
    assert!(page.click(9999).unwrap_err().contains("Read the page again"));

    // A message holds the page up until it is answered.
    page.click(number(&text, "\"Ask\"")).unwrap();
    until("the message", || page.now().dialog.is_some_and(|d| d.kind == "confirm" && d.text == "Sure?"));
    assert!(page.read().unwrap_err().contains("Answer it first"));
    page.answer_dialog(true, None);
    until("the answer", || page.now().title == "true");

    // The user opens a list, which the suite draws.
    let list = page.element(number(&text, "Small | Large")).unwrap().at;
    let (x, y, none) = (list.x + 5., list.y + 5., Modifiers::default());
    let open = || page.now().choices.is_some_and(|c| c.selected == 0 && c.options[1].label == "Large" && c.at == list);
    page.press(Press::Down, x, y, "left", 1, none);
    until("the list", open);
    page.press(Press::Up, x, y, "left", 1, none);
    page.read().unwrap();
    assert!(open(), "it stays when the button is released");
    page.choose(Some(1));
    until("the choice", || page.read().unwrap().text.contains("= \"Large\""));
    // What is done can bring up a message, which is no failure and is not waited out.
    let began = Instant::now();
    page.select(number(&text, "Small | Large"), "small").unwrap();
    assert!(page.now().dialog.is_some_and(|d| d.text == "Small?") && began.elapsed() < Duration::from_secs(5));
    page.answer_dialog(true, None);
    until("the page goes on", || page.now().dialog.is_none() && page.read().is_ok());
    assert!(page.select(number(&text, "Small | Large"), "huge").is_err());

    // The user types, with the keys of the system.
    let field = number(&text, "Quantity");
    page.fill(field, "12").unwrap();
    page.key(Press::Down, &Key::named("3", None).unwrap(), none);
    until("the typing", || page.read().unwrap().text.contains("= \"123\""));
    let command = if Os::MAC { Modifiers { meta: true, ..none } } else { Modifiers { control: true, ..none } };
    page.key(Press::Down, &Key::named("a", None).unwrap(), command);
    until("all is selected", || page.selected().unwrap() == "123");
    page.insert("4&5 6");
    if Os::MAC {
        page.key(Press::Down, &Key::named("left", None).unwrap(), Modifiers { alt: true, shift: true, ..none });
        until("a word is selected", || page.selected().unwrap() == "6");
        page.key(Press::Down, &Key::named("left", None).unwrap(), Modifiers { meta: true, ..none });
        page.key(Press::Down, &Key::named("right", None).unwrap(), Modifiers { meta: true, shift: true, ..none });
        until("the line is selected", || page.selected().unwrap() == "4&5 6");
    }
    page.fill(field, "7 & 8").unwrap();
    while asked.try_recv().is_ok() {}
    page.click(number(&text, "Add to cart")).unwrap();
    assert!(page.settle(&never));
    let sent = asked.iter().find(|r| r.starts_with("POST /cart")).unwrap();
    assert!(sent.ends_with("qty=7+%26+8&pw=secret&size=s") && sent.contains("Cookie: who=me"), "{sent}");
    let cart = page.read().unwrap();
    assert!(cart.title == "Cart" && cart.text.starts_with("# In the cart"), "{cart:?}");
    assert!(page.click(field).unwrap_err().contains("Read the page again"), "a number of the page before finds nothing");
    page.step(true);
    until("back at the shop", || page.now().url == url && page.now().forward);

    // Where it never arrives is not where it is.
    page.go(&format!("{url}nothing"));
    page.settle(&never);
    until("it stays", || page.now().going.is_empty() && page.now().url == url && !page.now().loading);

    // Whoever is about to act in it stops when the user takes it.
    let quantity = number(&page.read().unwrap().text, "Quantity");
    std::thread::scope(|s| {
        let acts = s.spawn(|| page.fill(quantity, "99"));
        until("it is about to", || page.now().doing.is_some_and(|d| d.text.starts_with("Fill in")));
        page.take(None);
        assert!(acts.join().unwrap().unwrap_err().contains("taken the page over"));
    });
    assert!(!page.read().unwrap().text.contains("= \"99\""));
    // One that the agent opens meanwhile does not push it aside, but what it opens itself does.
    let other = chat.open(&format!("{url}window"), Some(me.clone())).unwrap();
    assert_eq!(chat.shown().map(|p| p.id), Some(page.id));
    std::thread::scope(|s| {
        let waits = s.spawn(|| {
            other.change(|n| n.loading = true);
            let began = Instant::now();
            other.settle(&never);
            began.elapsed()
        });
        std::thread::sleep(Duration::from_millis(300));
        chat.close(other.id);
        assert!(waits.join().unwrap() < Duration::from_secs(5), "a page that is closed is not waited for");
    });
    page.hand_back(false);

    // A page that opens another, and a link that leads out of the scope.
    page.settle(&never);
    let text = page.read().unwrap().text;
    page.click(number(&text, "\"Window\"")).unwrap();
    until("the new window", || chat.pages().len() == 2 && chat.shown().is_some_and(|p| p.now().title == "Window" && p.now().agent.as_ref() == Some(&me)));
    let window = chat.shown().unwrap();
    window.show(300, 200);
    until("a picture of the new window", || window.frame().is_some());
    // The sign-in that was asked for ended in the window: that gives back the page it came from too.
    page.take(Some((&me, "Sign in")));
    window.take(None);
    window.hand_back(false);
    assert!(!page.now().taken && !window.now().taken);
    chat.close(window.id);
    assert_eq!(chat.shown().map(|p| p.id), Some(page.id));
    page.click(number(&text, "Away")).unwrap();
    until("the way out is closed", || chat.outside(&page.now().url).as_deref() == Some("elsewhere.test") && page.now().back);
    assert!(!recorded().iter().any(|u| u.contains("elsewhere")));

    // A subagent that is done leaves no tab of its own, and gives back what the user let it have.
    let helper = Agent { chat: "helper".into(), name: Some("explore".into()) };
    let (its, users) = (chat.new_page(Some(helper.clone())).unwrap(), chat.new_page(None).unwrap());
    users.take(Some((&helper, "Sign in")));
    users.hand_back(false);
    let taken = chat.new_page(Some(helper.clone())).unwrap();
    taken.take(None);
    chat.close_those_of("helper");
    assert!(chat.page(its.id).is_none() && chat.page(page.id).is_some());
    assert!(chat.page(users.id).is_some_and(|p| p.now().agent.is_none() && p.now().by_user));
    assert!(chat.page(taken.id).is_some_and(|p| p.now().agent.as_ref() == Some(&helper) && p.now().taken), "the user works in it");
    chat.go_on();
    assert!(chat.page(taken.id).is_some_and(|p| p.now().agent.is_none() && p.now().by_user && !p.now().taken));
    chat.close(users.id);
    chat.close(taken.id);

    // The browser ends; the chat opens its page again, with its cookies.
    page.go(&url);
    page.settle(&never);
    until("the cookies are kept", || chat.has_cookies());
    suite.server.browser().running.lock().as_ref().unwrap().1.destroy();
    until("the page is lost", || page.now().lost);
    assert!(page.read().unwrap_err().contains("stopped"));
    while asked.try_recv().is_ok() {}
    let again = chat.reopen(page.id).unwrap();
    assert!(again.settle(&never) && again.now().title == "Shop" && chat.pages().len() == 1);
    assert!(asked.iter().next().unwrap().contains("Cookie: who=me"));
    assert!(chat.requests() > 5);
}

#[test]
fn a_recorded_response_is_drawn_with_nothing_sent() {
    let Some(suite) = suite() else { return };
    let (shop, asked) = shop();
    // On a host of its own, a frame has a process of its own too.
    let other = HttpService::new("localhost", shop.port(), false);
    let html = format!(
        "<meta http-equiv=refresh content=0><title>Then</title><script>document.title='ran'</script><img src='{0}/lamp.png'><img src='{0}/new.png'><iframe src='{1}/frame'></iframe>\
         <a href=/window target=_blank style='position:fixed;left:0;top:0;width:200px;height:50px'>on</a>",
        shop.url(),
        other.url()
    );
    let response =
        HttpMessage::new(format!("HTTP/1.1 404 Not Found\r\nContent-Type: text/html\r\nContent-Disposition: attachment\r\nContent-Length: 9\r\n\r\n{html}").into_bytes());
    let record = |service: &HttpService, path: &str, kind: &str, body: &str| {
        let entry = suite.ctx.record("proxy", service.clone(), HttpMessage::new(format!("GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").into_bytes()));
        entry.set_response(HttpMessage::new(format!("HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\n\r\n{body}").into_bytes()));
    };
    record(&shop, "/lamp.png", "image/png", "x");
    record(&other, "/frame", "text/html", "<script>new Image().src='/ran.png'</script><img src=/still.png>");
    // An address the browser writes in another way than it was sent.
    let drawn = suite.server.browser().recorded(Some(&shop), "/then|x?a=b#c", &response).unwrap();
    let page = drawn.draw().unwrap();
    until("the page", || page.now().title == "Then" && !page.now().loading);
    until("what is missing", || drawn.missing() == [format!("{}/new.png", shop.url())]);
    page.show(400, 300);
    until("a picture", || page.frame().is_some());
    assert!(asked.try_recv().is_err() && drawn.requests() == 0, "nothing is sent");
    until("the frame", || !drawn.blocked().is_empty());
    std::thread::sleep(Duration::from_millis(300));
    let blocked = drawn.blocked();
    assert!(blocked.len() == 1 && blocked[0].host == "localhost" && blocked[0].count() == 1, "no script runs in a frame either: {blocked:?}");
    for button in ["left", "middle"] {
        page.press(Press::Down, 20., 20., button, 1, Modifiers::default());
        page.press(Press::Up, 20., 20., button, 1, Modifiers::default());
    }
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(drawn.pages().len(), 1, "a link opens nothing");
    page.go(&format!("{}/window", shop.url()));
    page.settle(&|| false);
    assert_eq!(page.now().title, "Then", "a link leads nowhere");
    drawn.load_missing();
    let sent = asked.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(sent.starts_with("GET /new.png"), "{sent}");
    until("it is recorded", || suite.ctx.store().all().iter().any(|e| e.url().ends_with("/new.png")));
    page.settle(&|| false);
    assert!(drawn.missing().is_empty() && asked.try_recv().is_err());
    page.reload();
    std::thread::sleep(Duration::from_millis(300));
    page.settle(&|| false);
    assert!(page.now().title == "Then" && asked.try_recv().is_err(), "it is requested once");
}

#[test]
fn the_channel_works_over_a_socket_too() {
    let Some(binary) = EmbeddedBrowser::find_binary() else { return };
    let profile = temp_dir_in(&std::env::temp_dir(), "rustsuite-browser-test").unwrap();
    let cmd: Vec<String> = [&binary, &format!("--user-data-dir={}", profile.display()), "--use-mock-keychain", "--no-first-run"]
        .iter()
        .map(|s| s.to_string())
        .chain(FLAGS.map(String::from))
        .collect();
    let (tell, closed) = mpsc::channel();
    let (process, cdp) = Cdp::start_by_socket(&cmd, |_, _| {}, move || tell.send(()).unwrap()).unwrap();
    assert!(cdp.call("", "Browser.getVersion", json!({})).unwrap()["product"].is_string());
    assert!(cdp.call("", "No.such", json!({})).is_err());
    process.destroy();
    closed.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(!cdp.is_open() && cdp.call("", "Browser.getVersion", json!({})).is_err());
    delete_quietly(&profile);
}
