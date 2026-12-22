use super::{Bytes, ProjectObjectFilter, ProjectStore};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::io;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum WsDirection {
    C2S,
    S2C,
}

impl WsDirection {
    pub fn label(self) -> &'static str {
        match self {
            WsDirection::C2S => "C2S",
            WsDirection::S2C => "S2C",
        }
    }
}

impl fmt::Display for WsDirection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum WsOp {
    Continuation,
    Text,
    Binary,
    Close,
    Ping,
    Pong,
    Other,
}

impl WsOp {
    pub fn label(self) -> &'static str {
        match self {
            WsOp::Continuation => "CONTINUATION",
            WsOp::Text => "TEXT",
            WsOp::Binary => "BINARY",
            WsOp::Close => "CLOSE",
            WsOp::Ping => "PING",
            WsOp::Pong => "PONG",
            WsOp::Other => "OTHER",
        }
    }
}

impl fmt::Display for WsOp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// A WebSocket frame the proxy saw.
#[derive(Debug, Serialize, Deserialize)]
pub struct WebSocketMessage {
    pub connection_id: i32,
    pub host: String,
    /// What its connection was opened with; `None` in a project saved before this was kept.
    #[serde(default)]
    pub url: Option<String>,
    pub direction: WsDirection,
    pub op: WsOp,
    /// Epoch milliseconds.
    pub time: i64,
    pub edited: bool,
    // The payload and its offset change together, so a reader that finds no payload finds the offset.
    state: RwLock<FrameState>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
struct FrameState {
    payload: Option<Vec<u8>>,
    /// Set when the payload is on disk. Not saved; the offset is.
    #[serde(skip)]
    payload_store: Option<Arc<ProjectStore>>,
    off: i64,
    len: usize,
    offloaded: bool,
    /// Taken when the frame is made, so a table row never decodes or loads a payload.
    preview: String,
}

impl Default for FrameState {
    fn default() -> Self {
        FrameState { payload: None, payload_store: None, off: -1, len: 0, offloaded: false, preview: String::new() }
    }
}

impl WebSocketMessage {
    pub fn new(connection_id: i32, host: &str, direction: WsDirection, op: WsOp, payload: Vec<u8>, edited: bool) -> WebSocketMessage {
        WebSocketMessage {
            connection_id,
            host: host.to_string(),
            url: None,
            direction,
            op,
            time: chrono::Utc::now().timestamp_millis(),
            edited,
            state: RwLock::new(FrameState { preview: preview_of(op, &payload), payload: Some(payload), ..FrameState::default() }),
        }
    }

    pub fn with_url(self, url: Option<String>) -> WebSocketMessage {
        WebSocketMessage { url, ..self }
    }

    fn copy_with(&self, payload: Vec<u8>) -> WebSocketMessage {
        WebSocketMessage {
            connection_id: self.connection_id,
            host: self.host.clone(),
            url: self.url.clone(),
            direction: self.direction,
            op: self.op,
            time: self.time,
            edited: self.edited,
            state: RwLock::new(FrameState { preview: preview_of(self.op, &payload), payload: Some(payload), ..FrameState::default() }),
        }
    }

    /// Loaded back from disk if it was offloaded.
    pub fn payload(&self) -> Vec<u8> {
        self.load().unwrap_or_default()
    }

    fn load(&self) -> io::Result<Vec<u8>> {
        let st = self.state.read();
        match (&st.payload, &st.payload_store) {
            (Some(p), _) => Ok(p.clone()),
            (None, Some(store)) if st.off >= 0 => store.read_body(st.off, st.len),
            _ => Ok(Vec::new()),
        }
    }

    /// A copy with its payload in the heap, and whether that could be read back.
    fn resident_copy(&self) -> (WebSocketMessage, bool) {
        let payload = self.load();
        let whole = payload.is_ok();
        let mut c = self.copy_with(payload.unwrap_or_default());
        if !whole {
            c.state.get_mut().preview = self.preview();
        }
        (c, whole)
    }

    pub fn length(&self) -> usize {
        let st = self.state.read();
        st.payload.as_ref().map_or(st.len, Vec::len)
    }

    /// UTF-8 for a text frame, hex for any other.
    pub fn text(&self) -> String {
        let p = self.payload();
        if self.op == WsOp::Text { String::from_utf8_lossy(&p).into_owned() } else { Bytes::to_hex(&p) }
    }

    pub fn preview(&self) -> String {
        self.state.read().preview.clone()
    }

    pub fn offloaded(&self) -> bool {
        self.state.read().offloaded
    }

    /// Write the payload to `store` and drop it from the heap.
    pub(crate) fn offload(&self, store: &Arc<ProjectStore>) -> io::Result<()> {
        let Some(p) = self.state.read().payload.clone() else {
            return Ok(());
        };
        let off = store.append(ProjectStore::BODY, &p)?;
        let mut st = self.state.write();
        st.payload_store = Some(Arc::clone(store));
        st.off = off;
        st.len = p.len();
        st.offloaded = true;
        st.payload = None;
        Ok(())
    }

    /// The frame without its payload, which the caller has offloaded.
    pub fn index_bytes(&self) -> io::Result<Vec<u8>> {
        serde_json::to_vec(self).map_err(io::Error::other)
    }

    pub fn from_index(b: &[u8], store: &Arc<ProjectStore>) -> io::Result<WebSocketMessage> {
        let m: WebSocketMessage = ProjectObjectFilter::for_index(b)?;
        m.state.write().payload_store = Some(Arc::clone(store));
        Ok(m)
    }

    /// An independent copy with its payload in `target`, and whether it is whole: a payload that
    /// cannot be read back is missing from it.
    pub fn written_to(&self, target: &Arc<ProjectStore>) -> io::Result<(WebSocketMessage, bool)> {
        let (c, whole) = self.resident_copy();
        c.offload(target)?;
        Ok((c, whole))
    }

    /// Take over the payload of `copy`, a copy of this frame, wherever it keeps it.
    pub(crate) fn adopt(&self, copy: &WebSocketMessage) {
        let new = copy.state.read().clone();
        *self.state.write() = new;
    }

    /// Bring a payload on disk back into the heap. Returns whether it could be read.
    pub(crate) fn recall(&self) -> bool {
        let (copy, whole) = self.resident_copy();
        self.adopt(&copy);
        whole
    }

    pub fn op_from(opcode: i32) -> WsOp {
        match opcode {
            0 => WsOp::Continuation,
            1 => WsOp::Text,
            2 => WsOp::Binary,
            8 => WsOp::Close,
            9 => WsOp::Ping,
            10 => WsOp::Pong,
            _ => WsOp::Other,
        }
    }
}

/// White space collapsed, cut to 120 UTF-16 units plus "...". Reads only the start of the payload: hex
/// of 61 bytes is already past 120.
fn preview_of(op: WsOp, p: &[u8]) -> String {
    let t = if op == WsOp::Text { String::from_utf8_lossy(p) } else { Bytes::to_hex(&p[..p.len().min(61)]).into() };
    let mut s = String::new();
    let (mut units, mut in_space) = (0, false);
    for c in t.chars() {
        let space = matches!(c, ' ' | '\t' | '\n' | '\x0B' | '\x0C' | '\r');
        if space && in_space {
            continue;
        }
        in_space = space;
        let c = if space { ' ' } else { c };
        units += c.len_utf16();
        if units > 120 {
            s.push_str("...");
            break;
        }
        s.push(c);
    }
    s
}
