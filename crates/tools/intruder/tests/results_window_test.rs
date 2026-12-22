use gpui_kit::test::TestWindowExt;
// Not `gpui_kit::*`: its `test` would shadow `#[test]`.
use gpui_kit::{AnyWindowHandle, AppContext, Entity, TestAppContext, point, px, size};
use parking_lot::Mutex;
use rustsuite_core::core::{HttpMessage, HttpService};
use rustsuite_core::intruder::{AttackFile, AttackFilter, ColumnClass, Result as AttackResult};
use rustsuite_intruder::{ResultsWindow, attack_filter_dialog, results_window};
use rustsuite_ui::testing;

/// The first `testing::open` sets the UI layer up, which two tests must not do at once.
static SERIAL: Mutex<()> = Mutex::new(());

const DEFAULT_COLUMNS: [&str; 8] = ["Request", "Payload", "Status code", "Response received", "Error", "Timeout", "Length", "Comment"];

fn msg(s: &str) -> HttpMessage {
    HttpMessage::new(s.as_bytes().to_vec())
}

fn result(number: i32, payload: &str, status: i32) -> AttackResult {
    let response = format!("HTTP/1.1 {status} X\r\nContent-Length: 2\r\n\r\nhi");
    AttackResult::new(
        number,
        Some(payload.to_string()),
        Some(HttpService::new("example.com", 443, true)),
        Some(msg("GET / HTTP/1.1\r\n\r\n")),
        Some(msg(&response)),
        status,
        2,
        40,
        None,
        Vec::new(),
    )
}

fn open(cx: &mut TestAppContext, extra: Vec<(&str, ColumnClass)>) -> (AnyWindowHandle, Entity<ResultsWindow>) {
    let names: Vec<String> = extra.iter().map(|(n, _)| n.to_string()).collect();
    let classes: Vec<ColumnClass> = extra.iter().map(|(_, c)| *c).collect();
    testing::open(cx, size(px(1200.), px(800.)), move |window, cx| {
        cx.new(|cx| ResultsWindow::new(None, "1. Intruder attack of https://example.com".into(), names, classes, false, window, cx))
    })
}

fn seed(cx: &mut TestAppContext, view: &Entity<ResultsWindow>, results: Vec<AttackResult>) {
    cx.update(|cx| {
        view.update(cx, |v, cx| {
            v.set_total(results.len(), cx);
            v.add_results(results, cx);
        });
    });
    cx.run_until_parked();
}

fn titles(cx: &mut TestAppContext, view: &Entity<ResultsWindow>) -> Vec<String> {
    cx.read(|cx| view.read(cx).column_titles(cx))
}

fn rows(cx: &mut TestAppContext, view: &Entity<ResultsWindow>) -> Vec<Vec<String>> {
    cx.read(|cx| view.read(cx).shown_rows(cx))
}

/// Clicks the first drawn text containing `needle`: these buttons have no id to find them by.
fn click_text(cx: &mut TestAppContext, window: AnyWindowHandle, needle: &str) {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let t = gpui_kit::base::test_support::texts(window).into_iter().find(|t| t.text() == needle).unwrap_or_else(|| panic!("no text {needle:?}"));
        let b = t.bounds();
        let at = point(b.origin.x + b.size.width / 2., b.origin.y + b.size.height / 2.);
        window.drag(at, at, cx);
    })
    .expect("click");
    cx.run_until_parked();
}

fn showing(cx: &mut TestAppContext, window: AnyWindowHandle, text: &str) -> bool {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        gpui_kit::base::test_support::texts(window).iter().any(|t| t.text() == text)
    })
    .expect("render")
}

