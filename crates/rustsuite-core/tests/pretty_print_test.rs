use rustsuite_core::ui::PrettyPrint;

#[test]
fn pretty_lines_are_numbered_by_the_messages_own_lines() {
    let raw = "HTTP/1.0 200 OK\r\nContent-type: text/html\r\n\r\n<html><body>hello</body></html>\n";
    let pretty = PrettyPrint::message(raw, "text/html");
    let n = PrettyPrint::source_lines(raw, &pretty).expect("an account of the lines is given");
    assert_eq!(n.len(), pretty.replace("\r\n", "\n").split('\n').count(), "one entry a pretty line");
    assert!(n[0] == 1 && n[1] == 2 && n[2] == 3 && n[3] == 4, "the head and the first body line keep their numbers");
    for (k, v) in n.iter().enumerate().take(n.len() - 1).skip(4) {
        assert_eq!(*v, 0, "a line the formatting added has no number (line {k})");
    }
    assert_eq!(n[n.len() - 1], 5, "the line after the body is the fifth");
    assert!(PrettyPrint::source_lines(raw, raw).is_none(), "the same text needs no account");
    assert!(PrettyPrint::source_lines("a\nb", "a\nc").is_none(), "text that differs in more than white space gets none");
}

#[test]
fn a_very_long_line_is_broken_for_display_only() {
    let raw = "abcdefghij";
    assert_eq!(PrettyPrint::wrap_long_lines(raw, 4), "abcd\nefgh\nij", "broken at the limit");
    assert_eq!(PrettyPrint::wrap_long_lines("ab\ncd", 4), "ab\ncd", "short lines stay");
    let n = PrettyPrint::source_lines(raw, &PrettyPrint::wrap_long_lines(raw, 4));
    let n = n.expect("an account of the display lines");
    assert_eq!(n.len(), 3, "an account of the display lines");
    assert!(n[0] == 1 && n[1] == 0 && n[2] == 0, "continuations carry no source number");
}

