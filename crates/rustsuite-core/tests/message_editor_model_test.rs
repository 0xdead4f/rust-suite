use rustsuite_core::core::{BodyEncodingKind, Bytes, HttpMessage, HttpService, LogEntry, MessageSink, Settings, SuiteContext};
use rustsuite_core::ui::{
    ControlView, Convert, ConvertKind, EditorAction, EditorActionOutcome, EditorMenuEntry, EditorMenuEnv, EditorText, Eol, HexView, LineGutter, MenuAccel, MessageActions,
    MessageEditorModel, SearchOptions, SearchWindow, SettingsEffect, SyntaxColour, SyntaxRun, TextCharset, Unbuilt, drill_decode, find_item, hide_header_lines, line_end_marks,
    restore_header_lines, syntax_runs,
};
use std::sync::{Arc, Mutex};

const REQ: i32 = MessageEditorModel::REQUEST;
const RESP: i32 = MessageEditorModel::RESPONSE;

fn msg(text: &str) -> HttpMessage {
    HttpMessage::new(Bytes::bytes(text))
}

fn msg_bytes(head: &str, body: &[u8]) -> HttpMessage {
    let mut raw = Bytes::bytes(head);
    raw.extend_from_slice(body);
    HttpMessage::new(raw)
}

fn labels(menu: &[EditorMenuEntry]) -> Vec<String> {
    menu.iter().map(|e| e.label().unwrap_or("-").to_string()).collect()
}

fn context() -> Arc<SuiteContext> {
    Settings::in_memory();
    SuiteContext::new()
}

fn with_selection(s: &str) -> EditorMenuEnv {
    EditorMenuEnv { selection: s.to_string(), ..Default::default() }
}

/// As the UI tells an edit of the Pretty text.
fn edit(ed: &mut MessageEditorModel, start: usize, end: usize, new: &str) {
    let mut text = ed.pretty_text().to_string();
    text.replace_range(start..end, new);
    ed.replacing(EditorText::Pretty, start, end, new);
    ed.on_edit(EditorText::Pretty, text);
}

#[test]
fn convert_functions() {
    let utf8 = TextCharset::UTF8;
    assert_eq!(Convert::url_decode("%u0041%41%zz", utf8), b"AA%zz");
    assert_eq!(Convert::url_decode("%C3%A9+%", utf8), "é+%".as_bytes(), "+ stays");
    assert_eq!(Convert::url_decode("é%ud83d%ude00%ff", utf8), b"\xc3\xa9\xf0\x9f\x98\x80\xff", "a surrogate pair is one character, %XX one byte");
    assert_eq!(Convert::url_encode("a b&é-._".as_bytes(), true), "a%20b%26%c3%a9-._");
    assert_eq!(Convert::url_encode_key_u("aé"), "a%u00e9");
    assert_eq!(Convert::url_encode(b"a", false), "%61");
    assert_eq!(Convert::url_encode_all_u("a"), "%u0061");
    assert_eq!(Convert::html_encode_key("&<>\"'"), "&amp;&lt;&gt;&quot;&#39;");
    assert_eq!(Convert::html_encode_all("a😀"), "&#97;&#55357;&#56832;", "one entity a UTF-16 unit");
    assert_eq!(Convert::html_encode_hex("a"), "&#x61;");
    assert_eq!(Convert::html_decode("&&lt;&#x41;&nbsp;&LT;"), "&<A\u{a0}&LT;");
    assert_eq!(Convert::base64_decode("YW Jj").as_deref(), Some(&b"abc"[..]), "MIME skips the space");
    assert_eq!(Convert::base64_decode("YQ=").as_deref(), Some(&b"a"[..]), "short of padding");
    assert_eq!(Convert::base64_decode("YQ==YQ"), None, "nothing follows the padding");
    assert_eq!(Convert::base64_url_decode("YWJj-_").as_deref(), Some(&b"abc\xfb"[..]), "URL-safe, padded, trailing bits ignored");
    assert_eq!(Convert::base64_url_decode("YW+j"), None, "'+' is not URL-safe");
    assert_eq!(Convert::construct_js("ab"), "String.fromCharCode(97,98)");
    assert_eq!(Convert::construct_mysql("ab"), "CHAR(97,98)");
    assert_eq!(Convert::construct_mssql("ab"), "CHAR(97)+CHAR(98)");
    assert_eq!(Convert::construct_oracle("ab"), "CHR(97)||CHR(98)");
    for s in ["", "a", "ab", "abc", "Grüße & <tags>", "x\u{ff}y", "日本 é"] {
        for cs in [utf8, TextCharset::Latin1] {
            use ConvertKind as K;
            for (encode, decode) in [
                (K::UrlEncodeKey, K::UrlDecode),
                (K::UrlEncodeAll, K::UrlDecode),
                (K::UrlEncodeAllU, K::UrlDecode),
                (K::Base64Encode, K::Base64Decode),
                (K::Base64UrlEncode, K::Base64UrlDecode),
            ] {
                let encoded = String::from_utf8(encode.apply(s, cs).expect("encodes")).expect("ASCII");
                assert_eq!(decode.apply(&encoded, cs), Some(cs.encode(s)), "{encode:?} of {s:?} in {cs:?}");
            }
        }
        assert_eq!(Convert::html_decode(&Convert::html_encode_all(s)), s, "html {s:?}");
        assert_eq!(Convert::html_decode(&Convert::html_encode_key(s)), s, "html key {s:?}");
    }
    assert_eq!(Convert::base64_encode("日本"), "5pel5pys", "UTF-8, as Latin-1 has no bytes for it");
    assert_eq!(ConvertKind::Base64Decode.apply("!!!", utf8), Some(Vec::new()), "MIME skips what is not Base64");
    assert_eq!(ConvertKind::Base64UrlDecode.apply("a", utf8), None, "a decode that throws leaves the text");
}

#[test]
fn a_message_is_read_in_the_charset_it_declares_when_its_bytes_are_valid_there() {
    let head = |cs: &str| format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset={cs}\r\n\r\n");
    let latin = msg_bytes(&head("ISO-8859-1"), &[0x80]);
    assert_eq!(TextCharset::of(&latin), TextCharset::Latin1);
    assert!(MessageEditorModel::text_of(&latin).ends_with('\u{80}'), "Latin-1 is not windows-1252");
    let cp = msg_bytes(&head("windows-1252"), &[0x80]);
    assert!(MessageEditorModel::text_of(&cp).ends_with('€'), "windows-1252 as declared");
    let bad = msg_bytes(&head("utf-8"), &[0xC3, 0x28]);
    assert_eq!(TextCharset::of(&bad), TextCharset::Latin1, "invalid UTF-8 falls back");
    let good = msg_bytes(&head("utf-8"), "\u{feff}é".as_bytes());
    assert!(MessageEditorModel::text_of(&good).ends_with("\u{feff}é"), "a BOM is kept");
    assert_eq!(TextCharset::of(&msg_bytes(&head("us-ascii"), &[0x80])), TextCharset::Latin1, "ASCII needs 7-bit bytes");
    assert_eq!(TextCharset::of(&msg_bytes(&head("us-ascii"), b"x")), TextCharset::Ascii);
    assert_eq!(TextCharset::Ascii.encode("aé"), "aé".as_bytes(), "a char the charset cannot hold goes in as UTF-8");
    assert_eq!(TextCharset::for_name("windows-1252").map(|c| c.encode("€\u{3b1}")), Some(vec![0x80, 0xCE, 0xB1]));
    let wide = msg_bytes(&head("utf-16"), &[0xFF, 0xFE, 0x41, 0]);
    assert!(MessageEditorModel::text_of(&wide).starts_with("HTTP/1.1 200 OK\r\n"), "a UTF-16 body leaves the head readable");
    assert_eq!(TextCharset::for_name("x-user-defined"), None, "not a Java charset");
    assert_eq!(TextCharset::for_name("no-such-charset"), None);
    assert_eq!(TextCharset::of(&msg("HTTP/1.1 200 OK\r\n\r\nx")), TextCharset::UTF8, "none declared");
    assert_eq!(TextCharset::of(&msg("HTTP/1.1 200 OK\r\n\r\n\u{ff}")), TextCharset::Latin1, "none declared, no UTF-8");

    let (text, ends) = Eol::split("a\r\nb\rc\n\r");
    assert_eq!((text.as_str(), ends.as_slice()), ("a\nb\nc\n\n", &[Eol::CrLf, Eol::Cr, Eol::Lf, Eol::Cr][..]));
    assert_eq!(Eol::join(&text, &ends), "a\r\nb\rc\n\r");
    assert_eq!(Eol::lf("a\r\nb\rc"), "a\nb\nc");
}

