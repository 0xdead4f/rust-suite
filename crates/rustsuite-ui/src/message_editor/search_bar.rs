//! The footer search bar the message editor shares with Intruder's positions panel.

use std::rc::Rc;

use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu};
use gpui_kit::component::popover::Popover;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::glyphs::{self, Glyph};
use crate::theme::flat_button::FlatButton;
use crate::theme::{hex, palette, shade};
use crate::ui::{self, Callback, Trigger};

/// Opens above the settings mark.
pub type SettingsPopup = Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>;

/// Opens beneath the settings mark, as a menu.
pub type SettingsMenu = Rc<dyn Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu>;

#[derive(IntoElement)]
pub struct SearchBar {
    id: ElementId,
    field: Entity<InputState>,
    tip: Option<SharedString>,
    on_help: Option<Callback>,
    settings: Option<SettingsPopup>,
    menu: Option<SettingsMenu>,
    on_prev: Option<Callback>,
    on_next: Option<Callback>,
    counts: Vec<AnyElement>,
}

pub fn search_bar(id: impl Into<ElementId>, field: &Entity<InputState>) -> SearchBar {
    SearchBar { id: id.into(), field: field.clone(), tip: None, on_help: None, settings: None, menu: None, on_prev: None, on_next: None, counts: Vec::new() }
}

impl SearchBar {
    pub fn tip(mut self, tip: impl Into<SharedString>) -> Self {
        self.tip = Some(tip.into());
        self
    }

    pub fn on_help(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_help = Some(Rc::new(f));
        self
    }

    /// The cog opens `content` directly above itself.
    pub fn on_settings(mut self, content: impl Fn(&mut Window, &mut App) -> AnyElement + 'static) -> Self {
        self.settings = Some(Rc::new(content));
        self
    }

    /// The cog opens a menu beneath itself.
    pub fn on_settings_menu(mut self, items: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static) -> Self {
        self.menu = Some(Rc::new(items));
        self
    }

    pub fn on_prev(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_prev = Some(Rc::new(f));
        self
    }

    pub fn on_next(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_next = Some(Rc::new(f));
        self
    }

    pub fn count(mut self, count: impl IntoElement) -> Self {
        self.counts.push(count.into_any_element());
        self
    }
}

fn foot_mark(id: ElementId, glyph: Glyph, w: f32, tip: &str, action: Option<Callback>) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .w(px(w))
        .h(px(23.))
        .cursor_pointer()
        .map(|d| ui::tooltip(d, ui::tip(tip)))
        .when_some(action, |d, f| d.on_click(move |_, window, cx| f(window, cx)))
        .child(glyph)
}

fn step_button(id: ElementId, dir: u8, tip: &str, action: Option<Callback>) -> FlatButton {
    let big = ui::font_growth() > 0;
    let side = if big { 25.0 } else { 23.0 };
    FlatButton::new(id, "")
        .icon(glyphs::arrow(if big { 18.0 } else { 15.0 }, palette().text, dir))
        .tip(ui::tip(tip))
        .on_click(move |_, window, cx| {
            if let Some(f) = &action {
                f(window, cx)
            }
        })
        .gap(px(0.))
        .p(px(0.))
        .w(px(side))
        .h(px(side))
        .rounded(px(8.))
}

impl RenderOnce for SearchBar {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let p = palette();
        let big = ui::font_growth() > 0;
        let id = self.id.clone();
        let sub = |s: &str| ElementId::from((id.clone(), s.to_string()));

        let help = foot_mark(sub("help"), glyphs::help(if big { 21.0 } else { 20.0 }, p.text), if big { 29.0 } else { 26.0 }, "Help", self.on_help.clone());
        let gear_w = if big { 28.0 } else { 26.0 };
        let gear =
            Trigger::new(sub("settings")).justify_center().flex_none().w(px(gear_w)).h(px(23.)).map(|d| ui::tooltip(d, ui::tip("Settings"))).child(glyphs::gear(20.0, p.text));
        let settings = match (self.settings, self.menu) {
            (Some(content), _) => {
                Popover::new(sub("settings-popup")).anchor(Anchor::BottomLeft).appearance(false).trigger(gear).content(move |_, window, cx| content(window, cx)).into_any_element()
            }
            (None, Some(items)) => gear.dropdown_menu(move |m, window, cx| items(m, window, cx)).into_any_element(),
            (None, None) => gear.into_any_element(),
        };
        let west = div()
            .flex()
            .flex_none()
            .items_center()
            .child(help)
            .child(settings)
            .child(div().w(px(3.)))
            .child(step_button(sub("prev"), 3, "Previous match", self.on_prev))
            .child(div().w(px(5.)))
            .child(step_button(sub("next"), 0, "Next match", self.on_next));

        // The outline is #C9C9C9 in both built-in themes.
        let field = Input::new(&self.field)
            .bg(p.bg)
            .border_color(shade(|p| p.field_border, hex(0xC9C9C9)))
            .rounded(px(8.))
            .h(px(ui::tall(22.0)))
            .pl(px(8.))
            .pr(px(5.))
            .text_size(px(ui::font_size()))
            .suffix(glyphs::search_left(14.0, p.text));
        let center = div().id(sub("field")).flex_1().min_w_0().when_some(self.tip, ui::tooltip).child(field);

        let n = self.counts.len();
        let mut east = div().flex().flex_none().items_center().h_full().child(div().w(px(12.)));
        for (i, c) in self.counts.into_iter().enumerate() {
            if i > 0 {
                east = east.child(div().w(px(if i == 1 { 7.0 } else { 10.0 }))).child(div().w(px(1.)).h_full().bg(p.border)).child(div().w(px(10.)));
            }
            east = east.child(div().flex().items_center().text_color(p.text).child(c));
        }
        east = east.child(div().w(px(if n > 1 { 10.0 } else { 12.0 })));

        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.))
            .w_full()
            .h(px(if big { 48.0 } else { 46.0 }))
            .pl(px(if big { 3.0 } else { 2.0 }))
            .bg(p.content)
            .border_t_1()
            .border_color(p.border)
            .child(west)
            .child(center)
            .child(east)
    }
}
