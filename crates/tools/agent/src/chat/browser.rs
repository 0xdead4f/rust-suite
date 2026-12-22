//! The browser beside the conversation: the pages of the chat, which its agent opens and works in, and which the user can
//! watch, use and take over. The pages themselves are `rustsuite_core::browser`'s.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::base::ResizableState;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::popover::Popover;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rustsuite_core::agent::chats::{self, Attachment, State};
use rustsuite_core::agent::clip;
use rustsuite_core::agent::mcp_client::written_out;
use rustsuite_core::browser::{Blocked, Browser, Now, Page, Session};
use rustsuite_core::core::{HttpService, rooted, split_url};
use rustsuite_core::proxy::{BrowserFlags, EmbeddedBrowser, InterceptAction, ProxyServer};
use rustsuite_ui::browser_fetch::{self, Arrived, Fetch};
use rustsuite_ui::file_chooser::FileChooser;
use rustsuite_ui::glyphs::{self, Cap, Glyph, IconButton, Join};
use rustsuite_ui::page_view::{Hands, PageView, ToAddress};
use rustsuite_ui::theme::{RADIUS, palette};
use rustsuite_ui::ui::{self, DialogKind, UiFont as _};
use rustsuite_ui::{bridge, empty_state, settings_dialog, shell};

use super::{Chat, folds};

const TITLE: &str = "Browser";
const ABOUT: &str = "Pages open here through the proxy, so every request lands in HTTP history. The agent uses this browser when you \
    ask it to look at a site, and you can take a page over at any time.";
/// Narrower than this, the list of chats gives its room to the browser.
const ROOM_FOR_LIST: f32 = 1180.;
/// Narrower than this, so does the conversation.
const ROOM_FOR_BOTH: f32 = 820.;
/// Of a page that is attached to a question.
const MAX_ATTACHED: usize = 60_000;

pub struct Pages {
    /// The chats whose pages are on show, "" for the one that has not begun.
    open: HashSet<String>,
    /// The number of the last page any agent has opened: the browser comes up by itself for the next.
    last: u64,
    /// Those that wait for the user to do something in them.
    asking: HashSet<u64>,
    pub(super) view: Option<Entity<PageView>>,
    /// The mouse went down on the address while something else had the focus.
    entered: bool,
    address: Entity<InputState>,
    /// What the address was last set to.
    written: String,
    whole: bool,
    /// The chat that the next four are of, and a number that is another once they are of another.
    of: String,
    era: usize,
    /// Whether the address is typed for a new page.
    fresh: bool,
    /// An address the user asked for that is not in scope.
    outside: Option<String>,
    opening: bool,
    /// What could not be opened, and why.
    failed: Option<(String, String)>,
    fetch: Entity<Fetch>,
    pub(super) divider: Entity<ResizableState>,
    /// Whether the browser is listened to: the proxy may start after the tab is there.
    heard: bool,
    look_again: Task<()>,
}

impl Pages {
    pub fn new(window: &mut Window, cx: &mut Context<Chat>) -> Self {
        let address = cx.new(|cx| ui::field_state("", window, cx).placeholder("Type an address in scope"));
        cx.subscribe_in(&address, window, |v, state, e: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = e {
                let typed = state.read(cx).value().to_string();
                v.go_to_typed(&typed, window, cx);
            }
        })
        .detach();
        let fetch = browser_fetch::shared(cx);
        cx.observe(&fetch, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(&fetch, window, |v, _, _: &Arrived, _, cx| {
            if let Some((url, _)) = v.pages.failed.take() {
                v.open_page(url, cx);
            }
        })
        .detach();
        Pages {
            open: HashSet::new(),
            last: 0,
            asking: HashSet::new(),
            view: None,
            entered: false,
            address,
            written: String::new(),
            whole: false,
            of: String::new(),
            era: 0,
            fresh: false,
            outside: None,
            opening: false,
            failed: None,
            fetch,
            divider: ui::divider(cx),
            heard: false,
            look_again: Task::ready(()),
        }
    }

    /// What was typed is for this chat no more, nor is what comes of it.
    pub(super) fn leave(&mut self) {
        self.era += 1;
        (self.fresh, self.outside, self.opening, self.failed) = (false, None, false, None);
    }
}

/// What goes on in the browser of a chat.
pub(super) struct Browsing {
    /// How many pages it has open.
    pub pages: usize,
    /// Whether the agent is at work in one of them.
    pub driven: bool,
    /// Whether it waits for the user to do something in one.
    pub asks: bool,
}

impl Browsing {
    pub fn told(&self) -> String {
        let pages = if self.pages == 1 { "1 page open".into() } else { format!("{} pages open", self.pages) };
        match self {
            Browsing { asks: true, .. } => format!("{pages}, the agent needs you there"),
            Browsing { driven: true, .. } => format!("{pages}, the agent is at work there"),
            _ => pages,
        }
    }
}

/// How the user and the agent share a page.
struct Turn {
    hands: Hands,
    /// The agent is at work and leaves the page to the user.
    waits: bool,
}

impl Chat {
    fn server(&self) -> Option<Arc<ProxyServer>> {
        self.agent.ctx.tools().iter().find_map(|t| t.proxy_server())
    }

