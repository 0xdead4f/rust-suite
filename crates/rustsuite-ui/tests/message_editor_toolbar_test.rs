//! The message editor's toolbar: hiding headers in Pretty, and showing control chars as escapes
//! while edits and copies keep the real text. Then its keys, its Hex view and its Notes pane, and the layout switch over a pair of editors.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use gpui_kit::component::input::{Copy, Cut, Undo};
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    AnyWindowHandle, AppContext, ElementId, Entity, Focusable, InputEvent as _, Keystroke, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point, TestAppContext,
    point, px, size,
};
use rustsuite_core::core::{Bytes, HttpMessage, HttpService, LogEntry, MessageStoreListener, Settings, SuiteContext};
use rustsuite_core::ui::{EditorText, Hotkeys, MessageEditorModel};
use rustsuite_ui::message_editor::MessageEditor;
use rustsuite_ui::message_pair::MessagePair;
use rustsuite_ui::{testing, ui};

const REQ: &str = "GET / HTTP/1.1\r\nHost: a\r\nAccept: */*\r\nSec-Fetch-Mode: cors\r\nX: 1\r\n\r\ntab\there";

fn open(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<MessageEditor>) {
    let (window, editor) = testing::open(cx, size(px(900.), px(500.)), |window, cx| cx.new(|cx| MessageEditor::new(None, MessageEditorModel::REQUEST, true, window, cx)));
    editor.update(cx, |e, cx| e.set_message(None, Some(HttpMessage::new(Bytes::bytes(REQ))), None, cx));
    frame(cx, window);
    (window, editor)
}

fn frame(cx: &mut TestAppContext, window: AnyWindowHandle) {
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| w.render_frame(cx)).expect("render");
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| w.render_frame(cx)).expect("render");
}

fn click(cx: &mut TestAppContext, window: AnyWindowHandle, id: &'static str) {
    cx.update_window(window, |_, w, cx| w.click(id, cx)).expect("click");
    frame(cx, window);
}

fn shown(cx: &mut TestAppContext, editor: &Entity<MessageEditor>) -> String {
    editor.read_with(cx, |e, cx| e.text_state(EditorText::Pretty).read(cx).value().to_string())
}

#[gpui_kit::test]
fn the_eye_hides_the_listed_headers_and_an_edit_keeps_them(cx: &mut TestAppContext) {
    let (window, editor) = open(cx);
    assert!(shown(cx, &editor).contains("Accept: */*"), "shown before the eye is clicked");
    click(cx, window, "editor-hide-headers");
    assert_eq!(shown(cx, &editor), "GET / HTTP/1.1\nHost: a\nX: 1\n\ntab\there", "Accept and Sec-Fetch-Mode hidden");
    assert_eq!(editor.read_with(cx, |e, _| Bytes::str(e.bytes())), REQ, "the message is untouched");

    editor.update(cx, |e, cx| {
        e.text_state(EditorText::Pretty).clone().update(cx, |s, cx| s.set_selected_range(14..14, cx));
    });
    cx.update_window(window, |_, w, cx| {
        let focus = editor.read(cx).text_state(EditorText::Pretty).read(cx).focus_handle(cx);
        w.focus(&focus, cx);
        w.input("2", cx);
    })
    .expect("type");
    frame(cx, window);
    assert_eq!(
        editor.read_with(cx, |e, _| Bytes::str(e.bytes())),
        "GET / HTTP/1.12\r\nHost: a\r\nAccept: */*\r\nSec-Fetch-Mode: cors\r\nX: 1\r\n\r\ntab\there",
        "typing keeps the hidden headers where they were"
    );

    click(cx, window, "editor-hide-headers");
    assert!(shown(cx, &editor).contains("Accept: */*\nSec-Fetch-Mode: cors\n"), "shown again");
}

