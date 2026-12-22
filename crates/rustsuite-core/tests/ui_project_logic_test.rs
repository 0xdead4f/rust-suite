//! Logic of the ui project scope that the Java tests leave uncovered: the properties text, the
//! project size report, the library folder, the launch arguments, saving under a chosen name,
//! autosave, the automatic backup, opening in the background and the settings files.

use rustsuite_core::core::{Bytes, HttpMessage, HttpService, LogEntry, ScopeRule, Settings, SuiteContext};
use rustsuite_core::ui::{AutoBackup, LibraryDialog, Main, ProjectSizeDialog, Properties, SaveOptions, SettingsDialog, StateIO};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

/// Settings, history numbers and the save state are the process's: one case at a time.
fn serial() -> MutexGuard<'static, ()> {
    static SERIAL: Mutex<()> = Mutex::new(());
    let turn = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    Settings::in_memory();
    turn
}

/// A new temporary folder, removed when the case is done with it.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> TempDir {
        static N: AtomicUsize = AtomicUsize::new(0);
        let d = std::env::temp_dir().join(format!("ot-uiproj-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        std::fs::create_dir_all(&d).unwrap();
        TempDir(d)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn entry(tool: &str, path: &str, body: usize) -> Arc<LogEntry> {
    let e = LogEntry::new(tool, HttpService::new("example.com", 443, true), HttpMessage::new(Bytes::bytes(&format!("GET {path} HTTP/1.1\r\nHost: example.com\r\n\r\n"))));
    e.set_response(HttpMessage::new(Bytes::bytes(&format!("HTTP/1.1 200 OK\r\n\r\n{}", "x".repeat(body)))));
    Arc::new(e)
}

#[test]
fn properties_are_written_with_escapes_and_read_back_whole() {
    let mut p = Properties::new();
    p.set_property(" lead", "a b");
    p.set_property("k=:#!", "v=:#! ");
    p.set_property("ctl", "\t\n\r\x0c\\");
    p.set_property("uni", "\u{e9}\u{1F600}");
    p.set_property("lead", " space");
    let text = p.store(Some("line one\nline two \u{263A}"));
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(&lines[..2], ["#line one", "#line two \\u263A"], "comments, with Java's escape above U+00FF");
    assert!(lines[2].starts_with('#'), "the date line");
    assert_eq!(
        &lines[3..],
        ["\\ lead=a b", "k\\=\\:\\#\\!=v\\=\\:\\#\\! ", "ctl=\\t\\n\\r\\f\\\\", "uni=\u{e9}\u{1F600}", "lead=\\ space"],
        "a key's spaces are escaped, a value's only when leading"
    );
    let back = Properties::load(&text).unwrap();
    assert!(back.clone().into_iter().eq(p), "and back, in the same order: {back:?}");
}

#[test]
fn properties_are_read_in_every_form() {
    let text = "# a comment\n! another\n  a = b\nc:d\ne f\nlong = one \\\n    two\nuni=\\u00e9\\u0041\nsurrogate=\\uD83D\\uDE00\n\
                dup=1\ndup=2\nempty\nodd=ends\\\\\n";
    let p = Properties::load(text).unwrap();
    let get = |k| p.get_property(k).unwrap_or("<none>");
    assert_eq!((get("a"), get("c"), get("e")), ("b", "d", "f"), "=, : or white space between key and value");
    assert_eq!(get("long"), "one two", "a continued line, the next line's leading space skipped");
    assert_eq!(get("uni"), "\u{e9}A");
    assert_eq!(get("surrogate"), "\u{1F600}", "a surrogate pair of escapes is one character");
    assert_eq!(get("dup"), "2", "a later key replaces an earlier one");
    assert_eq!(get("empty"), "", "a key alone");
    assert_eq!(get("odd"), "ends\\", "an even number of backslashes does not continue the line");
    assert_eq!(p.string_property_names().first().map(String::as_str), Some("a"), "comments are not keys");
    let e = Properties::load("bad=\\u12G4").unwrap_err();
    assert_eq!(e.to_string(), "Malformed \\uxxxx encoding.");
}

#[test]
fn sizes_read_with_one_decimal_and_two_for_gigabytes() {
    assert_eq!(ProjectSizeDialog::human(0), "0 B");
    assert_eq!(ProjectSizeDialog::human(1023), "1023 B");
    assert_eq!(ProjectSizeDialog::human(1024), "1.0 KB");
    assert_eq!(ProjectSizeDialog::human(1300), "1.3 KB");
    assert_eq!(ProjectSizeDialog::human(1126), "1.1 KB");
    assert_eq!(ProjectSizeDialog::human(1024 * 1024 - 1), "1024.0 KB");
    assert_eq!(ProjectSizeDialog::human(5 * 1024 * 1024 + 512 * 1024), "5.5 MB");
    assert_eq!(ProjectSizeDialog::human(3 * 1024 * 1024 * 1024 / 2), "1.50 GB", "two places for gigabytes");
}

#[test]
fn the_size_report_breaks_the_session_down_by_tool() {
    let _turn = serial();
    let ctx = SuiteContext::new();
    ctx.store().add(&entry("proxy", "/a", 100));
    ctx.store().add(&entry("repeater", "/b", 10));
    ctx.store().add(&entry("proxy", "/c", 50));
    let rows = ProjectSizeDialog::rows(&ctx);
    let what: Vec<(&str, i32)> = rows.iter().map(|r| (r.what.as_str(), r.count)).collect();
    assert_eq!(what, [("proxy history", 2), ("repeater history", 1)], "tools in history order");
    assert_eq!(rows[0].body_bytes, 150, "the proxy bodies");
    let cells = ProjectSizeDialog::cells(&rows[1]);
    assert_eq!(cells[0], "repeater history");
    assert_eq!(cells[4], ProjectSizeDialog::human(rows[1].total()));
    let note = ProjectSizeDialog::note(&ctx, &rows);
    assert!(note.starts_with("In memory, uncompressed: "), "{note}");
    assert!(note.ends_with("This session has not been saved as a project."), "there is no file to speak of: {note}");

    let dir = TempDir::new();
    StateIO::save_chosen(&ctx, &dir.0.join("p")).unwrap();
    let note = ProjectSizeDialog::note(&ctx, &rows);
    assert!(note.contains("on disk.") && !note.contains("compressed."), "the file is larger than what it holds: {note}");
    ctx.store().add(&entry("proxy", "/large", 1_000_000));
    StateIO::save(&ctx, &dir.0.join("p.rsuite")).unwrap();
    let note = ProjectSizeDialog::note(&ctx, &ProjectSizeDialog::rows(&ctx));
    assert!(note.contains("The file is compressed."), "{note}");
}

#[test]
fn the_library_keeps_items_as_text_files_under_safe_names() {
    let dir = TempDir::new();
    LibraryDialog::write_in(&dir.0, "b: scope/one", "include example.com").unwrap();
    LibraryDialog::write_in(&dir.0, "a scope", "x").unwrap();
    assert_eq!(LibraryDialog::names_in(&dir.0), ["a scope", "b_ scope_one"], "sorted, unsafe characters made _");
    assert_eq!(LibraryDialog::read_in(&dir.0, "b_ scope_one").as_deref(), Some("include example.com"));
    assert!(LibraryDialog::read_in(&dir.0, "missing").is_none());
    assert!(LibraryDialog::rows_in(&dir.0, "intruder-attack", false, "").is_empty(), "nothing unless Custom is on");
    let rows = LibraryDialog::rows_in(&dir.0, "intruder-attack", true, "  ONE ");
    assert_eq!(rows.len(), 1, "the search, stripped and without case");
    assert_eq!((rows[0][0].as_str(), rows[0][1].as_str()), ("b_ scope_one", "intruder-attack"));
    assert!(!rows[0][2].is_empty(), "when it was last written");
    let blocked = dir.0.join("a scope.txt");
    let e = LibraryDialog::write_in(&blocked, "x", "y").unwrap_err();
    assert!(e.starts_with("Could not save to the library: "), "{e}");
    let devices = TempDir::new();
    for name in ["con", "Aux.v2", "lpt1"] {
        LibraryDialog::write_in(&devices.0, name, "x").unwrap();
    }
    assert_eq!(LibraryDialog::names_in(&devices.0), ["Aux_.v2", "con_", "lpt1_"], "no Windows device name");
}

#[test]
fn the_launch_arguments_name_the_project_and_the_window_fits_the_screen() {
    let args: Vec<String> = ["--debug", "notes.txt", "a.RSUITE", "b.rsuite"].iter().map(|s| s.to_string()).collect();
    assert_eq!(Main::project_arg(&args), Some(PathBuf::from("a.RSUITE")), "the first argument naming a project");
    assert_eq!(Main::project_arg(&["--x.rsuite".to_string()]), None, "a flag is never a project");
    let (w, h, max) = Main::window_size(800, 600);
    assert!((w, h, max) == (800, 600, true), "a small screen is filled: {w}x{h}");
    let (w, h, max) = Main::window_size(10_000, 10_000);
    assert!(w < 10_000 && h < 10_000 && !max, "a large one is not");
    assert_eq!(Main::failure_text(&"no display"), "Failed to start: no display");
    assert!(Main::title().starts_with("RustSuite "));
    let _turn = serial();
    let s = Settings::in_memory();
    assert!(Main::startup_defaults(&s), "trust project files");
}

#[test]
fn saving_under_a_chosen_name_adds_the_extension_and_binds_the_session() {
    let _turn = serial();
    let dir = TempDir::new();
    assert_eq!(StateIO::with_extension(Path::new("/w/p")), Path::new("/w/p.rsuite"));
    assert_eq!(StateIO::with_extension(Path::new("/w/p.OTRAP")), Path::new("/w/p.OTRAP"), "the old one counts");
    let ctx = SuiteContext::new();
    ctx.store().add(&entry("proxy", "/a", 10));
    assert!(StateIO::is_project_name(&StateIO::save_dialog_file(&ctx).to_string_lossy()), "a timestamped name");
    let f = StateIO::save_chosen(&ctx, &dir.0.join("acme")).unwrap();
    assert_eq!(f, dir.0.join("acme.rsuite"));
    assert_eq!(ctx.project_file(), Some(f.clone()), "the session is bound to it");
    assert_eq!(StateIO::save_dialog_file(&ctx), f, "and the chooser starts on it");
    assert!(ctx.alerts().iter().any(|a| a.message == "state saved to acme.rsuite"));
    assert!(ctx.store().disk_store().is_some_and(|s| s.path() == f), "every exchange now goes to the file");
    assert_eq!(StateIO::reading_text(&f), "Reading acme.rsuite (0 MB)...");
    assert_eq!(StateIO::restored(&ctx, 3, &f), "Restore completed. 3 history items loaded.");
    let e = StateIO::save_chosen(&ctx, &dir.0.join("no-such-folder").join("x")).unwrap_err();
    assert!(e.starts_with("An error occurred: "), "{e}");
}

#[test]
fn a_renamed_project_is_still_recorded_into() {
    let _turn = serial();
    let dir = TempDir::new();
    let ctx = SuiteContext::new();
    let old = StateIO::save_chosen(&ctx, &dir.0.join("old")).unwrap();
    let live = ctx.store().disk_store().expect("bound");
    let new = dir.0.join("new.rsuite");
    StateIO::rename(&ctx, &old, &new).unwrap();
    assert!(new.is_file() && !old.exists());
    assert_eq!(ctx.project_file(), Some(new.clone()));
    let before = live.size();
    ctx.scope().include_mut().push(ScopeRule::prefix("example.com", false).unwrap());
    StateIO::save(&ctx, &new).unwrap();
    assert!(live.size() > before, "the save went to the open store, not to a new file");

    // On most Macs and on Windows this name is the file's own.
    let upper = dir.0.join("NEW.rsuite");
    StateIO::rename(&ctx, &new, &upper).unwrap();
    let names: Vec<_> = std::fs::read_dir(&dir.0).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(names, ["NEW.rsuite"]);
    std::fs::write(dir.0.join("taken.rsuite"), "x").unwrap();
    assert!(StateIO::rename(&ctx, &upper, &dir.0.join("taken.rsuite")).is_err(), "another file is not replaced");
}

#[test]
fn a_failed_save_before_a_restart_is_reported() {
    let _turn = serial();
    let dir = TempDir::new();
    let ctx = SuiteContext::new();
    StateIO::save_project(&ctx).expect("a temporary session has nothing to save");
    ctx.set_project_file(Some(dir.0.join("no-such-folder").join("x.rsuite")));
    assert!(StateIO::save_project(&ctx).is_err());
}

#[test]
fn autosave_writes_a_bound_project_only_when_something_changed() {
    let _turn = serial();
    let dir = TempDir::new();
    let ctx = SuiteContext::new();
    let saved = |ctx: &Arc<SuiteContext>| {
        let (tx, rx) = mpsc::channel();
        StateIO::autosave(ctx, Some(Box::new(move |size| tx.send(size).unwrap())));
        rx.recv_timeout(Duration::from_secs(10)).ok()
    };
    assert_eq!(saved(&ctx), None, "a temporary session has nothing to save");
    StateIO::save_chosen(&ctx, &dir.0.join("auto")).unwrap();
    ctx.store().add(&entry("proxy", "/a", 10));
    let size = saved(&ctx).expect("saved");
    assert!(size > 0 && size == std::fs::metadata(dir.0.join("auto.rsuite")).unwrap().len(), "the file's size");
    std::thread::sleep(Duration::from_millis(200)); // the saving thread ends just after `on_saved`
    assert_eq!(saved(&ctx), None, "nothing changed since");
    ctx.store().add(&entry("proxy", "/b", 10));
    assert!(saved(&ctx).is_some(), "until something does");
    std::thread::sleep(Duration::from_millis(200));
    ctx.settings().set("uiproj.filter", "only a setting, a tool's tab or the like");
    assert!(saved(&ctx).is_some(), "work that adds no traffic counts too");
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(saved(&ctx), None);
    ctx.settings().remove("uiproj.filter");
}

#[test]
fn the_automatic_backup_sits_beside_the_project_and_goes_on_a_clean_exit_when_asked() {
    let _turn = serial();
    let dir = TempDir::new();
    let ctx = SuiteContext::new();
    assert!(AutoBackup::back_up(&ctx).unwrap().is_none(), "a temporary project has nothing to back up");
    let f = StateIO::save_chosen(&ctx, &dir.0.join("acme")).unwrap();
    ctx.store().add(&entry("proxy", "/a", 10));
    let shown = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&shown);
    AutoBackup::set_progress_window(Some(Arc::new(move |title: &str, text: &str| {
        seen.lock().unwrap().push(format!("{title}: {text}"));
        let closed = Arc::clone(&seen);
        Box::new(move || closed.lock().unwrap().push("closed".into())) as Box<dyn FnOnce() + Send>
    })));
    ctx.settings().set_bool(AutoBackup::PROGRESS, true);
    let bak = AutoBackup::back_up(&ctx).unwrap().unwrap();
    AutoBackup::set_progress_window(None);
    ctx.settings().remove(AutoBackup::PROGRESS);
    assert_eq!(bak, AutoBackup::file_for(&f));
    assert_eq!(*shown.lock().unwrap(), ["Automatic backup: Backing up the project to acme.rsuite.bak...", "closed"]);
    let copy = SuiteContext::new();
    assert_eq!(StateIO::restore(&copy, &bak).unwrap(), 1, "the backup opens as a project");
    AutoBackup::on_clean_exit(&ctx);
    assert!(bak.exists(), "kept unless asked otherwise");
    ctx.settings().set_bool(AutoBackup::DELETE_ON_EXIT, true);
    AutoBackup::on_clean_exit(&ctx);
    ctx.settings().remove(AutoBackup::DELETE_ON_EXIT);
    assert!(!bak.exists() && f.exists(), "the backup goes, the project stays");
}

#[test]
fn a_project_opens_in_the_background_and_says_how_many_items() {
    let _turn = serial();
    let dir = TempDir::new();
    let ctx = SuiteContext::new();
    ctx.store().add(&entry("proxy", "/a", 10));
    ctx.store().add(&entry("proxy", "/b", 10));
    let f = dir.0.join("bg.rsuite");
    StateIO::save_with(&ctx, &f, &SaveOptions::default()).unwrap();
    let back = SuiteContext::new();
    let (tx, rx) = mpsc::channel();
    let h = StateIO::restore_async(&back, &f, move |r| {
        tx.send((r.map_err(|e| e.to_string()), std::thread::current().name().map(str::to_string))).unwrap();
    })
    .unwrap();
    h.join().unwrap();
    let (r, thread) = rx.recv().unwrap();
    assert_eq!(r, Ok(2));
    assert_eq!(thread.as_deref(), Some("project-restore"), "done runs on the opening thread");
    let (tx, rx) = mpsc::channel();
    StateIO::restore_async(&SuiteContext::new(), &dir.0.join("missing.rsuite"), move |r| tx.send(r.is_err()).unwrap()).unwrap().join().unwrap();
    assert!(rx.recv().unwrap(), "a failure is handed over too");
}

#[test]
fn settings_are_saved_to_and_loaded_from_a_properties_file() {
    let _turn = serial();
    let dir = TempDir::new();
    let ctx = SuiteContext::new();
    ctx.settings().set("uiproj.test.key", "a = b");
    StateIO::install_id(ctx.settings());
    let f = dir.0.join(SettingsDialog::suggested_file("user"));
    assert!(f.ends_with("rustsuite-user-settings.properties"));
    SettingsDialog::save(&ctx, &f, "user").unwrap();
    let text = std::fs::read_to_string(&f).unwrap();
    assert!(text.starts_with("#RustSuite user settings\n#") && text.contains("uiproj.test.key=a \\= b"), "{text}");
    let hand = dir.0.join("hand.properties");
    std::fs::write(&hand, "uiproj.one=1\nuiproj.two = 2\n").unwrap();
    assert_eq!(SettingsDialog::load(&ctx, &hand).unwrap(), "Loaded 2 setting(s). Reopen Settings to see them.");
    assert_eq!(ctx.settings().get("uiproj.two", ""), "2");
    assert!(!text.contains(StateIO::INSTALL_ID), "the mark of this installation stays here: {text}");
    let ours = StateIO::install_id(ctx.settings());
    std::fs::write(&hand, format!("{}=theirs\n", StateIO::INSTALL_ID)).unwrap();
    SettingsDialog::load(&ctx, &hand).unwrap();
    assert_eq!(StateIO::install_id(ctx.settings()), ours, "and no other one is taken over");
    let e = SettingsDialog::load(&ctx, &dir.0.join("missing")).unwrap_err();
    assert!(e.starts_with("Could not load: "), "{e}");
    for k in ["uiproj.test.key", "uiproj.one", "uiproj.two"] {
        ctx.settings().remove(k);
    }
}