    fn browser(&self) -> Option<Arc<Browser>> {
        self.server().map(|s| s.browser().clone())
    }

    /// The pages of the chat `id` that are open, by what goes on in them; nothing without any.
    pub(super) fn browsing(&self, id: &str) -> Option<Browsing> {
        let open: Vec<Now> = self.browser()?.find(id)?.pages().iter().map(|page| page.now()).filter(|now| !now.lost).collect();
        let turns = || open.iter().map(|now| (now, self.turn(now)));
        let (driven, asks) = (turns().any(|(_, turn)| turn.hands != Hands::User), turns().any(|(now, turn)| turn.waits && now.asked.is_some()));
        (!open.is_empty()).then_some(Browsing { pages: open.len(), driven, asks })
    }

    /// Close the pages of the chat `id`. Its cookies are kept.
    pub(super) fn close_pages(&self, id: &str) {
        if let Some(session) = self.browser().and_then(|browser| browser.find(id)) {
            session.pages().iter().for_each(|page| session.close(page.id));
        }
    }

    /// Put the chat `id` on show with its browser.
    pub(super) fn show_pages(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.pages.open.insert(id.clone());
        self.show(Some(id), window, cx);
    }

    /// The chat whose pages these are: of a subagent's, the one it works for.
    pub(super) fn root(&self) -> String {
        self.shown.errand.as_ref().map(|errand| errand.of.clone()).or(self.open.clone()).unwrap_or_default()
    }

    fn session(&self) -> Option<Arc<Session>> {
        self.browser()?.find(&self.root())
    }

    /// Another chat may have come on show.
    pub(super) fn follow_pages(&mut self) {
        let root = self.root();
        if self.pages.of != root {
            self.pages.of = root;
            self.pages.leave();
        }
    }

    /// The page on show, unless an address for a new one is being typed.
    fn page(&self) -> Option<Arc<Page>> {
        self.session()?.shown().filter(|_| !self.pages.fresh)
    }

    /// Call it whenever the tab is drawn.
    pub(super) fn hear_browser(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(browser) = self.browser() else { return };
        browser.set_scale(window.scale_factor());
        if !std::mem::replace(&mut self.pages.heard, true) {
            let changes = bridge::connect_in(window, cx, Self::pages_changed);
            browser.listen(move |id| {
                changes.post(id.to_string());
            });
        }
    }

    fn pages_changed(&mut self, chats: Vec<String>, _: &mut Window, cx: &mut Context<Self>) {
        let Some(browser) = self.browser() else { return };
        for id in chats.into_iter().collect::<HashSet<_>>() {
            for page in browser.find(&id).iter().flat_map(|s| s.pages()) {
                let now = page.now();
                let new = now.agent.is_some() && page.id > self.pages.last;
                if new {
                    self.pages.last = page.id;
                }
                let asks = now.asked.is_some() && self.pages.asking.insert(page.id);
                if now.asked.is_none() {
                    self.pages.asking.remove(&page.id);
                }
                if new || asks {
                    self.pages.open.insert(id.clone());
                    if id == self.root() {
                        self.pages.fresh = false;
                    }
                }
                if asks {
                    shell::badge_tool(crate::NAME, cx);
                }
            }
        }
        if let Some(view) = &self.pages.view {
            view.update(cx, |_, cx| cx.notify());
        }
        cx.notify();
    }

    /// The chat `id` has begun: what was opened before it is its own.
    pub(super) fn begin_pages(&mut self, id: &str) {
        if let Some(browser) = self.browser() {
            if self.open.is_none() {
                browser.begin(id);
                self.pages.of = id.into();
                if self.pages.open.remove("") {
                    self.pages.open.insert(id.into());
                }
            }
            // The agent would wait for what the user has long done with.
            browser.find(id).iter().flat_map(|s| s.pages()).filter(|p| p.now().taken).for_each(|p| p.hand_back(false));
        }
    }

    pub(super) fn browser_open(&self) -> bool {
        self.pages.open.contains(&self.root())
    }

    /// Whether the list of chats, and the conversation too, make room for the browser.
    pub(super) fn crowded(&self, window: &Window) -> (bool, bool) {
        let width = f32::from(window.viewport_size().width);
        let open = self.browser_open() && self.findings.is_none();
        (open && width < ROOM_FOR_LIST, open && width < ROOM_FOR_BOTH)
    }

    pub(super) fn toggle_browser(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.root();
        if !self.pages.open.remove(&root) {
            self.pages.open.insert(root);
            if self.page().is_none() {
                self.pages.address.update(cx, |a, cx| a.focus(window, cx));
            }
        }
    }