#[test]
fn links_resolve_as_a_browser_resolves_them_and_curl_reproduces_the_request() {
    let base = "https://a.test/dir/page?x=1";
    for (r, want) in [
        ("/abs", "https://a.test/abs"),
        ("rel", "https://a.test/dir/rel"),
        ("../up", "https://a.test/up"),
        ("?q=2", "https://a.test/dir/page?q=2"),
        (".", "https://a.test/dir/"),
        ("//cdn.test/x.js", "https://cdn.test/x.js"),
        ("http://o.test/", "http://o.test/"),
        ("a|b", "https://a.test/dir/a|b"),
        ("http://[bad", "http://[bad"),
    ] {
        assert_eq!(MessageActions::resolve(base, r), want, "{r}");
    }
    let resp = msg("HTTP/1.1 200 OK\r\n\r\n<a href=\"/x\">x</a><img SRC = 'y.png'><a href='javascript:go()'>j</a>\
         <form action=\"/x\"><a href=\"#top\">t</a><a href=\"mailto:a@b\">m</a>");
    assert_eq!(MessageActions::links_in(&resp, base), "https://a.test/x\nhttps://a.test/dir/y.png");

    let svc = HttpService::new("x.test", 443, true);
    let get = msg("GET /a?b=1 HTTP/1.1\r\nHost: x.test\r\n\r\n");
    assert_eq!(MessageActions::curl(Some(&svc), &get), "curl -i -s -k -X 'GET' -H 'Host: x.test' 'https://x.test/a?b=1'");
    let post = msg("POST / HTTP/1.1\r\nHost: x.test\r\nContent-Length: 5\r\nX-Q: it's\r\n\r\na'b=c");
    assert_eq!(MessageActions::curl(Some(&svc), &post), "curl -i -s -k -X 'POST' -H 'Host: x.test' -H 'X-Q: it'\\''s' --data-raw 'a'\\''b=c' 'https://x.test/'");
    let utf8 = msg_bytes("POST /é HTTP/1.1\r\n\r\n", "{\"n\":\"Zoë 日\"}".as_bytes());
    assert_eq!(
        MessageActions::curl(Some(&svc), &utf8),
        "curl -i -s -k -X 'POST' --data-raw '{\"n\":\"Zoë 日\"}' $'https://x.test/\\xe9'",
        "UTF-8 reads as text, other bytes as escapes"
    );
    let binary = msg_bytes("POST / HTTP/1.1\r\n\r\n", b"a'\\\xff\x1b\r\n");
    assert_eq!(MessageActions::curl(Some(&svc), &binary), "curl -i -s -k -X 'POST' --data-raw $'a\\x27\\x5c\\xff\\x1b\\x0d\\x0a' 'https://x.test/'");
    let zero = msg_bytes("POST / HTTP/1.1\r\n\r\n", b"a\0%");
    assert_eq!(MessageActions::curl(Some(&svc), &zero), "curl -i -s -k -X 'POST' --data-binary @<(printf 'a\\x00\\x25') 'https://x.test/'", "no argument can hold a NUL");
    assert_eq!(MessageActions::request_in_browser(Some(&svc), Some(&get)), Ok(Some("https://x.test/a?b=1".to_string())));
    assert_eq!(MessageActions::request_in_browser(Some(&svc), Some(&post)), Err("Only GET requests can be opened in a browser. This request uses POST.".to_string()));
    assert_eq!(MessageActions::response_real_url(Some(&svc), Some(&get)).as_deref(), Some("https://x.test/a?b=1"));
}

// Every settings-dependent case is here: the test store is shared by the whole process.
#[test]
fn the_settings_choose_views_inspector_widgets_and_search_options() {
    let ctx = context();
    let s = ctx.settings();
    s.set("editor.response.order", "Raw|Hex|Bogus|Pretty");
    s.set("editor.response.raw.show", "false");
    s.set("editor.response.headers.show", "true");
    s.set("editor.response.headers.wrap", "true");
    let mut ed = MessageEditorModel::new(Some(ctx.clone()), RESP, false);
    assert_eq!(ed.views(), ["Raw", "Hex", "Pretty", "Render", "Headers"], "stored order first, unknown dropped, Raw forced on");
    assert!(ed.view_wrap("Headers") && !ed.view_wrap("Raw"));
    assert_eq!(ed.selected_view(), Some("Raw"));
    assert!(!ed.apply_view_settings(), "unchanged settings leave the tabs");
    ed.select_view("pretty");
    s.set("editor.response.hex.show", "false");
    assert!(ed.apply_view_settings());
    assert_eq!(ed.views(), ["Raw", "Pretty", "Render", "Headers"]);
    assert_eq!(ed.selected_view(), Some("Pretty"), "the chosen view is kept");

    s.set("inspector.order", "Response headers|Request headers");
    s.set("inspector.request-headers.open", "true");
    s.set("inspector.request-cookies.show", "false");
    let mut resp = MessageEditorModel::new(Some(ctx.clone()), RESP, false);
    resp.set_message(None, Some(msg("HTTP/1.1 200 OK\r\nA: 1\r\n\r\n")), Some(msg("GET /?q=1 HTTP/1.1\r\nCookie: c=1\r\n\r\n")));
    let titles: Vec<_> = resp.inspector_sections(None).iter().map(|s| (s.title, s.open)).collect();
    assert_eq!(
        titles,
        [("Response headers", false), ("Request headers", true), ("Request attributes", false), ("Request query parameters", false)],
        "stored order, hidden widgets left out, empty sections left out"
    );
    resp.set_inspector_open("Request headers", false);
    assert!(!resp.inspector_sections(None)[1].open, "opened or closed by hand outranks the setting");

    assert!(!resp.search_option("editor.search.regex"));
    s.set("editor.search.regex", "true");
    resp.set_message(None, Some(msg("HTTP/1.1 200 OK\r\n\r\nid=12&uid=345")), None);
    resp.select_view("Raw");
    assert_eq!(resp.set_search_text(r"id=\d+").label, "2 highlights", "the regex option is read");
    s.set("editor.search.autoScroll", "true");
    assert_eq!(resp.scroll_to_first_match(), Some(19), "auto-scroll to the first match");
    s.set("editor.search.regex", "false");
    s.set("editor.search.autoScroll", "false");

    s.set("editor.display.prettyByDefault", "false");
    let json = msg("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n{\"a\":1}");
    assert_eq!(resp.pretty_text_of(&json), MessageEditorModel::text_of(&json), "not pretty printed");
    s.set("editor.display.prettyByDefault", "true");
    assert!(resp.pretty_text_of(&json).ends_with("{\n  \"a\":1\n}"));

    s.set("sidepanel.position", "left");
    assert_eq!(resp.dock_side(), rustsuite_core::ui::DockSide::Left);
    s.set("sidepanel.position", "right");
}

