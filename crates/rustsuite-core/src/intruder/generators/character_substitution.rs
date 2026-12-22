use crate::intruder::payload_generator::{CAP, CAP_USIZE, PayloadGenerator, from_units, units};
use std::collections::HashMap;

/// Leet-style variants of each base item: single characters substituted per a table of "from > to"
/// rules.
#[derive(Clone)]
pub struct CharacterSubstitutionGenerator {
    base: Vec<String>,
    pub rows: Vec<(String, String)>,
}

impl Default for CharacterSubstitutionGenerator {
    fn default() -> Self {
        let rows = [("a", "4"), ("b", "8"), ("e", "3"), ("g", "6"), ("i", "1"), ("o", "0"), ("s", "5"), ("t", "7"), ("z", "2")]
            .iter()
            .map(|(f, t)| (f.to_string(), t.to_string()))
            .collect();
        CharacterSubstitutionGenerator { base: Vec::new(), rows }
    }
}

impl CharacterSubstitutionGenerator {
    fn rules(&self) -> HashMap<u16, u16> {
        let mut m = HashMap::new();
        for (f, t) in &self.rows {
            let (fu, tu) = (units(f), units(t));
            if let (Some(&fc), Some(&tc)) = (fu.first(), tu.first()) {
                m.insert(fc, tc);
            }
        }
        m
    }

    /// All combinations of applying or not applying each substitutable char, without repeats.
    fn variants(item: &str, rules: &HashMap<u16, u16>, out: &mut Vec<String>, seen: &mut std::collections::HashSet<String>) {
        let u = units(item);
        let positions: Vec<usize> = (0..u.len()).filter(|&i| rules.contains_key(&u[i])).collect();
        let k = positions.len().min(20);
        let mut mask: u64 = 0;
        while mask < (1u64 << k) && out.len() < CAP_USIZE {
            let mut c = u.clone();
            for (b, &p) in positions.iter().enumerate().take(k) {
                if mask & (1u64 << b) != 0 {
                    c[p] = rules[&c[p]];
                }
            }
            let s = from_units(&c);
            if seen.insert(s.clone()) {
                out.push(s);
            }
            mask += 1;
        }
    }
}

impl PayloadGenerator for CharacterSubstitutionGenerator {
    fn label(&self) -> &'static str {
        " character substitution"
    }

    fn generate(&self) -> Vec<String> {
        let rules = self.rules();
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for item in &self.base {
            Self::variants(item, &rules, &mut out, &mut seen);
            if out.len() >= CAP_USIZE {
                break;
            }
        }
        out
    }

    fn count(&self) -> i32 {
        let rules = self.rules();
        let mut total: i64 = 0;
        for item in &self.base {
            let sub = units(item).iter().filter(|c| rules.contains_key(c)).count();
            total += 1i64 << sub.min(20);
            if total >= i64::from(CAP) {
                return CAP;
            }
        }
        total.min(i64::from(CAP)) as i32
    }

    fn set_base(&mut self, base: Vec<String>) {
        self.base = base;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn substitutes_every_combination() {
        let mut g = CharacterSubstitutionGenerator::default();
        g.set_base(vec!["ab".into()]);
        // a->4, b->8 in mask order.
        assert_eq!(g.generate(), vec!["ab", "4b", "a8", "48"]);
        assert_eq!(g.count(), 4);
    }
}
