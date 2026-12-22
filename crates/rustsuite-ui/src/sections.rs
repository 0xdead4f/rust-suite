//! The one way a page lays out its settings: sections with a help mark in a left gutter, a heading,
//! a paragraph and the controls, all on the same left edge.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::glyphs::{self, Glyph};
use crate::theme::palette;
use crate::ui::{self, UiFont as _};

pub const MARGIN: f32 = 10.0;
pub const ROW_GAP: f32 = 5.0;

/// The content starts at `MARGIN + gutter()`.
pub fn gutter() -> f32 {
    ui::roomy(31.0)
}

/// Stretched across its column instead of keeping its own width.
pub fn fill<E: Styled>(e: E) -> E {
    e.w_full()
}

pub fn text(s: &str) -> Div {
    div().w_full().plain_font().line_height(px(ui::font_height())).text_color(palette().text).child(crate::ui::text(s.to_string()))
}

/// `above` pixels lower than the column would put it.
pub fn text_above(s: &str, above: f32) -> Div {
    text(s).pt(px(above))
}

pub fn caption(s: &str) -> Div {
    div().flex_none().plain_font().line_height(px(ui::font_height())).text_color(palette().text).child(crate::ui::text(s.to_string()))
}

pub fn gap(height: f32) -> Div {
    div().flex_none().h(px(height))
}

/// Wrapping text and [`fill`]ed children take the column's width; anything else keeps its own.
pub fn column(gap: f32, parts: impl IntoIterator<Item = AnyElement>) -> Div {
    div().flex().flex_col().items_start().gap(px(gap)).children(parts)
}

/// Inset by the page margin on the left and by `right` on the right.
pub fn rule(right: f32) -> Div {
    div().w_full().flex_none().h(px(11.)).pl(px(MARGIN)).pr(px(right)).child(div().w_full().h(px(1.)).bg(palette().border))
}

pub fn page(id: impl Into<ElementId>, sections: Vec<AnyElement>) -> impl IntoElement {
    let p = palette();
    div().size_full().bg(p.bg).child(ui::scroll_column(id, page_with_rules(sections, MARGIN)))
}

/// The rules stop `rule_right` short of the right edge.
pub fn page_with_rules(sections: Vec<AnyElement>, rule_right: f32) -> Div {
    let mut col = div().flex().flex_col().w_full().bg(palette().bg);
    for (i, s) in sections.into_iter().enumerate() {
        if i > 0 {
            col = col.child(rule(rule_right));
        }
        col = col.child(div().w_full().child(s));
    }
    col
}

/// Light blue when its scope is in force, grey when it is not.
pub fn badge(text: &str, on: bool) -> Div {
    let p = palette();
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(px(ui::tall(18.)))
        .pl(px(9.))
        .pr(px(9.))
        .pb(px(1.))
        .rounded_full()
        .bg(if on { p.accent_light } else { p.surface })
        .plain_font()
        .text_color(p.text)
        .whitespace_nowrap()
        .child(crate::ui::text(text.to_string()))
}

/// `lit` is the one in force; `None` lights them all.
pub fn badges(texts: &[&str], lit: Option<usize>) -> Div {
    div().flex().flex_none().items_start().pt(px(5.)).gap(px(10.)).children(texts.iter().enumerate().map(|(i, t)| badge(t, lit.is_none_or(|l| l == i))))
}

#[derive(IntoElement)]
pub struct Section {
    title: SharedString,
    description: Option<SharedString>,
    second: Option<AnyElement>,
    trailing: Option<AnyElement>,
    lift: f32,
    body: Vec<AnyElement>,
    pad: [f32; 4],
}

pub fn section(title: &str, description: Option<&str>) -> Section {
    Section {
        title: SharedString::from(title.to_string()),
        description: description.filter(|d| !d.trim().is_empty()).map(|d| SharedString::from(d.to_string())),
        second: None,
        trailing: None,
        lift: 0.0,
        body: Vec::new(),
        pad: [8.0, MARGIN, 20.0, MARGIN],
    }
}

impl Section {
    /// The mark under the help mark: a gear or a restore arrow.
    pub fn second(mut self, second: impl IntoElement) -> Self {
        self.second = Some(second.into_any_element());
        self
    }