#[test]
fn an_editable_request_beside_an_empty_response_lists_every_request_section() {
    let resp = MessageEditorModel::new(None, RESP, false);
    let req = msg("GET /a?q=1 HTTP/1.1\r\nHost: x\r\nCookie: c=1\r\n\r\n");
    let sections = resp.inspector_sections(Some((&req, true)));
    let titles: Vec<_> = sections.iter().map(|s| s.title).collect();
    assert_eq!(titles, ["Request attributes", "Request query parameters", "Request body parameters", "Request cookies", "Request headers"], "the empty body section too");
    assert_eq!(sections[0].rows, [["Method".to_string(), "GET".to_string()], ["Path".to_string(), "/a".to_string()]]);
    assert_eq!(sections[1].rows, [["q".to_string(), "1".to_string()]]);
    assert!(sections[2].rows.is_empty());
    let read_only: Vec<_> = resp.inspector_sections(Some((&req, false))).iter().map(|s| s.title).collect();
    assert!(!read_only.contains(&"Request body parameters"), "an empty section is left out beside a read-only request");
    assert!(MessageEditorModel::new(None, RESP, false).inspector_sections(None).is_empty(), "nothing to describe");
    let mut sent = MessageEditorModel::new(None, RESP, false);
    sent.set_message(None, Some(msg("HTTP/1.1 200 OK\r\n\r\n")), Some(msg("GET /old HTTP/1.1\r\n\r\n")));
    assert_eq!(sent.inspector_sections(Some((&req, true)))[0].rows[1], ["Path".to_string(), "/a".to_string()], "the request being edited, not the one sent");
    assert_eq!(drill_decode("a+b%3D%C3%A9"), "a b=é", "URLDecoder reads UTF-8");
    assert_eq!(drill_decode("100%"), "100%", "an incomplete escape leaves the value");
}

fn colour_at(runs: &[SyntaxRun], at: usize) -> Option<SyntaxColour> {
    runs.iter().find(|(r, _)| r.contains(&at)).map(|(_, c)| *c)
}

#[test]
fn colouring_marks_names_pairs_and_json_parts() {
    let text = "POST /p?a=1&b HTTP/1.1\nHost: x\nCookie: c=1; d=2\nContent-Type: application/x-www-form-urlencoded\n\nk=v&w";
    let m = msg(&text.replace('\n', "\r\n"));
    let runs = syntax_runs(text, &m, true).expect("coloured").flatten();
    let at = |piece: &str, k: usize| colour_at(&runs, text.find(piece).expect(piece) + k);
    assert_eq!(at("POST", 0), Some(SyntaxColour::Text), "the start line is plain");
    assert_eq!(at("a=1", 0), Some(SyntaxColour::Param), "query name");
    assert_eq!(at("a=1", 1), Some(SyntaxColour::Text), "'=' stays plain");
    assert_eq!(at("a=1", 2), Some(SyntaxColour::Value), "query value");
    assert_eq!(at("&b ", 1), Some(SyntaxColour::Param), "a name alone");
    assert_eq!(at("Host", 0), Some(SyntaxColour::Name), "header name");
    assert_eq!(at("c=1", 0), Some(SyntaxColour::Param), "cookie name");
    assert_eq!(at("d=2", 2), Some(SyntaxColour::Value), "cookie value");
    assert_eq!(at("k=v", 2), Some(SyntaxColour::Value), "form body value");
    assert_eq!(at("&w", 1), Some(SyntaxColour::Param), "form body name");

    let text = "HTTP/1.1 200 OK\nContent-Type: application/json\n\n{\"k\":\"v1\",\"n\":-1.5e3}";
    let m = msg(&text.replace('\n', "\r\n"));
    let runs = syntax_runs(text, &m, true).expect("coloured").flatten();
    let at = |piece: &str| colour_at(&runs, text.find(piece).expect(piece));
    assert_eq!(at("\"k\""), Some(SyntaxColour::Name), "a key");
    assert_eq!(at("\"v1\""), Some(SyntaxColour::String), "a string value");
    assert_eq!(at("1\""), Some(SyntaxColour::String), "digits in a string are string");
    assert_eq!(at("-1.5e3"), Some(SyntaxColour::Number), "a number");

    let text = "HTTP/1.1 200 OK\n\n<a href=\"x\" b=c><!-- note -->";
    let runs = syntax_runs(text, &msg(text), true).expect("coloured").flatten();
    let at = |piece: &str, k: usize| colour_at(&runs, text.find(piece).expect(piece) + k);
    assert_eq!(at("<a", 1), Some(SyntaxColour::Tag));
    assert_eq!(at("href", 0), Some(SyntaxColour::Param));
    assert_eq!(at("\"x\"", 0), Some(SyntaxColour::Text), "the quotes stay plain");
    assert_eq!(at("\"x\"", 1), Some(SyntaxColour::Value));
    assert_eq!(at("b=c", 2), Some(SyntaxColour::Value), "an unquoted value");
    assert_eq!(at("<!--", 5), Some(SyntaxColour::Comment));

    let plain = syntax_runs(text, &msg(text), false).expect("plain").flatten();
    assert_eq!(plain, [(0..text.len(), SyntaxColour::Text)], "highlighting off");
    let huge = "x".repeat(MessageEditorModel::MAX_DECORATE_CHARS + 1);
    assert!(syntax_runs(&huge, &msg(&huge), true).is_none(), "too long to colour");
}

#[test]
fn a_hex_cell_takes_the_low_byte_of_what_is_typed() {
    let mut ed = MessageEditorModel::new(None, REQ, true);
    ed.set_message(None, Some(msg("GET / HTTP/1.1\r\n\r\n")), None);
    for (typed, want) in [("ff", 0xFF), ("-1", 0xFF), ("100", 0x00), (" 4aff ", 0xFF), ("41", 0x41)] {
        assert!(ed.hex_commit(0, 1, typed), "{typed}");
        assert_eq!(ed.bytes()[0], want, "{typed}");
    }
    assert!(!ed.hex_commit(0, 1, "zz"), "not hex");
    assert_eq!(ed.bytes()[0], 0x41, "left unchanged");
    assert!(!ed.hex_commit(5, 1, "00"), "no byte there: the message never grows");
    assert_eq!(HexView::value_at(b"AB\x01", 0, 0), "00000000");
    assert_eq!(HexView::value_at(b"AB\x01", 0, 3), "01");
    assert_eq!(HexView::value_at(b"AB\x01", 0, 17), "AB.");
    assert_eq!(HexView::value_at(b"AB\x01", 0, 4), "");
    assert_eq!(HexView::column_name(16), "f");
    assert_eq!(HexView::row_count(17), 2);
    assert!(!HexView::is_cell_editable(true, 3, 0, 4) && HexView::is_cell_editable(true, 3, 0, 3));
}

