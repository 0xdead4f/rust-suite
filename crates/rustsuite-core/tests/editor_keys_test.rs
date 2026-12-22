use rustsuite_core::ui::EditorKeys;

#[test]
fn delete_line_removes_the_carets_line_and_its_newline() {
    let r = EditorKeys::delete_line(Some("one\ntwo\nthree"), 5); // caret at column 1 of "two"
    assert_eq!(r.text, "one\nthree", "middle line removed");
    assert_eq!(r.caret, 5, "caret keeps column 1 on the line that moved up ('three')");
}

#[test]
fn delete_line_on_the_first_and_last_lines() {
    assert_eq!(EditorKeys::delete_line(Some("a\nb\nc"), 0).text, "b\nc", "first line");
    let last = EditorKeys::delete_line(Some("a\nb\nc"), 4); // caret in "c"
    assert_eq!(last.text, "a\nb\n", "last line removed, trailing newline kept");
}

#[test]
fn delete_line_keeps_the_column_clamped_to_the_new_line_length() {
    let r = EditorKeys::delete_line(Some("longline\nhi\nx"), 6); // column 6 on line 1
    assert_eq!(r.text, "hi\nx", "first line gone");
    assert_eq!(r.caret, 2, "column 6 clamped to the 2-char line 'hi'");
}

#[test]
fn delete_line_copes_with_a_single_line_and_empty_text() {
    assert_eq!(EditorKeys::delete_line(Some("only"), 2).text, "", "the one line is removed");
    assert_eq!(EditorKeys::delete_line(Some(""), 0).text, "", "empty text stays empty");
    assert_eq!(EditorKeys::delete_line(None, 5).text, "", "null is handled");
}

#[test]
fn delete_line_keeps_the_column_in_chars_not_bytes() {
    let r = EditorKeys::delete_line(Some("éx\nab"), 2); // after "é", column 1
    assert_eq!(r.text, "ab");
    assert_eq!(r.caret, 1, "column 1 of 'ab'");
    let r = EditorKeys::delete_line(Some("xy\n€z"), 1); // column 1 of the line that moves up
    assert_eq!(r.text, "€z");
    assert_eq!(r.caret, 3, "after the three bytes of the euro sign");
}
