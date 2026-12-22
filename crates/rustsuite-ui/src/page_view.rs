//! A page of the hidden browser as the user sees it: its pictures are drawn, and the mouse and the keys are passed on to it.
//! ponytail: a language that is composed as it is typed (Chinese, Japanese) can only be pasted; give the view an input
//! handler when that is asked for.

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rustsuite_core::browser::{Choices, Dialog, Doing, Key, Modifiers as Held, Now, Page, Press};
use rustsuite_core::core::HttpService;

use crate::bridge;
use crate::file_chooser::FileChooser;
use crate::theme::{RADIUS, palette};
use crate::ui::{self, UiFont as _};

/// How wide a page is laid out when it is shown whole, made smaller, in place of at its own size.
const DESKTOP: f32 = 1280.;
/// Of a list of choices, before it scrolls.
const MAX_CHOICES: usize = 12;

actions!(page_view, [NextField, PreviousField, CopyOfPage]);

const CONTEXT: &str = "WebPage";

pub(crate) fn init(cx: &mut App) {
    // Elsewhere these leave a control, or copy what the suite shows.
    cx.bind_keys([
        KeyBinding::new("tab", NextField, Some(CONTEXT)),
        KeyBinding::new("shift-tab", PreviousField, Some(CONTEXT)),
        KeyBinding::new(if cfg!(target_os = "macos") { "cmd-c" } else { "ctrl-c" }, CopyOfPage, Some(CONTEXT)),
    ]);
}

/// Who works in the page now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Hands {
    #[default]
    User,
    Agent,
    /// The agent, once the user has allowed what it asks.
    Asking,
    /// The user, who reads it: they are not kept in it by Tab.
    Reader,
}

/// The user wants to leave the page with the keyboard, for the address.
pub struct ToAddress;

pub struct PageView {
    page: Arc<Page>,
    focus: FocusHandle,
    hands: Hands,
    whole: bool,
    /// The last picture, and its size in the page's own measure.
    shot: Option<(Arc<RenderImage>, Size<Pixels>)>,
    /// Pictures that were on show, to be freed once another is.
    stale: Vec<Arc<RenderImage>>,
    decoding: bool,
    /// Where it was drawn last, and how much smaller than it is.
    at: Rc<Cell<(Bounds<Pixels>, f32)>>,
    /// The answer to a question of the page, and the question it is for.
    answer: Entity<InputState>,
    asked: Option<Dialog>,
    choosing_file: bool,
    /// The list that is open.
    listed: Option<Arc<Choices>>,
    list_at: UniformListScrollHandle,
    /// The choice in it under the pointer or the keys.
    pointed: Option<usize>,
    /// Whether a button of the mouse was pressed in the page and is still to be released there.
    down: bool,
    copying: bool,
}

impl EventEmitter<ToAddress> for PageView {}

