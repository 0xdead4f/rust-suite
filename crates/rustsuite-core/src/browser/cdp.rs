//! The control channel of the hidden browser: the DevTools protocol over the browser's two pipes, or on Windows, which has
//! no pipes a shell could hand over, over its loopback debugging socket.

use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde_json::{Value, json};
use tungstenite::protocol::{Role, WebSocket};

use crate::core::{Debug, Os};
use crate::proxy::embedded_browser::{BrowserProcess, can_execute};

const CLOSED: &str = "The browser has closed.";
const SLOW: &str = "The browser did not answer in time.";
const PATIENCE: Duration = Duration::from_secs(20);

type Answer = Box<dyn FnOnce(Result<Value, String>) + Send>;

/// Something the browser tells of itself.
pub(super) struct Told {
    pub name: String,
    pub params: Value,
    /// The page it is about; empty when it is about the browser.
    pub session: String,
}

pub(super) struct Cdp {
    out: Sender<String>,
    ids: AtomicI64,
    /// None once the browser has closed.
    waiting: Mutex<Option<HashMap<i64, Answer>>>,
}

/// Reads the next message; none when the browser has closed.
type Read = Box<dyn FnMut() -> Option<String> + Send>;
type Write_ = Box<dyn FnMut(&str) -> io::Result<()> + Send>;

impl Cdp {
    /// Start `cmd` with a channel to it. `hear` is told what happens there, on one thread, which must not wait for an
    /// answer ([`call`](Self::call)); `closed` comes after the last of it.
    pub fn start(
        cmd: &[String],
        errors: Stdio,
        hear: impl Fn(&Arc<Cdp>, Told) + Send + 'static,
        closed: impl FnOnce() + Send + 'static,
    ) -> io::Result<(Arc<BrowserProcess>, Arc<Cdp>)> {
        if Os::WINDOWS { Self::by_socket(cmd, errors, hear, closed) } else { Self::by_pipes(cmd, errors, hear, closed) }
    }

    /// The browser ends when its pipes close, so it does not outlive the suite.
    fn by_pipes(
        cmd: &[String],
        errors: Stdio,
        hear: impl Fn(&Arc<Cdp>, Told) + Send + 'static,
        closed: impl FnOnce() + Send + 'static,
    ) -> io::Result<(Arc<BrowserProcess>, Arc<Cdp>)> {
        if !can_execute(Path::new("/bin/sh")) {
            return Err(io::Error::other("there is no /bin/sh"));
        }
        let mut sh = Command::new("/bin/sh");
        // It reads its orders from descriptor 3 and answers on 4.
        sh.args(["-c", "exec \"$@\" 3<&0 4>&1 </dev/null >/dev/null", "sh", &cmd[0], "--remote-debugging-pipe"]).args(&cmd[1..]);
        let process = BrowserProcess::spawn_with(sh.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(errors))?;
        let (mut to, from) = process.streams().ok_or_else(|| io::Error::other("no pipes"))?;
        let mut from = BufReader::with_capacity(1 << 20, from);
        let read = move || {
            let mut buf = Vec::new();
            from.read_until(0, &mut buf).ok()?;
            buf.pop().filter(|b| *b == 0).map(|_| String::from_utf8_lossy(&buf).into_owned())
        };
        let write = move |text: &str| {
            to.write_all(text.as_bytes())?;
            to.write_all(&[0])?;
            to.flush()
        };
        let cdp = Self::run(Box::new(read), Box::new(write), hear, closed)?;
        Ok((process, cdp))
    }

    /// Any local process that finds the port can drive the browser while it runs, as with the one in a window of its own.
    fn by_socket(
        cmd: &[String],
        errors: Stdio,
        hear: impl Fn(&Arc<Cdp>, Told) + Send + 'static,
        closed: impl FnOnce() + Send + 'static,
    ) -> io::Result<(Arc<BrowserProcess>, Arc<Cdp>)> {
        let profile = cmd.iter().find_map(|a| a.strip_prefix("--user-data-dir=")).ok_or_else(|| io::Error::other("no profile folder"))?;
        let process = BrowserProcess::spawn(Command::new(&cmd[0]).arg("--remote-debugging-port=0").args(&cmd[1..]).stdout(Stdio::null()).stderr(errors))?;
        let connected = connect(&process, &Path::new(profile).join("DevToolsActivePort")).inspect_err(|_| process.destroy());
        let mut from = connected?;
        // Each end has the socket to itself: the browser sends nothing that the reading end would have to answer.
        let mut to = WebSocket::from_raw_socket(from.get_ref().try_clone()?, Role::Client, None);
        let read = move || loop {
            match from.read() {
                Ok(tungstenite::Message::Text(t)) => return Some(t.as_str().to_string()),
                Ok(tungstenite::Message::Close(_)) | Err(_) => return None,
                Ok(_) => {}
            }
        };
        let write = move |text: &str| to.send(tungstenite::Message::text(text)).map_err(io::Error::other);
        let cdp = Self::run(Box::new(read), Box::new(write), hear, closed)?;
        Ok((process, cdp))
    }

