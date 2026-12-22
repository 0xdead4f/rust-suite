//! Hands messages to the UI one at a time and blocks each connection thread until its message is forwarded or
//! dropped.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use parking_lot::{Condvar, Mutex};

use crate::core::{HttpMessage, HttpService};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InterceptAction {
    #[default]
    Forward,
    Drop,
}

/// Shared as `Arc`; identity is the `Arc`.
pub struct InterceptPending {
    /// For whoever can only name it: no two in a session have the same.
    pub id: u64,
    pub service: HttpService,
    pub message: HttpMessage,
    pub is_request: bool,
    pub related_request: Option<HttpMessage>,
    state: Mutex<PendingState>,
    latch: Condvar,
}

#[derive(Default)]
struct PendingState {
    action: InterceptAction,
    edited: Option<Vec<u8>>,
    open: bool,
}

impl InterceptPending {
    pub fn new(service: HttpService, message: HttpMessage, is_request: bool, related_request: Option<HttpMessage>) -> Arc<InterceptPending> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Arc::new(InterceptPending { id: NEXT.fetch_add(1, Ordering::Relaxed), service, message, is_request, related_request, state: Mutex::default(), latch: Condvar::new() })
    }

    /// Releases the waiting thread. Later calls only overwrite the fields.
    pub fn resolve(&self, a: InterceptAction, edited_bytes: Option<Vec<u8>>) {
        let mut st = self.state.lock();
        st.action = a;
        st.edited = edited_bytes;
        st.open = true;
        self.latch.notify_all();
    }

    /// Blocks until resolved.
    pub fn await_action(&self) -> InterceptAction {
        let mut st = self.state.lock();
        while !st.open {
            self.latch.wait(&mut st);
        }
        st.action
    }

    pub fn edited_bytes(&self) -> Option<Vec<u8>> {
        self.state.lock().edited.clone()
    }

    pub fn was_edited(&self) -> bool {
        self.state.lock().edited.as_deref().is_some_and(|e| e != self.message.raw())
    }
}

/// Called on the thread that pumps the queue, with the queue locked: it must not call back into the queue.
pub trait InterceptPresenter: Send + Sync {
    fn present(&self, p: &Arc<InterceptPending>);
    fn cleared(&self, p: &Arc<InterceptPending>);
}

#[derive(Default)]
pub struct InterceptQueue(Mutex<QueueState>);

#[derive(Default)]
struct QueueState {
    waiting: VecDeque<Arc<InterceptPending>>,
    current: Option<Arc<InterceptPending>>,
    presenter: Option<Arc<dyn InterceptPresenter>>,
}

impl QueueState {
    fn pump(&mut self) {
        if self.current.is_some() {
            return;
        }
        let Some(next) = self.waiting.pop_front() else { return };
        match &self.presenter {
            Some(pr) => pr.present(&next),
            // With no presenter the message goes on at once; `completed` clears `current`.
            None => next.resolve(InterceptAction::Forward, None),
        }
        self.current = Some(next);
    }
}

impl InterceptQueue {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_presenter(&self, p: Option<Arc<dyn InterceptPresenter>>) {
        self.0.lock().presenter = p;
    }

    /// Called on a connection thread; blocks until the user decides.
    pub fn submit(&self, p: &Arc<InterceptPending>) -> InterceptAction {
        {
            let mut q = self.0.lock();
            q.waiting.push_back(p.clone());
            q.pump();
        }
        p.await_action()
    }

    /// Called by the UI once the user has acted on the current item.
    pub fn completed(&self, p: &Arc<InterceptPending>) {
        let mut q = self.0.lock();
        if q.current.take_if(|c| Arc::ptr_eq(c, p)).is_some() {
            if let Some(pr) = &q.presenter {
                pr.cleared(p);
            }
            q.pump();
        }
    }

    pub fn current(&self) -> Option<Arc<InterceptPending>> {
        self.0.lock().current.clone()
    }

    /// Not counting the current one.
    pub fn pending_count(&self) -> usize {
        self.0.lock().waiting.len()
    }

    /// Decide `a`, without edits, for the message shown and every one waiting.
    pub fn release_all(&self, a: InterceptAction) {
        let mut q = self.0.lock();
        for p in q.waiting.drain(..) {
            p.resolve(a, None);
        }
        if let Some(c) = q.current.take() {
            c.resolve(a, None);
            if let Some(pr) = &q.presenter {
                pr.cleared(&c);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn pending(path: &str) -> Arc<InterceptPending> {
        let msg = HttpMessage::new(format!("GET {path} HTTP/1.1\r\n\r\n").into_bytes());
        InterceptPending::new(HttpService::new("a.test", 80, false), msg, true, None)
    }

    /// Forwards every presented message to a channel, as a UI bridge would.
    struct ToChannel(Mutex<mpsc::Sender<(&'static str, Arc<InterceptPending>)>>);
    impl InterceptPresenter for ToChannel {
        fn present(&self, p: &Arc<InterceptPending>) {
            self.0.lock().send(("present", p.clone())).unwrap();
        }
        fn cleared(&self, p: &Arc<InterceptPending>) {
            self.0.lock().send(("cleared", p.clone())).unwrap();
        }
    }

    #[test]
    fn no_presenter_forwards_but_keeps_current_until_completed() {
        let q = InterceptQueue::new();
        let p = pending("/a");
        assert_eq!(q.submit(&p), InterceptAction::Forward);
        assert!(q.current().is_some_and(|c| Arc::ptr_eq(&c, &p)));
        q.completed(&p);
        assert!(q.current().is_none() && q.pending_count() == 0);
    }

    #[test]
    fn one_message_at_a_time_in_order_with_edits() {
        let q = Arc::new(InterceptQueue::new());
        let (tx, rx) = mpsc::channel();
        q.set_presenter(Some(Arc::new(ToChannel(Mutex::new(tx)))));
        let (a, b) = (pending("/a"), pending("/b"));
        let submit = |p: &Arc<InterceptPending>| {
            let (q, p) = (q.clone(), p.clone());
            std::thread::spawn(move || {
                let action = q.submit(&p);
                q.completed(&p);
                (action, p.edited_bytes())
            })
        };
        let first_thread = submit(&a);
        while q.current().is_none() {
            std::thread::yield_now();
        }
        let second_thread = submit(&b);
        while q.pending_count() == 0 {
            std::thread::yield_now();
        }
        let (what, first) = rx.recv().unwrap();
        assert_eq!(what, "present");
        assert!(Arc::ptr_eq(&first, &a));
        first.resolve(InterceptAction::Drop, Some(b"edited".to_vec()));
        assert!(first.was_edited());
        let (what, cleared) = rx.recv().unwrap();
        assert!(what == "cleared" && Arc::ptr_eq(&cleared, &a));
        let (what, second) = rx.recv().unwrap();
        assert!(what == "present" && Arc::ptr_eq(&second, &b));
        q.release_all(InterceptAction::Forward);
        assert_eq!(first_thread.join().unwrap(), (InterceptAction::Drop, Some(b"edited".to_vec())));
        assert_eq!(second_thread.join().unwrap(), (InterceptAction::Forward, None));
        let (what, cleared) = rx.recv().unwrap();
        assert!(what == "cleared" && Arc::ptr_eq(&cleared, &b));
        // The late `completed` finds nothing current.
        assert!(rx.try_recv().is_err());
        assert!(q.current().is_none());
    }
}
