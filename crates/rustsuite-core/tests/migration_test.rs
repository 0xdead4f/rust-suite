use rustsuite_core::core::Migration;

#[test]
fn the_settings_folder_moves_once_and_is_never_overwritten() {
    let dir = std::env::temp_dir().join(format!("otmig-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (from, to) = (dir.join("old"), dir.join("new"));
    std::fs::create_dir_all(from.join("logs")).unwrap();
    std::fs::write(from.join("ca.pem"), "certificate").unwrap();
    assert!(Migration::move_folder(&from, &to).unwrap(), "moved");
    assert_eq!(std::fs::read_to_string(to.join("ca.pem")).unwrap(), "certificate", "contents kept");
    assert!(!from.exists(), "old folder gone");
    std::fs::create_dir_all(&from).unwrap();
    std::fs::write(from.join("ca.pem"), "older").unwrap();
    assert!(!Migration::move_folder(&from, &to).unwrap(), "not moved over existing data");
    assert_eq!(std::fs::read_to_string(to.join("ca.pem")).unwrap(), "certificate", "new data untouched");
    assert!(!Migration::move_folder(&dir.join("absent"), &dir.join("x")).unwrap(), "nothing to move");
    let _ = std::fs::remove_dir_all(&dir);
}
