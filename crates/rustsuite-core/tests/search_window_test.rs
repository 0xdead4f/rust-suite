use rustsuite_core::ui::SearchWindow;

#[test]
fn a_negative_search_keeps_what_the_term_is_not_in() {
    assert!(SearchWindow::wanted(true, false), "found, ordinary search");
    assert!(!SearchWindow::wanted(false, false), "not found, ordinary search");
    assert!(!SearchWindow::wanted(true, true), "found, negative search");
    assert!(SearchWindow::wanted(false, true), "not found, negative search");
}
