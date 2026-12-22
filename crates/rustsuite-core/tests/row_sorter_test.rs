use std::sync::Arc;
use std::sync::atomic::Ordering;

use rustsuite_core::core::{Alert, Settings, SuiteContext};
use rustsuite_core::ui::{AlertsPanel, ListSelection, NaturalKey, NumberSorter, RowSorter, SortKey, TableSearch};

fn context() -> Arc<SuiteContext> {
    let _ = Settings::in_memory();
    SuiteContext::new()
}

#[test]
fn the_search_filters_on_any_cell_ignoring_ascii_case() {
    assert_eq!(TableSearch::filter_of("  sql  "), Some("sql".to_string()));
    assert_eq!(TableSearch::filter_of(" \t "), None, "blank shows every row");
    let row = ["12:00:00 1 Jan 2026", "Proxy", "SQL injection", "https://a.test", "/login", "High", "Firm"];
    assert!(TableSearch::keeps(&row, "sql INJ"));
    assert!(TableSearch::keeps(&row, "a.test"));
    // A literal, not a pattern.
    assert!(!TableSearch::keeps(&row, "a.t.st"));
    assert!(!TableSearch::keeps(&row, "xss"));
    // Only ASCII letters fold.
    assert!(!TableSearch::keeps(&["Élan"], "élan"));
    assert!(TableSearch::keeps(&["Élan"], "ÉLAN"));
}

#[test]
fn a_tables_counts_sort_as_numbers() {
    let mut cells = ["10", "2", "", "1", "16"];
    cells.sort_by(|a, b| NumberSorter::natural(a, b));
    assert_eq!(format!("[{}]", cells.join(", ")), "[, 1, 2, 10, 16]", "a blank first, then 1, 2, 10: not 1, 10, 16, 2");
    let mut cells = ["200", "abc", "99", "1000"];
    cells.sort_by(|a, b| NumberSorter::natural(a, b));
    assert_eq!(format!("[{}]", cells.join(", ")), "[99, 200, 1000, abc]", "numbers written as text too, and text after them");
    // The view's rows in the order of the model's.
    let model = ["10", "2", "1"];
    let mut view: Vec<usize> = (0..model.len()).collect();
    view.sort_by(|&a, &b| NumberSorter::natural(model[a], model[b]));
    assert_eq!(model[view[1]], "2", "an undeclared column in a real sorter: 2 is second, not 10");
}

#[test]
fn new_rows_go_where_a_full_sort_puts_them() {
    let cells = [["10", "b"], ["2", "a"], ["10", "a"], ["", "c"], ["2", "a"], ["x", "b"]];
    let cell = |m: usize, c: usize| cells[m][c];
    let mut s = RowSorter::default();
    for column in [1, 0, 0] {
        let mut view = s.order(0..3, cell);
        s.insert(&mut view, 3..cells.len(), cell);
        assert_eq!(view, s.order(0..cells.len(), cell), "{:?}", s.sort_keys());
        s.toggle_sort_order(column);
    }
}

#[test]
fn a_click_on_a_title_sorts_by_it_and_a_second_turns_it_round() {
    let mut s = RowSorter::default();
    assert!(s.sort_keys().is_empty(), "unsorted until a column is clicked");
    s.toggle_sort_order(2);
    assert_eq!(s.sort_keys(), [SortKey { column: 2, ascending: true }]);
    s.toggle_sort_order(2);
    assert_eq!(s.sort_keys(), [SortKey { column: 2, ascending: false }]);
    s.toggle_sort_order(5);
    s.toggle_sort_order(0);
    s.toggle_sort_order(6);
    let cols: Vec<usize> = s.sort_keys().iter().map(|k| k.column).collect();
    assert_eq!(cols, [6, 0, 5], "three keys at most, the last clicked first");
    // A key already held moves to the front, ascending.
    s.toggle_sort_order(5);
    assert_eq!(s.sort_keys()[0], SortKey { column: 5, ascending: true });
    assert_eq!(s.sort_keys().len(), 3);
}

#[test]
fn rows_sort_naturally_and_ties_keep_model_order() {
    let rows = vec![["10", "b"], ["2", "a"], ["", "a"], ["x", "b"], ["2", "b"]];
    let mut s = RowSorter::default();
    assert_eq!(s.view(&rows, |_| true), [0, 1, 2, 3, 4]);
    s.toggle_sort_order(0);
    // A blank first, numbers as numbers, then text; the two "2"s in model order.
    assert_eq!(s.view(&rows, |_| true), [2, 1, 4, 0, 3]);
    s.toggle_sort_order(0);
    assert_eq!(s.view(&rows, |_| true), [3, 0, 1, 4, 2], "descending, ties still in model order");
    // Column 1 first, then column 0 descending for its ties.
    s.toggle_sort_order(1);
    assert_eq!(s.view(&rows, |_| true), [1, 2, 3, 0, 4]);
    assert_eq!(s.view(&rows, |r| r[1] == "b"), [3, 0, 4], "the filter keeps rows, the sort orders them");
}

