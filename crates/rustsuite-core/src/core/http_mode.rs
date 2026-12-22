use serde::{Deserialize, Serialize};
use std::fmt;

/// How a request is put on the wire: HTTP/1 byte-exact over a raw socket, the rest through hyper.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum HttpMode {
    #[default]
    Http1,
    Http2,
    /// Prior knowledge, without ALPN.
    Http2IgnoreAlpn,
    /// HTTP/2 when the server offers it, else HTTP/1.1.
    Auto,
}

impl HttpMode {
    pub fn values() -> &'static [HttpMode] {
        &[HttpMode::Http1, HttpMode::Http2, HttpMode::Http2IgnoreAlpn, HttpMode::Auto]
    }
}

impl fmt::Display for HttpMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            HttpMode::Http1 => "HTTP/1",
            HttpMode::Http2 => "HTTP/2",
            HttpMode::Http2IgnoreAlpn => "HTTP/2 (no ALPN)",
            HttpMode::Auto => "auto",
        })
    }
}
