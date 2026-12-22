//! Shows the start page in every new tab of the built-in browser, over a private control channel: two pipes, or on
//! Windows the browser's own loopback debugging socket.

use super::embedded_browser::{BrowserProcess, can_execute, delete_if_exists, temp_dir_in};
use crate::core::{Bytes, Debug, Launch, Os};
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::Duration;
use tungstenite::{Message, WebSocket};

/// Where the channel cannot be set up, the caller starts the browser the plain way and new tabs keep its own page.
pub struct NewTabPage;

enum To {
    /// Each message ends with a zero byte.
    Pipe(Mutex<File>),
    /// On Windows; shared with the loop reading it.
    Socket(Arc<Mutex<WebSocket<TcpStream>>>),
}

impl To {
    fn write(&self, json: &str) -> io::Result<()> {
        match self {
            To::Pipe(f) => {
                let mut f = f.lock();
                f.write_all(json.as_bytes())?;
                f.write_all(&[0])?;
                f.flush()
            }
            To::Socket(ws) => ws.lock().send(Message::text(json)).map_err(io::Error::other),
        }
    }
}

struct Live {
    to: To,
    ids: AtomicI32,
    /// page id -> address
    pages: Mutex<HashMap<String, String>>,
    /// page id -> title
    titles: Mutex<HashMap<String, String>>,
    /// request -> page being attached to
    attaching: Mutex<HashMap<i32, String>>,
    /// page id -> where to send it, if not the start page
    go_to: Mutex<HashMap<String, String>>,
}

impl Live {
    fn new(to: To) -> Arc<Live> {
        Arc::new(Live { to, ids: AtomicI32::new(0), pages: Mutex::default(), titles: Mutex::default(), attaching: Mutex::default(), go_to: Mutex::default() })
    }

    fn next_id(&self) -> i32 {
        self.ids.fetch_add(1, Ordering::SeqCst).wrapping_add(1)
    }
}

fn text(v: Option<&Value>) -> Option<String> {
    v.and_then(Value::as_str).map(str::to_string)
}

fn attach(n: i32, target: &str) -> String {
    format!("{{\"id\":{n},\"method\":\"Target.attachToTarget\",\"params\":{{\"targetId\":{},\"flatten\":true}}}}", json!(target))
}

fn detach(n: i32, session: &str) -> String {
    format!("{{\"id\":{n},\"method\":\"Target.detachFromTarget\",\"params\":{{\"sessionId\":{}}}}}", json!(session))
}

fn tidy(dir: &Path) {
    for p in [dir.join("in"), dir.join("out")] {
        if delete_if_exists(&p).is_err() {
            return;
        }
    }
    let _ = fs::remove_dir(dir);
}

impl NewTabPage {
    pub fn is_new_tab(url: Option<&str>) -> bool {
        let Some(url) = url else {
            return false;
        };
        let u = Bytes::trim(url).to_lowercase();
        u == "chrome://newtab/" || u == "chrome://newtab" || u.starts_with("chrome://new-tab-page") || u.starts_with("chrome-search://local-ntp")
    }

    /// The shell opens the two pipes on the descriptors the browser reads its control channel from.
    pub fn wrapped(cmd: &[String]) -> Vec<String> {
        let mut out: Vec<String> = ["/bin/sh", "-c", "exec \"$@\" 3<\"$RUSTSUITE_PIPE_IN\" 4>\"$RUSTSUITE_PIPE_OUT\"", "sh"].map(String::from).into();
        out.push(cmd[0].clone());
        out.push("--remote-debugging-pipe".into());
        out.extend_from_slice(&cmd[1..]);
        out
    }

