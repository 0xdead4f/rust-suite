//! What differs between macOS, Linux and Windows: child processes, file replacement and removal,
//! private files, file names, and the Windows-only window and process settings.

use std::ffi::OsStr;
use std::fs::{self, File};
use std::io;
use std::path::Path;
use std::process::{Command, Stdio};

pub struct Os;

impl Os {
    pub const MAC: bool = cfg!(target_os = "macos");
    pub const WINDOWS: bool = cfg!(target_os = "windows");
}

/// A child with stdin null and, on Windows, no console window (CREATE_NO_WINDOW; OR it into any
/// `creation_flags` set later, which replace it).
pub fn command(program: impl AsRef<OsStr>) -> Command {
    let mut c = Command::new(program);
    c.stdin(Stdio::null());
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut c, windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    c
}

/// Flushes `tmp`, a finished file beside `target`, to disk and moves it over `target` in one step.
pub fn replace_file(tmp: impl AsRef<Path>, target: impl AsRef<Path>) -> io::Result<()> {
    retry(&IN_USE, || fs::OpenOptions::new().write(true).open(&tmp)?.sync_all())?;
    rename(tmp, target)
}

/// [`std::fs::rename`], retried for about a second while Windows reports the file in use; so are the
/// other file functions here.
pub fn rename(from: impl AsRef<Path>, to: impl AsRef<Path>) -> io::Result<()> {
    retry(&IN_USE, || fs::rename(&from, &to))
}

/// [`std::fs::remove_file`], retried.
pub fn remove_file(path: impl AsRef<Path>) -> io::Result<()> {
    retry(&IN_USE, || fs::remove_file(&path))
}

/// [`std::fs::remove_dir_all`], retried.
pub fn remove_dir_all(path: impl AsRef<Path>) -> io::Result<()> {
    retry(&IN_USE, || fs::remove_dir_all(&path))
}

/// Antivirus and indexers briefly hold new files on Windows: access denied and sharing violation.
const IN_USE: [i32; 2] = [5, 32];

