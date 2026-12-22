//! The first-use browser download: pinned, verified and unpacked safely.

use rustsuite_core::core::Os;
use rustsuite_core::proxy::{BrowserInstaller, EmbeddedBrowser};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

fn temp_dir(prefix: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("{prefix}{}", rand::random::<u64>()));
    fs::create_dir_all(&d).unwrap();
    d
}

fn zip(dir: &Path, name: &str, entries: &[(&str, &[u8])]) -> PathBuf {
    let z = dir.join(name);
    let mut out = zip::ZipWriter::new(fs::File::create(&z).unwrap());
    for (n, data) in entries {
        out.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
        out.write_all(data).unwrap();
    }
    out.finish().unwrap();
    z
}

fn is_executable(p: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(p).is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        p.is_file()
    }
}

#[test]
fn a_browser_that_gives_up_as_it_starts_is_explained() {
    assert!(EmbeddedBrowser::start_failure(0, Some("anything")).is_none(), "a clean exit is no failure");
    let sandbox = EmbeddedBrowser::start_failure(134, Some("[1:1:FATAL:zygote_host_impl_linux.cc:144] No usable sandbox! If you are running on Ubuntu 23.10+\n#0 0x1 base::debug"));
    assert!(sandbox.as_deref().is_some_and(|s| s.contains("without a sandbox") && s.contains("Settings > Tools > Browser")), "a refused sandbox points at the setting");
    let other = EmbeddedBrowser::start_failure(1, Some("\n#0 trace\nerror while loading shared libraries: libnss3.so\n"));
    assert!(other.as_deref().is_some_and(|s| s.contains("exit code 1") && s.contains("libnss3.so")), "any other end quotes its first line");
    assert!(EmbeddedBrowser::start_failure(2, None).is_some(), "silence is still reported");
}

#[test]
fn the_pinned_build_is_the_one_tools_versions_names() {
    let v = fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/versions")).unwrap();
    let has = |line: String, what: &str| assert!(v.contains(&line), "{what}");
    has(format!("CHROMIUM_REVISION={}", BrowserInstaller::REVISION), "revision");
    has(format!("CHROMIUM_CHROME_SHA256={}", BrowserInstaller::CHROME_SHA256), "browser checksum");
    has(format!("CHROMIUM_REVISION_MAC_ARM={}", BrowserInstaller::MAC_REVISION), "mac revision");
    has(format!("CHROMIUM_CHROME_SHA256_MAC_ARM={}", BrowserInstaller::MAC_CHROME_SHA256), "mac browser checksum");
    has(format!("CHROMIUM_REVISION_WINDOWS={}", BrowserInstaller::WIN_REVISION), "windows revision");
    has(format!("CHROMIUM_CHROME_SHA256_WINDOWS={}", BrowserInstaller::WIN_CHROME_SHA256), "windows browser checksum");
}

#[test]
fn a_download_that_does_not_match_its_checksum_is_refused() {
    let dir = temp_dir("otbi");
    let f = dir.join("f");
    fs::write(&f, "abc").unwrap();
    assert!(BrowserInstaller::verify(&f, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad").is_ok(), "the right sum passes");
    assert!(BrowserInstaller::verify(&f, "00ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015").is_err(), "a wrong sum does not");
}

#[test]
fn programs_come_out_runnable_and_nothing_lands_outside_the_folder() {
    let dir = temp_dir("otbi");
    let elf: &[u8] = &[0x7F, b'E', b'L', b'F', 1, 2, 3];
    let good = zip(&dir, "good.zip", &[("app/chrome", elf), ("app/run.sh", b"#!/bin/sh\n"), ("app/data.pak", b"data")]);
    let out = dir.join("out");
    assert!(BrowserInstaller::unzip(&good, &out, &|| false).is_ok(), "unpacks");
    // On a Mac the archive's own file modes are kept.
    if !Os::MAC {
        assert!(is_executable(&out.join("app/chrome")), "the program runs");
        assert!(is_executable(&out.join("app/run.sh")), "the script runs");
    }
    // Windows has no runnable mark: every file there counts as runnable.
    if !Os::WINDOWS {
        assert!(!is_executable(&out.join("app/data.pak")), "data is left as data");
    }
    let bad = zip(&dir, "bad.zip", &[("../escaped", b"x")]);
    assert!(BrowserInstaller::unzip(&bad, &dir.join("out2"), &|| false).is_err(), "a path outside is refused");
    assert!(!dir.join("escaped").exists(), "and nothing was written there");
    assert!(BrowserInstaller::unzip(&good, &dir.join("out3"), &|| true).is_err(), "cancelling stops it");
}

#[cfg(target_os = "macos")]
#[test]
fn a_macos_app_bundle_keeps_its_links_and_modes() {
    use std::os::unix::fs::PermissionsExt;
    let dir = temp_dir("otbi");
    let app = dir.join("src/A.app/Contents");
    fs::create_dir_all(app.join("Versions/1")).unwrap();
    fs::write(app.join("Versions/1/run"), "#!/bin/sh\n").unwrap();
    fs::set_permissions(app.join("Versions/1/run"), fs::Permissions::from_mode(0o755)).unwrap();
    std::os::unix::fs::symlink("1", app.join("Versions/Current")).unwrap();
    let z = dir.join("a.zip");
    std::process::Command::new("/usr/bin/zip").args(["-qry"]).arg(&z).arg("A.app").current_dir(dir.join("src")).status().unwrap();
    let out = dir.join("out");
    assert!(BrowserInstaller::unzip(&z, &out, &|| false).is_ok(), "unpacks");
    assert!(out.join("A.app/Contents/Versions/Current").is_symlink(), "the link is a link");
    assert!(is_executable(&out.join("A.app/Contents/Versions/Current/run")), "the program runs through it");
}
