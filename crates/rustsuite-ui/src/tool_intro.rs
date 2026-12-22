//! What the Repeater and the Intruder show before anything has been sent to them.

use std::rc::Rc;

use gpui_kit::*;

use crate::empty_state;
use crate::glyphs::{self, Cap, Glyph, Join, Pen};
use crate::theme::{Palette, font_size, hex, is_dark, palette, shade};
use crate::ui::{self, UiFont as _};

/// `light` or `dark` as drawn, or `entry` when a custom theme sets it.
fn tone(entry: fn(&Palette) -> Hsla, light: u32, dark: u32) -> Hsla {
    shade(entry, hex(if is_dark() { dark } else { light }))
}

/// Behind the sketch.
fn pale() -> Hsla {
    tone(|p| p.control_tint, 0xEBF1F6, 0x2B333C)
}

/// The history card, and the request in the dark theme.
fn card() -> Hsla {
    tone(|p| p.card, 0xFBFCFD, 0x3A424B)
}

/// The response.
fn faint() -> Hsla {
    tone(|p| p.bg, 0xF2F6FA, 0x333B44)
}

/// The history card's rows.
fn bar() -> Hsla {
    tone(|p| p.surface_2, 0xE6E6E6, 0x5A626B)
}

/// A size measured at 13px, at the font in use.
fn f(at13: f32) -> f32 {
    at13 * font_size() as f32 / 13.0
}

/// The same, in whole pixels.
fn px_(at13: f32) -> f32 {
    f(at13).round()
}

/// `on_close` closes it for now, `on_never` for good.
#[derive(IntoElement)]
pub struct ToolIntro {
    tool: SharedString,
    about: SharedString,
    art: Glyph,
    art_gap: f32,
    width: f32,
    on_close: crate::ui::Callback,
    on_never: crate::ui::Callback,
}

impl ToolIntro {
    pub fn new(
        tool: &str,
        about: &str,
        art: Glyph,
        art_gap: f32,
        width: f32,
        on_close: impl Fn(&mut Window, &mut App) + 'static,
        on_never: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        ToolIntro { tool: tool.to_string().into(), about: about.to_string().into(), art, art_gap, width, on_close: Rc::new(on_close), on_never: Rc::new(on_never) }
    }
}

impl RenderOnce for ToolIntro {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = palette();
        let never_action = self.on_never.clone();
        let never = ui::button_stop(div().id("intro-never"), true, false)
            .plain_font()
            .text_color(p.accent)
            .cursor_pointer()
            .on_click(move |_, window, cx| never_action(window, cx))
            .child("Don't show this again");
        let state = empty_state::general(Some(self.art), self.art_gap, &self.tool, &self.about, self.width, p.bg, Vec::new()).footer(never, 30.0);
        let close_action = self.on_close.clone();
        let close = glyphs::button("intro-close", glyphs::cross(21.0, p.text), "Close this page", move |window, cx| close_action(window, cx))
            .pt(px(0.))
            .pb(px(0.))
            .pl(px(0.))
            .pr(px(0.))
            .absolute()
            .top(px(6.))
            .right(px(9.))
            .size(px(24.));
        div()
            .size_full()
            .flex()
            .bg(p.bg)
            .child(div().flex_1().min_w_0().h_full().overflow_hidden().child(how_to(&self.tool, cx)))
            .child(div().flex_1().min_w_0().h_full().relative().bg(p.bg).child(state).child(close))
    }
}

