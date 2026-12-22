//! A question or a warning: a panel under a coloured bar with a paragraph, an optional list and
//! tick box, and buttons.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::component::WindowExt as _;
use gpui_kit::*;

use crate::glyphs::{Cap, Glyph, Join};
use crate::theme::flat_button::FlatButton;
use crate::theme::{font_size, hex, is_dark, palette, shade};
use crate::ui;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Info,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Answer {
    /// `None` when the notice was dismissed.
    pub button: Option<usize>,
    pub ticked: bool,
}

/// A size measured at 13px, at the font in use.
fn px_(at13: f32) -> f32 {
    (at13 * font_size() as f32 / 13.0).round()
}

/// Lines no wider than `width`; a newline always breaks.
pub fn wrap(text: &str, width: f32, measure: impl Fn(&str) -> f32) -> Vec<String> {
    let mut out = Vec::new();
    if text.is_empty() {
        return out;
    }
    for para in text.split('\n') {
        let mut words: Vec<&str> = para.split(' ').collect();
        while words.last() == Some(&"") {
            words.pop();
        }
        let mut line = String::new();
        for word in words {
            let tried = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
            if !line.is_empty() && measure(&tried) > width {
                out.push(std::mem::replace(&mut line, word.to_string()));
            } else {
                line = tried;
            }
        }
        out.push(line);
    }
    out
}

pub struct NoticeDialog {
    kind: Kind,
    title: SharedString,
    text: SharedString,
    list_heading: Option<SharedString>,
    list: Vec<SharedString>,
    tick: Option<SharedString>,
    primary: Option<usize>,
    buttons: Vec<SharedString>,
}

impl NoticeDialog {
    pub fn new(kind: Kind, title: &str, text: &str) -> Self {
        NoticeDialog { kind, title: title.to_string().into(), text: text.to_string().into(), list_heading: None, list: Vec::new(), tick: None, primary: None, buttons: Vec::new() }
    }

    pub fn list(mut self, heading: Option<&str>, items: &[&str]) -> Self {
        self.list_heading = heading.map(|h| h.to_string().into());
        self.list = items.iter().map(|i| i.to_string().into()).collect();
        self
    }

    pub fn tick(mut self, label: &str) -> Self {
        self.tick = Some(label.to_string().into());
        self
    }

    pub fn buttons(mut self, buttons: &[&str]) -> Self {
        self.buttons = buttons.iter().map(|b| b.to_string().into()).collect();
        self
    }

    /// The button filled with the accent, which Enter chooses.
    pub fn primary(mut self, index: usize) -> Self {
        self.primary = Some(index);
        self
    }

