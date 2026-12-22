use std::collections::BTreeMap;

use rustsuite_core::core::{HttpMessage, HttpService};
use rustsuite_core::intruder::{AttackFile, CellValue, ColumnClass, IntruderTool, Result as AttackResult, ResultsWindow, SavedTabs};
use rustsuite_core::ui::SortKey;
use serde_json::json;

fn msg(s: &str) -> HttpMessage {
    HttpMessage::new(s.as_bytes().to_vec())
}

fn result(number: i32, payload: Option<&str>, response: Option<&str>, status: i32, error: Option<&str>) -> AttackResult {
    AttackResult {
        number,
        payload: payload.map(str::to_string),
        svc: Some(HttpService::new("example.com", 443, true)),
        request: Some(msg("GET / HTTP/1.1\r\n\r\n")),
        response: response.map(msg),
        status,
        length: response.map_or(0, |r| r.len() as i32),
        millis: 40,
        error: error.map(str::to_string),
        extra: vec![CellValue::Bool(true)],
        sent_at: 1_700_000_000_000,
        first_byte: 12,
    }
}

#[test]
fn a_result_makes_the_row_the_table_shows() {
    let r = result(3, Some("admin"), Some("HTTP/1.1 200 OK\r\nSet-Cookie: a=1; Path=/\r\nset-cookie:  b=2 \r\n\r\nSet-Cookie: c=3"), 200, None);
    let row = ResultsWindow::row(&r, ResultsWindow::FIXED + 1, 0);
    assert_eq!(row.len(), 12);
    assert_eq!(row[0], CellValue::Int(3));
    assert_eq!(row[1], CellValue::Str("admin".into()));
    assert_eq!(row[2], CellValue::Int(200));
    assert_eq!(row[3], CellValue::Str(ResultsWindow::time_of_day(1_700_000_000_000)));
    assert_eq!(row[4], CellValue::Long(12), "the first byte, no later than the whole response");
    assert_eq!(row[5], CellValue::Long(40));
    assert_eq!((&row[6], &row[7]), (&CellValue::Bool(false), &CellValue::Bool(false)));
    assert_eq!(row[9], CellValue::Str("a=1; b=2".into()), "cookies stop at the blank line");
    assert_eq!(row[10], CellValue::Str(String::new()));
    assert_eq!(row[11], CellValue::Bool(true), "the matching columns follow");

    let lost = result(4, None, None, 0, Some("Read timed out"));
    let row = ResultsWindow::row(&lost, ResultsWindow::FIXED, 0);
    assert_eq!((&row[1], &row[2], &row[4], &row[5], &row[8]), (&CellValue::Null, &CellValue::Null, &CellValue::Null, &CellValue::Null, &CellValue::Null));
    assert_eq!((&row[6], &row[7]), (&CellValue::Bool(false), &CellValue::Bool(true)), "a timeout is not an error");
    let refused = result(5, None, None, 0, Some("Connection refused"));
    assert_eq!(ResultsWindow::row(&refused, ResultsWindow::FIXED, 0)[6], CellValue::Bool(true));
    let unknown_send = AttackResult::new(6, None, None, None, None, 0, 0, 0, None, vec![]);
    assert_eq!(
        ResultsWindow::row(&unknown_send, ResultsWindow::FIXED, 1_700_000_000_000)[3],
        CellValue::Str(ResultsWindow::time_of_day(1_700_000_000_000)),
        "now when the sending time is not known"
    );
}

#[test]
fn the_columns_and_their_types() {
    assert_eq!(ResultsWindow::column_names(&["Payload grep".into()]).len(), 12);
    let classes: Vec<ColumnClass> = (0..12).map(|c| ResultsWindow::column_class(c, &[ColumnClass::Boolean])).collect();
    assert_eq!(classes[0], ColumnClass::Integer);
    assert_eq!(classes[4], ColumnClass::Long);
    assert_eq!(classes[7], ColumnClass::Boolean);
    assert_eq!(classes[10], ColumnClass::String);
    assert_eq!(classes[11], ColumnClass::Boolean);
    assert_eq!(ResultsWindow::widths(2), vec![159., 397., 191., 180., 162., 162., 127., 127., 159., 200., 398., 130., 130.]);
}

