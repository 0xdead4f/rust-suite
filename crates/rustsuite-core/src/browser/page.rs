//! One page of the hidden browser: what it shows, and what the user and the agent do in it.

use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use base64::prelude::{BASE64_STANDARD, Engine as _};
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::{Value, json};

use super::cdp::Cdp;
use super::keys::{Key, Modifiers};
use super::session::Session;

const SCRIPT: &str = include_str!("page.js");
/// The world the script runs in, apart from the page's own.
const WORLD: &str = "rustsuite";
const LOST: &str = "The page has stopped. Open it again.";
const DIALOG: &str = "The page shows a message and waits for an answer to it. Answer it first.";
const TAKEN: &str = "The user has just taken the page over, so this was not done. Read the page: that waits until they give it back.";
/// In a page's text, in place of a frame whose address the reader may not see.
const NOT_SHOWN: &str = "(not in scope, so not shown here)";
/// How long the user sees where the agent is about to act.
const POINTING: Duration = Duration::from_millis(350);

/// In the page's own measure, from the top left of what is shown of it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
pub struct Spot {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// A message the page shows and waits for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dialog {
    /// `alert`, `confirm` or `prompt`.
    pub kind: String,
    pub text: String,
    /// What a prompt has in its field.
    pub given: String,
}

/// The choices of a list the user has opened.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Choices {
    pub options: Vec<Choice>,
    pub selected: i64,
    #[serde(flatten)]
    pub at: Spot,
    #[serde(skip)]
    world: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Choice {
    pub label: String,
    pub off: bool,
}

/// Who has a page: the agent of a chat, or a subagent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Agent {
    /// The chat it works in, its own if it is a subagent's.
    pub chat: String,
    /// The name of the subagent.
    pub name: Option<String>,
}

/// What the agent does in the page, or asks to.
#[derive(Clone, Debug, PartialEq)]
pub struct Doing {
    pub text: String,
    pub spot: Option<Spot>,
    /// It waits for the user to allow it.
    pub asks: bool,
}

/// A page as it is now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Now {
    pub url: String,
    pub title: String,
    pub loading: bool,
    /// The address on its way that the user or the agent asked for.
    pub going: String,
    /// The one the page itself goes to. It is not to pass for where the page is: it may never get there.
    pub(super) led: String,
    /// Why it did not load.
    pub failed: Option<String>,
    pub back: bool,
    pub forward: bool,
    pub dialog: Option<Dialog>,
    pub choices: Option<Arc<Choices>>,
    /// The page wants a file of the user's; the number is the browser's for the field.
    pub wants_file: Option<i64>,
    /// As CSS names it.
    pub cursor: String,
    /// What the page did that has no other place to show, such as a download that was not taken.
    pub note: Option<String>,
    /// The page, or the browser with it, came to an end.
    pub lost: bool,
    /// Whose page it is; none for one of the user's.
    pub agent: Option<Agent>,
    /// The user opened it, though they may have given it to the agent since.
    pub by_user: bool,
    /// The user has it: the agent waits.
    pub taken: bool,
    /// Why the agent handed it over.
    pub asked: Option<String>,
    /// The user did not do what the agent asked for.
    pub skipped: bool,
    pub doing: Option<Doing>,
}

impl Now {
    /// It is where it was going to, or stays where it is.
    fn arrives(&mut self) {
        self.going.clear();
        self.led.clear();
    }
}

/// A picture of the page.
pub struct Frame {
    pub jpeg: Vec<u8>,
    /// In the page's own measure.
    pub width: f32,
    pub height: f32,
    /// Those the browser waits to hear of: it sends no more than two ahead.
    due: Vec<i64>,
}

#[derive(Default)]
struct Look {
    size: (u32, u32),
    casting: bool,
    frame: Option<Frame>,
    /// Whether the browser is still busy with a move of the mouse, and the one to follow it.
    moving: bool,
    next_move: Option<Value>,
}

/// An element as the script describes it.
#[derive(Clone, Debug, Deserialize)]
pub struct Element {
    pub kind: String,
    pub label: String,
    #[serde(default)]
    disabled: bool,
    /// What lies over it.
    #[serde(default)]
    over: String,
    #[serde(flatten)]
    pub at: Spot,
    /// Of the page or the frame it stands in.
    pub url: String,
}

