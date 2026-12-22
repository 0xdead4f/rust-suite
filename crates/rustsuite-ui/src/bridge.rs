//! Events raised on other threads, queued for views on the UI thread.

use std::sync::OnceLock;

use gpui_kit::*;

/// Cheap to clone, and usable from any thread.
pub struct Poster<E>(async_channel::Sender<E>);

impl<E> Clone for Poster<E> {
    fn clone(&self) -> Self {
        Poster(self.0.clone())
    }
}

impl<E> Poster<E> {
    /// False once the view has gone.
    pub fn post(&self, event: E) -> bool {
        self.0.try_send(event).is_ok()
    }
}

/// `apply` gets everything posted since its last batch, in order, on the UI thread, for as long as
/// the view lives.
pub fn connect<V: 'static, E: 'static>(cx: &mut Context<V>, apply: impl Fn(&mut V, Vec<E>, &mut Context<V>) + 'static) -> Poster<E> {
    let (tx, rx) = async_channel::unbounded::<E>();
    cx.spawn(async move |this, cx| {
        while let Ok(first) = rx.recv().await {
            let mut batch = vec![first];
            while let Ok(e) = rx.try_recv() {
                batch.push(e);
            }
            if this.update(cx, |view, cx| apply(view, batch, cx)).is_err() {
                break;
            }
        }
    })
    .detach();
    Poster(tx)
}

/// [`connect`] for batches that need the view's window, to make editors or dialogs.
pub fn connect_in<V: 'static, E: 'static>(window: &Window, cx: &mut Context<V>, apply: impl Fn(&mut V, Vec<E>, &mut Window, &mut Context<V>) + 'static) -> Poster<E> {
    let (tx, rx) = async_channel::unbounded::<E>();
    cx.spawn_in(window, async move |this, cx| {
        while let Ok(first) = rx.recv().await {
            let mut batch = vec![first];
            while let Ok(e) = rx.try_recv() {
                batch.push(e);
            }
            let done = cx.update(|window, cx| this.update(cx, |view, cx| apply(view, batch, window, cx)));
            if !matches!(done, Ok(Ok(()))) {
                break;
            }
        }
    })
    .detach();
    Poster(tx)
}

/// What `work` makes, on a thread of its own: it may wait for long, and would hold up all else on one of the executor's.
pub fn apart<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> impl Future<Output = Option<T>> {
    let (tx, rx) = async_channel::bounded(1);
    std::thread::spawn(move || tx.try_send(work()).is_ok());
    async move { rx.recv().await.ok() }
}

type Job = Box<dyn FnOnce(&mut App) + Send>;

static LATER: OnceLock<async_channel::Sender<Job>> = OnceLock::new();

pub fn init(cx: &mut App) {
    let (tx, rx) = async_channel::unbounded::<Job>();
    if LATER.set(tx).is_err() {
        return;
    }
    cx.spawn(async move |cx| {
        while let Ok(job) = rx.recv().await {
            cx.update(job);
        }
    })
    .detach();
}

/// Run `f` on the UI thread soon, from any thread. False before [`init`] or once the application
/// has gone.
pub fn invoke_later(f: impl FnOnce(&mut App) + Send + 'static) -> bool {
    LATER.get().is_some_and(|tx| tx.try_send(Box::new(f)).is_ok())
}
