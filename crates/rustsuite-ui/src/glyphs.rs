//! The suite's monochrome glyphs, drawn as SVG documents (served by [`crate::Assets`]), and the
//! [`Pen`] that draws them.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::LazyLock;

use gpui_kit::component::Selectable;
use gpui_kit::component::menu::{DropdownMenu, PopupMenu};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use parking_lot::RwLock;

use crate::theme::{Palette, palette, recolour};
use crate::ui;

pub const SIZE: f32 = 16.0;

#[derive(Clone, Copy, PartialEq)]
pub enum Cap {
    Butt,
    Round,
    Square,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Join {
    Miter,
    Round,
}

/// Draws a mark into an SVG document and records where its ink lies, for [`trimmed`].
pub struct Pen {
    body: String,
    w: f32,
    h: f32,
    stroke: f32,
    cap: Cap,
    join: Join,
    ink: [f32; 4],
    tf: Option<[f32; 6]>,
    dash: Option<Vec<f32>>,
}

fn n(v: f32) -> String {
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

impl Pen {
    pub fn new(w: f32, h: f32) -> Self {
        Pen { body: String::new(), w, h, stroke: 1.0, cap: Cap::Square, join: Join::Miter, ink: [f32::MAX, f32::MAX, f32::MIN, f32::MIN], tf: None, dash: None }
    }

    pub fn stroke(&mut self, width: f32, cap: Cap, join: Join) -> &mut Self {
        self.stroke = width;
        self.cap = cap;
        self.join = join;
        self
    }

    pub fn dash(&mut self, pattern: Option<&[f32]>) -> &mut Self {
        self.dash = pattern.map(<[f32]>::to_vec);
        self
    }

    /// An affine transform `[a, b, c, d, e, f]` applied to what is drawn next.
    pub fn transform(&mut self, tf: Option<[f32; 6]>) -> &mut Self {
        self.tf = tf;
        self
    }

    fn map(&self, (x, y): (f32, f32)) -> (f32, f32) {
        match self.tf {
            Some([a, b, c, d, e, f]) => (a * x + c * y + e, b * x + d * y + f),
            None => (x, y),
        }
    }

    fn grow(&mut self, pts: &[(f32, f32)], fill: bool) {
        let pad = if fill { 0.0 } else { self.stroke / 2.0 };
        for &p in pts {
            let (x, y) = self.map(p);
            self.ink = [self.ink[0].min(x - pad), self.ink[1].min(y - pad), self.ink[2].max(x + pad), self.ink[3].max(y + pad)];
        }
    }

    fn paint(&self, fill: bool) -> String {
        let tf = match self.tf {
            Some(m) => format!(" transform=\"matrix({})\"", m.iter().map(|v| n(*v)).collect::<Vec<_>>().join(" ")),
            None => String::new(),
        };
        if fill {
            return format!("fill=\"#000\"{tf}");
        }
        let cap = match self.cap {
            Cap::Butt => "butt",
            Cap::Round => "round",
            Cap::Square => "square",
        };
        let join = match self.join {
            Join::Miter => "miter",
            Join::Round => "round",
        };
        let dash = match &self.dash {
            Some(d) => format!(" stroke-dasharray=\"{}\"", d.iter().map(|v| n(*v)).collect::<Vec<_>>().join(" ")),
            None => String::new(),
        };
        format!("fill=\"none\" stroke=\"#000\" stroke-width=\"{}\" stroke-linecap=\"{cap}\" stroke-linejoin=\"{join}\" stroke-miterlimit=\"10\"{dash}{tf}", n(self.stroke))
    }

    pub fn line(&mut self, x1: f32, y1: f32, x2: f32, y2: f32) -> &mut Self {
        self.poly(&[(x1, y1), (x2, y2)], false, false)
    }

    /// Straight segments; `fill` closes them.
    pub fn poly(&mut self, pts: &[(f32, f32)], close: bool, fill: bool) -> &mut Self {
        let mut d = String::new();
        for (i, (x, y)) in pts.iter().enumerate() {
            let _ = write!(d, "{}{} {} ", if i == 0 { "M" } else { "L" }, n(*x), n(*y));
        }
        if close || fill {
            d.push('Z');
        }
        self.path(&d, pts, fill)
    }

    /// `bounds` are points the ink stays within; control points will do.
    pub fn path(&mut self, d: &str, bounds: &[(f32, f32)], fill: bool) -> &mut Self {
        self.grow(bounds, fill);
        let _ = write!(self.body, "<path d=\"{}\" {}/>", d.trim(), self.paint(fill));
        self
    }

    pub fn ellipse(&mut self, x: f32, y: f32, w: f32, h: f32, fill: bool) -> &mut Self {
        self.grow(&[(x, y), (x + w, y + h), (x + w, y), (x, y + h)], fill);
        let _ = write!(self.body, "<ellipse cx=\"{}\" cy=\"{}\" rx=\"{}\" ry=\"{}\" {}/>", n(x + w / 2.0), n(y + h / 2.0), n(w / 2.0), n(h / 2.0), self.paint(fill));
        self
    }

    /// `arc` is the corners' diameter, twice their radius.
    pub fn round_rect(&mut self, x: f32, y: f32, w: f32, h: f32, arc: f32, fill: bool) -> &mut Self {
        self.grow(&[(x, y), (x + w, y + h), (x + w, y), (x, y + h)], fill);
        let _ = write!(
            self.body,
            "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"{}\" ry=\"{}\" {}/>",
            n(x),
            n(y),
            n(w.max(0.0)),
            n(h.max(0.0)),
            n(arc / 2.0),
            n(arc / 2.0),
            self.paint(fill)
        );
        self
    }

    pub fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, fill: bool) -> &mut Self {
        self.round_rect(x, y, w, h, 0.0, fill)
    }

    /// Degrees counter-clockwise from three o'clock.
    pub fn arc(&mut self, x: f32, y: f32, w: f32, h: f32, start: f32, extent: f32) -> &mut Self {
        let (cx, cy, rx, ry) = (x + w / 2.0, y + h / 2.0, w / 2.0, h / 2.0);
        let at = |deg: f32| {
            let r = deg.to_radians();
            (cx + rx * r.cos(), cy - ry * r.sin())
        };
        let steps = ((extent.abs() / 90.0).ceil() as usize).max(1);
        let (sx, sy) = at(start);
        let mut d = format!("M{} {} ", n(sx), n(sy));
        let mut pts = vec![(sx, sy)];
        for i in 1..=steps {
            let (ex, ey) = at(start + extent * i as f32 / steps as f32);
            let _ = write!(d, "A{} {} 0 0 {} {} {} ", n(rx), n(ry), if extent > 0.0 { 0 } else { 1 }, n(ex), n(ey));
            pts.push((ex, ey));
        }
        for i in 0..=16 {
            pts.push(at(start + extent * i as f32 / 16.0));
        }
        self.path(&d, &pts, false)
    }

    /// The document and its ink bounds `[x0, y0, x1, y1]`.
    pub fn finish(self) -> (String, [f32; 4]) {
        let doc = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" viewBox=\"0 0 {w} {h}\">{}</svg>", self.body, w = n(self.w), h = n(self.h));
        (doc, self.ink)
    }
}