#[gpui_kit::test]
fn the_newline_button_lays_its_marks_over_the_text_and_takes_them_off(cx: &mut TestAppContext) {
    let (window, _) = open(cx);
    let layer = |cx: &mut TestAppContext| cx.update_window(window, |_, w, _| w.try_find("editor-control-marks").is_some()).expect("find");
    assert!(!layer(cx), "off by default");
    click(cx, window, "editor-show-newlines");
    assert!(layer(cx), "on: the marks' layer covers the text");
    click(cx, window, "editor-hide-headers");
    assert!(layer(cx), "it stays on while the eye hides headers");
    click(cx, window, "editor-show-newlines");
    assert!(!layer(cx), "off again");
}

fn bytes(cx: &mut TestAppContext, editor: &Entity<MessageEditor>) -> String {
    editor.read_with(cx, |e, _| Bytes::str(e.bytes()))
}

/// `range` is in the widget's own text.
fn select(cx: &mut TestAppContext, window: AnyWindowHandle, editor: &Entity<MessageEditor>, view: EditorText, range: std::ops::Range<usize>) {
    editor.update(cx, |e, cx| e.text_state(view).clone().update(cx, |s, cx| s.set_selected_range(range, cx)));
    cx.update_window(window, |_, w, cx| {
        let focus = editor.read(cx).text_state(view).read(cx).focus_handle(cx);
        w.focus(&focus, cx);
    })
    .expect("focus");
}

fn press(cx: &mut TestAppContext, window: AnyWindowHandle, keys: &[&str]) {
    for key in keys {
        cx.update_window(window, |_, w, cx| w.press(key, cx)).expect("press");
        cx.run_until_parked();
    }
    frame(cx, window);
}

/// A click at `at` in the window, on whatever is there.
fn click_point(cx: &mut TestAppContext, window: AnyWindowHandle, at: Point<Pixels>) {
    cx.update_window(window, |_, w, cx| {
        let modifiers = Modifiers::default();
        w.dispatch_event(MouseDownEvent { button: MouseButton::Left, position: at, modifiers, click_count: 1, first_mouse: false }.to_platform_input(), cx);
        w.dispatch_event(MouseUpEvent { button: MouseButton::Left, position: at, modifiers, click_count: 1 }.to_platform_input(), cx);
    })
    .expect("click");
    frame(cx, window);
}

#[gpui_kit::test]
fn under_the_newline_button_a_tab_takes_room_and_edits_and_copies_keep_it(cx: &mut TestAppContext) {
    let (window, editor) = open(cx);
    click(cx, window, "editor-show-newlines");
    let text = shown(cx, &editor);
    assert!(text.ends_with("\n\ntab\\there"), "the tab reads as its escape: {text:?}");

    select(cx, window, &editor, EditorText::Pretty, text.len()..text.len());
    cx.update_window(window, |_, w, cx| w.input("!", cx)).expect("type");
    frame(cx, window);
    assert!(bytes(cx, &editor).ends_with("\r\n\r\ntab\there!"), "typed after it, the tab stays a tab");

    let at = shown(cx, &editor).rfind("\\t").expect("escape");
    select(cx, window, &editor, EditorText::Pretty, at..at + 2);
    cx.update_window(window, |_, w, cx| w.dispatch_action(Box::new(Copy), cx)).expect("copy");
    assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some("\t"), "a copy holds the tab, not its escape");

    select(cx, window, &editor, EditorText::Pretty, at + 1..at + 2);
    cx.update_window(window, |_, w, cx| w.dispatch_action(Box::new(Cut), cx)).expect("cut");
    frame(cx, window);
    assert!(bytes(cx, &editor).ends_with("\r\n\r\ntabhere!"), "a cut into the escape takes the whole tab");
    assert!(shown(cx, &editor).ends_with("\n\ntabhere!"), "and the view shows what is left");

    click(cx, window, "editor-show-newlines");
    assert!(shown(cx, &editor).ends_with("\n\ntabhere!"));
}

