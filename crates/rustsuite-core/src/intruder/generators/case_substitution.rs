use crate::intruder::payload_generator::{CAP, CAP_USIZE, PayloadGenerator};
use crate::intruder::payload_processor::PayloadProcessor;

/// Case variants of each base item.
#[derive(Clone)]
pub struct CaseSubstitutionGenerator {
    base: Vec<String>,
    /// No change, lower case, upper case, Propername, ProperName.
    pub modes: [bool; 5],
}

impl Default for CaseSubstitutionGenerator {
    fn default() -> Self {
        CaseSubstitutionGenerator { base: Vec::new(), modes: [true, false, false, false, false] }
    }
}

impl CaseSubstitutionGenerator {
    /// As [`PayloadProcessor::apply_case`] numbers them.
    fn selected(&self) -> Vec<i32> {
        (0..5).filter(|&i| self.modes[i]).map(|i| i as i32).collect()
    }
}

impl PayloadGenerator for CaseSubstitutionGenerator {
    fn label(&self) -> &'static str {
        " case substitution"
    }

    fn generate(&self) -> Vec<String> {
        let modes = self.selected();
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for item in &self.base {
            for &mode in &modes {
                let v = PayloadProcessor::apply_case(item, mode);
                if seen.insert(v.clone()) {
                    out.push(v);
                }
                if out.len() >= CAP_USIZE {
                    return out;
                }
            }
        }
        out
    }

    fn count(&self) -> i32 {
        ((self.base.len() as i64) * (self.selected().len().max(1) as i64)).min(i64::from(CAP)) as i32
    }

    fn set_base(&mut self, base: Vec<String>) {
        self.base = base;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn case_variants_de_duplicate() {
        let mut g = CaseSubstitutionGenerator { modes: [true, true, true, false, false], ..Default::default() };
        g.set_base(vec!["Ab".into()]);
        assert_eq!(g.generate(), vec!["Ab", "ab", "AB"]);
        assert_eq!(g.count(), 3);
    }
}
