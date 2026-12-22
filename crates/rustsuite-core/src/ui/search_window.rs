//! Suite-wide search across recorded traffic.

use crate::core::{LogEntry, SuiteContext, java_regex, java_regex_hit};
use std::sync::Arc;

pub struct SearchWindow;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SearchOptions {
    pub case_sensitive: bool,
    pub regex: bool,
    pub in_scope_only: bool,
    pub negative: bool,
    pub dynamic_update: bool,
    pub request_headers: bool,
    pub response_headers: bool,
    pub request_body: bool,
    pub response_body: bool,
}

impl Default for SearchOptions {
    fn default() -> Self {
        SearchOptions {
            case_sensitive: false,
            regex: false,
            in_scope_only: false,
            negative: false,
            dynamic_update: false,
            request_headers: true,
            response_headers: true,
            request_body: true,
            response_body: true,
        }
    }
}

impl SearchWindow {
    pub const TITLE: &'static str = "Search";
    pub const COLUMNS: [&'static str; 5] = ["Source", "Host", "URL", "Status", "Length"];
    pub const OPTION_LABELS: [&'static str; 9] =
        ["Case sensitive", "Regex", "In-scope only", "Negative search", "Dynamic update", "Request headers", "Response headers", "Request body", "Response body"];
    pub const DYNAMIC_PERIOD_MS: u64 = 2000;

    /// A negative search keeps the items the term is not in.
    pub fn wanted(found: bool, negative: bool) -> bool {
        found != negative
    }

    /// The entries kept, in store order, and how many items were looked through (`None` for an empty
    /// term, which looks at nothing). The error is a regex that does not compile.
    pub fn run(ctx: &SuiteContext, term: &str, o: &SearchOptions) -> Result<(Vec<Arc<LogEntry>>, Option<usize>), String> {
        if term.is_empty() {
            return Ok((Vec::new(), None));
        }
        let re = if o.regex { Some(java_regex(term, !o.case_sensitive, false).ok_or_else(|| format!("Invalid regex: {term}"))?) } else { None };
        let all = ctx.store().all();
        let searched = all.len();
        let kept =
            all.into_iter().filter(|e| !o.in_scope_only || ctx.scope().is_entry_in_scope(e)).filter(|e| Self::wanted(Self::matches(e, term, re.as_ref(), o), o.negative)).collect();
        Ok((kept, Some(searched)))
    }

    pub fn matches(e: &LogEntry, term: &str, re: Option<&fancy_regex::Regex>, o: &SearchOptions) -> bool {
        let req = e.request();
        let resp = e.response();
        let hit = |enabled: bool, hay: &dyn Fn() -> Option<String>| {
            enabled
                && hay().is_some_and(|hay| match re {
                    Some(re) => java_regex_hit(re, &hay),
                    None if o.case_sensitive => hay.contains(term),
                    None => hay.to_lowercase().contains(&term.to_lowercase()),
                })
        };
        hit(o.request_headers, &|| req.as_ref().map(|m| m.header_text()))
            || hit(o.request_body, &|| req.as_ref().map(|m| m.body_text()))
            || hit(o.response_headers, &|| resp.as_ref().map(|m| m.header_text()))
            || hit(o.response_body, &|| resp.as_ref().map(|m| m.body_text()))
    }

    /// A status or length of 0 is blank.
    pub fn row_values(e: &LogEntry) -> [String; 5] {
        let blank0 = |n: i64| if n == 0 { String::new() } else { n.to_string() };
        [e.tool().to_string(), e.service().url(), e.path_and_query(), blank0(i64::from(e.status())), blank0(e.response_len() as i64)]
    }

    pub fn count_label(n: usize) -> String {
        format!("{n}{}", if n == 1 { " result" } else { " results" })
    }

    pub fn should_rerun(o: &SearchOptions, showing: bool, store_size: usize, searched: usize) -> bool {
        o.dynamic_update && showing && store_size != searched
    }
}
