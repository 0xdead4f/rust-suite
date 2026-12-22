//! The Intercept tab: the toggle, Forward and Drop over the message held.
//! The queue calls its presenter with its lock held, so the presenter only posts to the view.

use std::sync::Arc;

use gpui_kit::component::Selectable as _;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rustsuite_core::core::{HttpMessage, ProjectOptions, ScopeListener, SuiteContext};
use rustsuite_core::proxy::{InterceptAction, InterceptPending, InterceptPresenter, ProxyServer, ProxyTool};
use rustsuite_core::ui::MessageEditorModel;
use rustsuite_ui::bridge::{self, Poster};
use rustsuite_ui::empty_state;
use rustsuite_ui::glyphs::{self, Cap, Glyph, IconButton, Join};
use rustsuite_ui::message_editor::MessageEditor;
use rustsuite_ui::out_of_scope_banner::out_of_scope_banner;
use rustsuite_ui::settings_dialog;
use rustsuite_ui::theme::flat_button::FlatButton;
use rustsuite_ui::theme::{RADIUS, hex, is_dark, palette};
use rustsuite_ui::ui::{self, DialogKind, UiFont as _};

use crate::settings_parts::{self, Watch};
use crate::{browser_setup, icons};

pub const OPEN_BROWSER_TIP: &str = "Launch a browser routed through the proxy, with the CA already trusted";
pub const HELP_TEXT: &str = "When interception is on, each request and response from the browser is held here until it is forwarded or dropped.\nThe rules under Settings > Tools > Proxy determine which messages are held.";
pub const IDLE_ON_TEXT: &str = "Waiting for a message. Requests and responses passing through the proxy are held here for you to review, edit, forward or drop.";
pub const IDLE_OFF_TEXT: &str = "If you turn Intercept on, messages between RustSuite's browser and your target servers are held here. This enables you to analyze and modify these messages, before you forward them.";
pub const NO_LISTENERS: &str = "No proxy listeners are currently running";

/// The settings the tab shows: whether out-of-scope traffic is recorded, and whether interception is on.
const SHOWN: &[&str] = &[ProjectOptions::LOG_OUT_OF_SCOPE, ProxyTool::INTERCEPT_LAST];

/// The toolbar's height.
fn button_height() -> f32 {
    ui::tall(22.0)
}

fn button_width() -> f32 {
    158.0 + (11.5 * ui::font_growth() as f32).round()
}

/// What reaches the view, in order.
enum Job {
    Idle,
    Present(Arc<InterceptPending>),
    StartOn,
}

struct Presenter(Poster<Job>);

impl InterceptPresenter for Presenter {
    fn present(&self, p: &Arc<InterceptPending>) {
        self.0.post(Job::Present(p.clone()));
    }

    fn cleared(&self, _: &Arc<InterceptPending>) {
        self.0.post(Job::Idle);
    }
}

pub struct InterceptPanel {
    ctx: Arc<SuiteContext>,
    server: Arc<ProxyServer>,
    editor: Entity<MessageEditor>,
    /// The message shown: Forward, Drop and Action are enabled while there is one.
    current: Option<Arc<InterceptPending>>,
    /// Removed with the view.
    scope: Arc<dyn ScopeListener>,
    _watch: Watch,
}