fn how_to(tool: &str, cx: &App) -> Div {
    let p = palette();
    let (w, h) = (px_(446.0), px_(408.0));
    let top = px_(85.0);
    let cards = top + px_(116.0);
    let (mx, my, mw) = (px_(72.0), cards + px_(71.0), px_(139.0));
    let fs = font_size();
    let key = |layer: &str| format!("howto-{fs}-{layer}");
    let rows = |g: &mut Pen, y0: f32| {
        for (i, wi) in [115.0, 103.0, 81.0].into_iter().enumerate() {
            g.round_rect(mx + px_(12.0), y0 + i as f32 * px_(14.3), px_(wi), px_(8.0), px_(4.0), true);
        }
    };
    let shapes = Glyph::new(&key("card"), w, h, card(), |g| {
        g.rect(1.0, top, w - 2.0, px_(106.0), true);
    })
    .layer(&key("bars"), bar(), |g| {
        for i in 0..4 {
            g.round_rect(px_(17.0), top + px_(17.0) + i as f32 * px_(19.3), w - px_(18.0), px_(9.0), px_(4.0), true);
        }
    })
    .layer(&key("request"), shade(|p| p.content, if is_dark() { card() } else { white() }), |g| {
        g.rect(1.0, cards, px_(237.0), px_(176.0), true);
    })
    .layer(&key("response"), faint(), |g| {
        g.rect(px_(248.0), cards, w - px_(249.0), px_(176.0), true);
    })
    .layer(&key("pointer"), p.tab_text_on, |g| {
        let (cx, cy) = (px_(50.0), cards + px_(38.0));
        g.poly(&[(cx, cy), (cx + px_(14.0), cy + px_(6.0)), (cx + px_(8.0), cy + px_(8.0)), (cx + px_(6.0), cy + px_(14.0))], true, true);
    })
    .layer(&key("menu"), tone(|p| p.surface, 0xF5F5F5, 0x454D56), |g| {
        g.rect(mx, my, mw, px_(138.0), true);
    })
    .layer(&key("menu-rows"), tone(|p| p.surface_3, 0xD3D3D3, 0x6A727B), |g| {
        rows(g, my + px_(12.0));
        rows(g, my + px_(89.0));
    })
    .layer(&key("chosen"), p.control, |g| {
        g.rect(mx, my + px_(54.0), mw, px_(28.0), true);
    })
    .layer(&key("way"), tone(|p| p.border, 0xC4CBD3, 0x6A727B), |g| {
        g.stroke(1.0, Cap::Round, Join::Round).dash(Some(&[2.0, 3.0]));
        let (x0, y0, x3, y3) = (px_(168.0), cards + px_(46.0), px_(226.0), cards + px_(140.0));
        let (x1, y1, x2, y2) = (px_(300.0), cards + px_(40.0), px_(305.0), cards + px_(140.0));
        g.path(&format!("M{x0} {y0} C{x1} {y1} {x2} {y2} {x3} {y3}"), &[(x0, y0), (x1, y1), (x2, y2), (x3, y3)], false);
        g.stroke(1.0, Cap::Square, Join::Miter).dash(None);
        g.line(px_(222.0), cards + px_(140.0), px_(227.0), cards + px_(137.0));
        g.line(px_(222.0), cards + px_(140.0), px_(227.0), cards + px_(143.0));
    });
    let at = |text: String, x: f32, baseline: f32, size: f32, color: Hsla| ui::text_at(text, x, baseline, size, false, color, cx);
    let block = div()
        .relative()
        .flex_none()
        .left(px(1.))
        .top(px(4.))
        .w(px(w))
        .h(px(h))
        .child(shapes)
        .child(at(format!("To get started, send a request to {tool}"), 0.0, px_(16.0), f(22.0), p.tab_text_on))
        .child(at("from anywhere in RustSuite.".into(), 0.0, px_(47.0), f(22.0), p.tab_text_on))
        .child(at("Request".into(), px_(10.0), cards + px_(21.0), f(14.5), p.muted))
        .child(at("Response".into(), px_(258.0), cards + px_(21.0), f(14.5), p.muted))
        .child(at("Right-click".into(), px_(76.0), cards + px_(51.0), f(13.5), p.tab_text_on))
        .child(at(format!("Send to {tool}"), mx + px_(10.0), my + px_(73.0), f(13.5), white()));
    div().size_full().flex().items_center().justify_center().bg(pale()).child(block)
}

/// The Repeater's mark: a loop of two arrows.
pub fn repeat() -> Glyph {
    empty_state::icon("repeat", |g| {
        g.path("M3 11V9a4 4 0 0 1 4-4h14", &[(3.0, 11.0), (21.0, 5.0)], false).poly(&[(17.0, 1.0), (21.0, 5.0), (17.0, 9.0)], false, false);
        g.path("M21 13v2a4 4 0 0 1-4 4H3", &[(21.0, 13.0), (3.0, 19.0)], false).poly(&[(7.0, 15.0), (3.0, 19.0), (7.0, 23.0)], false, false);
    })
}

/// The Intruder's mark: a crosshair.
pub fn crosshair() -> Glyph {
    empty_state::icon("crosshair", |g| {
        g.ellipse(4.0, 4.0, 16.0, 16.0, false).ellipse(10.5, 10.5, 3.0, 3.0, true);
        g.line(12.0, 1.0, 12.0, 7.0).line(12.0, 17.0, 12.0, 23.0).line(1.0, 12.0, 7.0, 12.0).line(17.0, 12.0, 23.0, 12.0);
    })
}
