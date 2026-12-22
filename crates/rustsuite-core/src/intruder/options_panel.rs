//! The attack Settings pane: the values it edits, and the engine input they make.

use super::attack_engine::Options;
use super::intruder_settings::IntruderSettings;
use super::response_grep::{Extract, Match, Payloads, ResponseGrep};
use crate::core::{Bytes, NetworkConfig, Settings};

/// Common error, SQL and stack-trace markers.
pub const DEFAULT_GREP: [&str; 15] =
    ["error", "exception", "illegal", "invalid", "fail", "stack", "access", "directory", "file", "not found", "unknown", "SQL", "ODBC", "syntax", "ORA-"];

pub struct OptionsPanel {
    pub update_content_length: bool,
    pub set_connection_header: bool,
    pub retries: String,
    pub retry_pause: String,
    pub store_requests: bool,
    pub store_responses: bool,
    pub store_full_payloads: bool,
    pub save_to_project: bool,
    pub baseline_request: bool,
    pub dos_mode: bool,
    pub auto_pause: bool,
    /// Pause when an expression appears (true) or is missing (false).
    pub pause_appears: bool,
    pub pause_list: Vec<String>,
    pub pause_regex: bool,
    pub pause_case: bool,
    pub flag_matches: bool,
    pub grep_list: Vec<String>,
    pub match_regex: bool,
    pub match_case: bool,
    pub match_no_headers: bool,
    pub extract_on: bool,
    pub extracts: Vec<Extract>,
    pub extract_max: String,
    pub payload_grep: bool,
    pub payload_case: bool,
    pub payload_no_headers: bool,
    pub payload_pre_encoded: bool,
    /// 0 Never, 1 On-site, 2 In-scope, 3 Always.
    pub follow: usize,
    pub redirect_cookies: bool,
    pub h1_override: bool,
    pub h1_reuse: bool,
    pub h2_override: bool,
    pub h2_default: bool,
}

impl Default for OptionsPanel {
    fn default() -> Self {
        Self::new()
    }
}

impl OptionsPanel {
    pub fn new() -> OptionsPanel {
        OptionsPanel {
            update_content_length: true,
            set_connection_header: true,
            retries: "3".into(),
            retry_pause: "2000".into(),
            store_requests: true,
            store_responses: true,
            store_full_payloads: false,
            save_to_project: false,
            baseline_request: true,
            dos_mode: false,
            auto_pause: false,
            pause_appears: true,
            pause_list: Vec::new(),
            pause_regex: false,
            pause_case: false,
            flag_matches: false,
            grep_list: DEFAULT_GREP.iter().map(|s| s.to_string()).collect(),
            match_regex: false,
            match_case: false,
            match_no_headers: true,
            extract_on: false,
            extracts: Vec::new(),
            extract_max: "100".into(),
            payload_grep: false,
            payload_case: false,
            payload_no_headers: false,
            payload_pre_encoded: true,
            follow: 0,
            redirect_cookies: false,
            h1_override: true,
            h1_reuse: true,
            h2_override: false,
            h2_default: true,
        }
    }

    /// Start from the suite-wide defaults kept under Settings > Intruder.
    pub fn apply_defaults(&mut self, s: &Settings) {
        self.follow = if s.get_bool(IntruderSettings::REDIRECTS_KEY, false) { 3 } else { 0 };
    }

    pub fn follow_redirects(&self) -> bool {
        self.follow != 0
    }

    /// This attack's own choice when it overrides the project's setting, else the project's.
    pub fn prefers_http2(&self, project: Option<&Settings>) -> bool {
        if self.h2_override { self.h2_default } else { project.is_none_or(|p| p.get_bool(NetworkConfig::HTTP2_DEFAULT, true)) }
    }

    pub fn engine_options(&self) -> Options {
        Options {
            update_content_length: self.update_content_length,
            set_connection_header: self.set_connection_header,
            retries: int_of(&self.retries, 3),
            retry_pause_ms: int_of(&self.retry_pause, 2000),
            store_requests: self.store_requests,
            store_responses: self.store_responses,
            store_full_payloads: self.store_full_payloads,
            save_to_project: self.save_to_project,
            baseline_request: self.baseline_request,
            dos_mode: self.dos_mode,
            auto_pause: self.auto_pause,
            pause_on_missing: self.auto_pause && !self.pause_appears,
            pause_expressions: self.pause_list.clone(),
            pause_regex: self.pause_regex,
            pause_case_sensitive: self.pause_case,
            redirects: match self.follow {
                1 => "onsite",
                2 => "inscope",
                3 => "always",
                _ => "never",
            }
            .to_string(),
            cookies_in_redirects: self.redirect_cookies,
            keep_alive: if self.h1_override { Some(self.h1_reuse) } else { None },
            in_scope_only: false,
        }
    }

    pub fn response_grep(&self) -> ResponseGrep {
        let limit = int_of(&self.extract_max, 100);
        let rules = if self.extract_on {
            self.extracts
                .iter()
                .map(|x| Extract::new(x.name.clone(), x.start_after.clone(), x.end_at.clone(), x.regex.clone(), x.case_sensitive, x.exclude_headers, limit))
                .collect()
        } else {
            Vec::new()
        };
        ResponseGrep::new(
            Some(Match {
                expressions: if self.flag_matches { self.grep_expressions() } else { Vec::new() },
                regex: self.match_regex,
                case_sensitive: self.match_case,
                exclude_headers: self.match_no_headers,
            }),
            Some(rules),
            // Ticked, the payload is looked for as it was before encoding; unticked, exactly as sent.
            Some(Payloads::new(self.payload_grep, self.payload_case, self.payload_no_headers, self.payload_pre_encoded)),
        )
    }

    /// The list as it stands, whether or not it is in use.
    pub fn grep_expressions(&self) -> Vec<String> {
        self.grep_list.clone()
    }

    pub fn extract_limit(&self) -> i32 {
        int_of(&self.extract_max, 100)
    }
}

/// At least 0; `def` when it is not a number.
fn int_of(field: &str, def: i32) -> i32 {
    Bytes::trim(field).parse::<i32>().map_or(def, |n| n.max(0))
}
