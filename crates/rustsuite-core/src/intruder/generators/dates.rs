use crate::core::Bytes;
use crate::intruder::payload_generator::{CAP_USIZE, PayloadGenerator};
use chrono::{Months, NaiveDate};

/// Dates stepped from one to another and formatted to a pattern.
#[derive(Clone)]
pub struct DatesGenerator {
    pub from: String,
    pub to: String,
    pub step: String,
    /// 0 days, 1 weeks, 2 months, 3 years.
    pub unit: usize,
    pub pattern: String,
}

impl Default for DatesGenerator {
    fn default() -> Self {
        DatesGenerator { from: "2020-01-01".into(), to: "2020-12-31".into(), step: "1".into(), unit: 0, pattern: "yyyy-MM-dd".into() }
    }
}

impl DatesGenerator {
    fn date(field: &str) -> Option<NaiveDate> {
        NaiveDate::parse_from_str(Bytes::trim(field), "%Y-%m-%d").ok()
    }

    fn step_value(&self) -> i32 {
        Bytes::trim(&self.step).parse::<i32>().map_or(1, |v| v.max(1))
    }

    fn advance(&self, d: NaiveDate, step: i32) -> Option<NaiveDate> {
        let step = step.max(0) as u32;
        match self.unit {
            1 => d.checked_add_signed(chrono::Duration::weeks(i64::from(step))),
            2 => d.checked_add_months(Months::new(step)),
            3 => d.checked_add_months(Months::new(step * 12)),
            _ => d.checked_add_signed(chrono::Duration::days(i64::from(step))),
        }
    }
}

impl PayloadGenerator for DatesGenerator {
    fn label(&self) -> &'static str {
        " dates"
    }

    fn generate(&self) -> Vec<String> {
        let mut out = Vec::new();
        let (Some(f), Some(t)) = (Self::date(&self.from), Self::date(&self.to)) else { return out };
        if f > t {
            return out;
        }
        let fmt = strftime_pattern(Bytes::trim(&self.pattern));
        let s = self.step_value();
        let mut d = f;
        while d <= t && out.len() < CAP_USIZE {
            out.push(format_date(d, &fmt));
            match self.advance(d, s) {
                Some(next) => d = next,
                None => break,
            }
        }
        out
    }

    fn count(&self) -> i32 {
        let (Some(f), Some(t)) = (Self::date(&self.from), Self::date(&self.to)) else { return 0 };
        if f > t {
            return 0;
        }
        let s = self.step_value();
        let mut n = 0;
        let mut d = f;
        while d <= t && (n as usize) < CAP_USIZE {
            n += 1;
            match self.advance(d, s) {
                Some(next) => d = next,
                None => break,
            }
        }
        n
    }
}

/// The panel's date pattern (`yyyy-MM-dd`) as a chrono format. Only the date fields its patterns use
/// are mapped; an unknown one falls back to ISO.
fn strftime_pattern(pattern: &str) -> String {
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\'' {
            i += 1;
            if i < chars.len() && chars[i] == '\'' {
                out.push('\'');
                i += 1;
                continue;
            }
            while i < chars.len() && chars[i] != '\'' {
                if chars[i] == '%' {
                    out.push('%');
                }
                out.push(chars[i]);
                i += 1;
            }
            i += 1; // closing quote
            continue;
        }
        if c.is_ascii_alphabetic() {
            let start = i;
            while i < chars.len() && chars[i] == c {
                i += 1;
            }
            let run = i - start;
            match (c, run) {
                ('y', 1) | ('y', 3) => out.push_str("%Y"),
                ('y', 2) => out.push_str("%y"),
                ('y', _) => out.push_str("%Y"),
                ('M', 1) => out.push_str("%-m"),
                ('M', 2) => out.push_str("%m"),
                ('M', 3) => out.push_str("%b"),
                ('M', _) => out.push_str("%B"),
                ('d', 1) => out.push_str("%-d"),
                ('d', _) => out.push_str("%d"),
                ('E', n) if n >= 4 => out.push_str("%A"),
                ('E', _) => out.push_str("%a"),
                ('D', _) => out.push_str("%j"),
                _ => return "%Y-%m-%d".to_string(),
            }
        } else {
            if c == '%' {
                out.push('%');
            }
            out.push(c);
            i += 1;
        }
    }
    out
}

fn format_date(d: NaiveDate, fmt: &str) -> String {
    std::panic::catch_unwind(|| d.format(fmt).to_string()).unwrap_or_else(|_| d.format("%Y-%m-%d").to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_step_and_format() {
        let g = DatesGenerator { from: "2020-01-30".into(), to: "2020-04-30".into(), step: "1".into(), unit: 2, pattern: "yyyy-MM-dd".into() };
        // A month step is clamped to the month's end, and the next one steps from the clamped date.
        assert_eq!(g.generate(), vec!["2020-01-30", "2020-02-29", "2020-03-29", "2020-04-29"]);
        assert_eq!(g.count(), 4);
        let bad = DatesGenerator { from: "2020-12-31".into(), to: "2020-01-01".into(), ..Default::default() };
        assert!(bad.generate().is_empty());
        let m = DatesGenerator { from: "2021-03-05".into(), to: "2021-03-05".into(), pattern: "d MMM yyyy".into(), ..Default::default() };
        assert_eq!(m.generate(), vec!["5 Mar 2021"]);
    }
}
