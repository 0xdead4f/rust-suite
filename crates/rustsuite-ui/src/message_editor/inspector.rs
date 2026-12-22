//! The Inspector: the message's parts as collapsible sections of name / value rows.

use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use rustsuite_core::ui::{InspectorSection, MessageEditorModel, drill_decode};

use super::MessageEditor;
use crate::empty_state;
use crate::glyphs;
use crate::theme::flat_button::FlatButton;
use crate::theme::flat_table::{self, th};
use crate::theme::{self, palette};
use crate::ui::{self, DialogKind, FormRow, OptionDialog, UiFont as _};

const EMPTY_TEXT: &str =
    "The Inspector lists the components of the current message, such as parameters, cookies and headers, and lets you view and edit them without modifying the raw text.";

const ROW_H: f32 = 20.0;

impl MessageEditor {
    pub(super) fn render_inspector(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette();
        let sections = self.sections(cx);
        if sections.is_empty() {
            let art = empty_state::icon("inspector", |g| {
                g.ellipse(3.0, 3.0, 15.0, 15.0, false).line(16.0, 16.0, 21.0, 21.0);
            });
            return div().size_full().bg(p.bg).pb(px(12.)).child(empty_state::general(Some(art), 32.0, "Inspector", EMPTY_TEXT, 250.0, p.bg, Vec::new())).into_any_element();
        }
        let rows: Vec<AnyElement> = sections.iter().enumerate().map(|(i, s)| self.section(i, s, cx)).collect();
        div().id("inspector-stack").size_full().bg(p.bg).overflow_y_scroll().child(div().flex().flex_col().w_full().children(rows)).into_any_element()
    }

    pub(super) fn expand_all(&mut self, open: bool, cx: &mut Context<Self>) {
        for s in self.sections(cx) {
            self.model.set_inspector_open(s.title, open);
        }
        self.refresh(cx);
    }

