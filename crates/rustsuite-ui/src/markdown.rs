//! Text of the agent and of findings, drawn as Markdown, and the button that copies one.

use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::text::{TextView, TextViewState};
use gpui_kit::*;
use rustsuite_core::agent::mcp_client::written_out;

use crate::glyphs::{self, IconButton};
use crate::theme::palette;
use crate::ui::{self, OptionDialog};

/// How long a button shows that it has copied.
const COPIED: Duration = Duration::from_millis(1500);

/// The text may repeat what a hostile page said: it fetches no picture, and a link is followed only once the user has seen where to.
pub fn markdown(view: &Entity<TextViewState>) -> TextView {
    TextView::new(view)
        .selectable(true)
        .image_source(|_| Arc::new(Image::empty()).into())
        .code_block_actions(|code, window, cx| {
            let code = code.code();
            // What the button keeps is not kept apart by block.
            copy_button((ElementId::from("agent-copy"), code.clone()), "Copy", move || code.to_string(), window, cx)
        })
        .on_link_click(|url, _, window, cx| {
            if !["https://", "http://"].iter().any(|scheme| url.starts_with(scheme)) {
                return;
            }
            let (shown, url) = (SharedString::from(written_out(url)), url.clone());
            OptionDialog::new("Open this address in the browser?").buttons(&["Cancel", "Open"]).show(
                window,
                cx,
                move |_, _| ui::text(shown.clone()).into_any_element(),
                move |answer, _, cx| {
                    if answer == Some(1) {
                        cx.open_url(&url);
                    }
                },
            );
        })
}

/// A button that copies what `text` gives once it is clicked, and shows for a while that it did.
pub fn copy_button(id: impl Into<ElementId>, tip: &'static str, text: impl Fn() -> String + 'static, window: &mut Window, cx: &mut App) -> IconButton {
    let id = id.into();
    let copied = window.use_keyed_state((id.clone(), "copied"), cx, |_, _| None::<Task<()>>);
    let (tip, glyph) = if copied.read(cx).is_some() { ("Copied", glyphs::tick(14., palette().ok)) } else { (tip, glyphs::copy(14., palette().icon)) };
    let copy = move |_: &mut Window, cx: &mut App| {
        cx.write_to_clipboard(ClipboardItem::new_string(text()));
        copied.update(cx, |shown, cx| {
            *shown = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(COPIED).await;
                this.update(cx, |shown, cx| {
                    *shown = None;
                    cx.notify();
                })
                .ok();
            }));
            cx.notify();
        });
    };
    glyphs::button(id, glyph, tip, copy).role(Role::Button).aria_label(tip)
}
