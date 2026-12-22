//! The JSON string walk, and the colouring on a small stack: recursion per character would overflow
//! it and abort the run.
use rustsuite_core::ui::{SyntaxRuns, colour_body_with, colour_json, colour_markup, json_string_spans};

/// An order of magnitude past what a recursive colourer survives.
const LARGE_VALUE_CHARS: usize = 200_000;
const ONE_MB_CHARS: usize = 1_000_000;
const ESCAPE_PAIRS: usize = 500_000;
const STACK_BYTES: usize = 256 * 1024;

fn spans_of(body: &str) -> String {
    json_string_spans(body).iter().map(|s| format!("{}-{}", s.start, s.end)).collect::<Vec<_>>().join(" ")
}

/// Runs `f` on a small stack; true when it panicked.
fn probe(f: impl FnOnce() + Send + 'static) -> bool {
    std::thread::Builder::new().name("small-stack-probe".to_string()).stack_size(STACK_BYTES).spawn(f).expect("probe thread").join().is_err()
}

fn small_stack_colour(body: String, colour: fn(&mut SyntaxRuns, usize, &str)) {
    let escaped = probe(move || {
        let mut runs = SyntaxRuns::new(body.len());
        colour(&mut runs, 0, &body);
    });
    assert!(!escaped, "nothing escaped colouring");
}

#[test]
fn pairs_off_keys_and_values() {
    assert_eq!(spans_of(r#"{"a":"b"}"#), "1-4 5-8", "spans");
}

#[test]
fn honours_escaped_quotes_and_backslashes() {
    // "a\"b" then "c": the escaped quote must not close the string
    assert_eq!(spans_of(r#""a\"b" "c""#), "0-6 7-10", "spans");
}

#[test]
fn unterminated_final_string_yields_nothing_after_it() {
    // "ok" and "x" close; the value string at the end never does
    assert_eq!(spans_of(r#"{"ok":1,"x":"never"#), "1-5 8-11", "spans");
}

#[test]
fn a_1_mb_string_value_walks_without_overflowing() {
    let body = format!("{{\"k\":\"{}\"}}", "x".repeat(ONE_MB_CHARS));
    let spans = json_string_spans(&body);
    assert!(spans.len() == 2 && spans[1].start == 5 && spans[1].end == body.len() - 1, "key span then one span covering the value");
}

#[test]
fn alternating_escapes_walk_without_overflowing() {
    let body = format!("\"{}\"", "\\\\".repeat(ESCAPE_PAIRS));
    let spans = json_string_spans(&body);
    assert!(spans.len() == 1 && spans[0].end == body.len(), "one closed span");
}

#[test]
fn full_json_colouring_holds_on_a_small_stack() {
    small_stack_colour(format!("{{\"k\":\"{}\"}}", "x".repeat(LARGE_VALUE_CHARS)), colour_json);
}

#[test]
fn a_huge_digit_run_colours_without_overflowing() {
    small_stack_colour(format!("{{\"n\":{}}}", "7".repeat(LARGE_VALUE_CHARS)), colour_json);
}

#[test]
fn a_huge_quoted_attribute_colours_without_overflowing() {
    small_stack_colour(format!("<a href=\"{}\">x</a>", "u".repeat(LARGE_VALUE_CHARS)), colour_markup);
}

// The small stack must be able to show the failure it guards against: a colourer recursing once per
// character has to overflow it. Rust aborts on that, so it runs in a child copy of this binary.

fn per_char(body: &[u8]) -> usize {
    match body.split_first() {
        None => 0,
        Some((c, rest)) => {
            let frame = std::hint::black_box([*c; 64]);
            per_char(rest) + usize::from(frame[63])
        }
    }
}

#[test]
#[ignore = "run in a child process by the A/B control: it overflows its stack on purpose"]
fn ab_control_child() {
    if std::env::var_os("RUSTSUITE_AB_CONTROL_CHILD").is_none() {
        return;
    }
    let body = format!("{{\"k\":\"{}\"}}", "x".repeat(LARGE_VALUE_CHARS));
    probe(move || {
        std::hint::black_box(per_char(body.as_bytes()));
    });
}

#[test]
fn ab_control_the_retired_regex_still_overflows_a_small_stack() {
    let out = std::process::Command::new(std::env::current_exe().expect("test binary"))
        .args(["ab_control_child", "--exact", "--ignored", "--test-threads=1"])
        .env("RUSTSUITE_AB_CONTROL_CHILD", "1")
        .output()
        .expect("child run");
    assert!(!out.status.success(), "the per-character recursion must overflow here, got: {}", out.status);
    assert!(String::from_utf8_lossy(&out.stderr).contains("overflowed its stack"), "a stack overflow, not something else");
}

#[test]
fn ab_containment_colour_body_swallows_the_same_overflow() {
    // A colourer that panics, driven through the guard the render path uses, must not take the UI
    // thread with it.
    let body = format!("{{\"k\":\"{}\"}}", "x".repeat(LARGE_VALUE_CHARS));
    let escaped = probe(move || {
        let mut runs = SyntaxRuns::new(body.len());
        colour_body_with(&mut runs, 0, &body, "application/json", |_, _, _| panic!("overflow"));
    });
    assert!(!escaped, "colour_body must contain the failure");
}
