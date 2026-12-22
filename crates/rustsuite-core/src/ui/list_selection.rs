//! The rows picked in a table that allows several: a press selects one row, with the menu key it
//! adds or drops one, with Shift it selects from the anchor.

use std::collections::BTreeSet;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ListSelection {
    rows: BTreeSet<usize>,
    anchor: Option<usize>,
    lead: Option<usize>,
}

impl ListSelection {
    /// `toggle` is the menu key (Ctrl, or Command on macOS), `extend` Shift.
    pub fn press(&mut self, row: usize, toggle: bool, extend: bool) {
        match (toggle, extend) {
            (false, false) => {
                self.rows.clear();
                self.rows.insert(row);
                self.anchor = Some(row);
            }
            (true, false) => {
                if !self.rows.remove(&row) {
                    self.rows.insert(row);
                }
                self.anchor = Some(row);
            }
            (false, true) => {
                let a = self.anchor.unwrap_or(row);
                self.rows.clear();
                self.rows.extend(a.min(row)..=a.max(row));
            }
            (true, true) => {
                let a = self.anchor.unwrap_or(row);
                self.rows.extend(a.min(row)..=a.max(row));
            }
        }
        self.lead = Some(row);
    }

    /// `None` is below the rows: it clears the selection unless `extend`. False when nothing changed.
    pub fn press_at(&mut self, row: Option<usize>, toggle: bool, extend: bool) -> bool {
        match row {
            Some(r) => self.press(r, toggle, extend),
            None if !extend => self.clear(),
            None => return false,
        }
        true
    }

    /// Up and Down move the selection, the menu key and A selects every row. The row to scroll to, if any.
    pub fn key(&mut self, n: usize, key: &str, secondary: bool, shift: bool) -> Option<usize> {
        if n == 0 {
            return None;
        }
        let to = match key {
            "up" => self.lead.map_or(0, |l| l.saturating_sub(1)),
            "down" => self.lead.map_or(0, |l| (l + 1).min(n - 1)),
            "a" if secondary => {
                self.press(0, false, false);
                self.press(n - 1, false, true);
                return None;
            }
            _ => return None,
        };
        self.press(to, false, shift);
        Some(to)
    }

    pub fn select(&mut self, row: usize) {
        self.press(row, false, false);
    }

    pub fn clear(&mut self) {
        self.rows.clear();
        self.anchor = None;
        self.lead = None;
    }

    pub fn first(&self) -> Option<usize> {
        self.rows.first().copied()
    }

    pub fn rows(&self) -> Vec<usize> {
        self.rows.iter().copied().collect()
    }

    pub fn contains(&self, row: usize) -> bool {
        self.rows.contains(&row)
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// The row the last press was on.
    pub fn lead(&self) -> Option<usize> {
        self.lead
    }
}