impl InterceptPanel {
    pub fn new(ctx: &Arc<SuiteContext>, server: &Arc<ProxyServer>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let editor = cx.new(|cx| MessageEditor::new(Some(ctx.clone()), MessageEditorModel::REQUEST | MessageEditorModel::RESPONSE, true, window, cx));
        let jobs = bridge::connect(cx, |this: &mut Self, jobs: Vec<Job>, cx| {
            for job in jobs {
                this.run(job, cx);
            }
        });
        if ProxyTool::intercept_at_startup(ctx.settings()) {
            jobs.post(Job::StartOn);
        }
        server.intercept_queue().set_presenter(Some(Arc::new(Presenter(jobs))));
        let redraw = bridge::connect(cx, |_: &mut Self, _: Vec<&'static str>, cx| cx.notify());
        let listeners = redraw.clone();
        server.on_listeners_changed(Arc::new(move || listeners.post("listeners")));
        let watch = settings_parts::watch(ctx.settings(), SHOWN, redraw.clone());
        let scope: Arc<dyn ScopeListener> = Arc::new(move || {
            redraw.post("scope");
        });
        ctx.add_scope_listener(scope.clone());
        InterceptPanel { ctx: ctx.clone(), server: server.clone(), editor, current: None, scope, _watch: watch }
    }

    pub fn editor(&self) -> &Entity<MessageEditor> {
        &self.editor
    }

    pub fn current(&self) -> Option<&Arc<InterceptPending>> {
        self.current.as_ref()
    }

    pub fn is_on(&self) -> bool {
        self.server.options.read().intercepting_enabled
    }

    fn run(&mut self, job: Job, cx: &mut Context<Self>) {
        match job {
            Job::Idle => {
                self.current = None;
                self.editor.update(cx, |e, cx| e.set_message(None, Some(HttpMessage::new(Vec::new())), None, cx));
            }
            Job::Present(p) => {
                self.editor.update(cx, |e, cx| e.set_message(Some(p.service.clone()), Some(p.message.clone()), p.related_request.clone(), cx));
                self.current = Some(p);
            }
            Job::StartOn => {
                if !self.is_on() {
                    self.toggle(cx);
                }
            }
        }
        cx.notify();
    }

    pub fn toggle(&mut self, cx: &mut Context<Self>) {
        ProxyTool::set_intercepting(&self.server, !self.is_on());
        cx.notify();
    }

    /// A held message is forwarded only where it is `shown`. False when `name` is no hotkey action of
    /// this tab's.
    pub fn hotkey(&mut self, name: &str, shown: bool, cx: &mut Context<Self>) -> bool {
        match name {
            "Toggle interception on/off" => self.toggle(cx),
            "Forward intercepted message" if shown => self.resolve(InterceptAction::Forward, cx),
            _ => return false,
        }
        true
    }

    /// Forwards the editor's bytes only where they were changed.
    pub fn resolve(&mut self, a: InterceptAction, cx: &mut Context<Self>) {
        let Some(p) = self.current.clone() else { return };
        let edited = (a == InterceptAction::Forward).then(|| self.editor.read(cx).bytes()).filter(|b| *b != p.message.raw()).map(|b| b.to_vec());
        p.resolve(a, edited);
        self.server.intercept_queue().completed(&p);
    }

    fn open_browser(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        browser_setup::open(&self.ctx, self.server.clone(), window, cx);
    }

    /// Starts every listener off the UI thread; with none running even then, opens the settings where
    /// the port is chosen.
    fn enable(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let server = self.server.clone();
        settings_parts::off_thread(
            window,
            cx,
            move || {
                let list = server.listeners().clone();
                for mut l in list {
                    server.start(&mut l);
                }
                server.any_running()
            },
            |running, window, cx| {
                if !running {
                    settings_dialog::open(Some(window), Some("Tools > Proxy"), cx);
                }
            },
        );
    }

    fn no_listeners_banner(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette();
        let band = if is_dark() { hex(0x2F3A45) } else { hex(0xEBF1F6) };
        let at = |x: f32, y: f32| div().absolute().left(px(x)).top(px(y));
        let enable = ui::button_tip("intercept-enable", "Enable", "Start the proxy listeners")
            .w(px(86.))
            .h(px(24.))
            .p_0()
            .on_click(cx.listener(|this, _, window, cx| this.enable(window, cx)));
        div()
            .id("intercept-no-listeners")
            .relative()
            .w_full()
            .flex_none()
            .h(px(31.))
            .bg(p.bg)
            .child(div().absolute().left(px(10.)).top(px(5.)).right(px(11.)).h(px(26.)).bg(band))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left(relative(0.5))
                    .size_0()
                    .child(at(-213., 8.).child(info_mark()))
                    .child(
                        at(-173., 4. + (26. - ui::font_height()) / 2.)
                            .whitespace_nowrap()
                            .plain_font()
                            .line_height(px(ui::font_height()))
                            .text_color(p.text)
                            .child(ui::text(NO_LISTENERS)),
                    )
                    .child(at(86., 6.).child(enable)),
            )
    }