#[gpui_kit::test]
fn enter_ends_a_head_line_in_crlf_and_copies_no_indent(cx: &mut TestAppContext) {
    let (window, editor) = open(cx);
    editor.update(cx, |e, cx| e.select_view("Raw", cx));
    frame(cx, window);
    let line = REQ.find("\r\n").expect("the request line");
    select(cx, window, &editor, EditorText::Raw, line..line);
    press(cx, window, &["enter"]);
    cx.update_window(window, |_, w, cx| w.input("X-Mod: 1", cx)).expect("type");
    frame(cx, window);
    assert!(bytes(cx, &editor).starts_with("GET / HTTP/1.1\r\nX-Mod: 1\r\nHost: a\r\n"), "{:?}", bytes(cx, &editor));

    editor.update(cx, |e, cx| {
        e.set_message(None, Some(HttpMessage::new(Bytes::bytes("POST / HTTP/1.1\r\nHost: a\r\n\r\n  {"))), None, cx);
        e.select_view("Pretty", cx);
    });
    frame(cx, window);
    let end = shown(cx, &editor).len();
    select(cx, window, &editor, EditorText::Pretty, end..end);
    press(cx, window, &["enter"]);
    assert_eq!(bytes(cx, &editor), "POST / HTTP/1.1\r\nHost: a\r\n\r\n  {\n", "no spaces nobody typed");
}

#[gpui_kit::test]
fn after_a_convert_to_bytes_the_caret_stands_after_them(cx: &mut TestAppContext) {
    let (window, editor) = open(cx);
    let head = "POST / HTTP/1.1\r\nContent-Type: text/plain\r\n\r\n";
    editor.update(cx, |e, cx| e.set_message(None, Some(HttpMessage::new(format!("{head}Zoë %ff").into_bytes())), None, cx));
    frame(cx, window);
    let at = shown(cx, &editor).find("%ff").expect("the escape");
    select(cx, window, &editor, EditorText::Pretty, at..at + 3);
    // URL-decode: 0xff is no UTF-8, so the text is read anew as Latin-1.
    press(cx, window, &["ctrl-shift-u"]);
    cx.update_window(window, |_, w, cx| w.input("X", cx)).expect("type");
    frame(cx, window);
    assert_eq!(editor.read_with(cx, |e, _| e.bytes().to_vec()), [head.as_bytes(), b"Zo\xc3\xab \xffX"].concat());
}

#[gpui_kit::test]
fn ctrl_up_and_down_go_to_the_start_and_the_end_of_the_line(cx: &mut TestAppContext) {
    let (window, editor) = open(cx);
    let host = shown(cx, &editor).find("Host: a").expect("the Host line");
    let caret = |cx: &mut TestAppContext| editor.read_with(cx, |e, cx| e.text_state(EditorText::Pretty).read(cx).cursor());
    select(cx, window, &editor, EditorText::Pretty, host + 2..host + 2);
    press(cx, window, &["ctrl-up"]);
    assert_eq!(caret(cx), host);
    press(cx, window, &["ctrl-down"]);
    assert_eq!(caret(cx), host + "Host: a".len());
}

#[gpui_kit::test]
fn the_key_of_ask_ai_works_from_within_the_text(cx: &mut TestAppContext) {
    let _ = Settings::in_memory();
    let (ctx, asked) = (SuiteContext::new(), Arc::new(AtomicUsize::new(0)));
    let heard = asked.clone();
    let sink = move |_: Option<&HttpService>, _: Option<&HttpMessage>, _: Option<&HttpMessage>, _: Option<&str>| {
        heard.fetch_add(1, Ordering::Relaxed);
    };
    ctx.register_sink("agent", Arc::new(sink));
    let (window, editor) =
        testing::open(cx, size(px(900.), px(500.)), |window, cx| cx.new(|cx| MessageEditor::new(Some(ctx.clone()), MessageEditorModel::REQUEST, true, window, cx)));
    editor.update(cx, |e, cx| e.set_message(None, Some(HttpMessage::new(Bytes::bytes(REQ))), None, cx));
    frame(cx, window);
    select(cx, window, &editor, EditorText::Pretty, 5..5);
    press(cx, window, &["ctrl-shift-a"]);
    assert_eq!(asked.load(Ordering::Relaxed), 1);
    assert!(editor.read_with(cx, |e, cx| e.text_state(EditorText::Pretty).read(cx).selected_range()).is_empty());
}

