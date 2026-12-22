//! The flat tick box and radio marks.

use gpui_kit::*;

use crate::glyphs::{Cap, Glyph, Join};
use crate::theme::{hex, is_dark, palette, shade};

/// The grid the marks are drawn on.
pub const BASE: f32 = 14.0;

pub fn size() -> f32 {
    BASE + crate::ui::font_growth() as f32
}

/// `round` for a radio button; `rollover` while the pointer is over the control.
pub fn check_icon(round: bool, on: bool, enabled: bool, rollover: bool) -> Glyph {
    let p = palette();
    // Outlined as a field is in a theme that sets `FIELD_BORDER`, else in the base's own shade.
    let idle = shade(|p| p.field_border, if is_dark() { p.surface_3 } else { hex(0xB5B5B5) });
    let g = if round {
        let ring = if !enabled {
            p.border
        } else if on || rollover {
            p.control
        } else {
            idle
        };
        let g = Glyph::new("check-radio-ground", BASE, BASE, p.content, |g| {
            g.ellipse(0.5, 0.5, BASE - 1.0, BASE - 1.0, true);
        })
        .layer("check-radio-ring", ring, |g| {
            g.ellipse(0.5, 0.5, BASE - 1.0, BASE - 1.0, false);
        });
        if on {
            g.layer("check-radio-dot", if enabled { p.control } else { p.surface_3 }, |g| {
                g.ellipse(3.5, 3.5, BASE - 7.0, BASE - 7.0, true);
            })
        } else {
            g
        }
    } else {
        // An empty box is only an outline, so the surface behind shows through.
        let fill = if enabled { p.control } else { p.surface_3 };
        let mut edge = if on {
            fill
        } else if !enabled {
            p.border
        } else {
            idle
        };
        if rollover && enabled && !on {
            edge = p.control;
        }
        let mut g = Glyph::blank(BASE, BASE);
        if on {
            g = g.layer("check-box-fill", fill, |g| {
                g.round_rect(0.5, 0.5, BASE - 1.0, BASE - 1.0, 6.0, true);
            });
        }
        g = g.layer("check-box-edge", edge, |g| {
            g.round_rect(0.5, 0.5, BASE - 1.0, BASE - 1.0, 6.0, false);
        });
        if on {
            g = g.layer("check-box-tick", white(), |g| {
                g.stroke(1.8, Cap::Round, Join::Round).poly(&[(3.2, 7.2), (5.9, 9.8), (10.8, 4.4)], false, false);
            });
        }
        g
    };
    g.scale(size() / BASE)
}
