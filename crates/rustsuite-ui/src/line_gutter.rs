//! The line-number column beside a text editor: one number per `\n` line, painted from the editor's
//! last layout so that it scrolls and wraps with the text.

use gpui_kit::component::input::{EditorState, RopeExt as _};
use gpui_kit::*;

use crate::theme::{self, hex, palette};
use crate::ui;

#[derive(IntoElement)]
pub struct LineGutter {
    text: Entity<EditorState>,
    numbers: Option<Vec<usize>>,
    editable: bool,
}

impl LineGutter {
    pub fn new(text: &Entity<EditorState>) -> Self {
        LineGutter { text: text.clone(), numbers: None, editable: true }
    }

    /// Entry `i` is the number of line `i`, 0 for none. `None`, or a list that does not have one
    /// entry a line, numbers every line `1..n`.
    pub fn numbers(mut self, numbers: Option<Vec<usize>>) -> Self {
        self.numbers = numbers;
        self
    }

    /// A read-only empty text paints no gutter.
    pub fn editable(mut self, editable: bool) -> Self {
        self.editable = editable;
        self
    }

    fn rule() -> Hsla {
        theme::shade(|p| p.border, hex(if theme::is_dark() { 0x4A4A4A } else { 0xDDDDDD }))
    }

    fn ink() -> Hsla {
        theme::shade(|p| p.muted, hex(if theme::is_dark() { 0x8A8A8A } else { 0x787878 }))
    }
}

impl RenderOnce for LineGutter {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let st = self.text.read(cx);
        let empty = st.text().len() == 0;
        let lines = st.text().lines_len();
        let digits = rustsuite_core::ui::LineGutter::digits(self.numbers.as_deref(), lines);
        let width = (ui::mono_width("0", cx) * digits as f32).round() + 7.0;
        let blank = empty && !self.editable;
        let (text, numbers) = (self.text.clone(), self.numbers);
        let family = theme::mono_font_family(cx);
        div().flex_none().w(px(width)).h_full().bg(palette().content).child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, cx| {
                    if blank {
                        return;
                    }
                    window.paint_quad(fill(Bounds::new(point(bounds.right() - px(1.), bounds.top()), size(px(1.), bounds.size.height)), Self::rule()));
                    let st = text.read(cx);
                    let (Some(rows), Some(line_h)) = (st.visible_row_range(), st.line_height()) else { return };
                    let lines = st.text().lines_len();
                    let font_size = px(ui::font_size());
                    let font = font(family.clone());
                    let mut shaped = Vec::new();
                    for row in rows {
                        let n = rustsuite_core::ui::LineGutter::number(numbers.as_deref(), lines, row);
                        let Some(b) = st.row_bounds(row) else { continue };
                        if n == 0 || b.bottom() < bounds.top() || b.top() > bounds.bottom() {
                            continue;
                        }
                        let s: SharedString = n.to_string().into();
                        let run = TextRun { len: s.len(), font: font.clone(), color: Self::ink(), background_color: None, underline: None, strikethrough: None };
                        let line = window.text_system().shape_line(s, font_size, &[run], None);
                        shaped.push((b.top(), line));
                    }
                    window.with_content_mask(Some(ContentMask { bounds }), |window| {
                        for (top, line) in shaped {
                            let x = bounds.right() - px(5.) - line.width;
                            let _ = line.paint(point(x, top), line_h, TextAlign::Left, None, window, cx);
                        }
                    });
                },
            )
            .size_full(),
        )
    }
}
