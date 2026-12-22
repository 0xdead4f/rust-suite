//! The message-box marks: a filled circle in the colour of the message kind, with a glyph.

use gpui_kit::*;

use crate::glyphs::Glyph;
use crate::theme::{hex, palette};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogKind {
    Info,
    Question,
    Warning,
    Error,
}

pub const SIZE: f32 = 36.0;

pub fn dialog_icon(kind: DialogKind) -> Glyph {
    let fill = match kind {
        DialogKind::Info | DialogKind::Question => palette().accent,
        DialogKind::Warning => hex(0xE08A1E),
        DialogKind::Error => hex(0xD33C3C),
    };
    let glyph = match kind {
        DialogKind::Info => "i",
        DialogKind::Question => "?",
        DialogKind::Warning | DialogKind::Error => "!",
    };
    Glyph::new("dialog-disc", SIZE, SIZE, fill, |g| {
        g.ellipse(0.0, 0.0, SIZE, SIZE, true);
    })
    .text(glyph, 20.0, true, white())
}