    /// `None` when the channel cannot be set up, with nothing started.
    pub fn start(cmd: &[String], errors: &Path, start_page: &str) -> Option<Arc<BrowserProcess>> {
        if Os::WINDOWS {
            return Self::start_by_port(cmd, errors, start_page);
        }
        if !can_execute(Path::new("/bin/sh")) {
            return None;
        }
        let mut made = None;
        let r = (|| -> io::Result<Option<Arc<BrowserProcess>>> {
            let dir = made.insert(temp_dir_in(&Launch::temp_dir(), "rustsuite-browser-pipe")?).clone();
            let (input, output) = (dir.join("in"), dir.join("out"));
            let mk = Command::new("mkfifo").args(["-m", "600"]).arg(&input).arg(&output).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status()?;
            if !mk.success() {
                tidy(&dir);
                return Ok(None);
            }
            let w = Self::wrapped(cmd);
            let started = BrowserProcess::spawn(
                Command::new(&w[0]).args(&w[1..]).env("RUSTSUITE_PIPE_IN", &input).env("RUSTSUITE_PIPE_OUT", &output).stdout(Stdio::null()).stderr(File::create(errors)?),
            )?;
            let page = start_page.to_string();
            std::thread::Builder::new().name("rustsuite-new-tab".into()).spawn(move || serve(&input, &output, &dir, &page))?;
            Ok(Some(started))
        })();
        r.unwrap_or_else(|e| {
            Debug::log(&format!("new-tab channel not available: {e}"));
            if let Some(dir) = made {
                tidy(&dir);
            }
            None
        })
    }

    /// Windows has no named pipes a shell could hand over, so there the channel is the browser's debugging socket:
    /// loopback only, on a port the browser picks and writes into its profile folder. Any local process that finds
    /// the port can drive the browser while it runs, as with Java's.
    fn start_by_port(cmd: &[String], errors: &Path, start_page: &str) -> Option<Arc<BrowserProcess>> {
        let profile = cmd.iter().rev().find_map(|a| a.strip_prefix("--user-data-dir="))?;
        let port_file = Path::new(profile).join("DevToolsActivePort");
        let r = (|| -> io::Result<Arc<BrowserProcess>> {
            delete_if_exists(&port_file)?;
            let started = BrowserProcess::spawn(Command::new(&cmd[0]).arg("--remote-debugging-port=0").args(&cmd[1..]).stdout(Stdio::null()).stderr(File::create(errors)?))?;
            let (browser, page) = (started.clone(), start_page.to_string());
            std::thread::Builder::new().name("rustsuite-new-tab".into()).spawn(move || serve_by_port(&browser, &port_file, &page))?;
            Ok(started)
        })();
        r.map_err(|e| Debug::log(&format!("new-tab channel not available: {e}"))).ok()
    }
}

fn serve(input: &Path, output: &Path, dir: &Path, start_page: &str) {
    // The shell opens the pipes in this order, each open waiting for its other end.
    let opened = fs::OpenOptions::new().write(true).open(input).and_then(|to| Ok((to, File::open(output)?)));
    if let Ok((to, from)) = opened {
        tidy(dir); // both ends are open: the names are no longer needed
        let mine = Live::new(To::Pipe(Mutex::new(to)));
        let mut from = BufReader::new(from);
        let next = || -> io::Result<Option<String>> {
            let mut buf = Vec::new();
            from.read_until(0, &mut buf)?;
            Ok(buf.pop().filter(|&b| b == 0).map(|_| String::from_utf8_lossy(&buf).into_owned()))
        };
        // An error is the browser closing.
        let _ = pump(&mine, next, start_page);
    }
    tidy(dir);
}

