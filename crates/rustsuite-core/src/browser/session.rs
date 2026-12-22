//! The pages of one chat, or of one recorded response: a corner of the hidden browser with cookies and a way out of its own.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, OnceLock, Weak};
use std::time::{Duration, Instant};

use base64::prelude::{BASE64_STANDARD, Engine as _};
use parking_lot::Mutex;
use serde_json::{Value, json};

use super::cdp::Cdp;
use super::gate::{Blocked, Gate};
use super::page::{Agent, Now, Page};
use super::{Browser, Listener};
use crate::core::{HttpClient, HttpMessage, HttpService, LogEntry, rooted, split_url};
use crate::proxy::proxy_server::PrivateListener;

const GONE: &str = "The proxy is not there.";
/// The browser closes its channel over an order of 100 MB, and a body takes a third more there than it is long.
const MAX_BODY: usize = 64 << 20;
/// Of a recorded response, what says how it was sent, or would have it saved or asked for again.
const NOT_GIVEN: [&str; 6] = ["Content-Encoding", "Content-Length", "Transfer-Encoding", "Content-Disposition", "Connection", "Refresh"];

pub struct Session {
    /// The chat it is of; "" before that has one.
    id: Mutex<String>,
    me: Weak<Session>,
    browser: Weak<Browser>,
    gate: Arc<Gate>,
    /// Locked for as long as a corner is being made. Whoever hears the browser must not wait for it.
    way_out: Mutex<Option<PrivateListener>>,
    /// The browser it is in, and its name there.
    at: Mutex<Option<(Arc<Cdp>, String)>>,
    pages: Mutex<Vec<Arc<Page>>>,
    shown: Mutex<Option<u64>>,
    /// For the next browser, should this one end.
    cookies: Mutex<Value>,
    recorded: Option<Recorded>,
    pub(super) listener: Mutex<Option<Listener>>,
}

/// A response as it was recorded, to be drawn without anything sent.
struct Recorded {
    url: String,
    /// The same as the browser writes it, which no other parser does to the letter.
    top: OnceLock<String>,
    response: HttpMessage,
    /// What it asks for and the history does not have.
    missing: Mutex<BTreeSet<String>>,
    /// What was requested because the user said so.
    sent: Mutex<HashSet<String>>,
    /// The history by address, made when first needed.
    history: Mutex<Option<HashMap<String, Arc<LogEntry>>>>,
    /// To the thread that answers its pages: the history may be long, and they may ask for thousands of parts.
    asks: Sender<(Arc<Page>, Value)>,
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some((cdp, context)) = self.at.get_mut().take() {
            cdp.send("", "Target.disposeBrowserContext", json!({"browserContextId": context}));
        }
    }
}

impl Session {
    pub(super) fn new(browser: &Arc<Browser>, id: &str, recorded: Option<(String, HttpMessage)>) -> Arc<Session> {
        let ctx = browser.server.upgrade().map(|s| Arc::downgrade(s.ctx())).unwrap_or_default();
        Arc::new_cyclic(|me: &Weak<Session>| Session {
            id: Mutex::new(id.into()),
            me: me.clone(),
            browser: Arc::downgrade(browser),
            gate: Gate::new(ctx, recorded.is_none(), me.clone()),
            way_out: Mutex::default(),
            at: Mutex::default(),
            pages: Mutex::default(),
            shown: Mutex::default(),
            cookies: Mutex::default(),
            recorded: recorded.map(|(url, response)| Recorded {
                url,
                top: OnceLock::new(),
                response,
                missing: Mutex::default(),
                sent: Mutex::default(),
                history: Mutex::default(),
                asks: answering(me.clone()),
            }),
            listener: Mutex::default(),
        })
    }

    pub fn id(&self) -> String {
        self.id.lock().clone()
    }

    pub(super) fn rename(&self, id: &str) {
        *self.id.lock() = id.into();
    }

    /// `f` is told, on any thread, that something in it has changed.
    pub fn listen(&self, f: impl Fn(&str) + Send + Sync + 'static) {
        *self.listener.lock() = Some(Arc::new(f));
    }

    pub(super) fn tell(&self) {
        let own = self.listener.lock().clone();
        let all = self.browser.upgrade().filter(|_| self.recorded.is_none()).and_then(|b| b.listener.lock().clone());
        let id = self.id();
        for f in [own, all].into_iter().flatten() {
            f(&id);
        }
    }

