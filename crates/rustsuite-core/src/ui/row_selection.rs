//! Tells a table's viewer when the selected item changes, and only then: a table that clears and
//! restores its selection on the same item, as a sorted one does for every row added, is no change.

pub struct RowSelection<K> {
    last: Option<K>,
}

impl<K> Default for RowSelection<K> {
    fn default() -> Self {
        Self { last: None }
    }
}

impl<K: PartialEq> RowSelection<K> {
    pub fn new() -> Self {
        Self::default()
    }

    /// `row` is the selected model row, `adjusting` whether the selection is still being made, `item_at`
    /// the identity of the item a model row stands for (`None` when the row has left the model).
    pub fn changed(&mut self, row: Option<usize>, adjusting: bool, item_at: impl FnOnce(usize) -> Option<K>) -> bool {
        if row.is_none() && adjusting {
            return false;
        }
        let item = match row {
            Some(r) => match item_at(r) {
                Some(item) => Some(item),
                None => return false, // the row left the model as this was heard
            },
            None => None,
        };
        if item == self.last {
            return false;
        }
        self.last = item;
        true
    }

    pub fn current(&self) -> Option<&K> {
        self.last.as_ref()
    }
}