impl Element {
    pub fn name(&self) -> String {
        format!("{} “{}”", self.kind, self.label)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Down,
    Up,
}

/// A page as text.
#[derive(Clone, Debug)]
pub struct Text {
    pub title: String,
    pub url: String,
    pub text: String,
}

/// A page as the script reads it.
#[derive(Deserialize)]
struct Read {
    title: String,
    /// The address of the page, and of each frame in it that has one of its own.
    urls: Vec<String>,
    /// Each with the number of its address.
    lines: Vec<(usize, String)>,
    next: u64,
}

pub struct Page {
    pub id: u64,
    /// The page that opened this one by itself.
    pub opener: Option<u64>,
    pub(super) target: String,
    pub(super) session: String,
    pub(super) cdp: Arc<Cdp>,
    pub(super) chat: Weak<Session>,
    now: Mutex<Now>,
    look: Mutex<Look>,
    /// The number of the next element: no two of the page's documents share one, so that an old number finds nothing.
    next: Mutex<u64>,
}

impl Page {
    pub(super) fn new(id: u64, opener: Option<u64>, target: &str, session: &str, cdp: &Arc<Cdp>, chat: &Weak<Session>, now: Now) -> Arc<Page> {
        let look = Look { size: (1280, 800), ..Look::default() };
        Arc::new(Page {
            id,
            opener,
            target: target.into(),
            session: session.into(),
            cdp: cdp.clone(),
            chat: chat.clone(),
            now: Mutex::new(now),
            look: Mutex::new(look),
            next: Mutex::new(1),
        })
    }

    /// What every page is set up with before it loads anything. Nothing here waits: it runs where the browser is heard.
    pub(super) fn set_up(&self, scripts: bool) {
        self.send("Page.enable", json!({}));
        self.send("Runtime.enable", json!({}));
        if scripts {
            self.send("Runtime.addBinding", json!({"name": "rsTell", "executionContextName": WORLD}));
            self.send("Page.addScriptToEvaluateOnNewDocument", json!({"source": SCRIPT, "worldName": WORLD, "runImmediately": true}));
            self.send("Page.setInterceptFileChooserDialog", json!({"enabled": true}));
        } else {
            self.send("Fetch.enable", json!({"patterns": [{"urlPattern": "*"}]}));
        }
        // It behaves as the window in front, whichever that is.
        self.send("Emulation.setFocusEmulationEnabled", json!({"enabled": true}));
        self.measure(self.look.lock().size);
        self.send("Runtime.runIfWaitingForDebugger", json!({}));
        if !scripts {
            // Only now: a page that still waits crashes over it.
            self.send("Emulation.setScriptExecutionDisabled", json!({"value": true}));
        }
    }

    pub(super) fn send(&self, method: &str, params: Value) {
        self.cdp.send(&self.session, method, params);
    }

    pub(super) fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        self.cdp.call(&self.session, method, params)
    }

    pub fn now(&self) -> Now {
        self.now.lock().clone()
    }

    pub(super) fn with<T>(&self, read: impl FnOnce(&Now) -> T) -> T {
        read(&self.now.lock())
    }

    pub(super) fn change(&self, change: impl FnOnce(&mut Now)) {
        let changed = {
            let mut now = self.now.lock();
            let before = now.clone();
            change(&mut now);
            *now != before
        };
        if changed {
            self.tell();
        }
    }

    fn tell(&self) {
        if let Some(chat) = self.chat.upgrade() {
            chat.tell();
        }
    }

    // What the browser says of it.

