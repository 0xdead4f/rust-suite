use rustsuite_core::core::{Bytes, HttpMessage};
use std::time::{Duration, Instant};

const LARGE_BODY_CHARS: usize = 200_000;

fn html(body: &str) -> HttpMessage {
    HttpMessage::new(Bytes::bytes(&format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n{body}")))
}

/// Runs `f` on a 256 KB stack, where recursion per input character overflows and aborts the run.
/// Returns what panicked, if anything.
fn probe(f: impl FnOnce() + Send + 'static) -> Option<String> {
    const STACK_BYTES: usize = 256 * 1024;
    const TIMEOUT: Duration = Duration::from_millis(30_000);
    let h = std::thread::Builder::new().name("small-stack-probe".into()).stack_size(STACK_BYTES).spawn(f).unwrap();
    let deadline = Instant::now() + TIMEOUT;
    while !h.is_finished() {
        assert!(Instant::now() < deadline, "probe did not finish in {} ms", TIMEOUT.as_millis());
        std::thread::sleep(Duration::from_millis(5));
    }
    h.join().err().map(|e| format!("{e:?}"))
}

#[test]
fn extracts_and_collapses_the_title() {
    let m = html("<html><head><TITLE id=\"t\">\n  Hello\n  there </TITLE></head><body>x</body></html>");
    assert_eq!(m.html_title(), "Hello there", "title");
}

#[test]
fn a_body_with_no_closing_tag_yields_no_title() {
    let body = format!("<html><head><title>never closed{}</head></html>", "x".repeat(LARGE_BODY_CHARS));
    assert_eq!(html(&body).html_title(), "", "no title without a closing tag");
}

#[test]
fn title_hunting_on_a_huge_body_holds_on_a_small_stack() {
    let m = html(&format!("<html><head><title>opened{}", "x".repeat(LARGE_BODY_CHARS)));
    let escaped = probe(move || {
        m.html_title();
    });
    assert!(escaped.is_none(), "expected nothing escaped the scan: {escaped:?}");
}

#[test]
fn a_body_with_no_title_tag_and_a_non_html_body_yield_nothing() {
    assert_eq!(html("<html><body>plain</body></html>").html_title(), "", "no title tag");
    assert_eq!(HttpMessage::new(Bytes::bytes("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n{}")).html_title(), "", "non-HTML content type");
}
