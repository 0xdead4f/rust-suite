//! The browser the agent has in a chat. It works in tabs: one is opened, which gives its number, and that number is what every
//! other call takes. The user watches them beside the chat, and can take one over at any time.

use std::fmt::Write as _;
use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Value, json};

use super::{Effect, NO_CHAT, NO_SCOPE, OUT_OF_SCOPE, Run, Tool, check_scope, object, parse, proxy, target};
use crate::agent::clip;
use crate::agent::trace::How;
use crate::agent::turn::STOPPED;
use crate::browser::{Agent, Doing, Key, Page, Press, Session};
use crate::core::SuiteContext;

const LIST: &str = "list_browser_tabs";
const NEW: &str = "new_browser_tab";
const CLOSE: &str = "close_browser_tab";
const NAVIGATE: &str = "navigate";
pub(in crate::agent) const READ: &str = "read_page";
pub(in crate::agent) const USE: &str = "use_page";
pub(in crate::agent) const HAND_OVER: &str = "hand_over_page";
/// Not for a background scan: nobody sees its pages, and a page can send of its own accord.
pub(in crate::agent) const ALL: [&str; 7] = [LIST, NEW, CLOSE, NAVIGATE, READ, USE, HAND_OVER];

/// The tabs one agent may have open at a time, so that it goes on in those it has.
const MAX_TABS: usize = 5;

/// Of a page's text in one result.
const MAX_TEXT: usize = 24_000;

pub(super) fn tools() -> Vec<Tool> {
    let tab = json!({"type": "integer", "description": "The number of the browser tab, from new_browser_tab or list_browser_tabs"});
    vec![
        Tool::new(
            LIST,
            Effect::Reads,
            "List the tabs of the suite's browser you can use, each with its number and what it shows: yours, and those the user has opened in this chat.",
            object(json!({}), &[]),
            |run, args| {
                parse::<Nothing>(args)?;
                let (session, me) = pages(run)?;
                Ok(listed(run, &session, &me))
            },
        ),
        Tool::new(
            NEW,
            Effect::Changes,
            &format!(
                "Open an empty tab in the suite's browser and get its number, by which every other call uses it. One tab does for most tasks: go on in it with \
                navigate, and open a second only to have two pages side by side. All tabs share the cookies. You may have {MAX_TABS}: close those you are done with."
            ),
            object(json!({}), &[]),
            |run, args| {
                parse::<Nothing>(args)?;
                new(run)
            },
        )
        .freely(),
        Tool::new(CLOSE, Effect::Changes, "Close a tab of yours in the suite's browser.", object(json!({"tab": tab}), &["tab"]), |run, args| close(run, &parse(args)?)).freely(),
        Tool::new(
            NAVIGATE,
            Effect::Sends,
            "Load an address in scope in a tab of the suite's browser, which runs the page's scripts, and read what it shows. Use it for what takes a real browser: a \
            page built by scripts, a login, a flow of several steps. For single requests send_request is quicker. The user watches the tab beside the chat. All it \
            requests is recorded, and the result gives the numbers; what is not in scope is blocked. Elements that can be used stand in the text with their \
            number, such as: [12] button \"Add to cart\".",
            object(json!({"tab": tab, "url": {"type": "string", "description": "http:// or https://, or back or forward"}}), &["tab", "url"]),
            |run, args| navigate(run, &parse(args)?),
        )
        .checked(|run, args| {
            let a: Navigate = parse(args)?;
            let (session, me) = pages(run)?;
            let page = find(&session, &me, a.tab)?;
            let what = match a.url.as_str() {
                BACK => "Go back one page",
                FORWARD => "Go forward one page",
                url => {
                    let (service, path) = target(url).ok_or(NOT_WEB)?;
                    return check_scope(run.ctx, &service, &path).map(|()| None);
                }
            };
            if !page.can_step(a.url == BACK)? {
                return Err(format!("Tab {} has no page to go {} to. Load an address in it.", page.id, a.url));
            }
            // Back is the way out of a page that is not the agent's to use.
            in_scope(run.ctx, &session, &page).or_else(|why| if a.url == BACK { Ok(()) } else { Err(why) })?;
            Ok(Some(format!("{what}\non {}", page.now().url)))
        }),
        Tool::new(
            READ,
            Effect::Reads,
            "Read what a tab of the suite's browser shows now, with the numbers of the elements that can be used.",
            object(json!({"tab": tab, "from_line": {"type": "integer", "description": "Where to go on in a long page"}}), &["tab"]),
            |run, args| read(run, &parse(args)?),
        ),
        Tool::new(
            USE,
            Effect::Sends,
            "Do one thing in a tab of the suite's browser, wait for what comes of it, and read the page again. click and fill and choose take an element by its number.",
            object(
                json!({
                    "tab": tab,
                    "action": {
                        "type": "string",
                        "enum": ["click", "fill", "choose", "press", "scroll_down", "scroll_up", "reload", "accept", "dismiss"],
                        "description": "fill replaces what a field holds; choose picks from a list; press strikes a key; reload loads the page again, and sends again the form it came from; accept and dismiss answer a message of the page"
                    },
                    "element": {"type": "integer", "description": "For click, fill and choose"},
                    "text": {"type": "string", "description": "What to fill in, the choice to pick, the key to press, such as Enter or Control+A, or the answer to a prompt"},
                }),
                &["tab", "action"],
            ),
            |run, args| act(run, &parse(args)?),
        )
        .checked(meant),
        Tool::new(
            HAND_OVER,
            Effect::Changes,
            "Ask the user to do something in a tab that is theirs to do, and wait until they hand it back: sign in, pass a CAPTCHA, enter a code. Never ask for \
            their password in the chat, nor fill in one they did not give you.",
            object(json!({"tab": tab, "why": {"type": "string", "description": "What to do, in one short sentence for the user"}}), &["tab", "why"]),
            |run, args| hand_over(run, &parse(args)?),
        )
        .freely(),
    ]
}