    pub(super) fn hear(self: &Arc<Self>, name: &str, params: &mut Value) {
        let of_top = || params["frameId"].as_str() == Some(&self.target);
        match name {
            "Page.screencastFrame" => {
                let Some(due) = params["sessionId"].as_i64() else { return };
                let jpeg = params["data"].as_str().and_then(|data| BASE64_STANDARD.decode(data).ok()).unwrap_or_default();
                let of = |name: &str| params["metadata"][name].as_f64().unwrap_or(0.) as f32;
                {
                    let mut look = self.look.lock();
                    let mut all = look.frame.take().map(|f| f.due).unwrap_or_default();
                    all.push(due);
                    look.frame = Some(Frame { jpeg, width: of("deviceWidth"), height: of("deviceHeight"), due: all });
                }
                self.tell();
            }
            "Page.frameStartedLoading" if of_top() => self.change(|n| n.loading = true),
            "Page.frameStoppedLoading" if of_top() => {
                self.change(|n| {
                    n.loading = false;
                    n.led.clear();
                });
                self.look_back();
            }
            "Page.frameStartedNavigating" if of_top() => {
                let to = params["url"].as_str().unwrap_or_default().to_string();
                self.change(|n| n.led = to);
            }
            "Page.frameNavigated" if params["frame"]["parentId"].is_null() => {
                // What the browser shows in place of a page that could not be loaded has this address too.
                let missed = params["frame"]["unreachableUrl"].as_str().filter(|url| !url.is_empty());
                let url = missed.or(params["frame"]["url"].as_str()).unwrap_or_default().to_string();
                self.change(|n| {
                    (n.url, n.choices, n.wants_file, n.note) = (url, None, None, None);
                    // Why may be known already, or is told in a moment.
                    n.failed = missed.map(|_| n.failed.take().unwrap_or_else(|| "The site could not be reached.".into()));
                    n.arrives();
                });
                self.look_back();
            }
            "Page.navigatedWithinDocument" if of_top() => {
                let url = params["url"].as_str().unwrap_or_default().to_string();
                self.change(|n| {
                    n.url = url;
                    n.arrives();
                });
                self.look_back();
            }
            "Page.domContentEventFired" => self.look_back(),
            "Page.loadEventFired" => {
                if let Some(chat) = self.chat.upgrade() {
                    chat.keep_cookies();
                }
            }
            "Page.javascriptDialogOpening" => {
                let of = |name: &str| params[name].as_str().unwrap_or_default().to_string();
                // Whoever leaves the page has made up their mind.
                if of("type") == "beforeunload" {
                    return self.send("Page.handleJavaScriptDialog", json!({"accept": true}));
                }
                self.change(|n| n.dialog = Some(Dialog { kind: of("type"), text: of("message"), given: of("defaultPrompt") }));
            }
            "Page.javascriptDialogClosed" => self.change(|n| n.dialog = None),
            "Page.fileChooserOpened" => {
                let node = params["backendNodeId"].as_i64();
                self.change(|n| n.wants_file = node);
            }
            "Page.downloadWillBegin" => {
                let name = params["suggestedFilename"].as_str().unwrap_or("The file").to_string();
                self.change(|n| n.note = Some(format!("{name} was not saved. Its response is in HTTP history.")));
            }
            "Runtime.bindingCalled" => {
                let Some(mut said) = params["payload"].as_str().and_then(|text| serde_json::from_str::<Value>(text).ok()) else { return };
                if let Some(title) = said["title"].as_str() {
                    self.change(|n| n.title = title.into());
                } else if let Some(cursor) = said["cursor"].as_str() {
                    self.change(|n| n.cursor = cursor.into());
                } else if let Ok(mut choices) = serde_json::from_value::<Choices>(said["list"].take()) {
                    choices.world = params["executionContextId"].as_i64().unwrap_or_default();
                    self.change(|n| n.choices = Some(Arc::new(choices)));
                }
            }
            "Inspector.targetCrashed" => self.lose(),
            "Fetch.requestPaused" => {
                if let Some(chat) = self.chat.upgrade() {
                    chat.give_recorded(self, params);
                }
            }
            _ => {}
        }
    }

    /// What it is called, and whether there is a page to go back to, or forward.
    fn look_back(self: &Arc<Self>) {
        let me = self.clone();
        self.cdp.then(&self.session, "Page.getNavigationHistory", json!({}), move |answer| {
            let Ok(history) = answer else { return };
            let title = history["entries"][history["currentIndex"].as_u64().unwrap_or(0) as usize]["title"].as_str().unwrap_or_default();
            me.change(|n| (n.title, (n.back, n.forward)) = (title.into(), ways(&history)));
        });
    }

    /// Whether there is a page to go back to, or forward: asked of the browser, as nothing is heard of what a frame goes to.
    pub fn can_step(&self, back: bool) -> Result<bool, String> {
        let (behind, ahead) = ways(&self.call("Page.getNavigationHistory", json!({}))?);
        Ok(if back { behind } else { ahead })
    }

    pub(super) fn lose(&self) {
        self.look.lock().casting = false;
        self.change(|n| (n.lost, n.loading, n.dialog, n.choices, n.doing) = (true, false, None, None, None));
    }

    // What the user sees.

