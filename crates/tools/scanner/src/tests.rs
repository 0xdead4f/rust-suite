//! The tab, headless.

use std::cell::RefCell;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::base::test_support::texts;
use gpui_kit::test::TestWindowExt as _;
// Not `gpui_kit::*`: its `test` would shadow `#[test]`.
use gpui_kit::{AnyWindowHandle, App, AppContext as _, Entity, TestAppContext, Window, px, size};
use rustsuite_core::core::{HttpMessage, HttpService, LogEntry, ScopeRule, Settings, SuiteContext};
use rustsuite_core::crawler::{self, CrawlOptions, CrawlState, Crawls};
use rustsuite_core::scanner::passive::{PassiveScanner, RULES};
use rustsuite_core::scanner::{Maturity, Threshold};
use rustsuite_core::ui::MessageActions;
use rustsuite_ui::{shell, testing};

use crate::crawls::{CrawlView, PAUSE};
use crate::rules::RulesView;
use crate::{TOOL, start};

/// The suite around the tab, which keeps the name of the tool that has news.
struct Front(AnyWindowHandle, Rc<RefCell<String>>);

impl shell::Shell for Front {
    fn main_window(&self) -> AnyWindowHandle {
        self.0
    }
    fn select_tool(&self, _: &str, _: &mut App) {}
    fn selected_tool(&self, _: &App) -> String {
        String::new()
    }
    fn select_tab(&self, _: &str, _: &str, _: &mut App) {}
    fn launch_browser(&self, _: &mut App) {}
    fn badge_tool(&self, name: &str, _: &mut App) {
        *self.1.borrow_mut() = name.into();
    }
}

struct Tab<'a, V> {
    cx: &'a mut TestAppContext,
    ctx: Arc<SuiteContext>,
    window: AnyWindowHandle,
    view: Entity<V>,
    badged: Rc<RefCell<String>>,
}

impl<'a, V: gpui_kit::Render> Tab<'a, V> {
    fn open(cx: &'a mut TestAppContext, ctx: Arc<SuiteContext>, view: impl FnOnce(&mut Window, &mut gpui_kit::Context<V>) -> V) -> Self {
        cx.update(|cx| cx.set_reduce_motion(true));
        // Crawls and scans have threads of their own.
        cx.executor().allow_parking();
        let (window, view) = testing::open(cx, size(px(1300.), px(1000.)), |window, cx| cx.new(|cx| view(window, cx)));
        let badged = Rc::<RefCell<String>>::default();
        let shown = Rc::new(Front(window, Rc::clone(&badged)));
        cx.update(|cx| shell::install(shown, cx));
        cx.update_window(window, |_, window, _| window.activate_window()).expect("the window is there");
        cx.run_until_parked();
        Tab { cx, ctx, window, view, badged }
    }

    fn act<T>(&mut self, f: impl FnOnce(&mut Window, &mut App) -> T) -> T {
        self.cx.run_until_parked();
        let done = self
            .cx
            .update_window(self.window, |_, window, cx| {
                window.render_frame(cx);
                f(window, cx)
            })
            .expect("the window is there");
        self.cx.run_until_parked();
        done
    }

    fn click(&mut self, id: &'static str) {
        self.act(|window, cx| window.click(id, cx));
    }

    /// Press button `i` of the dialog.
    fn answer(&mut self, i: usize) {
        self.act(|window, cx| window.click(("option", i), cx));
    }

    fn write(&mut self, text: &str) {
        self.act(|window, cx| window.input(text, cx));
    }

    fn texts(&mut self) -> Vec<String> {
        self.act(|window, _| texts(window).iter().map(|t| t.text().to_string()).collect())
    }

    fn says(&mut self, text: &str) -> bool {
        self.texts().iter().any(|t| t.contains(text))
    }
}

