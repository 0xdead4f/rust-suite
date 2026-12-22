//! A one-pixel rounded outline with inner padding.

use gpui_kit::*;

use crate::theme::palette;

/// `arc` is the corners' diameter; `pad` (top, left, bottom, right) is measured from the outer
/// edge.
pub fn rounded_border<E: Styled>(e: E, line: Hsla, arc: f32, pad: [f32; 4]) -> E {
    e.border_1()
        .border_color(line)
        .rounded(px(arc / 2.0))
        .pt(px((pad[0] - 1.0).max(0.0)))
        .pl(px((pad[1] - 1.0).max(0.0)))
        .pb(px((pad[2] - 1.0).max(0.0)))
        .pr(px((pad[3] - 1.0).max(0.0)))
}

pub fn disabled_outline<E: Styled>(e: E) -> E {
    let p = palette();
    e.border_color(p.border).bg(p.content)
}
