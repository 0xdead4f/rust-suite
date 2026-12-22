//! The browser inside the suite: a Chromium that has no window of its own, whose pages the suite draws and the agent and
//! the user work in. All it sends goes through the proxy, and only as far as a [`Gate`] lets it.

mod cdp;
mod gate;
mod keys;
mod page;
mod session;

pub use gate::{Blocked, Gate, Pass};
pub use keys::{Key, Modifiers};
pub use page::{Agent, Choices, Dialog, Doing, Element, Frame, Now, Page, Press, Spot, Text};
pub use session::Session;

use std::collections::HashMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde_json::json;

use self::cdp::{Cdp, Told};
use crate::core::{Debug, HttpMessage, HttpService, Launch, Os, os};
use crate::proxy::browser_flags::{BrowserFlags, user_home};
use crate::proxy::embedded_browser::{BrowserProcess, EmbeddedBrowser, common_flags, delete_quietly, is_snap, os_flags, temp_dir_in, temp_file};
use crate::proxy::proxy_server::ProxyServer;

pub(crate) type Listener = Arc<dyn Fn(&str) + Send + Sync>;

/// The browser while it runs: the channel to it, its process and its profile.
type Running = (Arc<Cdp>, Arc<BrowserProcess>, PathBuf);

/// Nothing listens there: what the browser sends for itself, and not for a page, goes nowhere.
const NOWHERE: i32 = 9;

pub struct Browser {
    me: Weak<Browser>,
    server: Weak<ProxyServer>,
    /// Locked while it starts. The UI must not wait for that.
    running: Mutex<Option<Running>>,
    chats: Mutex<HashMap<String, Arc<Session>>>,
    /// Those of the chats, and of recorded responses, which their views keep.
    all: Mutex<Vec<Weak<Session>>>,
    ids: AtomicU64,
    /// How many pixels a screen has for each of a page, in percent.
    scale: AtomicU32,
    listener: Mutex<Option<Listener>>,
}

impl Browser {
    pub(crate) fn new(server: Weak<ProxyServer>) -> Arc<Browser> {
        Arc::new_cyclic(|me| Browser {
            me: me.clone(),
            server,
            running: Mutex::default(),
            chats: Mutex::default(),
            all: Mutex::default(),
            ids: AtomicU64::new(1),
            scale: AtomicU32::new(200),
            listener: Mutex::default(),
        })
    }

    /// `f` is told, on any thread, the id of each chat whose pages change.
    pub fn listen(&self, f: impl Fn(&str) + Send + Sync + 'static) {
        *self.listener.lock() = Some(Arc::new(f));
    }

    /// Of the screen the pages are shown on. A browser that runs already keeps its own.
    pub fn set_scale(&self, factor: f32) {
        self.scale.store((factor.clamp(0.5, 4.) * 100.) as u32, Ordering::Relaxed);
    }

    /// The pages of the chat `id`, if it has had any.
    pub fn find(&self, id: &str) -> Option<Arc<Session>> {
        self.chats.lock().get(id).cloned()
    }

    pub fn chat(&self, id: &str) -> Arc<Session> {
        let Some(me) = self.me.upgrade() else { unreachable!("it is called on it") };
        let mut chats = self.chats.lock();
        chats.entry(id.into()).or_insert_with(|| self.known(Session::new(&me, id, None))).clone()
    }

    /// The pages opened before there was a chat are those of the chat `id`, which has just begun.
    pub fn begin(&self, id: &str) {
        let mut chats = self.chats.lock();
        if let Some(session) = chats.remove("") {
            session.rename(id);
            chats.insert(id.into(), session);
        }
    }

    /// The chat is gone, and its pages and cookies with it.
    pub fn end(&self, id: &str) {
        let gone = self.chats.lock().remove(id);
        drop(gone);
    }

    pub fn end_all(&self) {
        let gone = std::mem::take(&mut *self.chats.lock());
        drop(gone);
    }

