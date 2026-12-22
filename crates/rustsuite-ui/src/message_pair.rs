//! A request and a response editor shown side by side, stacked, or one at a time under two tabs.

use std::sync::Arc;

use gpui_kit::base::ResizableState;
use gpui_kit::*;

use rustsuite_core::core::LogEntry;
use rustsuite_core::ui::DockSide;

use crate::layout_icons;
use crate::message_editor::MessageEditor;
use crate::theme::flat_tabbed_pane::{FlatTab, FlatTabs};
use crate::theme::{Palette, palette, recolour};
use crate::ui;

pub struct MessagePair {
    req: Entity<MessageEditor>,
    resp: Entity<MessageEditor>,
    blank: bool,
    /// The blank card's colour, and the palette on show when it was given.
    blank_bg: Option<(Hsla, &'static Palette)>,
    /// 0 side by side, 1 stacked, 2 one at a time.
    mode: usize,
    tab: usize,
    divider: Entity<ResizableState>,
}

impl MessagePair {
    /// The response editor gives up its dock to the pair and describes the request in its
    /// Inspector.
    pub fn new(req: Entity<MessageEditor>, resp: Entity<MessageEditor>, cx: &mut Context<Self>) -> Self {
        let r = resp.downgrade();
        req.update(cx, |e, _| e.set_related_response(move |cx| r.upgrade().map(|r| r.read(cx).message().clone())));
        let pair = cx.entity().downgrade();
        // Under the two tabs the request stands alone, so it takes the switch too.
        let layout = move |on_request: bool| {
            let pair = pair.clone();
            move |_: &mut Window, cx: &mut App| {
                let mode = pair.upgrade().map_or(0, |p| p.read(cx).mode);
                if on_request && mode != 2 {
                    return Empty.into_any_element();
                }
                let pair = pair.clone();
                layout_icons::create("pair-layout", mode, move |mode, _, cx| {
                    let _ = pair.update(cx, |p, cx| p.set_mode(mode, cx));
                })
                .into_any_element()
            }
        };
        req.update(cx, |e, cx| e.set_title_trailing(layout(true), cx));
        resp.update(cx, |e, cx| {
            e.set_title_trailing(layout(false), cx);
            e.pair_with(&req, cx);
            e.detach_dock(cx);
        });
        MessagePair { req, resp, blank: true, blank_bg: None, mode: 0, tab: 0, divider: ui::divider(cx) }
    }

    pub fn set_blank_background(&mut self, color: Hsla, cx: &mut Context<Self>) {
        self.blank_bg = Some((color, palette()));
        cx.notify();
    }

    pub fn blank_background(&self) -> Hsla {
        self.blank_bg.map_or(palette().content, |(c, made)| recolour(c, made))
    }

    pub fn request(&self) -> &Entity<MessageEditor> {
        &self.req
    }

    pub fn response(&self) -> &Entity<MessageEditor> {
        &self.resp
    }

    pub fn show(&mut self, e: Option<&Arc<LogEntry>>, cx: &mut Context<Self>) {
        if let Some(e) = e {
            self.req.update(cx, |r, cx| r.show_request(e, cx));
            self.resp.update(cx, |r, cx| r.show_response(e, cx));
        }
        self.set_blank(e.is_none(), cx);
    }

    pub fn set_blank(&mut self, blank: bool, cx: &mut Context<Self>) {
        self.blank = blank;
        cx.notify();
    }

    pub fn mode(&self) -> usize {
        self.mode
    }

    /// `mode` is 0 side by side, 1 stacked, 2 one at a time. The divider goes back to the middle.
    pub fn set_mode(&mut self, mode: usize, cx: &mut Context<Self>) {
        self.mode = mode;
        self.divider = ui::divider(cx);
        cx.notify();
    }
}

impl Render for MessagePair {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.blank {
            return div().size_full().bg(self.blank_background()).into_any_element();
        }
        let left = self.resp.read(cx).dock_side() == DockSide::Left;
        let dock = self.resp.update(cx, |e, cx| e.dock_element(window, cx));
        let body = if self.mode == 2 {
            let tabs = FlatTabs::new("pair-tabs", vec![FlatTab::new("Request"), FlatTab::new("Response")], self.tab).on_select({
                let me = cx.entity().downgrade();
                move |i, _, cx| {
                    let _ = me.update(cx, |p, cx| {
                        p.tab = i;
                        cx.notify();
                    });
                }
            });
            let shown = if self.tab == 0 { self.req.clone() } else { self.resp.clone() };
            div().flex().flex_col().size_full().bg(palette().content).child(tabs).child(div().flex_1().min_h_0().child(shown)).into_any_element()
        } else {
            let axis = if self.mode == 0 { Axis::Horizontal } else { Axis::Vertical };
            ui::split(&self.divider, axis, 0.5, self.req.clone(), self.resp.clone()).into_any_element()
        };
        let resp = self.resp.downgrade();
        let measure = canvas(
            move |bounds, _, cx| {
                let _ = resp.update(cx, |e, _| e.set_dock_room(f32::from(bounds.size.width)));
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        let (west, east) = if left { (Some(dock), None) } else { (None, Some(dock)) };
        div().relative().flex().size_full().child(measure).children(west).child(div().flex_1().min_w_0().h_full().child(body)).children(east).into_any_element()
    }
}