#[test]
fn the_text_views_fill_lazily_and_write_back_with_the_messages_line_ends() {
    let mut ed = MessageEditorModel::new(None, REQ, true);
    assert_eq!(ed.views(), ["Pretty", "Raw", "Hex"]);
    ed.set_message(None, Some(msg("GET / HTTP/1.1\r\nHost: a\r\n\r\n")), None);
    assert_eq!(ed.pretty_text(), "GET / HTTP/1.1\nHost: a\n\n", "the Pretty document holds LF");
    assert_eq!(ed.pretty_ends(), [Eol::CrLf; 3]);
    assert_eq!(ed.raw_text(), "", "Raw is filled when it is chosen");
    ed.on_edit(EditorText::Pretty, "GET /x HTTP/1.1\nHost: a\n\n".to_string());
    assert_eq!(Bytes::str(ed.bytes()), "GET /x HTTP/1.1\r\nHost: a\r\n\r\n", "CRLF put back");
    let rev = ed.raw_rev();
    ed.select_view("raw");
    assert_eq!(ed.active_text(), EditorText::Raw);
    assert_eq!(ed.raw_text(), "GET /x HTTP/1.1\r\nHost: a\r\n\r\n");
    assert!(ed.raw_rev() > rev, "the UI is told to reload Raw");
    ed.on_edit(EditorText::Raw, "GET /y HTTP/1.1\r\n\r\n".to_string());
    assert_eq!(Bytes::str(ed.bytes()), "GET /y HTTP/1.1\r\n\r\n");

    let mut ro = MessageEditorModel::new(None, RESP, false);
    ro.set_message(None, Some(msg("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n{\"a\":1}")), None);
    assert!(ro.pretty_text().ends_with("{\n  \"a\":1\n}"), "a read-only message is pretty printed");
    assert_eq!(ro.pretty_numbers(), Some(&[1, 2, 3, 4, 0, 0][..]), "lines the formatting added have no number");
    let lines = LineGutter::lines(ro.pretty_text());
    assert_eq!(lines, 6);
    let shown: Vec<_> = (0..lines).map(|i| LineGutter::number(ro.pretty_numbers(), lines, i)).collect();
    assert_eq!(shown, [1, 2, 3, 4, 0, 0]);
    assert_eq!(LineGutter::number(Some(&[1, 0]), 3, 2), 3, "numbers that do not fit number every line");
    assert_eq!(LineGutter::digits(ro.pretty_numbers(), lines), 2, "two digits of room at least");
    assert_eq!(LineGutter::digits(None, 1000), 4);
    assert_eq!(LineGutter::lines("a\rb\nc"), 2, "a lone CR starts no line");
    assert!(ro.render_html().contains("{\"a\":1}"));
    let mut page = MessageEditorModel::new(None, RESP, false);
    page.set_message(None, Some(msg("HTTP/1.1 200 OK\r\n\r\n<p>x<script>evil()</script><img src=\"https://t.test/i\"></p>")), None);
    assert_eq!(page.render_html(), "<p>x<img ></p>", "scripts and remote sources are taken out");
    page.set_message(None, Some(msg_bytes("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\n\r\n", "<p>café</p>".as_bytes())), None);
    assert_eq!(page.render_html(), "<p>café</p>", "in the charset declared");
    page.set_message(None, Some(msg_bytes("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-16le\r\n\r\n", b"h\0i\0")), None);
    assert_eq!(page.render_html(), "hi");
    page.set_message(None, Some(msg("HTTP/1.1 200 OK\r\nContent-Type: text/csv\r\n\r\na;<b>\nc;&d")), None);
    assert_eq!(page.render_html(), "<pre>a;&lt;b>\nc;&amp;d</pre>", "what is no page keeps its lines");

    let mut toggled = MessageEditorModel::new(None, REQ, true);
    toggled.set_message(None, Some(msg("GET /p?a=1 HTTP/1.1\r\nHost: h\r\n\r\n")), None);
    toggled.toggle_method();
    assert_eq!(Bytes::str(toggled.bytes()), "POST /p HTTP/1.1\r\nHost: h\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: 3\r\n\r\na=1");
    toggled.toggle_method();
    assert_eq!(Bytes::str(toggled.bytes()), "GET /p?a=1 HTTP/1.1\r\nHost: h\r\n\r\n");
    assert!(toggled.paste_url_as_request("nope nope").is_err());
    let svc = toggled.paste_url_as_request(" https://b.test:8443/q ").expect("a URL");
    assert_eq!(svc.map(|s| s.url()).as_deref(), Some("https://b.test:8443"));
    assert_eq!(Bytes::str(toggled.bytes()), "GET /q HTTP/1.1\r\nHost: b.test:8443\r\n\r\n");
}

#[test]
fn pretty_edits_leave_the_other_line_ends_and_type_crlf_in_the_head_only() {
    let body = "--b\r\nX: 1\r\n\r\none\ntwo\rthree\n--b--\r\n";
    let mut ed = MessageEditorModel::new(None, REQ, true);
    ed.set_message(None, Some(msg(&format!("POST / HTTP/1.1\r\nHost: a\r\n\r\n{body}"))), None);
    edit(&mut ed, 6, 6, "x");
    assert_eq!(Bytes::str(ed.bytes()), format!("POST /x HTTP/1.1\r\nHost: a\r\n\r\n{body}"), "the body keeps its mixed line ends");

    let host = ed.pretty_text().find("\n\n").expect("the end of the head");
    edit(&mut ed, host, host, "\n");
    edit(&mut ed, host + 1, host + 1, "X: 1");
    assert_eq!(Bytes::str(ed.bytes()), format!("POST /x HTTP/1.1\r\nHost: a\r\nX: 1\r\n\r\n{body}"), "a line typed in the head ends in CRLF");
    let one = ed.pretty_text().find("one").expect("the part") + 3;
    edit(&mut ed, one, one, "\n1");
    assert!(Bytes::str(ed.bytes()).ends_with("\r\n\r\none\n1\ntwo\rthree\n--b--\r\n"), "in the body it ends as the line it splits");

    let shown = ed.pretty_text().to_string();
    let before = ed.bytes().to_vec();
    edit(&mut ed, 0, shown.len(), "GET /y HTTP/1.1\r\nHost: b\r\n\r\na\nb\r\n");
    assert_eq!(Bytes::str(ed.bytes()), "GET /y HTTP/1.1\r\nHost: b\r\n\r\na\nb\r\n", "pasted line ends stay as they are");
    let pasted = ed.pretty_text().len();
    edit(&mut ed, 0, pasted, &shown);
    assert_eq!(Bytes::str(ed.bytes()), Bytes::str(&before), "an undo gives the line ends back");

    let mut empty = MessageEditorModel::new(None, REQ, true);
    edit(&mut empty, 0, 0, "POST / HTTP/1.1\nHost: a\n\nl1\nl2");
    assert_eq!(Bytes::str(empty.bytes()), "POST / HTTP/1.1\r\nHost: a\r\n\r\nl1\nl2", "text pasted into an empty editor");
}

