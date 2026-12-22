use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rustsuite_core::ui::{
    AcceptAction, ChooserConfig, ChooserEntry, DialogType, FileFilter, PlaceKind, PressCounter, SelectionMode, TypeAhead, accept, column_title, empty_text, list_folder,
    make_folder, place_label, places_of, root_name, size_of, sort_entries, steps, tidy_path,
};

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("rustsuite-fc-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn entry(name: &str, is_dir: bool, len: u64, modified: i64) -> ChooserEntry {
    ChooserEntry { path: PathBuf::from("/x").join(name), name: name.to_string(), is_dir, len, modified }
}

#[test]
fn size_of_has_one_decimal_below_a_hundred() {
    assert_eq!(size_of(0), "0 B");
    assert_eq!(size_of(1023), "1023 B");
    assert_eq!(size_of(1536), "1.5 KB");
    assert_eq!(size_of(150_000), "146 KB");
    assert_eq!(size_of(1_300), "1.3 KB");
    assert_eq!(size_of(5 * 1024 * 1024), "5.0 MB");
    assert_eq!(size_of(3 * 1024u64.pow(5)), "3072 TB");
}

#[test]
fn root_name_drops_the_trailing_separator() {
    assert_eq!(root_name(Path::new("/")), "/");
    assert_eq!(root_name(Path::new("C:\\")), "C:");
}

#[test]
fn extension_filter_admits_folders_and_listed_extensions() {
    let f = FileFilter::extensions("PKCS#12 (*.p12, *.pfx)", &["p12", "PFX"]);
    assert_eq!(f.description(), "PKCS#12 (*.p12, *.pfx)");
    assert!(f.accept("cert.P12", false));
    assert!(f.accept("a.pfx", false));
    assert!(!f.accept(".p12", false), "a leading dot is not an extension");
    assert!(!f.accept("cert.", false));
    assert!(!f.accept("cert.pem", false));
    assert!(f.accept("folder", true));
    assert_eq!(FileFilter::AcceptAll.description(), "All Files");
}

#[test]
fn set_file_filter_adds_a_second_choice_to_the_list() {
    let mut c = ChooserConfig::new();
    let (filters, at) = c.listed_filters();
    assert_eq!((filters.len(), at), (1, Some(0)));
    let p12 = FileFilter::extensions("PKCS#12 (*.p12, *.pfx)", &["p12", "pfx"]);
    c.set_file_filter(Some(p12.clone()));
    let (filters, at) = c.listed_filters();
    assert_eq!(filters, vec![FileFilter::AcceptAll, p12]);
    assert_eq!(at, Some(1));
}

#[test]
fn titles_and_approve_words_follow_the_mode() {
    let mut c = ChooserConfig::new();
    assert_eq!((c.title(), c.approve_word()), ("Open".to_string(), "Open".to_string()));
    c.set_dialog_type(DialogType::Save);
    assert_eq!(c.title(), "Save");
    c.set_file_selection_mode(SelectionMode::DirectoriesOnly);
    assert_eq!((c.title(), c.approve_word()), ("Select folder".to_string(), "Select folder".to_string()));
    c.set_dialog_title("Load URLs");
    c.set_approve_button_text("Select");
    assert_eq!((c.title(), c.approve_word()), ("Load URLs".to_string(), "Select".to_string()));
}

#[test]
fn start_folder_prefers_the_suggested_files_folder_then_the_given_one() {
    let d = temp("start");
    let sub = d.join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    let file = sub.join("a.txt");
    std::fs::write(&file, "x").unwrap();

    let mut c = ChooserConfig::starting_in(&d.to_string_lossy());
    assert_eq!(c.start_folder(Some(&sub)), d, "a folder given beats the last one");
    c.set_selected_file(Some(sub.join("new.txt")));
    assert_eq!(c.start_folder(None), sub);

    let f = ChooserConfig::starting_in(&file.to_string_lossy());
    assert_eq!(f.start_folder(None), sub);
    let n = ChooserConfig::new();
    assert_eq!(n.start_folder(Some(&sub)), sub);
    let gone = ChooserConfig::starting_in(&d.join("missing").to_string_lossy());
    let start = gone.start_folder(Some(&sub));
    assert!(start != sub && start.is_dir(), "a folder given, even a missing one, beats the last one");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn set_selected_file_moves_the_current_directory_to_its_folder() {
    let d = temp("select");
    let mut c = ChooserConfig::new();
    assert_eq!(c.set_selected_file(Some(d.join("x.txt"))), Some(d.clone()));
    assert_eq!(c.set_selected_file(Some(d.join("y.txt"))), None, "already there");
    assert_eq!(c.set_selected_file(Some(PathBuf::from("relative.txt"))), None);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn listing_sorts_folders_first_then_by_column() {
    let mut rows = vec![entry("b.txt", false, 300, 5), entry("Zeta", true, 0, 9), entry("A.txt", false, 10, 7), entry("alpha", true, 0, 1)];
    sort_entries(&mut rows, 0, true);
    let names: Vec<_> = rows.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, ["alpha", "Zeta", "A.txt", "b.txt"]);
    sort_entries(&mut rows, 0, false);
    let names: Vec<_> = rows.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, ["Zeta", "alpha", "b.txt", "A.txt"], "folders stay first when descending");
    sort_entries(&mut rows, 1, true);
    let names: Vec<_> = rows.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, ["Zeta", "alpha", "A.txt", "b.txt"], "folders tie at -1 and keep their order");
    sort_entries(&mut rows, 2, false);
    let names: Vec<_> = rows.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, ["Zeta", "alpha", "A.txt", "b.txt"]);
    assert_eq!(column_title(0, 0, true), "Name  \u{25B4}");
    assert_eq!(column_title(2, 0, true), "Modified");
    assert_eq!(column_title(1, 1, false), "Size  \u{25BE}");
}

