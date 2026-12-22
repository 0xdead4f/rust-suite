//! The numbered tabs of Repeater and Intruder: grey pills, the selected one with the accent across
//! its foot.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::glyphs::Glyph;
use crate::theme::palette;

/// Part of each tab's width, left unpainted.
pub const GAP: f32 = 6.0;
pub const HEIGHT: f32 = 26.0;
/// Top, left, bottom, right: the row is 10 + 26 + 10 = 46px.
pub const AREA_INSETS: [f32; 4] = [10.0, 10.0, 10.0, 11.0];

fn bar_color() -> Hsla {
    palette().pill_bar
}

/// The 3px foot of a pill `w` wide, cut to the pill's rounded corners.
fn foot(w: f32) -> Glyph {
    // The corner circles have their centres 4px in and 4px up from the foot: at the bar's top edge
    // (1px below their centres) they stand sqrt(16 - 1) from the centre.
    let e = 4.0 - 15f32.sqrt();
    Glyph::new(&format!("pill-foot-{w:.2}"), w, 3.0, bar_color(), move |g| {
        let d = format!("M{e} 0 L{} 0 A4 4 0 0 1 {} 3 L4 3 A4 4 0 0 1 {e} 0 Z", w - e, w - 4.0);
        g.path(&d, &[(0.0, 0.0), (w, 3.0)], true);
    })
}

/// `w` excludes the gap; `painted` false leaves it bare (the "+" tab).
pub fn pill(id: impl Into<ElementId>, w: f32, selected: bool, painted: bool, content: impl IntoElement) -> Stateful<Div> {
    div()
        .id(id)
        .relative()
        .flex_none()
        .w(px(w))
        .h(px(HEIGHT))
        .when(painted, |d| d.rounded(px(4.)).bg(palette().surface).when(selected, |d| d.child(div().absolute().left_0().bottom_0().child(foot(w)))))
        .child(div().absolute().size_full().child(content))
}