    fn toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette();
        let usual = ui::font_growth() > 0;
        let (bw, bh) = (button_width(), button_height());
        let (held, on) = (self.current.is_some(), self.is_on());
        let toggle = FlatButton::new("intercept-toggle", ProxyTool::intercept_label(on))
            .icon(icons::switch_icon(on))
            .selected(on)
            .tip("Toggle message interception")
            .w(px(bw))
            .h(px(bh))
            .gap(px(if usual { 10. } else { 8. }))
            .when(usual, |b| b.pl(px(15.)).pr(px(25.)))
            .on_click(cx.listener(|this, _, _, cx| this.toggle(cx)));
        let menu_w = if usual { 30. } else { 28. };
        let chevron = |id: &'static str, tip: &'static str| {
            let glyph = if usual { glyphs::fold(p.muted, false, 1.1) } else { glyphs::chevron(14., p.muted, 1, 1.2) };
            IconButton::new(id, glyph).tip(tip).w(px(menu_w)).h(px(bh)).p_0()
        };
        let queue = self.server.intercept_queue().clone();
        let forward_menu = chevron("intercept-forward-menu", "Forward options").dropdown_menu(move |menu, _, _| {
            let queue = queue.clone();
            menu.item(PopupMenuItem::new("Forward all").on_click(move |_, _, _| queue.release_all(InterceptAction::Forward)))
        });
        let queue = self.server.intercept_queue().clone();
        let drop_menu = chevron("intercept-drop-menu", "Drop options").dropdown_menu(move |menu, _, _| {
            let queue = queue.clone();
            menu.item(PopupMenuItem::new("Drop all").on_click(move |_, _, _| queue.release_all(InterceptAction::Drop)))
        });
        let arrow = glyphs::arrow(14., if held { p.icon } else { p.disabled_text }, 0);
        let forward = split_part(ui::button_tip("intercept-forward", "Forward", "Forward the displayed message").icon(arrow).gap(px(if usual { 12. } else { 8. })))
            .disabled(!held)
            .on_click(cx.listener(|this, _, _, cx| this.resolve(InterceptAction::Forward, cx)));
        let drop = split_part(ui::button_tip("intercept-drop", "Drop", "Drop the displayed message"))
            .disabled(!held)
            .on_click(cx.listener(|this, _, _, cx| this.resolve(InterceptAction::Drop, cx)));
        let status = match &self.current {
            Some(c) => format!("{}{}", if c.is_request { "Request to " } else { "Response from " }, c.service.url()),
            None => " ".to_string(),
        };
        let gap = |w: f32| div().flex_none().w(px(w));
        let left = div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .child(toggle)
            .child(gap(10.))
            .child(split_button(forward, findable("intercept-forward-options", forward_menu), bw + if usual { 1. } else { 0. }, menu_w, true))
            .child(gap(if usual { 9. } else { 10. }))
            .child(split_button(drop, findable("intercept-drop-options", drop_menu), bw, menu_w, false))
            .child(gap(10.))
            .child(div().min_w_0().overflow_hidden().whitespace_nowrap().plain_font().text_color(p.muted).child(ui::text(status)));
        let open = ui::button_tip("intercept-open-browser", "Open browser", OPEN_BROWSER_TIP)
            .icon(icons::globe())
            .gap(px(8.))
            .pl(px(10.))
            .pr(px(20.))
            .w(px(ui::column(134., "Open browser", true, cx)))
            .h(px(bh))
            .on_click(cx.listener(|this, _, window, cx| this.open_browser(window, cx)));
        let help = glyphs::button("intercept-help", glyphs::help(20., p.text), "About interception", |window, cx| {
            ui::message_dialog(window, cx, DialogKind::Info, "Intercept", HELP_TEXT)
        })
        .w(px(20.))
        .h(px(bh))
        .p_0();
        let view = cx.entity().downgrade();
        let more = IconButton::new("intercept-more", glyphs::kebab(glyphs::SIZE, p.text))
            .tip("More")
            .w(px(18.))
            .h(px(bh))
            .p_0()
            .dropdown_menu(move |menu, window, cx| more_menu(&view, menu, window, cx));
        let right = div()
            .flex()
            .flex_none()
            .items_center()
            .child(open)
            .child(gap(19.))
            .child(findable("intercept-about", help))
            .child(gap(10.))
            .child(findable("intercept-more-menu", more));
        div().flex().w_full().flex_none().items_center().pt(px(20.)).pl(px(20.)).pb(px(14.)).pr(px(20.)).child(left).child(right)
    }

    fn idle_card(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (title, text) = if self.is_on() { ("Intercept is on", IDLE_ON_TEXT) } else { ("Intercept is off", IDLE_OFF_TEXT) };
        let open = ui::primary_button("intercept-idle-browser", "Open browser", Some(OPEN_BROWSER_TIP)).on_click(cx.listener(|this, _, window, cx| this.open_browser(window, cx)));
        empty_state::general(Some(icons::hold()), 34., title, text, 520., palette().bg, vec![open.into_any_element()])
    }
}