#[test]
fn cells_sort_by_their_type_empty_ones_first() {
    let rows = vec![
        vec![CellValue::Int(10), CellValue::Str("b".into()), CellValue::Null],
        vec![CellValue::Int(9), CellValue::Str("10".into()), CellValue::Int(200)],
        vec![CellValue::Int(100), CellValue::Null, CellValue::Int(404)],
        vec![CellValue::Int(2), CellValue::Str("9".into()), CellValue::Int(200)],
    ];
    let classes = [ColumnClass::Integer, ColumnClass::String, ColumnClass::Integer];
    let by = |column, ascending| ResultsWindow::sorted(&rows, &classes, &[SortKey { column, ascending }]);
    assert_eq!(by(0, false), vec![2, 0, 1, 3], "newest first");
    assert_eq!(by(1, true), vec![2, 3, 1, 0], "nothing, then numbers as numbers, then text");
    assert_eq!(by(2, true), vec![0, 1, 3, 2], "equal cells keep the order they came in");
    assert_eq!(by(2, false), vec![2, 1, 3, 0], "and keep it reversed too");
    let flags = [vec![CellValue::Bool(true)], vec![CellValue::Bool(false)]];
    assert_eq!(ResultsWindow::sorted(&flags, &[ColumnClass::Boolean], &[SortKey { column: 0, ascending: true }]), vec![1, 0]);
}

#[test]
fn the_save_menu_writes_csv_and_responses() {
    assert_eq!(ResultsWindow::csv("plain"), "plain");
    assert_eq!(ResultsWindow::csv("a,b"), "\"a,b\"");
    assert_eq!(ResultsWindow::csv("say \"hi\""), "\"say \"\"hi\"\"\"");
    let names = vec!["Request".to_string(), "Payload".to_string(), "Error".to_string()];
    let rows = vec![vec![CellValue::Int(1), CellValue::Str("x,y".into()), CellValue::Bool(false)], vec![CellValue::Int(2), CellValue::Null, CellValue::Bool(true)]];
    let nl = if cfg!(windows) { "\r\n" } else { "\n" };
    assert_eq!(ResultsWindow::csv_text(&names, &rows), format!("Request,Payload,Error{nl}1,\"x,y\",false{nl}2,,true{nl}"));

    let results = [
        result(1, Some("p"), Some("HTTP/1.1 200 OK\r\n\r\nhi"), 200, None),
        result(2, None, None, 0, Some("timed out")),
        result(3, None, Some("HTTP/1.1 404 Not Found\r\n\r\n"), 404, None),
    ];
    let (bytes, kept) = ResultsWindow::responses_text(&results);
    assert_eq!(kept, 2);
    assert_eq!(
        String::from_utf8(bytes).unwrap(),
        "======== request 1 payload p ========\r\nHTTP/1.1 200 OK\r\n\r\nhi\r\n======== request 3 ========\r\nHTTP/1.1 404 Not Found\r\n\r\n\r\n"
    );

    let mut config = BTreeMap::new();
    config.insert("attackType".to_string(), "SNIPER".to_string());
    let text = ResultsWindow::configuration_text(&config, "1. Intruder attack of https://example.com");
    assert!(text.starts_with("#1. Intruder attack of https\\://example.com") || text.starts_with("#1. Intruder attack of https://example.com"), "{text}");
    assert!(text.lines().any(|l| l == "attackType=SNIPER"), "{text}");
}

