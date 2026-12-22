//! The heading line and the settings gear of a docked side panel.

use gpui_kit::*;

use crate::glyphs;
use crate::layout_icons;
use crate::theme::{DEFAULT_FONT_SIZE, font_size, palette};
use crate::ui;
use crate::vertical_tab;

/// `side` is 0 for the left, 1 for the right; `on_side` is told the new one.
pub fn header(
    id: impl Into<ElementId>,
    title: &str,
    side: usize,
    on_side: impl Fn(usize, &mut Window, &mut App) + 'static,
    on_close: impl Fn(&mut Window, &mut App) + 'static,
) -> Div {
    let id: ElementId = id.into();
    let p = palette();
    let height = 39.0 + ((font_size() - DEFAULT_FONT_SIZE) as f32 * 1.5).round();
    let close = glyphs::button((id.clone(), "close".to_string()), glyphs::cross(19.0, p.text), "Close this panel", on_close)
        .pt(px(0.))
        .pb(px(0.))
        .pl(px(0.))
        .pr(px(0.))
        .w(px(27.))
        .h(px(ui::tall(22.0)));
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_between()
        .w_full()
        .h(px(height))
        .bg(p.bg)
        .border_b_1()
        .border_color(p.border)
        .pl(px(10.))
        .pr(px(4.))
        .child(ui::heading(title))
        .child(div().flex().items_center().child(layout_icons::create_dock_side((id.clone(), "side".to_string()), side, on_side)).child(div().w(px(6.))).child(close))
}

pub fn gear(id: impl Into<ElementId>, tip: &str, action: impl Fn(&mut Window, &mut App) + 'static) -> Div {
    let p = palette();
    let b = glyphs::button(id, glyphs::gear(17.0, p.text), tip, action).pt(px(0.)).pb(px(0.)).pl(px(0.)).pr(px(0.));
    div().flex().flex_none().items_center().justify_center().w(px(vertical_tab::width())).h(px(38.)).border_t_1().border_color(p.border).child(b)
}
