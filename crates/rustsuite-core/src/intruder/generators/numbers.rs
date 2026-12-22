use crate::core::Bytes;
use crate::intruder::payload_generator::{CAP, PayloadGenerator};
use rand::Rng;

/// Numbers, sequential or random, in decimal or hexadecimal.
#[derive(Clone)]
pub struct NumbersGenerator {
    pub from: String,
    pub to: String,
    pub step: String,
    pub random: bool,
    pub hex: bool,
}

impl Default for NumbersGenerator {
    fn default() -> Self {
        NumbersGenerator { from: "1".into(), to: "100".into(), step: "1".into(), random: false, hex: false }
    }
}

impl NumbersGenerator {
    fn d(field: &str, def: f64) -> f64 {
        parse_double(Bytes::trim(field)).unwrap_or(def)
    }

    fn format(&self, v: f64, whole: bool) -> String {
        if self.hex {
            // Two's complement for a negative one.
            return format!("{:x}", (v as i64) as u64);
        }
        if whole {
            return (v as i64).to_string();
        }
        double_to_string(v)
    }
}

impl PayloadGenerator for NumbersGenerator {
    fn label(&self) -> &'static str {
        " numbers"
    }

    fn generate(&self) -> Vec<String> {
        let f = Self::d(&self.from, 0.0);
        let t = Self::d(&self.to, 0.0);
        let s = Self::d(&self.step, 1.0).abs();
        let mut out = Vec::new();
        if s == 0.0 {
            return out;
        }
        let n = self.count();
        let whole = f.fract() == 0.0 && t.fract() == 0.0 && s.fract() == 0.0;
        if self.random {
            let mut rng = rand::rng();
            let (lo, hi) = (f.min(t), f.max(t));
            for _ in 0..n {
                let v = lo + rng.random::<f64>() * (hi - lo);
                out.push(self.format(if whole { v.round_ties_even() } else { v }, whole));
            }
        } else {
            let dir = if t >= f { 1.0 } else { -1.0 };
            for i in 0..n {
                out.push(self.format(f + dir * s * f64::from(i), whole));
            }
        }
        out
    }

    fn count(&self) -> i32 {
        let f = Self::d(&self.from, 0.0);
        let t = Self::d(&self.to, 0.0);
        let s = Self::d(&self.step, 1.0);
        if s == 0.0 {
            return 0;
        }
        (((t - f) / s).abs() as i32).saturating_add(1).min(CAP)
    }
}

fn parse_double(s: &str) -> Option<f64> {
    let t = s.trim();
    match t {
        "Infinity" | "+Infinity" => Some(f64::INFINITY),
        "-Infinity" => Some(f64::NEG_INFINITY),
        "NaN" | "+NaN" | "-NaN" => Some(f64::NAN),
        _ => t.parse::<f64>().ok(),
    }
}

/// An integer value ends in `.0`.
fn double_to_string(v: f64) -> String {
    if v.is_nan() {
        return "NaN".to_string();
    }
    if v.is_infinite() {
        return if v > 0.0 { "Infinity".to_string() } else { "-Infinity".to_string() };
    }
    let s = format!("{v}");
    if s.bytes().any(|b| matches!(b, b'.' | b'e' | b'E')) { s } else { format!("{s}.0") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_range_wider_than_an_int_is_cut_down() {
        let g = NumbersGenerator { to: "9999999999".into(), ..Default::default() };
        assert_eq!(g.count(), CAP);
    }
}
