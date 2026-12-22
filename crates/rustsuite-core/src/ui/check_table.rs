//! Named rows with tick-box columns, a header box per column that sets the whole column, and
//! locked rows; what a press on the grid does is worked out here from its position.

/// What the table shows and changes; tick columns are numbered from 0.
pub trait CheckRows {
    fn count(&self) -> usize;
    fn name(&self, row: usize) -> String;
    /// False leaves the cell empty: the row has no such setting.
    fn has(&self, _row: usize, _column: usize) -> bool {
        true
    }
    fn get(&self, row: usize, column: usize) -> bool;
    fn set(&self, row: usize, column: usize, value: bool);
    /// A locked row is always as it is, and is marked with a padlock.
    fn locked(&self, _row: usize) -> bool {
        false
    }
    /// A cell that is shown ticked or not but cannot be changed.
    fn fixed(&self, row: usize, _column: usize) -> bool {
        self.locked(row)
    }
    fn move_row(&self, from: usize, to: usize);
}

pub const CHECK_TABLE_HEADER: i32 = 27;

/// Each given width at the smallest font, grown by 11.67% per pixel of font growth.
pub fn check_table_widths(widths: &[i32], growth: i32) -> Vec<i32> {
    let k = 1.0f32 + 0.1167f32 * growth as f32;
    widths.iter().map(|&w| (w as f32 * k + 0.5).floor() as i32).collect()
}

/// 1 when every changeable box of the column is ticked, 0 when none is (or none can change), -1
/// when they differ.
pub fn column_state(rows: &dyn CheckRows, column: usize) -> i32 {
    let (mut on, mut all) = (0, 0);
    for r in 0..rows.count() {
        if !rows.has(r, column) || rows.fixed(r, column) {
            continue;
        }
        all += 1;
        if rows.get(r, column) {
            on += 1;
        }
    }
    if all == 0 || on == 0 {
        0
    } else if on == all {
        1
    } else {
        -1
    }
}

/// `widths` is padlock, name, then the tick columns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckGrid {
    pub widths: Vec<i32>,
    pub row: i32,
    pub boxed: i32,
}

impl CheckGrid {
    pub fn new(widths: &[i32], growth: i32) -> CheckGrid {
        CheckGrid { widths: check_table_widths(widths, growth), row: 18 + growth, boxed: 14 + growth }
    }

    pub fn total(&self) -> i32 {
        self.widths.iter().sum()
    }

    pub fn left(&self, column: usize) -> i32 {
        self.widths.iter().take(column).sum()
    }

    pub fn height(&self, count: usize) -> i32 {
        CHECK_TABLE_HEADER + 1 + count as i32 * self.row
    }

    /// On a tick column's header it sets the whole column (or clears it once all are ticked); near a
    /// row's box it flips that cell when it can change; anywhere else it selects the row under it, or
    /// none. Returns the selection after the press.
    pub fn press(&self, rows: &dyn CheckRows, ticks: usize, selected: Option<usize>, x: i32, y: i32) -> Option<usize> {
        for c in 0..ticks {
            let cx = self.left(c + 2);
            let Some(&w) = self.widths.get(c + 2) else { break };
            if x < cx || x >= cx + w {
                continue;
            }
            if y < CHECK_TABLE_HEADER {
                let to = column_state(rows, c) != 1;
                for r in 0..rows.count() {
                    if rows.has(r, c) && !rows.fixed(r, c) {
                        rows.set(r, c, to);
                    }
                }
                return selected;
            }
            // Truncates toward zero, so the header's rule counts as row 0.
            let r = (y - CHECK_TABLE_HEADER - 1) / self.row;
            if r >= 0 && (r as usize) < rows.count() && x < cx + 5 + self.boxed + 4 {
                let r = r as usize;
                if rows.has(r, c) && !rows.fixed(r, c) {
                    rows.set(r, c, !rows.get(r, c));
                }
                return selected;
            }
        }
        let r = if y < CHECK_TABLE_HEADER { -1 } else { (y - CHECK_TABLE_HEADER - 1) / self.row };
        (r >= 0 && (r as usize) < rows.count()).then_some(r as usize)
    }
}

/// The row the selection moves to, or `None` with nothing changed.
pub fn check_table_move(rows: &dyn CheckRows, selected: Option<usize>, by: i32) -> Option<usize> {
    let from = selected?;
    let to = from as i64 + i64::from(by);
    if to < 0 || to >= rows.count() as i64 {
        return None;
    }
    let to = to as usize;
    if rows.locked(from) || rows.locked(to) {
        return None;
    }
    rows.move_row(from, to);
    Some(to)
}
