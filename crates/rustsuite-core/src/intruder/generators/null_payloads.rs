use crate::intruder::payload_generator::{CAP, PayloadGenerator, parse_trimmed};

/// Empty payloads, a fixed count or indefinitely.
#[derive(Clone)]
pub struct NullPayloadsGenerator {
    pub indefinite: bool,
    pub count_field: String,
}

impl Default for NullPayloadsGenerator {
    fn default() -> Self {
        NullPayloadsGenerator { indefinite: false, count_field: "100".into() }
    }
}

impl NullPayloadsGenerator {
    fn fixed_count(&self) -> i32 {
        parse_trimmed(&self.count_field).map_or(0, |v| v.max(0))
    }
}

impl PayloadGenerator for NullPayloadsGenerator {
    fn label(&self) -> &'static str {
        " null payloads"
    }

    fn generate(&self) -> Vec<String> {
        let n = if self.indefinite { CAP } else { self.fixed_count().min(CAP) };
        vec![String::new(); n.max(0) as usize]
    }

    fn count(&self) -> i32 {
        if self.indefinite { -1 } else { self.fixed_count().min(CAP) }
    }
}
