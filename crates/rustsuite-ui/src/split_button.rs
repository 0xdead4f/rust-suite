//! A step button joined to a menu arrow in one outline.

use std::rc::Rc;

use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::glyphs::{Cap, Glyph, Join};
use crate::theme::{RADIUS, hex, is_dark, palette, shade};
use crate::ui::{self, Trigger};

type Menu = Rc<dyn Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu>;

/// `forward` points its chevron right, else left.
#[derive(IntoElement)]
pub struct SplitButton {
    id: ElementId,
    forward: bool,
    tip: SharedString,
    disabled: bool,
    action: Option<crate::ui::Callback>,
    menu: Option<Menu>,
}

pub fn split_button(id: impl Into<ElementId>, forward: bool, tip: &str) -> SplitButton {
    SplitButton { id: id.into(), forward, tip: ui::tip(tip).into(), disabled: false, action: None, menu: None }
}

fn size() -> (f32, f32, f32) {
    (ui::roomy(45.0), ui::tall(23.0), 28.0 + ui::font_growth() as f32)
}

impl SplitButton {
    /// The step part stops answering; the menu part still opens.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// A press on the wide part.
    pub fn on_action(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.action = Some(Rc::new(f));
        self
    }

    pub fn on_menu(mut self, f: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static) -> Self {
        self.menu = Some(Rc::new(f));
        self
    }

    fn picture(&self) -> Glyph {
        let p = palette();
        let (w, h, split) = size();
        let enabled = !self.disabled;
        let grey = |light: u32| {
            if enabled {
                p.text
            } else if is_dark() {
                p.muted
            } else {
                shade(|p| p.muted, hex(light))
            }
        };
        let arc = RADIUS * 2.0;
        let (cy, d, cx) = (h / 2.0, if self.forward { 1.0 } else { -1.0 }, if self.forward { 15.5 } else { 13.0 });
        let key = format!("split-{w}-{h}-{split}");
        Glyph::new(&format!("{key}-body"), w, h, p.content, |g| {
            g.round_rect(0.0, 0.0, w, h, arc, true);
        })
        .layer(&format!("{key}-edge"), p.border, |g| {
            g.round_rect(0.5, 0.5, w - 1.0, h - 1.0, arc, false).rect(split, 1.0, 1.0, h - 2.0, true);
        })
        .layer(&format!("{key}-step-{}-{enabled}", self.forward), grey(0xB4B4B4), |g| {
            g.stroke(if enabled { 1.5 } else { 1.2 }, Cap::Round, Join::Round);
            g.poly(&[(cx - d * 2.5, cy - 5.0), (cx + d * 2.5, cy), (cx - d * 2.5, cy + 5.0)], false, false);
        })
        .layer(&format!("{key}-menu"), grey(0xC0C0C0), |g| {
            g.stroke(1.0, Cap::Round, Join::Round);
            g.poly(&[(33.5, cy - 1.5), (36.5, cy + 1.5), (39.5, cy - 1.5)], false, false);
        })
    }
}

impl RenderOnce for SplitButton {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let (w, h, split) = size();
        let picture = self.picture();
        let action = self.action.filter(|_| !self.disabled);
        let id = self.id.clone();
        div()
            .id(self.id.clone())
            .relative()
            .flex_none()
            .w(px(w))
            .h(px(h))
            .map(|d| ui::tooltip(d, self.tip.clone()))
            .child(picture)
            // A dropdown lays its trigger out in a container of its own, so the trigger is sized
            // and the container is what gets positioned.
            .when_some(self.menu, |d, menu| {
                let arrow = Trigger::new((id.clone(), "menu")).cursor_default().w(px(w)).h(px(h));
                d.child(div().absolute().left_0().top_0().child(arrow.dropdown_menu(move |m, window, cx| menu(m, window, cx))))
            })
            // The step part, drawn over the menu's trigger, keeps its presses from it.
            .child(
                ui::button_stop(div().id((id, "step")), action.is_some(), true)
                    .absolute()
                    .left_0()
                    .top_0()
                    .w(px(split))
                    .h(px(h))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .when_some(action, |d, f| d.on_click(move |_, window, cx| f(window, cx))),
            )
    }
}
