//! One RFC 6455 frame. Reading unmasks the payload; encoding masks it again towards the server.

use std::io::{self, Read};

use crate::core::http_client::read_byte;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WebSocketFrame {
    pub fin: bool,
    pub opcode: i32,
    pub payload: Vec<u8>,
}

impl WebSocketFrame {
    /// `None` at end of stream.
    pub fn read(r: &mut impl Read) -> io::Result<Option<WebSocketFrame>> {
        let Some(b0) = read_byte(r)? else {
            return Ok(None);
        };
        let b1 = Self::byte(r)?;
        let masked = b1 & 0x80 != 0;
        let mut len = i64::from(b1 & 0x7F);
        if len == 126 {
            len = i64::from(Self::byte(r)?) << 8 | i64::from(Self::byte(r)?);
        } else if len == 127 {
            len = 0;
            for _ in 0..8 {
                len = len << 8 | i64::from(Self::byte(r)?);
            }
        }
        if !(0..=i64::from(i32::MAX - 8)).contains(&len) {
            return Err(io::Error::other("frame too large"));
        }
        let mut mask = [0u8; 4];
        if masked {
            r.read_exact(&mut mask).map_err(eof)?;
        }
        // ponytail: grows as bytes arrive, so a hostile declared length cannot abort the process on allocation.
        let mut p = Vec::new();
        r.take(len as u64).read_to_end(&mut p)?;
        if p.len() as i64 != len {
            return Err(unexpected_end());
        }
        if masked {
            for (i, b) in p.iter_mut().enumerate() {
                *b ^= mask[i & 3];
            }
        }
        Ok(Some(WebSocketFrame { fin: b0 & 0x80 != 0, opcode: i32::from(b0 & 0x0F), payload: p }))
    }

    /// Masked when client-to-server.
    pub fn encode(fin: bool, opcode: i32, payload: &[u8], mask: bool) -> Vec<u8> {
        let mut o = Vec::with_capacity(payload.len() + 14);
        o.push(if fin { 0x80 } else { 0 } | (opcode & 0x0F) as u8);
        let mask_bit = if mask { 0x80 } else { 0 };
        if payload.len() < 126 {
            o.push(mask_bit | payload.len() as u8);
        } else if payload.len() <= 0xFFFF {
            o.push(mask_bit | 126);
            o.extend_from_slice(&(payload.len() as u16).to_be_bytes());
        } else {
            o.push(mask_bit | 127);
            o.extend_from_slice(&(payload.len() as u64).to_be_bytes());
        }
        if mask {
            let key: [u8; 4] = rand::random();
            o.extend_from_slice(&key);
            o.extend(payload.iter().enumerate().map(|(i, b)| b ^ key[i & 3]));
        } else {
            o.extend_from_slice(payload);
        }
        o
    }

    /// End of stream is an error.
    fn byte(r: &mut impl Read) -> io::Result<u8> {
        read_byte(r)?.ok_or_else(unexpected_end)
    }
}

fn unexpected_end() -> io::Error {
    io::Error::new(io::ErrorKind::UnexpectedEof, "unexpected end of WebSocket stream")
}

fn eof(e: io::Error) -> io::Error {
    if e.kind() == io::ErrorKind::UnexpectedEof { unexpected_end() } else { e }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    #[test]
    fn ws_encode_vectors() {
        assert_eq!(hex(&WebSocketFrame::encode(true, 1, b"hi", false)), "81026869");
        let medium = WebSocketFrame::encode(false, 2, &[0; 126], false);
        assert_eq!((hex(&medium[..4]).as_str(), medium.len()), ("027e007e", 130));
        let large = WebSocketFrame::encode(true, 8, &[0; 65536], false);
        assert_eq!((hex(&large[..10]).as_str(), large.len()), ("887f0000000000010000", 65546));
        // RSV bits are dropped from the opcode.
        assert_eq!(WebSocketFrame::encode(true, 0x71, b"", false), [0x81, 0]);
        let masked = WebSocketFrame::encode(true, 1, b"abcde", true);
        assert_eq!(masked[1], 0x85);
        let key = &masked[2..6];
        let clear: Vec<u8> = masked[6..].iter().enumerate().map(|(i, b)| b ^ key[i & 3]).collect();
        assert_eq!(clear, b"abcde");
    }

    #[test]
    fn short_and_oversized_frames_are_errors() {
        assert!(WebSocketFrame::read(&mut &b""[..]).unwrap().is_none());
        for short in [&b"\x81"[..], b"\x81\x05ab", b"\x81\x7e\x00", b"\x81\x85\x01\x02"] {
            let e = WebSocketFrame::read(&mut &short[..]).unwrap_err();
            assert_eq!(e.to_string(), "unexpected end of WebSocket stream", "{short:?}");
        }
        for huge in [&b"\x82\x7f\x80\x00\x00\x00\x00\x00\x00\x00"[..], b"\x82\x7f\x00\x00\x00\x00\x7f\xff\xff\xf8"] {
            assert_eq!(WebSocketFrame::read(&mut &huge[..]).unwrap_err().to_string(), "frame too large");
        }
        let f = WebSocketFrame::read(&mut &b"\x01\x02hi"[..]).unwrap().unwrap();
        assert_eq!(f, WebSocketFrame { fin: false, opcode: 1, payload: b"hi".to_vec() });
    }
}
