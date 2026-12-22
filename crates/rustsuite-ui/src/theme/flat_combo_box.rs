//! A flat chooser built on gpui-component's `Select`.

use gpui_kit::component::IndexPath;
use gpui_kit::component::select::{Select, SelectDelegate, SelectItem, SelectState};
use gpui_kit::*;

use crate::theme::{RADIUS, palette};
use crate::ui;

/// Shown with a leading capital; the value stays as handed in, so code can compare against it.
#[derive(Clone, Debug, PartialEq)]
pub struct ComboItem {
    value: SharedString,
    title: SharedString,
}

impl ComboItem {
    pub fn new(value: impl Into<SharedString>) -> Self {
        let value = value.into();
        let title = rustsuite_core::ui::sentence(&value).into();
        ComboItem { value, title }
    }
}

impl SelectItem for ComboItem {
    type Value = SharedString;

    fn title(&self) -> SharedString {
        self.title.clone()
    }

    fn value(&self) -> &SharedString {
        &self.value
    }
}

/// `SelectEvent::Confirm(Some(value))` is the change.
pub type ComboState = SelectState<Vec<ComboItem>>;

/// The most rows the popup shows before it scrolls.
pub const MAX_ROWS: usize = 14;

pub fn combo_state<S: Into<SharedString>>(items: impl IntoIterator<Item = S>, selected: Option<usize>, window: &mut Window, cx: &mut Context<ComboState>) -> ComboState {
    let items: Vec<ComboItem> = items.into_iter().map(ComboItem::new).collect();
    SelectState::new(items, selected.map(IndexPath::new), window, cx)
}

/// Wide enough for the widest of `items`: the open list is as wide as the closed box.
pub fn combo_width(items: &[&str], cx: &App) -> f32 {
    items.iter().map(|t| ui::text_width(&ui::sentence(t), ui::font_size(), false, cx)).fold(0.0, f32::max) + 36.0
}

pub fn combo<D: SelectDelegate>(state: &Entity<SelectState<D>>) -> Select<D> {
    let p = palette();
    Select::new(state).menu_max_h(px(MAX_ROWS as f32 * (ui::font_height() + 6.0))).h(px(ui::tall(22.0))).bg(p.field_bg).rounded(px(RADIUS)).text_size(px(ui::font_size()))
}