static INK: LazyLock<RwLock<HashMap<SharedString, [f32; 4]>>> = LazyLock::new(Default::default);

/// The asset path and ink bounds of a drawing, drawn once per `key`.
pub fn drawn(key: &str, w: f32, h: f32, draw: impl FnOnce(&mut Pen)) -> (SharedString, [f32; 4]) {
    let mut ink = None;
    let path = crate::assets::register_svg(key, || {
        let mut pen = Pen::new(w, h);
        draw(&mut pen);
        let (doc, bounds) = pen.finish();
        ink = Some(bounds);
        doc
    });
    if let Some(bounds) = ink {
        INK.write().insert(path.clone(), bounds);
    }
    let bounds = INK.read().get(&path).copied().unwrap_or([0.0, 0.0, w, h]);
    (path, bounds)
}

#[derive(Clone)]
struct GlyphText {
    text: SharedString,
    size: f32,
    bold: bool,
    color: Hsla,
}

/// One or more single-colour SVG layers and an optional centred text. Kept between frames, its
/// palette colours follow a theme switched live ([`theme::recolour`](crate::theme::recolour));
/// white and black ink stays as drawn.
#[derive(Clone, IntoElement)]
pub struct Glyph {
    w: f32,
    h: f32,
    layers: Vec<(SharedString, Hsla, [f32; 4])>,
    text: Option<GlyphText>,
    k: f32,
    trim: bool,
    /// The palette on show when its colours were given.
    made: &'static Palette,
}

