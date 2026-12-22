//! "Save items" against a golden file, byte for byte.

use chrono::DateTime;
use parking_lot::Mutex;
use regex::Regex;
use rustsuite_core::core::{Bytes, HttpMessage, HttpService, LogEntry, date_string, date_text, group_thousands};
use rustsuite_core::target::SaveItems;
use std::sync::Arc;

/// Entry numbers come from one global counter: tests that make entries take turns.
static ENTRIES: Mutex<()> = Mutex::new(());

fn msg(raw: &str) -> HttpMessage {
    HttpMessage::new(Bytes::bytes(raw))
}

fn entry() -> Arc<LogEntry> {
    let svc = HttpService::new("app.example.com", 443, true);
    let e = LogEntry::new("proxy", svc, msg("GET /x?a=1 HTTP/1.1\r\nHost: app.example.com\r\n\r\n"));
    e.set_response(msg("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 2\r\n\r\nhi"));
    e.set_duration_millis(42);
    Arc::new(e)
}

/// Times differ between runs.
fn norm(s: &str) -> String {
    let rules = [(r#"exportTime="[^"]*""#, "exportTime=\"{NOW}\""), (r"<time>[^<]*</time>", "<time>{TIME}</time>")];
    let mut s = s.to_string();
    for (re, to) in rules {
        s = Regex::new(re).unwrap().replace_all(&s, to).into_owned();
    }
    s
}

/// The entries of the golden file, numbered from 1.
fn entries() -> Vec<Arc<LogEntry>> {
    LogEntry::set_counter(0);
    let e1 = entry();

    let e2 = LogEntry::new(
        "repeater",
        HttpService::new("api.test", 8080, false),
        msg(
            "POST /api/v1/items.json HTTP/1.1\r\nHost: api.test:8080\r\nContent-Type: application/json; charset=utf-8\r\nX-No-Colon-Line\r\n  X-Spaced :  v  \r\n\r\n{\"a\":\"\u{1}\t\\\"é\u{7f}\"}\r\nnext",
        ),
    );
    e2.set_response(msg("HTTP/1.1 302 Found\r\nLocation: /next\r\nContent-Type: Text/HTML ; q=1\r\n\r\nbin\u{0}\u{1f}ÿ"));
    e2.set_remote_ip("10.0.0.1");
    e2.set_notes("note, with \"quote\"\nnewline");

    let e3 = LogEntry::new("proxy", HttpService::new("h.test", 80, false), None);

    let e4 = LogEntry::new("a,b", HttpService::new("h.test", 443, false), msg("GET /a/b.php?x=]]> HTTP/1.1\r\nHost: h.test\r\n\r\n"));
    e4.set_notes("x]]>y\r\nz");
    e4.set_duration_millis(7);

    let e5 = LogEntry::new("proxy", HttpService::new("other.example", 80, false), msg("OPTIONS http://other.example/abs?q=1 HTTP/1.1\r\nHost: other.example\r\n\r\n"));
    e5.set_response(msg("HTTP/1.1 404 Not Found\r\nServer: x]]>y\r\n\r\n"));
    e5.set_remote_ip("::1");

    let e6 = LogEntry::new("intruder", HttpService::new("img.test", 443, true), msg("GET /logo.png HTTP/1.1\r\nHost: img.test\r\n\r\n"));
    e6.set_response(msg("HTTP/1.1 200 OK\r\nContent-Type: image/png\r\n\r\n\u{89}PNG\r\n]]>\u{0}"));
    e6.set_duration_millis(0);
    vec![e1, Arc::new(e2), Arc::new(e3), Arc::new(e4), Arc::new(e5), Arc::new(e6)]
}

#[test]
fn the_saved_items_match_the_java_output() {
    let _turn = ENTRIES.lock();
    let es = entries();
    assert_eq!(norm(&SaveItems::items_xml(&es, false)), include_str!("golden/report/items_plain.xml"));
    assert_eq!(norm(&SaveItems::items_xml(&es, true)), include_str!("golden/report/items_base64.xml"));
}

#[test]
fn the_export_time_is_the_utc_date() {
    let _turn = ENTRIES.lock();
    let now = DateTime::from_timestamp_millis(1_765_000_000_123).unwrap();
    let xml = SaveItems::items_xml_at(&entries()[..1], false, now);
    assert!(xml.contains("exportTime=\"Sat Dec 06 05:46:40 UTC 2025\""), "{xml}");
}

#[test]
fn counts_print_as_the_jdk_prints_them() {
    for line in include_str!("golden/report/group3.txt").lines() {
        let (n, s) = line.split_once('\t').unwrap();
        assert_eq!(group_thousands(n.parse().unwrap()), s);
    }
}

#[test]
fn date_to_string_names_the_zone_as_the_jdk_does() {
    // The date as text under each TZ, with the abbreviation and offset the C library gives there.
    let cases = [
        (1_765_000_000_000, "WIB", 25200, "Sat Dec 06 12:46:40 WIB 2025"),
        (1_765_000_000_000, "+07", 25200, "Sat Dec 06 12:46:40 GMT+07:00 2025"),
        (1_765_000_000_000, "CET", 3600, "Sat Dec 06 06:46:40 CET 2025"),
        (1_751_000_000_000, "CEST", 7200, "Fri Jun 27 06:53:20 CEST 2025"),
        (1_765_000_000_000, "-03", -10800, "Sat Dec 06 02:46:40 GMT-03:00 2025"),
        (1_751_000_000_000, "EDT", -14400, "Fri Jun 27 00:53:20 EDT 2025"),
        (1_765_000_000_000, "+0545", 20700, "Sat Dec 06 11:31:40 GMT+05:45 2025"),
        (1_765_000_000_000, "-01", -3600, "Sat Dec 06 04:46:40 GMT-01:00 2025"),
        (1_751_000_000_000, "+00", 0, "Fri Jun 27 04:53:20 GMT 2025"),
        (1_765_000_000_000, "IST", 19800, "Sat Dec 06 11:16:40 IST 2025"),
    ];
    for (ms, abbr, off, want) in cases {
        let local = DateTime::from_timestamp_millis(ms).unwrap().naive_utc() + chrono::Duration::seconds(off);
        assert_eq!(date_string(&local, abbr, off), want);
    }
    // The machine's own zone: the local fields chrono agrees on, then a name.
    let ms = 1_765_000_000_000;
    let local = DateTime::from_timestamp_millis(ms).unwrap().with_timezone(&chrono::Local);
    let s = date_text(ms);
    assert!(s.starts_with(&local.format("%a %b %d %H:%M:%S ").to_string()), "{s}");
    assert!(s.ends_with(" 2025") && !s.contains("  "), "{s}");
}

#[test]
fn saving_items_reports_the_java_messages() {
    let _turn = ENTRIES.lock();
    let dir = std::env::temp_dir().join(format!("export-save-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();

    let items = dir.join("items.xml");
    let es = entries();
    assert_eq!(SaveItems::save_items(&items, &es, false).unwrap(), format!("Save successful: {}", items.display()));
    assert_eq!(norm(&std::fs::read_to_string(&items).unwrap()), include_str!("golden/report/items_plain.xml"));
    let os = std::fs::File::create(&dir).unwrap_err().to_string();
    let reason = &os[..os.find(" (os error").unwrap()];
    assert_eq!(SaveItems::save_items(&dir, &es, true).unwrap_err(), format!("Save failed: {} ({reason})", dir.display()));
    std::fs::remove_dir_all(&dir).unwrap();
}
