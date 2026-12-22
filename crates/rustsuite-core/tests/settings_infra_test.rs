use std::cell::RefCell;

use rustsuite_core::core::Settings;
use rustsuite_core::ui::{
    CHECK_TABLE_HEADER, CheckGrid, CheckRows, KeyedRows, Kind, ListSelection, check_table_move, check_table_widths, choice_match, clear_prefix, column_state, combo_index,
    is_password_column, number_value, radio_index, read_all_lines, text_lines,
};

fn row(cells: &[&str]) -> Vec<String> {
    cells.iter().map(|c| c.to_string()).collect()
}

#[test]
fn keyed_rows_load_pads_short_lines_and_drops_extra_cells() {
    let mut k = KeyedRows::new(&["Enabled", "Host", "IP"]);
    k.load("false\ta\t1.2.3.4\n\ntrue\tb\n\tc\t5\t6\textra\n");
    assert_eq!(k.rows(), vec![row(&["false", "a", "1.2.3.4"]), row(&["true", "b", ""]), row(&["", "c", "5"])]);
    // An empty Enabled cell reads as on: only "false" is off.
    assert!(!k.is_enabled(0));
    assert!(k.is_enabled(2));
}

#[test]
fn a_file_of_lines_that_cannot_be_read_is_named_with_the_reason() {
    let file = std::env::temp_dir().join(format!("lines-{}", std::process::id()));
    let os = std::fs::read(&file).unwrap_err().to_string();
    let reason = &os[..os.find(" (os error").unwrap()];
    assert_eq!(read_all_lines(&file), Err(format!("{} ({reason})", file.display())));
    std::fs::write(&file, [0xFF, 0xFE]).unwrap();
    assert_eq!(read_all_lines(&file), Err(format!("{} (not UTF-8 text)", file.display())));
    std::fs::remove_file(file).unwrap();
}

#[test]
fn keyed_rows_serialize_ends_each_row_and_flattens_newlines() {
    let mut k = KeyedRows::new(&["Name", "Value"]);
    k.add(row(&["a", "one\ntwo"]));
    k.add(row(&["b", ""]));
    assert_eq!(k.serialize(), "a\tone two\nb\t\n");
    let mut back = KeyedRows::new(&["Name", "Value"]);
    back.load(&k.serialize());
    assert_eq!(back.rows(), vec![row(&["a", "one two"]), row(&["b", ""])]);
}

#[test]
fn keyed_rows_tab_inside_a_cell_shifts_the_columns() {
    // Tabs are not escaped: the cell spills into the next column on reload.
    let mut k = KeyedRows::new(&["Name", "Value", "Note"]);
    k.add(row(&["a\tb", "c", "d"]));
    let mut back = KeyedRows::new(&["Name", "Value", "Note"]);
    back.load(&k.serialize());
    assert_eq!(back.row(0), row(&["a", "b", "c"]).as_slice());
}

#[test]
fn keyed_rows_blank_is_enabled_and_lines_split_at_any_ending() {
    let k = KeyedRows::new(&["Enabled", "URL"]);
    assert_eq!(k.blank(), row(&["true", ""]));
    let lines = text_lines("one\r\n  \n two \rthree\n");
    assert_eq!(lines, vec!["one", "  ", " two ", "three"]);
}

#[test]
fn keyed_rows_move_keeps_within_the_table() {
    let mut k = KeyedRows::new(&["Name"]);
    for n in ["a", "b", "c"] {
        k.add(row(&[n]));
    }
    assert_eq!(k.move_row(Some(0), -1), None);
    assert_eq!(k.move_row(None, 1), None);
    assert_eq!(k.move_row(Some(0), 1), Some(1));
    assert_eq!(k.rows(), vec![row(&["b"]), row(&["a"]), row(&["c"])]);
    assert_eq!(k.move_row(Some(2), 1), None);
}

