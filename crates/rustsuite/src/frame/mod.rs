//! The main window. [`open`] it after `rustsuite_ui::init` and `project::init`.

pub mod command_palette;
pub mod help;
pub mod hotkeys;
pub mod menus;
pub mod status_bar;
pub mod suite_frame;
pub mod title_bar;
pub mod tool_row;

pub use suite_frame::{InnerTabs, ProxyServerFn, SuiteFrame, install_shell, open};