fn serve_by_port(browser: &BrowserProcess, port_file: &Path, start_page: &str) {
    // The browser writes its port, then its socket's path, once it is listening.
    let mut lines: Vec<String> = Vec::new();
    for _ in 0..150 {
        if !browser.is_alive() {
            break;
        }
        lines = fs::read_to_string(port_file).map(|t| t.lines().map(str::to_string).collect()).unwrap_or_default();
        if lines.len() >= 2 && !lines[1].trim().is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    if lines.len() < 2 {
        Debug::log("new-tab channel: the browser gave no debugging port");
        return;
    }
    let mut mine = None;
    let r = (|| -> Result<(), Box<dyn Error>> {
        let port = Bytes::trim(&lines[0]);
        let addr: SocketAddr = format!("127.0.0.1:{port}").parse()?;
        let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(10))?;
        stream.set_read_timeout(Some(Duration::from_secs(10)))?;
        stream.set_write_timeout(Some(Duration::from_secs(5)))?;
        let (ws, _) = tungstenite::client(format!("ws://127.0.0.1:{port}{}", Bytes::trim(&lines[1])), stream)?;
        // ponytail: reads poll every 200 ms so writers get the shared socket in between.
        ws.get_ref().set_read_timeout(Some(Duration::from_millis(200)))?;
        let ws = Arc::new(Mutex::new(ws));
        let l = mine.insert(Live::new(To::Socket(ws.clone()))).clone();
        // The Windows browser sometimes leaves its first page unloaded: one without a title a few seconds in is
        // sent to its address once more.
        let nudged = l.clone();
        std::thread::Builder::new().name("rustsuite-first-page".into()).spawn(move || {
            std::thread::sleep(Duration::from_secs(3));
            let pages: Vec<(String, String)> = nudged.pages.lock().iter().map(|(k, v)| (k.clone(), v.clone())).collect();
            for (id, url) in pages {
                if !url.starts_with("http") || nudged.titles.lock().get(&id).map(String::as_str) != Some("") {
                    continue;
                }
                let n = nudged.next_id();
                nudged.go_to.lock().insert(id.clone(), url);
                nudged.attaching.lock().insert(n, id.clone());
                if nudged.to.write(&attach(n, &id)).is_err() {
                    return;
                }
            }
        })?;
        let next = || -> io::Result<Option<String>> {
            loop {
                let got = ws.lock().read();
                match got {
                    Ok(Message::Text(t)) => return Ok(Some(t.as_str().to_string())),
                    Ok(Message::Close(_)) => return Ok(None),
                    Ok(_) => {}
                    Err(tungstenite::Error::Io(e)) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {
                        // The channel also ends when the browser does.
                        if !browser.is_alive() {
                            return Ok(None);
                        }
                    }
                    Err(_) => return Ok(None),
                }
            }
        };
        pump(&l, next, start_page)?;
        Ok(())
    })();
    if let Err(e) = r {
        Debug::log(&format!("new-tab channel not available: {e}"));
    }
    if let Some(l) = mine
        && let To::Socket(ws) = &l.to
    {
        let _ = ws.lock().get_ref().shutdown(Shutdown::Both);
    }
}

/// Runs until the browser closes.
fn pump(mine: &Live, mut next: impl FnMut() -> io::Result<Option<String>>, start_page: &str) -> io::Result<()> {
    let mut sent = HashSet::new();
    mine.to.write(&format!("{{\"id\":{},\"method\":\"Target.setDiscoverTargets\",\"params\":{{\"discover\":true}}}}", mine.next_id()))?;
    while let Some(msg) = next()? {
        handle(&msg, mine, &mut sent, start_page)?;
    }
    Ok(())
}