impl Glyph {
    pub fn new(key: &str, w: f32, h: f32, color: Hsla, draw: impl FnOnce(&mut Pen)) -> Self {
        let (path, ink) = drawn(key, w, h, draw);
        Glyph { w, h, layers: vec![(path, color, ink)], text: None, k: 1.0, trim: false, made: palette() }
    }

    pub fn blank(w: f32, h: f32) -> Self {
        Glyph { w, h, layers: Vec::new(), text: None, k: 1.0, trim: false, made: palette() }
    }

    pub fn layer(mut self, key: &str, color: Hsla, draw: impl FnOnce(&mut Pen)) -> Self {
        let (path, ink) = drawn(key, self.w, self.h, draw);
        self.layers.push((path, color, ink));
        self
    }

    pub fn text(mut self, text: impl Into<SharedString>, size: f32, bold: bool, color: Hsla) -> Self {
        self.text = Some(GlyphText { text: text.into(), size, bold, color });
        self
    }

    pub fn width(&self) -> f32 {
        if self.trim { (self.ink_box()[2] - self.ink_box()[0]) * self.k } else { self.w * self.k }
    }

    pub fn height(&self) -> f32 {
        if self.trim { (self.ink_box()[3] - self.ink_box()[1]) * self.k } else { self.h * self.k }
    }

    pub fn scale(mut self, k: f32) -> Self {
        self.k *= k;
        self
    }

    /// Every layer's colour, bottom first, then the text's, in the theme on show.
    pub fn colors(&self) -> Vec<Hsla> {
        self.layers.iter().map(|l| l.1).chain(self.text.as_ref().map(|t| t.color)).map(|c| live(c, self.made)).collect()
    }

    /// The first layer only, for menu rows and other stock widgets.
    pub fn icon(&self) -> gpui_kit::component::Icon {
        let icon = gpui_kit::component::Icon::empty();
        match self.layers.first() {
            Some((path, color, _)) => icon.path(path.clone()).text_color(live(*color, self.made)),
            None => icon,
        }
    }

    fn ink_box(&self) -> [f32; 4] {
        let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        for (_, _, i) in &self.layers {
            b = [b[0].min(i[0]), b[1].min(i[1]), b[2].max(i[2]), b[3].max(i[3])];
        }
        if b[0] > b[2] {
            return [0.0, 0.0, self.w, self.h];
        }
        [(b[0] + 0.1).floor().max(0.0), (b[1] + 0.1).floor().max(0.0), (b[2] - 0.1).ceil().min(self.w), (b[3] - 0.1).ceil().min(self.h)]
    }
}

/// White and black ink as drawn, a palette colour as the palette on show has that entry.
fn live(c: Hsla, made: &Palette) -> Hsla {
    if c.l >= 1.0 || c.l <= 0.0 { c } else { recolour(c, made) }
}

impl RenderOnce for Glyph {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let (k, made) = (self.k, self.made);
        let [ox, oy, x1, y1] = if self.trim { self.ink_box() } else { [0.0, 0.0, self.w, self.h] };
        let (fw, fh) = (px(self.w * k), px(self.h * k));
        let at = |e: Div| e.absolute().left(px(-ox * k)).top(px(-oy * k)).w(fw).h(fh);
        div()
            .flex_none()
            .relative()
            .overflow_hidden()
            .w(px((x1 - ox) * k))
            .h(px((y1 - oy) * k))
            .children(self.layers.into_iter().map(move |(path, color, _)| svg().absolute().left(px(-ox * k)).top(px(-oy * k)).w(fw).h(fh).path(path).text_color(live(color, made))))
            .when_some(self.text, |d, t| {
                d.child(
                    at(div())
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(t.size * k))
                        .line_height(px(t.size * k))
                        .when(t.bold, |e| e.font_weight(FontWeight::BOLD))
                        .text_color(live(t.color, made))
                        .child(t.text),
                )
            })
    }
}

