use rustsuite_core::ui::Restart;

fn strings(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

#[test]
fn the_question_says_what_the_restart_costs() {
    let temp = Restart::cost("the new text size", true, true);
    assert!(temp.contains("the new text size") && temp.contains("will be lost"), "a temporary project with work in it is lost: {temp}");
    assert!(!Restart::cost("x", true, false).contains("lost"), "an empty temporary project loses nothing");
    let disk = Restart::cost("the dark theme", false, true);
    assert!(disk.contains("saved first and opened again") && !disk.contains("lost"), "a project in a file: {disk}");
}

#[test]
fn the_project_in_a_file_is_handed_to_the_next_start() {
    let p = std::path::absolute("work.rsuite").unwrap();
    let path = p.to_string_lossy().into_owned();
    assert_eq!(Restart::arguments(&strings(&["--debug"]), Some(&p)), vec!["--debug".to_string(), path.clone()], "flags kept, the project added");
    assert_eq!(Restart::arguments(&strings(&["old.rsuite", "--debug"]), Some(&p)), vec!["--debug".to_string(), path], "the project it was started with gives way to the open one");
    assert!(Restart::arguments(&strings(&["old.rsuite"]), None).is_empty(), "a temporary project: none is named");
}
