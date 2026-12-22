use crate::intruder::payload_generator::{CAP, CAP_USIZE, PayloadGenerator, from_units, parse_trimmed, units};

/// Every string over a character set, between a minimum and a maximum length.
#[derive(Clone)]
pub struct BruteForcerGenerator {
    pub charset: String,
    pub min: String,
    pub max: String,
}

impl Default for BruteForcerGenerator {
    fn default() -> Self {
        BruteForcerGenerator { charset: "abcdefghijklmnopqrstuvwxyz0123456789".into(), min: "1".into(), max: "3".into() }
    }
}

impl BruteForcerGenerator {
    /// The longest payload made: each character is a stack frame, and there may be [`CAP`] of them.
    const MAX_LENGTH: i32 = 1000;

    fn min(&self) -> i32 {
        parse_trimmed(&self.min).map_or(1, |v| v.clamp(0, Self::MAX_LENGTH))
    }

    fn max(&self) -> i32 {
        parse_trimmed(&self.max).map_or_else(|| self.min(), |v| v.clamp(self.min(), Self::MAX_LENGTH))
    }

    fn emit(cs: &[u16], buf: &mut Vec<u16>, pos: usize, out: &mut Vec<String>) {
        if out.len() >= CAP_USIZE {
            return;
        }
        if pos == buf.len() {
            out.push(from_units(buf));
            return;
        }
        for &c in cs {
            buf[pos] = c;
            Self::emit(cs, buf, pos + 1, out);
            if out.len() >= CAP_USIZE {
                return;
            }
        }
    }
}

impl PayloadGenerator for BruteForcerGenerator {
    fn label(&self) -> &'static str {
        " brute forcer"
    }

    fn generate(&self) -> Vec<String> {
        let mut out = Vec::new();
        let cs = units(&self.charset);
        if cs.is_empty() {
            return out;
        }
        let mut len = self.min();
        while len <= self.max() && out.len() < CAP_USIZE {
            let mut buf = vec![0u16; len.max(0) as usize];
            Self::emit(&cs, &mut buf, 0, &mut out);
            len += 1;
        }
        out
    }

    fn count(&self) -> i32 {
        let cs = units(&self.charset);
        if cs.is_empty() {
            return 0;
        }
        let mut total: i64 = 0;
        for len in self.min()..=self.max() {
            total += (cs.len() as f64).powi(len) as i64;
            if total >= i64::from(CAP) {
                return CAP;
            }
        }
        total.min(i64::from(CAP)) as i32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brute_force_covers_lengths() {
        let g = BruteForcerGenerator { charset: "ab".into(), min: "1".into(), max: "2".into() };
        assert_eq!(g.generate(), vec!["a", "b", "aa", "ab", "ba", "bb"]);
        assert_eq!(g.count(), 6);
        let empty = BruteForcerGenerator { charset: String::new(), ..Default::default() };
        assert_eq!(empty.count(), 0);
        assert!(empty.generate().is_empty());
    }

    #[test]
    fn a_huge_length_is_cut_down() {
        let g = BruteForcerGenerator { charset: "a".into(), min: "10000000".into(), max: "20000000".into() };
        assert_eq!(g.generate(), ["a".repeat(1000)]);
        assert_eq!(g.count(), 1);
    }
}
