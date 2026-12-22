use rustsuite_core::core::{Launch, Settings};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> TempDir {
        static N: AtomicUsize = AtomicUsize::new(0);
        let d = std::env::temp_dir().join(format!("{tag}{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        std::fs::create_dir_all(&d).unwrap();
        TempDir(d)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn temporary_files_go_to_the_chosen_folder_or_stay_put_if_it_cannot_be_used() {
    let s = Settings::in_memory();
    let before = Launch::temp_dir().to_string_lossy().into_owned();
    let made = TempDir::new("ot-temp");
    let dir = made.0.join("made-on-demand");
    s.set(Launch::TEMP_DIR, &dir.to_string_lossy());
    assert_eq!(Launch::apply_temp_dir(&s), before, "default mode ignores the folder");
    s.set(Launch::TEMP_MODE, "custom");
    assert!(Launch::apply_temp_dir(&s) == dir.to_string_lossy() && dir.is_dir(), "custom folder, created");
    Launch::set_temp_dir(Some(PathBuf::from(&before)));
    let other = TempDir::new("ot-temp");
    let blocker = other.0.join("a-file");
    std::fs::write(&blocker, "x").unwrap();
    s.set(Launch::TEMP_DIR, &blocker.join("x").to_string_lossy());
    assert_eq!(Launch::apply_temp_dir(&s), before, "an unusable folder leaves the default");
    Launch::set_temp_dir(Some(PathBuf::from(&before)));
    s.remove(Launch::TEMP_DIR);
    s.remove(Launch::TEMP_MODE);
}