    /// Have pictures of it made, at this size in its own measure.
    pub fn show(self: &Arc<Self>, width: u32, height: u32) {
        let size = (width.clamp(50, 8000), height.clamp(50, 8000));
        let (resized, starts) = {
            let mut look = self.look.lock();
            let resized = look.size != size;
            look.size = size;
            (resized, !std::mem::replace(&mut look.casting, true))
        };
        if self.with(|n| n.lost) {
            return;
        }
        if resized {
            self.measure(size);
        }
        if starts {
            self.send("Page.bringToFront", json!({}));
            let me = self.clone();
            let how = json!({"format": "jpeg", "quality": 88, "maxWidth": 16000, "maxHeight": 16000});
            self.cdp.then(&self.session, "Page.startScreencast", how, move |answer| {
                // It is not ready yet: whoever looks at it asks again.
                if answer.is_err() {
                    me.look.lock().casting = false;
                    me.tell();
                }
            });
        }
    }

    pub fn hide(&self) {
        let mut look = self.look.lock();
        look.frame = None;
        if std::mem::replace(&mut look.casting, false) {
            self.send("Page.stopScreencast", json!({}));
        }
    }

    fn measure(&self, (width, height): (u32, u32)) {
        self.send("Emulation.setDeviceMetricsOverride", json!({"width": width, "height": height, "deviceScaleFactor": 0, "mobile": false}));
    }

    /// The latest picture, once. The next ones come only after it is taken.
    pub fn frame(&self) -> Option<Frame> {
        let mut frame = self.look.lock().frame.take()?;
        for due in frame.due.drain(..) {
            self.send("Page.screencastFrameAck", json!({"sessionId": due}));
        }
        Some(frame).filter(|f| !f.jpeg.is_empty())
    }

    /// The whole of what is shown, as a PNG file.
    pub fn screenshot(&self) -> Result<Vec<u8>, String> {
        let shot = self.call("Page.captureScreenshot", json!({"format": "png"}))?;
        BASE64_STANDARD.decode(shot["data"].as_str().unwrap_or_default()).map_err(|e| e.to_string())
    }

    // Where it goes.

    pub fn go(self: &Arc<Self>, url: &str) {
        self.change(|n| (n.going, n.loading, n.failed) = (url.into(), true, None));
        let (me, to) = (self.clone(), url.to_string());
        self.cdp.then(&self.session, "Page.navigate", json!({"url": url}), move |answer| {
            let why = match &answer {
                Ok(done) => done["errorText"].as_str().unwrap_or_default(),
                Err(why) => why,
            };
            if why.is_empty() {
                return;
            }
            // Nothing came to be shown, such as for a download.
            let failed = Some(why.trim_start_matches("net::").to_string()).filter(|w| w != "ERR_ABORTED");
            me.change(|n| {
                // Else another page was asked for before this one came.
                if n.going.is_empty() || n.going == to {
                    if failed.is_none() {
                        n.arrives();
                    }
                    (n.loading, n.failed) = (false, failed);
                }
            });
        });
    }

    pub fn reload(&self) {
        self.change(|n| n.failed = None);
        self.send("Page.reload", json!({"ignoreCache": true}));
    }

    pub fn stop(&self) {
        self.send("Page.stopLoading", json!({}));
        self.change(|n| {
            n.loading = false;
            n.arrives();
        });
    }

    /// One page back, or forward.
    pub fn step(self: &Arc<Self>, back: bool) {
        let me = self.clone();
        self.cdp.then(&self.session, "Page.getNavigationHistory", json!({}), move |answer| {
            let Ok(history) = answer else { return };
            let at = history["currentIndex"].as_i64().unwrap_or(0) + if back { -1 } else { 1 };
            if let Some(entry) = usize::try_from(at).ok().and_then(|at| history["entries"].get(at)) {
                me.send("Page.navigateToHistoryEntry", json!({"entryId": entry["id"]}));
            }
        });
    }

    // What is done in it.

    pub fn press(&self, press: Press, x: f64, y: f64, button: &str, clicks: usize, held: Modifiers) {
        let kind = if press == Press::Down { "mousePressed" } else { "mouseReleased" };
        // The list the button was pressed for stays when it is released.
        if press == Press::Down {
            self.change(|n| n.choices = None);
        }
        self.send("Input.dispatchMouseEvent", json!({"type": kind, "x": x, "y": y, "button": button, "clickCount": clicks, "modifiers": held.bits()}));
    }