#[test]
fn keyed_rows_form_row_keeps_locked_cells_and_the_enabled_tick() {
    let k = KeyedRows::new(&["Enabled", "Name", "Created", "Key"]);
    let old = row(&["false", "n", "2026-01-01", "secret"]);
    // Created and Key are locked: not in the form.
    let edited = k.form_row(Some(&old), &[None, Some("renamed".into()), None, None]);
    assert_eq!(edited, row(&["false", "renamed", "2026-01-01", "secret"]));
    let added = k.form_row(None, &[None, Some("new".into()), None, None]);
    assert_eq!(added, row(&["true", "new", "", ""]));
}

#[test]
fn keyed_rows_store_round_trips_through_settings() {
    let s = Settings::in_memory();
    let key = "test.keyed.roundtrip";
    let mut k = KeyedRows::new(&["Enabled", "Host"]);
    k.add(row(&["true", "a"]));
    k.set_enabled(0, false);
    k.save(&s, key);
    assert_eq!(s.get(key, ""), "false\ta\n");
    let mut back = KeyedRows::new(&["Enabled", "Host"]);
    back.read(&s, key);
    assert_eq!(back.rows(), k.rows());
}

#[test]
fn keyed_table_form_helpers() {
    assert!(is_password_column("Password"));
    assert!(is_password_column("Proxy PASSWORD hash"));
    assert!(!is_password_column("Pass"));
    let values = row(&["Once", "Daily", "daily"]);
    assert_eq!(choice_match(&values, "DAILY"), Some(2));
    assert_eq!(choice_match(&values, "weekly"), None);
}

struct Grid {
    names: RefCell<Vec<&'static str>>,
    on: RefCell<Vec<[bool; 2]>>,
}

impl CheckRows for Grid {
    fn count(&self) -> usize {
        self.names.borrow().len()
    }
    fn name(&self, row: usize) -> String {
        self.names.borrow()[row].to_string()
    }
    fn has(&self, row: usize, column: usize) -> bool {
        !(row == 2 && column == 1)
    }
    fn get(&self, row: usize, column: usize) -> bool {
        self.locked(row) || self.on.borrow()[row][column]
    }
    fn set(&self, row: usize, column: usize, value: bool) {
        self.on.borrow_mut()[row][column] = value;
    }
    fn locked(&self, row: usize) -> bool {
        self.names.borrow()[row] == "Selection"
    }
    fn move_row(&self, from: usize, to: usize) {
        let n = self.names.borrow_mut().remove(from);
        self.names.borrow_mut().insert(to, n);
        let v = self.on.borrow_mut().remove(from);
        self.on.borrow_mut().insert(to, v);
    }
}

fn grid() -> Grid {
    Grid { names: RefCell::new(vec!["Selection", "Headers", "Cookies"]), on: RefCell::new(vec![[false, false], [true, false], [false, false]]) }
}

#[test]
fn check_table_widths_grow_a_ninth_per_pixel() {
    assert_eq!(check_table_widths(&[83, 205, 120], 0), vec![83, 205, 120]);
    // At the usual 13px the table is measured just under a quarter wider.
    assert_eq!(check_table_widths(&[83, 205, 120, 179, 150], 2), vec![102, 253, 148, 221, 185]);
}

#[test]
fn check_table_column_state_ignores_fixed_and_missing_cells() {
    let g = grid();
    // Column 0: Headers on, Cookies off (Selection is locked).
    assert_eq!(column_state(&g, 0), -1);
    g.set(2, 0, true);
    assert_eq!(column_state(&g, 0), 1);
    // Column 1: Headers off; Cookies has no such cell.
    assert_eq!(column_state(&g, 1), 0);
}

#[test]
fn check_table_header_press_sets_or_clears_the_column() {
    let g = grid();
    let geo = CheckGrid::new(&[20, 100, 60, 60], 0);
    let x = geo.left(2) + 10;
    assert_eq!(geo.press(&g, 2, None, x, 5), None);
    assert!(g.on.borrow()[1][0] && g.on.borrow()[2][0]);
    assert!(!g.on.borrow()[0][0], "a locked row is left alone");
    geo.press(&g, 2, None, x, 5);
    assert!(!g.on.borrow()[1][0] && !g.on.borrow()[2][0]);
}