#[test]
fn enter_in_a_body_ends_as_the_line_it_splits() {
    let req = "POST / HTTP/1.1\r\nHost: a\r\n\r\n--b\r\nX: 1\r\n\r\nv\r\n--b--";
    let mut ed = MessageEditorModel::new(None, REQ, true);
    ed.set_message(None, Some(msg(req)), None);
    ed.select_view("Raw");
    let first = req.find("--b").expect("the first body line") + 3;
    assert_eq!(ed.typed_line_end(EditorText::Raw, first..first), "\r\n", "the first body line ends in CRLF");
    assert_eq!(ed.typed_line_end(EditorText::Raw, req.len()..req.len()), "\r\n", "the last line has no end: as the line above");

    ed.select_view("Pretty");
    let first = ed.pretty_text().find("--b").expect("the first body line") + 3;
    edit(&mut ed, first, first, "\n");
    assert_eq!(Bytes::str(ed.bytes()), req.replacen("--b\r\n", "--b\r\n\r\n", 1), "the same in Pretty");

    ed.set_message(None, Some(msg("POST / HTTP/1.1\r\n\r\n{}")), None);
    ed.select_view("Raw");
    let end = ed.raw_text().len();
    assert_eq!(ed.typed_line_end(EditorText::Raw, end..end), "\n", "a body of one line gets an LF");
}

#[test]
fn text_outside_latin_1_goes_out_as_utf_8() {
    let mut ed = MessageEditorModel::new(None, REQ, true);
    let head = "POST / HTTP/1.1\r\nHost: a\r\n\r\n";
    ed.set_message(None, Some(msg(&format!("{head}q=1"))), None);
    ed.select_view("Raw");
    for text in ["q=é", "q=日本", "q=é日"] {
        ed.on_edit(EditorText::Raw, format!("{head}{text}"));
        assert_eq!(ed.bytes(), format!("{head}{text}").as_bytes(), "{text}: no charset declared");
        assert!(MessageEditorModel::text_of(ed.message()).ends_with(text), "{text}: read back as it was typed");
    }
    ed.set_message(None, Some(msg_bytes(head, &[0xFF, 0xFE])), None);
    ed.on_edit(EditorText::Raw, format!("{head}\u{ff}\u{fe}日"));
    assert!(ed.bytes().ends_with(&[0xFF, 0xFE, 0xE6, 0x97, 0xA5]), "bytes that are no UTF-8 stay");

    ed.set_message(None, Some(msg_bytes(head, b"\xff\xc3\xa9")), None);
    ed.on_edit(EditorText::Raw, format!("{head}\u{c3}\u{a9}"));
    ed.on_edit(EditorText::Raw, format!("{head}\u{c3}\u{a9}x"));
    assert!(ed.bytes().ends_with(b"\r\n\xc3\xa9x"), "what stays UTF-8 alone is not read anew while the text is on show");

    let declared = "POST / HTTP/1.1\r\nContent-Type: text/plain; charset=windows-1252\r\n\r\n";
    ed.set_message(None, None, None);
    for text in ["€", "€α", "€αx"] {
        ed.on_edit(EditorText::Raw, format!("{declared}{text}"));
    }
    assert!(ed.bytes().ends_with(b"\r\n\x80\xce\xb1x"), "a declared charset is kept to, but for what it cannot hold");
}

#[test]
fn an_editor_of_both_kinds_is_titled_by_what_it_shows() {
    let mut ed = MessageEditorModel::new(None, REQ | RESP, true);
    assert_eq!(ed.title(), "Request");
    ed.set_message(None, Some(msg("HTTP/1.1 200 OK\r\n\r\n")), None);
    assert_eq!(ed.title(), "Response");
    ed.set_message(None, Some(msg("GET / HTTP/1.1\r\n\r\n")), None);
    assert_eq!(ed.title(), "Request");
}

#[test]
fn the_search_follows_the_text() {
    let mut ed = MessageEditorModel::new(None, RESP, false);
    ed.set_search_text("hit");
    ed.set_message(None, Some(msg("HTTP/1.1 200 OK\r\n\r\nhit one, hit two")), None);
    assert_eq!((ed.highlights().label.as_str(), ed.highlights().matches.len()), ("2 highlights", 2));
    assert_eq!(ed.highlight_matches(1).select, Some((17, 20)), "the arrow goes to the first of them");
    ed.set_message(None, Some(msg("HTTP/1.1 200 OK\r\n\r\nnone")), None);
    assert_eq!((ed.highlights().label.as_str(), ed.highlights().matches.len()), ("0 highlights", 0));

    let mut ed = MessageEditorModel::new(None, REQ, true);
    ed.set_message(None, Some(msg("GET /hit HTTP/1.1\r\nA: hit\r\nB: hit\r\n\r\n")), None);
    ed.set_search_text("hit");
    ed.highlight_matches(1);
    let end = ed.pretty_text().len();
    edit(&mut ed, end, end, "hit");
    assert_eq!(ed.highlights().label, "4 highlights");
    let third = ed.highlight_matches(1).select;
    assert_eq!(third, ed.highlights().matches.get(2).copied(), "an edit does not lose the place");
    ed.select_view("Raw");
    assert_eq!(ed.highlights().text, EditorText::Raw, "in the view on show");
}

#[test]
fn the_search_steps_through_matches() {
    let mut ed = MessageEditorModel::new(None, REQ, true);
    ed.set_message(None, Some(msg("GET /a HTTP/1.1\r\nX: a\r\n\r\n")), None);
    assert_eq!(ed.set_search_text("a").label, "2 highlights");
    assert_eq!(ed.highlight_matches(1).select, Some((19, 20)), "next");
    assert_eq!(ed.highlight_matches(1).select, Some((5, 6)), "wraps round");
    assert_eq!(ed.highlight_matches(-1).select, Some((19, 20)), "previous wraps round");
    assert_eq!(ed.set_search_text("zz").label, "0 highlights");
    assert_eq!(ed.set_search_text("X").label, "1 highlight");
    assert_eq!(ed.highlight(Some("x: A")), Some(16), "any case, caret at the first place");
    assert_eq!(ed.search_text(), "x: A");
    assert_eq!(MessageEditorModel::selection_label(3), "Selection: 3 (0x3)");
    assert_eq!(MessageEditorModel::selection_label(0), "");
    assert_eq!(ed.hover_tip("a%3Cb", true).as_deref(), Some("<html><b>Decoded:</b> a&lt;b</html>"));
    assert_eq!(ed.hover_tip("a%3Cb", false), None, "the pointer is not on the selection");
}

