//! What `main` does before the first window, and the signals that end the app.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::Once;
use std::time::Duration;

use rustsuite_core::ui::Main;

/// A scratch HOME for the whole run: the data folder is never the user's.
fn home() -> PathBuf {
    static ONCE: Once = Once::new();
    let home = std::env::temp_dir().join(format!("rustsuite-startup-test-{}", std::process::id()));
    ONCE.call_once(|| {
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).expect("make the home");
        // SAFETY: every test calls this first, so no other thread reads the environment yet.
        unsafe { std::env::set_var("HOME", &home) };
    });
    home
}

#[test]
fn the_data_folder_is_made_private_at_every_start() {
    let data = home().join(".rustsuite");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o755)).unwrap();
    Main::before_ui(&[]);
    assert_eq!(std::fs::metadata(&data).unwrap().permissions().mode() & 0o777, 0o700);
}

#[test]
fn a_termination_signal_asks_the_app_to_quit() {
    home();
    let (tx, rx) = std::sync::mpsc::channel();
    Main::on_quit_signal(move || tx.send(()).unwrap());
    // SAFETY: a plain call; the handler is in place once `on_quit_signal` has returned.
    unsafe { libc::kill(libc::getpid(), libc::SIGTERM) };
    rx.recv_timeout(Duration::from_secs(10)).expect("quit was asked for");
}
