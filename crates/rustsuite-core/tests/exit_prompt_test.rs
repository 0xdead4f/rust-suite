use rustsuite_core::ui::ExitPrompt;

#[test]
fn nothing_to_lose_no_question() {
    assert_eq!(ExitPrompt::risk(false), "", "the close button simply closes");
}

#[test]
fn what_would_be_lost_is_said() {
    assert!(ExitPrompt::risk(true).contains("not saved to a file"), "a project in no file");
}
