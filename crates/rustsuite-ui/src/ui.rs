//! The fonts, colours, sizes and controls every panel is built from. Sizes are pixels at 11px, the
//! smallest font, and grow with the font in use ([`tall`], [`roomy`], [`wide`], [`em`],
//! [`column()`]).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui_kit::base::{GlobalState, ObservedElement, TestSupportExt as _};
use gpui_kit::component::dialog::Dialog;
use gpui_kit::component::input::{IndentInline, Input, InputEvent, InputState, OutdentInline};
use gpui_kit::component::menu::DropdownMenu;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Selectable, WindowExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::glyphs::{self, Cap, Glyph, IconButton, Join};
use crate::theme::check_icon::check_icon;
pub use crate::theme::dialog_icon::DialogKind;
use crate::theme::dialog_icon::dialog_icon;
use crate::theme::flat_button::FlatButton;
use crate::theme::rounded_border::{disabled_outline, rounded_border};
use crate::theme::{self, DEFAULT_FONT_SIZE, hex, is_dark, palette, shade};

pub use crate::theme::flat_combo_box::{ComboItem, ComboState, combo, combo_state, combo_width};
use rustsuite_core::agent::scan::Severity;
use rustsuite_core::ui::{Hotkeys, KeyPress};
pub use rustsuite_core::ui::{note_size, sentence, tip, truncate};

pub type Callback = Rc<dyn Fn(&mut Window, &mut App)>;

pub type Choice<T> = Rc<dyn Fn(T, &mut Window, &mut App)>;

/// A value callback that updates the view of `cx`; `cx.listener` passes `&E`, which does not fit
/// the controlled widgets.
pub fn val<V: 'static, T: 'static>(cx: &Context<V>, f: impl Fn(&mut V, T, &mut Window, &mut Context<V>) + 'static) -> impl Fn(T, &mut Window, &mut App) + 'static {
    let this = cx.entity().downgrade();
    move |v, window, cx| {
        let _ = this.update(cx, |view, cx| {
            f(view, v, window, cx);
            cx.notify();
        });
    }
}

/// `None` for a key the hotkeys do not know. Off macOS the platform key (Windows, Super) is the
/// desktop's, never a hotkey's.
pub fn key_press(k: &Keystroke) -> Option<KeyPress> {
    let m = &k.modifiers;
    Some(KeyPress { code: Hotkeys::key_code(&k.key)?, ctrl: m.control, shift: m.shift, alt: m.alt, meta: cfg!(target_os = "macos") && m.platform })
}

/// An action callback that updates the view of `cx`.
pub fn act<V: 'static>(cx: &Context<V>, f: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static) -> impl Fn(&mut Window, &mut App) + 'static {
    let this = cx.entity().downgrade();
    move |window, cx| {
        let _ = this.update(cx, |view, cx| {
            f(view, window, cx);
            cx.notify();
        });
    }
}

pub fn font_size() -> f32 {
    theme::font_size() as f32
}

/// How many pixels larger the font is than the smallest, 11px.
pub fn font_growth() -> i32 {
    theme::font_size() - DEFAULT_FONT_SIZE
}

pub fn font_height() -> f32 {
    (font_size() * 1.25).round()
}

pub trait UiFont: Styled + Sized {
    fn plain_font(self) -> Self {
        self.text_size(px(font_size())).font_weight(FontWeight::NORMAL)
    }

    fn bold_font(self) -> Self {
        self.text_size(px(font_size())).font_weight(FontWeight::BOLD)
    }

    fn heading_font(self) -> Self {
        self.text_size(px(font_size() + 2.0)).font_weight(FontWeight::BOLD)
    }

    fn mono_font(self, cx: &App) -> Self {
        self.plain_font().font_family(theme::mono_font_family(cx))
    }
}

impl<T: Styled> UiFont for T {}

pub fn text_width(text: &str, size: f32, bold: bool, cx: &App) -> f32 {
    let mut f = font(theme::ui_font_family(cx));
    if bold {
        f = f.bold();
    }
    shaped_width(&f, size, text, cx)
}

pub fn mono_width(text: &str, cx: &App) -> f32 {
    shaped_width(&font(theme::mono_font_family(cx)), font_size(), text, cx)
}

/// Shaped at the size, as GPUI's own wrapping measures it: raw glyph advances miss the system
/// font's size-specific spacing. Kept per font and size.
fn shaped_width(f: &Font, size: f32, text: &str, cx: &App) -> f32 {
    thread_local! {
        static WIDTHS: std::cell::RefCell<std::collections::HashMap<(FontId, u32, char), f32>> = Default::default();
    }
    let ts = cx.text_system();
    let id = ts.resolve_font(f);
    WIDTHS.with_borrow_mut(|w| text.chars().map(|c| *w.entry((id, size.to_bits(), c)).or_insert_with(|| f32::from(ts.layout_width(id, px(size), c)))).sum())
}

/// The ascent and the descent, both positive (GPUI's descent is negative).
pub fn font_metrics(size: f32, bold: bool, cx: &App) -> (f32, f32) {
    let ts = cx.text_system();
    let mut f = font(theme::ui_font_family(cx));
    if bold {
        f = f.bold();
    }
    let id = ts.resolve_font(&f);
    (f32::from(ts.ascent(id, px(size))), f32::from(ts.descent(id, px(size))).abs())
}

/// The left end at `x` and the baseline at `baseline`, within a parent that is `relative()`.
pub fn text_at(text: impl Into<SharedString>, x: f32, baseline: f32, size: f32, bold: bool, color: Hsla, cx: &App) -> Div {
    let (ascent, descent) = font_metrics(size, bold, cx);
    div()
        .absolute()
        .left(px(x))
        .top(px(baseline - ascent))
        .whitespace_nowrap()
        .text_size(px(size))
        .line_height(px(ascent + descent))
        .font_weight(if bold { FontWeight::BOLD } else { FontWeight::NORMAL })
        .text_color(color)
        .child(crate::ui::text(text))
}

/// The hairline of boxes and rules.
pub fn grid() -> Hsla {
    palette().border
}

pub fn zebra() -> Hsla {
    palette().accent_faint
}

pub fn selection() -> Hsla {
    palette().accent_light
}

pub fn error_red() -> Hsla {
    palette().error_red
}

/// A height: 22px at 11px is 24px at 13px.
pub fn tall(at11: f32) -> f32 {
    at11 + font_growth() as f32
}

/// A height or inset that grows half as fast again as the font: 25px at 11px is 28px at 13px.
pub fn roomy(at11: f32) -> f32 {
    at11 + (font_growth() as f32 * 1.5).round()
}

/// A fixed width in scaled units: 420px at 11px is 560px at 13px.
pub fn wide(at11: f32) -> f32 {
    (at11 * (1.0 + font_growth() as f32 / 6.0)).round()
}

/// A size in proportion to the font: 314px at 11px is 371px at 13px.
pub fn em(at11: f32) -> f32 {
    (at11 * font_size() / DEFAULT_FONT_SIZE as f32).round()
}

/// The size of `n` standard buttons stacked 5px apart.
pub fn button_block(n: usize) -> (f32, f32) {
    let n = n as f32;
    (87.0 + 4.0 * font_growth() as f32, n * tall(22.0) + (n - 1.0).max(0.0) * 5.0)
}

/// Wider than `at11` by exactly what `widest` has grown at the font in use.
pub fn column(at11: f32, widest: &str, bold: bool, cx: &App) -> f32 {
    if font_growth() == 0 {
        return at11;
    }
    let small = text_width(widest, DEFAULT_FONT_SIZE as f32, bold, cx);
    let now = text_width(widest, font_size(), bold, cx);
    at11 + (now - small).round()
}

/// How the width of a control grows with the font.
#[derive(Clone, Copy)]
pub enum Growth<'a> {
    /// In proportion to the font.
    Field,
    /// Not at all up to 13px, then in proportion.
    Chooser,
    /// By what its own text has grown.
    Text { text: &'a str, bold: bool },
}

pub fn sized_width(width_at11: f32, growth: Growth, cx: &App) -> f32 {
    if font_growth() == 0 {
        return width_at11;
    }
    width_at11
        + match growth {
            Growth::Chooser => (width_at11 * (font_size() / 13.0 - 1.0)).round().max(0.0),
            Growth::Text { text, bold } => column(0.0, text, bold, cx),
            Growth::Field => ((width_at11 + 2.0) * font_size() / DEFAULT_FONT_SIZE as f32).round() - width_at11,
        }
}

/// `tall(22)` high and as wide as [`sized_width`] says.
pub fn sized<E: Styled>(e: E, width_at11: f32, growth: Growth, cx: &App) -> E {
    e.w(px(sized_width(width_at11, growth, cx))).h(px(tall(22.0)))
}

/// The one width several buttons share, that of the one that grew most.
pub fn sized_alike(width_at11: f32, texts: &[&str], bold: bool, cx: &App) -> f32 {
    texts.iter().map(|t| sized_width(width_at11, Growth::Text { text: t, bold }, cx)).fold(width_at11, f32::max)
}

struct Tip(SharedString);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = palette();
        div().bg(p.text).text_color(p.bg).pt(px(5.)).pb(px(5.)).pl(px(8.)).pr(px(8.)).plain_font().child(text(self.0.clone()))
    }
}