#[test]
fn the_search_window_keeps_entries_the_term_is_in() {
    let ctx = context();
    let svc = HttpService::new("s.test", 443, true);
    let a = Arc::new(LogEntry::new("proxy", svc.clone(), msg("GET /one HTTP/1.1\r\nHost: s.test\r\n\r\n")));
    a.set_response(msg("HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nNeedle"));
    let b = Arc::new(LogEntry::new("repeater", svc, msg("GET /two HTTP/1.1\r\nHost: s.test\r\n\r\n")));
    ctx.store().add(&a);
    ctx.store().add(&b);
    let o = SearchOptions::default();
    let (kept, searched) = SearchWindow::run(&ctx, "needle", &o).expect("a search");
    assert_eq!((kept.len(), searched), (1, Some(2)), "any case by default");
    assert_eq!(SearchWindow::row_values(&kept[0]), ["proxy", "https://s.test", "/one", "200", "44"]);
    let (kept, _) = SearchWindow::run(&ctx, "needle", &SearchOptions { case_sensitive: true, ..o }).expect("a search");
    assert!(kept.is_empty(), "case sensitive");
    let (kept, _) = SearchWindow::run(&ctx, "needle", &SearchOptions { negative: true, ..o }).expect("a search");
    assert_eq!(kept.len(), 1, "negative");
    assert_eq!(kept[0].tool(), "repeater");
    let (kept, _) = SearchWindow::run(&ctx, "/t[wx]o", &SearchOptions { regex: true, ..o }).expect("a search");
    assert_eq!(kept.len(), 1, "regex");
    let (kept, _) = SearchWindow::run(&ctx, "needle", &SearchOptions { response_body: false, ..o }).expect("a search");
    assert!(kept.is_empty(), "the body is not searched");
    assert_eq!(SearchWindow::run(&ctx, "(", &SearchOptions { regex: true, ..o }).err().as_deref(), Some("Invalid regex: ("));
    assert_eq!(SearchWindow::run(&ctx, "", &o).expect("nothing").1, None, "an empty term looks at nothing");
    assert_eq!(SearchWindow::count_label(1), "1 result");
    assert!(SearchWindow::should_rerun(&SearchOptions { dynamic_update: true, ..o }, true, 3, 2));
}

#[test]
fn a_viewer_with_a_context_offers_sends() {
    let ctx = context();
    /// What each sink was sent: its name and the caption.
    type Sent = Arc<Mutex<Vec<(String, Option<String>)>>>;
    let got: Sent = Arc::default();
    for t in ["custom tool", "repeater", "intruder"] {
        let (got, name) = (got.clone(), t.to_string());
        let sink: Arc<dyn MessageSink> = Arc::new(move |_: Option<&HttpService>, req: Option<&HttpMessage>, _: Option<&HttpMessage>, cap: Option<&str>| {
            assert!(req.is_some());
            got.lock().unwrap().push((name.clone(), cap.map(str::to_string)));
        });
        ctx.register_sink(t, sink);
    }
    let mut ed = MessageEditorModel::new(Some(ctx), REQ, false);
    ed.set_message(Some(HttpService::new("a.test", 443, true)), Some(msg("GET / HTTP/1.1\r\nHost: a.test\r\n\r\n")), None);
    let env = EditorMenuEnv::default();
    let menu = ed.build_menu(&env);
    assert_eq!(
        labels(&menu),
        [
            "Send to Intruder",
            "Send to Repeater",
            "Send to Custom tool",
            "-",
            "Request in browser",
            "-",
            "Copy",
            "Copy prettified",
            "Save selected text to file",
            "-",
            "Copy URL",
            "Copy as curl command (bash)",
            "Save item",
            "-",
            "Add to site map",
            "-",
            "Message editor documentation",
        ]
    );
    assert_eq!(find_item(&menu, "Send to Repeater").and_then(|i| i.accel.clone()), Some(MenuAccel::Hotkey("Send to Repeater".to_string())));
    assert_eq!(find_item(&menu, "Copy").and_then(|i| i.accel.clone()), Some(MenuAccel::Mask('C')));
    assert_eq!(ed.perform_label("Send to Repeater", &env), Some(EditorActionOutcome::Done));
    assert_eq!(*got.lock().unwrap(), [("repeater".to_string(), None)], "the tool gets the request");
    assert!(ed.perform_label("Request in browser", &env).is_none(), "a submenu is not an item");
    ed.perform_label("Add to site map", &env);
}

/// A tool that takes a pair, such as the repeater, gets both halves of the exchange, even from
/// a response view.
#[test]
fn a_pair_sink_still_receives_both_halves_from_a_response_view() {
    const REQUEST_TEXT: &str = "GET / HTTP/1.1\r\nHost: example.com\r\n\r\n";
    const RESPONSE_TEXT: &str = "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nhi";
    fn text(m: Option<&HttpMessage>) -> Option<String> {
        m.map(|m| Bytes::str(m.raw()))
    }
    type Sent = (Option<String>, Option<String>);
    let ctx = context();
    let got: Arc<Mutex<Vec<Sent>>> = Arc::default();
    let g = got.clone();
    let sink: Arc<dyn MessageSink> = Arc::new(move |_: Option<&HttpService>, req: Option<&HttpMessage>, resp: Option<&HttpMessage>, _: Option<&str>| {
        g.lock().unwrap().push((text(req), text(resp)));
    });
    ctx.register_sink("repeater", sink);
    let mut editor = MessageEditorModel::new(Some(ctx), RESP, false);
    editor.set_message(Some(HttpService::new("example.com", 80, false)), Some(msg(RESPONSE_TEXT)), Some(msg(REQUEST_TEXT)));
    assert!(editor.perform_label("Send to Repeater", &EditorMenuEnv::default()).is_some(), "a \"Send to Repeater\" entry in the menu");
    assert_eq!(*got.lock().unwrap(), [(Some(REQUEST_TEXT.to_string()), Some(RESPONSE_TEXT.to_string()))], "the request and the response sent");
}

