use rustsuite_core::core::Settings;
use rustsuite_core::ui::AutoBackup;
use std::path::Path;

#[test]
fn a_backup_is_due_only_for_a_disk_project_when_switched_on_after_the_interval() {
    let s = Settings::in_memory();
    let minute = 60_000i64;
    struct Restore<'a>(&'a Settings);
    impl Drop for Restore<'_> {
        fn drop(&mut self) {
            self.0.remove(AutoBackup::AUTO);
            self.0.remove(AutoBackup::MINUTES);
        }
    }
    let _restore = Restore(&s);
    assert!(!AutoBackup::due(&s, true, 0, 100 * minute), "off by default");
    s.set_bool(AutoBackup::AUTO, true);
    s.set_int(AutoBackup::MINUTES, 10);
    assert!(!AutoBackup::due(&s, false, 0, 100 * minute), "a temporary project has nothing to back up");
    assert!(!AutoBackup::due(&s, true, 0, 9 * minute), "not yet");
    assert!(AutoBackup::due(&s, true, 0, 10 * minute), "after the interval");
    s.set_int(AutoBackup::MINUTES, 0);
    assert!(!AutoBackup::due(&s, true, 0, minute / 2) && AutoBackup::due(&s, true, 0, minute), "never more often than each minute");
}

#[test]
fn the_backup_sits_beside_the_project_with_bak_added() {
    let f = AutoBackup::file_for(Path::new("/work/acme.rsuite"));
    assert_eq!(f, Path::new("/work/acme.rsuite.bak"), "{}", f.display());
}