/// The window and id of the control with a [`tooltip`] last pressed, and where it was drawn last.
struct LastPress(Option<(AnyWindowHandle, GlobalElementId, Hitbox)>);

impl Global for LastPress {}

/// Before any window opens.
pub(crate) fn init(cx: &mut App) {
    cx.set_global(LastPress(None));
    cx.bind_keys([
        KeyBinding::new("enter", NoAction, Some(BUTTON)),
        // The kit's code actions, which no editor here has, would keep the key from the hotkeys.
        KeyBinding::new(if cfg!(target_os = "macos") { "cmd-." } else { "ctrl-." }, NoAction, Some("Input")),
        // On macOS the kit selects to the start of the line with the key of "Ask AI"; Shift+Cmd+Left still does.
        KeyBinding::new("ctrl-shift-a", NoAction, Some("Input")),
    ]);
    // The kit's own selection, which our tables do not use, would keep these from the page around one that Tab reaches.
    cx.bind_keys(["up", "down"].map(|key| KeyBinding::new(key, NoAction, Some("SuiteRows > DataTable"))));
    #[cfg(target_os = "linux")]
    primary::init(cx);
}

/// The X11 and Wayland PRIMARY selection: what a field selects, a middle click pastes.
#[cfg(target_os = "linux")]
mod primary {
    use std::time::Duration;

    use gpui_kit::base::input::{EditorMode, InputBaseState, InputHit, InputHitArea, InputMode, InputModeKind};
    use gpui_kit::base::{Root, RootPlugin};
    use gpui_kit::*;

    /// GPUI hands PRIMARY the whole text, so the selection goes once it stops changing.
    const SETTLE: Duration = Duration::from_millis(150);

    /// Every field and editor, for a middle click to find the one under the pointer.
    struct Fields<M: InputModeKind>(Vec<WeakEntity<InputBaseState<M>>>);

    impl<M: InputModeKind> Global for Fields<M> {}

    struct MiddleClick;

