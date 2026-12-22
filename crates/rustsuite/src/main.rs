// A Windows release build starts with no console window; a debug build keeps one for diagnostics.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use rustsuite_core::core::os;
use rustsuite_core::ui::Main;

fn main() {
    os::set_app_user_model_id("RustSuite.RustSuite");
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    Main::before_ui(&args);
    rustsuite::app::run();
}
