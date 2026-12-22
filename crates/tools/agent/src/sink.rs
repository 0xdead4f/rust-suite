//! "Ask AI" and "AI scan": what the rest of the suite hands to the agent, kept until the tab takes it.

use std::sync::Arc;

use parking_lot::Mutex;
use rustsuite_core::agent::chats::Attachment;
use rustsuite_core::core::{HttpMessage, HttpService, LogEntry, MessageSink};
use rustsuite_ui::bridge::Poster;

pub struct Sent {
    /// Where the request goes, with the path the scope is asked about. Nothing for what is no request.
    pub to: Option<(HttpService, String)>,
    /// What to attach, and the sites the request names in Host. Called later: bodies are unpacked for it, which the thread
    /// that sends should not wait for.
    pub made: Box<dyn FnOnce() -> (Attachment, Vec<String>) + Send>,
}

#[derive(Default)]
pub struct Sink(Mutex<(Vec<Sent>, Option<Poster<()>>)>);

impl Sink {
    fn put(&self, to: Option<(HttpService, String)>, made: impl FnOnce() -> (Attachment, Vec<String>) + Send + 'static) {
        let mut held = self.0.lock();
        held.0.push(Sent { to, made: Box::new(made) });
        if let Some(tab) = &held.1 {
            tab.post(());
        }
    }

    /// `tab` is told when there is something to [`take`](Self::take), at once if there already is.
    pub fn connect(&self, tab: Poster<()>) {
        let mut held = self.0.lock();
        if !held.0.is_empty() {
            tab.post(());
        }
        held.1 = Some(tab);
    }

    pub fn take(&self) -> Vec<Sent> {
        std::mem::take(&mut self.0.lock().0)
    }
}

impl MessageSink for Sink {
    fn receive(&self, service: Option<&HttpService>, request: Option<&HttpMessage>, response: Option<&HttpMessage>, caption: Option<&str>) {
        let (service, request, response, caption) = (service.cloned(), request.cloned(), response.cloned(), caption.map(str::to_string));
        let to = service.clone().zip(request.as_ref().map(HttpMessage::path));
        self.put(to, move || (Attachment::exchange(service.as_ref(), request.as_ref(), response.as_ref(), None, caption.as_deref()), hosts(request.as_ref())));
    }

    fn receive_entry(&self, e: &Arc<LogEntry>) {
        let e = e.clone();
        let to = e.has_request().then(|| (e.service().clone(), e.request_path()));
        self.put(to, move || {
            let request = e.request();
            (Attachment::exchange(Some(e.service()), request.as_deref(), e.response().as_deref(), Some(e.number()), None), hosts(request.as_deref()))
        });
    }
}

fn hosts(request: Option<&HttpMessage>) -> Vec<String> {
    request.map(|r| r.headers("Host")).unwrap_or_default()
}