    impl Render for MiddleClick {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            Empty
        }
    }

    impl RootPlugin for MiddleClick {
        fn style(&self, surface: &mut Stateful<Div>, _: &mut Window, _: &mut App) {
            surface.interactivity().on_mouse_down(MouseButton::Middle, |e, window, cx| {
                if let Some(text) = cx.read_from_primary().and_then(|c| c.text()) {
                    let _ = paste::<InputMode>(e.position, &text, window, cx) || paste::<EditorMode>(e.position, &text, window, cx);
                }
            });
        }

        fn has_open_layers(&self, _: &App) -> bool {
            false
        }
    }

    pub(super) fn init(cx: &mut App) {
        watch::<InputMode>(cx);
        watch::<EditorMode>(cx);
        Root::register_plugin(cx, |_, _| MiddleClick);
    }

    fn watch<M: InputModeKind>(cx: &mut App) {
        cx.set_global(Fields::<M>(Vec::new()));
        cx.observe_new(|_: &mut InputBaseState<M>, window, cx| {
            let Some(window) = window else { return };
            let me = cx.entity();
            let fields = &mut cx.global_mut::<Fields<M>>().0;
            fields.retain(|f| f.is_upgradable());
            fields.push(me.downgrade());
            // Replacing the task drops the write it was waiting to make.
            let (mut last, mut _pending) = (0..0, None::<Task<()>>);
            cx.observe_in(&me, window, move |s, _, window, cx| {
                let range = s.selected_range();
                if range == last {
                    return;
                }
                last = range;
                // Copyable: something is selected and it is no password.
                _pending = (s.is_copyable() && s.focus_handle(cx).is_focused(window)).then(|| {
                    cx.spawn(async move |s, cx| {
                        cx.background_executor().timer(SETTLE).await;
                        let _ = s.update(cx, |s, cx| {
                            if s.is_copyable() {
                                cx.write_to_primary(ClipboardItem::new_string(s.selected_value().to_string()));
                            }
                        });
                    })
                });
            })
            .detach();
        })
        .detach();
    }

    /// Into the field under `at`, where it was pressed, if the user may type there.
    fn paste<M: InputModeKind>(at: Point<Pixels>, text: &str, window: &mut Window, cx: &mut App) -> bool {
        let fields: Vec<_> = cx.global::<Fields<M>>().0.iter().filter_map(WeakEntity::upgrade).collect();
        for f in fields {
            let s = f.read(cx);
            if !s.is_editable() || !s.focus_handle(cx).is_rendered(window) {
                continue;
            }
            let Some(InputHit { area: InputHitArea::Text { offset, .. }, .. }) = s.hit_test(at) else { continue };
            f.update(cx, |s, cx| {
                s.focus(window, cx);
                s.set_selected_range(offset..offset, cx);
                s.insert(text.to_string(), window, cx);
            });
            return true;
        }
        false
    }
}

/// Gives `control` the tooltip `text`, shown as given; [`tip`] gives it a capital. While the menu,
/// list or dialog a press on the control opened is open, the control shows no tooltip: gpui would
/// bring one up over it.
pub fn tooltip<E: StatefulInteractiveElement + ParentElement>(control: E, text: impl Into<SharedString>) -> E {
    let text = text.into();
    let drawn = Rc::new(RefCell::new(None::<(GlobalElementId, Hitbox)>));
    let (pressed, tipped) = (drawn.clone(), drawn.clone());
    control
        .capture_any_mouse_down(move |_, window, cx| {
            if let Some((id, hitbox)) = pressed.borrow().clone() {
                cx.set_global(LastPress(Some((window.window_handle(), id, hitbox))));
            }
        })
        .tooltip(move |window, cx| {
            let me = |id: &GlobalElementId| tipped.borrow().as_ref().is_some_and(|(mine, _)| mine == id);
            let pressed = cx.global::<LastPress>().0.as_ref().filter(|(w, id, _)| *w == window.window_handle() && me(id));
            // A context menu shows only in the focus; gpui still shows a tooltip pending at the press under the dialog it opened.
            if let Some((.., hitbox)) = pressed
                && (GlobalState::is_in_deferred_context(cx) || window.context_stack().iter().any(|c| c.contains("PopupMenu")) || !hitbox.is_hovered(window))
            {
                return cx.new(|_| EmptyView).into();
            }
            cx.new(|_| Tip(text.clone())).into()
        })
        .child(
            canvas(
                move |b, window, cx| {
                    let id = window.with_global_id("tooltip".into(), |id, _| id.clone());
                    let hitbox = window.insert_hitbox(b, HitboxBehavior::Normal);
                    if let Some((w, pressed, at)) = &mut cx.global_mut::<LastPress>().0
                        && *w == window.window_handle()
                        && *pressed == id
                    {
                        *at = hitbox.clone();
                    }
                    drawn.replace(Some((id, hitbox)));
                },
                |_, _, _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
}

/// The key context of a control that Enter presses wherever it is.
const BUTTON: &str = "RustSuiteButton";

/// Shows which control the keyboard acts on. `joined` draws the ring inside the edges, for a
/// control that touches its neighbours.
pub fn focus_ring(s: StyleRefinement, joined: bool) -> StyleRefinement {
    let p = palette();
    let band = |color: Hsla, spread: f32| BoxShadow { color, offset: Point::default(), blur_radius: px(0.), spread_radius: px(spread), inset: joined };
    // The gap keeps the ring apart from a button filled with the ring's own colour.
    s.shadow(if joined { vec![band(p.bg, 3.), band(p.control, 2.)] } else { vec![band(p.control, 3.), band(p.bg, 1.)] })
}

/// Puts `control` in the Tab order; Space and Enter click it. In a dialog Enter stays the default
/// button's: [`button_stop`] is for what Enter presses there too. The mouse leaves the focus where
/// it is, so typing goes on in an editor after a click on a button.
pub fn tab_stop(control: Stateful<Div>, enabled: bool, joined: bool) -> Stateful<Div> {
    control
        .tab_index(0)
        .tab_stop(enabled)
        .key_context("RustSuiteControl")
        .focus_visible(move |s| focus_ring(s, joined))
        .on_any_mouse_down(|_, window, _| window.prevent_default())
        .on_key_down(|e, _, cx| {
            if matches!(e.keystroke.key.as_str(), "space" | "enter") && !e.keystroke.modifiers.modified() {
                cx.stop_propagation();
            }
        })
}

pub fn button_stop(control: Stateful<Div>, enabled: bool, joined: bool) -> Stateful<Div> {
    tab_stop(control, enabled, joined).key_context(BUTTON)
}

/// Lets tests find a [`tab_stop`] control by its id and see whether it has the focus. They see focus
/// only through a handle given to `track_focus`: `focus`, or else one the control keeps while drawn.
pub fn observed(mut control: Stateful<Div>, focus: Option<FocusHandle>, enabled: bool, window: &mut Window, cx: &mut App) -> ObservedElement<Stateful<Div>> {
    let focus = focus.unwrap_or_else(|| {
        let id = control.interactivity().element_id.clone().expect("a tab stop has an id");
        window.use_keyed_state(id, cx, |_, cx| cx.focus_handle()).read(cx).clone()
    });
    control.test_support().track_focus(&focus.tab_stop(enabled))
}

/// Whether the keyboard is on a dialog's close button. That has no key context of its own, so Enter
/// there reaches the dialog's `on_ok` as well.
pub fn on_close_button(window: &Window, cx: &App) -> bool {
    window.focused(cx).is_some_and(|f| f.tab_stop) && window.context_stack().last().is_some_and(|c| c.contains("Dialog"))
}

/// Opens a dialog that, once drawn, puts the focus on its first text field, or on `button` when it
/// has none. A control the opener focuses itself keeps the focus.
pub(crate) fn open_dialog(window: &mut Window, cx: &mut App, button: &FocusHandle, build: impl Fn(Dialog, &mut Window, &mut App) -> Dialog + 'static) {
    let opened: Rc<RefCell<Option<FocusHandle>>> = Rc::default();
    let (pending, button) = (opened.clone(), button.clone());
    window.open_dialog(cx, move |dialog, window, cx| {
        if let Some(dialog) = pending.borrow_mut().take() {
            let button = button.clone();
            window.defer(cx, move |window, cx| {
                if !dialog.is_focused(window) {
                    return;
                }
                let mut seen = Vec::new();
                while !window.context_stack().iter().any(|c| c.contains("Input")) {
                    window.focus_next(cx);
                    let now = window.focused(cx);
                    if !dialog.contains_focused(window, cx) || seen.contains(&now) {
                        return button.focus(window, cx);
                    }
                    seen.push(now);
                }
            });
        }
        build(dialog, window, cx)
    });
    // The dialog itself, which `open_dialog` focuses.
    *opened.borrow_mut() = window.focused(cx);
}

/// Any content that can open a menu (`.dropdown_menu(..)`) or take a click.
#[derive(IntoElement)]
pub struct Trigger {
    base: Stateful<Div>,
    selected: bool,
}

impl Trigger {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Trigger { base: div().id(id).flex().items_center().cursor_pointer(), selected: false }
    }
}

impl Styled for Trigger {
    fn style(&mut self) -> &mut StyleRefinement {
        self.base.style()
    }
}

impl InteractiveElement for Trigger {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.base.interactivity()
    }
}