fn handle(msg: &str, mine: &Live, sent: &mut HashSet<String>, start_page: &str) -> io::Result<()> {
    let m = match serde_json::from_str::<Value>(msg) {
        Ok(m) if m.is_object() => m,
        Ok(_) => return Ok(()),
        Err(e) => {
            Debug::log(&format!("new-tab channel: {e}"));
            return Ok(());
        }
    };
    if let Some(name) = m.get("method").and_then(Value::as_str) {
        let params = m.get("params");
        if name == "Target.targetDestroyed" {
            if let Some(gone) = text(params.and_then(|p| p.get("targetId"))) {
                mine.pages.lock().remove(&gone);
                mine.titles.lock().remove(&gone);
            }
            return Ok(());
        }
        if name != "Target.targetCreated" && name != "Target.targetInfoChanged" {
            return Ok(());
        }
        let Some(info) = params.and_then(|p| p.get("targetInfo")) else {
            return Ok(());
        };
        let (kind, url, id) = (text(info.get("type")), text(info.get("url")), text(info.get("targetId")));
        let Some(id) = id.filter(|_| kind.as_deref() == Some("page")) else {
            return Ok(());
        };
        if let Some(url) = &url {
            mine.pages.lock().insert(id.clone(), url.clone());
        }
        mine.titles.lock().insert(id.clone(), text(info.get("title")).unwrap_or_default());
        if !NewTabPage::is_new_tab(url.as_deref()) {
            sent.remove(&id); // the tab has moved on: a later new-tab page in it counts again
            return Ok(());
        }
        if !sent.insert(id.clone()) {
            return Ok(());
        }
        let n = mine.next_id();
        mine.attaching.lock().insert(n, id.clone());
        return mine.to.write(&attach(n, &id));
    }
    let Some(n) = m.get("id").and_then(Value::as_i64) else {
        return Ok(());
    };
    let Some(target) = mine.attaching.lock().remove(&(n as i32)) else {
        return Ok(());
    };
    let Some(session) = text(m.get("result").and_then(|r| r.get("sessionId"))) else {
        return Ok(());
    };
    let where_to = mine.go_to.lock().remove(&target);
    mine.to.write(&format!(
        "{{\"id\":{},\"sessionId\":{},\"method\":\"Page.navigate\",\"params\":{{\"url\":{}}}}}",
        mine.next_id(),
        json!(session),
        json!(where_to.as_deref().unwrap_or(start_page))
    ))?;
    mine.to.write(&detach(mine.next_id(), &session))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
        let end = std::time::Instant::now() + Duration::from_secs(10);
        while !done() {
            assert!(std::time::Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// A stand-in browser on the pipes: it opens a new tab, answers the attach and writes down what it is told.
    #[cfg(unix)]
    #[test]
    fn a_new_tab_is_sent_to_the_start_page_over_the_pipes() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_dir_in(&std::env::temp_dir(), "ntp-pipe").unwrap();
        let (told, fake) = (dir.join("told"), dir.join("browser"));
        fs::write(
            &fake,
            format!(
                "#!/bin/sh\n\
                 printf '%s\\000' '{{\"method\":\"Target.targetCreated\",\"params\":{{\"targetInfo\":{{\"targetId\":\"T1\",\"type\":\"page\",\"url\":\"chrome://newtab/\",\"title\":\"\"}}}}}}' >&4\n\
                 printf '%s\\000' '{{\"id\":2,\"result\":{{\"sessionId\":\"S1\"}}}}' >&4\n\
                 exec cat <&3 > '{}'\n",
                told.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
        let cmd = [fake.to_string_lossy().into_owned(), "--flag".into()];
        let p = NewTabPage::start(&cmd, &dir.join("errors"), "http://rustsuite/").expect("the channel starts");
        let said = || String::from_utf8_lossy(&fs::read(&told).unwrap_or_default()).into_owned();
        wait_until("the detach", || said().contains("Target.detachFromTarget"));
        let msgs: Vec<String> = said().split('\0').map(str::to_string).collect();
        assert_eq!(msgs[0], "{\"id\":1,\"method\":\"Target.setDiscoverTargets\",\"params\":{\"discover\":true}}");
        assert_eq!(msgs[1], attach(2, "T1"));
        assert_eq!(msgs[2], "{\"id\":3,\"sessionId\":\"S1\",\"method\":\"Page.navigate\",\"params\":{\"url\":\"http://rustsuite/\"}}");
        assert_eq!(msgs[3], detach(4, "S1"));
        p.destroy();
        p.wait_for();
        let _ = fs::remove_dir_all(dir);
    }

    /// The Windows way, against a stand-in debugging socket.
    #[cfg(unix)]
    #[test]
    fn a_new_tab_is_sent_to_the_start_page_over_the_debugging_socket() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_dir_in(&std::env::temp_dir(), "ntp-port").unwrap();
        let fake = dir.join("browser");
        fs::write(&fake, "#!/bin/sh\nexec sleep 30\n").unwrap();
        fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let browser = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut ws = tungstenite::accept(stream).unwrap();
            let mut told = Vec::new();
            let read = |ws: &mut WebSocket<TcpStream>| loop {
                if let Message::Text(t) = ws.read().unwrap() {
                    break t.as_str().to_string();
                }
            };
            told.push(read(&mut ws));
            ws.send(Message::text(
                "{\"method\":\"Target.targetCreated\",\"params\":{\"targetInfo\":{\"targetId\":\"T1\",\"type\":\"page\",\"url\":\"chrome://newtab\",\"title\":\"\"}}}",
            ))
            .unwrap();
            told.push(read(&mut ws));
            ws.send(Message::text("{\"id\":2,\"result\":{\"sessionId\":\"S1\"}}")).unwrap();
            told.push(read(&mut ws));
            told.push(read(&mut ws));
            told
        });
        let profile = dir.join("profile");
        fs::create_dir_all(&profile).unwrap();
        let cmd = [fake.to_string_lossy().into_owned(), format!("--user-data-dir={}", profile.display())];
        let p = NewTabPage::start_by_port(&cmd, &dir.join("errors"), "http://rustsuite/").expect("started");
        fs::write(profile.join("DevToolsActivePort"), format!("{port}\n/devtools/browser/x\n")).unwrap();
        let told = browser.join().unwrap();
        assert!(told[0].contains("Target.setDiscoverTargets"));
        assert_eq!(told[1], attach(2, "T1"));
        assert!(told[2].contains("\"sessionId\":\"S1\",\"method\":\"Page.navigate\",\"params\":{\"url\":\"http://rustsuite/\"}"));
        assert_eq!(told[3], detach(4, "S1"));
        p.destroy();
        p.wait_for();
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_tab_that_moved_on_counts_again_and_its_page_is_tracked() {
        // A plain file stands in for the pipe.
        let f = std::env::temp_dir().join(format!("ntp-handle-{}", rand::random::<u64>()));
        let mine = Live::new(To::Pipe(Mutex::new(File::create(&f).unwrap())));
        let mut sent = HashSet::new();
        let created = |url: &str| format!("{{\"method\":\"Target.targetInfoChanged\",\"params\":{{\"targetInfo\":{{\"targetId\":\"T\",\"type\":\"page\",\"url\":\"{url}\"}}}}}}");
        handle(&created("chrome://newtab/"), &mine, &mut sent, "http://s/").unwrap();
        handle(&created("chrome://newtab/"), &mine, &mut sent, "http://s/").unwrap();
        handle(&created("http://x/"), &mine, &mut sent, "http://s/").unwrap();
        handle(&created("chrome://newtab/"), &mine, &mut sent, "http://s/").unwrap();
        handle("not json", &mine, &mut sent, "http://s/").unwrap();
        handle("{\"id\":99,\"result\":{}}", &mine, &mut sent, "http://s/").unwrap();
        let written = fs::read_to_string(&f).unwrap();
        assert_eq!(written.matches("Target.attachToTarget").count(), 2, "{written}");
        assert_eq!(mine.pages.lock().get("T").map(String::as_str), Some("chrome://newtab/"));
        handle("{\"method\":\"Target.targetDestroyed\",\"params\":{\"targetId\":\"T\"}}", &mine, &mut sent, "http://s/").unwrap();
        assert!(mine.pages.lock().is_empty() && mine.titles.lock().is_empty());
        let _ = fs::remove_file(f);
    }
}
