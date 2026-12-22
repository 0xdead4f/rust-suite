use super::{Bytes, HttpMessage, HttpService, ProjectObjectFilter, ProjectStore};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicI32, Ordering};

static SEQ: AtomicI32 = AtomicI32::new(0);

/// One exchange, as recorded by any tool. Its bodies move to disk while the UI reads it, so the
/// snapshot, the offsets and the dropped bodies change under one lock: a reader never sees a
/// half-offloaded entry.
#[derive(Debug, Serialize, Deserialize)]
pub struct LogEntry {
    /// Changes only as the entry joins another project, where it may be taken.
    number: AtomicI32,
    tool: String,
    service: HttpService,
    /// Epoch milliseconds.
    time: i64,
    state: RwLock<EntryState>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
struct EntryState {
    request: Option<Arc<HttpMessage>>,
    response: Option<Arc<HttpMessage>>,
    // The copies from before the proxy rewrote the exchange.
    original_request: Option<Arc<HttpMessage>>,
    original_response: Option<Arc<HttpMessage>>,
    remote_ip: String,
    edited: bool,
    notes: String,
    /// Deleted from the site map by the user; saved with the entry.
    off_site_map: bool,
    highlight: String,
    duration_millis: i64,
    listener_port: i32,
    error: String,

    // Set on an entry written to a project with its response body cut short.
    body_truncated: bool,
    full_response_length: usize,

    // With a disk store attached, the messages are written to it and dropped from the heap;
    // `request()` and `response()` load them back. The offsets are saved, the store is not.
    #[serde(skip)]
    body_store: Option<Arc<ProjectStore>>,
    req_off: i64,
    req_len: usize,
    resp_off: i64,
    resp_len: usize,
    orig_req_off: i64,
    orig_req_len: usize,
    orig_resp_off: i64,
    orig_resp_len: usize,

    offloaded: bool,
    /// Taken when the bodies are offloaded, so no column or filter reads the disk. Empty until then.
    m: Meta,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Meta {
    method: String,
    target: String,
    path: String,
    query: String,
    has_params: bool,
    extension: String,
    req_header_len: usize,
    status: i32,
    resp_len: usize,
    resp_header_len: usize,
    mime: String,
    title: String,
    cookies: String,
}

impl Default for EntryState {
    fn default() -> Self {
        EntryState {
            request: None,
            response: None,
            original_request: None,
            original_response: None,
            remote_ip: String::new(),
            edited: false,
            notes: String::new(),
            off_site_map: false,
            highlight: String::new(),
            duration_millis: -1,
            listener_port: 0,
            error: String::new(),
            body_truncated: false,
            full_response_length: 0,
            body_store: None,
            req_off: -1,
            req_len: 0,
            resp_off: -1,
            resp_len: 0,
            orig_req_off: -1,
            orig_req_len: 0,
            orig_resp_off: -1,
            orig_resp_len: 0,
            offloaded: false,
            m: Meta::default(),
        }
    }
}

impl EntryState {
    fn load(&self, off: i64, len: usize) -> Option<Arc<HttpMessage>> {
        let store = self.body_store.as_ref()?;
        if off < 0 {
            return None;
        }
        store.read_body(off, len).ok().map(|b| Arc::new(HttpMessage::new(b)))
    }
}

fn same(a: &Option<Arc<HttpMessage>>, b: &Option<Arc<HttpMessage>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    }
}

fn next_number() -> i32 {
    SEQ.fetch_add(1, Ordering::SeqCst).wrapping_add(1)
}

impl LogEntry {
    pub fn new(tool: &str, service: HttpService, request: impl Into<Option<HttpMessage>>) -> LogEntry {
        LogEntry { number: next_number().into(), tool: tool.to_string(), ..LogEntry::link(service, request) }
    }

    /// An item known only from a link to it: never requested or recorded, so it has no number.
    pub fn link(service: HttpService, request: impl Into<Option<HttpMessage>>) -> LogEntry {
        LogEntry {
            number: 0.into(),
            tool: "link".to_string(),
            service,
            time: chrono::Utc::now().timestamp_millis(),
            state: RwLock::new(EntryState { request: request.into().map(Arc::new), ..EntryState::default() }),
        }
    }