impl StatefulInteractiveElement for Trigger {}

impl ParentElement for Trigger {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.base.extend(elements)
    }
}

impl Selectable for Trigger {
    fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    fn is_selected(&self) -> bool {
        self.selected
    }
}

impl DropdownMenu for Trigger {}

impl RenderOnce for Trigger {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        tab_stop(self.base, true, false)
    }
}

/// Whether the pointer is over the element keyed `id`, and the listener that tracks it.
fn hover_state(id: &ElementId, window: &mut Window, cx: &mut App) -> (bool, impl Fn(&bool, &mut Window, &mut App) + 'static) {
    let state = window.use_keyed_state(id.clone(), cx, |_, _| false);
    let now = *state.read(cx);
    (now, move |h: &bool, _: &mut Window, cx: &mut App| {
        let h = *h;
        state.update(cx, |v, cx| {
            if *v != h {
                *v = h;
                cx.notify();
            }
        })
    })
}

pub fn heading(text: &str) -> Div {
    div().heading_font().text_color(palette().tab_text_on).child(crate::ui::text(sentence(text)))
}

/// Recorded for headless tests under the `test-support` feature; otherwise plain text.
pub fn text(text: impl Into<SharedString>) -> impl IntoElement {
    use gpui_kit::base::TestTextExt as _;
    let text: SharedString = text.into();
    text.clone().test_text(text)
}

pub fn label(text: &str) -> Div {
    div().plain_font().text_color(palette().text).child(crate::ui::text(sentence(text)))
}

pub fn bold(text: &str) -> Div {
    let p = palette();
    div().bold_font().text_color(if is_dark() { p.tab_text_on } else { p.text }).child(crate::ui::text(sentence(text)))
}

#[derive(Clone, Copy, PartialEq)]
enum Mark {
    Tick,
    Radio,
    Switch,
}

type Change = Choice<bool>;

/// A tick box, radio button or switch. The state is the caller's: `on_change` is told the new one.
#[derive(IntoElement)]
pub struct Check {
    id: ElementId,
    text: SharedString,
    on: bool,
    mark: Mark,
    disabled: bool,
    gap: f32,
    on_change: Option<Change>,
}

impl Check {
    pub fn gap(mut self, gap: f32) -> Self {
        self.gap = gap;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// A radio button only ever turns on.
    pub fn on_change(mut self, f: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(f));
        self
    }
}

pub fn check(id: impl Into<ElementId>, text: &str, selected: bool) -> Check {
    Check { id: id.into(), text: sentence(text).into(), on: selected, mark: Mark::Tick, disabled: false, gap: 4.0, on_change: None }
}

pub fn radio(id: impl Into<ElementId>, text: &str, selected: bool) -> Check {
    Check { mark: Mark::Radio, ..check(id, text, selected) }
}

/// For an on/off state that takes effect at once.
pub fn switch_box(id: impl Into<ElementId>, text: &str, selected: bool) -> Check {
    Check { mark: Mark::Switch, gap: 10.0, ..check(id, text, selected) }
}

