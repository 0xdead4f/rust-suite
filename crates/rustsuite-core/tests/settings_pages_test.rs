//! Port of `tests/opensuite/ui/SettingsPagesTest.java`, the part without Swing: every page in
//! the settings tree is built, and a page that fails on the way open is named rather than
//! taking the whole window down. The panes themselves are the view's; the builder here stands
//! for the view's, building each page from what the tree says it holds.

use rustsuite_core::ui::{Kind, SettingsDialog, SettingsDialogPage};
use std::collections::HashMap;

/// The categories callers open the window at.
const CATEGORIES: [&str; 13] = [
    "General",
    "Proxy",
    "Intruder",
    "Repeater",
    "AI Agent > Models",
    "AI Agent > Prompt",
    "AI Agent > Tools",
    "AI Agent > Subagents",
    "AI Agent > MCP",
    "AI Agent > Skills",
    "Browser",
    "Project",
    "Suite",
];

/// Stands for the view's builder: a page is the registered pane of its category, or the shared
/// settings pages.
fn build(p: &SettingsDialogPage) -> Result<bool, String> {
    if let Some(category) = p.registered
        && !CATEGORIES.contains(&category)
    {
        return Err(format!("no category {category}"));
    }
    match SettingsDialog::go_path(Some(&p.path())) {
        Some(path) if path == p.path() => Ok(true),
        other => Err(format!("opens at {other:?}")),
    }
}

#[test]
fn every_page_in_the_tree_builds() {
    let mut built = Vec::new();
    let failures = SettingsDialog::build_every_page(|p| {
        built.push(p.path());
        build(p)
    });
    assert_eq!(failures.join("\n    "), "", "pages that threw on the way open");
    assert_eq!(built.len(), SettingsDialog::PAGES.len(), "every page, once");
}

#[test]
fn a_page_is_built_fresh_each_time_it_is_shown() {
    // The window releases its panes when it closes, so a second open must build them again.
    let mut builds: HashMap<String, i32> = HashMap::new();
    let mut count = |p: &SettingsDialogPage| {
        *builds.entry(p.path()).or_default() += 1;
        build(p)
    };
    assert_eq!(SettingsDialog::build_every_page(&mut count).join("\n    "), "", "first build");
    assert_eq!(SettingsDialog::build_every_page(&mut count).join("\n    "), "", "second build");
    assert!(builds.values().all(|&n| n == 2) && builds.len() == SettingsDialog::PAGES.len(), "{builds:?}");
}

#[test]
fn a_page_that_fails_is_named_with_what_went_wrong() {
    let failures = SettingsDialog::build_every_page(|p| match p.path().as_str() {
        "Tools > Repeater" => Ok(false),
        "Network > DNS" => Err("no resolver".into()),
        "Suite > Startup behavior" => panic!("columns were null"),
        _ => Ok(true),
    });
    assert_eq!(failures, ["Tools > Repeater: built nothing", "Network > DNS: no resolver", "Suite > Startup behavior: columns were null"]);
}

#[test]
fn a_legacy_category_lands_on_its_page() {
    assert_eq!(SettingsDialog::path_for(None), "Tools > Proxy");
    assert_eq!(SettingsDialog::path_for(Some("General")), "User interface > Display");
    assert_eq!(SettingsDialog::path_for(Some("Project")), "Project > Logging");
    assert_eq!(SettingsDialog::path_for(Some("Suite")), "Suite > Startup behavior");
    assert_eq!(SettingsDialog::path_for(Some("Tasks")), "Project > Resource pools");
    assert_eq!(SettingsDialog::path_for(Some("Resource pools")), "Project > Resource pools");
    assert_eq!(SettingsDialog::path_for(Some("Network > TLS")), "Network > TLS");
    assert_eq!(SettingsDialog::path_for(Some("AI Agent")), "AI Agent > Models");
    assert_eq!(SettingsDialog::path_for(Some("AI Agent > Prompt")), "AI Agent > Prompt");
    assert_eq!(SettingsDialog::path_for(Some("Nonsense")), "Tools > Proxy");
    for c in CATEGORIES {
        assert!(SettingsDialog::go_path(Some(c)).is_some(), "{c} opens somewhere");
    }
    assert!(SettingsDialog::go_path(Some("Nowhere > At all")).is_none(), "a path to no page leaves the window be");
}

#[test]
fn the_search_and_the_pills_narrow_the_tree() {
    let not_built = |_: &SettingsDialogPage| None;
    let all = SettingsDialog::tree("", None, not_built);
    let sections: Vec<&str> = all.iter().map(|(s, _)| *s).collect();
    assert_eq!(sections, ["Tools", "AI Agent", "Project", "Network", "User interface", "Suite"]);
    let tls = SettingsDialog::tree("  tls ", None, not_built);
    assert!(matches!(tls.as_slice(), [("Network", pages)] if pages.len() == 1 && pages[0].name == "TLS"), "{tls:?}");
    let network = SettingsDialog::tree("NETWORK", None, not_built);
    assert!(matches!(network.as_slice(), [("Network", pages)] if pages.len() == 4), "a section's name finds its pages");
    let user = SettingsDialog::tree("", Some(Kind::User), not_built);
    assert!(!user.iter().any(|n| matches!(n, ("Project", pages) if pages.iter().any(|p| p.name == "Scope"))), "Scope holds project settings only");
    let project = SettingsDialog::tree("", Some(Kind::Project), not_built);
    assert!(!project.iter().any(|n| matches!(n, ("User interface", _))), "{project:?}");
    // A page that has been built is classed by what it holds.
    let built = |p: &SettingsDialogPage| (p.name == "Display").then(|| vec![Kind::Project]);
    let display = SettingsDialog::tree("display", Some(Kind::Project), built);
    assert_eq!(display.len(), 1, "a built page that holds project settings is under Project");
}

#[test]
fn the_window_says_what_it_restored_and_grows_with_the_font() {
    assert_eq!(SettingsDialog::restored(1, &[]), "Restored defaults for 1 page(s).");
    assert_eq!(SettingsDialog::restored(0, &[]), "Open a page first. Only pages viewed in this window can be restored here.");
    assert_eq!(SettingsDialog::left_width(0), 342);
    assert_eq!(SettingsDialog::left_width(2), 353);
    assert_eq!(SettingsDialog::window_size(4000, 4000, 2), (1425, 900));
    assert_eq!(SettingsDialog::window_size(1000, 700, 2), (1000, 700), "never larger than the screen");
}