#[test]
fn the_menus_actions_do_what_their_items_say() {
    let svc = HttpService::new("a.test", 443, true);
    let mut ed = MessageEditorModel::new(None, REQ, true);
    ed.set_message(Some(svc.clone()), Some(msg("GET /p HTTP/1.1\r\nHost: a\r\n\r\n")), None);
    let none = EditorMenuEnv::default();

    let convert = |menu: &[EditorMenuEntry]| {
        menu.iter().find_map(|e| match e {
            EditorMenuEntry::Submenu { label, enabled, entries } if label == "Convert selection" => Some((*enabled, labels(entries))),
            _ => None,
        })
    };
    assert_eq!(convert(&ed.build_menu(&none)).map(|c| c.0), Some(false), "disabled without a selection");
    let (enabled, groups) = convert(&ed.build_menu(&with_selection("x"))).expect("offered");
    assert!(enabled);
    assert_eq!(groups, ["URL", "HTML", "Base64", "Base64 URL", "Construct string"]);
    let b64 = with_selection("aGk=");
    assert_eq!(ed.perform(&EditorAction::Convert(ConvertKind::Base64Decode), &b64), EditorActionOutcome::ReplaceSelection("hi".into()));
    assert_eq!(ed.perform(&EditorAction::Convert(ConvertKind::Base64UrlDecode), &with_selection("a")), EditorActionOutcome::Done);
    assert_eq!(ed.perform(&EditorAction::Convert(ConvertKind::UrlEncodeAll), &none), EditorActionOutcome::Done, "no selection");

    assert_eq!(ed.perform(&EditorAction::Copy, &none), EditorActionOutcome::Clipboard("GET /p HTTP/1.1\r\nHost: a\r\n\r\n".into()), "the whole text, CRLF put back");
    assert_eq!(ed.perform(&EditorAction::Copy, &with_selection("Host")), EditorActionOutcome::Clipboard("Host".into()));
    assert_eq!(ed.perform(&EditorAction::CopyUrl, &none), EditorActionOutcome::Clipboard("https://a.test/p".into()));
    assert_eq!(ed.perform(&EditorAction::SaveSelectedText, &with_selection("é")), EditorActionOutcome::SaveSelectedText(vec![0xC3, 0xA9]), "in the message's charset");
    assert_eq!(ed.perform(&EditorAction::RequestInBrowser, &none), EditorActionOutcome::OpenUrl("https://a.test/p".into()));
    assert_eq!(ed.perform(&EditorAction::Documentation, &none), EditorActionOutcome::OpenUrl(format!("{}#readme", Unbuilt::PROJECT_URL)));

    assert_eq!(find_item(&ed.build_menu(&none), "URL-encode as you type").and_then(|i| i.checked), Some(false));
    assert_eq!(ed.encode_as_you_type(' ', false), None, "off");
    ed.perform(&EditorAction::ToggleUrlEncodeAsYouType, &none);
    assert_eq!(find_item(&ed.build_menu(&none), "URL-encode as you type").and_then(|i| i.checked), Some(true));
    assert_eq!(ed.encode_as_you_type(' ', false).as_deref(), Some("%20"));
    assert_eq!(ed.encode_as_you_type('é', false).as_deref(), Some("%c3%a9"));
    assert_eq!(ed.encode_as_you_type('a', false), None, "typed as it is");
    assert_eq!(ed.encode_as_you_type('&', true), None, "a modifier held");

    assert_eq!(ed.perform(&EditorAction::ChangeRequestMethod, &none), EditorActionOutcome::MessageChanged);
    assert!(Bytes::str(ed.bytes()).starts_with("POST /p HTTP/1.1\r\n"), "GET became POST");
    let mut form = MessageEditorModel::new(None, REQ, true);
    form.set_message(None, Some(msg("POST / HTTP/1.1\r\nContent-Type: application/x-www-form-urlencoded\r\n\r\na=1")), None);
    assert_eq!(form.perform(&EditorAction::ChangeBodyEncoding(BodyEncodingKind::Json), &none), EditorActionOutcome::MessageChanged);
    assert_eq!(form.pretty_text().rsplit("\n\n").next(), Some("{\"a\":\"1\"}"), "the body is JSON now");

    // A response editor saves its request and its response together.
    let mut resp = MessageEditorModel::new(None, RESP, false);
    resp.set_message(Some(svc), Some(msg("HTTP/1.1 200 OK\r\n\r\n<a href=\"/x\">")), Some(msg("GET /d/ HTTP/1.1\r\n\r\n")));
    assert_eq!(resp.perform(&EditorAction::SaveItem, &none), EditorActionOutcome::SaveItem(Bytes::bytes("GET /d/ HTTP/1.1\r\n\r\n\n\nHTTP/1.1 200 OK\r\n\r\n<a href=\"/x\">")));
    assert_eq!(resp.perform(&EditorAction::CopyLinksInResponse, &none), EditorActionOutcome::Clipboard("https://a.test/x".into()));
    assert!(matches!(resp.perform(&EditorAction::OpenResponseInBrowser, &none), EditorActionOutcome::OpenResponseInBrowser { request: Some(_), response: Some(_), .. }));
}

#[test]
fn pretty_is_filled_again_only_when_the_message_changed() {
    let mut ed = MessageEditorModel::new(None, REQ, true);
    ed.set_message(None, Some(msg("GET / HTTP/1.1\r\nHost: a\r\n\r\n")), None);
    let rev = ed.pretty_rev();
    ed.select_view("Raw");
    ed.select_view("Pretty");
    assert_eq!(ed.pretty_rev(), rev, "the same message: caret and scroll stay");
    ed.select_view("Raw");
    ed.on_edit(EditorText::Raw, "GET / HTTP/1.1\nHost: a\n\n".to_string());
    ed.select_view("Pretty");
    assert_eq!(ed.pretty_ends(), [Eol::Lf; 3], "a change of line ends alone is taken in");
}

#[test]
fn hidden_header_lines_come_out_and_go_back_where_they_were() {
    let names: Vec<String> = ["accept", "sec-fetch-mode"].map(String::from).to_vec();
    let text = "GET / HTTP/1.1\r\nHost: a\r\nAccept: */*\r\nX: 1\r\nsec-fetch-mode: cors\r\n  folded\r\n\r\nAccept: body";
    let (shown, hidden) = hide_header_lines(text, &names);
    assert_eq!(shown, "GET / HTTP/1.1\r\nHost: a\r\nX: 1\r\n\r\nAccept: body", "any case, folds go along, the body is left");
    assert_eq!(hidden, [(2, "Accept: */*\r".to_string()), (3, "sec-fetch-mode: cors\r".to_string()), (3, "  folded\r".to_string())]);
    assert_eq!(restore_header_lines(&shown, &hidden), text, "a round trip is exact");
    assert_eq!(
        restore_header_lines("GET /x HTTP/1.1\r\nHost: b\r\nX: 2\r\n\r\nAccept: body", &hidden),
        "GET /x HTTP/1.1\r\nHost: b\r\nAccept: */*\r\nX: 2\r\nsec-fetch-mode: cors\r\n  folded\r\n\r\nAccept: body",
        "edits in place keep the hidden lines where they stood"
    );
    assert_eq!(restore_header_lines("GET / HTTP/1.1\n\nb", &[(5, "Accept: x".to_string())]), "GET / HTTP/1.1\nAccept: x\n\nb", "a shorter head takes them at its end");
    assert_eq!(restore_header_lines("GET / HTTP/1.1", &[(1, "Accept: x".to_string())]), "GET / HTTP/1.1\nAccept: x", "no blank line: at the end");
    assert_eq!(hide_header_lines("Accept: x\nAccept: y", &names), ("Accept: x".to_string(), vec![(1, "Accept: y".to_string())]), "never the start line");
    assert_eq!(hide_header_lines("GET / HTTP/1.1\nHost: a\n\n", &names).1, [], "nothing named: nothing hidden");
}

