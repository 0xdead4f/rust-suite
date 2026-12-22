//! The small switch of a settings row.

use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::glyphs::Glyph;
use crate::theme::{hex, is_dark, palette, shade};
use crate::ui;

pub fn width() -> f32 {
    24.0 + 2.0 * ui::font_growth() as f32
}

pub fn height() -> f32 {
    14.0 + ui::font_growth() as f32
}

#[derive(IntoElement)]
pub struct SmallSwitch {
    id: ElementId,
    on: bool,
    on_toggle: Option<crate::ui::Choice<bool>>,
}

pub fn small_switch(id: impl Into<ElementId>, on: bool) -> SmallSwitch {
    SmallSwitch { id: id.into(), on, on_toggle: None }
}

impl SmallSwitch {
    pub fn on_toggle(mut self, f: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Rc::new(f));
        self
    }
}

pub fn picture(on: bool) -> Glyph {
    let p = palette();
    let (w, h, grow) = (width(), height(), ui::font_growth() as f32);
    let track = if on {
        p.control
    } else if is_dark() {
        p.toggle_off
    } else {
        shade(|p| p.toggle_off, hex(0xB0AFAF))
    };
    let knob = if on || is_dark() { white() } else { black() };
    let r = 2.6 + if on { 1.5 } else { 0.45 } * grow;
    let cx = if on { w - 6.5 - 0.5 * grow } else { 6.5 + 0.25 * grow };
    let cy = h / 2.0;
    Glyph::new(&format!("smallswitch-{w}-{h}"), w, h, track, |g| {
        g.round_rect(0.0, 0.0, w, h, h, true);
    })
    .layer(&format!("smallswitch-knob-{w}-{h}-{on}"), knob, |g| {
        g.ellipse(cx - r, cy - r, 2.0 * r, 2.0 * r, true);
    })
}

impl RenderOnce for SmallSwitch {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let on = self.on;
        ui::tab_stop(div().id(self.id), self.on_toggle.is_some(), false)
            .flex_none()
            .rounded_full()
            .w(px(width()))
            .h(px(height()))
            .cursor_pointer()
            .when_some(self.on_toggle, |d, f| d.on_click(move |_, window, cx| f(!on, window, cx)))
            .child(picture(on))
    }
}