#[test]
fn check_table_row_press_flips_near_the_box_and_selects_elsewhere() {
    let g = grid();
    let geo = CheckGrid::new(&[20, 100, 60, 60], 0);
    let row1 = CHECK_TABLE_HEADER + 1 + 18 + 4;
    let near = geo.left(2) + 5 + 14 + 3;
    assert_eq!(geo.press(&g, 2, Some(0), near, row1), Some(0), "flipping keeps the selection");
    assert!(!g.on.borrow()[1][0]);
    // Past the box, in the same column, the press selects the row.
    assert_eq!(geo.press(&g, 2, None, geo.left(2) + 40, row1), Some(1));
    // On the name column it selects; below the rows it clears.
    assert_eq!(geo.press(&g, 2, Some(1), 30, CHECK_TABLE_HEADER + 1 + 2 * 18 + 2), Some(2));
    assert_eq!(geo.press(&g, 2, Some(1), 30, CHECK_TABLE_HEADER + 1 + 9 * 18), None);
    // A locked row's boxes do not change.
    geo.press(&g, 2, None, near, CHECK_TABLE_HEADER + 2);
    assert!(!g.on.borrow()[0][0]);
}

#[test]
fn check_table_move_refuses_locked_rows() {
    let g = grid();
    assert_eq!(check_table_move(&g, Some(1), -1), None, "the locked row cannot be passed");
    assert_eq!(check_table_move(&g, Some(1), 1), Some(2));
    assert_eq!(*g.names.borrow(), vec!["Selection", "Cookies", "Headers"]);
    assert_eq!(check_table_move(&g, Some(2), 1), None);
    assert_eq!(check_table_move(&g, None, 1), None);
}

#[test]
fn settings_page_clear_prefix_removes_only_that_prefix() {
    let s = Settings::in_memory();
    s.set("test.clear.a", "1");
    s.set("test.clear.b", "2");
    s.set("test.clearance", "3");
    clear_prefix(&s, "test.clear.");
    assert_eq!(s.get("test.clear.a", "gone"), "gone");
    assert_eq!(s.get("test.clear.b", "gone"), "gone");
    assert_eq!(s.get("test.clearance", "gone"), "3");
}

#[test]
fn settings_page_binding_rules() {
    assert_eq!(radio_index(&["left", "right"], "right"), Some(1));
    assert_eq!(radio_index(&["left", "right"], "middle"), None);
    assert_eq!(combo_index(&["a", "b", "a"], "a"), Some(2));
    assert_eq!(number_value(" 42 "), Some(42));
    assert_eq!(number_value("+7"), Some(7));
    assert_eq!(number_value("4 2"), None);
    assert_eq!(number_value("99999999999"), None);
    assert_eq!(Kind::Both.badges(), &["User setting", "Project setting"]);
}

#[test]
fn list_selection_follows_swing_presses() {
    let mut s = ListSelection::default();
    s.press(3, false, false);
    assert_eq!(s.rows(), vec![3]);
    s.press(5, false, true);
    assert_eq!(s.rows(), vec![3, 4, 5]);
    s.press(4, true, false);
    assert_eq!(s.rows(), vec![3, 5]);
    s.press(1, true, true);
    assert_eq!(s.rows(), vec![1, 2, 3, 4, 5]);
    assert_eq!(s.first(), Some(1));
    s.clear();
    assert!(s.is_empty());
    // Below the rows a press clears, unless Shift is held; the keys move the lead and select all.
    s.press(2, false, false);
    assert!(!s.press_at(None, false, true));
    assert_eq!(s.rows(), vec![2]);
    assert_eq!(s.key(4, "down", false, true), Some(3));
    assert_eq!(s.rows(), vec![2, 3]);
    assert_eq!(s.key(4, "down", false, false), Some(3), "the last row stops Down");
    assert_eq!(s.key(4, "a", true, false), None);
    assert_eq!(s.rows(), vec![0, 1, 2, 3]);
    assert_eq!(s.key(0, "up", false, false), None);
    assert!(s.press_at(None, false, false));
    assert!(s.is_empty());
}