    // Its corner of the browser.

    pub(super) fn is_at(&self, context: &str) -> bool {
        self.at.lock().as_ref().is_some_and(|(_, at)| at == context)
    }

    /// A recorded response is one page: what it would open besides is closed.
    pub(super) fn takes_pages(&self) -> bool {
        self.recorded.is_none() || self.pages.lock().is_empty()
    }

    /// The browser, started if need be, and the name of this corner in it.
    fn ready(&self) -> Result<(Arc<Cdp>, String), String> {
        let mut way_out = self.way_out.lock();
        if let Some(at) = self.at.lock().clone().filter(|(cdp, _)| cdp.is_open()) {
            return Ok(at);
        }
        let browser = self.browser.upgrade().ok_or(GONE)?;
        let cdp = browser.running()?;
        if way_out.is_none() {
            let server = browser.server.upgrade().ok_or(GONE)?;
            *way_out = Some(server.listen_privately(self.gate.clone()).map_err(|e| format!("No port is free for the browser: {e}"))?);
        }
        let port = way_out.as_ref().map_or(0, |l| l.port);
        // Loopback goes through the proxy too.
        let made = cdp.call("", "Target.createBrowserContext", json!({"proxyServer": format!("http://127.0.0.1:{port}"), "proxyBypassList": "<-loopback>"}))?;
        let context = made["browserContextId"].as_str().ok_or("The browser gave no place for the page.")?.to_string();
        cdp.send("", "Browser.setDownloadBehavior", json!({"behavior": "deny", "browserContextId": context, "eventsEnabled": true}));
        let cookies = self.cookies.lock().clone();
        if cookies.as_array().is_some_and(|c| !c.is_empty()) {
            cdp.send("", "Storage.setCookies", json!({"cookies": cookies, "browserContextId": context}));
        }
        *self.at.lock() = Some((cdp.clone(), context.clone()));
        Ok((cdp, context))
    }

    /// The browser has ended, and every page with it.
    pub(super) fn lose(&self) {
        *self.at.lock() = None;
        for page in self.pages() {
            page.lose();
        }
    }

    /// The browser has made a page here: one that was asked for, or one that `opener` opened by itself.
    pub(super) fn attached(&self, id: u64, target: &str, session: &str, opener: Option<&str>, cdp: &Arc<Cdp>) -> Arc<Page> {
        let opener = opener.and_then(|o| self.pages.lock().iter().find(|p| p.target == o).cloned());
        let now = opener.as_ref().map(|p| p.with(|n| Now { agent: n.agent.clone(), by_user: n.by_user, taken: n.taken, ..Now::default() })).unwrap_or_default();
        let page = Page::new(id, opener.as_ref().map(|p| p.id), target, session, cdp, &self.me, now);
        self.pages.lock().push(page.clone());
        page.set_up(self.recorded.is_none());
        if opener.is_some() {
            self.bring(&page);
        }
        page
    }

    /// The page has closed itself.
    pub(super) fn detached(&self, target: &str) {
        let gone = self.pages.lock().iter().find(|p| p.target == target).map(|p| p.id);
        if let Some(id) = gone {
            self.forget(id);
        }
    }

    pub(super) fn keep_cookies(&self) {
        if self.recorded.is_some() {
            return;
        }
        let (Some((cdp, context)), me) = (self.at.lock().clone(), self.me.clone()) else { return };
        cdp.then("", "Storage.getCookies", json!({"browserContextId": context}), move |answer| {
            if let (Ok(mut got), Some(me)) = (answer, me.upgrade()) {
                *me.cookies.lock() = got["cookies"].take();
            }
        });
    }

    #[cfg(test)]
    pub(super) fn has_cookies(&self) -> bool {
        self.cookies.lock().as_array().is_some_and(|c| !c.is_empty())
    }

    /// Take away what sites have kept in it: cookies, and the storage of the pages that are open.
    pub fn clear_data(&self) {
        *self.cookies.lock() = Value::Null;
        let Some((cdp, context)) = self.at.lock().clone() else { return };
        cdp.send("", "Storage.clearCookies", json!({"browserContextId": context}));
        for page in self.pages() {
            if let Some(service) = HttpService::parse(&page.with(|n| n.url.clone())) {
                page.send("Storage.clearDataForOrigin", json!({"origin": service.url(), "storageTypes": "all"}));
            }
        }
    }

