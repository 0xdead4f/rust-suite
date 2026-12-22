//! The Linux menu entry: it names the windows' app id, and install-desktop.sh writes it on Linux only.

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

#[test]
fn the_desktop_entry_names_the_app_id_and_icon() {
    let entry = std::fs::read_to_string(format!("{ROOT}/icon/rustsuite.desktop")).unwrap();
    for line in ["StartupWMClass=rustsuite", "Icon=rustsuite"] {
        assert!(entry.lines().any(|l| l == line), "{line}");
    }
}

#[cfg(unix)]
#[test]
fn install_desktop_quotes_the_program_and_runs_on_linux_only() {
    use std::path::Path;
    let tmp = std::env::temp_dir().join(format!("rustsuite-install-desktop-{}", std::process::id()));
    // A checkout whose path needs quoting in the entry.
    let checkout = tmp.join("a b$c");
    std::fs::create_dir_all(&checkout).unwrap();
    for f in ["install-desktop.sh", "icon", "crates"] {
        std::os::unix::fs::symlink(Path::new(ROOT).join(f), checkout.join(f)).unwrap();
    }
    let home = tmp.join("home");
    let out = std::process::Command::new("bash").arg(checkout.join("install-desktop.sh")).env("HOME", &home).output().unwrap();
    let entry = std::fs::read_to_string(home.join(".local/share/applications/rustsuite.desktop"));
    if cfg!(target_os = "linux") {
        assert!(out.status.success(), "{out:?}");
        let exec = format!(r#"Exec="{}/a b\\$c/target/release/rustsuite" %f"#, tmp.display());
        assert!(entry.unwrap().lines().any(|l| l == exec), "{exec}");
    } else {
        assert!(!out.status.success() && entry.is_err() && !home.exists(), "{out:?}");
    }
    std::fs::remove_dir_all(&tmp).unwrap();
}