    pub(super) fn browser_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette();
        let open = self.browser_open();
        let used = self.browsing(&self.root());
        let tip = if open { "Hide the browser" } else { "Show the browser" };
        let tip = used.as_ref().map_or_else(|| tip.to_string(), |used| format!("{tip}: {}", used.told()));
        let button = ui::button_tip("agent-browser-toggle", TITLE, &tip).icon(glyph(if open { p.accent } else { p.icon })).on_click(cx.listener(|v, _, window, cx| {
            v.toggle_browser(window, cx);
            cx.notify();
        }));
        let dot = used.map(|used| div().absolute().top(px(2.)).right(px(2.)).size(px(6.)).rounded_full().bg(if used.driven || used.asks { p.accent } else { p.ok }));
        div().relative().flex_none().child(button).children(dot)
    }

    // Going somewhere.

    /// What was typed as an address; without a scheme, the scope says which.
    fn address(&self, typed: &str) -> Option<String> {
        let typed = typed.trim();
        if typed.is_empty() || typed.contains(char::is_whitespace) {
            return None;
        }
        if typed.contains("://") {
            return HttpService::parse(typed).filter(|_| typed.starts_with("http")).map(|_| typed.into());
        }
        let [secure, plain] = ["https", "http"].map(|scheme| format!("{scheme}://{typed}"));
        let within =
            |url: &String| HttpService::parse(url).is_some_and(|s| self.agent.ctx.scope().is_in_scope(&s, rooted(split_url(url).map_or("", |(_, _, rest)| rest)).as_str()));
        HttpService::parse(&secure)?;
        Some(if within(&plain) && !within(&secure) { plain } else { secure })
    }

    fn go_to_typed(&mut self, typed: &str, window: &mut Window, cx: &mut Context<Self>) {
        match self.address(typed) {
            Some(url) => self.go_to(url, window, cx),
            None => ui::message_dialog(window, cx, DialogKind::Info, TITLE, "Type the address of a page, such as shop.example/login."),
        }
    }

    fn go_to(&mut self, url: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(browser) = self.browser() else {
            return ui::message_dialog(window, cx, DialogKind::Warning, TITLE, "The proxy is not running, so no page can be opened.");
        };
        self.pages.failed = None;
        // The page has the keys next, and the address is selected by the next click.
        match &self.pages.view {
            Some(view) => view.focus_handle(cx).focus(window, cx),
            None => window.blur(cx),
        }
        if browser.chat(&self.root()).outside(&url).is_some() {
            self.pages.outside = Some(url);
            return cx.notify();
        }
        self.pages.outside = None;
        match self.page().filter(|p| !p.now().lost && self.turn(&p.now()).hands == Hands::User) {
            Some(page) => page.go(&url),
            None => self.open_page(url, cx),
        }
        cx.notify();
    }

    /// Open it in a new page. The browser may have to start first.
    fn open_page(&mut self, url: String, cx: &mut Context<Self>) {
        let Some(browser) = self.browser().filter(|_| !self.pages.opening) else { return };
        let session = browser.chat(&self.root());
        self.when_made(url.clone(), move || session.open(&url, None), cx);
    }

    fn when_made(&mut self, url: String, make: impl FnOnce() -> Result<Arc<Page>, String> + Send + 'static, cx: &mut Context<Self>) {
        self.pages.opening = true;
        self.pages.failed = None;
        let era = self.pages.era;
        let done = bridge::connect(cx, move |v: &mut Self, made: Vec<Option<String>>, cx| {
            if v.pages.era != era {
                return;
            }
            v.pages.opening = false;
            match made.into_iter().flatten().next() {
                Some(why) => v.pages.failed = Some((url.clone(), why)),
                None => v.pages.fresh = false,
            }
            cx.notify();
        });
        // Not on a thread of the executor: a browser that does not answer would hold it for long.
        std::thread::spawn(move || done.post(make().err()));
    }

    // Whose turn it is.

    fn turn(&self, now: &Now) -> Turn {
        let state = |id: &str| self.agent.chats.with(id, chats::Chat::state).unwrap_or(State::Idle);
        let Some(state) = now.agent.as_ref().map(|agent| state(&agent.chat)).filter(|s| *s != State::Idle) else {
            return Turn { hands: Hands::User, waits: false };
        };
        let asks = state == State::Waiting && now.doing.as_ref().is_some_and(|d| d.asks);
        let hands = if now.taken {
            Hands::User
        } else if asks {
            Hands::Asking
        } else {
            Hands::Agent
        };
        Turn { hands, waits: now.taken }
    }

    // What is drawn.

    /// The browser, while it is on show.
    pub(super) fn browser_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.browser_open() || self.findings.is_some() {
            self.pages.view = None;
            return None;
        }
        let p = palette();
        let (session, page) = (self.session(), self.page());
        if self.pages.view.as_ref().map(|v| v.read(cx).page().id) != page.as_ref().map(|p| p.id) {
            self.pages.view = page.clone().map(|page| {
                let view = cx.new(|cx| PageView::new(page, window, cx));
                cx.subscribe_in(&view, window, |v, _, _: &ToAddress, window, cx| v.type_address(window, cx)).detach();
                view
            });
            self.pages.outside = None;
        }
        let now = page.as_ref().map(|p| p.now()).unwrap_or_default();
        self.write_address(&now, window, cx);
        let turn = self.turn(&now);
        if let Some(view) = &self.pages.view {
            view.update(cx, |v, cx| v.set(turn.hands, self.pages.whole, cx));
        }
        // Whether a request is held back is nowhere told of.
        if now.loading {
            self.pages.look_again = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(500)).await;
                this.update(cx, |_, cx| cx.notify()).ok();
            });
        }
        let driven = matches!(turn.hands, Hands::Agent | Hands::Asking);
        let area = self.area(session.as_ref(), page.as_ref(), &now, cx);
        Some(
            div()
                .id("agent-browser")
                .role(Role::Group)
                .aria_label(TITLE)
                .size_full()
                .flex()
                .flex_col()
                .bg(p.bg)
                .border_l_1()
                .border_color(ui::grid())
                .child(self.tabs(session.as_ref(), page.as_ref(), window, cx))
                .child(self.address_bar(session.as_ref(), page.as_ref(), &now, driven, cx))
                .child(
                    // The frame lies over the page: beside it, it would lay the page out anew each time.
                    div().flex_1().min_h_0().relative().child(area).when(driven, |d| d.child(div().absolute().inset_0().border_2().border_color(p.accent))),
                )
                .children(self.page_bar(session.as_ref(), page.as_ref(), &now, &turn, cx))
                .into_any_element(),
        )
    }

    fn type_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pages.address.update(cx, |a, cx| {
            let all = 0..a.value().len();
            a.focus(window, cx);
            a.set_selected_range(all, cx);
        });
    }

    /// The address follows the page, but for what is being typed in it.
    fn write_address(&mut self, now: &Now, window: &mut Window, cx: &mut Context<Self>) {
        let url = self.pages.outside.clone().unwrap_or_else(|| if now.going.is_empty() { now.url.clone() } else { now.going.clone() });
        let url = if self.pages.fresh { String::new() } else { url };
        if url != self.pages.written {
            self.pages.written = url.clone();
            self.pages.address.update(cx, |a, cx| a.set_value(url, window, cx));
        }
    }

    fn tabs(&self, session: Option<&Arc<Session>>, shown: Option<&Arc<Page>>, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = palette();
        let tabs: Vec<AnyElement> = session.iter().flat_map(|s| s.pages()).map(|page| self.tab(&page, shown.is_some_and(|s| s.id == page.id), window, cx)).collect();
        let new = self.pages.fresh.then(|| {
            tab_shape(("agent-page-new", 0usize), true).child(div().truncate().child(ui::text("New page"))).child(glyphs::button(
                "agent-page-new-close",
                glyphs::cross(12., p.icon),
                "Close",
                ui::act(cx, |v: &mut Self, _, _| v.pages.fresh = false),
            ))
        });
        let add = glyphs::button(
            "agent-page-add",
            glyphs::plus(14., p.icon),
            "New page",
            ui::act(cx, |v: &mut Self, window, cx| {
                (v.pages.fresh, v.pages.failed, v.pages.outside) = (true, None, None);
                v.pages.address.update(cx, |a, cx| a.focus(window, cx));
            }),
        )
        .role(Role::Button)
        .aria_label("New page");
        let close = glyphs::button("agent-browser-close", glyphs::cross(16., p.icon), "Close the browser", ui::act(cx, Self::toggle_browser))
            .role(Role::Button)
            .aria_label("Close the browser");
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(2.))
            .h(px(ui::tall(32.)))
            .px(px(6.))
            .border_b_1()
            .border_color(ui::grid())
            .plain_font()
            .text_color(p.text)
            .child(div().id("agent-page-tabs").role(Role::TabList).flex().items_center().gap(px(2.)).min_w_0().overflow_x_scroll().children(tabs).children(new))
            .child(add)
            .child(div().flex_1())
            .children(shown.map(|page| self.menu(page, cx)))
            .child(close)
    }

    fn tab(&self, page: &Arc<Page>, on: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let (p, now, id) = (palette(), page.now(), page.id);
        let title = if now.title.is_empty() { "New page".to_string() } else { written_out(&now.title) };
        let mark = if now.loading {
            Some(folds::busy().into_any_element())
        } else {
            now.agent.is_some().then(|| glyphs::sparkle(12., if self.turn(&now).hands == Hands::User { p.muted } else { p.accent }).into_any_element())
        };
        let close = cx.listener(move |v: &mut Self, _: &ClickEvent, _, cx| {
            // The tab under it is not chosen by this.
            cx.stop_propagation();
            if let Some(session) = v.session() {
                session.close(id);
            }
            cx.notify();
        });
        let close =
            IconButton::new(("agent-page-close", id), glyphs::cross(12., p.icon)).tip("Close this page").on_click(close).role(Role::Button).aria_label(format!("Close {title}"));
        let tab =
            ui::tab_stop(tab_shape(("agent-page", id), on), true, true).role(Role::Tab).aria_label(title.clone()).aria_selected(on).on_click(cx.listener(move |v, _, _, cx| {
                v.pages.fresh = false;
                v.pages.outside = None;
                if let Some(session) = v.session() {
                    session.show(id);
                }
                cx.notify();
            }));
        ui::observed(tab, None, true, window, cx)
            .children(mark)
            .child(div().min_w_0().truncate().child(ui::text(title)))
            .children(now.agent.and_then(|a| a.name).map(|name| folds::pill(written_out(&name), p.muted)))
            .children(now.asked.map(|_| folds::pill("Needs you", p.accent)))
            .child(close)
            .into_any_element()
    }

    fn menu(&self, page: &Arc<Page>, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (me, page, whole, relax) = (cx.entity().downgrade(), page.clone(), self.pages.whole, self.agent.ctx.settings().get_bool(BrowserFlags::RELAX_KEY, true));
        let (server, session) = (self.server(), self.session());
        let build = move |menu: PopupMenu, _: &mut Window, _: &mut Context<PopupMenu>| {
            let (me, shot, server, url, session) = (me.clone(), page.clone(), server.clone(), page.now().url, session.clone());
            menu.item(PopupMenuItem::new("Show at desktop width").checked(whole).on_click(move |_, _, cx| {
                me.update(cx, |v, cx| {
                    v.pages.whole = !whole;
                    cx.notify();
                })
                .ok();
            }))
            .item(PopupMenuItem::new("Open in a browser window").on_click(move |_, window, cx| {
                let (Some(server), url) = (server.clone(), url.clone()) else { return };
                let failed = cx.background_executor().spawn(async move { EmbeddedBrowser::launch(&server, Some(&url), relax) });
                tell_failure(failed, window, cx);
            }))
            .item(PopupMenuItem::new("Save a screenshot").on_click(move |_, window, cx| save_screenshot(shot.clone(), window, cx)))
            .item(PopupMenuItem::new("Clear cookies and storage").on_click(move |_, _, _| {
                if let Some(session) = &session {
                    session.clear_data();
                }
            }))
            .separator()
            .item(PopupMenuItem::new("Browser settings").on_click(|_, window, cx| settings_dialog::open(Some(window), Some("Browser"), cx)))
        };
        IconButton::new("agent-page-menu", glyphs::kebab(16., palette().icon)).tip("More").role(Role::Button).aria_label("More").dropdown_menu(build)
    }

    fn address_bar(&self, session: Option<&Arc<Session>>, page: Option<&Arc<Page>>, now: &Now, driven: bool, cx: &mut Context<Self>) -> Div {
        let p = palette();
        let step = |id: &'static str, glyph: fn(Hsla) -> Glyph, tip: &'static str, on: bool, act: fn(&Arc<Page>)| {
            let to = page.cloned();
            let on = on && !driven;
            let button = IconButton::new(id, glyph(if on { p.icon } else { p.disabled_text.opacity(0.5) })).tip(tip).role(Role::Button).aria_label(tip);
            if on { button.on_click(move |_, _, _| to.iter().for_each(act)) } else { button.cursor_default() }
        };
        let back = step("agent-page-back", |c| glyphs::arrow(16., c, 3), "Back", now.back, |p| p.step(true));
        let forward = step("agent-page-forward", |c| glyphs::arrow(16., c, 0), "Forward", now.forward, |p| p.step(false));
        let reload = if now.loading {
            step("agent-page-stop", |c| glyphs::cross(14., c), "Stop loading", true, |p| p.stop())
        } else {
            step("agent-page-reload", |c| glyphs::restore(14., c), "Load it again", page.is_some() && !now.lost, |p| p.reload())
        };
        let at = self.pages.outside.as_ref().unwrap_or(&now.url);
        let scope = session.filter(|_| !at.is_empty() && !self.pages.fresh).map(|_| {
            if self.within(at) {
                div().flex().items_center().gap(px(3.)).text_color(p.ok).child(glyphs::tick(12., p.ok)).child(ui::text("In scope"))
            } else {
                div().text_color(p.muted).child(ui::text("Not in scope"))
            }
        });
        let attach = page.filter(|_| !now.lost && self.shown.errand.is_none()).map(|page| {
            let page = page.clone();
            ui::button_tip("agent-page-attach", "Attach page", "Attach what the page shows to the question")
                .on_click(cx.listener(move |_, _, window, cx| attach(page.clone(), window, cx)))
        });
        // As in any browser, the first click into the address selects it, unless a part of it was dragged over.
        let address = div()
            .id("agent-page-address")
            .flex_1()
            .min_w_0()
            .capture_any_mouse_down(cx.listener(|v, _, window, cx| v.pages.entered = !v.pages.address.read(cx).focus_handle(cx).is_focused(window)))
            .capture_any_mouse_up(cx.listener(|v, _, window, cx| {
                if std::mem::take(&mut v.pages.entered) {
                    cx.defer_in(window, |v, window, cx| {
                        if v.pages.address.read(cx).selected_range().is_empty() {
                            v.type_address(window, cx);
                        }
                    });
                }
            }))
            .child(ui::field(&self.pages.address).readonly(driven).aria_label("Address"))
            .test_support();
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.))
            .h(px(ui::tall(34.)))
            .px(px(6.))
            .border_b_1()
            .border_color(ui::grid())
            .plain_font()
            .child(back)
            .child(forward)
            .child(reload)
            .child(address)
            .children(scope.map(|s| s.flex_none().px(px(4.))))
            .children(attach)
    }

    fn within(&self, url: &str) -> bool {
        HttpService::parse(url).is_some_and(|s| self.agent.ctx.scope().is_in_scope(&s, rooted(split_url(url).map_or("", |(_, _, rest)| rest)).as_str()))
    }

    /// The page, or what there is to say in its place.
    fn area(&self, session: Option<&Arc<Session>>, page: Option<&Arc<Page>>, now: &Now, cx: &mut Context<Self>) -> AnyElement {
        let p = palette();
        let failed = self.pages.failed.as_ref();
        if self.pages.fetch.read(cx).is_running() || failed.is_some_and(|(_, why)| why == EmbeddedBrowser::NO_BROWSER) {
            let title = if self.pages.fetch.read(cx).is_running() { "Downloading browser" } else { "The browser is not installed yet" };
            return notice(title, Fetch::offer(&self.pages.fetch, &self.agent.ctx, cx), Vec::new());
        }
        let outside = self.pages.outside.clone().or_else(|| Some(now.url.clone())).and_then(|url| Some((session?.outside(&url)?, url)));
        if let Some((host, url)) = outside.filter(|_| !now.lost && !self.pages.fresh || self.pages.outside.is_some()) {
            return self.out_of_scope(host, url, cx);
        }
        if let Some((url, why)) = failed {
            let url = url.clone();
            let again = ui::primary_button("agent-page-retry", "Try again", None).on_click(cx.listener(move |v, _, _, cx| v.open_page(url.clone(), cx)));
            return notice("The page could not be opened", ui::text(why.clone()), vec![again.into_any_element()]);
        }
        if self.pages.opening {
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .plain_font()
                .text_color(p.muted)
                .child(folds::busy())
                .child(ui::text("Opening the page..."))
                .into_any_element();
        }
        let (Some(page), Some(view)) = (page, &self.pages.view) else {
            // A host in scope that the history knows.
            let known = self.agent.ctx.store().all().iter().rev().map(|e| e.service().clone()).find(|s| self.within(&format!("{}/", s.url())));
            let open = known.map(|service| {
                let url = format!("{}/", service.url());
                ui::button("agent-page-first", &format!("Open {}", service.host()))
                    .on_click(cx.listener(move |v, _, window, cx| v.go_to(url.clone(), window, cx)))
                    .into_any_element()
            });
            return empty_state::general(None, 16., TITLE, ABOUT, 320., p.content, open.into_iter().collect()).logo().into_any_element();
        };
        if now.lost {
            let (session, id, url) = (session.cloned(), page.id, now.url.clone());
            let again = ui::primary_button("agent-page-reopen", "Open it again", None).on_click(cx.listener(move |v, _, _, cx| {
                if let Some(session) = session.clone() {
                    v.when_made(url.clone(), move || session.reopen(id), cx);
                }
                cx.notify();
            }));
            let text = "RustSuite's browser ended while this page was open. Its requests are still in HTTP history. Cookies of this chat are kept.";
            return notice("The page has stopped", ui::text(text), vec![again.into_any_element()]);
        }
        if let Some(why) = now.failed.clone().filter(|_| !now.loading) {
            let to = page.clone();
            let again = ui::primary_button("agent-page-again", "Try again", None).on_click(move |_, _, _| {
                let now = to.now();
                to.go(if now.going.is_empty() { &now.url } else { &now.going });
            });
            return notice("The page did not load", ui::text(why), vec![again.into_any_element()]);
        }
        let held = session.filter(|s| s.held(page)).map(|_| self.held(cx));
        div().size_full().relative().child(view.clone()).children(held).into_any_element()
    }

    fn out_of_scope(&self, host: String, url: String, cx: &mut Context<Self>) -> AnyElement {
        let typed = self.pages.outside.is_some();
        let (scoped, own) = (url.clone(), url);
        let add = ui::primary_button("agent-page-scope", "Add to scope", None).on_click(cx.listener(move |v, _, window, cx| {
            if let Some(service) = HttpService::parse(&scoped) {
                v.agent.ctx.scope().include_url(&service, None, true);
                v.agent.ctx.scope_changed();
                v.go_to(scoped.clone(), window, cx);
            }
        }));
        let to = host.clone();
        let mine = ui::button_tip("agent-page-mine", "Open it myself", "The agent still cannot use it").on_click(cx.listener(move |v, _, window, cx| {
            if let Some(browser) = v.browser() {
                browser.chat(&v.root()).allow(&to);
                v.go_to(own.clone(), window, cx);
            }
        }));
        let back = ui::button("agent-page-leave", "Go back").on_click(cx.listener(move |v, _, _, cx| {
            v.pages.outside = None;
            if let Some(page) = v.page().filter(|_| !typed) {
                page.step(true);
            }
            cx.notify();
        }));
        let text = "Nothing was sent there. The agent uses only pages in scope. Add the site if you may test it, or open it for yourself, such as to sign in.";
        notice(&format!("{host} is not in scope"), ui::text(text), vec![add.into_any_element(), mine.into_any_element(), back.into_any_element()])
    }

    /// Over the page: its request waits for the user in Intercept.
    fn held(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = ui::button("agent-page-intercept", "Go to Intercept").on_click(|_, _, cx| {
            shell::select_tool("proxy", cx);
            shell::select_tab("proxy", "Intercept", cx);
        });
        let forward = ui::primary_button("agent-page-forward-it", "Forward it", None).on_click(cx.listener(|v, _, _, cx| {
            // As it came: what is edited is forwarded where it is edited.
            if let Some(held) = v.server().and_then(|s| s.intercept_queue().current()) {
                held.resolve(InterceptAction::Forward, None);
            }
            cx.notify();
        }));
        let text = "Interception is on, so the request for this page waits for you there. The page goes on loading once you forward it.";
        div().absolute().inset_0().occlude().child(notice("Held in Proxy > Intercept", ui::text(text), vec![look.into_any_element(), forward.into_any_element()]))
    }

    /// Under the page: whose it is, what the agent does in it, and what it has sent.
    fn page_bar(&self, session: Option<&Arc<Session>>, page: Option<&Arc<Page>>, now: &Now, turn: &Turn, cx: &mut Context<Self>) -> Option<Div> {
        let (p, session, page) = (palette(), session?, page?);
        let hand = |id: &'static str, text: &str, main: bool, act: fn(&Page)| {
            let page = page.clone();
            let button = if main { ui::primary_button(id, text, None) } else { ui::button(id, text) };
            button.on_click(cx.listener(move |_, _, _, cx| {
                act(&page);
                cx.notify();
            }))
        };
        let doing = now.doing.as_ref().map(|d| written_out(&d.text));
        let (title, text, buttons) = match (&now.asked, turn.waits, turn.hands) {
            (Some(why), true, _) => (
                "The agent needs you here",
                written_out(why),
                vec![hand("agent-page-skip", "Skip", false, |p| p.hand_back(true)), hand("agent-page-hand", "Hand back", true, |p| p.hand_back(false))],
            ),
            (None, true, _) => ("You have this page", "The agent waits until you hand it back.".into(), vec![hand("agent-page-hand", "Hand back", true, |p| p.hand_back(false))]),
            (_, _, Hands::Asking) => ("The agent asks before it does this", "Answer in the chat.".into(), Vec::new()),
            (_, _, Hands::Agent) => (
                "The agent has this page",
                doing.unwrap_or_else(|| if now.loading { "Loading".into() } else { String::new() }),
                vec![hand("agent-page-take", "Take over", false, |p| p.take(None))],
            ),
            _ => ("", now.note.clone().unwrap_or_default(), Vec::new()),
        };
        let sent = match session.requests() {
            1 => "1 request".to_string(),
            n => format!("{n} requests"),
        };
        let sent = link("agent-page-requests", &sent, "Show HTTP history").on_click(|_, _, cx| {
            shell::select_tool("proxy", cx);
            shell::select_tab("proxy", "HTTP history", cx);
        });
        let blocked = session.blocked();
        let bar = div()
            .flex_none()
            .flex()
            .flex_col()
            .justify_center()
            .gap(px(4.))
            .min_h(px(ui::tall(32.)))
            .px(px(10.))
            .py(px(4.))
            .border_t_1()
            .border_color(ui::grid())
            .plain_font()
            .text_color(p.text);
        // What the user is asked for is there to be read whole.
        let (text, asked) = if now.asked.is_some() && turn.waits { (String::new(), Some(text)) } else { (text, None) };
        let row = div().flex().items_center().gap(px(8.));
        let row = row
            .when(!title.is_empty(), |d| d.child(div().flex_none().bold_font().child(ui::text(title))))
            .child(div().id("agent-page-doing").flex_1().min_w_0().truncate().text_color(p.muted).child(ui::text(text)))
            .child(sent)
            .when(!blocked.is_empty(), |d| d.child(self.blocked(blocked, session, page, cx)))
            .children(buttons);
        Some(bar.child(row).children(asked.map(|why| div().max_h(px(ui::em(90.))).overflow_hidden().child(ui::text(why)))))
    }

    fn blocked(&self, blocked: Vec<Blocked>, session: &Arc<Session>, page: &Arc<Page>, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let count: usize = blocked.iter().map(Blocked::count).sum();
        let me = cx.entity().downgrade();
        let (session, page) = (session.clone(), page.clone());
        let (p, text) = (palette(), format!("{count} blocked"));
        let trigger =
            ui::Trigger::new("agent-page-blocked").role(Role::Button).aria_label(text.clone()).flex_none().px(px(2.)).text_color(p.muted).hover(|s| s.text_color(p.accent));
        let trigger = trigger.map(|d| ui::tooltip(d, "What was kept from the page")).child(ui::text(text));
        Popover::new("agent-page-blocked-list").anchor(Anchor::BottomRight).appearance(false).trigger(trigger).content(move |_, _, cx| {
            let p = palette();
            let rows = session.blocked().into_iter().enumerate().map(|(i, b)| {
                let kinds: Vec<String> = b.kinds.iter().map(|(kind, n)| if *n == 1 { format!("1 {kind}") } else { format!("{n} {kind}s") }).collect();
                let (session, page, me, host) = (session.clone(), page.clone(), me.clone(), b.host.clone());
                let load =
                    ui::button_tip(("agent-page-allow", i), "Load in this chat", "Let the pages of this chat load it. The agent still cannot use it").on_click(move |_, _, cx| {
                        session.allow(&host);
                        page.reload();
                        me.update(cx, |_, cx| cx.notify()).ok();
                    });
                let what = div().flex_1().min_w_0().child(div().truncate().child(ui::text(b.host))).child(div().text_color(p.muted).child(ui::text(kinds.join(", "))));
                div().flex().items_center().gap(px(12.)).child(what).child(load)
            });
            let rows: Vec<_> = rows.collect();
            let _ = cx;
            div()
                .id("agent-page-blocked-hosts")
                .w(px(ui::em(340.)))
                .max_h(px(ui::em(320.)))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap(px(8.))
                .p(px(12.))
                .rounded(px(8.))
                .bg(p.card)
                .border_1()
                .border_color(p.border)
                .shadow_md()
                .plain_font()
                .text_color(p.text)
                .child(div().bold_font().child(ui::text("Blocked, not in scope")))
                .children(rows)
        })
    }
}

