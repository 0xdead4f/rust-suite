use parking_lot::RwLock;
use std::sync::Arc;

/// A list that is copied when it changes: walking a snapshot lets a listener add or remove
/// listeners while it is being called. Identity is `Arc::ptr_eq`.
pub struct CopyOnWriteList<T: ?Sized> {
    items: RwLock<Arc<Vec<Arc<T>>>>,
}

impl<T: ?Sized> Default for CopyOnWriteList<T> {
    fn default() -> Self {
        CopyOnWriteList { items: RwLock::new(Arc::new(Vec::new())) }
    }
}

impl<T: ?Sized> CopyOnWriteList<T> {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add(&self, item: Arc<T>) {
        Arc::make_mut(&mut *self.items.write()).push(item);
    }

    pub fn add_if_absent(&self, item: Arc<T>) -> bool {
        let mut items = self.items.write();
        if items.iter().any(|x| Arc::ptr_eq(x, &item)) {
            return false;
        }
        Arc::make_mut(&mut *items).push(item);
        true
    }

    pub fn remove(&self, item: &Arc<T>) -> bool {
        let mut items = self.items.write();
        let Some(at) = items.iter().position(|x| Arc::ptr_eq(x, item)) else {
            return false;
        };
        Arc::make_mut(&mut *items).remove(at);
        true
    }

    pub fn snapshot(&self) -> Arc<Vec<Arc<T>>> {
        Arc::clone(&self.items.read())
    }
}
