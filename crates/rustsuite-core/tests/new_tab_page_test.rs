//! Which pages count as a new tab, and how the browser is started for them.

use rustsuite_core::proxy::NewTabPage;

#[test]
fn the_browsers_own_new_tab_page_is_told_from_any_other_page() {
    assert!(NewTabPage::is_new_tab(Some("chrome://newtab/")), "the new-tab address");
    assert!(NewTabPage::is_new_tab(Some("chrome://new-tab-page/")), "and the page it resolves to");
    assert!(!NewTabPage::is_new_tab(Some("http://rustsuite/")), "the start page is left alone");
    assert!(!NewTabPage::is_new_tab(Some("https://example.com/chrome://newtab/")), "as is a site that only mentions it");
    assert!(!NewTabPage::is_new_tab(None), "and nothing at all");
}

#[test]
fn the_browser_is_started_with_a_private_channel_and_its_own_arguments_unchanged() {
    let w = NewTabPage::wrapped(&["/opt/browser".into(), "--flag".into(), "http://rustsuite/".into()]);
    assert_eq!(w[0], "/bin/sh", "through the shell, which opens the pipes");
    assert_eq!(w[4], "/opt/browser", "the browser itself");
    assert_eq!(w[5], "--remote-debugging-pipe", "a pipe, never a network port");
    assert_eq!(w[w.len() - 1], "http://rustsuite/", "the first page still last");
    for a in &w {
        assert!(!a.contains("remote-debugging-port"), "no port is opened");
    }
}