pub fn switch_icon(on: bool) -> Glyph {
    let p = palette();
    let big = font_growth() > 0;
    let (w, h) = if big { (28.0, 16.0) } else { (24.0, 13.0) };
    let track = if on {
        p.control
    } else if big && !is_dark() {
        shade(|p| p.toggle_off, hex(0xB0AFAF))
    } else {
        p.toggle_off
    };
    let knob = if !big || on || is_dark() { white() } else { black() };
    Glyph::new(&format!("switchbox-track-{big}"), w, h, track, |g| {
        g.round_rect(0.0, 0.0, w, h, h, true);
    })
    .layer(&format!("switchbox-knob-{big}-{on}"), knob, |g| {
        match (big, on) {
            (false, _) => g.ellipse(if on { 14.0 } else { 3.0 }, 3.0, 7.0, 7.0, true),
            (true, true) => g.ellipse(15.0, 3.0, 10.0, 10.0, true),
            (true, false) => g.ellipse(3.0, 4.0, 8.0, 8.0, true),
        };
    })
}

impl RenderOnce for Check {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = palette();
        let (hovered, on_hover) = hover_state(&self.id, window, cx);
        let enabled = !self.disabled;
        let icon = match self.mark {
            Mark::Switch => switch_icon(self.on),
            m => check_icon(m == Mark::Radio, self.on, enabled, hovered),
        };
        let (on, radio, change) = (self.on, self.mark == Mark::Radio, self.on_change);
        let stops = enabled && change.is_some();
        observed(tab_stop(div().id(self.id), stops, false), None, stops, window, cx)
            .flex()
            .flex_none()
            .items_center()
            .gap(px(self.gap))
            .pt(px(3.))
            .pb(px(3.))
            .plain_font()
            .line_height(px(font_height()))
            .text_color(if enabled { p.text } else { p.disabled_text })
            .on_hover(on_hover)
            .when(enabled, |d| {
                d.cursor_pointer().on_click(move |_, window, cx| {
                    if let Some(f) = &change
                        && !(radio && on)
                    {
                        f(if radio { true } else { !on }, window, cx);
                    }
                })
            })
            .child(icon)
            .when(!self.text.is_empty(), |d| d.child(crate::ui::text(self.text)))
    }
}

/// The label gets a leading capital.
pub fn button(id: impl Into<ElementId>, text: &str) -> FlatButton {
    FlatButton::new(id, sentence(text))
}

pub fn button_tip(id: impl Into<ElementId>, text: &str, tooltip: &str) -> FlatButton {
    button(id, text).tip(tip(tooltip))
}

/// The one button on a panel that starts its main action.
pub fn primary_button(id: impl Into<ElementId>, text: &str, tooltip: Option<&str>) -> FlatButton {
    let b = button(id, text).primary(true);
    match tooltip {
        Some(t) => b.tip(tip(t)),
        None => b,
    }
}

/// One width for a row of buttons: the widest one's, and at least `em(84)`.
pub fn same_size(buttons: Vec<FlatButton>, cx: &App) -> Vec<FlatButton> {
    let w = buttons.iter().map(|b| b.natural_width(cx)).fold(em(84.0), f32::max);
    buttons.into_iter().map(|b| b.w(px(w))).collect()
}

/// The width of a text input, in columns, when nothing stretches it.
pub const FIELD_COLUMNS: usize = 24;

/// `columns` times an 'm' of the interface font, plus a field's insets.
pub fn columns_width(columns: usize, cx: &App) -> f32 {
    columns as f32 * text_width("m", font_size(), false, cx) + 12.0
}

pub fn field_state(text: &str, window: &mut Window, cx: &mut Context<InputState>) -> InputState {
    InputState::new(window, cx).default_value(text.to_string())
}

pub fn password_state(text: &str, window: &mut Window, cx: &mut Context<InputState>) -> InputState {
    field_state(text, window, cx).masked(true)
}

/// For `on_mouse_down_out` around a field that takes its value when the typing ends: a press on a
/// button leaves the focus in the field.
pub fn end_typing<T: EventEmitter<InputEvent>>(state: &Entity<T>) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
    let state = state.clone();
    move |_, _, cx| state.update(cx, |_, cx| cx.emit(InputEvent::Blur))
}

/// In the text area in `around`, Tab goes on to the next control, as in any other field of the suite.
pub fn tab_leaves<E: InteractiveElement>(around: E) -> E {
    around
        .capture_action(|_: &IndentInline, window, cx| {
            cx.stop_propagation();
            window.focus_next(cx);
        })
        .capture_action(|_: &OutdentInline, window, cx| {
            cx.stop_propagation();
            window.focus_prev(cx);
        })
}

pub fn search_state(window: &mut Window, cx: &mut Context<InputState>) -> InputState {
    InputState::new(window, cx).placeholder("Search")
}

/// Fills the width it is given; on a loose row, give it `.w(px(ui::columns_width(ui::FIELD_COLUMNS,
/// cx)))`.
pub fn field(state: &Entity<InputState>) -> Input {
    let p = palette();
    Input::new(state).bg(p.field_bg).h(px(tall(22.0))).pt(px(2.)).pb(px(2.)).pl(px(5.)).pr(px(5.)).rounded(px(theme::RADIUS)).text_size(px(font_size()))
}

pub fn disabled_field(state: &Entity<InputState>) -> Input {
    disabled_outline(field(state).disabled(true))
}

/// For a number: 64px wide at 11px.
pub fn short_field(state: &Entity<InputState>, cx: &App) -> Input {
    sized(field(state), 64.0, Growth::Field, cx)
}

pub fn search_field(state: &Entity<InputState>) -> Input {
    let p = palette();
    let big = font_growth() > 0;
    let glass = if big { glyphs::search(16.0, p.tab_text_on) } else { glyphs::search(14.0, p.muted) };
    field(state).pl(px(if big { 7.0 } else { 5.0 })).pr(px(if big { 6.0 } else { 7.0 })).suffix(glass)
}