    /// Moves come faster than a busy page takes them: only the last of those that wait is sent.
    pub fn hover(self: &Arc<Self>, x: f64, y: f64, button: &str, held: Modifiers) {
        let buttons = match button {
            "left" => 1,
            "right" => 2,
            _ => 0,
        };
        let event = json!({"type": "mouseMoved", "x": x, "y": y, "button": button, "buttons": buttons, "modifiers": held.bits()});
        {
            let mut look = self.look.lock();
            if look.moving {
                look.next_move = Some(event);
                return;
            }
            look.moving = true;
        }
        self.move_on(event);
    }

    fn move_on(self: &Arc<Self>, event: Value) {
        let me = self.clone();
        self.cdp.then(&self.session, "Input.dispatchMouseEvent", event, move |_| {
            let next = {
                let mut look = me.look.lock();
                look.moving = look.next_move.is_some();
                look.next_move.take()
            };
            if let Some(next) = next {
                me.move_on(next);
            }
        });
    }

    pub fn wheel(&self, x: f64, y: f64, dx: f64, dy: f64, held: Modifiers) {
        self.change(|n| n.choices = None);
        self.send("Input.dispatchMouseEvent", json!({"type": "mouseWheel", "x": x, "y": y, "deltaX": dx, "deltaY": dy, "modifiers": held.bits()}));
    }

    pub fn key(&self, press: Press, key: &Key, held: Modifiers) {
        // With one of these held a key types nothing.
        let text = if held.meta || held.control { "" } else { &key.text };
        let kind = match press {
            Press::Up => "keyUp",
            Press::Down if text.is_empty() => "rawKeyDown",
            Press::Down => "keyDown",
        };
        let mut event = json!({"type": kind, "key": key.key, "code": key.code, "windowsVirtualKeyCode": key.number, "modifiers": held.bits()});
        if press == Press::Down {
            if !text.is_empty() {
                event["text"] = text.into();
            }
            if let Some(command) = key.editing(held) {
                event["commands"] = json!([command]);
            }
        }
        self.send("Input.dispatchKeyEvent", event);
    }

    /// Put `text` where the page's own cursor is.
    pub fn insert(&self, text: &str) {
        self.send("Input.insertText", json!({"text": text}));
    }

    /// Choose from the list the user has opened, or close it.
    pub fn choose(&self, at: Option<usize>) {
        let Some(choices) = self.now.lock().choices.take() else { return };
        if let Some(at) = at {
            self.send("Runtime.evaluate", json!({"expression": format!("rs.pick({at})"), "contextId": choices.world, "userGesture": true}));
        }
        self.tell();
    }

    pub fn answer_dialog(&self, accept: bool, text: Option<&str>) {
        let mut how = json!({"accept": accept});
        if let Some(text) = text {
            how["promptText"] = text.into();
        }
        self.send("Page.handleJavaScriptDialog", how);
        self.change(|n| n.dialog = None);
    }

    /// Give the page the file it wants, or none.
    pub fn give_file(&self, path: Option<&std::path::Path>) {
        let Some(node) = self.now.lock().wants_file.take() else { return };
        if let Some(path) = path {
            self.send("DOM.setFileInputFiles", json!({"files": [path], "backendNodeId": node}));
        }
        self.tell();
    }

    pub fn selected(&self) -> Result<String, String> {
        Ok(self.eval("rs.selected()")?.as_str().unwrap_or_default().to_string())
    }