fn stroke_for(s: f32) -> f32 {
    (s / 11.0).max(1.2)
}

fn make(name: &str, size: f32, c: Hsla, draw: impl FnOnce(&mut Pen, f32)) -> Glyph {
    Glyph::new(&format!("{name}-{}", n(size)), size, size, c, |p| {
        p.stroke(stroke_for(size), Cap::Square, Join::Miter);
        draw(p, size)
    })
}

pub fn kebab(size: f32, c: Hsla) -> Glyph {
    make("kebab", size, c, |g, s| {
        let r = (s / 10.6).max(1.2);
        let cx = (s / 2.0).floor() - 0.5;
        for cy in [s * 0.2, s * 0.5, s * 0.8] {
            g.ellipse(cx - r, cy - r, 2.0 * r, 2.0 * r, true);
        }
    })
}

pub fn help(size: f32, c: Hsla) -> Glyph {
    make("help", size, c, |g, s| {
        g.ellipse(1.0, 1.0, s - 2.5, s - 2.5, false);
    })
    .text("?", (size * 0.7).round(), true, c)
}

pub fn gear(size: f32, c: Hsla) -> Glyph {
    make("gear", size, c, |g, s| {
        let (cx, cy, ro, rb, hub) = (s / 2.0, s / 2.0, s * 0.46, s * 0.37, s * 0.16);
        let step = std::f32::consts::TAU / 8.0;
        let (half, slope) = (step * 0.20, step * 0.14);
        let mut pts = Vec::new();
        for i in 0..8 {
            let a = i as f32 * step - std::f32::consts::FRAC_PI_2;
            for (r, t) in [(rb, a - half - slope), (ro, a - half), (ro, a + half), (rb, a + half + slope)] {
                pts.push((cx + r * t.cos(), cy + r * t.sin()));
            }
        }
        g.stroke((s / 14.0).max(1.2), Cap::Round, Join::Round);
        g.poly(&pts, true, false);
        g.ellipse(cx - hub, cy - hub, 2.0 * hub, 2.0 * hub, false);
    })
}

pub fn plus(size: f32, c: Hsla) -> Glyph {
    make("plus", size, c, |g, s| {
        g.line(s / 2.0, 2.0, s / 2.0, s - 2.0).line(2.0, s / 2.0, s - 2.0, s / 2.0);
    })
}

pub fn plus_ring(size: f32, c: Hsla) -> Glyph {
    make("plusring", size, c, |g, s| {
        g.ellipse(1.0, 1.0, s - 2.5, s - 2.5, false);
        g.line(s / 2.0, s * 0.28, s / 2.0, s * 0.72).line(s * 0.28, s / 2.0, s * 0.72, s / 2.0);
    })
}

pub fn pencil(size: f32, c: Hsla) -> Glyph {
    make("pencil", size, c, |g, s| {
        g.poly(&[(s * 0.2, s * 0.8), (s * 0.2, s * 0.62), (s * 0.66, s * 0.16), (s * 0.84, s * 0.34), (s * 0.38, s * 0.8)], true, false);
        g.line(s * 0.58, s * 0.24, s * 0.76, s * 0.42);
    })
}

pub fn copy(size: f32, c: Hsla) -> Glyph {
    make("copy", size, c, |g, s| {
        let i = |v: f32| (s * v).trunc();
        g.round_rect(i(0.32), i(0.32), i(0.55), i(0.55), 2.0, false);
        g.round_rect(i(0.12), i(0.12), i(0.55), i(0.55), 2.0, false);
    })
}

