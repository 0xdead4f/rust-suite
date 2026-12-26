//! The sorting and search of the suite's tables.

use std::cmp::Ordering;

use crate::ui::{ListSelection, NaturalKey};

pub struct TableSearch;

impl TableSearch {
    /// `None` keeps every row.
    pub fn filter_of(text: &str) -> Option<String> {
        let q = text.trim();
        (!q.is_empty()).then(|| q.to_string())
    }

    /// Whether some cell holds `q`, the case of ASCII letters ignored.
    pub fn keeps<S: AsRef<str>>(row: &[S], q: &str) -> bool {
        let q = q.to_ascii_lowercase();
        row.iter().any(|c| c.as_ref().to_ascii_lowercase().contains(&q))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SortKey {
    pub column: usize,
    pub ascending: bool,
}

/// At most three keys, the column clicked last first; rows that compare equal stay in model order.
/// Unsorted until a column is clicked.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RowSorter {
    keys: Vec<SortKey>,
}

impl RowSorter {
    pub const MAX_SORT_KEYS: usize = 3;

    /// A column not sorted on becomes the first key, ascending; the first key turns round; another key
    /// moves to the front, ascending.
    pub fn toggle_sort_order(&mut self, column: usize) {
        match self.keys.iter().position(|k| k.column == column) {
            Some(0) => self.keys[0].ascending = !self.keys[0].ascending,
            Some(i) => {
                self.keys.remove(i);
                self.keys.insert(0, SortKey { column, ascending: true });
            }
            None => self.keys.insert(0, SortKey { column, ascending: true }),
        }
        self.keys.truncate(Self::MAX_SORT_KEYS);
    }

    pub fn sort_keys(&self) -> &[SortKey] {
        &self.keys
    }

    /// As model rows: those `keep` lets through, in sort order.
    pub fn view<S: AsRef<str>, R: AsRef<[S]>>(&self, rows: &[R], keep: impl Fn(&[S]) -> bool) -> Vec<usize> {
        self.order((0..rows.len()).filter(|&m| keep(rows[m].as_ref())), |m, c| rows[m].as_ref().get(c).map_or("", AsRef::as_ref))
    }

    /// `cell(m, column)` is read once per row for each column sorted on, and not at all without a key.
    pub fn order<T: AsRef<str>>(&self, rows: impl Iterator<Item = usize>, cell: impl Fn(usize, usize) -> T) -> Vec<usize> {
        if self.keys.is_empty() {
            return rows.collect();
        }
        let mut keyed: Vec<(usize, Vec<NaturalKey>)> = rows.map(|m| (m, self.key(m, &cell))).collect();
        keyed.sort_by(|(a, x), (b, y)| self.compare(x, y).then(a.cmp(b)));
        keyed.into_iter().map(|(m, _)| m).collect()
    }

    /// Put `rows`, model rows after any in `view`, where [`order`](Self::order) puts them.
    pub fn insert<T: AsRef<str>>(&self, view: &mut Vec<usize>, rows: impl Iterator<Item = usize>, cell: impl Fn(usize, usize) -> T) {
        // One at a time, many would take seconds.
        if view.is_empty() {
            *view = self.order(rows, cell);
            return;
        }
        for m in rows {
            let key = self.key(m, &cell);
            let at = view.partition_point(|&v| self.compare(&self.key(v, &cell), &key).is_le());
            view.insert(at, m);
        }
    }

    fn key<T: AsRef<str>>(&self, m: usize, cell: impl Fn(usize, usize) -> T) -> Vec<NaturalKey> {
        self.keys.iter().map(|k| NaturalKey::new(cell(m, k.column).as_ref())).collect()
    }

    fn compare(&self, a: &[NaturalKey], b: &[NaturalKey]) -> Ordering {
        for (k, (x, y)) in self.keys.iter().zip(a.iter().zip(b)) {
            let o = x.compare(y);
            let o = if k.ascending { o } else { o.reverse() };
            if o != Ordering::Equal {
                return o;
            }
        }
        Ordering::Equal
    }

    /// The selection after the rows are sorted or filtered anew: the same model rows at their new
    /// places, those filtered out dropped.
    pub fn carry(selection: &ListSelection, old_view: &[usize], new_view: &[usize]) -> ListSelection {
        let rows = selection.rows();
        if rows.is_empty() {
            return selection.clone();
        }
        let mut at = vec![None; new_view.iter().max().map_or(0, |m| m + 1)];
        for (v, &m) in new_view.iter().enumerate() {
            at[m] = Some(v);
        }
        let moved = |v: usize| old_view.get(v).and_then(|&m| at.get(m).copied().flatten());
        let kept: Vec<usize> = rows.iter().filter_map(|&v| moved(v)).collect();
        if rows.len() == 1 && kept == rows {
            return selection.clone();
        }
        let lead = selection.lead().and_then(moved);
        let mut out = ListSelection::default();
        for &r in kept.iter().filter(|&&r| Some(r) != lead) {
            out.press(r, true, false);
        }
        // The lead last, so the anchor is on it too; pressed twice when it is not selected.
        if let Some(l) = lead {
            out.press(l, true, false);
            if !kept.contains(&l) {
                out.press(l, true, false);
            }
        }
        out
    }
}