/// Cells worked out once compare as `NumberSorter::natural` compares them.
#[test]
fn keys_worked_out_once_sort_as_the_cells_did() {
    let cells = [
        "",
        " ",
        "\t",
        "0",
        "-0",
        "00",
        "2",
        "10",
        " 7 ",
        "-1",
        "1.5",
        "1.50",
        "-2.5",
        "1.",
        ".5",
        "123456789012345678",
        "1234567890123456789",
        "abc",
        "ABC",
        "Abc",
        "b",
        "B ",
        "x10",
        "Élan",
        "élan",
        "true",
        "false",
    ];
    for a in cells {
        for b in cells {
            assert_eq!(NaturalKey::new(a).compare(&NaturalKey::new(b)), NumberSorter::natural(a, b), "{a:?} against {b:?}");
        }
    }
    // A second column full of ties.
    let rows: Vec<[&str; 2]> = cells.iter().enumerate().map(|(i, &c)| [c, cells[i % 4]]).collect();
    let mut s = RowSorter::default();
    for column in [0, 0, 1, 1, 0] {
        s.toggle_sort_order(column);
        let mut was: Vec<usize> = (0..rows.len()).collect();
        was.sort_by(|&a, &b| {
            let by = |k: &SortKey| {
                let o = NumberSorter::natural(rows[a][k.column], rows[b][k.column]);
                if k.ascending { o } else { o.reverse() }
            };
            s.sort_keys().iter().map(by).find(|o| o.is_ne()).unwrap_or(std::cmp::Ordering::Equal).then(a.cmp(&b))
        });
        assert_eq!(s.view(&rows, |_| true), was, "keys {:?}", s.sort_keys());
        assert_eq!(s.order(0..rows.len(), |m, c| rows[m][c]), was);
    }
}

#[test]
fn the_selection_follows_its_rows_to_their_new_places() {
    let old = [0, 1, 2, 3];
    let mut sel = ListSelection::default();
    sel.press(1, false, false);
    sel.press(3, true, false);
    // Reversed: model 1 is now at view 2, model 3 at view 0, and the lead with it.
    let moved = RowSorter::carry(&sel, &old, &[3, 2, 1, 0]);
    assert_eq!(moved.rows(), [0, 2]);
    assert_eq!(moved.lead(), Some(0));
    // A row filtered out drops from the selection.
    let filtered = RowSorter::carry(&sel, &old, &[0, 1, 2]);
    assert_eq!(filtered.rows(), [1]);
    // One row that keeps its place is left as it was.
    let mut one = ListSelection::default();
    one.press(2, false, false);
    assert_eq!(RowSorter::carry(&one, &old, &[1, 0, 2, 3]), one);
    assert!(RowSorter::carry(&ListSelection::default(), &old, &[3, 2, 1, 0]).is_empty());
}

#[test]
fn the_event_log_lists_the_newest_first() {
    let alerts: Vec<Arc<Alert>> = vec![Arc::new(Alert::new("proxy", "first")), Arc::new(Alert::new("repeater", "second"))];
    assert_eq!(AlertsPanel::value_at(&alerts, 0, 1), "repeater");
    assert_eq!(AlertsPanel::value_at(&alerts, 0, 2), "second");
    assert_eq!(AlertsPanel::value_at(&alerts, 1, 2), "first");
    assert_eq!(AlertsPanel::value_at(&alerts, 2, 2), "", "a row past the end is blank");
    alerts[1].repeats.store(3, Ordering::SeqCst);
    assert_eq!(AlertsPanel::value_at(&alerts, 0, 2), "[3]  second", "two spaces after the count");
    let time = regex::Regex::new(r"^\d{1,2}:\d{2}:\d{2} (AM|PM)$").unwrap();
    let t = AlertsPanel::value_at(&alerts, 0, 0);
    assert!(time.is_match(&t), "a medium time: {t}");
}

#[test]
fn the_context_counts_a_repeated_alert_on_the_last_one() {
    let ctx = context();
    ctx.alert("proxy", "listener failed");
    ctx.alert("proxy", "listener failed");
    let alerts = ctx.alerts();
    assert_eq!(alerts.len(), 1);
    assert_eq!(AlertsPanel::value_at(&alerts, 0, 2), "[2]  listener failed");
}
