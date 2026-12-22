use crate::core::Bytes;
use crate::intruder::payload_generator::{CAP, CAP_USIZE, PayloadGenerator};
use std::fmt::Write as _;

/// Flips one bit of a value at a time.
#[derive(Clone)]
pub struct BitFlipperGenerator {
    base: Vec<String>,
    /// Else the payload position's base values.
    pub from_string: bool,
    pub literal: String,
    /// Else the literal value.
    pub as_hex: bool,
    /// Index 0 is the least significant.
    pub bits: [bool; 8],
}

impl Default for BitFlipperGenerator {
    fn default() -> Self {
        BitFlipperGenerator { base: Vec::new(), from_string: false, literal: String::new(), as_hex: false, bits: [true; 8] }
    }
}

impl BitFlipperGenerator {
    fn sources(&self) -> Vec<String> {
        if self.from_string { vec![self.literal.clone()] } else { self.base.clone() }
    }

    fn mask(&self) -> i32 {
        (0..8).filter(|&i| self.bits[i]).fold(0, |m, i| m | (1 << i))
    }

    /// One variant per selected bit of every byte, lowest bit first. With `hex` the value is read and
    /// written as ASCII hex; one that is not valid hex gives nothing.
    pub fn flip(value: &str, hex: bool, mask: i32) -> Vec<String> {
        let mut out = Vec::new();
        let data: Vec<u8> = if hex {
            if !value.len().is_multiple_of(2) || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
                return out;
            }
            value.as_bytes().chunks(2).map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap_or(""), 16).unwrap_or(0)).collect()
        } else {
            Bytes::bytes(value)
        };
        for i in 0..data.len() {
            for bit in 0..8 {
                if mask & (1 << bit) == 0 {
                    continue;
                }
                let mut copy = data.clone();
                copy[i] ^= 1u8 << bit;
                if hex {
                    let mut sb = String::new();
                    for b in &copy {
                        let _ = write!(sb, "{b:02x}");
                    }
                    out.push(sb);
                } else {
                    out.push(Bytes::str(&copy));
                }
            }
        }
        out
    }
}

impl PayloadGenerator for BitFlipperGenerator {
    fn label(&self) -> &'static str {
        " bit flipper"
    }

    fn generate(&self) -> Vec<String> {
        let mask = self.mask();
        let mut out = Vec::new();
        for s in self.sources() {
            for v in Self::flip(&s, self.as_hex, mask) {
                if out.len() >= CAP_USIZE {
                    return out;
                }
                out.push(v);
            }
        }
        out
    }

    fn count(&self) -> i32 {
        let per_byte = i64::from((self.mask() as u32 & 0xff).count_ones());
        let n: i64 = self.sources().iter().map(|s| (if self.as_hex { s.len() as i64 / 2 } else { Bytes::bytes(s).len() as i64 }) * per_byte).sum();
        n.min(i64::from(CAP)) as i32
    }

    fn set_base(&mut self, base: Vec<String>) {
        self.base = base;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flip_walks_the_selected_bits() {
        let all = BitFlipperGenerator::flip("A", false, 0xff);
        assert_eq!(all.len(), 8);
        assert_eq!(all[0], "@");
        assert_eq!(BitFlipperGenerator::flip("A", false, 0x01), vec!["@"]);
        assert_eq!(BitFlipperGenerator::flip("41", true, 0x01), vec!["40"]);
        assert!(BitFlipperGenerator::flip("xyz", true, 0xff).is_empty());
    }
}