#[test]
fn attacks_are_kept_beside_the_project() {
    let dir = std::env::temp_dir().join(format!("intruder-results-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let project = dir.join("shop.osproj");
    assert_eq!(ResultsWindow::attack_folder(&project), dir.join("shop.osproj.attacks"));
    let title = "2. Intruder attack of https://shop.example:8443/a b";
    let first = ResultsWindow::project_file(&dir, title);
    assert_eq!(ResultsWindow::file_name(&first), "2.-Intruder-attack-of-https-shop.example-8443-a-b.otattack");
    std::fs::write(&first, b"x").unwrap();
    assert_eq!(ResultsWindow::file_name(&ResultsWindow::project_file(&dir, title)), "2.-Intruder-attack-of-https-shop.example-8443-a-b-2.otattack");
    assert_eq!(ResultsWindow::with_extension(&dir.join("mine")), dir.join("mine.otattack"));
    assert_eq!(ResultsWindow::with_extension(&dir.join("mine.bin")), dir.join("mine.bin"));
    let written = dir.join("out.csv");
    assert_eq!(ResultsWindow::write_file(&written, b"a,b"), Ok(()));
    assert_eq!(std::fs::read(&written).unwrap(), b"a,b");
    let missing = dir.join("no-such-folder").join("x.csv");
    let msg = ResultsWindow::write_file(&missing, b"x").unwrap_err();
    assert!(msg.starts_with(&format!("{} (", missing.display())) && !msg.contains("os error"), "{msg}");

    // What was written reads back; a file that is not one, or is cut short, says so.
    let saved = dir.join("kept.otattack");
    let mut bytes = Vec::new();
    AttackFile::write(
        &mut bytes,
        Some("1. Intruder attack of https://example.com"),
        &["Grep".to_string()],
        &[ColumnClass::Boolean],
        &[result(1, Some("a"), Some("HTTP/1.1 200 OK\r\n\r\n"), 200, None)],
    )
    .unwrap();
    std::fs::write(&saved, &bytes).unwrap();
    let back = ResultsWindow::read_saved(&saved).unwrap();
    assert_eq!((back.title.as_deref(), back.results.len(), back.extra_columns.len()), (Some("1. Intruder attack of https://example.com"), 1, 1));
    std::fs::write(&saved, &bytes[..bytes.len() - 3]).unwrap();
    assert_eq!(ResultsWindow::read_saved(&saved).err().as_deref(), Some("the file is cut short"));
    std::fs::write(&saved, b"\0\0\0\x03abc").unwrap();
    assert_eq!(ResultsWindow::read_saved(&saved).err().as_deref(), Some("not a saved attack file"));
    let gone = dir.join("gone.otattack");
    assert!(ResultsWindow::read_saved(&gone).unwrap_err().starts_with(&format!("{} (", gone.display())));
    std::fs::remove_dir_all(&dir).unwrap();

    assert_eq!(ResultsWindow::title(4, Some(&HttpService::new("example.com", 80, false))), "4. Intruder attack of http://example.com");
    assert_eq!(ResultsWindow::saved_title(Some(" "), "a.otattack"), "Intruder attack (saved: a.otattack)");
    assert_eq!(ResultsWindow::saved_title(Some("1. x"), "a.otattack"), "1. x (saved: a.otattack)");
}

#[test]
fn the_saved_state_round_trips_and_keeps_the_numbering() {
    let rows = [["1", "https://a", "GET §x§ HTTP/1.1", "false", r#"{"attackType":"PITCHFORK"}"#].map(str::to_string), ["Login", "", "", "true", ""].map(str::to_string)];
    let state = IntruderTool::save_state(&rows).unwrap();
    let SavedTabs::Tabs(back) = IntruderTool::saved_tabs(&state) else { panic!("tabs") };
    assert_eq!(back.len(), 2);
    assert_eq!(back[0][2], "GET §x§ HTTP/1.1");
    assert_eq!(IntruderTool::saved_config(&back[0]).expect("a configuration")["attackType"], "PITCHFORK");
    assert!(IntruderTool::saved_config(&back[1]).is_none() && IntruderTool::saved_config(&back[0][..4]).is_none(), "none saved");
    assert!(IntruderTool::save_state(&[]).is_none());
    assert_eq!(IntruderTool::saved_tabs(&json!("GET / HTTP/1.1")), SavedTabs::Marked("GET / HTTP/1.1".into()));
    assert_eq!(IntruderTool::saved_tabs(&json!([["only", "two"]])), SavedTabs::Tabs(vec![]), "rows without a request are left out");
    assert_eq!(IntruderTool::saved_tabs(&json!([])), SavedTabs::Nothing);
    assert!(IntruderTool::parse_boolean("TRUE") && !IntruderTool::parse_boolean("yes"));
    assert_eq!(IntruderTool::tab_counter(2, ["1", " 7 ", "Login", "+3"]), 7);
}

#[test]
fn send_to_repeater_and_the_checks_before_an_attack() {
    assert_eq!(IntruderTool::repeater_request("GET /§a§ HTTP/1.1\nHost: x\r\n\nbody\u{e9}"), b"GET /a HTTP/1.1\r\nHost: x\r\n\r\nbody\xe9".to_vec());
    let none: Vec<Vec<String>> = vec![];
    assert_eq!(IntruderTool::attack_errors(0, &none, false, ""), vec!["No payload positions defined.", "No target host is set."]);
    let sets = vec![vec![], vec!["a".to_string()], vec![]];
    assert_eq!(IntruderTool::attack_errors(3, &sets, false, "h"), vec!["Payload position 1: The payload list is empty.", "Payload position 3: The payload list is empty."]);
    assert_eq!(IntruderTool::attack_errors(3, &sets, true, "h"), vec!["Payload position 1: The payload list is empty."], "one set for every position is named once");
    assert!(IntruderTool::lists_message("builtin", "/x").starts_with("Predefined payload lists are loaded from the built-in lists.\n"));
    assert!(IntruderTool::lists_message("custom", "/x").starts_with("Predefined payload lists are loaded from /x.\n"));
    assert!(IntruderTool::lists_message("custom", " ").contains("the built-in lists"));
    assert_eq!(
        (IntruderTool::new_tab_source("default", 3), IntruderTool::new_tab_source("first", 3), IntruderTool::new_tab_source("last", 3), IntruderTool::new_tab_source("last", 0)),
        (None, Some(0), Some(2), None)
    );
    let mut m = BTreeMap::new();
    m.insert("payloads/0/type".to_string(), "1".to_string());
    m.insert("pool/name".to_string(), "p".to_string());
    assert_eq!(IntruderTool::under(&m, "payloads/").into_iter().collect::<Vec<_>>(), vec![("0/type".to_string(), "1".to_string())]);
}