const NOT_WEB: &str = "Give a whole address: http:// or https://";

/// What `navigate` takes in place of an address.
const BACK: &str = "back";
const FORWARD: &str = "forward";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Nothing {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Close {
    tab: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Navigate {
    tab: u64,
    url: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Read {
    tab: u64,
    from_line: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Use {
    tab: u64,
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
    Reload,
    Accept,
    Dismiss,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HandOver {
    tab: u64,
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
    session.page(id).filter(|p| is_for(me, p) && !p.now().lost).ok_or_else(|| {
        let open: Vec<String> = usable(session, me).iter().map(|p| p.id.to_string()).collect();
        if open.is_empty() { format!("There is no tab {id}. Open one with {NEW}.") } else { format!("There is no tab {id}. Open are: {}.", open.join(", ")) }
    })
}

/// Those `me` may use, without what was lost with the browser.
fn usable(session: &Session, me: &Agent) -> Vec<Arc<Page>> {
    session.pages().into_iter().filter(|p| is_for(me, p) && !p.now().lost).collect()
}

/// A line for each tab `me` may use. Where the user has gone beyond the scope is not the agent's to know.
fn listed(run: &Run, session: &Session, me: &Agent) -> String {
    let front = session.shown().map(|p| p.id);
    let line = |p: Arc<Page>| {
        let now = p.now();
        let mut line = match allowed(run.ctx, session, &now.url) {
            _ if target(&now.url).is_none() => format!("Tab {}: {}", p.id, if now.loading { "still loading" } else { "empty" }),
            Ok(()) => format!("Tab {}: {} “{}”", p.id, clip(now.url, 300), clip(now.title, 100)),
            Err(_) => format!("Tab {}: a site that is not in scope", p.id),
        };
        for (is_so, note) in [(now.by_user, ", opened by the user"), (now.taken, ", which the user has now"), (front == Some(p.id), ", in front")] {
            line.push_str(if is_so { note } else { "" });
        }
        line
    };
    let lines: Vec<String> = usable(session, me).into_iter().map(line).collect();
    if lines.is_empty() { format!("No tab is open. Open one with {NEW}.") } else { lines.join("\n") }
}

/// Why the agent may not see the page where it is now. The user may have gone further with it than the scope.
fn in_scope(ctx: &SuiteContext, session: &Session, page: &Page) -> Result<(), String> {
    let now = page.now();
    if now.loading && target(&now.url).is_none() {
        return Err(format!("The tab is still loading its first page. Look at it again with {READ}."));
    }
    allowed(ctx, session, &now.url)
}

fn allowed(ctx: &SuiteContext, session: &Session, url: &str) -> Result<(), String> {
    let (service, path) = target(url).ok_or("The tab shows no site yet. Load one in it with navigate.")?;
    if session.is_free() {
        return Ok(());
    }
    // Where the user is with it goes to no model.
    check_scope(ctx, &service, &path).map_err(|why| if why == NO_SCOPE { why } else { format!("The tab shows a site that {OUT_OF_SCOPE}") })
}

fn wait_for_turn(run: &Run, page: &Page) -> Result<(), String> {
    if page.wait_for_turn(run.stopped) {
        return Ok(());
    }
    Err(if (run.stopped)() { STOPPED.into() } else { "The user has closed this tab.".into() })
}

/// What the user is asked about, in the words of the page; also shows them where in it.
fn meant(run: &Run, args: &Value) -> Result<Option<String>, String> {
    let a: Use = parse(args)?;
    let (session, me) = pages(run)?;
    let page = find(&session, &me, a.tab)?;
    in_scope(run.ctx, &session, &page)?;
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
        Action::Reload => ("Load the page again".into(), None),
    };
    page.point(Some(Doing { text: what.clone(), spot, asks: true }));
    Ok(Some(format!("{what}\non {}", page.now().url)))
}

/// A call of `use_page` was not carried out: the page is not to show any more what was asked about.
pub(in crate::agent) fn not_done(run: &Run, args: &Value) {
    if let (Ok((session, me)), Ok(a)) = (pages(run), parse::<Use>(args))
        && let Ok(page) = find(&session, &me, a.tab)
    {
        page.point(None);
    }
}

/// Before something is done: how long the history is, and the number of the newest page.
type Before = (usize, u64);

fn before(run: &Run, session: &Session) -> Before {
    (run.ctx.store().size(), session.pages().iter().map(|p| p.id).max().unwrap_or(0))
}

fn new(run: &Run) -> Result<String, String> {
    let (session, me) = pages(run)?;
    let own = usable(&session, &me).iter().filter(|p| !p.now().by_user).count();
    if own >= MAX_TABS {
        return Err(format!("You have {own} tabs open, and may have no more. Go on in one of them with {NAVIGATE}, or close one:\n{}", listed(run, &session, &me)));
    }
    let page = session.new_page(Some(me.clone()))?;
    let mut out = format!("Tab {} is open, and empty. Load a page in it with {NAVIGATE}.", page.id);
    if own > 0 {
        let _ = write!(out, "\n\nAll that are open; close those you are done with:\n{}", listed(run, &session, &me));
    }
    Ok(out)
}

fn close(run: &Run, a: &Close) -> Result<String, String> {
    let (session, me) = pages(run)?;
    let page = find(&session, &me, a.tab)?;
    let now = page.now();
    if now.by_user || now.taken {
        return Err(format!("Tab {} is the user's to close.", page.id));
    }
    session.close(page.id);
    Ok(format!("Tab {} is closed.", page.id))
}

/// Wait until the user has given the page back, if they have it. They may have gone elsewhere with it: what was to be done
/// in it is then not done, and this is what to say instead.
fn left(run: &Run, session: &Session, page: &Page) -> Result<Option<String>, String> {
    if !page.now().taken {
        return Ok(None);
    }
    wait_for_turn(run, page)?;
    page.point(None);
    Ok(Some(format!(
        "The user had this tab until now, so this was not done. Call it again if it is still to be. This is how they left it.\n\n{}",
        told(run, session, page, 0).unwrap_or_else(|why| why)
    )))
}

fn navigate(run: &Run, a: &Navigate) -> Result<String, String> {
    let (session, me) = pages(run)?;
    let page = find(&session, &me, a.tab)?;
    if let Some(left) = left(run, &session, &page)? {
        return Ok(left);
    }
    let before = before(run, &session);
    match a.url.as_str() {
        BACK | FORWARD => page.step(a.url == BACK),
        url => page.go(url),
    }
    page.point(None);
    done(run, &session, &me, &page, before)
}

fn act(run: &Run, a: &Use) -> Result<String, String> {
    let (session, me) = pages(run)?;
    let page = find(&session, &me, a.tab)?;
    if let Some(left) = left(run, &session, &page)? {
        return Ok(left);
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
        Action::Reload => {
            page.reload();
            Ok(())
        }
        Action::Accept | Action::Dismiss => {
            page.answer_dialog(a.action == Action::Accept, a.text.as_deref());
            Ok(())
        }
    };
    let result = done_it.and_then(|()| done(run, &session, &me, &page, before));
    page.point(None);
    result
}

fn read(run: &Run, a: &Read) -> Result<String, String> {
    let (session, me) = pages(run)?;
    let page = find(&session, &me, a.tab)?;
    wait_for_turn(run, &page)?;
    if page.now().loading {
        page.settle(run.stopped);
    }
    told(run, &session, &page, a.from_line.unwrap_or(0))
}

fn hand_over(run: &Run, a: &HandOver) -> Result<String, String> {
    let (session, me) = pages(run)?;
    let page = find(&session, &me, a.tab)?;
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
    // What the page opened meanwhile was the user's for as long as the page was.
    session.pages().iter().filter(|p| p.id > before.1 && p.opener == Some(page.id) && p.now().taken).for_each(|p| p.hand_back(false));
    let said = if page.now().skipped { "The user did not do this, and gave the page back." } else { "The user has given the page back." };
    Ok(format!("{said}\n\n{}", done(run, &session, &me, &page, before).unwrap_or_else(|why| why)))
}

/// Wait for what came of it, note where it went, and tell the agent.
fn done(run: &Run, session: &Session, me: &Agent, page: &Arc<Page>, (before, newest): Before) -> Result<String, String> {
    page.settle(run.stopped);
    let mut out = String::new();
    // What it has opened by this is its own, also from a tab of the user's, and the last of it is what it is to see.
    let opened: Vec<_> = session.pages().into_iter().filter(|p| p.id > newest && p.opener == Some(page.id) && is_for(me, p) && !p.now().taken).collect();
    opened.iter().for_each(|p| p.give_to(me));
    if let Some(last) = opened.last() {
        let ids: Vec<String> = opened.iter().map(|p| format!("tab {}", p.id)).collect();
        let _ = writeln!(out, "This opened {}. Tab {} is shown here; tab {} is still open. Use {CLOSE} on what you are done with.", ids.join(", "), last.id, page.id);
    }
    if let Some(last) = opened.last() {
        last.settle(run.stopped);
    }
    let store = run.ctx.store();
    let port = session.port();
    let new: Vec<_> = (before..store.size()).filter_map(|i| store.get(i)).filter(|e| Some(e.listener_port()) == port).collect();
    if let Some(first) = new.first() {
        run.visited(first, How::Sent, new.len() as u64, new.iter().map(|e| e.number()).collect());
    }
    let page = opened.last().unwrap_or(page);
    if let (Some(first), Some(last)) = (new.first(), new.last()) {
        // They share the port their requests are recorded under.
        let by = if session.pages().len() > 1 { " by all tabs of this chat" } else { "" };
        let _ = match new.len() {
            1 => writeln!(out, "Recorded{by}: request #{}", first.number()),
            n => writeln!(out, "Recorded{by}: {n} requests, #{} to #{}", first.number(), last.number()),
        };
    }
    if session.page(page.id).is_none() {
        return Ok(format!("{out}Tab {} has been closed, by the user or by itself.", page.id));
    }
    let now = page.now();
    if let Some(host) = session.outside(&now.url) {
        // Where a page leads is no more the agent's to reach than what it names itself.
        let way = if now.back { "Go back with navigate" } else { "Load another address in it with navigate, or close it" };
        return Ok(format!("{out}Tab {} was led to {host}, which is not in scope, and nothing was sent there. {way}, or ask the user to add it.", page.id));
    }
    match told(run, session, page, 0) {
        Ok(told) => Ok(out + &told),
        Err(why) => Err(out + &why),
    }
}

/// The page as text, from the line `from`.
fn told(run: &Run, session: &Session, page: &Page, from: usize) -> Result<String, String> {
    // What the user types in a page they have taken is not the agent's to read.
    wait_for_turn(run, page)?;
    let now = page.now();
    let mut out = format!("Tab {}: {}\n", page.id, now.url);
    let empty = target(&now.url).is_none();
    if !empty {
        in_scope(run.ctx, session, page)?;
    }
    if now.loading {
        out.push_str(if session.held(page) {
            "The user holds back the request for the page in Proxy > Intercept; it goes on when they forward it.\n"
        } else {
            "The page is still loading.\n"
        });
    }
    let blocked = session.blocked();
    if !blocked.is_empty() {
        let _ = writeln!(out, "Blocked, not in scope: {}", blocked.iter().map(|b| b.host.as_str()).collect::<Vec<_>>().join(", "));
    }
    if let Some(note) = &now.note {
        let _ = writeln!(out, "{note}");
    }
    if let Some(why) = &now.failed {
        // What the tab shows now is the browser's own word on it.
        let _ = write!(out, "It did not load: {why}");
        return Ok(out);
    }
    if let Some(dialog) = &now.dialog {
        let _ = write!(out, "The page shows a message ({}) and waits: “{}”\nAnswer it with use_page: accept or dismiss.", dialog.kind, dialog.text);
        return Ok(out);
    }
    if now.wants_file.is_some() {
        let _ = writeln!(out, "The page asks for a file. Only the user can choose one: hand it over.");
    }
    if empty {
        // The first address may be held back or slow, or a download, which leaves the tab as it was.
        out.push_str("It shows no site so far.");
        return Ok(out);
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