pub fn trash(size: f32, c: Hsla) -> Glyph {
    make("trash", size, c, |g, s| {
        g.line(s * 0.15, s * 0.25, s * 0.85, s * 0.25).line(s * 0.38, s * 0.25, s * 0.38, s * 0.14).line(s * 0.62, s * 0.25, s * 0.62, s * 0.14).line(
            s * 0.38,
            s * 0.14,
            s * 0.62,
            s * 0.14,
        );
        g.poly(&[(s * 0.24, s * 0.25), (s * 0.3, s * 0.86), (s * 0.7, s * 0.86), (s * 0.76, s * 0.25)], false, false);
        g.line(s * 0.42, s * 0.4, s * 0.44, s * 0.74).line(s * 0.58, s * 0.4, s * 0.56, s * 0.74);
    })
}

/// `dir` is 0 right, 1 down, 2 up, 3 left; a `stroke` of 0 keeps the default line.
pub fn chevron(size: f32, c: Hsla, dir: u8, stroke: f32) -> Glyph {
    make(&format!("chevron{dir}-{}", n(stroke)), size, c, |g, s| {
        if stroke > 0.0 {
            g.stroke(stroke, Cap::Round, Join::Round);
        }
        let (a, b, m) = (s * 0.32, s * 0.68, s / 2.0);
        let pts = match dir {
            1 => [(a, a + 2.0), (m, b), (b, a + 2.0)],
            2 => [(a, b - 2.0), (m, a), (b, b - 2.0)],
            3 => [(b - 2.0, a), (a, m), (b - 2.0, b)],
            _ => [(a + 2.0, a), (b, m), (a + 2.0, b)],
        };
        g.poly(&pts, false, false);
    })
}

/// The shallow chevron that folds a section away: up while the section is open.
pub fn fold(c: Hsla, up: bool, stroke: f32) -> Glyph {
    make(&format!("fold{}-{}", up as u8, n(stroke)), 16.0, c, |g, _| {
        g.stroke(stroke, Cap::Round, Join::Round);
        let (tip, ends) = if up { (7.25, 10.75) } else { (10.75, 7.25) };
        g.poly(&[(4.25, ends), (8.5, tip), (12.75, ends)], false, false);
    })
}

pub fn sort_mark(c: Hsla, ascending: bool) -> Glyph {
    Glyph::new(&format!("sortmark{}", ascending as u8), 15.0, 12.0, c, |g| {
        g.stroke(1.4, Cap::Round, Join::Round);
        let (tip, ends) = if ascending { (4.6, 8.4) } else { (8.4, 4.6) };
        g.poly(&[(4.3, ends), (8.5, tip), (12.7, ends)], false, false);
    })
}

/// `dir` is 0 right, 1 down, 2 up, 3 left.
pub fn arrow(size: f32, c: Hsla, dir: u8) -> Glyph {
    make(&format!("arrow{dir}"), size, c, |g, s| {
        let (m, a, b) = (s / 2.0, s * 0.2, s * 0.8);
        match dir {
            1 => g.line(m, a, m, b).line(m - 4.0, b - 4.0, m, b).line(m + 4.0, b - 4.0, m, b),
            2 => g.line(m, a, m, b).line(m - 4.0, a + 4.0, m, a).line(m + 4.0, a + 4.0, m, a),
            3 => g.line(a, m, b, m).line(a + 4.0, m - 4.0, a, m).line(a + 4.0, m + 4.0, a, m),
            _ => g.line(a, m, b, m).line(b - 4.0, m - 4.0, b, m).line(b - 4.0, m + 4.0, b, m),
        };
    })
}

pub fn save(size: f32, c: Hsla) -> Glyph {
    make("save", size, c, |g, s| {
        g.poly(&[(s * 0.14, s * 0.14), (s * 0.7, s * 0.14), (s * 0.86, s * 0.3), (s * 0.86, s * 0.86), (s * 0.14, s * 0.86)], true, false);
        g.rect(s * 0.3, s * 0.54, s * 0.4, s * 0.32, false);
        g.line(s * 0.32, s * 0.14, s * 0.32, s * 0.34).line(s * 0.32, s * 0.34, s * 0.62, s * 0.34).line(s * 0.62, s * 0.34, s * 0.62, s * 0.14);
    })
}