    fn run(mut read: Read, mut write: Write_, hear: impl Fn(&Arc<Cdp>, Told) + Send + 'static, closed: impl FnOnce() + Send + 'static) -> io::Result<Arc<Cdp>> {
        let (out, orders) = mpsc::channel::<String>();
        let cdp = Arc::new(Cdp { out, ids: AtomicI64::new(1), waiting: Mutex::new(Some(HashMap::new())) });
        // Its own thread: whoever gives an order never waits for the browser to take it. It ends with the channel.
        std::thread::Builder::new().name("browser-out".into()).spawn(move || {
            while let Ok(text) = orders.recv()
                && write(&text).is_ok()
            {}
        })?;
        let weak: Weak<Cdp> = Arc::downgrade(&cdp);
        std::thread::Builder::new().name("browser-in".into()).spawn(move || {
            while let Some(text) = read() {
                let Some(cdp) = weak.upgrade() else { break };
                let Ok(mut message) = serde_json::from_str::<Value>(&text) else { continue };
                if let Some(name) = message["method"].as_str().map(str::to_string) {
                    let session = message["sessionId"].as_str().unwrap_or_default().to_string();
                    // What goes wrong over one thing it says is not the end of the channel.
                    let _ = Debug::catch(|| hear(&cdp, Told { name, params: message["params"].take(), session }));
                } else if let Some(id) = message["id"].as_i64() {
                    let answer = cdp.waiting.lock().as_mut().and_then(|w| w.remove(&id));
                    if let Some(answer) = answer {
                        answer(match message["error"]["message"].as_str() {
                            Some(why) => Err(why.to_string()),
                            None => Ok(message["result"].take()),
                        });
                    }
                }
            }
            let left = weak.upgrade().and_then(|cdp| cdp.waiting.lock().take());
            for (_, answer) in left.into_iter().flatten() {
                answer(Err(CLOSED.into()));
            }
            closed();
        })?;
        Ok(cdp)
    }

    pub fn is_open(&self) -> bool {
        self.waiting.lock().is_some()
    }

    /// Give an order whose answer nobody waits for. `session` is the page's, or empty for the browser itself.
    pub fn send(&self, session: &str, method: &str, params: Value) {
        self.order(self.ids.fetch_add(1, Ordering::Relaxed), session, method, params);
    }

    fn order(&self, id: i64, session: &str, method: &str, params: Value) {
        let mut order = json!({"id": id, "method": method, "params": params});
        if !session.is_empty() {
            order["sessionId"] = session.into();
        }
        let _ = self.out.send(order.to_string());
    }

    /// `answer` gets what comes back, on the thread that hears the browser.
    pub fn then(&self, session: &str, method: &str, params: Value, answer: impl FnOnce(Result<Value, String>) + Send + 'static) {
        let id = self.ids.fetch_add(1, Ordering::Relaxed);
        let mut waiting = self.waiting.lock();
        let Some(all) = waiting.as_mut() else {
            // It may give the next order itself.
            drop(waiting);
            return answer(Err(CLOSED.into()));
        };
        all.insert(id, Box::new(answer));
        drop(waiting);
        self.order(id, session, method, params);
    }

    /// Wait for the answer. Never on the UI's thread, nor on the one that hears the browser.
    pub fn call(&self, session: &str, method: &str, params: Value) -> Result<Value, String> {
        self.call_unless(session, method, params, || false)
    }

    /// As [`call`](Self::call), but only for as long as it is not `hindered`.
    pub fn call_unless(&self, session: &str, method: &str, params: Value, hindered: impl Fn() -> bool) -> Result<Value, String> {
        let (began, (tell, told)) = (Instant::now(), mpsc::channel());
        self.then(session, method, params, move |answer| {
            let _ = tell.send(answer);
        });
        loop {
            match told.recv_timeout(Duration::from_millis(50)) {
                Ok(answer) => return answer,
                Err(RecvTimeoutError::Timeout) if began.elapsed() < PATIENCE && !hindered() => {}
                Err(_) => return Err(SLOW.into()),
            }
        }
    }
}

/// The browser writes its port, then its socket's path, once it is listening.
fn connect(process: &BrowserProcess, port_file: &Path) -> io::Result<WebSocket<TcpStream>> {
    let gone = || io::Error::other("the browser gave no debugging port");
    for _ in 0..300 {
        let text = std::fs::read_to_string(port_file).unwrap_or_default();
        if let Some((port, path)) = text.split_once('\n').filter(|(_, path)| !path.trim().is_empty()) {
            let addr: SocketAddr = format!("127.0.0.1:{}", port.trim()).parse().map_err(io::Error::other)?;
            let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(10))?;
            stream.set_nodelay(true)?;
            return Ok(tungstenite::client(format!("ws://{addr}{}", path.trim()), stream).map_err(|e| io::Error::other(e.to_string()))?.0);
        }
        if !process.is_alive() {
            return Err(gone());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err(gone())
}

#[cfg(test)]
impl Cdp {
    /// As on Windows.
    pub fn start_by_socket(cmd: &[String], hear: impl Fn(&Arc<Cdp>, Told) + Send + 'static, closed: impl FnOnce() + Send + 'static) -> io::Result<(Arc<BrowserProcess>, Arc<Cdp>)> {
        Self::by_socket(cmd, Stdio::null(), hear, closed)
    }
}