#[gpui_kit::test]
fn change_request_method_is_one_edit_that_undo_takes_back(cx: &mut TestAppContext) {
    let _ = Settings::in_memory();
    let ctx = SuiteContext::new();
    let toggle = Hotkeys::ACTIONS.iter().find(|a| a.name == "Change request method").expect("the action");
    ctx.settings().set(&Hotkeys::key(toggle), "Ctrl+Shift+F12");
    let post = "POST /p HTTP/1.1\r\nHost: a\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: 3\r\n\r\na=1";
    let (window, editor) =
        testing::open(cx, size(px(900.), px(500.)), |window, cx| cx.new(|cx| MessageEditor::new(Some(ctx.clone()), MessageEditorModel::REQUEST, true, window, cx)));
    editor.update(cx, |e, cx| e.set_message(None, Some(HttpMessage::new(Bytes::bytes(post))), None, cx));
    frame(cx, window);
    select(cx, window, &editor, EditorText::Pretty, 0..0);
    press(cx, window, &["ctrl-shift-f12"]);
    assert_eq!(bytes(cx, &editor), "GET /p?a=1 HTTP/1.1\r\nHost: a\r\n\r\n");
    cx.update_window(window, |_, w, cx| w.dispatch_action(Box::new(Undo), cx)).expect("undo");
    frame(cx, window);
    assert_eq!(bytes(cx, &editor), post, "the request comes back");
}

#[gpui_kit::test]
fn a_hex_cell_takes_the_digits_typed_into_it(cx: &mut TestAppContext) {
    let (window, editor) = open(cx);
    editor.update(cx, |e, cx| e.select_view("Hex", cx));
    frame(cx, window);
    // Column 0 is the offset, so cell 1 is the first byte.
    cx.update_window(window, |_, w, cx| w.click(("hex-cell", 1usize), cx)).expect("click");
    press(cx, window, &["6", "1", "enter"]);
    assert!(bytes(cx, &editor).starts_with("aET /"), "{:?}", bytes(cx, &editor));
    cx.update_window(window, |_, w, cx| w.double_click(("hex-cell", 2usize), cx)).expect("double click");
    press(cx, window, &["6", "2", "enter"]);
    assert!(bytes(cx, &editor).starts_with("abT /"), "a double click opens the cell to the keys: {:?}", bytes(cx, &editor));
}

#[gpui_kit::test]
fn the_hex_offsets_keep_their_eight_digits_in_a_narrow_pane(cx: &mut TestAppContext) {
    let (window, editor) = testing::open(cx, size(px(466.), px(400.)), |window, cx| cx.new(|cx| MessageEditor::new(None, MessageEditorModel::REQUEST, true, window, cx)));
    editor.update(cx, |e, cx| {
        e.set_message(None, Some(HttpMessage::new(Bytes::bytes(REQ))), None, cx);
        e.select_view("Hex", cx);
    });
    frame(cx, window);
    let column = cx.update_window(window, |_, w, _| w.find(("hex-cell", 18usize)).bounds().size.width).expect("find");
    let digits = cx.update(|cx| ui::mono_width("00000010", cx));
    assert!(column >= px(digits), "{column:?} for {digits} of digits");
}