pub(super) fn glyph(color: Hsla) -> Glyph {
    Glyph::new("agent-browser", 16., 16., color, |g| {
        g.stroke(1.3, Cap::Round, Join::Round).round_rect(1.5, 2.5, 13., 11., 2., false).line(9., 2.5, 9., 13.5);
    })
}

fn tab_shape(id: impl Into<ElementId>, on: bool) -> Stateful<Div> {
    let p = palette();
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(5.))
        .max_w(px(ui::em(200.)))
        .h(px(ui::tall(24.)))
        .pl(px(8.))
        .pr(px(2.))
        .rounded_t(px(RADIUS))
        .border_b_2()
        .border_color(if on { p.accent } else { transparent_black() })
        .cursor_pointer()
        .hover(|s| if on { s } else { s.bg(p.surface) })
        .when(on, |d| d.bg(p.surface_2).text_color(p.tab_text_on))
}

fn link(id: &'static str, text: &str, tip: &'static str) -> Stateful<Div> {
    let p = palette();
    let link = ui::button_stop(div().id(id), true, false)
        .role(Role::Button)
        .aria_label(text.to_string())
        .flex_none()
        .px(px(2.))
        .cursor_pointer()
        .text_color(p.muted)
        .hover(|s| s.text_color(p.accent));
    ui::tooltip(link.child(ui::text(text.to_string())), tip)
}

