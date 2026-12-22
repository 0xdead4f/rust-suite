//! The project dialogs and flows.

pub mod exit_prompt;
pub mod project_size_dialog;
pub mod project_startup_dialog;
pub mod restart;
pub mod startup;
pub mod state_io;
pub mod suite_frame;

use gpui_kit::App;

pub use project_startup_dialog::{Mode, StartupChoice};
pub use state_io::{import_dialog, restore_dialog, save_dialog};
pub use suite_frame::{confirm_exit, exit_now, project_label, rename_project, save_project_copy, saved_status, set_status, set_status_sink, start_autosave, window_title};

/// Call it once, after `rustsuite_ui::init` and before the first window opens.
pub fn init(cx: &mut App) {
    exit_prompt::init(cx);
    state_io::install_backup_progress();
}
