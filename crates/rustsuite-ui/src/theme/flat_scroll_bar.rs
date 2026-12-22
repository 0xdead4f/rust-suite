//! A thin scrollbar, installed on gpui-base's theme, which paints every scrollbar of the
//! application.

use gpui_kit::base::{ScrollbarStyles, ScrollbarTheme};
use gpui_kit::*;

use crate::theme::palette;

pub const WIDTH: f32 = 10.0;
/// How far the thumb stands inside the track.
pub const INSET: f32 = 2.0;
/// The thumb's corner diameter.
pub const ARC: f32 = 6.0;
pub const MIN_THUMB: f32 = 28.0;

pub fn install(cx: &mut App) {
    let p = palette();
    let base = gpui_kit::base::Theme::global_mut(cx);
    let (mode, motion) = (base.scrollbar.mode(), base.scrollbar.motion());
    let thumb = WIDTH - INSET * 2.0;
    let styles = ScrollbarStyles::default()
        .track(|s| s.bg(p.bg).width(px(WIDTH)))
        .track_hover(|s| s.bg(p.bg).width(px(WIDTH)))
        .track_active(|s| s.bg(p.bg).width(px(WIDTH)))
        .thumb(|s| s.bg(p.scroll_thumb).width(px(thumb)).inset(px(INSET)).radius(px(ARC / 2.0)).min_length(px(MIN_THUMB)))
        .thumb_hover(|s| s.bg(p.scroll_thumb_hover).width(px(thumb)).inset(px(INSET)).radius(px(ARC / 2.0)).min_length(px(MIN_THUMB)))
        .thumb_active(|s| s.bg(p.scroll_thumb_hover).width(px(thumb)).inset(px(INSET)).radius(px(ARC / 2.0)).min_length(px(MIN_THUMB)));
    base.scrollbar = ScrollbarTheme::new().with_mode(mode).with_motion(motion).with_styles(styles);
}
