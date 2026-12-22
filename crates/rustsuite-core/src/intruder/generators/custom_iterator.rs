use crate::intruder::payload_generator::{CAP, CAP_USIZE, PayloadGenerator, split_lines};

pub const POSITIONS: usize = 8;

/// Every combination of the items in up to eight positions, each followed by its separator.
#[derive(Clone, Default)]
pub struct CustomIteratorGenerator {
    /// One item per line.
    pub items: [String; POSITIONS],
    pub separators: [String; POSITIONS],
}

impl CustomIteratorGenerator {
    fn lists(&self) -> Vec<Vec<String>> {
        self.items.iter().map(|s| split_lines(s).into_iter().filter(|l| !l.is_empty()).collect()).collect()
    }

    /// The last used position changes fastest; positions with no items are skipped along with their
    /// separators.
    pub fn combine(positions: &[Vec<String>], separators: &[String], cap: usize) -> Vec<String> {
        let mut used: Vec<&Vec<String>> = Vec::new();
        let mut seps: Vec<&str> = Vec::new();
        for (i, p) in positions.iter().enumerate() {
            if p.is_empty() {
                continue;
            }
            used.push(p);
            seps.push(separators.get(i).map_or("", |s| s.as_str()));
        }
        let mut out = Vec::new();
        if used.is_empty() {
            return out;
        }
        let mut idx = vec![0usize; used.len()];
        while out.len() < cap {
            let mut sb = String::new();
            for p in 0..used.len() {
                sb.push_str(&used[p][idx[p]]);
                sb.push_str(seps[p]);
            }
            out.push(sb);
            let mut p = used.len() as i64 - 1;
            while p >= 0 {
                let pu = p as usize;
                idx[pu] += 1;
                if idx[pu] < used[pu].len() {
                    break;
                }
                idx[pu] = 0;
                p -= 1;
            }
            if p < 0 {
                break;
            }
        }
        out
    }
}

impl PayloadGenerator for CustomIteratorGenerator {
    fn label(&self) -> &'static str {
        " custom iterator"
    }

    fn generate(&self) -> Vec<String> {
        Self::combine(&self.lists(), &self.separators, CAP_USIZE)
    }

    fn count(&self) -> i32 {
        let mut n: i64 = 1;
        let mut any = false;
        for l in self.lists() {
            if l.is_empty() {
                continue;
            }
            any = true;
            n = i64::from(CAP).min(n * l.len() as i64);
        }
        if any { n as i32 } else { 0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combine_skips_empty_positions() {
        let out = CustomIteratorGenerator::combine(&[vec!["a".into(), "b".into()], vec![], vec!["1".into(), "2".into()]], &["@".into(), ".".into(), "".into()], 100);
        assert_eq!(out, vec!["a@1", "a@2", "b@1", "b@2"]);
        assert!(CustomIteratorGenerator::combine(&[vec![], vec![]], &["".into(), "".into()], 100).is_empty());
        assert_eq!(CustomIteratorGenerator::combine(&[vec!["x".into(), "y".into(), "z".into()]], &[",".into()], 2).len(), 2);
    }
}