/// A site on this computer whose start leads to a page, a sign-out and another site.
fn site() -> HttpService {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let service = HttpService::new("127.0.0.1", listener.local_addr().unwrap().port().into(), false);
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut buffer = [0; 4096];
            let n = stream.read(&mut buffer).unwrap_or(0);
            let body = if buffer[..n].starts_with(b"GET / ") { "<a href=/page>1</a><a href=/logout>2</a><a href=http://elsewhere.example/>3</a>" } else { "Hello" };
            let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    service
}

fn crawls(cx: &mut TestAppContext) -> (Tab<'_, CrawlView>, Arc<Crawls>) {
    Settings::in_memory();
    let ctx = SuiteContext::new();
    let crawls = Crawls::new(&ctx);
    (Tab::open(cx, ctx.clone(), |window, cx| CrawlView::new(&ctx, &crawls, window, cx)), crawls)
}

impl Tab<'_, CrawlView> {
    /// Until the last crawl is over and shown.
    fn settle(&mut self, crawls: &Crawls) {
        crawls.all().last().unwrap().wait();
        // Its threads tell of the end once they have left.
        for _ in 0..200 {
            self.cx.run_until_parked();
            self.cx.executor().advance_clock(PAUSE);
            if self.says("Finished") && self.says("Fetched (4)") {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("{:?}", self.texts());
    }
}

#[gpui_kit::test]
fn a_request_sent_here_starts_a_crawl_once_the_user_says_so(cx: &mut TestAppContext) {
    let (mut tab, crawls) = crawls(cx);
    assert_eq!(tab.texts(), ["New crawl..."], "there is nothing else yet");
    let service = site();
    let request = HttpMessage::new(format!("GET / HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n\r\n", service.port()).into_bytes());
    let entry = Arc::new(LogEntry::new("proxy", service.clone(), request));
    // Two of one site are one start.
    MessageActions::send_entries(&tab.ctx.clone(), MessageActions::CRAWLER, &[entry.clone(), entry]);
    assert!(tab.says(&format!("{}/", service.url())) && crawls.all().is_empty(), "{:?}", tab.texts());
    tab.answer(0);
    assert!(crawls.all().is_empty());

    tab.click("crawl-new");
    tab.write(&format!("{}/", service.url()));
    tab.click("comments");
    tab.answer(1);
    assert_eq!(crawls.all().len(), 1, "{:?}", tab.texts());
    assert_eq!(*tab.badged.borrow(), TOOL);
    tab.settle(&crawls);
    let crawl = crawls.all().remove(0);
    assert_eq!((crawl.state(), crawl.options().comments), (CrawlState::Finished, false));
    // The start, robots.txt, sitemap.xml and the page.
    assert_eq!(tab.ctx.store().all().iter().filter(|e| e.tool() == crawler::TOOL).count(), 4);
    assert!(tab.says("Not fetched (2)"), "{:?}", tab.texts());
    tab.act(|window, cx| window.click(("crawl-found".into(), "1"), cx));
    for text in ["/logout", "Sign-in or sign-out", "http://elsewhere.example/", "Other host, or out of scope"] {
        assert!(tab.says(text), "{text}: {:?}", tab.texts());
    }
    assert!(!start::last_options(tab.ctx.settings()).comments, "the next one starts out so");

    tab.click("crawl-delete");
    assert!(crawls.all().is_empty());
    assert_eq!(tab.texts(), ["New crawl..."]);
    assert_eq!(tab.ctx.store().size(), 4, "the pages stay");
}

#[gpui_kit::test]
fn what_is_wrong_in_the_dialog_is_told_and_can_be_put_right(cx: &mut TestAppContext) {
    let (mut tab, crawls) = crawls(cx);
    tab.click("crawl-new");
    tab.write("  ");
    tab.answer(1);
    assert!(tab.says("Write an address to start from"), "{:?}", tab.texts());
    tab.answer(0);
    // It is back, with what was entered.
    assert!(tab.says("Submit forms"), "{:?}", tab.texts());
    tab.answer(0);
    assert!(crawls.all().is_empty() && !tab.says("Submit forms"));

    start::keep(tab.ctx.settings(), &CrawlOptions { exclude: vec!["(".into()], ..CrawlOptions::default() });
    tab.click("crawl-new");
    tab.write("127.0.0.1:1");
    tab.answer(1);
    assert!(tab.says("This is not a regular expression: ("), "{:?}", tab.texts());
    assert!(crawls.all().is_empty());
    tab.answer(0);
    tab.answer(0);
    assert!(!tab.says("Submit forms"));

    // One that is refused starts from the same address once nothing is in its way.
    start::keep(tab.ctx.settings(), &CrawlOptions::default());
    tab.ctx.scope().include_mut().push(ScopeRule::prefix("http://elsewhere.example/", false).unwrap());
    let service = site();
    tab.click("crawl-new");
    tab.write(&format!("{}/", service.url()));
    tab.answer(1);
    assert!(tab.says("out of the project's scope") && crawls.all().is_empty(), "{:?}", tab.texts());
    tab.ctx.scope().include_mut().clear();
    tab.answer(0);
    tab.answer(1);
    assert_eq!(crawls.all().len(), 1, "{:?}", tab.texts());
    assert_eq!(crawls.all()[0].url(), format!("{}/", service.url()));
}

#[gpui_kit::test]
fn a_rule_is_turned_on_and_off_and_so_are_all_of_a_kind(cx: &mut TestAppContext) {
    Settings::in_memory();
    let ctx = SuiteContext::new();
    let scanner = Arc::new(PassiveScanner::new(&ctx));
    let mut tab = Tab::open(cx, ctx.clone(), |window, cx| RulesView::new(&ctx, &scanner, window, cx));
    assert!(tab.says("Release") && tab.says("Nothing is waiting to be scanned"), "{:?}", tab.texts());
    let settings = ctx.settings();
    let rule = RULES.iter().find(|r| r.id == 10037).unwrap();
    assert_eq!(rule.threshold(settings), Some(Threshold::Medium));
    let filter = tab.cx.read(|cx| tab.view.read(cx).filter.clone());
    tab.act(|window, cx| filter.update(cx, |f, cx| f.focus(window, cx)));
    tab.write("10037");
    assert!(tab.says(rule.name) && !tab.says("Beta, off unless you turn them on"), "{:?}", tab.texts());
    // The heading is the first row, and the choices are the columns from the third on.
    tab.act(|window, cx| window.click(("table-cell", (1usize << 32) + 5), cx));
    assert_eq!(rule.threshold(settings), Some(Threshold::High));
    tab.act(|window, cx| window.click(("table-cell", 2usize), cx));
    assert_eq!(rule.threshold(settings), None);
    assert!(RULES.iter().filter(|r| r.id != rule.id).all(|r| r.threshold(settings).is_some() == (r.maturity == Maturity::Release)), "those not listed stay as they are");

    let page = HttpMessage::new(b"HTTP/1.1 200 OK\r\nX-Powered-By: PHP/5.4.1\r\nServer: Apache/2.4.1\r\n\r\n".to_vec());
    let entry = Arc::new(LogEntry::new("intruder", HttpService::new("a.example", 80, false), HttpMessage::new(b"GET / HTTP/1.1\r\n\r\n".to_vec())));
    entry.set_response(page);
    ctx.store().add(&entry);
    assert!(ctx.issues().is_empty(), "not what the Intruder sends");
    tab.click("rules-scan");
    while scanner.left() > 0 {
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    let found = |id: &str| ctx.issues().all().iter().any(|i| i.rule.as_deref().is_some_and(|rule| rule.starts_with(id)));
    assert!(found("10036") && !found("10037"));

    tab.click("rules-on");
    assert!(!settings.get_bool(PassiveScanner::ENABLED, true));
}
