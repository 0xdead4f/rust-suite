//! Small grouped switches for a heading line: one pill of 24px segments, the chosen one filled.

use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::glyphs::Glyph;
use crate::theme::palette;
use crate::ui;

/// Side by side, stacked, one at a time; `mode` is the layout now. `on_choose` is told the segment
/// pressed.
pub fn create(id: impl Into<ElementId>, mode: usize, on_choose: impl Fn(usize, &mut Window, &mut App) + 'static) -> Pill {
    Pill { id: id.into(), marks: &[0, 1, 2], tips: &["Side by side", "Stacked", "One at a time"], selected: mode, on_choose: Rc::new(on_choose) }
}

/// 0 for the left, 1 for the right; `side` is where the panel stands now.
pub fn create_dock_side(id: impl Into<ElementId>, side: usize, on_choose: impl Fn(usize, &mut Window, &mut App) + 'static) -> Pill {
    Pill { id: id.into(), marks: &[3, 4], tips: &["Dock on the left", "Dock on the right"], selected: side, on_choose: Rc::new(on_choose) }
}

#[derive(IntoElement)]
pub struct Pill {
    id: ElementId,
    marks: &'static [u8],
    tips: &'static [&'static str],
    selected: usize,
    on_choose: crate::ui::Choice<usize>,
}

fn seg() -> f32 {
    24.0 + ui::font_growth() as f32
}

fn height() -> f32 {
    18.0 + ui::font_growth() as f32
}

fn mark(kind: u8, on: bool) -> Glyph {
    let (s, h) = (seg(), height());
    let (cx, cy) = ((s / 2.0).floor(), (h / 2.0).floor());
    let p = palette();
    Glyph::new(&format!("layout-mark-{kind}-{s}"), s, h, if on { white() } else { p.text }, move |g| {
        match kind {
            0 => g.rect(cx - 5.0, cy - 4.0, 4.0, 8.0, true).rect(cx + 1.0, cy - 4.0, 4.0, 8.0, true),
            1 => g.rect(cx - 5.0, cy - 4.0, 10.0, 3.0, true).rect(cx - 5.0, cy + 1.0, 10.0, 3.0, true),
            2 => g.rect(cx - 5.0, cy - 4.0, 10.0, 8.0, true),
            3 => g.rect(cx - 6.0, cy - 4.0, 2.0, 8.0, true).rect(cx - 3.0, cy - 4.0, 9.0, 8.0, true),
            _ => g.rect(cx - 6.0, cy - 4.0, 9.0, 8.0, true).rect(cx + 4.0, cy - 4.0, 2.0, 8.0, true),
        };
    })
}

impl RenderOnce for Pill {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = palette();
        let (s, h, n) = (seg(), height(), self.marks.len());
        div().id(self.id.clone()).flex().flex_none().w(px(s * n as f32)).h(px(h)).rounded(px(4.)).bg(p.border).overflow_hidden().cursor_pointer().children(
            self.marks.iter().enumerate().map(|(i, &kind)| {
                let on = i == self.selected;
                let f = self.on_choose.clone();
                let segment = ui::button_stop(div().id((self.id.clone(), i.to_string())), true, true)
                    .flex_none()
                    .w(px(s))
                    .h_full()
                    .when(on, |d| d.bg(p.control).when(i == 0, |d| d.rounded_l(px(4.))).when(i + 1 == n, |d| d.rounded_r(px(4.))))
                    .role(Role::RadioButton)
                    .aria_label(self.tips[i])
                    .aria_toggled(on.into())
                    .map(|d| ui::tooltip(d, self.tips[i]))
                    .on_click(move |_, window, cx| {
                        if !on {
                            f(i, window, cx);
                        }
                    })
                    .child(mark(kind, on));
                ui::observed(segment, None, true, window, cx)
            }),
        )
    }
}
