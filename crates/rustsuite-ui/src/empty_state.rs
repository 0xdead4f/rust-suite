//! What a pane shows while it has nothing in it: an icon, a title, a paragraph and buttons.

use std::ops::Range;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::glyphs::{Cap, Glyph, Join, Pen};
use crate::theme::palette;
use crate::ui::{self, UiFont as _};
use rustsuite_core::ui::Unbuilt;

#[derive(IntoElement)]
pub struct EmptyState {
    art: Option<Glyph>,
    logo: bool,
    art_gap: f32,
    title: SharedString,
    text: SharedString,
    text_width: f32,
    bg: Hsla,
    buttons: Vec<AnyElement>,
    footer: Option<(AnyElement, f32)>,
}

pub fn general(art: Option<Glyph>, art_gap: f32, title: &str, text: &str, text_width: f32, bg: Hsla, buttons: Vec<AnyElement>) -> EmptyState {
    EmptyState { art, logo: false, art_gap, title: title.to_string().into(), text: text.to_string().into(), text_width, bg, buttons, footer: None }
}

pub fn open_docs(cx: &App) {
    cx.open_url(Unbuilt::PROJECT_URL);
}

impl EmptyState {
    /// The suite's logo in place of an icon.
    pub fn logo(mut self) -> Self {
        self.logo = true;
        self
    }

    pub fn footer(mut self, footer: impl IntoElement, gap: f32) -> Self {
        self.footer = Some((footer.into_any_element(), gap));
        self
    }
}

/// The text without its `\u{1}`...`\u{2}` markers, and the ranges between them, which are set in
/// bold.
fn bold_runs(text: &str) -> (String, Vec<Range<usize>>) {
    let (mut out, mut runs, mut start) = (String::new(), Vec::new(), None);
    for ch in text.chars() {
        match ch {
            '\u{1}' => start = Some(out.len()),
            '\u{2}' => {
                if let Some(s) = start.take() {
                    runs.push(s..out.len());
                }
            }
            c => out.push(c),
        }
    }
    (out, runs)
}

impl RenderOnce for EmptyState {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let p = palette();
        let growth = ui::font_growth() as f32;
        let art = self.art.map(|a| if growth == 0.0 { a } else { a.scale(1.0 + growth / 16.0) });
        let (text, runs) = bold_runs(&self.text);
        let bold = HighlightStyle { font_weight: Some(FontWeight::BOLD), ..Default::default() };
        let body = StyledText::new(text).with_highlights(runs.into_iter().map(move |r| (r, bold)));
        let has_buttons = !self.buttons.is_empty();
        let buttons = self.buttons.into_iter().map(|b| div().child(b));
        div().size_full().flex().items_center().justify_center().bg(self.bg).child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .max_w_full()
                .px(px(12.))
                .pt(px(11.))
                .when(self.logo, |d| d.child(img("rustsuite/icons/rustsuite_128.png").flex_none().size(px(48.)).mb(px(self.art_gap + growth))))
                .children(art.map(|a| div().mb(px(self.art_gap + growth)).child(a)))
                .child(div().text_size(px(ui::em(16.0))).font_weight(FontWeight::BOLD).text_color(p.tab_text_on).child(self.title))
                .child(div().mt(px(30.)).w(px(self.text_width + 32.0 * growth)).max_w_full().plain_font().text_color(p.text).text_center().child(body))
                .when(has_buttons, |d| d.child(div().mt(px(30.)).max_w_full().flex().flex_wrap().items_center().justify_center().gap_x(px(20.)).gap_y(px(10.)).children(buttons)))
                .when_some(self.footer, |d, (footer, gap)| d.child(div().mt(px(gap)).child(footer))),
        )
    }
}

/// A plain line icon for an empty pane, drawn on a 24-unit grid and shown at 48px.
pub fn icon(name: &str, draw: impl FnOnce(&mut Pen)) -> Glyph {
    Glyph::new(&format!("empty-{name}"), 24.0, 24.0, palette().accent, |g| {
        g.stroke(1.5, Cap::Round, Join::Round);
        draw(g);
    })
    .scale(2.0)
}
