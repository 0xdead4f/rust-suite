//! The question asked before the application closes or restarts. It is drawn inside the window: a
//! desktop may keep a new window underneath, and the main window would wait for an answer nobody
//! can see.

use std::collections::HashMap;

use gpui_kit::base::{FocusTrapElement as _, Root, RootPlugin, TestSupportExt as _};
use gpui_kit::*;
use rustsuite_core::ui::{ExitPrompt, ExitQuestion};
use rustsuite_ui::theme::palette;
use rustsuite_ui::ui::{self, UiFont as _, em};

type Answer = Box<dyn FnOnce(&mut Window, &mut App)>;

struct Standing {
    question: ExitQuestion,
    on_yes: Answer,
    on_no: Answer,
}

pub struct ExitPromptLayer {
    standing: Option<Standing>,
    trap: FocusHandle,
    cancel: FocusHandle,
    yes: FocusHandle,
}

/// Each window's layer, so [`ask`] reaches it without reading the window's `Root`.
#[derive(Default)]
struct Layers(HashMap<WindowId, WeakEntity<ExitPromptLayer>>);

impl Global for Layers {}

/// Give every window opened from now on the question's layer.
pub fn init(cx: &mut App) {
    Root::register_plugin::<ExitPromptLayer>(cx, ExitPromptLayer::new);
}

impl ExitPromptLayer {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let me = cx.weak_entity();
        let layers = &mut cx.default_global::<Layers>().0;
        layers.retain(|_, l| l.upgrade().is_some());
        layers.insert(window.window_handle().window_id(), me);
        ExitPromptLayer { standing: None, trap: cx.focus_handle(), cancel: cx.focus_handle().tab_stop(true), yes: cx.focus_handle().tab_stop(true) }
    }

    pub fn is_asking(&self) -> bool {
        self.standing.is_some()
    }
}

fn layer(window: &Window, cx: &App) -> Option<Entity<ExitPromptLayer>> {
    cx.try_global::<Layers>()?.0.get(&window.window_handle().window_id())?.upgrade()
}

pub fn is_asking(window: &Window, cx: &App) -> bool {
    layer(window, cx).is_some_and(|l| l.read(cx).is_asking())
}

pub fn ask_exit(window: &mut Window, cx: &mut App, risk: &str, on_exit: impl FnOnce(&mut Window, &mut App) + 'static) {
    ask(window, cx, ExitPrompt::exit_question(risk), on_exit, |_, _| {});
}

/// `on_yes` and `on_no` (Cancel or Escape) run once the question has gone. A second request while
/// one stands changes nothing.
pub fn ask(window: &mut Window, cx: &mut App, question: ExitQuestion, on_yes: impl FnOnce(&mut Window, &mut App) + 'static, on_no: impl FnOnce(&mut Window, &mut App) + 'static) {
    let layer = layer(window, cx).expect("project::init runs before any window opens");
    let cancel = layer.update(cx, |l, cx| {
        if l.standing.is_some() {
            return None;
        }
        l.standing = Some(Standing { question, on_yes: Box::new(on_yes), on_no: Box::new(on_no) });
        cx.notify();
        Some(l.cancel.clone())
    });
    if let Some(cancel) = cancel {
        cancel.focus(window, cx);
    }
}

fn answer(this: &WeakEntity<ExitPromptLayer>, agreed: bool, window: &mut Window, cx: &mut App) {
    let standing = this.update(cx, |l, cx| {
        cx.notify();
        l.standing.take()
    });
    if let Ok(Some(s)) = standing {
        if agreed { (s.on_yes)(window, cx) } else { (s.on_no)(window, cx) }
    }
}

impl RootPlugin for ExitPromptLayer {
    fn has_open_layers(&self, _: &App) -> bool {
        self.standing.is_some()
    }
}

impl Render for ExitPromptLayer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(standing) = &self.standing else { return div().into_any_element() };
        let p = palette();
        let q = &standing.question;
        let this = cx.weak_entity();
        let on = |agreed: bool| {
            let this = this.clone();
            move |_: &ClickEvent, window: &mut Window, cx: &mut App| answer(&this, agreed, window, cx)
        };
        let refuse = this.clone();
        let buttons = ui::same_size(
            vec![
                ui::button_tip("exit-prompt-cancel", ExitPrompt::CANCEL, &q.no_tip).track_focus(&self.cancel).on_click(on(false)),
                ui::button_tip("exit-prompt-yes", &q.yes, &q.yes_tip).primary(true).track_focus(&self.yes).on_click(on(true)),
            ],
            cx,
        );
        let text = div()
            .flex()
            .flex_col()
            .gap(px(em(8.)))
            .child(ui::label(&q.heading).heading_font())
            .child(div().w(px(em(300.))).plain_font().text_color(p.text).child(ui::text(q.risk.clone())));
        let row = div().flex().justify_end().gap(px(8.)).px(px(8.)).children(buttons);
        let card = div()
            .id("exit-prompt-card")
            .flex()
            .flex_col()
            .gap(px(em(10.)))
            .bg(p.bg)
            .border_1()
            .border_color(p.border)
            .pt(px(18.))
            .pl(px(20.))
            .pb(px(14.))
            .pr(px(20.))
            .child(text)
            .child(row)
            .focus_trap("exit-prompt-trap", &self.trap);
        div()
            .id("exit-prompt")
            .test_support()
            .size_full()
            .occlude()
            .bg(black().opacity(f32::from(ExitPrompt::SCRIM_ALPHA) / 255.))
            .flex()
            .items_center()
            .justify_center()
            .on_key_down(move |e: &KeyDownEvent, window, cx| {
                if e.keystroke.key == "escape" {
                    cx.stop_propagation();
                    answer(&refuse, false, window, cx);
                }
            })
            .child(card)
            .into_any_element()
    }
}