    /// A place to draw `response` as it was recorded from `service`, with nothing sent and no script run.
    pub fn recorded(&self, service: Option<&HttpService>, target: &str, response: &HttpMessage) -> Option<Arc<Session>> {
        let site = service.map_or_else(|| "http://unknown.invalid".into(), HttpService::url);
        // As the browser will write it.
        let url = url::Url::parse(&format!("{site}{}", crate::core::rooted(target))).ok()?;
        let session = Session::new(&self.me.upgrade()?, "", Some((url.into(), response.clone())));
        Some(self.known(session))
    }

    fn known(&self, session: Arc<Session>) -> Arc<Session> {
        let mut all = self.all.lock();
        all.retain(|s| s.strong_count() > 0);
        all.push(Arc::downgrade(&session));
        session
    }

    fn sessions(&self) -> Vec<Arc<Session>> {
        self.all.lock().iter().filter_map(Weak::upgrade).collect()
    }

    /// The channel to the browser, which is started first if it does not run.
    /// ponytail: it then runs until the suite ends; end it after some idle minutes if its memory is ever missed.
    fn running(&self) -> Result<Arc<Cdp>, String> {
        let mut running = self.running.lock();
        if let Some((cdp, ..)) = running.as_ref().filter(|(cdp, ..)| cdp.is_open()) {
            return Ok(cdp.clone());
        }
        let server = self.server.upgrade().ok_or("The proxy is not there.")?;
        let binary = EmbeddedBrowser::find_binary().ok_or(EmbeddedBrowser::NO_BROWSER)?;
        let spki = server.ca().spki_fingerprint().map_err(|e| format!("Could not read the CA fingerprint: {e}"))?;
        let parent = if is_snap(Path::new(&binary)) { user_home().join("snap").join("chromium").join("common") } else { Launch::temp_dir() };
        let could_not = |e: &std::io::Error| format!("The browser could not start: {e}");
        let profile = temp_dir_in(&parent, "rustsuite-pages").map_err(|e| could_not(&e))?;
        let said = temp_file("rustsuite-pages", ".log").map_err(|e| could_not(&e))?;
        let settings = server.settings();
        let mut cmd = common_flags(&binary, &profile, NOWHERE, &spki, settings.get_bool(BrowserFlags::RELAX_KEY, false), settings);
        if Os::MAC || Os::WINDOWS {
            cmd.extend(os_flags(Os::MAC, Os::WINDOWS, false));
        }
        cmd.push(format!("--force-device-scale-factor={}", self.scale.load(Ordering::Relaxed) as f32 / 100.));
        cmd.extend(FLAGS.map(String::from));
        let (weak, folder) = (self.me.clone(), profile.clone());
        let hear = {
            let weak = weak.clone();
            move |cdp: &Arc<Cdp>, told: Told| {
                if let Some(me) = weak.upgrade() {
                    me.hear(cdp, told);
                }
            }
        };
        let closed = move || {
            if let Some(me) = weak.upgrade() {
                me.sessions().iter().for_each(|s| s.lose());
            }
            // It may still be writing there.
            std::thread::sleep(Duration::from_millis(300));
            delete_quietly(&folder);
        };
        let errors = File::create(&said).map(Stdio::from).map_err(|e| could_not(&e))?;
        let started = Cdp::start(&cmd, errors, hear, closed);
        // Every page is caught before it loads anything, also one that another opens.
        let pages = json!([{"type": "page"}]);
        let up = started.as_ref().map_err(could_not).and_then(|(_, cdp)| {
            cdp.call("", "Target.setDiscoverTargets", json!({"discover": true, "filter": pages}))?;
            cdp.call("", "Target.setAutoAttach", json!({"autoAttach": true, "waitForDebuggerOnStart": true, "flatten": true, "filter": pages}))
        });
        let text = std::fs::read(&said).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        let _ = os::remove_file(&said);
        let (process, cdp) = match (started, up) {
            (Ok(started), Ok(_)) => started,
            (started, up) => {
                let why = up.err().unwrap_or_default();
                Debug::log(&format!("the hidden browser did not start: {why} {text}"));
                let Ok((process, _)) = started else {
                    // There is no channel whose end would take the profile away.
                    std::thread::sleep(Duration::from_millis(300));
                    delete_quietly(&profile);
                    return Err(format!("{why} {}", text.lines().next().unwrap_or_default()).trim().into());
                };
                process.destroy();
                return Err(process.exit_value().and_then(|code| EmbeddedBrowser::start_failure(code, Some(&text))).unwrap_or(why));
            }
        };
        *running = Some((cdp.clone(), process, profile));
        Ok(cdp)
    }