    pub fn show(self, window: &mut Window, cx: &mut App, on_answer: impl Fn(Answer, &mut Window, &mut App) + 'static) {
        let colour = hex(if self.kind == Kind::Error { 0xD6213F } else { 0x26649D });
        let (fs, title_size, heading_size) = (ui::font_size(), ui::em(16.0), ui::em(15.0));
        let measure = |t: &str, size: f32, bold: bool| ui::text_width(t, size, bold, cx);

        let mut width = px_(456.0);
        for item in &self.list {
            width = width.max(px_(85.0) + measure(item, fs, false) + px_(30.0));
        }
        let lines = wrap(&self.text, width - px_(60.0) - px_(22.0), |t| measure(t, fs, false));

        // Baselines measured at 13px.
        let last_line = px_(77.0) + px_(18.0) * lines.len().saturating_sub(1) as f32;
        let heading = last_line + px_(36.0);
        let first_item = heading + px_(36.0);
        let rule = if self.list.is_empty() { last_line + px_(24.0) } else { first_item + px_(28.0) * (self.list.len() - 1) as f32 + px_(52.0) };
        let height = rule + px_(54.0);

        let made: Vec<FlatButton> = self
            .buttons
            .iter()
            .enumerate()
            .map(|(i, b)| {
                let button = ui::button(("notice", i), b);
                if Some(i) == self.primary { button.primary(true) } else { button.outlined(self.tick.is_none()) }
            })
            .collect();
        // Wide enough for the footer whatever it holds.
        let mut footer = px_(16.0) + px_(17.0);
        for b in &made {
            footer += b.natural_width(cx).max(px_(86.0)) + px_(10.0);
        }
        if let Some(t) = &self.tick {
            footer += crate::theme::check_icon::size() + 4.0 + measure(&ui::sentence(t), fs, false) + px_(12.0);
        }
        let total_w = width.max(footer);

        let mark = if self.kind == Kind::Error { warning(colour, px_(21.0), px_(32.0), px_(23.0), px_(21.0)) } else { info(colour, px_(21.0), px_(32.0), px_(23.0)) };

        let ticked = Rc::new(Cell::new(false));
        let answered = Rc::new(Cell::new(false));
        let on_answer = Rc::new(on_answer);
        let buttons = Rc::new(self.buttons.clone());
        let n_buttons = self.buttons.len();
        let primary = self.primary.filter(|p| *p < n_buttons);
        let this = Rc::new(self);

        let first = cx.focus_handle().tab_stop(true);
        let first_button = first.clone();
        ui::open_dialog(window, cx, &first, move |dialog, _, cx| {
            let p = palette();
            let edge = shade(|p| p.border, hex(if is_dark() { 0x555555 } else { 0xDFDFDF }));
            let at = |text: SharedString, x: f32, baseline: f32, size: f32, bold: bool, color: Hsla| ui::text_at(text, x, baseline, size, bold, color, cx);
            let mut body = div()
                .relative()
                .w(px(total_w))
                .h(px(height))
                .bg(p.bg)
                .child(div().absolute().inset_0().border_1().border_color(edge))
                .child(div().absolute().left_0().top(px(1.)).w_full().h(px(px_(6.0))).bg(colour))
                .child(div().absolute().left_0().top(px(rule)).w_full().h(px(1.)).bg(edge))
                .child(div().absolute().left_0().top_0().child(mark.clone()))
                .child(at(this.title.clone(), px_(60.0), px_(51.0), title_size, true, p.tab_text_on));
            for (i, line) in lines.iter().enumerate() {
                body = body.child(at(line.clone().into(), px_(60.0), px_(82.0) + i as f32 * px_(18.0), fs, false, p.text));
            }
            if !this.list.is_empty() {
                body = body.child(at(this.list_heading.clone().unwrap_or_default(), px_(60.0), heading + px_(6.0), heading_size, true, p.text));
                let r = px_(2.0).max(2.0);
                for (i, item) in this.list.iter().enumerate() {
                    let y = first_item + px_(5.0) + i as f32 * px_(28.0);
                    body = body.child(div().absolute().left(px(px_(73.0))).top(px(y - px_(5.0) - (r / 2.0).floor())).size(px(2.0 * r)).rounded_full().bg(p.text)).child(at(
                        item.clone(),
                        px_(85.0),
                        y,
                        fs,
                        false,
                        p.text,
                    ));
                }
            }
            let tick_box = this.tick.as_ref().map(|label| {
                let t = ticked.clone();
                ui::check("notice-tick", label, ticked.get()).on_change(move |on, window, _| {
                    t.set(on);
                    window.refresh();
                })
            });
            let row = buttons.iter().enumerate().map(|(i, _)| {
                let (answered, on_answer, ticked) = (answered.clone(), on_answer.clone(), ticked.clone());
                let b = ui::button(("notice", i), &buttons[i]);
                let b = if Some(i) == primary { b.primary(true).track_focus(&first_button) } else { b.outlined(this.tick.is_none()) };
                b.min_w(px(px_(86.0))).on_click(move |_, window, cx| {
                    answered.set(true);
                    window.close_dialog(cx);
                    on_answer(Answer { button: Some(i), ticked: ticked.get() }, window, cx);
                })
            });
            body = body.child(
                div()
                    .absolute()
                    .left_0()
                    .top(px(rule))
                    .w(px(total_w))
                    .h(px(height - rule))
                    .pt(px(2.))
                    .flex()
                    .items_center()
                    .child(div().flex_none().pl(px(px_(17.0))).children(tick_box))
                    .child(div().flex_1())
                    .child(div().flex().flex_none().gap(px(px_(10.0))).pr(px(px_(16.0))).children(row)),
            );
            let (ok_answered, ok_answer, ok_ticked) = (answered.clone(), on_answer.clone(), ticked.clone());
            let (close_answered, close_answer, close_ticked) = (answered.clone(), on_answer.clone(), ticked.clone());
            dialog
                .close_button(false)
                .centered()
                .overlay_closable(false)
                .w(px(total_w))
                .p_0()
                .gap_0()
                .rounded(px(0.))
                .border_0()
                .bg(p.bg)
                .on_ok(move |_, window, cx| match primary {
                    Some(i) => {
                        if !ok_answered.replace(true) {
                            ok_answer(Answer { button: Some(i), ticked: ok_ticked.get() }, window, cx);
                        }
                        true
                    }
                    None => false,
                })
                .on_close(move |_, window, cx| {
                    if !close_answered.replace(true) {
                        close_answer(Answer { button: None, ticked: close_ticked.get() }, window, cx);
                    }
                })
                .child(body)
        });
    }
}

fn warning(c: Hsla, x: f32, y: f32, w: f32, h: f32) -> Glyph {
    let (cw, ch) = (x + w + 4.0, y + h + 4.0);
    Glyph::new(&format!("notice-warning-{x}-{y}-{w}-{h}"), cw, ch, c, |g| {
        g.stroke((w / 12.0).max(1.6), Cap::Round, Join::Round);
        let r = w * 0.13;
        let d = format!(
            "M{} {} Q{} {} {} {} L{} {} Q{} {} {} {} L{} {} Q{} {} {} {} Z",
            x + w / 2.0 - r * 0.6,
            y + r * 0.9,
            x + w / 2.0,
            y - r * 0.2,
            x + w / 2.0 + r * 0.6,
            y + r * 0.9,
            x + w - r * 0.5,
            y + h - r * 1.4,
            x + w,
            y + h,
            x + w - r * 1.3,
            y + h,
            x + r * 1.3,
            y + h,
            x,
            y + h,
            x + r * 0.5,
            y + h - r * 1.4
        );
        g.path(&d, &[(x, y), (x + w, y + h)], false);
        let cx = x + w / 2.0;
        g.line(cx, y + h * 0.38, cx, y + h * 0.62);
        g.ellipse(cx - w * 0.055, y + h * 0.76, w * 0.11, w * 0.11, true);
    })
}

fn info(c: Hsla, x: f32, y: f32, d: f32) -> Glyph {
    let size = x + d + 4.0;
    Glyph::new(&format!("notice-info-{x}-{y}-{d}"), size, y + d + 4.0, c, |g| {
        let s = (d / 12.0).max(1.6);
        g.stroke(s, Cap::Round, Join::Round);
        g.ellipse(x + s / 2.0, y + s / 2.0, d - s, d - s, false);
        let cx = x + d / 2.0;
        g.line(cx, y + d * 0.46, cx, y + d * 0.70);
        g.ellipse(cx - d * 0.055, y + d * 0.26, d * 0.11, d * 0.11, true);
    })
}