#[gpui_kit::test]
fn seeded_results_fill_the_table(cx: &mut TestAppContext) {
    let _serial = SERIAL.lock();
    let (_window, view) = open(cx, Vec::new());
    seed(cx, &view, vec![result(1, "admin", 200), result(2, "root", 404)]);

    assert_eq!(titles(cx, &view), DEFAULT_COLUMNS, "the default columns, in the model's order");
    let r = rows(cx, &view);
    assert_eq!(r.len(), 2);
    assert_eq!((r[0][0].as_str(), r[0][1].as_str(), r[0][2].as_str()), ("2", "root", "404"), "newest first");
    assert_eq!((r[1][0].as_str(), r[1][1].as_str(), r[1][2].as_str()), ("1", "admin", "200"));
}

#[gpui_kit::test]
fn the_view_filter_hides_rows(cx: &mut TestAppContext) {
    let _serial = SERIAL.lock();
    let (window, view) = open(cx, Vec::new());
    seed(cx, &view, vec![result(1, "admin", 200), result(2, "root", 404)]);

    // The button's shortened label cannot be found headless, so its handler is called.
    cx.update_window(window, |_, window, cx| {
        let view = view.clone();
        attack_filter_dialog::ask(false, &AttackFilter::new(), window, cx, move |chosen, _, cx| {
            view.update(cx, |v, cx| v.set_filter(false, chosen, cx));
        });
    })
    .expect("open the view filter");
    cx.run_until_parked();
    assert!(showing(cx, window, "Filter by status code"), "the view filter dialog is open");

    click_text(cx, window, "4xx  [request error]");
    click_text(cx, window, "Apply");

    let r = rows(cx, &view);
    assert_eq!(r.len(), 1, "the 404 row is hidden, not discarded");
    assert_eq!(r[0][2], "200");
    // Nothing was thrown away: the model still holds both results.
    assert_eq!(cx.read(|cx| view.read(cx).results(cx).len()), 2);
}

#[gpui_kit::test]
fn saving_and_reopening_an_attack(cx: &mut TestAppContext) {
    let _serial = SERIAL.lock();
    let (window, _view) = open(cx, Vec::new());

    let dir = std::env::temp_dir().join(format!("intruder-ui-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let path = dir.join("kept.otattack");
    let results = vec![result(1, "admin", 200), result(2, "root", 404)];
    let mut bytes = Vec::new();
    AttackFile::write(&mut bytes, Some("7. Intruder attack of https://example.com"), &["Payload grep".to_string()], &[ColumnClass::Boolean], &results).expect("write");
    std::fs::write(&path, &bytes).expect("save");

    let opening = cx.update_window(window, |_, window, cx| results_window::show_saved(None, &path, window, cx)).expect("update");
    let reopened = cx.foreground_executor().block_test(opening).expect("a saved window opened");
    cx.run_until_parked();

    assert_eq!(cx.read(|cx| reopened.read(cx).title().to_string()), "7. Intruder attack of https://example.com (saved: kept.otattack)");
    let mut want = DEFAULT_COLUMNS.map(str::to_string).to_vec();
    want.push("Payload grep".to_string());
    assert_eq!(titles(cx, &reopened), want, "the response-matching column follows the fixed ones");
    let r = rows(cx, &reopened);
    assert_eq!(r.len(), 2);
    assert_eq!(r.iter().map(|row| row[2].clone()).collect::<Vec<_>>(), ["404", "200"], "both rows, newest first");

    std::fs::remove_dir_all(&dir).ok();
}

#[gpui_kit::test]
fn results_of_later_batches_are_sorted_and_filtered_in(cx: &mut TestAppContext) {
    let _serial = SERIAL.lock();
    let (_window, view) = open(cx, Vec::new());
    let hide_4xx = AttackFilter { show4xx: false, ..AttackFilter::new() };
    cx.update(|cx| view.update(cx, |v, cx| v.set_filter(false, hide_4xx, cx)));
    seed(cx, &view, vec![result(3, "c", 200), result(1, "a", 200)]);
    seed(cx, &view, vec![result(4, "d", 404), result(2, "b", 200), result(5, "e", 200)]);
    let numbers: Vec<String> = rows(cx, &view).into_iter().map(|r| r[0].clone()).collect();
    assert_eq!(numbers, ["5", "3", "2", "1"], "newest first across batches, the 404 hidden");
}
