use rustsuite_core::core::{Bytes, HttpMessage, HttpService};
use rustsuite_core::intruder::{AttackFile, CellValue, ColumnClass, Result as AttackResult};

fn msg(s: &str) -> HttpMessage {
    HttpMessage::new(Bytes::bytes(s))
}

fn write(title: &str, cols: &[&str], classes: &[ColumnClass], rows: &[AttackResult]) -> Vec<u8> {
    let names: Vec<String> = cols.iter().map(|c| c.to_string()).collect();
    let mut bytes = Vec::new();
    AttackFile::write(&mut bytes, Some(title), &names, classes, rows).expect("write");
    bytes
}

#[test]
fn an_attack_reads_back_as_it_was_saved() {
    let svc = HttpService::new("example.com", 8443, true);
    let rows = vec![
        AttackResult::new(
            0,
            None,
            Some(svc.clone()),
            Some(msg("GET / HTTP/1.1\r\n\r\n")),
            Some(msg("HTTP/1.1 200 OK\r\n\r\nhi")),
            200,
            2,
            31,
            None,
            vec![CellValue::Bool(true), CellValue::Int(4), CellValue::Str("tokén".into()), CellValue::Null],
        ),
        AttackResult::new(
            1,
            Some("admin".into()),
            Some(svc.clone()),
            Some(msg("GET /admin HTTP/1.1\r\n\r\n")),
            None,
            0,
            0,
            5,
            Some("timed out".into()),
            vec![CellValue::Bool(false), CellValue::Int(0), CellValue::Str(String::new()), CellValue::Null],
        ),
    ];
    let bytes = write("attack 3", &["welcome", "count", "token", "spare"], &[ColumnClass::Boolean, ColumnClass::Integer, ColumnClass::String, ColumnClass::String], &rows);
    let s = AttackFile::read(&mut bytes.as_slice()).expect("read");

    assert_eq!(s.title.as_deref(), Some("attack 3"), "title");
    assert_eq!(s.extra_columns, vec!["welcome", "count", "token", "spare"], "column names");
    assert!(s.extra_classes[0] == ColumnClass::Boolean && s.extra_classes[1] == ColumnClass::Integer && s.extra_classes[2] == ColumnClass::String, "column classes");
    assert_eq!(s.results.len(), 2, "row count");
    let a = &s.results[0];
    assert_eq!(a.payload, None, "baseline has no payload");
    let svc_a = a.svc.as_ref().unwrap();
    assert_eq!(format!("{}:{}:{}", svc_a.host(), svc_a.port(), svc_a.secure()), "example.com:8443:true", "service");
    assert_eq!(Bytes::str(a.response.as_ref().unwrap().raw()), "HTTP/1.1 200 OK\r\n\r\nhi", "response bytes");
    assert_eq!(a.extra[0], CellValue::Bool(true), "boolean cell");
    assert_eq!(a.extra[1], CellValue::Int(4), "integer cell");
    assert_eq!(a.extra[2], CellValue::Str("tokén".into()), "text cell keeps non-ASCII");
    assert_eq!(a.extra[3], CellValue::Null, "empty cell");
    let b = &s.results[1];
    assert_eq!(b.payload.as_deref(), Some("admin"), "payload");
    assert!(b.response.is_none(), "no response stays none");
    assert_eq!(b.error.as_deref(), Some("timed out"), "error");
    assert_eq!(b.millis, 5, "time");
}

#[test]
fn a_file_that_is_not_a_saved_attack_is_refused() {
    let data = Bytes::bytes("GET / HTTP/1.1\r\n\r\n and more text");
    assert!(AttackFile::read(&mut data.as_slice()).is_err(), "IOException");
}

#[test]
fn a_truncated_file_is_refused_not_half_read() {
    let all = write("t", &[], &[], &[AttackResult::new(1, Some("p".into()), None, Some(msg("GET / HTTP/1.1\r\n\r\n")), None, 0, 0, 0, None, vec![])]);
    let cut = &all[..all.len() - 9];
    assert!(AttackFile::read(&mut &cut[..]).is_err(), "IOException");
}
