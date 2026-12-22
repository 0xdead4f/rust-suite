//! A tab button with vertical text, read from the top down, for the strips on a panel's edge.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::glyphs::{Cap, Glyph, Join, Pen};
use crate::theme::{self, palette};
use crate::ui;

pub fn width() -> f32 {
    ui::roomy(33.0)
}

#[derive(IntoElement)]
pub struct VerticalTab {
    id: ElementId,
    text: SharedString,
    mark: Option<Glyph>,
    selected: bool,
    on_click: Option<crate::ui::Callback>,
}

pub fn vertical_tab(id: impl Into<ElementId>, text: &str) -> VerticalTab {
    VerticalTab { id: id.into(), text: text.to_string().into(), mark: None, selected: false, on_click: None }
}

impl VerticalTab {
    /// Drawn above the rotated text.
    pub fn mark(mut self, mark: Glyph) -> Self {
        self.mark = Some(mark);
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn on_click(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(f));
        self
    }

    fn font_size() -> f32 {
        ui::font_size() + 2.0
    }

    /// 14 above the label (or 16, the mark and 15), 25 beneath it, then the hairline.
    pub fn height(&self, cx: &App) -> f32 {
        let label = ui::text_width(&self.text, Self::font_size(), false, cx).round();
        let top = if self.mark.is_some() { 16.0 + 16.0 + ui::font_growth() as f32 + 15.0 } else { 14.0 };
        top + label + 25.0 + 1.0
    }
}

fn rotated_label(text: &str, w: f32, h: f32, top: f32, cx: &App) -> Svg {
    let size = VerticalTab::font_size();
    let family = theme::ui_font_family(cx);
    let (ascent, descent) = ui::font_metrics(size, false, cx);
    let mut hasher = DefaultHasher::new();
    (text, family.as_ref()).hash(&mut hasher);
    let key = format!("vtab-{:x}-{size}-{w}-{h}-{top}", hasher.finish());
    let escaped = text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    // Quoted, as a name may start with a dot; the SVG renderer knows macOS's ".SystemUIFont" by its
    // file's own name, "System Font".
    let family_attr = family.replace(['"', '\''], "");
    let path = crate::assets::register_svg(&key, || {
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" viewBox=\"0 0 {w} {h}\"><text transform=\"translate({} {top}) rotate(90)\" x=\"0\" y=\"{}\" font-family=\"'{family_attr}', 'System Font', sans-serif\" font-size=\"{size}\" xml:space=\"preserve\">{escaped}</text></svg>",
            w / 2.0,
            (ascent - descent) / 2.0
        )
    });
    svg().absolute().left_0().top_0().w(px(w)).h(px(h)).path(path).text_color(palette().text)
}

impl RenderOnce for VerticalTab {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = palette();
        let (w, h) = (width(), self.height(cx));
        let inner = h - 1.0;
        let mut top = 14.0;
        let mark = self.mark.map(|m| {
            let bx = 16.0 + ui::font_growth() as f32;
            let (mx, my) = (((w - m.width()) / 2.0).floor(), 16.0 + ((bx - m.height()) / 2.0).floor());
            top = 16.0 + bx + 15.0;
            div().absolute().left(px(mx)).top(px(my)).child(m)
        });
        let label = rotated_label(&self.text, w, inner, top, cx);
        let click = self.on_click;
        let enabled = click.is_some();
        let tab = ui::button_stop(div().id(self.id), enabled, true)
            .relative()
            .flex_none()
            .w(px(w))
            .h(px(h))
            .cursor_pointer()
            .when(self.selected, |d| d.bg(p.accent_light))
            .child(div().absolute().left_0().top(px(inner)).w_full().h(px(1.)).bg(p.border))
            .children(mark)
            .child(label)
            .when_some(click, |d, f| d.on_click(move |_, window, cx| f(window, cx)));
        ui::observed(tab, None, enabled, window, cx)
    }
}

fn mark(key: &str, draw: impl FnOnce(&mut Pen)) -> Glyph {
    Glyph::new(&format!("vtab-mark-{key}"), 16.0, 16.0, palette().text, |g| {
        g.stroke(1.3, Cap::Round, Join::Round);
        draw(g)
    })
}

pub fn inspector_mark() -> Glyph {
    mark("inspector", |g| {
        g.ellipse(3.5, 1.5, 5.5, 5.5, false).ellipse(3.5, 9.0, 5.5, 5.5, false).line(11.5, 1.5, 11.5, 14.5).line(9.0, 4.2, 11.5, 4.2).line(9.0, 11.8, 11.5, 11.8);
    })
}

pub fn notes_mark() -> Glyph {
    mark("notes", |g| {
        g.poly(&[(3.0, 1.5), (9.5, 1.5), (13.0, 5.0), (13.0, 14.5), (3.0, 14.5)], true, false).line(5.5, 7.5, 10.5, 7.5).line(5.5, 10.0, 10.5, 10.0).line(5.5, 12.3, 8.5, 12.3);
    })
}