/// In place of a page: what is the matter, and what can be done.
fn notice(title: &str, text: impl IntoElement, buttons: Vec<AnyElement>) -> AnyElement {
    let p = palette();
    div()
        .id("agent-page-notice")
        .role(Role::Group)
        .aria_label(title.to_string())
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(12.))
        .p(px(20.))
        .bg(p.content)
        .plain_font()
        .text_color(p.text)
        .child(div().heading_font().text_color(p.tab_text_on).text_center().child(ui::text(title.to_string())))
        .child(div().max_w(px(ui::em(400.))).text_center().text_color(p.muted).child(text))
        .when(!buttons.is_empty(), |d| d.child(div().mt(px(4.)).flex().flex_wrap().justify_center().gap(px(8.)).children(buttons)))
        .into_any_element()
}

/// Attach what `page` shows to the question that is being written. The user may attach what the agent may not read by itself.
fn attach(page: Arc<Page>, window: &mut Window, cx: &mut Context<Chat>) {
    let of = page.clone();
    let read = bridge::apart(move || of.read());
    cx.spawn_in(window, async move |this, cx| {
        let Some(read) = read.await else { return };
        this.update_in(cx, |v, window, cx| match read {
            Ok(text) => {
                // Without its title: the label stands outside of what is marked as a site's words.
                let label = format!("Page {} on {}", page.id, HttpService::parse(&text.url).map_or_else(String::new, |s| s.host().to_string()));
                let text = format!("Page {} of the suite's browser: {}\nTitle: {}\n\n{}", page.id, text.url, text.title, clip(text.text, MAX_ATTACHED));
                let one = Attachment { label, text };
                v.attached.retain(|a| a.label != one.label);
                v.attached.push(one);
                v.input.update(cx, |i, cx| i.focus(window, cx));
                cx.notify();
            }
            Err(why) => ui::message_dialog(window, cx, DialogKind::Info, "Attach page", why),
        })
        .ok();
    })
    .detach();
}