    fn section(&mut self, ix: usize, s: &InspectorSection, cx: &mut Context<Self>) -> AnyElement {
        let p = palette();
        let (title, open) = (s.title, s.open);
        let pill_h = ui::font_height() + 1.0;
        let pill = div()
            .flex()
            .items_start()
            .justify_center()
            .h(px(pill_h))
            .pt(px(1.))
            .pl(px(9.))
            .pr(px(9.))
            .rounded(px(pill_h / 2.0))
            .bg(p.surface)
            .plain_font()
            .text_color(p.text)
            .child(s.rows.len().to_string());
        let header = div()
            .id(("inspector-section", ix))
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .w_full()
            .h(px(ui::tall(38.0)))
            .pl(px(10.))
            .pr(px(7.))
            .bg(p.bg)
            .border_b_1()
            .border_color(p.border)
            .cursor_pointer()
            .on_click(cx.listener(move |e, _, _, cx| {
                e.model.set_inspector_open(title, !open);
                e.refresh(cx);
            }))
            .child(div().plain_font().text_color(p.text).child(title))
            .child(div().flex().items_center().child(pill).child(div().w(px(19.))).child(glyphs::chevron(22.0, p.text, if open { 2 } else { 1 }, 1.3)));
        if !open {
            return header.into_any_element();
        }

        let mut body = div().flex().flex_col().w_full().bg(p.bg).border_b_1().border_color(ui::grid());
        if let Some(http2) = s.protocol_http2 {
            // The toggles show the protocol and do nothing when pressed.
            let toggle = |id: &'static str, text: &'static str, on: bool| FlatButton::new(id, text).plain().primary(on);
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .pl(px(6.))
                    .pt(px(4.))
                    .pb(px(4.))
                    .child(ui::label("Protocol"))
                    .child(toggle("inspector-http1", "HTTP/1", !http2))
                    .child(toggle("inspector-http2", "HTTP/2", http2)),
            );
        }
        // What Add puts in is a header.
        let headers = title.ends_with("headers");
        if s.rows.is_empty() {
            let editable = self.paired_owner(title).map_or(self.model.editable(), |p| p.read(cx).model.editable());
            let add = headers.then(|| ui::button(("inspector-add", ix), "Add").disabled(!editable).on_click(cx.listener(move |e, _, window, cx| e.add_row(title, window, cx))));
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .pt(px(14.))
                    .pb(px(14.))
                    .child(div().plain_font().text_color(p.muted).child("It's empty in here"))
                    .child(div().h(px(8.)))
                    .children(add),
            );
            return div().flex().flex_col().w_full().child(header).child(body).into_any_element();
        }
        body = body.child(self.table(ix, title, &s.rows, s.wrap, cx));
        if headers {
            body = body.child(self.table_footer(ix, title, cx));
        }
        div().flex().flex_col().w_full().child(header).child(body).into_any_element()
    }

    /// A double-click on a row, or a click on its chevron, opens it.
    fn table(&mut self, ix: usize, title: &'static str, rows: &[[String; 2]], wrap: bool, cx: &mut Context<Self>) -> Div {
        let p = palette();
        let pad = flat_table::cell_paddings(false);
        let cell = |text: Option<String>, first: bool| {
            let d = div().flex_1().min_w_0().pt(pad.top).pb(pad.bottom).pr(pad.right).pl(if first { flat_table::cell_paddings(true).left } else { pad.left });
            let d = if wrap { d.whitespace_normal() } else { d.overflow_hidden().whitespace_nowrap().text_ellipsis() };
            d.children(text)
        };
        let head_cell = |id: (&'static str, usize), title: &'static str, first: bool| {
            div().flex_1().min_w_0().h_full().border_r_1().border_color(p.border).pl(if first { flat_table::cell_paddings(true).left } else { pad.left }).child(th(id, title, None))
        };
        let header = div()
            .flex()
            .flex_none()
            .w_full()
            .h(px(flat_table::header_height()))
            .bg(p.header)
            .border_b_1()
            .border_color(p.border)
            .child(head_cell(("inspector-th-name", ix), "Name", true))
            .child(head_cell(("inspector-th-value", ix), "Value", false))
            .child(div().flex().flex_none().items_center().justify_center().w(px(22.)).h_full().child(glyphs::kebab(12.0, p.muted)));
        let selected = self.inspector_row.filter(|(t, _)| *t == title).map(|(_, r)| r);
        let body = rows.iter().enumerate().map(|(r, [name, value])| {
            let (n, v) = (name.clone(), value.clone());
            let on = selected == Some(r);
            div()
                .id(("inspector-row", ix * 10_000 + r))
                .flex()
                .w_full()
                .when(!wrap, |d| d.h(px(ROW_H)))
                .when(wrap, |d| d.min_h(px(ROW_H)))
                .items_start()
                .plain_font()
                .text_color(p.text)
                .bg(if on {
                    p.accent_light
                } else if r % 2 == 1 {
                    ui::zebra()
                } else {
                    p.content
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |e, ev: &MouseDownEvent, window, cx| {
                        e.inspector_row = Some((title, r));
                        cx.notify();
                        if ev.click_count >= 2 {
                            drill(n.clone(), v.clone(), window, cx);
                        }
                    }),
                )
                .child(cell(Some(name.clone()), true))
                .child(cell(Some(value.clone()), false))
                .child({
                    let (n, v) = (name.clone(), value.clone());
                    div()
                        .id(("inspector-drill", ix * 10_000 + r))
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .w(px(22.))
                        .h(px(ROW_H))
                        .cursor_pointer()
                        .on_click(move |_, window, cx| drill(n.clone(), v.clone(), window, cx))
                        .child(glyphs::chevron(12.0, p.muted, 0, 1.0))
                })
        });
        div().flex().flex_col().w_full().bg(p.content).child(header).children(body)
    }

    /// The request editor beside this one, for a section that describes its message.
    fn paired_owner(&self, title: &str) -> Option<Entity<MessageEditor>> {
        self.paired.as_ref().filter(|_| title.starts_with("Request")).and_then(WeakEntity::upgrade)
    }

    fn table_footer(&mut self, ix: usize, title: &'static str, cx: &mut Context<Self>) -> Div {
        let add =
            glyphs::button(("inspector-plus", ix), glyphs::plus(14.0, palette().muted), "Add a row", ui::act(cx, move |e: &mut Self, window, cx| e.add_row(title, window, cx)));
        div().flex().justify_end().p(px(2.)).child(add)
    }

    fn add_row(&mut self, title: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = self.paired_owner(title) {
            return p.update(cx, |p, cx| p.add_header(window, cx));
        }
        self.add_header(window, cx);
    }

    fn add_header(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.model.editable() {
            ui::message_dialog(window, cx, DialogKind::Info, MessageEditorModel::READ_ONLY_TITLE, MessageEditorModel::READ_ONLY_TEXT);
            return;
        }
        let name = cx.new(|cx| ui::field_state("", window, cx));
        let value = cx.new(|cx| ui::field_state("", window, cx));
        let (n, v, me) = (name.clone(), value.clone(), cx.entity().downgrade());
        OptionDialog::new("Add").buttons(&["OK", "Cancel"]).primary(0).width(ui::em(360.0)).show(
            window,
            cx,
            move |_, cx| ui::form(vec![FormRow::new("Name:", ui::field(&n)), FormRow::new("Value:", ui::field(&v))], cx).into_any_element(),
            move |answer, window, cx| {
                if answer != Some(0) {
                    return;
                }
                let (name, value) = (name.read(cx).value().to_string(), value.read(cx).value().to_string());
                let _ = me.update(cx, |e, cx| match e.model.inspector_add_row(&name, &value) {
                    Ok(()) => e.message_changed(window, cx),
                    Err(text) => ui::message_dialog(window, cx, DialogKind::Info, MessageEditorModel::READ_ONLY_TITLE, text),
                });
            },
        );
    }
}

/// The value can be edited but the edits are dropped; under it, the value URL-decoded.
fn drill(name: String, value: String, window: &mut Window, cx: &mut App) {
    let decoded = drill_decode(&value);
    let v = cx.new(|cx| TextareaState::new(window, cx).default_value(value));
    let d = cx.new(|cx| TextareaState::new(window, cx).default_value(decoded));
    let width = ui::mono_width("m", cx) * 50.0 + ui::em(80.0);
    let title = name.clone();
    OptionDialog::new(title).width(width).show(
        window,
        cx,
        move |_, cx| {
            let mono = theme::mono_font_family(cx);
            let area = |s: &Entity<TextareaState>, readonly: bool| {
                Textarea::new(s).readonly(readonly).h(px(6.0 * ui::font_height() + 8.0)).font_family(mono.clone()).text_size(px(ui::font_size()))
            };
            div().flex().flex_col().gap(px(6.)).p(px(8.)).child(ui::bold(&name)).child(area(&v, false)).child(ui::label("URL-decoded:")).child(area(&d, true)).into_any_element()
        },
        |_, _, _| {},
    );
}
