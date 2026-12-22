//! The status bar: the "Event log" link and the status line.

use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rustsuite_ui::theme::palette;
use rustsuite_ui::ui::{self, UiFont as _};

type Act = Rc<dyn Fn(&mut Window, &mut App)>;

fn link(id: &'static str, text: &'static str, tip: Option<SharedString>, act: Act) -> impl IntoElement {
    div()
        .id(id)
        .flex_none()
        .px(px(2.))
        .py(px(1.))
        .plain_font()
        .text_color(palette().text)
        .cursor_pointer()
        .child(ui::text(text))
        .when_some(tip, ui::tooltip)
        .on_click(move |_, window, cx| act(window, cx))
        .test_support()
}

#[derive(IntoElement)]
pub struct StatusBar {
    pub merged: bool,
    pub status: SharedString,
    pub events_tip: Option<SharedString>,
    pub on_event_log: Act,
}

impl RenderOnce for StatusBar {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let p = palette();
        let west = div().flex().items_center().child(link("status-event-log", "Event log", self.events_tip, self.on_event_log));
        let east = div().flex().items_center().child(div().id("status-text").plain_font().text_color(p.text).whitespace_nowrap().child(ui::text(self.status)).test_support());
        div()
            .id("status-bar")
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .w_full()
            .h(px(ui::tall(if self.merged { 39.0 } else { 40.0 })))
            .bg(p.chrome)
            .border_t_1()
            .border_color(p.border)
            .pl(px(13.))
            .pr(px(14.))
            .child(west)
            .child(east)
            .test_support()
    }
}