    /// Keeps the number and time. The offload state is not copied.
    fn copy_with(&self, response: Option<Arc<HttpMessage>>) -> LogEntry {
        let st = self.state.read();
        LogEntry {
            number: self.number().into(),
            tool: self.tool.clone(),
            service: self.service.clone(),
            time: self.time,
            state: RwLock::new(EntryState {
                request: st.request.clone(),
                response,
                original_request: st.original_request.clone(),
                original_response: st.original_response.clone(),
                remote_ip: st.remote_ip.clone(),
                edited: st.edited,
                notes: st.notes.clone(),
                off_site_map: st.off_site_map,
                highlight: st.highlight.clone(),
                // Tells the path, the status and so on of a message that could not be read back.
                m: st.m.clone(),
                duration_millis: st.duration_millis,
                listener_port: st.listener_port,
                error: st.error.clone(),
                body_truncated: st.body_truncated,
                full_response_length: st.full_response_length,
                ..EntryState::default()
            }),
        }
    }

    pub fn set_counter(v: i32) {
        SEQ.store(v, Ordering::SeqCst);
    }

    /// No entry made from here on has a number up to `v`.
    pub(crate) fn count_from(v: i32) {
        SEQ.fetch_max(v, Ordering::SeqCst);
    }

    pub fn number(&self) -> i32 {
        self.number.load(Ordering::SeqCst)
    }
    pub(crate) fn renumber(&self) {
        self.number.store(next_number(), Ordering::SeqCst);
    }
    pub fn tool(&self) -> &str {
        &self.tool
    }
    pub fn service(&self) -> &HttpService {
        &self.service
    }
    pub fn request(&self) -> Option<Arc<HttpMessage>> {
        let st = self.state.read();
        st.request.clone().or_else(|| st.load(st.req_off, st.req_len))
    }
    pub fn response(&self) -> Option<Arc<HttpMessage>> {
        let st = self.state.read();
        st.response.clone().or_else(|| st.load(st.resp_off, st.resp_len))
    }

    pub(crate) fn rebind(&self, store: Arc<ProjectStore>) {
        self.state.write().body_store = Some(store);
    }

    pub fn offloaded(&self) -> bool {
        self.state.read().offloaded
    }

    /// A copy with its messages in the heap, and whether every one of them could be read back.
    fn resident_copy(&self) -> (LogEntry, bool) {
        let st = self.state.read().clone();
        let mut whole = true;
        let mut read = |m: &Option<Arc<HttpMessage>>, off: i64, len: usize| {
            let m = m.clone().or_else(|| st.load(off, len));
            whole &= m.is_some() || off < 0;
            m
        };
        let (req, resp) = (read(&st.request, st.req_off, st.req_len), read(&st.response, st.resp_off, st.resp_len));
        let (oreq, oresp) = (read(&st.original_request, st.orig_req_off, st.orig_req_len), read(&st.original_response, st.orig_resp_off, st.orig_resp_len));
        let mut c = self.copy_with(resp);
        let to = c.state.get_mut();
        to.request = req;
        to.original_request = oreq;
        to.original_response = oresp;
        (c, whole)
    }

    pub(crate) fn bodies_resident(&self) -> bool {
        let st = self.state.read();
        st.request.is_some() || st.response.is_some()
    }

    /// Take over the bodies of `copy`, a copy of this entry, wherever it keeps them. The
    /// user's marks stay this entry's own; returns whether they changed since the copy.
    pub(crate) fn adopt(&self, copy: &LogEntry) -> bool {
        let new = copy.state.read().clone();
        let mut st = self.state.write();
        let old = std::mem::replace(&mut *st, new);
        let changed = (&old.notes, &old.highlight, old.off_site_map) != (&st.notes, &st.highlight, st.off_site_map);
        st.notes = old.notes;
        st.highlight = old.highlight;
        st.off_site_map = old.off_site_map;
        changed
    }

    /// Bring bodies on disk back into the heap. Returns whether every one could be read.
    pub(crate) fn recall(&self) -> bool {
        let (copy, whole) = self.resident_copy();
        self.adopt(&copy);
        whole
    }

