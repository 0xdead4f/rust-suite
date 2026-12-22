//! The band across the caret's visual row, painted under the text.

use gpui_kit::component::input::EditorState;
use gpui_kit::*;

use crate::theme::palette;

/// Put this under the editor: an absolute layer filling its box, before it in the tree. A read-only
/// empty text gets no band.
pub fn install(text: &Entity<EditorState>, editable: bool) -> impl IntoElement {
    let text = text.clone();
    canvas(
        |_, _, _| {},
        move |bounds, _, window, cx| {
            let st = text.read(cx);
            if st.text().len() == 0 && !editable {
                return;
            }
            let at = st.cursor();
            let (Some(caret), Some(line_h)) = (st.range_to_bounds(&(at..at)), st.line_height()) else { return };
            let h = px(f32::from(line_h).ceil());
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                window.paint_quad(fill(Bounds::new(point(bounds.left(), caret.top()), size(bounds.size.width, h)), palette().current_line));
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}
