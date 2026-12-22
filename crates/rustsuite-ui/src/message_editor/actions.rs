//! The message actions that need the UI: the clipboard, and a request or response in the browser.

use std::sync::Arc;

use gpui_kit::*;

use rustsuite_core::core::{HttpMessage, HttpService};
use rustsuite_core::ui::MessageActions;

use crate::ui::{self, DialogKind, OptionDialog};

/// Given the response's real URL and its bytes, the sentinel URL it is served at.
pub type StageShow = Arc<dyn Fn(Option<&str>, Vec<u8>) -> String + Send + Sync>;

/// How "Open response in browser" reaches the proxy; the proxy tool's UI installs it. Without it no
/// listener counts as running.
#[derive(Clone)]
pub struct ResponseStager {
    /// The port of the first listener running.
    pub running_port: Arc<dyn Fn() -> Option<i32> + Send + Sync>,
    pub stage_show: StageShow,
}

impl Global for ResponseStager {}

pub fn clip(s: &str, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(s.to_string()));
}

/// Stages the response under its real address and shows the sentinel URL to paste into a proxied
/// browser.
pub fn open_response_in_browser(svc: Option<&HttpService>, request: Option<&HttpMessage>, response: Option<&HttpMessage>, window: &mut Window, cx: &mut App) {
    let Some(response) = response else { return };
    let Some(stager) = cx.try_global::<ResponseStager>().filter(|s| (s.running_port)().is_some()).cloned() else {
        ui::message_dialog(window, cx, DialogKind::Info, MessageActions::NO_LISTENER_TITLE, MessageActions::NO_LISTENER_TEXT);
        return;
    };
    let real = MessageActions::response_real_url(svc, request);
    let sentinel = (stager.stage_show)(real.as_deref(), response.raw().to_vec());
    show_sentinel_dialog(sentinel, window, cx);
}

fn show_sentinel_dialog(sentinel: String, window: &mut Window, cx: &mut App) {
    let text = MessageActions::SHOW_RESPONSE_TEXT.trim_start_matches("<html>").trim_end_matches("</html>").to_string();
    let field = cx.new(|cx| ui::field_state(&sentinel, window, cx));
    OptionDialog::new(MessageActions::SHOW_RESPONSE_TITLE).width(ui::em(460.0)).buttons(&["Copy", "Close"]).primary(0).show(
        window,
        cx,
        move |_, _| div().flex().flex_col().gap(px(10.)).child(text.clone()).child(ui::field(&field).readonly(true)).into_any_element(),
        move |answer, _, cx| {
            if answer == Some(0) {
                clip(&sentinel, cx);
            }
        },
    );
}

/// Anything but a GET is refused with an explanation.
pub fn open_request_in_browser(svc: Option<&HttpService>, req: Option<&HttpMessage>, window: &mut Window, cx: &mut App) {
    match MessageActions::request_in_browser(svc, req) {
        Ok(Some(url)) => cx.open_url(&url),
        Ok(None) => {}
        Err(text) => ui::message_dialog(window, cx, DialogKind::Info, MessageActions::REQUEST_IN_BROWSER_TITLE, text),
    }
}