    /// Why nothing can be asked of it now.
    fn hindered(&self) -> Option<&'static str> {
        self.with(|n| if n.lost { Some(LOST) } else { n.dialog.as_ref().map(|_| DIALOG) })
    }

    /// Run a call of the script and wait for what it gives. A message of the page that comes up over it ends the wait.
    fn eval(&self, call: &str) -> Result<Value, String> {
        let ask = |method: &str, params: Value| match self.hindered() {
            Some(why) => Err(why.to_string()),
            None => self.cdp.call_unless(&self.session, method, params, || self.hindered().is_some()).map_err(|why| self.hindered().map_or(why, str::to_string)),
        };
        let world = ask("Page.createIsolatedWorld", json!({"frameId": self.target, "worldName": WORLD}))?;
        // The script comes along: a document may have had no chance to run it yet.
        let code = format!("{SCRIPT}\n{call}");
        let mut answer = ask("Runtime.evaluate", json!({"expression": code, "contextId": world["executionContextId"], "returnByValue": true, "userGesture": true}))?;
        if let Some(why) = answer.get("exceptionDetails") {
            return Err(format!("The page could not be read: {}", why["exception"]["description"].as_str().unwrap_or("an error in it")));
        }
        Ok(answer["result"]["value"].take())
    }

    // What the agent does in it.

    pub fn read(&self) -> Result<Text, String> {
        self.read_where(|_| true)
    }

    /// As [`read`](Self::read), but only with those frames in it whose address it `lets`.
    pub fn read_where(&self, lets: impl Fn(&str) -> bool) -> Result<Text, String> {
        let mut next = self.next.lock();
        let read: Read = serde_json::from_value(self.eval(&format!("rs.read({next})"))?).map_err(|e| e.to_string())?;
        *next = read.next;
        let shown: Vec<bool> = read.urls.iter().enumerate().map(|(i, url)| i == 0 || lets(url)).collect();
        let mut lines: Vec<&str> = read.lines.iter().map(|(of, line)| if shown.get(*of) == Some(&true) { line.as_str() } else { NOT_SHOWN }).collect();
        lines.dedup_by(|a, b| a == b && *a == NOT_SHOWN);
        Ok(Text { title: read.title, url: read.urls.first().cloned().unwrap_or_default(), text: lines.join("\n") })
    }

    pub fn element(&self, n: u64) -> Result<Element, String> {
        serde_json::from_value(self.eval(&format!("rs.what({n})"))?).map_err(|_| gone(n))
    }

    /// Show the user what the agent does here, or asks to do.
    pub fn point(&self, doing: Option<Doing>) {
        self.change(|n| n.doing = doing);
    }

    fn aim(&self, n: u64, verb: &str) -> Result<Element, String> {
        let look = || -> Result<Element, String> { serde_json::from_value(self.eval(&format!("rs.aim({n})"))?).map_err(|_| gone(n)) };
        let el = look()?;
        self.point(Some(Doing { text: format!("{verb} {}", el.name()), spot: Some(el.at), asks: false }));
        std::thread::sleep(POINTING);
        if self.with(|n| n.taken) {
            return Err(TAKEN.into());
        }
        // The page has gone on meanwhile: it may be elsewhere now, or something else.
        let now = look()?;
        if now.name() != el.name() {
            return Err(format!("The {} has just become the {}. Read the page again.", el.name(), now.name()));
        }
        Ok(now)
    }

    pub fn click(self: &Arc<Self>, n: u64) -> Result<(), String> {
        let el = self.aim(n, "Click")?;
        if el.disabled {
            return Err(format!("The {} is disabled.", el.name()));
        }
        if el.at.w < 1. || el.at.h < 1. {
            return self.eval(&format!("rs.press({n})")).map(drop).or_else(message_is_fine);
        }
        if !el.over.is_empty() {
            return Err(format!("“{}” lies over the {}. Use or close that first.", el.over, el.name()));
        }
        let (x, y, none) = (el.at.x + el.at.w / 2., el.at.y + el.at.h / 2., Modifiers::default());
        // None of these is waited for: a message of the page holds back the answer until it is closed.
        self.hover(x, y, "none", none);
        self.press(Press::Down, x, y, "left", 1, none);
        self.press(Press::Up, x, y, "left", 1, none);
        Ok(())
    }

    /// By most of what is shown.
    pub fn scroll(&self, down: bool) {
        let (w, h) = self.look.lock().size;
        let by = f64::from(h) * if down { 0.8 } else { -0.8 };
        self.wheel(f64::from(w) / 2., f64::from(h) / 2., 0., by, Modifiers::default());
    }

    /// Put `text` in a field in place of what is there.
    pub fn fill(&self, n: u64, text: &str) -> Result<(), String> {
        self.aim(n, "Fill in")?;
        match self.eval(&format!("rs.fill({n}, {})", json!(text)))?.as_str() {
            Some("done") => Ok(()),
            Some("ready") if text.is_empty() => {
                self.strike("Backspace");
                Ok(())
            }
            Some("ready") => {
                self.insert(text);
                Ok(())
            }
            other => Err(cannot(n, other)),
        }
    }

    fn strike(&self, name: &str) {
        if let Some(key) = Key::named(name, None) {
            self.key(Press::Down, &key, Modifiers::default());
            self.key(Press::Up, &key, Modifiers::default());
        }
    }

    /// Choose from a list by what the choice says.
    pub fn select(&self, n: u64, option: &str) -> Result<(), String> {
        self.aim(n, "Choose from")?;
        match self.eval(&format!("rs.choose({n}, {})", json!(option))) {
            Ok(done) if done == "done" => Ok(()),
            Ok(other) => Err(cannot(n, other.as_str())),
            Err(why) => message_is_fine(why),
        }
    }

    /// Wait until it has loaded and is quiet, for some seconds at most; false when it is still at it.
    pub fn settle(&self, stopped: &dyn Fn() -> bool) -> bool {
        const TICK: Duration = Duration::from_millis(50);
        let (began, mut quiet, mut loaded) = (Instant::now(), Duration::ZERO, None);
        // What was done takes a moment to show.
        std::thread::sleep(TICK * 2);
        loop {
            let (loading, over) = self.with(|n| (n.loading, n.lost || n.dialog.is_some()));
            if over || stopped() {
                return true;
            }
            let busy = loading || self.chat.upgrade().is_some_and(|chat| chat.under_way() > 0);
            quiet = if busy { Duration::ZERO } else { quiet + TICK };
            if !loading {
                // Some pages never stop asking for more.
                let since = *loaded.get_or_insert_with(Instant::now);
                if quiet >= TICK * 8 || since.elapsed() > Duration::from_secs(4) {
                    return true;
                }
            } else {
                loaded = None;
                if began.elapsed() > Duration::from_secs(25) {
                    return false;
                }
            }
            std::thread::sleep(TICK);
        }
    }

    // Whose turn it is.

    /// The user takes the page over; `asked` is who wants them to, and why.
    pub fn take(&self, asked: Option<(&Agent, &str)>) {
        self.change(|n| {
            (n.taken, n.asked, n.skipped) = (true, asked.map(|(_, why)| why.to_string()), false);
            // One of the user's becomes the agent's by that: it waits for it.
            n.agent = n.agent.take().or_else(|| asked.map(|(agent, _)| agent.clone()));
        });
    }

    /// It is one that `agent` has opened, whosever page it did that from.
    pub fn give_to(&self, agent: &Agent) {
        self.change(|n| (n.agent, n.by_user) = (Some(agent.clone()), false));
    }

    /// The agent may go on, or has it for the first time.
    pub fn hand_back(&self, skipped: bool) {
        let chat = self.chat.upgrade();
        self.change(|n| {
            (n.taken, n.asked, n.skipped, n.choices) = (false, None, skipped, None);
            if let Some(chat) = &chat {
                n.agent.get_or_insert_with(|| Agent { chat: chat.id(), name: None });
            }
        });
        // The user may have done what they were asked for in a page that the one handed over has opened.
        if let Some(asked) = self.opener.and_then(|id| chat?.page(id)).filter(|p| p.with(|n| n.asked.is_some())) {
            asked.hand_back(skipped);
        }
    }

    /// Wait for the user to hand it back; false when they stopped the agent or closed the page.
    pub fn wait_for_turn(&self, stopped: &dyn Fn() -> bool) -> bool {
        while self.with(|n| n.taken) {
            if stopped() || self.chat.upgrade().is_none_or(|chat| chat.page(self.id).is_none()) {
                return false;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        true
    }
}

/// Whether a history has something before the page it is at, and after it.
fn ways(history: &Value) -> (bool, bool) {
    let (at, all) = (history["currentIndex"].as_u64().unwrap_or(0) as usize, history["entries"].as_array().map_or(0, Vec::len));
    // The empty page it began with is none to go back to.
    let first = history["entries"][0]["url"].as_str() == Some("about:blank");
    (at > usize::from(first), at + 1 < all)
}

/// What was done brought up a message of the page, which is told of with the page.
fn message_is_fine(why: String) -> Result<(), String> {
    if why == DIALOG { Ok(()) } else { Err(why) }
}

fn gone(n: u64) -> String {
    format!("There is no element {n} in the page any more. Read the page again.")
}

fn cannot(n: u64, why: Option<&str>) -> String {
    match why {
        Some("locked") => format!("Element {n} cannot be changed."),
        Some("refused") => format!("Element {n} does not take that value."),
        Some("untypable") => format!("Element {n} is not a field for that."),
        _ => gone(n),
    }
}