/// A wrapping paragraph up to 90 characters wide.
pub fn note(text: &str, cx: &App) -> Div {
    let (cols, _) = note_size(text.chars().count());
    div().max_w(px(cols as f32 * text_width("m", font_size(), false, cx))).plain_font().text_color(palette().text).child(crate::ui::text(text.to_string()))
}

/// `field` stretches, with `trailing` at its own width 6px to the right.
pub fn field_with(field: impl IntoElement, trailing: impl IntoElement) -> Div {
    div().flex().items_center().gap(px(6.)).w_full().child(div().flex_1().min_w_0().child(field)).child(div().flex_none().child(trailing))
}

/// Parts 5px apart with no space around them.
pub fn row(parts: impl IntoIterator<Item = AnyElement>) -> Div {
    div().flex().items_center().gap(px(5.)).children(parts)
}

pub fn vbox(parts: impl IntoIterator<Item = AnyElement>) -> Div {
    div().flex().flex_col().items_start().children(parts)
}

pub fn button_column(buttons: Vec<FlatButton>) -> Div {
    div().flex().flex_col().flex_none().items_stretch().gap(px(5.)).children(buttons)
}

/// The content always takes the pane's width, so nothing scrolls sideways.
pub fn scroll_column(id: impl Into<ElementId>, content: impl IntoElement) -> impl IntoElement {
    div().id(id).size_full().overflow_y_scrollbar().child(div().w_full().flex_none().child(content))
}

/// The `GRID` hairline box a table sits in.
pub fn table_box(table: impl IntoElement) -> Div {
    let p = palette();
    div().size_full().border_1().border_color(p.border).bg(p.content).child(table)
}

pub use crate::theme::flat_split_pane::{divider, split};

fn funnel_icon() -> Glyph {
    let big = font_growth() > 0;
    Glyph::new(&format!("filter-funnel-{big}"), 14.0, 14.0, palette().text, |g| {
        g.stroke(if big { 1.4 } else { 1.2 }, Cap::Round, Join::Round);
        if big {
            let (a, d) = (12.4 / 11.0, 12.4 / 10.5);
            g.transform(Some([a, 0.0, 0.0, d, 0.8 - 1.5 * a, 0.8 - 2.0 * d]));
        }
        g.poly(&[(1.5, 2.0), (12.5, 2.0), (8.3, 7.2), (8.3, 12.5), (5.7, 11.0), (5.7, 7.2)], true, false);
    })
}

pub fn filter_button(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Stateful<Div> {
    let p = palette();
    let d = button_stop(div().id(id), true, false)
        .flex()
        .items_center()
        .gap(px(if font_growth() > 0 { 6.0 } else { 4.0 }))
        .bg(p.surface)
        .cursor_pointer()
        .plain_font()
        .line_height(px(font_height()))
        .text_color(p.text)
        .map(|d| tooltip(d, "click to open the filter and full-text search"))
        .child(funnel_icon())
        .child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(text.into()));
    rounded_border(d, p.border, theme::RADIUS, [5.0, 9.0, 5.0, 8.0])
}

/// What follows the filter button, which decides the space before it.
pub enum BarPart {
    Field(AnyElement),
    Check(AnyElement),
    Button(AnyElement),
    Other(AnyElement),
}

pub fn filter_bar(filter_button: Stateful<Div>, right: Vec<BarPart>) -> Div {
    let n = right.len();
    let parts = right.into_iter().enumerate().map(move |(i, part)| {
        let last = i + 1 == n;
        let (left, e, field) = match part {
            BarPart::Field(e) => (10.0, e, true),
            BarPart::Check(e) => (10.0, e, false),
            BarPart::Button(e) => (if last { -1.0 } else { 5.0 }, e, false),
            BarPart::Other(e) => (8.0, e, false),
        };
        let e = if field { div().w_full().child(e).into_any_element() } else { e };
        div().flex_none().flex().items_center().ml(px(left)).mr(px(2.)).when(field, |d| d.w(px(233.0 + 25.0 * font_growth() as f32))).child(e)
    });
    // Laid over its cell, the button takes the height the parts give the bar.
    let button = div().flex().flex_1().min_w_0().relative().map(|d| if n == 0 { d.child(filter_button.flex_1()) } else { d.child(filter_button.absolute().inset_0()) });
    div().flex().items_stretch().w_full().pt(px(5.)).pl(px(10.)).pb(px(5.)).pr(px(3.)).child(button).children(parts)
}

pub struct FormRow {
    label: AnyElement,
    label_text: Option<String>,
    field: Option<AnyElement>,
    natural: bool,
}

impl FormRow {
    /// The control stretches across the row.
    pub fn new(label: &str, field: impl IntoElement) -> Self {
        FormRow { label: crate::ui::label(label).into_any_element(), label_text: Some(sentence(label)), field: Some(field.into_any_element()), natural: false }
    }

    /// The control keeps its own width.
    pub fn natural(label: &str, field: impl IntoElement) -> Self {
        FormRow { natural: true, ..FormRow::new(label, field) }
    }

    /// A row that owns the whole width: a radio button or tick box the rows beneath belong to.
    pub fn spanning(e: impl IntoElement) -> Self {
        FormRow { label: e.into_any_element(), label_text: None, field: None, natural: false }
    }

    pub fn element(label: impl IntoElement, field: impl IntoElement) -> Self {
        FormRow { label: label.into_any_element(), label_text: None, field: Some(field.into_any_element()), natural: false }
    }
}

/// Labels in a shared first column, fields stretched across the rest.
pub fn form(rows: Vec<FormRow>, cx: &App) -> Div {
    let label_w = rows.iter().filter_map(|r| r.label_text.as_deref()).map(|t| text_width(t, font_size(), false, cx).ceil()).fold(0.0, f32::max);
    div().flex().flex_col().w_full().children(rows.into_iter().map(move |r| {
        match r.field {
            None => div().w_full().pb(px(5.)).child(r.label),
            Some(field) => div()
                .flex()
                .items_center()
                .w_full()
                .pb(px(5.))
                .child(div().flex_none().min_w(px(label_w)).mr(px(5.)).child(r.label))
                .child(div().flex().flex_1().min_w_0().child(if r.natural { div().flex_none().child(field) } else { div().w_full().child(field) })),
        }
    }))
}