    // Its pages.

    pub fn pages(&self) -> Vec<Arc<Page>> {
        self.pages.lock().clone()
    }

    pub fn page(&self, id: u64) -> Option<Arc<Page>> {
        self.pages.lock().iter().find(|p| p.id == id).cloned()
    }

    /// The page in front.
    pub fn shown(&self) -> Option<Arc<Page>> {
        let id = (*self.shown.lock())?;
        self.page(id)
    }

    pub fn show(&self, id: u64) {
        let before = self.shown.lock().replace(id);
        if before != Some(id) {
            if let Some(page) = before.and_then(|b| self.page(b)) {
                page.hide();
            }
            self.tell();
        }
    }

    /// Show a page of the agent's, but not in place of one the user has their hands on, unless that has opened it.
    pub fn bring(&self, page: &Page) {
        if self.shown().is_none_or(|p| Some(p.id) == page.opener || !p.with(|n| n.taken)) {
            self.show(page.id);
        }
    }

    /// Load `url`, which must be of the web, in a new page for `agent`, or for the user. Waits only until the page is there.
    pub fn open(&self, url: &str, agent: Option<Agent>) -> Result<Arc<Page>, String> {
        if HttpService::parse(url).is_none() {
            return Err("Only http and https addresses can be opened.".into());
        }
        let page = self.new_page(agent)?;
        page.go(url);
        Ok(page)
    }

    /// An empty page for `agent`, or for the user.
    pub fn new_page(&self, agent: Option<Agent>) -> Result<Arc<Page>, String> {
        let (cdp, context) = self.ready()?;
        // In a window of its own a page goes on being drawn while others are in front.
        let made = cdp.call("", "Target.createTarget", json!({"url": "about:blank", "browserContextId": context, "newWindow": true}))?;
        let target = made["targetId"].as_str().unwrap_or_default();
        let began = Instant::now();
        let page = loop {
            if let Some(page) = self.pages.lock().iter().find(|p| p.target == target) {
                break page.clone();
            }
            if !cdp.is_open() || began.elapsed() > Duration::from_secs(10) {
                return Err("The browser did not open the page.".into());
            }
            std::thread::sleep(Duration::from_millis(2));
        };
        // Its answer comes when the page is set up: what happens in it is heard from then on.
        page.call("Page.getFrameTree", json!({}))?;
        let users = agent.is_none();
        page.change(|n| (n.agent, n.by_user) = (agent, users));
        if users {
            self.show(page.id);
        } else {
            self.bring(&page);
        }
        Ok(page)
    }

    /// Put a new page in place of one that was lost, with the cookies the chat had.
    pub fn reopen(&self, id: u64) -> Result<Arc<Page>, String> {
        let old = self.page(id).ok_or("The page is closed.")?.now();
        let url = if old.going.is_empty() { old.url } else { old.going };
        let page = if HttpService::parse(&url).is_some() { self.open(&url, old.agent)? } else { self.new_page(old.agent)? };
        page.change(|n| n.by_user = old.by_user);
        self.forget(id);
        Ok(page)
    }

    pub fn close(&self, id: u64) {
        if let Some(page) = self.page(id) {
            page.cdp.send("", "Target.closeTarget", json!({"targetId": page.target}));
            self.forget(id);
        }
    }

    /// The agent of `chat` is done: close what it has opened here. What the user opened is theirs again, and what they have
    /// taken over stays out of the reach of the other agents until [`go_on`](Self::go_on).
    pub fn close_those_of(&self, chat: &str) {
        for page in self.pages() {
            let now = page.now();
            if now.taken || now.agent.is_none_or(|a| a.chat != chat) {
                continue;
            }
            if now.by_user {
                page.change(|n| n.agent = None);
            } else {
                self.close(page.id);
            }
        }
    }

    /// The user asks the agent anew. It would wait for what they have long done with; what they took from a subagent, which is
    /// gone, is theirs.
    pub fn go_on(&self) {
        for page in self.pages().into_iter().filter(|p| p.with(|n| n.taken)) {
            if page.with(|n| n.agent.as_ref().is_some_and(|a| a.chat != self.id())) {
                page.change(|n| (n.agent, n.by_user, n.taken, n.asked) = (None, true, false, None));
            } else {
                page.hand_back(false);
            }
        }
    }

