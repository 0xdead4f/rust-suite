//! The passive rules: they look at what was recorded, and send nothing.

mod content;
mod cookies;
mod csp;
mod disclosure;
pub mod engine;
pub use engine::PassiveScanner;
mod headers;
mod libraries;
mod secrets;
mod source_code;
mod user_input;
mod versions;
mod view_state;

use super::{Exchange, Hit, Maturity, Threshold};

/// One of ZAP's passive scan rules.
pub struct Rule {
    /// ZAP's plugin id.
    pub id: u32,
    pub name: &'static str,
    pub maturity: Maturity,
    pub check: fn(&Exchange, Threshold, &mut Vec<Hit>),
}

/// Every rule, by its id.
pub static RULES: std::sync::LazyLock<Vec<&'static Rule>> = std::sync::LazyLock::new(|| {
    let mut all: Vec<&Rule> = [
        content::RULES,
        cookies::RULES,
        csp::RULES,
        disclosure::RULES,
        headers::RULES,
        libraries::RULES,
        secrets::RULES,
        source_code::RULES,
        user_input::RULES,
        versions::RULES,
        view_state::RULES,
    ]
    .into_iter()
    .flatten()
    .collect();
    all.sort_by_key(|r| r.id);
    all
});

#[cfg(test)]
pub(crate) mod testing {
    use super::*;
    use crate::core::{HttpMessage, HttpService};

    /// What `rule` raises for an exchange with `https://example.com`. Line ends in the heads may be a bare LF.
    pub fn hits_at(rule: &Rule, threshold: Threshold, request: &str, response: &str) -> Vec<Hit> {
        let mut hits = Vec::new();
        (rule.check)(&exchange(request, response), threshold, &mut hits);
        hits
    }

    pub fn hits(rule: &Rule, request: &str, response: &str) -> Vec<Hit> {
        hits_at(rule, Threshold::Medium, request, response)
    }

    /// With `https://example.com`, or over HTTP where the request line says so, as in `GET http://example.com/ HTTP/1.1`.
    pub fn exchange(request: &str, response: &str) -> Exchange {
        let message = |text: &str| {
            let (head, body) = text.split_once("\r\n\r\n").or_else(|| text.split_once("\n\n")).unwrap_or((text.trim_end_matches(['\r', '\n']), ""));
            HttpMessage::new(format!("{}\r\n\r\n{body}", head.replace("\r\n", "\n").replace('\n', "\r\n")).into_bytes())
        };
        let request = message(request);
        let service = HttpService::parse(&request.request_target()).unwrap_or_else(|| HttpService::new("example.com", 443, true));
        Exchange::new(service, request, message(response))
    }
}
