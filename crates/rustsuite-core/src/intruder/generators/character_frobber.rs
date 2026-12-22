use crate::intruder::payload_generator::{CAP, CAP_USIZE, PayloadGenerator, from_units, units};

/// Changes one character of a value at a time, raising its code by one within a byte.
#[derive(Clone, Default)]
pub struct CharacterFrobberGenerator {
    base: Vec<String>,
    /// Else the payload position's base values.
    pub from_string: bool,
    pub literal: String,
}

impl CharacterFrobberGenerator {
    fn sources(&self) -> Vec<String> {
        if self.from_string { vec![self.literal.clone()] } else { self.base.clone() }
    }

    pub fn frob(value: &str) -> Vec<String> {
        let u = units(value);
        (0..u.len())
            .map(|i| {
                let mut c = u.clone();
                c[i] = (c[i].wrapping_add(1)) & 0xff;
                from_units(&c)
            })
            .collect()
    }
}

impl PayloadGenerator for CharacterFrobberGenerator {
    fn label(&self) -> &'static str {
        " character frobber"
    }

    fn generate(&self) -> Vec<String> {
        let mut out = Vec::new();
        for s in self.sources() {
            for f in Self::frob(&s) {
                if out.len() >= CAP_USIZE {
                    return out;
                }
                out.push(f);
            }
        }
        out
    }

    fn count(&self) -> i32 {
        let n: i64 = self.sources().iter().map(|s| s.encode_utf16().count() as i64).sum();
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
    fn frob_raises_each_character() {
        assert_eq!(CharacterFrobberGenerator::frob("Abz"), vec!["Bbz", "Acz", "Ab{"]);
        assert_eq!(CharacterFrobberGenerator::frob("ÿ")[0], "\u{0000}");
        assert!(CharacterFrobberGenerator::frob("").is_empty());
    }
}