pub fn scissors(size: f32, c: Hsla) -> Glyph {
    make("scissors", size, c, |g, s| {
        g.ellipse(s * 0.1, s * 0.14, s * 0.24, s * 0.24, false).ellipse(s * 0.1, s * 0.62, s * 0.24, s * 0.24, false);
        g.line(s * 0.31, s * 0.33, s * 0.9, s * 0.8).line(s * 0.31, s * 0.67, s * 0.9, s * 0.2);
    })
}

pub fn clipboard(size: f32, c: Hsla) -> Glyph {
    make("clipboard", size, c, |g, s| {
        g.round_rect(s * 0.18, s * 0.2, s * 0.64, s * 0.7, s * 0.12, false);
        g.round_rect(s * 0.34, s * 0.1, s * 0.32, s * 0.2, s * 0.1, false);
    })
}

pub fn swap(size: f32, c: Hsla) -> Glyph {
    make("swap", size, c, |g, s| {
        g.arc(s * 0.14, s * 0.14, s * 0.72, s * 0.72, 30.0, 150.0).arc(s * 0.14, s * 0.14, s * 0.72, s * 0.72, 210.0, 150.0);
        g.line(s * 0.14, s * 0.5, s * 0.06, s * 0.3).line(s * 0.14, s * 0.5, s * 0.32, s * 0.38).line(s * 0.86, s * 0.5, s * 0.94, s * 0.7).line(
            s * 0.86,
            s * 0.5,
            s * 0.68,
            s * 0.62,
        );
    })
}

pub fn funnel(size: f32, c: Hsla) -> Glyph {
    make("funnel", size, c, |g, s| {
        g.poly(&[(s * 0.1, s * 0.15), (s * 0.9, s * 0.15), (s * 0.58, s * 0.52), (s * 0.58, s * 0.85), (s * 0.42, s * 0.78), (s * 0.42, s * 0.52)], true, false);
    })
}

pub fn search_left(size: f32, c: Hsla) -> Glyph {
    make("searchleft", size, c, |g, s| {
        g.ellipse(s * 0.36, s * 0.12, s * 0.52, s * 0.52, false).line(s * 0.4, s * 0.6, s * 0.1, s * 0.9);
    })
}

pub fn search(size: f32, c: Hsla) -> Glyph {
    make("search", size, c, |g, s| {
        g.ellipse(s * 0.12, s * 0.12, s * 0.52, s * 0.52, false).line(s * 0.6, s * 0.6, s * 0.9, s * 0.9);
    })
}

pub fn tick(size: f32, c: Hsla) -> Glyph {
    make("tick", size, c, |g, s| {
        g.stroke((s / 8.0).max(1.6), Cap::Round, Join::Round);
        g.poly(&[(s * 0.2, s * 0.52), (s * 0.42, s * 0.74), (s * 0.82, s * 0.3)], false, false);
    })
}

pub fn cross(size: f32, c: Hsla) -> Glyph {
    make("cross", size, c, |g, s| {
        g.line(s * 0.25, s * 0.25, s * 0.75, s * 0.75).line(s * 0.75, s * 0.25, s * 0.25, s * 0.75);
    })
}

pub fn hamburger(size: f32, c: Hsla) -> Glyph {
    make("hamburger", size, c, |g, s| {
        for y in [s * 0.25, s * 0.5, s * 0.75] {
            g.line(s * 0.15, y, s * 0.85, y);
        }
    })
}

pub fn wrap(size: f32, c: Hsla) -> Glyph {
    make("wrap", size, c, |g, s| {
        g.line(s * 0.15, s * 0.25, s * 0.85, s * 0.25).line(s * 0.15, s * 0.5, s * 0.7, s * 0.5);
        g.arc(s * 0.5, s * 0.5, s * 0.36, s * 0.3, -90.0, 180.0);
        g.line(s * 0.4, s * 0.8, s * 0.68, s * 0.8).line(s * 0.48, s * 0.72, s * 0.4, s * 0.8).line(s * 0.48, s * 0.88, s * 0.4, s * 0.8).line(s * 0.15, s * 0.8, s * 0.3, s * 0.8);
    })
}

