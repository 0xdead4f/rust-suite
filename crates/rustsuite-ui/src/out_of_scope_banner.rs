//! The strip that says the proxy is no longer recording out-of-scope traffic, with a button to turn
//! it back on.

use std::sync::Arc;

use gpui_kit::*;
use rustsuite_core::core::{ProjectOptions, SuiteContext};

use crate::glyphs;
use crate::theme::{hex, is_dark, palette, shade};
use crate::tool_icons;
use crate::ui::{self, UiFont as _};

/// Shown while there is a scope, the setting is off, and it has not been closed since the setting
/// last went off.
pub fn out_of_scope_banner(id: impl Into<ElementId>, ctx: &Arc<SuiteContext>, window: &mut Window, cx: &mut App) -> Option<Div> {
    let log_out_of_scope = ProjectOptions::log_out_of_scope(ctx.settings());
    let id: ElementId = id.into();
    let dismissed = window.use_keyed_state((id.clone(), "dismissed".to_string()), cx, |_, _| false);
    if log_out_of_scope && *dismissed.read(cx) {
        dismissed.update(cx, |d, _| *d = false);
    }
    if *dismissed.read(cx) || ctx.scope().is_empty() || log_out_of_scope {
        return None;
    }
    let p = palette();
    let settings = ctx.settings().clone();
    let text =
        div().flex().items_center().gap(px(8.)).child(tool_icons::info()).child(div().plain_font().text_color(p.text).child("Logging of out-of-scope Proxy traffic is disabled"));
    let reenable = ui::button_tip((id.clone(), "reenable".to_string()), "Re-enable", "Resume logging of out-of-scope traffic")
        .on_click(move |_, _, _| settings.set_bool(ProjectOptions::LOG_OUT_OF_SCOPE, true));
    let close = glyphs::button((id.clone(), "close".to_string()), glyphs::cross(14.0, p.text), "hide this message", move |_, cx| {
        dismissed.update(cx, |d, cx| {
            *d = true;
            cx.notify();
        })
    })
    .pt(px(2.))
    .pb(px(2.))
    .pl(px(4.))
    .pr(px(4.));
    let band = div()
        .flex()
        .items_center()
        .w_full()
        .bg(shade(|p| p.control_tint, hex(if is_dark() { 0x2C3540 } else { 0xEBF1F6 })))
        .pt(px(1.))
        .pl(px(10.))
        .pb(px(1.))
        .pr(px(8.))
        .child(div().flex_1().min_w_0().flex().items_center().justify_center().gap(px(12.)).px(px(12.)).child(text).child(reenable))
        .child(close);
    Some(div().w_full().flex_none().pt(px(5.)).pl(px(10.)).pr(px(10.)).child(band))
}