fn more_menu(view: &WeakEntity<InterceptPanel>, mut menu: PopupMenu, window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
    let editor = view.upgrade().and_then(|v| {
        let v = v.read(cx);
        v.current.is_some().then(|| v.editor.clone())
    });
    if let Some(editor) = editor {
        let any = !editor.read(cx).build_menu(cx).is_empty();
        menu = MessageEditor::fill_menu(&editor, menu, window, cx);
        if any {
            menu = menu.separator();
        }
    }
    menu.item(PopupMenuItem::new("Proxy settings").on_click(|_, window, cx| settings_dialog::open(Some(window), Some("Proxy"), cx)))
}

/// Lets a headless test find a glyph button, which draws no text to click on.
pub(crate) fn findable(id: &'static str, control: impl IntoElement) -> impl IntoElement {
    use gpui_kit::base::TestSupportExt as _;
    div().id(id).flex_none().child(control).test_support()
}

fn split_part(b: FlatButton) -> FlatButton {
    b.background(transparent_black()).flex_1().min_w_0().h_full()
}

fn split_button(main: FlatButton, menu: impl IntoElement, width: f32, menu_width: f32, filled: bool) -> Div {
    let p = palette();
    let h = button_height();
    let radius = px(RADIUS / 2.);
    div()
        .relative()
        .flex()
        .flex_none()
        .w(px(width))
        .h(px(h))
        .rounded(radius)
        .map(|d| {
            if filled {
                d.child(div().absolute().top_0().left_0().w(px(width - 1.)).h(px(h - 1.)).rounded(radius).bg(p.border))
            } else {
                d.bg(p.card).border_1().border_color(p.border)
            }
        })
        .child(main)
        .child(div().flex_none().w(px(menu_width)).h_full().child(menu))
        .when(!filled, |d| d.child(div().absolute().left(px(width - menu_width - 1.)).top(px(2.)).w(px(1.)).h(px(h - 6.)).bg(p.border)))
}

fn info_mark() -> Glyph {
    Glyph::new("proxy-no-listeners-info", 19., 19., palette().text, |g| {
        g.stroke(1.5, Cap::Round, Join::Round);
        g.ellipse(0.75, 0.75, 17.5, 17.5, false).line(9.5, 8.7, 9.5, 13.4).ellipse(8.5, 4.8, 2., 2., true);
    })
}

impl Drop for InterceptPanel {
    fn drop(&mut self) {
        self.ctx.remove_scope_listener(&self.scope);
    }
}

impl Render for InterceptPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let banner = out_of_scope_banner("intercept-out-of-scope", &self.ctx, window, cx);
        let body = match self.current {
            Some(_) => self.editor.clone().into_any_element(),
            None => self.idle_card(cx).into_any_element(),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(palette().bg)
            .when(!self.server.any_running(), |d| d.child(self.no_listeners_banner(cx)))
            .children(banner)
            .child(self.toolbar(cx))
            .child(div().flex_1().min_h_0().child(body))
    }
}