    /// This entry's index record: the entry serialised with its bodies left on
    /// disk, so only the metadata and the body offsets are written. The caller
    /// offloads first, so the bodies are gone and nothing heavy is inlined.
    pub fn index_bytes(&self) -> io::Result<Vec<u8>> {
        serde_json::to_vec(self).map_err(io::Error::other)
    }

    pub fn from_index(b: &[u8], store: &Arc<ProjectStore>) -> io::Result<LogEntry> {
        let e: LogEntry = ProjectObjectFilter::for_index(b)?;
        e.rebind(Arc::clone(store));
        Ok(e)
    }

    /// An independent copy, slimmed per the save options, its bodies in `target`, and whether it is
    /// whole: a body that cannot be read back is missing from it.
    pub fn written_to(&self, target: &Arc<ProjectStore>, cap_bytes: i32) -> io::Result<(Arc<LogEntry>, bool)> {
        let (c, whole) = self.resident_copy();
        let s = Arc::new(c).slim(cap_bytes);
        s.offload(target)?;
        Ok((s, whole))
    }

    /// Write the messages to `store` and drop them from the heap, keeping the metadata snapshot.
    pub(crate) fn offload(&self, store: &Arc<ProjectStore>) -> io::Result<()> {
        let (req, resp, oreq, oresp) = {
            let st = self.state.read();
            (st.request.clone(), st.response.clone(), st.original_request.clone(), st.original_response.clone())
        };
        let append = |m: &Option<Arc<HttpMessage>>| -> io::Result<Option<(i64, usize)>> {
            match m {
                Some(m) => Ok(Some((store.append(ProjectStore::BODY, m.raw())?, m.length()))),
                None => Ok(None),
            }
        };
        let (req_at, resp_at) = (append(&req)?, append(&resp)?);
        let (oreq_at, oresp_at) = (append(&oreq)?, append(&oresp)?);
        // A body set while this one was being written stays in the heap for the next offload.
        let mut st = self.state.write();
        st.body_store = Some(Arc::clone(store));
        if let Some(r) = &req {
            st.m.method = r.method();
            st.m.target = r.request_target();
            st.m.path = r.path();
            st.m.query = r.query();
            st.m.has_params = r.has_parameters();
            st.m.extension = r.file_extension();
            st.m.req_header_len = r.body_offset();
        }
        if let Some(r) = &resp {
            st.m.status = r.status_code();
            st.m.resp_len = r.length();
            st.m.resp_header_len = r.body_offset();
            st.m.mime = r.mime_type().to_string();
            st.m.title = r.html_title();
            st.m.cookies = cookies_of(r);
        }
        if let Some((off, len)) = req_at {
            (st.req_off, st.req_len) = (off, len);
        }
        if let Some((off, len)) = resp_at {
            (st.resp_off, st.resp_len) = (off, len);
        }
        if let Some((off, len)) = oreq_at {
            (st.orig_req_off, st.orig_req_len) = (off, len);
        }
        if let Some((off, len)) = oresp_at {
            (st.orig_resp_off, st.orig_resp_len) = (off, len);
        }
        st.offloaded = true;
        if same(&st.original_response, &oresp) {
            st.original_response = None;
        }
        if same(&st.original_request, &oreq) {
            st.original_request = None;
        }
        if same(&st.response, &resp) {
            st.response = None;
        }
        if same(&st.request, &req) {
            st.request = None;
        }
        Ok(())
    }

    pub fn original_request(&self) -> Option<Arc<HttpMessage>> {
        let st = self.state.read();
        st.original_request.clone().or_else(|| st.load(st.orig_req_off, st.orig_req_len))
    }

    /// Before any change by the proxy; `None` when nothing was modified.
    pub fn original_response(&self) -> Option<Arc<HttpMessage>> {
        let st = self.state.read();
        st.original_response.clone().or_else(|| st.load(st.orig_resp_off, st.orig_resp_len))
    }

