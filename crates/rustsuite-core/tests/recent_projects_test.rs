use rustsuite_core::ui::RecentProjects;

#[test]
fn escaping_a_field_and_reading_it_back_gives_the_same_text() {
    for s in ["plain", "a\tb", "a\nb", "a\r\nb", "C:\\temp\\new", "a\\tb", "ends\\", ""] {
        assert_eq!(RecentProjects::unescape(&RecentProjects::escape(s)), s, "round trip");
    }
    assert!(!RecentProjects::escape("a\tb\nc\rd").contains(['\t', '\n', '\r']), "no raw tab or line break is written");
}

#[test]
fn a_project_named_in_other_letters_is_listed_once_where_case_does_not_count() {
    let tmp = std::env::temp_dir().join(format!("recent-case-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();
    let (list, upper, lower) = (tmp.join("recent-projects.tsv"), tmp.join("Demo.rsuite"), tmp.join("demo.rsuite"));
    std::fs::write(&upper, "x").unwrap();
    std::fs::write(&lower, "x").unwrap(); // the same file on macOS and Windows, another on Linux
    RecentProjects::record_in(&list, None, Some(&upper));
    RecentProjects::record_in(&list, None, Some(&lower));
    let got = RecentProjects::load_from(&list);
    let _ = std::fs::remove_dir_all(&tmp);
    assert_eq!(got.len(), if cfg!(any(target_os = "macos", windows)) { 1 } else { 2 });
    assert_eq!(got[0].file, lower, "the newest spelling");
}

// Windows does not allow these characters in a file name.
#[cfg(unix)]
#[test]
fn projects_whose_paths_hold_a_tab_and_a_newline_come_back_from_the_list() {
    let tmp = std::env::temp_dir().join(format!("recent-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();
    struct Gone(std::path::PathBuf);
    impl Drop for Gone {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _gone = Gone(tmp.clone());
    let list = tmp.join(".rustsuite").join("recent-projects.tsv");
    let (tab, line, plain) = (tmp.join("with\ttab.rsuite"), tmp.join("with\nline.rsuite"), tmp.join("plain.rsuite"));
    for f in [&tab, &line, &plain] {
        std::fs::write(f, "x").unwrap();
    }
    RecentProjects::record_in(&list, Some("a"), Some(&tab));
    RecentProjects::record_in(&list, Some("b"), Some(&line));
    RecentProjects::record_in(&list, Some("c"), Some(&plain));
    let got = RecentProjects::load_from(&list);
    assert_eq!(got.len(), 3, "all three are listed");
    assert_eq!(got[0].file, plain, "newest first");
    assert_eq!(got[1].file, line, "the path with a newline");
    assert_eq!(got[2].file, tab, "the path with a tab");
    assert_eq!(got[2].name, "with\ttab.rsuite", "its name");
}
