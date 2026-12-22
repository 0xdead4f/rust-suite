//! A split whose divider is a single hairline that can be dragged from a few pixels either side.

use gpui_kit::base::{ResizablePanelGroup, ResizableState, h_resizable, resizable_panel, v_resizable};
use gpui_kit::*;

use crate::theme::palette;

pub fn install(cx: &mut App) {
    let border = palette().border;
    let base = gpui_kit::base::Theme::global_mut(cx);
    base.resizable.handle = Some(border);
    base.resizable.active_handle = Some(border);
}

/// Where a divider stands. The owner of a split keeps it: gpui drops what an element keeps for
/// itself as soon as its tab is not drawn.
pub fn divider(cx: &mut App) -> Entity<ResizableState> {
    cx.new(|_| ResizableState::default())
}

/// `weight` is the first pane's share, held as the window resizes until the divider is dragged.
pub fn split(divider: &Entity<ResizableState>, axis: Axis, weight: f32, first: impl IntoElement, second: impl IntoElement) -> ResizablePanelGroup {
    let w = weight.clamp(0.0, 1.0);
    let id = ("split", divider.entity_id());
    let group = if axis == Axis::Horizontal { h_resizable(id) } else { v_resizable(id) }.with_state(divider);
    group.child(resizable_panel().size(px(1000.0 * w)).child(first)).child(resizable_panel().size(px(1000.0 * (1.0 - w))).child(second))
}
