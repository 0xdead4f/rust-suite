//! The glyphs of the top-right tool strip: 18px, a 1.3 round line, in the text colour.

use crate::glyphs::{self, Cap, Glyph, Join, Pen};
use crate::theme::palette;

const SZ: f32 = 18.0;

fn make(key: &str, draw: impl FnOnce(&mut Pen)) -> Glyph {
    Glyph::new(&format!("tool-{key}"), SZ, SZ, palette().text, |g| {
        g.stroke(1.3, Cap::Round, Join::Round);
        draw(g)
    })
}

pub fn browser() -> Glyph {
    make("browser", |g| {
        g.ellipse(1.0, 1.0, 16.0, 16.0, false).ellipse(5.5, 1.0, 7.0, 16.0, false).line(1.0, 9.0, 17.0, 9.0);
    })
}

pub fn console() -> Glyph {
    make("console", |g| {
        g.stroke(1.5, Cap::Round, Join::Round);
        g.poly(&[(2.0, 4.0), (8.0, 9.0), (2.0, 14.0)], false, false).line(10.0, 14.5, 16.0, 14.5);
    })
}

pub fn search() -> Glyph {
    make("search", |g| {
        g.ellipse(2.0, 2.0, 10.0, 10.0, false).line(11.0, 11.0, 16.0, 16.0);
    })
}

pub fn info() -> Glyph {
    make("info", |g| {
        g.ellipse(1.0, 1.0, 16.0, 16.0, false).ellipse(8.1, 4.6, 1.8, 1.8, true).line(9.0, 8.3, 9.0, 13.0);
    })
}

pub fn gear() -> Glyph {
    glyphs::gear(SZ, palette().text)
}