#[gpui_kit::test]
fn the_notes_pane_edits_the_notes_of_the_entry_on_show(cx: &mut TestAppContext) {
    let _ = Settings::in_memory();
    let ctx = SuiteContext::new();
    let entry = |path: &str| {
        let e = Arc::new(LogEntry::new("proxy", HttpService::new("a.test", 80, false), HttpMessage::new(Bytes::bytes(&format!("GET {path} HTTP/1.1\r\nHost: a.test\r\n\r\n")))));
        e.set_response(HttpMessage::new(Bytes::bytes("HTTP/1.1 200 OK\r\n\r\nok")));
        ctx.store().add(&e);
        e
    };
    let (one, two) = (entry("/one"), entry("/two"));
    let (window, editor) =
        testing::open(cx, size(px(1000.), px(500.)), |window, cx| cx.new(|cx| MessageEditor::new(Some(ctx.clone()), MessageEditorModel::RESPONSE, false, window, cx)));
    editor.update(cx, |e, cx| e.show_response(&one, cx));
    frame(cx, window);
    cx.update_window(window, |_, w, cx| w.click("dock-notes", cx)).expect("open Notes");
    frame(cx, window);
    // Into the pane, which opens beside its tab.
    let tab = cx.update_window(window, |_, w, _| w.find("dock-notes").bounds()).expect("find");
    let pane = tab.origin + point(px(-150.), px(40.));
    click_point(cx, window, pane);
    cx.update_window(window, |_, w, cx| w.input("first note", cx)).expect("type");
    frame(cx, window);
    assert_eq!(one.notes(), "first note");

    editor.update(cx, |e, cx| e.show_response(&two, cx));
    frame(cx, window);
    click_point(cx, window, pane);
    cx.update_window(window, |_, w, cx| w.input("x", cx)).expect("type");
    frame(cx, window);
    assert_eq!((one.notes().as_str(), two.notes().as_str()), ("first note", "x"), "another entry's notes are its own");
    editor.update(cx, |e, cx| e.show_response(&one, cx));
    frame(cx, window);
    click_point(cx, window, pane);
    cx.update_window(window, |_, w, cx| w.input("!", cx)).expect("type");
    frame(cx, window);
    assert_eq!(one.notes(), "first note!", "and come back with it");

    editor.update(cx, |e, cx| e.set_message(None, Some(HttpMessage::new(Bytes::bytes("HTTP/1.1 200 OK\r\n\r\n"))), None, cx));
    frame(cx, window);
    assert!(cx.update_window(window, |_, w, _| w.try_find("dock-notes").is_none()).expect("find"), "no entry, no Notes");
}

struct Writes(AtomicUsize);