#[test]
fn json_is_indented_one_member_per_line_with_no_space_after_the_colon() {
    let out = PrettyPrint::json(r#"{"a": 1, "b": [true, null], "c": {"d": "x"}}"#);
    assert_eq!(out, "{\n  \"a\":1,\n  \"b\":[\n    true,\n    null\n  ],\n  \"c\":{\n    \"d\":\"x\"\n  }\n}", "nested layout");
}

#[test]
fn json_strings_keep_their_spaces_brackets_and_escaped_quotes() {
    let out = PrettyPrint::json(r#"{"k":"a, {b} \" [c]: d"}"#);
    assert_eq!(out, "{\n  \"k\":\"a, {b} \\\" [c]: d\"\n}", "string content untouched");
}

#[test]
fn empty_json_containers_stay_whole_and_json_lines_each_start_a_line() {
    assert_eq!(PrettyPrint::json(r#"{"args":{},"l":[ ],"n":2}"#), "{\n  \"args\":{},\n  \"l\":[],\n  \"n\":2\n}", "empty object and array");
    assert_eq!(PrettyPrint::json("{\"a\":1}\n{\"b\":2}"), "{\n  \"a\":1\n}\n{\n  \"b\":2\n}", "JSON lines");
}

#[test]
fn unbalanced_or_non_json_text_is_returned_unchanged() {
    assert_eq!(PrettyPrint::json(r#"{"a":[1,2}"#), r#"{"a":[1,2}"#, "a bracket closed by the wrong kind leaves the nesting unbalanced");
    assert_eq!(PrettyPrint::json(r#"{"a":1"#), r#"{"a":1"#, "missing close brace");
    assert_eq!(PrettyPrint::json("hello"), "hello", "not JSON");
    assert_eq!(PrettyPrint::json(r#"{"a":"open"#), r#"{"a":"open"#, "unterminated string");
}

#[test]
fn a_hostile_body_costs_no_more_than_its_length() {
    let n = 5_000;
    let json = format!("{}1{}", "[".repeat(n), "]".repeat(n));
    let js = format!("{}a{}", "{".repeat(n), "}".repeat(n));
    let outputs = [PrettyPrint::json(&json), PrettyPrint::markup(&"<a>".repeat(n)), PrettyPrint::js(&js)];
    for out in outputs {
        assert!(out.len() < 200 * n, "{} bytes of indentation", out.len());
    }
    let backslashes = format!("a=/{}", "\\".repeat(1_000_000));
    assert_eq!(PrettyPrint::js(&backslashes), backslashes);
    for endless in ["a".repeat(1_000_000), "=/[".repeat(10_000)] {
        assert_eq!(PrettyPrint::js(&endless), endless);
    }
    let stray = format!("{}{}", "<a>".repeat(40_000), "</b>".repeat(40_000));
    assert!(PrettyPrint::markup(&stray).len() > stray.len());
}

#[test]
fn a_regular_expression_is_taken_whole() {
    let js = r"a=/[/;]\\/;b=/x\/;y/g;c=1/2;";
    assert_eq!(PrettyPrint::js(js), r"a=/[/;]\\/;|b=/x\/;y/g;|c=1/2;".replace('|', "\n"));
}

#[test]
fn a_style_sheet_is_set_out_one_declaration_to_a_line() {
    let out = PrettyPrint::markup("<html><style>html{color-scheme:light dark;background:light-dark(#eee,#222)}\nbody { margin : 0 ; font: 1em 'a;b' }</style></html>");
    assert_eq!(
        out,
        [
            "<html>",
            "  <style>",
            "    html{",
            "      color-scheme:light dark;",
            "      background:light-dark(#eee,#222)",
            "    }",
            "    body{",
            "      margin:0;",
            "      font:1em 'a;b'",
            "    }",
            "  </style>",
            "</html>",
        ]
        .join("\n"),
        "style sheet"
    );
}

#[test]
fn nested_rules_comments_and_urls_survive_the_setting_out() {
    let mut out = String::new();
    PrettyPrint::css("@media (min-width:1px){a{b:url(x;y}z)}}/* c;d */p{q:r}", &mut out, 0);
    assert_eq!(out, ["", "@media (min-width:1px){", "  a{", "    b:url(x;y}z)", "  }", "}", "/* c;d */p{", "  q:r", "}"].join("\n"), "nested");
}

#[test]
fn markup_nests_tags_and_puts_text_on_its_own_line() {
    let out = PrettyPrint::markup("<!doctype html><html><head><meta charset=utf-8><title>Hi there</title></head><body><p>x</p></body></html>");
    assert_eq!(
        out,
        "<!doctype html>\n<html>\n  <head>\n    <meta charset=utf-8>\n    <title>\n      Hi there\n    </title>\n  </head>\n  <body>\n    <p>\n      x\n    </p>\n  </body>\n</html>",
        "indented document"
    );
}

#[test]
fn a_gt_inside_a_quoted_attribute_does_not_end_the_tag() {
    let out = PrettyPrint::markup(r#"<a title="x > y"><b>t</b></a>"#);
    assert!(out.starts_with("<a title=\"x > y\">\n  <b>"), "attribute kept whole");
}

#[test]
fn script_content_is_kept_as_written() {
    let out = PrettyPrint::markup("<div><script>if (a < b) { go(); }</script></div>");
    assert!(out.contains("\n    if (a < b) { go(); }\n  </script>"), "script body not parsed as tags");
}

#[test]
fn a_whole_message_keeps_its_head_and_formats_only_the_body() {
    let msg = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n{\"a\":1}";
    assert_eq!(PrettyPrint::message(msg, "application/json"), "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n{\n  \"a\":1\n}", "head untouched");
    let plain = "HTTP/1.1 200 OK\r\n\r\njust text";
    assert_eq!(PrettyPrint::message(plain, "text/plain"), plain, "plain text untouched");
    let no_body = "GET / HTTP/1.1\r\nHost: x\r\n\r\n";
    assert_eq!(PrettyPrint::message(no_body, ""), no_body, "no body");
}

#[test]
fn html_implied_ends_close_their_elements_and_xml_nests_as_written() {
    let out = PrettyPrint::markup("<body><p>a<ul><li>one<li>two</ul><table><tr><td>x<td>y<tr><td>z</table></body>");
    assert_eq!(
        out,
        [
            "<body>",
            "  <p>",
            "    a",
            "  <ul>",
            "    <li>",
            "      one",
            "    <li>",
            "      two",
            "  </ul>",
            "  <table>",
            "    <tr>",
            "      <td>",
            "        x",
            "      <td>",
            "        y",
            "    <tr>",
            "      <td>",
            "        z",
            "  </table>",
            "</body>",
        ]
        .join("\n"),
        "a block closes <p>, <li> closes <li>, cells and rows close theirs, a closing tag closes up to its own"
    );
    let xml = PrettyPrint::markup("<?xml version=\"1.0\"?><r><li><li>n</li></li><d><![CDATA[a < b > c]]></d></r>");
    assert_eq!(
        xml, "<?xml version=\"1.0\"?>\n<r>\n  <li>\n    <li>\n      n\n    </li>\n  </li>\n  <d>\n    <![CDATA[a < b > c]]>\n  </d>\n</r>",
        "XML keeps its nesting; CDATA is whole"
    );
    assert!(PrettyPrint::markup("<div><pre>a <b>b</b></pre></div>").contains("\n    a <b>b</b>\n  </pre>"), "pre content as written");
}

#[test]
fn css_and_javascript_bodies_are_set_out() {
    let css = "HTTP/1.1 200 OK\r\nContent-Type: text/css\r\n\r\na{b:c;d:e}";
    assert_eq!(PrettyPrint::message(css, "text/css"), "HTTP/1.1 200 OK\r\nContent-Type: text/css\r\n\r\na{\n  b:c;\n  d:e\n}");
    let js = PrettyPrint::js(r#"(function(){var a=1,s="x;{y}",re=/[;{}]\//g;if(a){f(a,s)}else{for(;;){}}var o={k:[1,2]};})();"#);
    assert_eq!(
        js,
        [
            "(function(){",
            "  var a=1,",
            "  s=\"x;{y}\",",
            "  re=/[;{}]\\//g;",
            "  if(a){",
            "    f(a,s)",
            "  }else{",
            "    for(;;){}",
            "  }",
            "  var o={",
            "    k:[1,2]",
            "  };",
            "})();",
        ]
        .join("\n"),
        "a function body inside brackets still breaks; strings, regexes, `for (;;)` and arguments do not"
    );
    assert_eq!(PrettyPrint::js("a(){"), "a(){", "unbalanced braces leave it as it is");
}