#[test]
fn the_eye_hides_headers_in_pretty_and_edits_keep_them() {
    let req = "GET / HTTP/1.1\r\nHost: a\r\nAccept: */*\r\nUser-Agent: u\r\nAccept-Language: en\r\n\r\nbody";
    let mut ed = MessageEditorModel::new(None, REQ, true);
    ed.set_message(None, Some(msg(req)), None);
    assert!(!ed.hides_headers(), "off by default");
    let rev = ed.pretty_rev();
    ed.toggle_hide_headers();
    assert!(ed.hides_headers() && ed.pretty_rev() > rev, "Pretty is filled again");
    assert_eq!(ed.pretty_text(), "GET / HTTP/1.1\nHost: a\nUser-Agent: u\n\nbody");
    assert_eq!(ed.hidden_count(), 2);
    assert_eq!(ed.pretty_numbers(), Some(&[1, 2, 4, 6, 7][..]), "the gutter keeps the message's numbers");
    assert_eq!(Bytes::str(ed.bytes()), req, "hiding is display only");
    assert_eq!(ed.perform(&EditorAction::Copy, &EditorMenuEnv::default()), EditorActionOutcome::Clipboard(req.to_string()), "Copy with no selection copies it all");

    edit(&mut ed, 5, 5, "x");
    edit(&mut ed, 36, 37, "v");
    assert_eq!(Bytes::str(ed.bytes()), "GET /x HTTP/1.1\r\nHost: a\r\nAccept: */*\r\nUser-Agent: v\r\nAccept-Language: en\r\n\r\nbody", "an edit keeps them");
    ed.select_view("Raw");
    assert_eq!(ed.raw_text(), "GET /x HTTP/1.1\r\nHost: a\r\nAccept: */*\r\nUser-Agent: v\r\nAccept-Language: en\r\n\r\nbody", "Raw shows everything");
    ed.select_view("Pretty");
    assert_eq!(ed.pretty_text(), "GET /x HTTP/1.1\nHost: a\nUser-Agent: v\n\nbody", "back in Pretty they are hidden again");
    let all = ed.pretty_text().len();
    edit(&mut ed, 0, all, "GET /x HTTP/1.1\nHost: a\nUser-Agent: v\n\nbodé");
    assert_eq!(ed.hidden_count(), 2, "an input method, which tells the whole text, takes none away");
    edit(&mut ed, 0, all + 1, "GET /x HTTP/1.1\nHost: a\nUser-Agent: v\n\nbody");

    edit(&mut ed, 16, 16, "X-Top: 1\n");
    assert_eq!(ed.pretty_text(), "GET /x HTTP/1.1\nX-Top: 1\nHost: a\nUser-Agent: v\n\nbody");
    assert_eq!(
        Bytes::str(ed.bytes()),
        "GET /x HTTP/1.1\r\nX-Top: 1\r\nHost: a\r\nAccept: */*\r\nUser-Agent: v\r\nAccept-Language: en\r\n\r\nbody",
        "a line added above moves them down with their neighbours"
    );
    let host = "GET /x HTTP/1.1\nX-Top: 1\n".len();
    edit(&mut ed, host, host + "Host: a\nUser-Agent: v\n".len(), "");
    assert_eq!(Bytes::str(ed.bytes()), "GET /x HTTP/1.1\r\nX-Top: 1\r\nAccept-Language: en\r\n\r\nbody", "deleting the lines around one deletes it; one at the edge stays");
    let shown = ed.pretty_text().to_string();
    edit(&mut ed, 0, shown.len(), "POST /new HTTP/1.1\nHost: b\n\nnew");
    assert_eq!(Bytes::str(ed.bytes()), "POST /new HTTP/1.1\r\nHost: b\r\n\r\nnew", "a message pasted over the old one takes its hidden lines");
    let pasted = ed.pretty_text().len();
    edit(&mut ed, 0, pasted, &shown);
    assert_eq!(Bytes::str(ed.bytes()), "GET /x HTTP/1.1\r\nX-Top: 1\r\nAccept-Language: en\r\n\r\nbody", "an undo gives them back");
    edit(&mut ed, 0, shown.len(), "");
    assert_eq!(ed.bytes(), b"", "clearing the text clears the message");

    ed.set_message(None, Some(msg(req)), None);
    assert_eq!(ed.hidden_count(), 2, "the eye stays on for the next message");
    ed.toggle_hide_headers();
    assert_eq!(ed.hidden_count(), 0);
    assert_eq!(ed.pretty_text(), Eol::lf(req));
    assert_eq!(ed.pretty_numbers(), None);

    let mut resp = MessageEditorModel::new(None, RESP, false);
    resp.toggle_hide_headers();
    resp.set_message(None, Some(msg("HTTP/1.1 200 OK\r\nServer: s\r\nDate: d\r\nContent-Type: text/plain\r\n\r\nok")), None);
    assert_eq!(resp.pretty_text(), "HTTP/1.1 200 OK\nContent-Type: text/plain\n\nok", "a response hides the response list");
}

#[test]
fn the_hidden_header_settings_reach_open_editors() {
    let ctx = context();
    let s = ctx.settings().clone();
    s.set_bool("editor.hideRequestHeaders", true);
    s.set("editor.hideRequestHeaders.list", "x-one\nX-Two\n");
    let mut ed = MessageEditorModel::new(Some(ctx.clone()), REQ, false);
    ed.set_message(None, Some(msg("GET / HTTP/1.1\r\nAccept: a\r\nX-One: 1\r\nx-two: 2\r\n\r\n")), None);
    assert!(ed.hides_headers(), "on by default when the setting says so");
    assert_eq!(ed.pretty_text(), "GET / HTTP/1.1\nAccept: a\n\n", "the settings' list, any case");
    assert_eq!(MessageEditorModel::settings_effect("editor.hideRequestHeaders.list"), Some(SettingsEffect::Headers));
    assert_eq!(MessageEditorModel::settings_effect("editor.hideResponseHeaders"), Some(SettingsEffect::Headers));
    s.set("editor.hideRequestHeaders.list", "");
    ed.apply_hidden_settings();
    assert_eq!(ed.pretty_text(), "GET / HTTP/1.1\nX-One: 1\nx-two: 2\n\n", "an empty list means the defaults");
    s.set_bool("editor.hideRequestHeaders", false);
    ed.apply_hidden_settings();
    assert_eq!(ed.hidden_count(), 0, "the default turned off");
    ed.toggle_hide_headers();
    s.set_bool("editor.hideRequestHeaders", false);
    ed.apply_hidden_settings();
    assert_eq!(ed.hidden_count(), 1, "a click outlives the default");
}

#[test]
fn line_end_marks_read_as_the_message_ends_its_lines() {
    assert_eq!(line_end_marks("Host: a\r", true, Eol::Lf), [(7, "\\r"), (7, "\\n")], "Raw keeps the CR before LF");
    assert_eq!(line_end_marks("Host: a", true, Eol::Lf), [(7, "\\n")]);
    assert_eq!(line_end_marks("Host: a", true, Eol::CrLf), [(7, "\\r"), (7, "\\n")], "Pretty's LF stands for CRLF");
    assert_eq!(line_end_marks("Host: a", true, Eol::Cr), [(7, "\\r")]);
    assert_eq!(line_end_marks("body", false, Eol::CrLf), [], "the last line has no end");
    assert_eq!(line_end_marks("", true, Eol::CrLf), [(0, "\\r"), (0, "\\n")], "an empty line still ends");
}

#[test]
fn control_chars_take_room_as_escapes_and_offsets_map_both_ways() {
    let text = "a\tb\0c\u{1b}é\r\nnext\rx";
    let v = ControlView::of(text);
    assert_eq!(v.text, "a\\tb\\0c\\x1bé\r\nnext\\rx", "the CR ending a line stays; a lone one shows");
    assert!(!v.is_plain());
    assert!(ControlView::of("GET / HTTP/1.1\r\nHost: a\r\n\r\n").is_plain(), "line ends alone change nothing");
    // Every char boundary of the text maps there and back.
    for (m, _) in text.char_indices().chain([(text.len(), ' ')]) {
        assert_eq!(v.to_model(v.to_shown(m), false), m, "offset {m}");
    }
    // `\t` is shown at 1..3: inside it, down to the tab, up past it.
    assert_eq!((v.to_shown(1), v.to_shown(2)), (1, 3));
    assert_eq!((v.to_model(2, false), v.to_model(2, true)), (1, 2));
    // `\x1b` at 7..11 stands for the char at 5.
    assert_eq!((v.to_model(8, false), v.to_model(10, true), v.to_model(11, false)), (5, 6, 6));
}
