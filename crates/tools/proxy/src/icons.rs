//! Icons drawn in code for the Proxy's views.

use rustsuite_ui::empty_state;
use rustsuite_ui::glyphs::{Cap, Glyph, Join};
use rustsuite_ui::theme::palette;

pub fn switch_icon(on: bool) -> Glyph {
    Glyph::new(&format!("proxy-switch-{on}"), 16.0, 12.0, palette().text, |g| {
        g.stroke(1.3, Cap::Square, Join::Miter);
        g.round_rect(1.0, 1.5, 14.0, 9.0, 9.0, false).ellipse(if on { 8.6 } else { 3.4 }, 3.9, 4.2, 4.2, false);
    })
}

pub fn globe() -> Glyph {
    Glyph::new("proxy-globe", 16.0, 16.0, palette().icon, |g| {
        g.stroke(1.3, Cap::Square, Join::Miter);
        g.ellipse(1.0, 1.0, 13.0, 13.0, false).ellipse(5.0, 1.0, 5.0, 13.0, false).line(1.0, 8.0, 14.0, 8.0);
    })
}

/// Intercept: an arrow stopped at a bar.
pub fn hold() -> Glyph {
    empty_state::icon("hold", |g| {
        g.line(3.0, 12.0, 16.0, 12.0).poly(&[(10.5, 6.5), (16.0, 12.0), (10.5, 17.5)], false, false).line(20.5, 4.0, 20.5, 20.0);
    })
}

/// WebSockets: messages going both ways.
pub fn two_way() -> Glyph {
    empty_state::icon("two-way", |g| {
        g.line(4.0, 7.5, 20.5, 7.5).poly(&[(16.5, 3.5), (20.5, 7.5), (16.5, 11.5)], false, false);
        g.line(20.0, 16.5, 3.5, 16.5).poly(&[(7.5, 12.5), (3.5, 16.5), (7.5, 20.5)], false, false);
    })
}