/// On Windows, tries again for about a second while `f` fails with one of `errors`.
pub(crate) fn retry<T>(errors: &[i32], mut f: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let mut left = 10;
    loop {
        match f() {
            Err(e) if cfg!(windows) && left > 0 && e.raw_os_error().is_some_and(|c| errors.contains(&c)) => {
                left -= 1;
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            r => return r,
        }
    }
}

/// Creates `dir` and its parents when missing and sets it to 0700 on unix; on Windows it keeps the
/// ACL it inherits from the profile.
pub fn private_dir(dir: impl AsRef<Path>) -> io::Result<()> {
    let dir = dir.as_ref();
    let mut b = fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(dir)?;
    #[cfg(unix)]
    fs::set_permissions(dir, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    Ok(())
}

/// Creates or truncates `file` for writing, owner-only before the first byte: 0600 on unix; on
/// Windows a new file with one ACL entry, full control for the user (a failure there is logged, not
/// returned).
pub fn private_file(file: impl AsRef<Path>) -> io::Result<File> {
    let file = file.as_ref();
    // What others were granted on an old file goes with it.
    #[cfg(windows)]
    if let Err(e) = remove_file(file)
        && e.kind() != io::ErrorKind::NotFound
    {
        return Err(e);
    }
    let mut o = fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let f = o.open(file)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // An existing file keeps its mode on open.
        f.set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(windows)]
    match owner_only_command(file, &own_sid().unwrap_or_else(|| "S-1-3-4".into())).output() {
        Ok(out) if out.status.success() => {}
        Ok(out) => super::Debug::error(
            &format!("icacls could not restrict {}: {}{}", file.display(), String::from_utf8_lossy(&out.stdout).trim(), String::from_utf8_lossy(&out.stderr).trim()),
            None,
        ),
        Err(e) => super::Debug::error(&format!("icacls could not run for {}", file.display()), Some(&e)),
    }
    Ok(f)
}

/// The user this process runs as.
#[cfg(any(windows, test))]
fn own_sid() -> Option<String> {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
    let (mut sys, me) = (System::new(), Pid::from_u32(std::process::id()));
    sys.refresh_processes_specifics(ProcessesToUpdate::Some(&[me]), ProcessRefreshKind::new().with_user(UpdateKind::Always));
    Some(sys.process(me)?.user_id()?.to_string())
}

/// By SID, as user names fail for Microsoft and Entra ID accounts. Not OWNER RIGHTS (S-1-3-4) unless
/// the SID is unknown: the Administrators group owns what an elevated run makes.
#[cfg(any(windows, test))]
fn owner_only_command(file: &Path, sid: &str) -> Command {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let mut c = command(Path::new(&root).join("System32").join("icacls.exe"));
    c.arg(file).args(["/inheritance:r", "/grant:r", &format!("*{sid}:F")]);
    c
}

/// A file name or stem made safe on every OS: trailing dots and spaces (Windows drops them) go, a
/// Windows device name (con, nul, com1, lpt1, ...; `con.txt` too) gets `_` after its stem, and an
/// empty result is `_`. Other characters are the caller's to check.
pub fn guard_file_name(name: &str) -> String {
    let name = name.trim_end_matches(['.', ' ']);
    if name.is_empty() {
        return "_".into();
    }
    let (stem, rest) = name.split_at(name.find('.').unwrap_or(name.len()));
    let s = stem.trim_end().to_lowercase();
    let numbered = s.chars().count() == 4 && (s.starts_with("com") || s.starts_with("lpt")) && matches!(s.chars().last(), Some('0'..='9' | '¹' | '²' | '³'));
    if numbered || matches!(s.as_str(), "con" | "prn" | "aux" | "nul" | "conin$" | "conout$") { format!("{stem}_{rest}") } else { name.into() }
}

/// Whether two paths are equal, ignoring case on macOS and Windows, whose volumes do by default.
pub fn same_name(a: impl AsRef<Path>, b: impl AsRef<Path>) -> bool {
    let (a, b) = (a.as_ref(), b.as_ref());
    if cfg!(any(target_os = "macos", windows)) { Path::new(&a.to_string_lossy().to_lowercase()) == Path::new(&b.to_string_lossy().to_lowercase()) } else { a == b }
}

/// On Windows, the AppUserModelID the taskbar groups and pins this process's windows by; call it
/// before the first window opens. Elsewhere nothing.
pub fn set_app_user_model_id(id: &str) {
    #[cfg(windows)]
    {
        let wide: Vec<u16> = id.encode_utf16().chain([0]).collect();
        // SAFETY: a NUL-terminated UTF-16 string that outlives the call; the shell copies it.
        unsafe { windows_sys::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(wide.as_ptr()) };
    }
    #[cfg(not(windows))]
    let _ = id;
}

/// On Windows, draws the window's native caption dark or light. Elsewhere, or for a window with no
/// native handle (GPUI's test windows), nothing.
pub fn set_dark_caption(window: &impl raw_window_handle::HasWindowHandle, dark: bool) {
    #[cfg(windows)]
    if let Ok(handle) = window.window_handle()
        && let raw_window_handle::RawWindowHandle::Win32(w) = handle.as_raw()
    {
        use windows_sys::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
        let on = windows_sys::core::BOOL::from(dark);
        // SAFETY: a live window's handle, and a BOOL of the size given.
        unsafe { DwmSetWindowAttribute(w.hwnd.get() as _, DWMWA_USE_IMMERSIVE_DARK_MODE as u32, (&raw const on).cast(), size_of_val(&on) as u32) };
    }
    #[cfg(not(windows))]
    let _ = (window, dark);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("rustsuite-os-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[cfg(unix)]
    #[test]
    fn a_command_reads_nothing() {
        assert!(command("/bin/sh").args(["-c", "[ /dev/stdin -ef /dev/null ]"]).status().unwrap().success());
    }

    #[test]
    fn only_windows_sharing_errors_are_retried() {
        let mut tries = 0;
        let r = retry(&IN_USE, || {
            tries += 1;
            if tries < 3 { Err(io::Error::from_raw_os_error(32)) } else { Ok(()) }
        });
        assert_eq!((r.is_ok(), tries), if cfg!(windows) { (true, 3) } else { (false, 1) });
        tries = 0;
        let r: io::Result<()> = retry(&IN_USE, || {
            tries += 1;
            Err(io::Error::from_raw_os_error(5))
        });
        assert_eq!((r.is_err(), tries), (true, if cfg!(windows) { 11 } else { 1 }));
        tries = 0;
        let r: io::Result<()> = retry(&IN_USE, || {
            tries += 1;
            Err(io::Error::from(io::ErrorKind::NotFound))
        });
        assert_eq!((r.is_err(), tries), (true, 1));
    }

    #[test]
    fn replace_and_remove() {
        let dir = temp("replace");
        let (tmp, target) = (dir.join("a.tmp"), dir.join("a"));
        fs::write(&target, "old").unwrap();
        fs::write(&tmp, "new").unwrap();
        replace_file(&tmp, &target).unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), "new");
        assert!(!tmp.exists());
        assert_eq!(replace_file(&tmp, &target).unwrap_err().kind(), io::ErrorKind::NotFound);
        remove_file(&target).unwrap();
        assert!(!target.exists());
        rename(&dir, dir.with_extension("moved")).unwrap();
        remove_dir_all(dir.with_extension("moved")).unwrap();
        assert!(!dir.with_extension("moved").exists());
    }

    #[test]
    fn private_files_and_folders() {
        let dir = temp("private");
        let file = dir.join("secret");
        fs::write(&file, "a longer old text").unwrap();
        io::Write::write_all(&mut private_file(&file).unwrap(), b"new").unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "new");
        private_dir(&dir).unwrap();
        private_dir(dir.join("a/b")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&file), 0o600);
            assert_eq!((mode(&dir), mode(&dir.join("a")), mode(&dir.join("a/b"))), (0o700, 0o700, 0o700));
        }
        #[cfg(windows)]
        {
            // One explicit entry; nothing inherited ("(I)") is left.
            let out = Command::new("icacls").arg(&file).output().unwrap();
            let text = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success() && !text.contains("(I)") && text.contains("(F)"), "{text}");
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_acl_names_the_user_by_sid() {
        let sid = own_sid().expect("this process has a user");
        assert!(if cfg!(windows) { sid.starts_with("S-1-") } else { sid.parse::<u32>().is_ok() }, "{sid}");
        let c = owner_only_command(Path::new("ca.p12"), "S-1-5-21-7");
        assert!(Path::new(c.get_program()).ends_with("System32/icacls.exe"));
        assert_eq!(c.get_args().collect::<Vec<_>>(), ["ca.p12", "/inheritance:r", "/grant:r", "*S-1-5-21-7:F"]);
    }

    #[test]
    fn file_names_safe_on_every_os() {
        for (name, safe) in [
            ("con", "con_"),
            ("CON.txt", "CON_.txt"),
            ("nul.tar.gz", "nul_.tar.gz"),
            ("aux .json", "aux _.json"),
            ("com1", "com1_"),
            ("LPT9.json", "LPT9_.json"),
            ("com0", "com0_"),
            ("lpt¹", "lpt¹_"),
            ("conin$", "conin$_"),
            ("name.", "name"),
            ("name . . ", "name"),
            ("...", "_"),
            ("", "_"),
            ("com10", "com10"),
            ("console", "console"),
            ("icon.png", "icon.png"),
            ("con-theme", "con-theme"),
            (".hidden", ".hidden"),
        ] {
            assert_eq!(guard_file_name(name), safe, "{name:?}");
        }
    }

    #[test]
    fn same_name_ignores_case_where_volumes_do() {
        assert!(same_name("Demo.rsp", "Demo.rsp"));
        assert!(!same_name("demo.rsp", "other.rsp"));
        assert_eq!(same_name("/p/Demo.rsp", "/p/demo.RSP"), cfg!(any(target_os = "macos", windows)));
    }

    struct NoHandle;
    impl raw_window_handle::HasWindowHandle for NoHandle {
        fn window_handle(&self) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
            Err(raw_window_handle::HandleError::NotSupported)
        }
    }

    #[test]
    fn process_and_window_settings_never_fail() {
        set_dark_caption(&NoHandle, true);
        set_app_user_model_id("RustSuite.Test");
        #[cfg(windows)]
        {
            let mut id = std::ptr::null_mut();
            // SAFETY: the shell writes a string it allocated; the test leaks it.
            unsafe { windows_sys::Win32::UI::Shell::GetCurrentProcessExplicitAppUserModelID(&mut id) };
            // SAFETY: NUL-terminated, from the call above.
            assert_eq!(unsafe { String::from_utf16_lossy(std::slice::from_raw_parts(id, (0..).take_while(|&i| *id.add(i) != 0).count())) }, "RustSuite.Test");
        }
    }
}