/// One row of a side panel, the label `label_width` wide.
pub fn labelled(label: &str, label_width: f32, control: impl IntoElement, row_height: f32) -> Div {
    div()
        .flex()
        .items_center()
        .w_full()
        .min_w(px(label_width + 40.0))
        .h(px(tall(row_height)))
        .child(crate::ui::label(label).flex_none().w(px(label_width)))
        .child(div().flex_1().min_w_0().child(control))
}

fn fold_mark(open: bool) -> Glyph {
    let text = palette().text;
    if font_growth() > 0 { glyphs::fold(text, open, 1.5) } else { glyphs::chevron(16.0, text, if open { 2 } else { 1 }, 1.5) }
}

/// A collapsible block that keeps its own fold state.
#[derive(IntoElement)]
pub struct Section {
    id: ElementId,
    title: SharedString,
    description: Option<SharedString>,
    body: AnyElement,
}

pub fn section(id: impl Into<ElementId>, title: impl Into<SharedString>, description: Option<&str>, body: impl IntoElement) -> Section {
    Section {
        id: id.into(),
        title: title.into(),
        description: description.filter(|d| !d.trim().is_empty()).map(|d| SharedString::from(d.to_string())),
        body: body.into_any_element(),
    }
}

impl RenderOnce for Section {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = palette();
        let open = window.use_keyed_state(self.id.clone(), cx, |_, _| true);
        let shown = *open.read(cx);
        let fold = IconButton::new((self.id.clone(), "fold"), fold_mark(shown))
            .tip(if shown { "Collapse this section" } else { "Expand this section" })
            .pt(px(0.))
            .pb(px(0.))
            .pl(px(4.))
            .pr(px(1.))
            .on_click(move |_, _, cx| {
                open.update(cx, |v, cx| {
                    *v = !*v;
                    cx.notify();
                })
            });
        div()
            .flex()
            .flex_col()
            .w_full()
            .border_t_1()
            .border_color(p.border)
            .pt(px(7.))
            .pl(px(10.))
            .pb(px(10.))
            .pr(px(10.))
            .child(div().flex().items_center().justify_between().h(px(tall(22.0))).child(div().plain_font().text_color(p.text).child(self.title)).child(fold))
            .when(shown, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .w_full()
                        .pt(px(18.))
                        .when_some(self.description, |d, text| d.child(div().pr(px(14.)).pb(px(15.)).plain_font().text_color(p.text).child(text)))
                        .child(self.body),
                )
            })
    }
}

/// A word set apart from the text around it.
pub fn pill(text: impl Into<SharedString>, color: Hsla) -> Div {
    div().flex_none().px(px(6.)).rounded(px(theme::RADIUS)).border_1().border_color(color.opacity(0.5)).text_color(color).child(crate::ui::text(text))
}

/// What stands for how bad a finding is.
pub fn severity_color(severity: Severity) -> Hsla {
    let p = palette();
    match severity {
        Severity::Critical | Severity::High => p.error_red,
        Severity::Medium => hex(if is_dark() { 0xF0A040 } else { 0xB86200 }),
        Severity::Low => p.control,
        Severity::Info => p.muted,
    }
}

/// A joined run of mutually exclusive views; the choice is the caller's.
pub fn segmented(id: impl Into<ElementId>, labels: &[&str], selected: usize, on_choose: impl Fn(usize, &mut Window, &mut App) + 'static) -> Segmented {
    Segmented { id: id.into(), labels: labels.iter().map(|l| l.to_string().into()).collect(), selected, on_choose: Rc::new(on_choose) }
}

type OnChoose = Rc<dyn Fn(usize, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct Segmented {
    id: ElementId,
    labels: Vec<SharedString>,
    selected: usize,
    on_choose: OnChoose,
}

impl RenderOnce for Segmented {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = palette();
        let n = self.labels.len();
        div().flex().flex_none().children(self.labels.into_iter().enumerate().map(|(i, text)| {
            let on = i == self.selected;
            let f = self.on_choose.clone();
            let segment = button_stop(div().id((self.id.clone(), i.to_string())), true, true)
                .flex()
                .items_center()
                .justify_center()
                .pt(px(5.))
                .pb(px(5.))
                .pl(px(12.))
                .pr(px(12.))
                .bg(if on { p.control } else { p.segment_off })
                .when(i == 0, |d| d.rounded_l(px(theme::RADIUS / 2.0)))
                .when(i + 1 == n, |d| d.rounded_r(px(theme::RADIUS / 2.0)))
                .plain_font()
                .line_height(px(font_height()))
                .text_color(if on { white() } else { p.text })
                .cursor_pointer()
                .role(Role::RadioButton)
                .aria_label(text.clone())
                .aria_toggled(on.into())
                .on_click(move |_, window, cx| f(i, window, cx))
                .child(crate::ui::text(text));
            observed(segment, None, true, window, cx)
        }))
    }
}

/// A modal dialog: an optional message mark, the content, and the buttons at the right.
pub struct OptionDialog {
    title: SharedString,
    kind: Option<DialogKind>,
    width: f32,
    buttons: Vec<SharedString>,
    primary: Option<usize>,
    default: Option<usize>,
}

impl OptionDialog {
    pub fn new(title: impl Into<SharedString>) -> Self {
        OptionDialog { title: title.into(), kind: None, width: em(420.0), buttons: vec!["OK".into()], primary: None, default: None }
    }