    pub fn time(&self) -> i64 {
        self.time
    }
    pub fn remote_ip(&self) -> String {
        self.state.read().remote_ip.clone()
    }
    pub fn edited(&self) -> bool {
        self.state.read().edited
    }
    pub fn notes(&self) -> String {
        self.state.read().notes.clone()
    }
    pub fn highlight(&self) -> String {
        self.state.read().highlight.clone()
    }
    pub fn duration_millis(&self) -> i64 {
        self.state.read().duration_millis
    }
    pub fn error(&self) -> String {
        self.state.read().error.clone()
    }

    pub fn set_response(&self, m: impl Into<Option<HttpMessage>>) {
        self.state.write().response = m.into().map(Arc::new);
    }
    pub fn set_original_request(&self, m: impl Into<Option<HttpMessage>>) {
        self.state.write().original_request = m.into().map(Arc::new);
    }
    pub fn set_original_response(&self, m: impl Into<Option<HttpMessage>>) {
        self.state.write().original_response = m.into().map(Arc::new);
    }
    pub fn set_remote_ip<'a>(&self, s: impl Into<Option<&'a str>>) {
        self.state.write().remote_ip = s.into().unwrap_or("").to_string();
    }
    pub fn set_edited(&self, b: bool) {
        self.state.write().edited = b;
    }
    pub fn set_notes<'a>(&self, s: impl Into<Option<&'a str>>) {
        self.state.write().notes = s.into().unwrap_or("").to_string();
    }
    pub fn off_site_map(&self) -> bool {
        self.state.read().off_site_map
    }
    pub fn set_off_site_map(&self, off: bool) {
        self.state.write().off_site_map = off;
    }
    pub fn set_highlight<'a>(&self, s: impl Into<Option<&'a str>>) {
        self.state.write().highlight = s.into().unwrap_or("").to_string();
    }
    pub fn set_duration_millis(&self, v: i64) {
        self.state.write().duration_millis = v;
    }
    /// The proxy listener's port; 0 when the request did not come through one.
    pub fn listener_port(&self) -> i32 {
        self.state.read().listener_port
    }
    pub fn set_listener_port(&self, p: i32) {
        self.state.write().listener_port = p;
    }
    pub fn set_error<'a>(&self, s: impl Into<Option<&'a str>>) {
        self.state.write().error = s.into().unwrap_or("").to_string();
    }

    pub fn body_truncated(&self) -> bool {
        self.state.read().body_truncated
    }

    /// What a viewer says above a response that failed, or whose body is not all here.
    pub fn body_note(&self) -> Option<String> {
        let st = self.state.read();
        if !st.error.is_empty() {
            return Some(format!("Error: {}", st.error));
        }
        st.body_truncated.then(|| format!("Response body truncated to the project's size limit; the full response was {} bytes with headers.", st.full_response_length))
    }

    /// The entry as written to a project: itself, or a copy whose body is cut at `cap_bytes` (0 for no cap).
    pub fn slim(self: &Arc<Self>, cap_bytes: i32) -> Arc<LogEntry> {
        let (response, truncated) = {
            let st = self.state.read();
            let Some(r) = &st.response else { return Arc::clone(self) };
            (Arc::clone(r), st.body_truncated)
        };
        let body_len = response.length() - response.body_offset();
        if cap_bytes > 0 && body_len > cap_bytes as usize && !truncated {
            let cut = HttpMessage::new(Bytes::slice(response.raw(), 0, response.body_offset() + cap_bytes as usize));
            let mut c = self.copy_with(Some(Arc::new(cut)));
            let st = c.state.get_mut();
            st.body_truncated = true;
            st.full_response_length = response.length();
            st.original_response = None;
            return Arc::new(c);
        }
        Arc::clone(self)
    }

    /// The messages' size, original copies included.
    pub fn bytes(&self) -> i64 {
        let st = self.state.read();
        let len = |m: &Option<Arc<HttpMessage>>, off_len: usize| m.as_ref().map_or(off_len, |m| m.length()) as i64;
        len(&st.request, st.req_len) + len(&st.response, st.resp_len) + len(&st.original_request, st.orig_req_len) + len(&st.original_response, st.orig_resp_len)
    }

    // The getters below read the live message or the snapshot, never the disk.

    pub fn method(&self) -> String {
        let st = self.state.read();
        st.request.as_ref().map_or_else(|| st.m.method.clone(), |r| r.method())
    }

    pub fn has_parameters(&self) -> bool {
        let st = self.state.read();
        st.request.as_ref().map_or(st.m.has_params, |r| r.has_parameters())
    }

    pub fn file_extension(&self) -> String {
        let st = self.state.read();
        st.request.as_ref().map_or_else(|| st.m.extension.clone(), |r| r.file_extension())
    }

    pub fn has_request(&self) -> bool {
        let st = self.state.read();
        st.request.is_some() || st.req_off >= 0
    }
    pub fn has_response(&self) -> bool {
        let st = self.state.read();
        st.response.is_some() || st.resp_off >= 0
    }

    pub fn request_path(&self) -> String {
        let st = self.state.read();
        st.request.as_ref().map_or_else(|| st.m.path.clone(), |r| r.path())
    }

    /// Without the leading '?'.
    pub fn request_query(&self) -> String {
        let st = self.state.read();
        st.request.as_ref().map_or_else(|| st.m.query.clone(), |r| r.query())
    }

    pub fn request_header_bytes(&self) -> usize {
        let st = self.state.read();
        st.request.as_ref().map_or(st.m.req_header_len, |r| r.body_offset())
    }
    pub fn request_body_bytes(&self) -> usize {
        let st = self.state.read();
        st.request.as_ref().map_or(st.req_len.saturating_sub(st.m.req_header_len), |r| r.length() - r.body_offset())
    }
    pub fn response_header_bytes(&self) -> usize {
        let st = self.state.read();
        st.response.as_ref().map_or(st.m.resp_header_len, |r| r.body_offset())
    }
    pub fn response_body_bytes(&self) -> usize {
        let st = self.state.read();
        st.response.as_ref().map_or(st.resp_len.saturating_sub(st.m.resp_header_len), |r| r.length() - r.body_offset())
    }

    pub fn url(&self) -> String {
        let t = self.path_and_query();
        if t.starts_with("http://") || t.starts_with("https://") {
            return t;
        }
        if t.is_empty() {
            return self.service.url();
        }
        if t.starts_with('/') { format!("{}{t}", self.service.url()) } else { format!("{}/{t}", self.service.url()) }
    }

    pub fn path_and_query(&self) -> String {
        let st = self.state.read();
        match &st.request {
            Some(r) => r.request_target(),
            None if st.req_off >= 0 || !st.m.target.is_empty() => st.m.target.clone(),
            None => "/".to_string(),
        }
    }

    pub fn status(&self) -> i32 {
        let st = self.state.read();
        st.response.as_ref().map_or(st.m.status, |r| r.status_code())
    }

    /// The status as a table shows it: blank while there is no response.
    pub fn status_text(&self) -> String {
        match self.status() {
            0 if self.error().is_empty() => String::new(),
            0 => "Error".to_string(),
            n => n.to_string(),
        }
    }

    /// As received, even when the project holds less of it.
    pub fn response_len(&self) -> usize {
        let st = self.state.read();
        if st.body_truncated {
            return st.full_response_length;
        }
        st.response.as_ref().map_or(st.m.resp_len, |r| r.length())
    }

    pub fn mime_type(&self) -> String {
        let st = self.state.read();
        st.response.as_ref().map_or_else(|| st.m.mime.clone(), |r| r.mime_type().to_string())
    }

    pub fn title(&self) -> String {
        let st = self.state.read();
        st.response.as_ref().map_or_else(|| st.m.title.clone(), |r| r.html_title())
    }

    pub fn cookies(&self) -> String {
        let st = self.state.read();
        st.response.as_ref().map_or_else(|| st.m.cookies.clone(), |r| cookies_of(r))
    }
}

fn cookies_of(r: &HttpMessage) -> String {
    let cookies = r.headers("Set-Cookie");
    let names = cookies.iter().filter_map(|c| c.split_once('=')).map(|(name, _)| name).filter(|name| !name.is_empty());
    names.collect::<Vec<_>>().join("; ")
}
