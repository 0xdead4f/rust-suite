//! The shared UI layer: theme, helpers, icons and the small widgets every tool builds on.

pub mod about_dialog;
pub mod alerts_panel;
pub mod app_icon;
pub mod assets;
pub mod bridge;
pub mod browser_fetch;
pub mod client_frame;
pub mod current_line;
pub mod empty_state;
pub mod file_chooser;
pub mod glyphs;
pub mod hex_view;
pub mod layout_icons;
pub mod library_dialog;
pub mod line_gutter;
pub mod markdown;
pub mod message_editor;
pub mod message_pair;
pub mod notice_dialog;
pub mod options_page;
pub mod out_of_scope_banner;
pub mod page_view;
pub mod resource_pool_panel;
pub mod row_tree;
pub mod scope_editor;
pub mod search_window;
pub mod sections;
pub mod settings;
pub mod settings_dialog;
pub mod shell;
pub mod side_dock;
pub mod side_panel;
pub mod site_icons;
pub mod small_switch;
pub mod split_button;
pub mod tab_strip;
pub mod table_layout_menu;
#[cfg(feature = "test-support")]
pub mod testing;
pub mod theme;
pub mod tool;
pub mod tool_icons;
pub mod tool_intro;
pub mod ui;
pub mod vertical_tab;
pub mod windows;

pub use assets::Assets;
pub use rustsuite_core::ui::{NumberSorter, RowSelection, UiScale};
pub use theme::{Palette, apply, palette};
pub use tool::{Menu, Tab, ToolUi};

/// Call once, before any window opens.
pub fn init(cx: &mut gpui_kit::App) {
    client_frame::init(cx);
    theme::init(cx);
    ui::init(cx);
    page_view::init(cx);
    bridge::init(cx);
}
