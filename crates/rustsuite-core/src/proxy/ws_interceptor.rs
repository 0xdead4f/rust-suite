//! Lets the UI pause a frame the proxy is relaying, to edit or drop it.

use std::sync::Arc;

use crate::core::WebSocketMessage;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WsDecision {
    pub drop: bool,
    /// `None` forwards it unchanged.
    pub payload: Option<Vec<u8>>,
}

impl WsDecision {
    pub fn forward() -> Self {
        WsDecision { drop: false, payload: None }
    }
    pub fn edit(payload: Vec<u8>) -> Self {
        WsDecision { drop: false, payload: Some(payload) }
    }
    pub fn drop() -> Self {
        WsDecision { drop: true, payload: None }
    }
}

pub trait WsInterceptor: Send + Sync {
    /// Blocks the relay thread, once for each text or binary frame while interception is on.
    fn intercept(&self, frame: Arc<WebSocketMessage>) -> WsDecision;
}