    /// On the thread that reads what the browser says: nothing here may wait for an answer of it.
    fn hear(&self, cdp: &Arc<Cdp>, mut told: Told) {
        let text = |name: &str| told.params[name].as_str().unwrap_or_default().to_string();
        let info = |name: &str| told.params["targetInfo"][name].as_str().unwrap_or_default().to_string();
        match told.name.as_str() {
            "Target.attachedToTarget" => {
                let context = info("browserContextId");
                if let Some(session) = self.sessions().iter().find(|s| s.is_at(&context) && s.takes_pages()) {
                    let opener = Some(info("openerId")).filter(|o| !o.is_empty());
                    session.attached(self.ids.fetch_add(1, Ordering::Relaxed), &info("targetId"), &text("sessionId"), opener.as_deref(), cdp);
                } else if told.params["waitingForDebugger"] == true {
                    cdp.send("", "Target.closeTarget", json!({"targetId": info("targetId")}));
                }
            }
            "Target.targetInfoChanged" => {
                if let Some(page) = self.of(|p| p.target == info("targetId")) {
                    // In a page that was opened by another, what the page itself says of this may come too early to be heard.
                    page.change(|n| {
                        if info("url") != n.url && !info("url").is_empty() {
                            (n.url, n.title) = (info("url"), String::new());
                        }
                    });
                }
            }
            "Target.targetDestroyed" => self.sessions().iter().for_each(|s| s.detached(&text("targetId"))),
            "Target.targetCrashed" => {
                if let Some(page) = self.of(|p| p.target == text("targetId")) {
                    page.lose();
                }
            }
            _ if !told.session.is_empty() => {
                if let Some(page) = self.of(|p| p.session == told.session) {
                    page.hear(&told.name, &mut told.params);
                }
            }
            _ => {}
        }
    }

    fn of(&self, is_it: impl Fn(&Page) -> bool) -> Option<Arc<Page>> {
        self.sessions().iter().find_map(|s| s.pages().into_iter().find(|p| is_it(p)))
    }

    /// The suite closes. Waits a moment for the browser to go, so that its profile goes too.
    pub fn close(&self) {
        self.end_all();
        let Some((_, process, profile)) = self.running.lock().take() else { return };
        process.destroy();
        let began = Instant::now();
        while process.is_alive() && began.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(20));
        }
        // Its helpers outlive it by a moment, and still write there.
        while profile.exists() && began.elapsed() < Duration::from_secs(3) {
            delete_quietly(&profile);
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

const FLAGS: [&str; 12] = [
    "--headless=new",
    "--window-size=1280,800",
    "--disable-extensions",
    "--disable-component-extensions-with-background-pages",
    // Its pages are always behind something, and are to be drawn all the same.
    "--disable-backgrounding-occluded-windows",
    "--disable-renderer-backgrounding",
    "--disable-background-timer-throttling",
    "--mute-audio",
    // A call between browsers would go past the proxy, and past the scope.
    "--force-webrtc-ip-handling-policy=disable_non_proxied_udp",
    "--webrtc-ip-handling-policy=disable_non_proxied_udp",
    "--dns-prefetch-disable",
    "about:blank",
];

#[cfg(test)]
mod tests;
