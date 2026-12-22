//! Numbers compare as numbers wherever a sortable table meets them.

use std::cmp::Ordering;

pub struct NumberSorter;

impl NumberSorter {
    /// A blank first, then numbers in number order, then text. A number is at most 18 characters.
    pub fn natural(a: &str, b: &str) -> Ordering {
        let (ba, bb) = (a.trim().is_empty(), b.trim().is_empty());
        if ba || bb {
            return bb.cmp(&ba);
        }
        match (Self::number(a), Self::number(b)) {
            (Some(x), Some(y)) => x.total_cmp(&y),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => Self::collate(a, b),
        }
    }

    pub fn number(s: &str) -> Option<f64> {
        // Compiled once: a sort asks twice per comparison.
        static NUMBER: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"^-?\d+(\.\d+)?$").expect("valid pattern"));
        let t = s.trim();
        (t.chars().count() <= 18 && NUMBER.is_match(t)).then(|| t.parse().ok()).flatten()
    }

    /// Letters compare without case first, and a lower-case letter comes before its capital.
    pub fn collate(a: &str, b: &str) -> Ordering {
        a.to_lowercase().cmp(&b.to_lowercase()).then_with(|| b.cmp(a))
    }
}

/// A cell worked out once for a sort, so its comparisons do not trim, match or lower-case it again.
#[derive(Clone, Debug)]
pub enum NaturalKey {
    Blank,
    Number(f64),
    /// Lower-cased, then as it is.
    Text(String, String),
}

impl NaturalKey {
    pub fn new(s: &str) -> Self {
        if s.trim().is_empty() {
            NaturalKey::Blank
        } else if let Some(n) = NumberSorter::number(s) {
            NaturalKey::Number(n)
        } else {
            NaturalKey::Text(s.to_lowercase(), s.to_string())
        }
    }

    pub fn compare(&self, other: &Self) -> Ordering {
        use NaturalKey::*;
        match (self, other) {
            (Blank, Blank) => Ordering::Equal,
            (Blank, _) => Ordering::Less,
            (_, Blank) => Ordering::Greater,
            (Number(x), Number(y)) => x.total_cmp(y),
            (Number(_), Text(..)) => Ordering::Less,
            (Text(..), Number(_)) => Ordering::Greater,
            (Text(la, a), Text(lb, b)) => la.cmp(lb).then_with(|| b.cmp(a)),
        }
    }
}
