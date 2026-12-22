use super::result::Result;
use crate::core::{Bytes, java_regex_cached, java_regex_hit};

/// Which results of an attack are wanted. It serves the view filter (hides rows) and the capture
/// filter (keeps results out of the table).
#[derive(Debug, Clone)]
pub struct AttackFilter {
    pub term: String,
    pub regex: bool,
    pub case_sensitive: bool,
    pub negative: bool,
    pub show2xx: bool,
    pub show3xx: bool,
    pub show4xx: bool,
    pub show5xx: bool,
    pub notes_only: bool,
    pub highlighted_only: bool,
    /// Capture filter only: leave out a request that was never answered.
    pub discard_unanswered: bool,
}

impl Default for AttackFilter {
    fn default() -> Self {
        AttackFilter {
            term: String::new(),
            regex: false,
            case_sensitive: false,
            negative: false,
            show2xx: true,
            show3xx: true,
            show4xx: true,
            show5xx: true,
            notes_only: false,
            highlighted_only: false,
            discard_unanswered: false,
        }
    }
}

impl AttackFilter {
    pub fn new() -> AttackFilter {
        AttackFilter::default()
    }

    /// True when nothing is filtered out.
    pub fn all(&self) -> bool {
        self.term.is_empty() && self.show2xx && self.show3xx && self.show4xx && self.show5xx && !self.notes_only && !self.highlighted_only && !self.discard_unanswered
    }

    pub fn accepts(&self, r: &Result, comment: Option<&str>, highlighted: bool) -> bool {
        if self.discard_unanswered && r.response.is_none() {
            return false;
        }
        let hundreds = r.status / 100;
        if (hundreds == 2 && !self.show2xx) || (hundreds == 3 && !self.show3xx) || (hundreds == 4 && !self.show4xx) || (hundreds == 5 && !self.show5xx) {
            return false;
        }
        if self.notes_only && comment.is_none_or(|c| c.trim().is_empty()) {
            return false;
        }
        if self.highlighted_only && !highlighted {
            return false;
        }
        if !self.term.is_empty() && self.found(r) == self.negative {
            return false;
        }
        true
    }

    fn found(&self, r: &Result) -> bool {
        let mut all = String::new();
        if let Some(p) = &r.payload {
            all.push_str(p);
            all.push('\n');
        }
        if let Some(req) = &r.request {
            all.push_str(&Bytes::str(req.raw()));
            all.push('\n');
        }
        if let Some(resp) = &r.response {
            all.push_str(&Bytes::str(resp.raw()));
        }
        if self.regex {
            // An expression that does not compile matches nothing.
            return java_regex_cached(&self.term, !self.case_sensitive, false).is_some_and(|re| java_regex_hit(&re, &all));
        }
        if self.case_sensitive { all.contains(&self.term) } else { all.to_lowercase().contains(&self.term.to_lowercase()) }
    }

    /// The filter in words; `nothing` is returned when all is wanted.
    pub fn summary(&self, nothing: &str) -> String {
        let mut parts: Vec<String> = Vec::new();
        if self.discard_unanswered {
            parts.push("discarding items without responses".to_string());
        }
        if !self.term.is_empty() {
            let lead = if self.negative { "hiding items matching \"" } else { "showing only items matching \"" };
            parts.push(format!("{lead}{}\"", self.term));
        }
        let mut codes: Vec<&str> = Vec::new();
        if !self.show2xx {
            codes.push("2xx");
        }
        if !self.show3xx {
            codes.push("3xx");
        }
        if !self.show4xx {
            codes.push("4xx");
        }
        if !self.show5xx {
            codes.push("5xx");
        }
        if !codes.is_empty() {
            parts.push(format!("hiding {} responses", join(&codes)));
        }
        if self.notes_only {
            parts.push("showing only items with notes".to_string());
        }
        if self.highlighted_only {
            parts.push("showing only highlighted items".to_string());
        }
        if parts.is_empty() {
            return nothing.to_string();
        }
        let s = parts.join("; ");
        let mut chars = s.chars();
        match chars.next() {
            Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
            None => s,
        }
    }
}

fn join(items: &[&str]) -> String {
    if items.len() == 1 {
        return items[0].to_string();
    }
    format!("{} and {}", items[..items.len() - 1].join(", "), items[items.len() - 1])
}