    fn forget(&self, id: u64) {
        let (gone, next) = {
            let mut pages = self.pages.lock();
            let Some(at) = pages.iter().position(|p| p.id == id) else { return };
            (pages.remove(at), pages.get(at).or(pages.last()).map(|p| p.id))
        };
        // Nothing more is heard of it: whoever waits for it is not to go on waiting.
        gone.lose();
        {
            let mut shown = self.shown.lock();
            if *shown == Some(id) {
                *shown = next;
            }
        }
        self.tell();
    }

    // What it may reach.

    /// The host of `url` where the pages here may not go.
    pub fn outside(&self, url: &str) -> Option<String> {
        let service = HttpService::parse(url)?;
        let target = rooted(split_url(url)?.2);
        (!self.gate.lets(&service, &target)).then(|| service.host().to_string())
    }

    /// Let the pages here reach `host` though it is not in scope.
    pub fn allow(&self, host: &str) {
        self.gate.allow([host.to_ascii_lowercase()]);
        self.tell();
    }

    /// Keep nothing from the pages here, whatever is in scope, or go back to the scope.
    pub fn set_free(&self, on: bool) {
        self.gate.set_free(on);
        self.tell();
    }

    pub fn is_free(&self) -> bool {
        self.gate.is_free()
    }

    pub fn blocked(&self) -> Vec<Blocked> {
        self.gate.blocked()
    }

    /// How many requests its pages have sent.
    pub fn requests(&self) -> usize {
        self.gate.passed()
    }

    pub(super) fn under_way(&self) -> usize {
        self.gate.under_way()
    }

    /// The port its requests are recorded under.
    pub fn port(&self) -> Option<i32> {
        self.way_out.lock().as_ref().map(|l| l.port)
    }

    /// Whether the user holds back in Intercept what `page` is waiting for.
    pub fn held(&self, page: &Page) -> bool {
        let waits = |n: &Now| n.loading.then(|| [&n.going, &n.led, &n.url].into_iter().find(|url| !url.is_empty()).cloned().unwrap_or_default());
        let (Some(url), true) = (page.with(waits), self.under_way() > 0) else { return false };
        let held = self.browser.upgrade().and_then(|b| b.server.upgrade()).and_then(|s| s.intercept_queue().current());
        let of = |request: &HttpMessage| rooted(split_url(&request.request_target()).map_or(&request.request_target(), |(_, _, rest)| rest));
        held.is_some_and(|p| {
            p.is_request
                && HttpService::parse(&url).as_ref() == Some(&p.service)
                && split_url(&url).is_some_and(|(_, _, rest)| rooted(rest.split('#').next().unwrap_or_default()) == of(&p.message))
        })
    }

    // A recorded response.

    /// What the recorded response asks for and the history does not have.
    pub fn missing(&self) -> Vec<String> {
        self.recorded.as_ref().map(|r| r.missing.lock().iter().cloned().collect()).unwrap_or_default()
    }

    /// Request what is [`missing`](Self::missing), each once, and draw the response anew.
    pub fn load_missing(&self) {
        let (Some(recorded), Some(page)) = (&self.recorded, self.shown()) else { return };
        self.gate.allow(std::mem::take(&mut *recorded.missing.lock()));
        *recorded.history.lock() = None;
        // To go to the same address would only look for its fragment, where it has one.
        page.reload();
    }

    /// Draw the recorded response in a page.
    pub fn draw(&self) -> Result<Arc<Page>, String> {
        let recorded = self.recorded.as_ref().ok_or("There is no response here.")?;
        self.open(&recorded.url, None)
    }

    /// Have what a page of a recorded response asks for answered.
    pub(super) fn give_recorded(&self, page: &Arc<Page>, params: &mut Value) {
        if let Some(recorded) = &self.recorded {
            let _ = recorded.asks.send((page.clone(), params.take()));
        }
    }

