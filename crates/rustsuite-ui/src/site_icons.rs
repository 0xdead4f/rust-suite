//! Icons for the site map tree: a padlock for a host, a folder, a page, and a cog for a request
//! with parameters.

use gpui_kit::Hsla;

use crate::glyphs::{Cap, Glyph, Join, Pen};
use crate::theme::{hex, palette};
use crate::ui;

fn tone(c: Hsla, muted: bool) -> Hsla {
    if muted { Hsla { a: 110.0 / 255.0, ..c } } else { c }
}

fn cached(key: &str, color: Hsla, draw: impl FnOnce(&mut Pen)) -> Glyph {
    let f = (16.0 + ui::font_growth() as f32) / 16.0;
    Glyph::new(&format!("site-{key}"), 16.0, 16.0, color, |g| {
        g.stroke(1.25, Cap::Round, Join::Round);
        draw(g)
    })
    .scale(f)
}

/// Open and red for http, so the plain-text site stands out. Muted when out of scope.
pub fn host(secure: bool, muted: bool) -> Glyph {
    let c = tone(if secure { palette().text } else { hex(0xD51F3D) }, muted);
    cached(&format!("host-{secure}"), c, |g| {
        let shackle = if secure { "M5 7.2 L5 5 C5 1.2 11 1.2 11 5 L11 7.2" } else { "M11 7.2 L11 4.4 C11 0.6 5 0.6 5 4.4 L5 5.2" };
        g.path(shackle, &[(5.0, 1.2), (11.0, 7.2)], false);
        g.round_rect(2.6, 7.2, 10.8, 7.6, 2.6, false);
        g.ellipse(7.1, 9.6, 1.8, 1.8, true);
        g.line(8.0, 10.8, 8.0, 12.4);
    })
}

pub fn folder(muted: bool) -> Glyph {
    cached("folder", tone(palette().text, muted), |g| {
        g.path(
            "M1.6 4.4 Q1.6 2.8 3.2 2.8 L6.2 2.8 L7.8 4.6 L12.8 4.6 Q14.4 4.6 14.4 6.2 L14.4 11.6 Q14.4 13.2 12.8 13.2 L3.2 13.2 Q1.6 13.2 1.6 11.6 Z",
            &[(1.6, 2.8), (14.4, 13.2)],
            false,
        );
    })
}

pub fn page(muted: bool) -> Glyph {
    cached("page", tone(palette().text, muted), |g| {
        g.path("M4.6 1.6 L9.4 1.6 L13 5.2 L13 12.8 Q13 14.4 11.4 14.4 L4.6 14.4 Q3 14.4 3 12.8 L3 3.2 Q3 1.6 4.6 1.6 Z", &[(3.0, 1.6), (13.0, 14.4)], false);
        g.poly(&[(9.4, 1.8), (9.4, 5.2), (12.8, 5.2)], false, false);
    })
}

pub fn parameters(muted: bool) -> Glyph {
    cached("params", tone(palette().text, muted), |g| {
        let pts: Vec<(f32, f32)> = (0..32)
            .map(|i| {
                // Eight teeth: two points out, two points in, round the wheel.
                let a = std::f64::consts::TAU * i as f64 / 32.0 - std::f64::consts::PI / 32.0;
                let r = if i % 4 < 2 { 6.6 } else { 5.0 };
                ((8.0 + r * a.cos()) as f32, (8.0 + r * a.sin()) as f32)
            })
            .collect();
        g.poly(&pts, true, false);
        g.ellipse(5.8, 5.8, 4.4, 4.4, false);
    })
}