impl Focusable for PageView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl PageView {
    pub fn new(page: Arc<Page>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let answer = cx.new(|cx| ui::field_state("", window, cx));
        cx.subscribe_in(&answer, window, |v, _, e: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = e {
                v.reply(true, window, cx);
            }
        })
        .detach();
        cx.on_release(|v, cx| {
            v.page.hide();
            for old in v.stale.drain(..).chain(v.shot.take().map(|(image, _)| image)) {
                cx.drop_image(old, None);
            }
        })
        .detach();
        PageView {
            page,
            focus: cx.focus_handle(),
            hands: Hands::User,
            whole: false,
            shot: None,
            stale: Vec::new(),
            decoding: false,
            at: Rc::new(Cell::new((Bounds::default(), 1.))),
            answer,
            asked: None,
            choosing_file: false,
            listed: None,
            list_at: UniformListScrollHandle::new(),
            pointed: None,
            down: false,
            copying: false,
        }
    }

    pub fn page(&self) -> &Arc<Page> {
        &self.page
    }

    /// Whether a picture of it is there to be seen.
    pub fn is_drawn(&self) -> bool {
        self.shot.is_some()
    }

    /// `whole` lays it out as wide as on a desktop and shows it smaller.
    pub fn set(&mut self, hands: Hands, whole: bool, cx: &mut Context<Self>) {
        if (self.hands, self.whole) != (hands, whole) {
            (self.hands, self.whole) = (hands, whole);
            cx.notify();
        }
    }

    /// Take the picture that waits, if the last one is done with.
    fn take(&mut self, cx: &mut Context<Self>) {
        if self.decoding {
            return;
        }
        let Some(frame) = self.page.frame() else { return };
        self.decoding = true;
        let measure = size(px(frame.width), px(frame.height));
        let made = cx.background_executor().spawn(async move { picture(&frame.jpeg) });
        cx.spawn(async move |this, cx| {
            let made = made.await;
            this.update(cx, |v, cx| {
                v.decoding = false;
                if let Some(image) = made {
                    v.stale.extend(v.shot.replace((image, measure)).map(|(old, _)| old));
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// A point of the window in the page's own measure.
    fn spot(&self, at: Point<Pixels>) -> (f64, f64) {
        let (bounds, scale) = self.at.get();
        let of = |v: Pixels| f64::from(f32::from(v) / scale);
        (of(at.x - bounds.left()), of(at.y - bounds.top()))
    }

    fn is_users(&self) -> bool {
        matches!(self.hands, Hands::User | Hands::Reader)
    }

    fn pressed(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        self.pointed = None;
        let ((x, y), Some(button)) = (self.spot(e.position), button(e.button)) else { return };
        if self.is_users() {
            self.down = true;
            self.page.press(Press::Down, x, y, button, e.click_count, held(&e.modifiers));
        }
    }

    fn released(&mut self, e: &MouseUpEvent) {
        let ((x, y), Some(button)) = (self.spot(e.position), button(e.button)) else { return };
        // It may have been pressed elsewhere, as on a list that lies over the page.
        if std::mem::take(&mut self.down) {
            self.page.press(Press::Up, x, y, button, e.click_count, held(&e.modifiers));
        }
    }

    fn moved(&mut self, e: &MouseMoveEvent) {
        let (x, y) = self.spot(e.position);
        if self.is_users() {
            self.page.hover(x, y, e.pressed_button.and_then(button).unwrap_or("none"), held(&e.modifiers));
        }
    }

    /// Looking further down a page is no use of it: that goes whoever has it.
    fn scrolled(&mut self, e: &ScrollEvent, cx: &mut Context<Self>) {
        let ((x, y), delta) = (self.spot(e.position), e.delta.pixel_delta(px(40.)));
        let scale = self.at.get().1;
        self.page.wheel(x, y, f64::from(-f32::from(delta.x) / scale), f64::from(-f32::from(delta.y) / scale), held(&e.modifiers));
        cx.stop_propagation();
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let (k, held, now) = (&e.keystroke, held(&e.keystroke.modifiers), self.page.now());
        if !self.is_users() {
            return;
        }
        if now.dialog.is_some() {
            // The page gets none of them now; the field and the buttons of the message take their own.
            if k.key == "escape" || k.key == "enter" && self.focus.is_focused(window) {
                self.reply(k.key == "enter", window, cx);
                cx.stop_propagation();
            }
            return;
        }
        if let Some(choices) = now.choices {
            self.key_in_list(&k.key, &choices, cx);
            return cx.stop_propagation();
        }
        if held.command() && !e.prefer_character_input {
            match k.key.as_str() {
                "l" => cx.emit(ToAddress),
                "r" => self.page.reload(),
                "x" => self.copy(true, cx),
                "v" => {
                    if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                        self.page.insert(&text);
                    }
                }
                "a" | "z" | "left" | "right" | "up" | "down" | "home" | "end" | "backspace" | "delete" | "enter" => self.strike(Press::Down, &k.key, None, held),
                // It is the suite's own, or nobody's.
                _ => return,
            }
            return cx.stop_propagation();
        }
        match &k.key_char {
            Some(typed) if e.prefer_character_input => self.page.insert(typed),
            // A mark that waits for the letter it goes on types nothing yet.
            None if k.key.chars().count() == 1 => return,
            typed => self.strike(Press::Down, &k.key, typed.as_deref(), held),
        }
        cx.stop_propagation();
    }

    fn strike(&self, press: Press, key: &str, typed: Option<&str>, held: Held) {
        if let Some(key) = Key::named(key, typed) {
            self.page.key(press, &key, held);
        }
    }

    fn tab(&mut self, shift: bool, cx: &mut Context<Self>) {
        if self.hands != Hands::User || self.page.now().dialog.is_some() {
            return cx.propagate();
        }
        for press in [Press::Down, Press::Up] {
            self.strike(press, "tab", None, Held { shift, ..Held::default() });
        }
    }

    /// Put what is selected in the page on the clipboard, and with `cut` take it out of the page.
    fn copy(&mut self, cut: bool, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.copying, true) {
            return;
        }
        let page = self.page.clone();
        let text = bridge::apart(move || page.selected().unwrap_or_default());
        cx.spawn(async move |this, cx| {
            let text = text.await.unwrap_or_default();
            this.update(cx, |v, cx| {
                v.copying = false;
                if text.is_empty() {
                    return;
                }
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                if cut {
                    let mac = cfg!(target_os = "macos");
                    v.strike(Press::Down, "x", None, Held { meta: mac, control: !mac, ..Held::default() });
                }
            })
            .ok();
        })
        .detach();
    }

    // What a page has the browser show, which has no window to show it in.

    fn key_in_list(&mut self, key: &str, choices: &Choices, cx: &mut Context<Self>) {
        let count = choices.options.len();
        let at = self.pointed.or(usize::try_from(choices.selected).ok());
        let next = |down: bool| {
            let mut to = at;
            loop {
                to = if down { to.map_or(Some(0), |i| Some(i + 1)) } else { to.and_then(|i| i.checked_sub(1)) };
                match to {
                    Some(i) if i < count && choices.options[i].off => {}
                    Some(i) if i < count => return to,
                    _ => return at,
                }
            }
        };
        match key {
            "down" => self.pointed = next(true),
            "up" => self.pointed = next(false),
            "enter" | "space" | "tab" => self.choose(at),
            "escape" => self.choose(None),
            _ => {}
        }
        if let Some(at) = self.pointed {
            self.list_at.scroll_to_item(at, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    fn choose(&mut self, at: Option<usize>) {
        self.pointed = None;
        self.page.choose(at);
    }

    fn choices(&mut self, range: Range<usize>, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (p, Some(choices)) = (palette(), &self.listed) else { return Vec::new() };
        let on = self.pointed.or(usize::try_from(choices.selected).ok());
        let row = |i: usize| {
            let option = choices.options.get(i)?;
            let row = div()
                .id(("page-choice", i))
                .role(Role::ListBoxOption)
                .aria_selected(on == Some(i))
                .flex()
                .items_center()
                .w_full()
                .h(px(ui::tall(20.)))
                .px(px(8.))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_color(if option.off { p.disabled_text } else { p.text })
                .when(on == Some(i), |d| d.bg(p.accent_light))
                .child(ui::text(option.label.clone()))
                .test_support()
                .when(!option.off, |d| {
                    d.cursor_pointer()
                        .on_mouse_move(cx.listener(move |v, _, _, cx| {
                            if v.pointed.replace(i) != Some(i) {
                                cx.notify();
                            }
                        }))
                        .on_click(cx.listener(move |v, _, _, cx| {
                            v.choose(Some(i));
                            cx.notify();
                        }))
                });
            Some(row.into_any_element())
        };
        range.filter_map(row).collect()
    }

    /// The list that is open. Only the rows on show are made: it is as long as the page likes.
    fn list(&mut self, choices: Arc<Choices>, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette();
        let (bounds, scale) = self.at.get();
        let (count, selected) = (choices.options.len(), usize::try_from(choices.selected).unwrap_or(0));
        if !self.listed.as_ref().is_some_and(|l| Arc::ptr_eq(l, &choices)) {
            self.pointed = None;
            self.list_at.scroll_to_item(selected, ScrollStrategy::Center);
            self.listed = Some(choices.clone());
        }
        let of = |v: f64| px(v as f32 * scale);
        let longest = choices.options.iter().map(|o| &o.label).max_by_key(|l| l.chars().count());
        let width = px(longest.map_or(0., |l| ui::text_width(l, ui::font_size(), false, cx).ceil()) + 18.);
        let under = bounds.origin + point(of(choices.at.x), of(choices.at.y + choices.at.h));
        let list = div()
            .id("page-choices")
            .role(Role::ListBox)
            .occlude()
            .w(width.min(px(ui::em(420.))).max(of(choices.at.w)))
            .h(px(ui::tall(20.) * count.clamp(1, MAX_CHOICES) as f32 + 2.))
            .bg(p.content)
            .border_1()
            .border_color(p.border)
            .shadow_md()
            .plain_font()
            .child(uniform_list("page-choice-rows", count, cx.processor(Self::choices)).track_scroll(&self.list_at).size_full())
            .on_mouse_down_out(cx.listener(|v, _, _, cx| {
                v.choose(None);
                cx.notify();
            }));
        deferred(anchored().position(under).snap_to_window().child(list)).with_priority(1)
    }

    fn reply(&mut self, accept: bool, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.asked.take().filter(|d| accept && d.kind == "prompt").map(|_| self.answer.read(cx).value());
        self.page.answer_dialog(accept, text.as_deref());
        // The message goes, and what had the focus in it.
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn dialog(&mut self, now: &Now, dialog: &Dialog, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette();
        if self.asked.as_ref() != Some(dialog) {
            self.asked = Some(dialog.clone());
            let types = dialog.kind == "prompt" && self.is_users() && self.focus.is_focused(window);
            self.answer.update(cx, |s, cx| {
                s.set_value(dialog.given.clone(), window, cx);
                if types {
                    s.focus(window, cx);
                }
            });
        }
        let host = HttpService::parse(&now.url).map_or_else(|| "The page".into(), |s| s.host().to_string());
        let agent = matches!(self.hands, Hands::Agent | Hands::Asking);
        let ok = ui::primary_button("page-dialog-ok", "OK", None).on_click(cx.listener(|v, _, window, cx| v.reply(true, window, cx)));
        let cancel = (dialog.kind != "alert").then(|| ui::button("page-dialog-cancel", "Cancel").on_click(cx.listener(|v, _, window, cx| v.reply(false, window, cx))));
        let card = div()
            .id("page-dialog")
            .role(Role::AlertDialog)
            .aria_label(format!("{host} says: {}", dialog.text))
            .occlude()
            .w_full()
            .max_w(px(ui::em(380.)))
            .flex()
            .flex_col()
            .gap(px(10.))
            .p(px(14.))
            .rounded(px(8.))
            .bg(p.card)
            .border_1()
            .border_color(p.border)
            .shadow_lg()
            .plain_font()
            .text_color(p.text)
            .child(div().bold_font().child(ui::text(format!("{host} says"))))
            .child(div().max_h(px(ui::em(200.))).overflow_y_scrollbar().child(ui::text(dialog.text.clone())))
            .when(dialog.kind == "prompt", |d| d.child(ui::field(&self.answer)))
            .when(agent, |d| d.child(div().text_color(p.muted).child(ui::text("The agent has read this and answers it next."))))
            .child(div().flex().justify_end().gap(px(8.)).children(cancel).child(ok));
        div().absolute().inset_0().occlude().bg(black().opacity(0.25)).flex().justify_center().items_start().p(px(20.)).child(card)
    }

    fn choose_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.choosing_file = true;
        let me = cx.entity().downgrade();
        window.defer(cx, move |window, cx| {
            FileChooser::new().show_open_dialog(window, cx, move |path, _, cx| {
                me.update(cx, |v, _| {
                    v.choosing_file = false;
                    v.page.give_file(path.as_deref());
                })
                .ok();
            });
        });
    }

    /// Where the agent is at work, or asks to be.
    fn pointer(&self, doing: &Doing) -> Option<impl IntoElement + use<>> {
        let (p, scale, spot) = (palette(), self.at.get().1, doing.spot?);
        let of = |v: f64| px(v as f32 * scale);
        let verb = doing.text.split_whitespace().next().unwrap_or_default().to_string();
        let label = div()
            .absolute()
            .top(of(spot.h) + px(8.))
            .left_0()
            .px(px(6.))
            .py(px(2.))
            .rounded(px(RADIUS))
            .bg(p.accent)
            .plain_font()
            .text_color(white())
            .whitespace_nowrap()
            .child(ui::text(verb));
        let ring =
            div().absolute().left(of(spot.x) - px(4.)).top(of(spot.y) - px(4.)).w(of(spot.w) + px(8.)).h(of(spot.h) + px(8.)).rounded(px(6.)).border_2().border_color(p.accent);
        Some(ring.when(self.hands == Hands::Asking, |d| d.border_dashed()).child(label))
    }

    fn picture(&self) -> impl IntoElement + use<> {
        let (page, at, whole, shot, blank) = (self.page.clone(), self.at.clone(), self.whole, self.shot.clone(), palette().content);
        canvas(
            move |bounds, _, _| {
                let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
                let scale = if whole { (w / DESKTOP).clamp(0.1, 1.) } else { 1. };
                at.set((bounds, scale));
                // Nothing to look at in a panel that is folded away.
                if w >= 1. && h >= 1. {
                    page.show((w / scale).round() as u32, (h / scale).round() as u32);
                }
                scale
            },
            move |bounds, scale, window, _| {
                window.paint_quad(fill(bounds, blank));
                if let Some((image, measure)) = shot {
                    let _ = window.paint_image(bounds, Bounds::new(bounds.origin, measure.map(|side| side * scale)), Corners::default(), image, 0, false);
                }
            },
        )
        .absolute()
        .size_full()
    }
}

impl Render for PageView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // This frame shows another in their place.
        for old in std::mem::take(&mut self.stale) {
            cx.drop_image(old, Some(window));
        }
        self.take(cx);
        let now = self.page.now();
        let mine = self.is_users();
        if mine && now.wants_file.is_some() && !self.choosing_file {
            self.choose_file(window, cx);
        }
        let list = now.choices.clone().filter(|_| mine).map(|choices| self.list(choices, cx));
        let dialog = now.dialog.as_ref().map(|dialog| self.dialog(&now, dialog, window, cx));
        let pointer = now.doing.as_ref().filter(|_| matches!(self.hands, Hands::Agent | Hands::Asking)).and_then(|doing| self.pointer(doing));
        let press = |button| {
            cx.listener(move |v: &mut Self, e: &MouseDownEvent, window, cx| {
                if e.button == button {
                    v.pressed(e, window, cx)
                }
            })
        };
        let release = || cx.listener(|v: &mut Self, e: &MouseUpEvent, _, _| v.released(e));
        div()
            .id("web-page")
            .role(Role::WebView)
            .aria_label(if now.title.is_empty() { now.url.clone() } else { now.title.clone() })
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .tab_index(0)
            .relative()
            .size_full()
            .overflow_hidden()
            .cursor(if mine { cursor(&now.cursor) } else { CursorStyle::Arrow })
            .on_mouse_down(MouseButton::Left, press(MouseButton::Left))
            .on_mouse_down(MouseButton::Right, press(MouseButton::Right))
            .on_mouse_down(MouseButton::Middle, press(MouseButton::Middle))
            .on_mouse_up(MouseButton::Left, release())
            .on_mouse_up_out(MouseButton::Left, release())
            .on_mouse_up(MouseButton::Right, release())
            .on_mouse_up(MouseButton::Middle, release())
            .on_mouse_move(cx.listener(|v, e, _, _| v.moved(e)))
            .on_scroll(cx.listener(|v, e, _, cx| v.scrolled(e, cx)))
            .on_key_down(cx.listener(|v, e, window, cx| v.key(e, window, cx)))
            .on_key_up(cx.listener(|v, e: &KeyUpEvent, _, _| {
                if v.is_users() && v.page.now().dialog.is_none() {
                    v.strike(Press::Up, &e.keystroke.key, e.keystroke.key_char.as_deref(), held(&e.keystroke.modifiers));
                }
            }))
            .on_action(cx.listener(|v, _: &NextField, _, cx| v.tab(false, cx)))
            .on_action(cx.listener(|v, _: &PreviousField, _, cx| v.tab(true, cx)))
            .on_action(cx.listener(|v, _: &CopyOfPage, _, cx| v.copy(false, cx)))
            .child(self.picture())
            .children(pointer)
            .children(dialog)
            .children(list)
            .test_support()
    }
}

fn button(b: MouseButton) -> Option<&'static str> {
    match b {
        MouseButton::Left => Some("left"),
        MouseButton::Right => Some("right"),
        MouseButton::Middle => Some("middle"),
        MouseButton::Navigate(_) => None,
    }
}

fn held(m: &Modifiers) -> Held {
    Held { alt: m.alt, control: m.control, meta: m.platform, shift: m.shift }
}

/// A cursor by its name in CSS.
fn cursor(name: &str) -> CursorStyle {
    match name {
        "pointer" => CursorStyle::PointingHand,
        "text" | "vertical-text" => CursorStyle::IBeam,
        "crosshair" | "cell" => CursorStyle::Crosshair,
        "grab" | "move" | "all-scroll" => CursorStyle::OpenHand,
        "grabbing" => CursorStyle::ClosedHand,
        "not-allowed" | "no-drop" => CursorStyle::OperationNotAllowed,
        "ew-resize" | "e-resize" | "w-resize" => CursorStyle::ResizeLeftRight,
        "ns-resize" | "n-resize" | "s-resize" => CursorStyle::ResizeUpDown,
        "nwse-resize" | "nw-resize" | "se-resize" => CursorStyle::ResizeUpLeftDownRight,
        "nesw-resize" | "ne-resize" | "sw-resize" => CursorStyle::ResizeUpRightDownLeft,
        "col-resize" => CursorStyle::ResizeColumn,
        "row-resize" => CursorStyle::ResizeRow,
        _ => CursorStyle::Arrow,
    }
}

/// The picture as the window takes it.
fn picture(jpeg: &[u8]) -> Option<Arc<RenderImage>> {
    let mut pixels = image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg).ok()?.into_rgba8();
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])))
}