    /// What stands at the right end of the heading row.
    pub fn trailing(mut self, trailing: impl IntoElement) -> Self {
        self.trailing = Some(trailing.into_any_element());
        self
    }

    /// The body stands this much closer to the description than the usual 15px.
    pub fn lift(mut self, px: f32) -> Self {
        self.lift = px;
        self
    }

    pub fn padding(mut self, top: f32, left: f32, bottom: f32, right: f32) -> Self {
        self.pad = [top, left, bottom, right];
        self
    }

    pub fn child(mut self, part: impl IntoElement) -> Self {
        self.body.push(part.into_any_element());
        self
    }

    pub fn children(mut self, parts: impl IntoIterator<Item = AnyElement>) -> Self {
        self.body.extend(parts);
        self
    }
}

impl RenderOnce for Section {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let p = palette();
        let g = ui::font_growth();
        let mark = 21.0 + g as f32;
        let gutter = div()
            .flex_none()
            .w(px(gutter()))
            .min_h(px(56.))
            .pt(px(2.0 + (g / 2) as f32))
            .flex()
            .flex_col()
            .gap(px(5.))
            .child(div().id("section-help").child(glyphs::help(mark, p.text)).test_support())
            .when_some(self.second, |d, second| d.child(div().w(px(mark)).h(px(28.)).flex().items_start().justify_center().child(second)));
        // 25px, so that a badge can sit 5px down in it; the heading keeps to its top 22.
        let head = div()
            .w_full()
            .flex_none()
            .h(px(ui::roomy(25.)))
            .flex()
            .items_start()
            .justify_between()
            .child(div().h(px(ui::tall(22.))).flex().items_center().child(ui::heading(&self.title)))
            .when_some(self.trailing, |d, t| d.child(div().flex_none().h_full().child(t)));
        let content = div().flex().flex_col().items_start().flex_1().min_w_0().child(head).map(|d| match self.description {
            Some(desc) => d.child(gap(5.)).child(text(&desc)).child(gap((15.0 - self.lift).max(0.))),
            None => d.child(gap(12.)),
        });
        let [t, l, b, r] = self.pad;
        div().flex().w_full().pt(px(t)).pl(px(l)).pb(px(b)).pr(px(r)).child(gutter).child(content.children(self.body))
    }
}

fn arrow() -> Glyph {
    Glyph::new("sections-more-rows", 7.0, 9.0, palette().tab_text_on, |g| {
        g.poly(&[(0.0, 0.0), (7.0, 4.5), (0.0, 9.0)], true, true);
    })
}

/// Clicking the arrow at the table's right edge doubles its height; the state is kept under `id`.
#[derive(IntoElement)]
pub struct WithArrow {
    id: ElementId,
    table: AnyElement,
    width_at11: f32,
    height: f32,
}

pub fn with_arrow(id: impl Into<ElementId>, table: impl IntoElement, width_at11: f32, height: f32) -> WithArrow {
    WithArrow { id: id.into(), table: table.into_any_element(), width_at11, height }
}

impl RenderOnce for WithArrow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let grown = window.use_keyed_state(self.id.clone(), cx, |_, _| false);
        let is = *grown.read(cx);
        let height = if is { self.height * 2.0 } else { self.height };
        // In a pane too narrow for it the table gives way, not its border or the arrow.
        div().flex().min_w_0().gap(px(4.)).child(div().min_w_0().w(px(ui::wide(self.width_at11))).h(px(height)).child(self.table)).child(
            div()
                .id((self.id, "arrow"))
                .flex()
                .flex_none()
                .items_center()
                .cursor_pointer()
                .map(|d| ui::tooltip(d, if is { "Show fewer rows" } else { "Show more rows" }))
                .on_click(move |_, _, cx| {
                    grown.update(cx, |g, cx| {
                        *g = !*g;
                        cx.notify();
                    })
                })
                .child(arrow()),
        )
    }
}

pub fn beside_table(buttons: impl IntoElement, table: impl IntoElement) -> Div {
    div().flex().items_start().gap(px(ROW_GAP)).child(div().flex_none().child(buttons)).child(table)
}
