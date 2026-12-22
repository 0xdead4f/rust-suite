use crate::intruder::payload_generator::{CAP_USIZE, PayloadGenerator};

/// The names the "Add from list ..." chooser offers.
pub const BUILT_IN_NAMES: [&str; 8] =
    ["Add from list...", "Short words", "Common directories", "Common filenames", "HTTP methods", "Fuzzing - quick", "Numbers 0-99", "User agents"];

/// In the order of [`BUILT_IN_NAMES`] after its first entry.
pub fn built_in(index: usize) -> Vec<String> {
    let fixed: &[&[&str]] = &[
        &["a", "b", "c", "d", "e", "f", "g", "test", "foo", "bar"],
        &["admin", "api", "assets", "backup", "cgi-bin", "config", "css", "images", "js", "logs", "private", "public", "static", "tmp", "uploads"],
        &["index.html", "index.php", "login.php", "admin.php", "config.php", "web.config", ".env", ".git/HEAD", "robots.txt", "sitemap.xml", "backup.zip"],
        &["GET", "POST", "PUT", "DELETE", "PATCH", "HEAD", "OPTIONS", "TRACE", "CONNECT"],
        &["'", "\"", "<script>", "../", "..\\", "%00", "${7*7}", "{{7*7}}", "|id", ";id", "`id`"],
    ];
    match index {
        0..=4 => fixed[index].iter().map(|s| s.to_string()).collect(),
        5 => (0..100).map(|i| i.to_string()).collect(),
        6 => ["Mozilla/5.0", "curl/8.5.0", "python-requests/2.31.0", "Googlebot/2.1", "Wget/1.21"].iter().map(|s| s.to_string()).collect(),
        _ => Vec::new(),
    }
}

#[derive(Clone, Default)]
pub struct SimpleListGenerator {
    pub items: Vec<String>,
}

impl SimpleListGenerator {
    /// Keeps the first of each.
    pub fn deduplicate(&mut self) {
        let mut seen = std::collections::HashSet::new();
        self.items.retain(|v| seen.insert(v.clone()));
    }
}

impl PayloadGenerator for SimpleListGenerator {
    fn label(&self) -> &'static str {
        " simple list"
    }

    fn generate(&self) -> Vec<String> {
        self.items.iter().take(CAP_USIZE).cloned().collect()
    }

    fn count(&self) -> i32 {
        self.items.len() as i32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_lists_have_their_items() {
        assert_eq!(built_in(5).len(), 100);
        assert_eq!(built_in(5)[99], "99");
        assert_eq!(built_in(3)[0], "GET");
        assert!(built_in(7).is_empty());
        let mut g = SimpleListGenerator { items: vec!["a".into(), "b".into(), "a".into()] };
        g.deduplicate();
        assert_eq!(g.items, vec!["a", "b"]);
    }
}