impl MessageStoreListener for Writes {
    fn entry_added(&self, _: &Arc<LogEntry>) {}
    fn entry_updated(&self, _: &Arc<LogEntry>) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

#[gpui_kit::test]
fn notes_are_written_to_the_project_once_typing_pauses_and_before_another_entry_shows(cx: &mut TestAppContext) {
    let _ = Settings::in_memory();
    let ctx = SuiteContext::new();
    let entry = || {
        let e = Arc::new(LogEntry::new("proxy", HttpService::new("a.test", 80, false), HttpMessage::new(Bytes::bytes("GET / HTTP/1.1\r\nHost: a.test\r\n\r\n"))));
        e.set_response(HttpMessage::new(Bytes::bytes("HTTP/1.1 200 OK\r\n\r\nok")));
        ctx.store().add(&e);
        e
    };
    let (one, two) = (entry(), entry());
    let writes = Arc::new(Writes(AtomicUsize::new(0)));
    ctx.store().add_listener(writes.clone());
    let written = || writes.0.load(Ordering::SeqCst);
    let (window, editor) =
        testing::open(cx, size(px(1000.), px(500.)), |window, cx| cx.new(|cx| MessageEditor::new(Some(ctx.clone()), MessageEditorModel::RESPONSE, false, window, cx)));
    editor.update(cx, |e, cx| e.show_response(&one, cx));
    frame(cx, window);
    click(cx, window, "dock-notes");
    let tab = cx.update_window(window, |_, w, _| w.find("dock-notes").bounds()).expect("find");
    click_point(cx, window, tab.origin + point(px(-150.), px(40.)));
    for c in ["a", "b", "c"] {
        cx.update_window(window, |_, w, cx| w.input(c, cx)).expect("type");
        frame(cx, window);
    }
    assert_eq!((one.notes().as_str(), written()), ("abc", 0), "the entry has them at once, the project not yet");
    cx.executor().advance_clock(Duration::from_secs(1));
    frame(cx, window);
    assert_eq!(written(), 1, "one write once typing pauses");

    cx.update_window(window, |_, w, cx| w.input("d", cx)).expect("type");
    frame(cx, window);
    editor.update(cx, |e, cx| e.show_response(&two, cx));
    assert_eq!((one.notes().as_str(), written()), ("abcd", 2), "written before another entry shows");

    frame(cx, window);
    cx.update_window(window, |_, w, cx| w.input("e", cx)).expect("type");
    frame(cx, window);
    cx.quit();
    assert_eq!((two.notes().as_str(), written()), ("e", 3), "and before the app quits");
}

#[gpui_kit::test]
fn the_layout_switch_shows_and_changes_the_pairs_own_layout(cx: &mut TestAppContext) {
    let (window, pair) = testing::open(cx, size(px(1100.), px(600.)), |window, cx| {
        let req = cx.new(|cx| MessageEditor::new(None, MessageEditorModel::REQUEST, false, window, cx));
        let resp = cx.new(|cx| MessageEditor::new(None, MessageEditorModel::RESPONSE, false, window, cx));
        cx.new(|cx| MessagePair::new(req, resp, cx))
    });
    pair.update(cx, |p, cx| p.set_blank(false, cx));
    frame(cx, window);
    let segment = |i: usize| (ElementId::from("pair-layout"), i.to_string());
    let lit = |cx: &mut TestAppContext| cx.update_window(window, |_, w, _| (0..3).filter(|&i| w.find(segment(i)).checked() == Some(true)).collect::<Vec<_>>()).expect("find");
    assert_eq!(lit(cx), [0], "side by side at first");
    // The switch is there in every layout, though one at a time starts on the request.
    for i in [1, 0, 2, 0, 2, 1] {
        cx.update_window(window, |_, w, cx| w.click(segment(i), cx)).expect("click");
        frame(cx, window);
        assert_eq!(pair.read_with(cx, |p, _| p.mode()), i, "segment {i} pressed");
        assert_eq!(lit(cx), [i]);
    }
    pair.update(cx, |p, cx| p.set_mode(2, cx));
    frame(cx, window);
    assert_eq!(lit(cx), [2], "a layout chosen elsewhere is lit too");
}

#[gpui_kit::test]
fn the_search_hotkeys_go_to_the_field_and_through_the_matches(cx: &mut TestAppContext) {
    let (window, editor) = open(cx);
    select(cx, window, &editor, EditorText::Pretty, 0..0);
    let press = |cx: &mut TestAppContext, key: &str| {
        cx.update_window(window, |_, w, cx| w.press(key, cx)).expect("press");
        frame(cx, window);
    };
    // The modifier a user presses, which the kit binds keys of its own to.
    let next = if cfg!(target_os = "macos") { "cmd-." } else { "ctrl-." };
    press(cx, "ctrl-s");
    // `w.input` draws before the editor has heard of the key, and that frame takes the text back.
    let typed = |cx: &mut TestAppContext, text: &str| {
        for c in text.chars() {
            let key = Keystroke { key: c.to_string(), key_char: Some(c.to_string()), ..Keystroke::default() };
            cx.update_window(window, |_, w, cx| w.dispatch_keystroke(key, cx)).expect("type");
            frame(cx, window);
        }
    };
    typed(cx, "sec-");
    let selected = |cx: &mut TestAppContext| editor.read_with(cx, |e, cx| e.text_state(EditorText::Pretty).read(cx).selected_range());
    assert_eq!(shown(cx, &editor).len(), REQ.replace("\r\n", "\n").len(), "typed into the search field, not the text");
    press(cx, next);
    let first = selected(cx);
    assert_eq!(&shown(cx, &editor)[first.clone()], "Sec-", "from the search field to the match");
    press(cx, "ctrl-s");
    typed(cx, "e");
    press(cx, next);
    let a = selected(cx);
    press(cx, next);
    let b = selected(cx);
    press(cx, "ctrl-,");
    assert!(b.start > a.start && selected(cx) == a, "on to the next and back: {a:?} {b:?}");
}