/// A four-pointed star and a small one: the AI Agent, and asking it.
pub fn sparkle(size: f32, c: Hsla) -> Glyph {
    make("sparkle", size, c, |g, s| {
        for (x, y, r) in [(s * 0.42, s * 0.58, s * 0.4), (s * 0.82, s * 0.18, s * 0.17)] {
            let w = r * 0.28;
            g.poly(&[(x, y - r), (x + w, y - w), (x + r, y), (x + w, y + w), (x, y + r), (x - w, y + w), (x - r, y), (x - w, y - w)], true, true);
        }
    })
}

/// Cut down to its ink, so it can be placed by what is seen rather than by its box.
pub fn trimmed(mut g: Glyph) -> Glyph {
    g.trim = true;
    g
}

pub fn restore(size: f32, c: Hsla) -> Glyph {
    make("restore", size, c, |g, s| {
        let (m, d) = (s * 0.12, s - 2.0 * s * 0.12);
        g.arc(m, m, d, d, 150.0, -300.0);
        let (a, r, cx, cy) = (150f32.to_radians(), d / 2.0, s / 2.0, s / 2.0);
        let (hx, hy, k) = (cx + r * a.cos(), cy - r * a.sin(), s * 0.24);
        g.poly(&[(hx - k * 0.15, hy - k), (hx - k * 0.15, hy + k * 0.1), (hx + k * 0.95, hy + k * 0.1)], false, false);
    })
}

pub fn clock(size: f32, c: Hsla) -> Glyph {
    make("clock", size, c, |g, s| {
        g.ellipse(1.5, 1.5, s - 3.5, s - 3.5, false);
        let (cx, cy) = ((s - 1.0) / 2.0, (s - 1.0) / 2.0);
        g.line(cx, cy, cx, cy - s / 4.0).line(cx, cy, cx + s / 5.0, cy);
    })
}

pub fn section(size: f32, c: Hsla) -> Glyph {
    Glyph::blank(size, size).text("\u{a7}", (size * 0.85).round(), true, c)
}

/// As drawn at the font in use: an eighth larger at 13px than at 11px.
pub fn scaled(g: Glyph) -> Glyph {
    let growth = ui::font_growth();
    if growth == 0 { g } else { g.scale(1.0 + growth as f32 / 16.0) }
}

/// A flat icon-only button; `.dropdown_menu(..)` opens a menu from it.
#[derive(IntoElement)]
pub struct IconButton {
    base: Stateful<Div>,
    glyph: Glyph,
    tip: Option<SharedString>,
    selected: bool,
    clicks: bool,
}

impl IconButton {
    pub fn new(id: impl Into<ElementId>, glyph: Glyph) -> Self {
        let base = div().id(id).flex().flex_none().items_center().justify_center().pt(px(3.)).pb(px(3.)).pl(px(5.)).pr(px(5.)).cursor_pointer();
        IconButton { base, glyph: scaled(glyph), tip: None, selected: false, clicks: false }
    }

    pub fn tip(mut self, tip: impl Into<SharedString>) -> Self {
        let t: SharedString = tip.into();
        self.tip = Some(rustsuite_core::ui::tip(&t).into());
        self
    }

    pub fn on_click(mut self, action: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.base = self.base.on_click(action);
        self.clicks = true;
        self
    }
}

impl Styled for IconButton {
    fn style(&mut self) -> &mut StyleRefinement {
        self.base.style()
    }
}

impl InteractiveElement for IconButton {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.base.interactivity()
    }
}

impl StatefulInteractiveElement for IconButton {}

impl Selectable for IconButton {
    fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    fn is_selected(&self) -> bool {
        self.selected
    }
}

impl DropdownMenu for IconButton {}

