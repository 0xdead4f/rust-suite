//! The browser the agent has in a chat: pages opened, read and used as a person would. The user watches them beside the
//! chat, and can take one over at any time.

use std::fmt::Write as _;
use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Value, json};

use super::{Effect, NO_CHAT, Run, Tool, check_scope, object, parse, proxy, target};
use crate::agent::trace::How;
use crate::agent::turn::STOPPED;
use crate::browser::{Agent, Doing, Key, Page, Press, Session};
use crate::core::SuiteContext;

pub(in crate::agent) const OPEN: &str = "open_page";
pub(in crate::agent) const READ: &str = "read_page";
pub(in crate::agent) const USE: &str = "use_page";
pub(in crate::agent) const HAND_OVER: &str = "hand_over_page";
/// Not for a background scan: nobody sees its pages, and a page can send of its own accord.
pub(in crate::agent) const ALL: [&str; 4] = [OPEN, READ, USE, HAND_OVER];

/// Of a page's text in one result.
const MAX_TEXT: usize = 24_000;

pub(super) fn tools() -> Vec<Tool> {
    let page = json!({"type": "integer", "description": "The number of the page, from open_page or read_page"});
    vec![
        Tool::new(
            OPEN,
            Effect::Sends,
            "Open an address in scope in the suite's browser, which runs the page's scripts, and read what it shows. Use it for what takes a real browser: a \
            page built by scripts, a login, a flow of several steps. For single requests send_request is quicker. The user watches the page beside the chat. All it \
            requests is recorded, and the result gives the numbers; what is not in scope is blocked. Elements that can be used stand in the text with their \
            number, such as: [12] button \"Add to cart\".",
            object(
                json!({
                    "url": {"type": "string", "description": "http:// or https://"},
                    "page": {"type": "integer", "description": "Load it in this page of yours, in place of a new one"},
                }),
                &["url"],
            ),
            |run, args| open(run, &parse(args)?),
        )
        .checked(|run, args| {
            let (service, path) = target(&parse::<Open>(args)?.url).ok_or(NOT_WEB)?;
            check_scope(run.ctx, &service, &path).map(|()| None)
        }),
        Tool::new(
            READ,
            Effect::Reads,
            "Read what a page of the suite's browser shows now, with the numbers of the elements that can be used. Without a page it reads the one in front, \
            and lists the others: yours, and those the user has opened in this chat.",
            object(json!({"page": page, "from_line": {"type": "integer", "description": "Where to go on in a long page"}}), &[]),
            |run, args| read(run, &parse(args)?),
        ),
        Tool::new(
            USE,
            Effect::Sends,
            "Do one thing in a page of the suite's browser, wait for what comes of it, and read the page again. click and fill and choose take an element by its number.",
            object(
                json!({
                    "page": page,
                    "action": {
                        "type": "string",
                        "enum": ["click", "fill", "choose", "press", "scroll_down", "scroll_up", "back", "forward", "reload", "accept", "dismiss", "close"],
                        "description": "fill replaces what a field holds; choose picks from a list; press strikes a key; accept and dismiss answer a message of the page; close closes the page"
                    },
                    "element": {"type": "integer", "description": "For click, fill and choose"},
                    "text": {"type": "string", "description": "What to fill in, the choice to pick, the key to press, such as Enter or Control+A, or the answer to a prompt"},
                }),
                &["page", "action"],
            ),
            |run, args| act(run, &parse(args)?),
        )
        .checked(meant),
        Tool::new(
            HAND_OVER,
            Effect::Changes,
            "Ask the user to do something in a page that is theirs to do, and wait until they hand it back: sign in, pass a CAPTCHA, enter a code. Never ask for \
            their password in the chat, nor fill in one they did not give you.",
            object(json!({"page": page, "why": {"type": "string", "description": "What to do, in one short sentence for the user"}}), &["page", "why"]),
            |run, args| hand_over(run, &parse(args)?),
        )
        .freely(),
    ]
}

