//! Tabs as a row of labels, the selected one over a 3px accent bar.

use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::glyphs::Glyph;
use crate::theme::palette;
use crate::ui::{self, UiFont as _};

/// Top, left, bottom, right.
pub const TAB_INSETS: [f32; 4] = [8.0, 15.0, 7.0, 15.0];

/// How far into its tab a plain label starts.
pub const LABEL_INSET: f32 = 15.0;

pub fn tab_height() -> f32 {
    ui::font_height() + TAB_INSETS[0] + TAB_INSETS[2] + 3.0
}

/// With a leading capital.
pub fn shown_title(title: &str) -> String {
    let mut c = title.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

pub struct FlatTab {
    title: SharedString,
    icon: Option<Glyph>,
    divided: bool,
}

impl FlatTab {
    pub fn new(title: impl Into<SharedString>) -> Self {
        FlatTab { title: title.into(), icon: None, divided: false }
    }

    /// The title is then centred in the tab.
    pub fn icon(mut self, icon: Glyph) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Parted from the tab before it by a short vertical hairline.
    pub fn divided(mut self, divided: bool) -> Self {
        self.divided = divided;
        self
    }
}

type Choose = crate::ui::Choice<usize>;

/// The strip only: the caller holds the selection and shows the tab's content.
#[derive(IntoElement)]
pub struct FlatTabs {
    id: ElementId,
    tabs: Vec<FlatTab>,
    selected: usize,
    on_select: Option<Choose>,
}

impl FlatTabs {
    pub fn new(id: impl Into<ElementId>, tabs: Vec<FlatTab>, selected: usize) -> Self {
        FlatTabs { id: id.into(), tabs, selected, on_select: None }
    }

    pub fn on_select(mut self, f: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for FlatTabs {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let p = palette();
        let h = tab_height();
        let id = self.id.clone();
        let tabs = self.tabs.into_iter().enumerate().map(|(i, t)| {
            let sel = i == self.selected;
            let fg = if sel { p.tab_text_on } else { p.tab_text };
            let on_select = self.on_select.clone();
            let centred = t.icon.is_some();
            div()
                .id((id.clone(), i.to_string()))
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .h(px(h))
                .pl(px(LABEL_INSET))
                .pr(px(TAB_INSETS[3] + 3.0))
                .when(centred, |d| d.justify_center().gap(px(4.)))
                .when(t.divided, |d| d.child(div().absolute().left(px(5.)).top(px(5.)).w(px(1.)).h(px(24.)).bg(p.border)))
                .children(t.icon)
                .child(div().relative().top(px(1.0)).plain_font().line_height(px(ui::font_height())).text_color(fg).child(crate::ui::text(shown_title(&t.title))))
                .when(sel, |d| d.child(div().absolute().left_0().right_0().bottom_0().h(px(3.)).bg(p.accent)))
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    if let Some(f) = &on_select {
                        f(i, window, cx);
                    }
                })
        });
        div()
            .flex()
            .flex_col()
            .w_full()
            .flex_none()
            .child(div().flex().items_center().w_full().bg(p.bg).children(tabs).child(div().flex_1()))
            .child(div().w_full().h(px(1.)).bg(p.border))
    }
}
