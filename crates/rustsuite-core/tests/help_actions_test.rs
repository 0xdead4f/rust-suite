use rustsuite_core::core::{Settings, SuiteContext, ToolModule, VERSION};
use rustsuite_core::ui::{HelpActions, Main, SystemFacts};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

fn temp() -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let d = std::env::temp_dir().join(format!("ot-help-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn diagnostics_name_the_build_the_runtime_and_the_memory_and_nothing_about_the_user() {
    let facts = SystemFacts::current(true, None, false);
    let d = HelpActions::diagnostics(&facts);
    assert!(d.starts_with(&format!("RustSuite {}", Main::VERSION)), "build first: {d}");
    assert_eq!(Main::VERSION, VERSION);
    assert!(d.contains(&format!("Rust: {}\n", facts.rust)), "rust");
    assert!(d.contains(&format!("\nMemory: {} MB used, {} MB limit\n", facts.used_mb, facts.limit_mb)), "memory: {d}");
    assert!(!d.contains("Darwin"), "macOS by its name, as its version is macOS's: {d}");
    let user = std::env::var("USER").or_else(|_| std::env::var("USERNAME")).unwrap_or_default();
    assert!(user.is_empty() || !d.contains(&format!("{user}@")), "no account");
    // No screen line when headless.
    let keys: Vec<&str> = d.lines().map(|l| l.split(':').next().unwrap_or("")).collect();
    assert_eq!(
        keys,
        [&format!("RustSuite {VERSION}") as &str, "Rust", "Runtime", "Operating system", "Processors", "Memory", "Headless", "Display scale", "Temporary files", "Browser"]
    );
    let shown = HelpActions::diagnostics(&SystemFacts { headless: false, screen: Some((1920, 1080)), ..facts });
    assert!(shown.contains("Headless: false\nScreen: 1920 x 1080\nDisplay scale: "), "{shown}");
}

#[test]
fn the_browser_check_fails_what_is_missing_and_passes_what_is_there() {
    let none = HelpActions::browser_health(None, false, false);
    assert_eq!(none.len(), 4, "four checks");
    for c in &none {
        assert!(!c.ok, "{}", c.name);
    }
    let dir = temp();
    let bin = dir.join("browser");
    std::fs::write(&bin, "#!/bin/sh\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let all = HelpActions::browser_health(Some(&bin.to_string_lossy()), true, true);
    for c in &all {
        assert!(c.ok, "{}", c.name);
    }
    // Windows has no runnable mark to take away: any file there counts as runnable.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(!HelpActions::browser_health(Some(&bin.to_string_lossy()), true, true)[1].ok, "found but not runnable");
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_wipe_is_confirmed_by_typing_the_word() {
    assert!(HelpActions::clean_confirmed(Some("  CLEAN \n")));
    assert!(!HelpActions::clean_confirmed(Some("clean")));
    assert!(!HelpActions::clean_confirmed(None));
    assert!(HelpActions::clean_confirmed(Some("\u{1}CLEAN\u{1F}")), "Java's trim takes control characters too");
    assert!(!HelpActions::clean_confirmed(Some("\u{A0}CLEAN")), "and no other space");
    let prompt = HelpActions::clean_prompt(std::path::Path::new("/home/u/.rustsuite"));
    assert_eq!(
        prompt,
        "This removes RustSuite's data from this computer and closes the application:\n\n  - all user settings\n  - \
         the CA certificate and its key (browsers that trust it will require the new certificate)\n  - the \
         AI Agent's keys, MCP servers and skills\n  - the configuration library and saved items in /home/u/.rustsuite\n\nProject files saved elsewhere are not \
         affected. This cannot be undone.\n\nType CLEAN to confirm."
    );
}

/// Every setting in the store goes, not only those this session has read or written.
#[test]
fn cleaning_from_the_computer_removes_every_setting_and_the_folder() {
    let other = Settings::in_memory();
    other.set("help.test.unseen", "x"); // never read by the session's settings
    let ctx = SuiteContext::new();
    ctx.settings().set("help.test.seen", "y");
    let home = temp();
    std::fs::create_dir_all(home.join("ca")).unwrap();
    std::fs::write(home.join("ca/key"), "k").unwrap();
    let keep = temp();
    struct Tool(PathBuf, AtomicUsize);
    impl ToolModule for Tool {
        fn name(&self) -> String {
            "tool".into()
        }
        fn shutdown(&self) {
            self.1.fetch_add(usize::from(self.0.exists()), Ordering::SeqCst);
        }
    }
    let tool = Arc::new(Tool(home.clone(), AtomicUsize::new(0)));
    ctx.register_tool(tool.clone());
    for _ in 0..2 {
        HelpActions::clean_from_computer(&ctx, &home).unwrap();
        assert!(!home.exists(), "the folder is gone, and nothing is left to do the second time");
    }
    assert!(keep.exists(), "the other folder is untouched");
    assert_eq!(tool.1.load(Ordering::SeqCst), 1, "the tools are shut down while the folder is still there");
    assert!(ctx.settings().keys().is_empty(), "every setting is gone: {:?}", ctx.settings().keys());
    assert_eq!(Settings::new().get("help.test.unseen", "gone"), "gone", "including one the session never read");
}

/// One file that cannot go does not stop the rest, and it is named.
#[cfg(unix)]
#[test]
fn cleaning_goes_on_past_what_cannot_be_deleted_and_names_it() {
    use std::os::unix::fs::PermissionsExt;
    let _ = Settings::in_memory();
    let ctx = SuiteContext::new();
    let home = temp();
    let locked = home.join("a-locked");
    std::fs::create_dir_all(&locked).unwrap();
    std::fs::write(locked.join("held"), "x").unwrap();
    std::fs::write(home.join("z-free"), "x").unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o500)).unwrap();
    let r = HelpActions::clean_from_computer(&ctx, &home);
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).unwrap();
    let left: Vec<_> = std::fs::read_dir(&home).map(|d| d.flatten().map(|e| e.file_name()).collect()).unwrap_or_default();
    let _ = std::fs::remove_dir_all(&home);
    assert_eq!(left, ["a-locked"], "the rest is gone");
    assert_eq!(r, Err(HelpActions::clean_left_text(&[locked.join("held")], false)));
}

#[test]
fn what_a_clean_left_is_listed_up_to_ten() {
    let left: Vec<PathBuf> = (0..12).map(|i| PathBuf::from(format!("/h/.rustsuite/f{i}"))).collect();
    let text = HelpActions::clean_left_text(&left, true);
    assert!(text.starts_with("RustSuite's data has been removed, except for these files, which are in use. They are deleted once"), "{text}");
    assert!(text.contains("\n  /h/.rustsuite/f9\n  and 2 more\n\nThe application will now close."), "{text}");
    assert!(!text.contains("f10"), "{text}");
    let text = HelpActions::clean_left_text(&left[..1], false);
    assert!(text.contains("Delete them yourself:\n\n  /h/.rustsuite/f0\n\n"), "{text}");
}