const NOT_WEB: &str = "Give a whole address: http:// or https://";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Open {
    url: String,
    page: Option<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Read {
    page: Option<u64>,
    from_line: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Use {
    page: u64,
    action: Action,
    element: Option<u64>,
    text: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Action {
    Click,
    Fill,
    Choose,
    Press,
    ScrollDown,
    ScrollUp,
    Back,
    Forward,
    Reload,
    Accept,
    Dismiss,
    Close,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HandOver {
    page: u64,
    why: String,
}

/// The pages of the chat, and as whom the call uses them.
fn pages(run: &Run) -> Result<(Arc<Session>, Agent), String> {
    let (chat, _) = run.chat.ok_or(NO_CHAT)?;
    let (root, me) = chat.at_browser();
    Ok((proxy(run.ctx)?.browser().chat(root), me))
}

/// Whether the page is one `me` may use: its own, or one of the user's.
fn is_for(me: &Agent, page: &Page) -> bool {
    page.now().agent.is_none_or(|a| a.chat == me.chat)
}

fn find(session: &Session, me: &Agent, id: u64) -> Result<Arc<Page>, String> {
    session.page(id).filter(|p| is_for(me, p)).ok_or_else(|| {
        let open: Vec<String> = session.pages().iter().filter(|p| is_for(me, p)).map(|p| p.id.to_string()).collect();
        if open.is_empty() { format!("There is no page {id}. Open one first.") } else { format!("There is no page {id}. Open are: {}.", open.join(", ")) }
    })
}

/// Why the agent may not see the page where it is now. The user may have gone further with it than the scope.
fn in_scope(ctx: &SuiteContext, session: &Session, page: &Page) -> Result<(), String> {
    allowed(ctx, session, &page.now().url)
}

fn allowed(ctx: &SuiteContext, session: &Session, url: &str) -> Result<(), String> {
    let (service, path) = target(url).ok_or("The page shows no site.")?;
    if session.is_free() { Ok(()) } else { check_scope(ctx, &service, &path) }
}

fn wait_for_turn(run: &Run, page: &Page) -> Result<(), String> {
    if page.wait_for_turn(run.stopped) {
        return Ok(());
    }
    Err(if (run.stopped)() { STOPPED.into() } else { "The user has closed this page.".into() })
}

/// What the user is asked about, in the words of the page; also shows them where in it.
fn meant(run: &Run, args: &Value) -> Result<Option<String>, String> {
    let a: Use = parse(args)?;
    let (session, me) = pages(run)?;
    let page = find(&session, &me, a.page)?;
    in_scope(run.ctx, &session, &page).or_else(|why| if matches!(a.action, Action::Close | Action::Back) { Ok(()) } else { Err(why) })?;
    let given = a.text.as_deref().unwrap_or_default();
    let (what, spot) = match a.action {
        Action::Click | Action::Fill | Action::Choose => {
            let el = page.element(a.element.ok_or("Say which element, by its number.")?)?;
            // It may stand in a frame that only the user may use.
            allowed(run.ctx, &session, &el.url)?;
            let what = match a.action {
                Action::Click => format!("Click {}", el.name()),
                Action::Fill => format!("Fill in {} with “{}”", el.name(), a.text.as_deref().ok_or("Say what to fill in.")?),
                _ => format!("Choose “{}” from {}", a.text.as_deref().ok_or("Say what to choose.")?, el.name()),
            };
            (what, Some(el.at))
        }
        Action::Press => {
            Key::combined(given).ok_or("Name one key, such as Enter, Tab, Escape or Control+A.")?;
            (format!("Press {given}"), None)
        }
        Action::Accept | Action::Dismiss => {
            let dialog = page.now().dialog.ok_or("The page shows no message.")?;
            (format!("{} the message “{}”", if a.action == Action::Accept { "Accept" } else { "Dismiss" }, dialog.text), None)
        }
        Action::ScrollDown => ("Scroll down".into(), None),
        Action::ScrollUp => ("Scroll up".into(), None),
        Action::Back => ("Go back one page".into(), None),
        Action::Forward => ("Go forward one page".into(), None),
        Action::Reload => ("Load the page again".into(), None),
        Action::Close => ("Close the page".into(), None),
    };
    page.point(Some(Doing { text: what.clone(), spot, asks: true }));
    Ok(Some(format!("{what}\non {}", page.now().url)))
}

/// A call of `use_page` was not carried out: the page is not to show any more what was asked about.
pub(in crate::agent) fn not_done(run: &Run, args: &Value) {
    if let (Ok((session, me)), Ok(a)) = (pages(run), parse::<Use>(args))
        && let Ok(page) = find(&session, &me, a.page)
    {
        page.point(None);
    }
}

/// Before something is done: how long the history is, and the number of the newest page.
type Before = (usize, u64);

fn before(run: &Run, session: &Session) -> Before {
    (run.ctx.store().size(), session.pages().iter().map(|p| p.id).max().unwrap_or(0))
}

fn open(run: &Run, a: &Open) -> Result<String, String> {
    let (session, me) = pages(run)?;
    let before = before(run, &session);
    let page = match a.page {
        Some(id) => {
            let page = find(&session, &me, id)?;
            wait_for_turn(run, &page)?;
            page.go(&a.url);
            page
        }
        None => session.open(&a.url, Some(me.clone()))?,
    };
    page.point(None);
    done(run, &session, &me, &page, before)
}

fn act(run: &Run, a: &Use) -> Result<String, String> {
    let (session, me) = pages(run)?;
    let page = find(&session, &me, a.page)?;
    if page.now().taken {
        wait_for_turn(run, &page)?;
        // The user may have gone elsewhere with it.
        page.point(None);
        return Ok(format!("The user had this page until now, so nothing was done. This is how they left it.\n\n{}", told(run, &session, &page, 0)?));
    }
    let before = before(run, &session);
    let text = a.text.as_deref().unwrap_or_default();
    let element = a.element.unwrap_or_default();
    let show = |what: &str| page.point(Some(Doing { text: what.into(), spot: None, asks: false }));
    let done_it = match a.action {
        Action::Click => page.click(element),
        Action::Fill => page.fill(element, text),
        Action::Choose => page.select(element, text),
        Action::Press => {
            show(&format!("Press {text}"));
            Key::combined(text).ok_or_else(|| "There is no such key.".to_string()).map(|(key, held)| {
                page.key(Press::Down, &key, held);
                page.key(Press::Up, &key, held);
            })
        }
        Action::ScrollDown | Action::ScrollUp => {
            show("Scroll");
            page.scroll(a.action == Action::ScrollDown);
            Ok(())
        }
        Action::Back | Action::Forward => {
            page.step(a.action == Action::Back);
            Ok(())
        }
        Action::Reload => {
            page.reload();
            Ok(())
        }
        Action::Accept | Action::Dismiss => {
            page.answer_dialog(a.action == Action::Accept, a.text.as_deref());
            Ok(())
        }
        Action::Close => {
            session.close(page.id);
            return Ok(format!("Page {} is closed.", page.id));
        }
    };
    let result = done_it.and_then(|()| done(run, &session, &me, &page, before));
    page.point(None);
    result
}

fn read(run: &Run, a: &Read) -> Result<String, String> {
    let (session, me) = pages(run)?;
    let page = match a.page {
        Some(id) => find(&session, &me, id)?,
        None => {
            let mine = |p: &Arc<Page>| is_for(&me, p);
            session.shown().filter(mine).or_else(|| session.pages().into_iter().rfind(mine)).ok_or("No page is open in this chat. Open one with open_page.")?
        }
    };
    in_scope(run.ctx, &session, &page)?;
    let mut out = told(run, &session, &page, a.from_line.unwrap_or(0))?;
    if a.page.is_none() {
        for other in session.pages().iter().filter(|p| p.id != page.id && is_for(&me, p)) {
            let now = other.now();
            let _ = write!(out, "\n\nAlso open: page {}, {}{}", other.id, now.url, if now.agent.is_none() { ", opened by the user" } else { "" });
        }
    }
    Ok(out)
}

fn hand_over(run: &Run, a: &HandOver) -> Result<String, String> {
    let (session, me) = pages(run)?;
    let page = find(&session, &me, a.page)?;
    let why = a.why.split_whitespace().collect::<Vec<_>>().join(" ");
    if why.is_empty() {
        return Err("Say what the user should do.".into());
    }
    let before = before(run, &session);
    page.take(Some((&me, &why)));
    session.bring(&page);
    let waited = wait_for_turn(run, &page);
    // Another may have waited for the user behind this one.
    if let Some(next) = session.pages().iter().find(|p| p.id != page.id && p.now().asked.is_some()) {
        session.bring(next);
    }
    if let Err(why) = waited {
        // It stays the user's own only while it is waited for.
        page.hand_back(false);
        return Err(why);
    }
    let said = if page.now().skipped { "The user did not do this, and gave the page back." } else { "The user has given the page back." };
    Ok(format!("{said}\n\n{}", done(run, &session, &me, &page, before)?))
}

/// Wait for what came of it, note where it went, and tell the agent.
fn done(run: &Run, session: &Session, me: &Agent, page: &Arc<Page>, (before, newest): Before) -> Result<String, String> {
    let settled = page.settle(run.stopped);
    let store = run.ctx.store();
    let port = session.port();
    let new: Vec<_> = (before..store.size()).filter_map(|i| store.get(i)).filter(|e| Some(e.listener_port()) == port).collect();
    if let Some(first) = new.first() {
        run.visited(first, How::Sent, new.len() as u64, new.iter().map(|e| e.number()).collect());
    }
    let mut out = String::new();
    // One it has opened by this is what the agent is to see.
    let opened = session.pages().into_iter().rfind(|p| p.id > newest && p.opener == Some(page.id) && is_for(me, p) && !p.now().taken);
    let page = &opened.unwrap_or_else(|| page.clone());
    if !settled {
        out.push_str(if session.held(page) {
            "The user holds back the request for the page in Proxy > Intercept; it goes on when they forward it.\n"
        } else {
            "The page is still loading.\n"
        });
    }
    if let (Some(first), Some(last)) = (new.first(), new.last()) {
        let _ = match new.len() {
            1 => writeln!(out, "Recorded: request #{}", first.number()),
            n => writeln!(out, "Recorded: {n} requests, #{} to #{}", first.number(), last.number()),
        };
    }
    if session.page(page.id).is_none() {
        return Ok(format!("{out}Page {} has been closed, by the user or by itself.", page.id));
    }
    let now = page.now();
    if let Some(host) = session.outside(&now.url) {
        // Where a page leads is no more the agent's to reach than what it names itself.
        return Ok(format!("{out}Page {} was led to {host}, which is not in scope, and nothing was sent there. Go back, or ask the user to add it.", page.id));
    }
    Ok(out + &told(run, session, page, 0)?)
}

/// The page as text, from the line `from`.
fn told(run: &Run, session: &Session, page: &Page, from: usize) -> Result<String, String> {
    // What the user types in a page they have taken is not the agent's to read.
    wait_for_turn(run, page)?;
    let now = page.now();
    let mut out = format!("Page {}: {}\n", page.id, now.url);
    in_scope(run.ctx, session, page)?;
    let blocked = session.blocked();
    if !blocked.is_empty() {
        let _ = writeln!(out, "Blocked, not in scope: {}", blocked.iter().map(|b| b.host.as_str()).collect::<Vec<_>>().join(", "));
    }
    if let Some(note) = &now.note {
        let _ = writeln!(out, "{note}");
    }
    if let Some(why) = &now.failed {
        let _ = writeln!(out, "It did not load: {why}");
    }
    if let Some(dialog) = &now.dialog {
        let _ = write!(out, "The page shows a message ({}) and waits: “{}”\nAnswer it with use_page: accept or dismiss.", dialog.kind, dialog.text);
        return Ok(out);
    }
    if now.wants_file.is_some() {
        let _ = writeln!(out, "The page asks for a file. Only the user can choose one: hand it over.");
    }
    let read = page.read_where(|url| allowed(run.ctx, session, url).is_ok())?;
    // It may have gone on since it was looked at.
    allowed(run.ctx, session, &read.url)?;
    let _ = write!(out, "Title: {}\n\n", read.title);
    let (mut size, mut at) = (0, from.saturating_sub(1));
    let lines: Vec<&str> = read.text.lines().collect();
    while let Some(line) = lines.get(at).filter(|line| size == 0 || size + line.len() < MAX_TEXT) {
        size += line.len() + 1;
        let _ = writeln!(out, "{line}");
        at += 1;
    }
    if at < lines.len() {
        let _ = write!(out, "[{} more lines: read_page with from_line {}]", lines.len() - at, at + 1);
    } else if lines.is_empty() {
        out.push_str("The page shows no text.");
    }
    Ok(out)
}
