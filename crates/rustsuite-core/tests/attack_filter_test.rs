use rustsuite_core::core::{Bytes, HttpMessage};
use rustsuite_core::intruder::{AttackFilter, Result as AttackResult};

fn msg(s: &str) -> HttpMessage {
    HttpMessage::new(Bytes::bytes(s))
}

fn result(payload: &str, status: i32, body: &str) -> AttackResult {
    let resp = if status == 0 { None } else { Some(msg(&format!("HTTP/1.1 {status} X\r\nContent-Length: {}\r\n\r\n{body}", body.len()))) };
    let length = resp.as_ref().map_or(0, |m| m.length() as i32);
    AttackResult::new(1, Some(payload.to_string()), None, Some(msg(&format!("GET /{payload} HTTP/1.1\r\n\r\n"))), resp, status, length, 5, None, vec![])
}

#[test]
fn a_new_filter_wants_everything_and_says_so() {
    let f = AttackFilter::new();
    assert!(f.all() && f.accepts(&result("a", 200, "ok"), Some(""), false) && f.accepts(&result("a", 0, ""), Some(""), false), "everything is wanted");
    assert_eq!(f.summary("Showing all items"), "Showing all items");
}

#[test]
fn status_classes_are_hidden_one_by_one() {
    let mut f = AttackFilter::new();
    f.show4xx = false;
    f.show5xx = false;
    assert!(f.accepts(&result("a", 200, ""), Some(""), false) && f.accepts(&result("a", 302, ""), Some(""), false), "2xx and 3xx stay");
    assert!(!f.accepts(&result("a", 404, ""), Some(""), false) && !f.accepts(&result("a", 503, ""), Some(""), false), "4xx and 5xx go");
    assert!(f.accepts(&result("a", 0, ""), Some(""), false), "no response is not a status class");
    assert_eq!(f.summary(""), "Hiding 4xx and 5xx responses");
}

#[test]
fn the_search_term_looks_in_the_payload_the_request_and_the_response() {
    let mut f = AttackFilter::new();
    f.term = "WELCOME".into();
    assert!(f.accepts(&result("a", 200, "welcome back"), Some(""), false), "case is ignored unless asked for");
    f.case_sensitive = true;
    assert!(!f.accepts(&result("a", 200, "welcome back"), Some(""), false), "and kept when asked for");
    f.case_sensitive = false;
    f.negative = true;
    assert!(!f.accepts(&result("a", 200, "welcome back"), Some(""), false) && f.accepts(&result("a", 200, "denied"), Some(""), false), "a negative search turns it round");
    f.negative = false;
    f.regex = true;
    f.term = "/adm.n\\b".into();
    assert!(f.accepts(&result("admin", 200, ""), Some(""), false) && !f.accepts(&result("user", 200, ""), Some(""), false), "an expression is matched as one");
    f.term = "(".into();
    assert!(!f.accepts(&result("a", 200, "("), Some(""), false), "an expression that does not compile matches nothing");
}

#[test]
fn notes_highlights_and_unanswered_requests() {
    let mut f = AttackFilter::new();
    f.notes_only = true;
    assert!(f.accepts(&result("a", 200, ""), Some("look"), false) && !f.accepts(&result("a", 200, ""), Some(" "), false), "only rows with a comment");
    f.notes_only = false;
    f.highlighted_only = true;
    assert!(f.accepts(&result("a", 200, ""), Some(""), true) && !f.accepts(&result("a", 200, ""), Some(""), false), "only highlighted rows");
    f.highlighted_only = false;
    f.discard_unanswered = true;
    assert!(!f.accepts(&result("a", 0, ""), Some(""), false) && f.accepts(&result("a", 200, ""), Some(""), false), "an unanswered request is discarded");
    assert_eq!(f.summary(""), "Discarding items without responses");
}
