//! The table's sorter is played by a newest-first list: adding a row clears the selection and restores
//! it on the same item, and every one of those events reaches the detector.
use rustsuite_core::ui::RowSelection;

struct Table {
    model: Vec<i32>,         // model rows, oldest first
    selected: Option<usize>, // view row; view row r is model row len-1-r (sorted descending)
    watch: RowSelection<i32>,
    shown: usize,
    item: Option<i32>,
    plain: usize,
}

impl Table {
    fn event(&mut self, adjusting: bool) {
        self.plain += 1;
        let model = &self.model;
        let row = self.selected.map(|r| model.len() - 1 - r);
        if self.watch.changed(row, adjusting, |m| model.get(m).copied()) {
            self.shown += 1;
            self.item = row.map(|m| model[m]);
        }
    }
    fn select(&mut self, view_row: usize) {
        self.selected = Some(view_row);
        self.event(false);
    }
    fn clear(&mut self) {
        self.selected = None;
        self.event(false);
    }
    fn add(&mut self, v: i32) {
        let kept = self.selected.map(|r| self.model[self.model.len() - 1 - r]);
        self.model.push(v);
        if let Some(item) = kept {
            self.selected = None;
            self.event(true);
            let m = self.model.iter().position(|x| *x == item).unwrap();
            self.selected = Some(self.model.len() - 1 - m);
            self.event(false);
        }
    }
}

#[test]
fn rows_added_to_a_newest_first_table_do_not_redraw_the_selected_item() {
    let mut t = Table { model: (1..=10).collect(), selected: None, watch: RowSelection::new(), shown: 0, item: None, plain: 0 };
    t.select(0); // the newest row, number 10
    assert_eq!(t.shown, 1, "selecting an item shows it");
    assert_eq!(t.item, Some(10), "the item selected");

    for i in 11..=510 {
        t.add(i);
    }
    assert!(t.plain > 500, "the table changed its selection for every row added: {}", t.plain);
    assert_eq!(t.shown, 1, "and the viewer was not told once");
    assert_eq!(t.selected, Some(500), "the selection moved down with its item");
    assert_eq!(t.model[t.model.len() - 1 - 500], 10, "and is still on it");

    t.select(0); // now number 510
    assert_eq!(t.shown, 2, "another item is shown");
    assert_eq!(t.item, Some(510), "the new one");

    t.clear();
    assert_eq!(t.shown, 3, "nothing selected is told too");
    assert_eq!(t.item, None, "so the viewer can go blank");

    t.select(0);
    assert_eq!(t.shown, 4, "and the same item selected again is shown again");

    t.model.clear();
    t.selected = None;
    t.event(false);
    assert_eq!(t.shown, 5, "a cleared table leaves nothing selected");
}
