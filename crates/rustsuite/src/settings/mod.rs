//! The Settings window and its built-in pages.

pub mod hotkeys_page;
pub mod interface_pages;
pub mod network_pages;
pub mod project_extras;
pub mod project_pages;
pub mod settings_dialog;
pub mod suite_pages;
pub mod tool_pages;

pub use settings_dialog::{SettingsDialog, install};
