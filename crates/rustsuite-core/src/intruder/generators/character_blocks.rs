use crate::intruder::payload_generator::{CAP_USIZE, PayloadGenerator, from_units, parse_trimmed, units};

/// Beyond this a payload is no longer a sensible request.
pub const MAX_BLOCK: i64 = 1_000_000;

/// A repeated string at a range of lengths, in UTF-16 units.
#[derive(Clone)]
pub struct CharacterBlocksGenerator {
    pub base: String,
    pub min: String,
    pub max: String,
    pub step: String,
}

impl Default for CharacterBlocksGenerator {
    fn default() -> Self {
        CharacterBlocksGenerator { base: "A".into(), min: "100".into(), max: "1000".into(), step: "100".into() }
    }
}

impl CharacterBlocksGenerator {
    fn num(field: &str, def: i32) -> i32 {
        parse_trimmed(field).unwrap_or(def)
    }

    /// `count_only` skips building the strings.
    pub fn blocks(base: &str, min: i32, max: i32, step: i32, cap: usize, count_only: bool) -> Vec<String> {
        let mut out = Vec::new();
        if base.is_empty() || min < 0 || max < min || step <= 0 {
            return out;
        }
        let bu = units(base);
        let mut len = i64::from(min);
        while len <= i64::from(max) && len <= MAX_BLOCK && out.len() < cap {
            if count_only {
                out.push(String::new());
            } else {
                let mut sb: Vec<u16> = Vec::with_capacity(len as usize);
                while (sb.len() as i64) < len {
                    sb.extend_from_slice(&bu);
                }
                sb.truncate(len as usize);
                out.push(from_units(&sb));
            }
            len += i64::from(step);
        }
        out
    }
}

impl PayloadGenerator for CharacterBlocksGenerator {
    fn label(&self) -> &'static str {
        " character blocks"
    }

    fn generate(&self) -> Vec<String> {
        Self::blocks(&self.base, Self::num(&self.min, 0), Self::num(&self.max, 0), Self::num(&self.step, 0), CAP_USIZE, false)
    }

    fn count(&self) -> i32 {
        Self::blocks(&self.base, Self::num(&self.min, 0), Self::num(&self.max, 0), Self::num(&self.step, 0), CAP_USIZE, true).len() as i32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_span_the_length_range() {
        assert_eq!(CharacterBlocksGenerator::blocks("AB", 2, 6, 2, 100, false), vec!["AB", "ABAB", "ABABAB"]);
        assert_eq!(CharacterBlocksGenerator::blocks("AB", 2, 6, 2, 100, false)[2].chars().count(), 6);
        assert_eq!(CharacterBlocksGenerator::blocks("A", 0, 0, 1, 100, false), vec![""]);
        assert!(CharacterBlocksGenerator::blocks("", 1, 9, 1, 100, false).is_empty());
        assert!(CharacterBlocksGenerator::blocks("A", 9, 1, 1, 100, false).is_empty());
    }
}
