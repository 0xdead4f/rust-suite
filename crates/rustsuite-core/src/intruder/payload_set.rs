//! One payload set: its generators, its processing rules, and the payloads an attack draws from it.

use super::generators::{
    BitFlipperGenerator, BruteForcerGenerator, CaseSubstitutionGenerator, CharacterBlocksGenerator, CharacterFrobberGenerator, CharacterSubstitutionGenerator,
    CustomIteratorGenerator, DatesGenerator, NullPayloadsGenerator, NumbersGenerator, RuntimeFileGenerator, SimpleListGenerator,
};
use super::payload_generator::PayloadGenerator;
use super::payload_processor::PayloadProcessor;
use std::collections::HashMap;

/// A stack of every generator, the selected one, and the payload processor.
pub struct PayloadSet {
    generators: Vec<Box<dyn PayloadGenerator>>,
    pub selected: usize,
    pub processor: PayloadProcessor,
}

impl Default for PayloadSet {
    fn default() -> Self {
        Self::new()
    }
}

impl PayloadSet {
    pub fn new() -> PayloadSet {
        let generators: Vec<Box<dyn PayloadGenerator>> = vec![
            Box::new(SimpleListGenerator::default()),
            Box::new(RuntimeFileGenerator::default()),
            Box::new(NumbersGenerator::default()),
            Box::new(DatesGenerator::default()),
            Box::new(BruteForcerGenerator::default()),
            Box::new(NullPayloadsGenerator::default()),
            Box::new(CharacterSubstitutionGenerator::default()),
            Box::new(CaseSubstitutionGenerator::default()),
            Box::new(CustomIteratorGenerator::default()),
            Box::new(CharacterBlocksGenerator::default()),
            Box::new(CharacterFrobberGenerator::default()),
            Box::new(BitFlipperGenerator::default()),
        ];
        PayloadSet { generators, selected: 0, processor: PayloadProcessor::new() }
    }

    pub fn labels(&self) -> Vec<&'static str> {
        self.generators.iter().map(|g| g.label()).collect()
    }

    fn current(&self) -> &dyn PayloadGenerator {
        self.generators[self.selected].as_ref()
    }

    pub fn generator_mut(&mut self, index: usize) -> &mut (dyn PayloadGenerator + 'static) {
        self.generators[index].as_mut()
    }

    pub fn set_base(&mut self, base: Vec<String>) {
        for g in &mut self.generators {
            g.set_base(base.clone());
        }
    }

    /// -1 when unbounded.
    pub fn count(&self) -> i32 {
        self.current().count()
    }

    /// Whether the payloads depend on the value of the position they go into.
    pub fn uses_base(&self) -> bool {
        self.processor.uses_base()
    }

    /// `base` is the position's own value in the request.
    pub fn payloads(&self, base: &str) -> Vec<String> {
        self.materialise(base).0
    }

    /// [`payloads`](Self::payloads), and each payload as it will be sent against what it was before the
    /// request's URL-encoding, where the two differ.
    pub fn materialise(&self, base: &str) -> (Vec<String>, HashMap<String, String>) {
        let p = &self.processor;
        let mut originals = HashMap::new();
        let payloads = self
            .current()
            .generate()
            .iter()
            .filter_map(|raw| {
                let plain = p.process_plain(raw, base)?;
                if !p.encode_on {
                    return Some(plain);
                }
                let sent = PayloadProcessor::url_encode(&plain, &p.url_chars);
                if sent != plain {
                    originals.entry(sent.clone()).or_insert(plain);
                }
                Some(sent)
            })
            .collect();
        (payloads, originals)
    }
}

#[cfg(test)]
mod tests {
    use super::super::payload_processor::{Rule, RuleKind};
    use super::*;

    #[test]
    fn payloads_run_through_the_processor() {
        let mut ps = PayloadSet::new();
        let generator: &mut dyn std::any::Any = ps.generator_mut(0);
        generator.downcast_mut::<SimpleListGenerator>().unwrap().items = vec!["a<".into(), "b".into()];
        // URL-encode is on by default, and its characters include '<'.
        assert_eq!(ps.payloads(""), vec!["a%3C", "b"]);
        assert_eq!(ps.materialise("").1, HashMap::from([("a%3C".to_string(), "a<".to_string())]));
        let mut skip = Rule::new(RuleKind::Skip);
        skip.a = "^b".into();
        ps.processor.rules.push(skip);
        assert_eq!(ps.payloads(""), vec!["a%3C"]);
        assert!(!ps.uses_base());
    }
}