impl RenderOnce for IconButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let stop = if self.clicks { ui::button_stop } else { ui::tab_stop };
        ui::observed(stop(self.base, true, false), None, true, window, cx).when_some(self.tip, ui::tooltip).child(self.glyph)
    }
}

pub fn button(id: impl Into<ElementId>, glyph: Glyph, tip: &str, action: impl Fn(&mut Window, &mut App) + 'static) -> IconButton {
    IconButton::new(id, glyph).tip(tip).on_click(move |_, window, cx| action(window, cx))
}

/// A kebab button that opens the menu `menu` builds.
pub fn menu_button(id: impl Into<ElementId>, tip: &str, menu: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static) -> impl IntoElement {
    IconButton::new(id, kebab(SIZE, palette().text)).tip(tip).dropdown_menu(menu)
}

/// gpui-component's stock icons redrawn in the suite's style, by asset path.
pub fn stock_icon(path: &str) -> Option<SharedString> {
    let big = crate::theme::font_size() > crate::theme::DEFAULT_FONT_SIZE;
    let (key, w, h, draw): (&str, f32, f32, fn(&mut Pen)) = match path {
        "icons/check.svg" => ("stock-check", 12.0, 12.0, |g| {
            g.stroke(1.9, Cap::Butt, Join::Miter);
            g.poly(&[(1.8, 6.6), (4.6, 9.6), (10.2, 2.8)], false, false);
        }),
        "icons/chevron-down.svg" => ("stock-chevron-down", 16.0, 16.0, |g| {
            g.stroke(1.2, Cap::Round, Join::Round);
            g.poly(&[(5.0, 6.0), (9.0, 10.2), (13.0, 6.0)], false, false);
        }),
        "icons/chevron-right.svg" => ("stock-chevron-right", 12.0, 12.0, |g| {
            g.stroke(1.2, Cap::Butt, Join::Miter);
            g.poly(&[(4.3, 1.6), (8.9, 6.0), (4.3, 10.4)], false, false);
        }),
        "icons/chevron-left.svg" => ("stock-chevron-left", 12.0, 12.0, |g| {
            g.stroke(1.2, Cap::Butt, Join::Miter);
            g.poly(&[(7.7, 1.6), (3.1, 6.0), (7.7, 10.4)], false, false);
        }),
        "icons/sort-ascending.svg" if big => ("stock-sort-asc-big", 12.0, 12.0, |g| {
            g.stroke(1.4, Cap::Round, Join::Round);
            g.poly(&[(1.8, 8.4), (6.0, 4.6), (10.2, 8.4)], false, false);
        }),
        "icons/sort-descending.svg" if big => ("stock-sort-desc-big", 12.0, 12.0, |g| {
            g.stroke(1.4, Cap::Round, Join::Round);
            g.poly(&[(1.8, 4.6), (6.0, 8.4), (10.2, 4.6)], false, false);
        }),
        "icons/sort-ascending.svg" => ("stock-sort-asc", 12.0, 12.0, |g| {
            g.stroke(1.2, Cap::Round, Join::Round);
            let (a, b, m) = (12.0 * 0.32, 12.0 * 0.68, 6.0);
            g.poly(&[(a, b - 2.0), (m, a), (b, b - 2.0)], false, false);
        }),
        "icons/sort-descending.svg" => ("stock-sort-desc", 12.0, 12.0, |g| {
            g.stroke(1.2, Cap::Round, Join::Round);
            let (a, b, m) = (12.0 * 0.32, 12.0 * 0.68, 6.0);
            g.poly(&[(a, a + 2.0), (m, b), (b, a + 2.0)], false, false);
        }),
        "icons/chevrons-up-down.svg" => ("stock-none", 12.0, 12.0, |_| {}),
        "icons/close.svg" => ("stock-close", 16.0, 16.0, |g| {
            g.stroke(stroke_for(16.0), Cap::Square, Join::Miter);
            g.line(4.0, 4.0, 12.0, 12.0).line(12.0, 4.0, 4.0, 12.0);
        }),
        _ => return None,
    };
    Some(drawn(key, w, h, draw).0)
}