    /// ponytail: only the page's own requests come here. What a frame of another site asks for in turn is held back by
    /// the gate and not offered with the missing parts; attach to those frames if that is ever missed.
    fn answer(&self, page: &Page, params: &Value) {
        let (id, url) = (&params["requestId"], params["request"]["url"].as_str().unwrap_or_default());
        let fail = |why: &str| page.send("Fetch.failRequest", json!({"requestId": id, "errorReason": why}));
        let give = |response: &HttpMessage| {
            let (headers, body) = written(response);
            if body.len() > MAX_BODY {
                return fail("Failed");
            }
            page.send("Fetch.fulfillRequest", json!({"requestId": id, "responseCode": 200, "responseHeaders": headers, "body": BASE64_STANDARD.encode(body)}));
        };
        let Some(recorded) = &self.recorded else { return fail("Failed") };
        if params["resourceType"] == "Document" && params["frameId"].as_str() == Some(&page.target) {
            // A link leads nowhere: only this response is shown, which is what is asked for first.
            return if url == recorded.top.get_or_init(|| url.into()) { give(&recorded.response) } else { fail("Aborted") };
        }
        if params["request"]["method"] != "GET" {
            return fail("BlockedByClient");
        }
        if let Some(response) = self.of_history(recorded, url) {
            return give(&response);
        }
        if HttpService::parse(url).is_some_and(|s| self.gate.lets(&s, &rooted(split_url(url).map_or("", |(_, _, rest)| rest)))) {
            if recorded.sent.lock().insert(url.into()) {
                return page.send("Fetch.continueRequest", json!({"requestId": id}));
            }
            // The page is drawn anew. What came of it is in the history by now, or was no use.
            *recorded.history.lock() = None;
            return self.of_history(recorded, url).map_or_else(|| fail("Failed"), |response| give(&response));
        }
        fail("BlockedByClient");
        // The browser asks for this one by itself.
        if !url.ends_with("/favicon.ico") && recorded.missing.lock().insert(url.into()) {
            self.tell();
        }
    }

    fn of_history(&self, recorded: &Recorded, url: &str) -> Option<Arc<HttpMessage>> {
        let mut history = recorded.history.lock();
        let entry = history.get_or_insert_with(|| {
            let ctx = self.browser.upgrade().and_then(|b| b.server.upgrade()).map(|s| s.ctx().clone());
            let all = ctx.map(|ctx| ctx.store().all()).unwrap_or_default();
            // The latest stands: it comes last.
            all.into_iter().filter(|e| (200..300).contains(&e.status()) && e.method() == "GET").map(|e| (e.url(), e)).collect()
        });
        entry.get(url)?.response()
    }
}

/// The way to a thread that answers one request after another, for as long as `me` is there.
fn answering(me: Weak<Session>) -> Sender<(Arc<Page>, Value)> {
    let (asks, asked) = mpsc::channel::<(Arc<Page>, Value)>();
    let _ = std::thread::Builder::new().name("recorded".into()).spawn(move || {
        while let Ok((page, params)) = asked.recv()
            && let Some(me) = me.upgrade()
        {
            me.answer(&page, &params);
        }
    });
    asks
}

/// The headers and the body to answer with: as recorded, but for what the browser would refuse the whole answer over.
fn written(response: &HttpMessage) -> (Vec<Value>, Vec<u8>) {
    let mut response = response.copy();
    HttpClient::unpack(&mut response);
    let is_name = |name: &str| !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b));
    let lines = response.header_lines();
    let given = lines.iter().filter_map(|line| line.split_once(':')).map(|(name, value)| (name.trim_end(), value.trim()));
    let given = given.filter(|(name, value)| is_name(name) && !value.contains(['\r', '\n', '\0']) && !NOT_GIVEN.iter().any(|not| not.eq_ignore_ascii_case(name)));
    let mut headers: Vec<Value> = given.map(|(name, value)| json!({"name": name, "value": value})).collect();
    // That scripts are switched off holds for the page alone, and not for a frame of another site: this holds for all in it.
    headers.push(json!({"name": "Content-Security-Policy", "value": "sandbox allow-same-origin"}));
    (headers, response.body().to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recorded_answer_is_given_without_what_the_browser_refuses() {
        let head = "HTTP/1.1 200 OK\r\nContent-Type : text/html\r\nX-Powered By: x\r\n folded: y\r\nREFRESH : 0\r\nX-Plain: a:b\r\nno colon\r\n\r\nbody";
        let (headers, body) = written(&HttpMessage::new(head.into()));
        let of = |h: &Value| format!("{}={}", h["name"].as_str().unwrap(), h["value"].as_str().unwrap());
        assert_eq!(headers.iter().map(of).collect::<Vec<_>>(), ["Content-Type=text/html", "X-Plain=a:b", "Content-Security-Policy=sandbox allow-same-origin"]);
        assert_eq!(body, b"body");
    }
}