    pub fn kind(mut self, kind: DialogKind) -> Self {
        self.kind = Some(kind);
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    /// Left to right; "OK" by default.
    pub fn buttons(mut self, buttons: &[&str]) -> Self {
        self.buttons = buttons.iter().map(|b| SharedString::from(b.to_string())).collect();
        self
    }

    pub fn primary(mut self, index: usize) -> Self {
        self.primary = Some(index);
        self
    }

    /// The button Enter chooses when it is not the primary one, such as "Yes" of a question in
    /// which neither is filled.
    pub fn default_button(mut self, index: usize) -> Self {
        self.default = Some(index);
        self
    }

    /// Wider than asked for when its buttons need it. `on_answer` is told the index of the button,
    /// or `None` when the window was closed without one.
    pub fn show(
        self,
        window: &mut Window,
        cx: &mut App,
        body: impl Fn(&mut Window, &mut App) -> AnyElement + 'static,
        on_answer: impl Fn(Option<usize>, &mut Window, &mut App) + 'static,
    ) {
        let answered = Rc::new(Cell::new(false));
        let on_answer = Rc::new(on_answer);
        let body = Rc::new(body);
        let default = self.default.or(self.primary).unwrap_or(0);
        let first = cx.focus_handle().tab_stop(true);
        let first_button = first.clone();
        open_dialog(window, cx, &first, move |dialog, window, cx| {
            let p = palette();
            let content = body(window, cx);
            // The gaps between the buttons, and the dialog's own padding.
            let mut room = 6.0 * (self.buttons.len() as f32 - 1.0) + 32.0;
            let mut buttons = Vec::new();
            for (i, text) in self.buttons.iter().enumerate() {
                let (answered, on_answer) = (answered.clone(), on_answer.clone());
                let button = FlatButton::new(("option", i), text.clone()).primary(self.primary == Some(i)).when(i == default, |b| b.track_focus(&first_button));
                let width = button.natural_width(cx).max(em(84.0)).ceil();
                room += width;
                buttons.push(button.w(px(width)).on_click(move |_, window, cx| {
                    answered.set(true);
                    window.close_dialog(cx);
                    on_answer(Some(i), window, cx);
                }));
            }
            let (ok_answered, ok_answer) = (answered.clone(), on_answer.clone());
            let (answered, on_answer) = (answered.clone(), on_answer.clone());
            dialog
                .title(crate::ui::text(self.title.clone()))
                .centered()
                .w(px(self.width.max(room)))
                .bg(p.bg)
                .overlay_closable(false)
                // The answer waits until this dialog has closed, as a click's does, so a dialog it
                // opens is not the one the close takes away.
                .on_ok(move |_, window, cx| {
                    if !on_close_button(window, cx) && !ok_answered.replace(true) {
                        let ok_answer = ok_answer.clone();
                        window.defer(cx, move |window, cx| ok_answer(Some(default), window, cx));
                    }
                    true
                })
                .on_close(move |_, window, cx| {
                    if !answered.replace(true) {
                        on_answer(None, window, cx);
                    }
                })
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .pt(px(em(14.0) - 16.0).max(px(0.)))
                        .child(
                            div()
                                .flex()
                                .items_start()
                                .gap(px(em(12.0)))
                                .children(self.kind.map(dialog_icon))
                                .child(div().flex_1().min_w_0().plain_font().text_color(p.text).child(content)),
                        )
                        .child(div().flex().justify_end().gap(px(6.)).pt(px(em(14.0))).children(buttons)),
                )
        });
    }
}

pub fn input_dialog(window: &mut Window, cx: &mut App, title: impl Into<SharedString>, prompt: impl Into<SharedString>, on_ok: impl Fn(String, &mut Window, &mut App) + 'static) {
    input_dialog_with(window, cx, title, prompt, "", on_ok);
}

/// The field opens on `initial`, all of it selected.
pub fn input_dialog_with(
    window: &mut Window,
    cx: &mut App,
    title: impl Into<SharedString>,
    prompt: impl Into<SharedString>,
    initial: &str,
    on_ok: impl Fn(String, &mut Window, &mut App) + 'static,
) {
    let prompt: SharedString = prompt.into();
    let initial = initial.to_string();
    let state = cx.new(|cx| InputState::new(window, cx).default_value(initial));
    let (body_state, focus_state) = (state.clone(), state.clone());
    OptionDialog::new(title).kind(DialogKind::Question).buttons(&["OK", "Cancel"]).show(
        window,
        cx,
        move |_, _| div().flex().flex_col().gap(px(6.)).child(text(prompt.clone())).child(field(&body_state)).into_any_element(),
        move |answer, window, cx| {
            if answer == Some(0) {
                on_ok(state.read(cx).value().to_string(), window, cx);
            }
        },
    );
    // Once the dialog has taken the focus, hand it to the field, its text selected.
    window.defer(cx, move |window, cx| {
        focus_state.update(cx, |s, cx| {
            s.focus(window, cx);
            s.select_all(window, cx);
        })
    });
}

pub fn message_dialog(window: &mut Window, cx: &mut App, kind: DialogKind, title: impl Into<SharedString>, text: impl Into<SharedString>) {
    let text: SharedString = text.into();
    OptionDialog::new(title).kind(kind).show(
        window,
        cx,
        move |_, _| div().flex().flex_col().children(text.split('\n').map(|l| div().child(crate::ui::text(l.to_string())))).into_any_element(),
        |_, _, _| {},
    );
}

#[cfg(test)]
mod tests {
    use rustsuite_core::ui::Hotkeys;

    #[test]
    fn the_platform_key_is_a_hotkey_modifier_on_macos_only() {
        let p = super::key_press(&gpui_kit::Keystroke::parse("super-k").unwrap()).unwrap();
        assert_eq!((p.meta, p.ctrl), (cfg!(target_os = "macos"), false));
        assert_eq!(Hotkeys::text(&p).is_some(), cfg!(target_os = "macos"), "Win+K and Super+K are no Ctrl+K");
        let ctrl = super::key_press(&gpui_kit::Keystroke::parse("ctrl-k").unwrap()).unwrap();
        assert_eq!(Hotkeys::text(&ctrl).as_deref(), Some("Ctrl+K"));
    }
}