/// Say what went wrong, if anything did, once `failed` knows.
fn tell_failure(failed: impl Future<Output = Option<String>> + 'static, window: &mut Window, cx: &mut App) {
    let window = window.window_handle();
    cx.spawn(async move |cx| {
        if let Some(why) = failed.await {
            window.update(cx, |_, window, cx| ui::message_dialog(window, cx, DialogKind::Warning, TITLE, why)).ok();
        }
    })
    .detach();
}

fn save_screenshot(page: Arc<Page>, window: &mut Window, cx: &mut App) {
    let shot = bridge::apart(move || page.screenshot());
    let handle = window.window_handle();
    cx.spawn(async move |cx| {
        let Some(shot) = shot.await else { return };
        handle
            .update(cx, |_, window, cx| match shot {
                Err(why) => ui::message_dialog(window, cx, DialogKind::Warning, TITLE, why),
                Ok(png) => {
                    let mut chooser = FileChooser::new();
                    chooser.set_dialog_title("Save a screenshot");
                    chooser.show_save_dialog(window, cx, move |path, window, cx| {
                        let Some(path) = path else { return };
                        let path = if path.extension().is_some() { path } else { path.with_extension("png") };
                        let written = cx.background_executor().spawn(async move { std::fs::write(&path, png).err().map(|e| format!("The picture could not be saved: {e}")) });
                        tell_failure(written, window, cx);
                    });
                }
            })
            .ok();
    })
    .detach();
}