#[test]
fn list_folder_filters_hidden_kinds_and_narrowing_text() {
    let d = temp("list");
    std::fs::create_dir_all(d.join("docs")).unwrap();
    std::fs::write(d.join(".secret"), "s").unwrap();
    std::fs::write(d.join("cert.p12"), "c").unwrap();
    std::fs::write(d.join("notes.txt"), "n").unwrap();
    let names = |rows: Option<Vec<ChooserEntry>>| rows.unwrap().into_iter().map(|r| r.name).collect::<Vec<_>>();
    assert_eq!(names(list_folder(&d, false, false, None, "", 0, true)), ["docs", "cert.p12", "notes.txt"]);
    assert_eq!(names(list_folder(&d, true, false, None, "", 0, true)), ["docs", ".secret", "cert.p12", "notes.txt"]);
    let p12 = FileFilter::extensions("PKCS#12", &["p12"]);
    assert_eq!(names(list_folder(&d, false, false, Some(&p12), "", 0, true)), ["docs", "cert.p12"]);
    assert_eq!(names(list_folder(&d, false, true, None, "", 0, true)), ["docs"]);
    assert_eq!(names(list_folder(&d, false, false, None, "te", 0, true)), ["notes.txt"]);
    assert!(list_folder(&d.join("missing"), false, false, None, "", 0, true).is_none());
    assert_eq!(empty_text(true, "", false), "This folder cannot be read.");
    assert_eq!(empty_text(false, " zz ", false), "Nothing here matches \"zz\".");
    assert_eq!(empty_text(false, "", true), "No folders here.");
    assert_eq!(empty_text(false, "", false), "This folder is empty.");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn accept_follows_the_typed_name() {
    let d = temp("accept");
    std::fs::create_dir_all(d.join("inner")).unwrap();
    std::fs::write(d.join("have.txt"), "x").unwrap();
    let home = Path::new("/home/someone");
    let rows = vec![ChooserEntry::of(d.join("inner")), ChooserEntry::of(d.join("have.txt"))];

    let open = ChooserConfig::new();
    assert_eq!(accept(&open, &rows, &[], "  ", &d, home), AcceptAction::Nothing);
    assert_eq!(accept(&open, &rows, &[0], "", &d, home), AcceptAction::Show(d.join("inner")));
    assert_eq!(accept(&open, &rows, &[], "inner", &d, home), AcceptAction::ClearAndShow(d.join("inner")));
    assert_eq!(accept(&open, &rows, &[], "have.txt", &d, home), AcceptAction::Answer(d.join("have.txt")));
    let missing = d.join("nope.txt");
    assert_eq!(accept(&open, &rows, &[], "nope.txt", &d, home), AcceptAction::Warn(format!("There is no file of that name here:\n{}", missing.display())));

    let mut save = ChooserConfig::new();
    save.set_dialog_type(DialogType::Save);
    assert_eq!(accept(&save, &rows, &[], "nope.txt", &d, home), AcceptAction::Answer(missing));
    assert_eq!(accept(&save, &rows, &[], "have.txt", &d, home), AcceptAction::Replace(d.join("have.txt")));
    save.set_ask_to_replace(false);
    assert_eq!(accept(&save, &rows, &[], "have.txt", &d, home), AcceptAction::Answer(d.join("have.txt")));
    let deep = d.join("no-such-dir");
    assert_eq!(accept(&save, &rows, &[], "no-such-dir/x.txt", &d, home), AcceptAction::Warn(format!("The folder for that file does not exist:\n{}", deep.display())));

    let mut folders = ChooserConfig::new();
    folders.set_file_selection_mode(SelectionMode::DirectoriesOnly);
    assert_eq!(accept(&folders, &rows, &[], "", &d, home), AcceptAction::Answer(d.clone()));
    assert_eq!(accept(&folders, &rows, &[], "inner", &d, home), AcceptAction::Answer(d.join("inner")));
    assert_eq!(accept(&folders, &rows, &[], "have.txt", &d, home), AcceptAction::Warn("There is no folder of that name here.".to_string()));
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn accept_expands_a_leading_tilde() {
    let d = temp("tilde");
    std::fs::write(d.join("f.txt"), "x").unwrap();
    let open = ChooserConfig::new();
    assert_eq!(accept(&open, &[], &[], "~/f.txt", Path::new("/"), &d), AcceptAction::Answer(d.join("f.txt")));
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_tidy_path_has_single_separators_and_none_at_its_end() {
    if cfg!(windows) {
        return;
    }
    assert_eq!(tidy_path("/a//b/"), PathBuf::from("/a/b"));
    assert_eq!(tidy_path("/"), PathBuf::from("/"));
}

#[test]
fn type_ahead_wraps_after_the_selection() {
    let names = ["apple", "Banana", "avocado"];
    let first = |selected: Option<usize>, c: &str| TypeAhead::default().next(c, Instant::now(), selected, &names);
    assert_eq!(first(None, "a"), Some(0));
    assert_eq!(first(Some(0), "A"), Some(2));
    assert_eq!(first(Some(2), "a"), Some(0));
    assert_eq!(first(None, "b"), Some(1));
    assert_eq!(first(None, "z"), None);
}

#[test]
fn letters_typed_quickly_are_one_prefix() {
    let names = ["app1.log", "before.json", "load.properties", "shell2-old.log", "user-settings"];
    let start = Instant::now();
    let mut typed = TypeAhead::default();
    let mut selected = None;
    let mut key = |c: &str, ms: u64| {
        selected = typed.next(c, start + Duration::from_millis(ms), selected, &names).or(selected);
        selected.map(|i| names[i])
    };
    for (i, c) in ["l", "o", "a", "d"].into_iter().enumerate() {
        assert_eq!(key(c, i as u64 * 100), Some("load.properties"), "{c}");
    }
    for (i, c) in ["u", "s", "e", "r", "-", "s"].into_iter().enumerate() {
        assert_eq!(key(c, 2000 + i as u64 * 100), Some("user-settings"), "after a pause, {c}");
    }
    assert_eq!(key("a", 9000), Some("app1.log"));
}

#[test]
fn two_presses_on_one_row_open_it() {
    let mut p = PressCounter::default();
    assert!(!p.press(Some(1), 1000));
    assert!(p.press(Some(1), 1400));
    assert!(!p.press(Some(1), 1500), "a third press starts over");
    assert!(!p.press(Some(2), 1600));
    assert!(!p.press(Some(2), 2200), "too slow");
    assert!(!p.press(None, 2300));
}

#[test]
fn places_list_home_its_folders_the_last_folder_and_the_roots() {
    let d = temp("places");
    std::fs::create_dir_all(d.join("Documents")).unwrap();
    let last = d.join("Documents");
    let roots = vec![PathBuf::from("/")];
    let p = places_of(&d, Some(&last), &roots);
    assert_eq!(p, vec![d.clone(), d.join("Documents"), PathBuf::from("/")]);
    assert_eq!(place_label(&d, &d), ("Home".to_string(), PlaceKind::Home));
    assert_eq!(place_label(Path::new("/"), &d), ("File system".to_string(), PlaceKind::Disk));
    assert_eq!(place_label(&last, &d), ("Documents".to_string(), PlaceKind::Folder));
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn steps_run_from_the_root_down() {
    if cfg!(windows) {
        return;
    }
    let s = steps(Path::new("/Users/me/Documents"));
    let labels: Vec<_> = s.iter().map(|(_, t)| t.as_str()).collect();
    assert_eq!(labels, ["/", "Users", "me", "Documents"]);
    assert_eq!(s[1].0, PathBuf::from("/Users"));
}

#[test]
fn new_folder_is_made_once() {
    let d = temp("mkdir");
    assert_eq!(make_folder(&d, "  made  "), Some(d.join("made")));
    assert_eq!(make_folder(&d, "made"), None);
    let _ = std::fs::remove_dir_all(&d);
}
