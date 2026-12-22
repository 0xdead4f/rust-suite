//! Background scans: what one may do without asking, and the findings that scans and chats report.

use serde::{Deserialize, Serialize};
use serde_json::Value;
#[cfg(test)]
use serde_json::json;

use super::config::Mode;
use super::mcp_client::written_out;
use super::tools::{Effect, Tool, browser, written};
use super::{markdown_text, subagents};
use crate::core::scope::is_one_request;
use crate::core::{HttpService, split_authority, split_url};

/// What a scan is told on top of the instructions every chat has, unless the user wrote something else.
pub const SCAN: &str = "You are scanning in the background, and nobody is there to answer: ask nothing, and decide yourself. Go through what is \
attached one request at a time: every parameter, path segment, cookie, header and body field the server acts on, who may make the request, and \
what the response gives away. Where you may send requests, test each suspicion with as few as it takes, and set the one that shows it beside an \
unchanged one. Never send what deletes, locks out, spends or floods. Call report_finding as soon as you can show a weakness, once for each, and \
for nothing you cannot show. For more than a few requests, hand groups of them to subagents. End with what was covered and what was not, in a \
few lines.";

pub const FINDING: &str = "report_finding";
const SEND: &str = "send_request";
/// All an active scan has beside those two. It sends without asking, so it must not see what a page could talk it into
/// passing on: these read nothing but what went to its targets.
const READS: [&str; 8] = ["site_map", "list_history", "get_message", "find_links", "transform", "convert_request", "skill", subagents::TOOL];

/// A scan asks the user nothing once it runs, so it can do only this.
#[derive(Clone, Debug, Default)]
pub struct Scan {
    /// Whether it may send requests of its own.
    pub active: bool,
    /// The servers of what is scanned. Others may be in scope; an active scan sends them nothing, nor reads what they sent.
    pub targets: Vec<HttpService>,
    /// Other sites of those servers that it may name in Host, as the requests the user chose do.
    pub names: Vec<String>,
}

impl Scan {
    /// Let it name the site `host`, the Host of a request the user chose, where that is not a target already.
    pub fn allow(&mut self, host: &str) {
        if let Some(site) = site(host).filter(|_| !self.knows(host)) {
            self.names.push(site.to_string());
        }
    }

    fn knows(&self, authority: &str) -> bool {
        let mut known = self.targets.iter().map(HttpService::host).chain(self.names.iter().map(String::as_str));
        site(authority).is_some_and(|site| known.any(|name| name.eq_ignore_ascii_case(site)))
    }

    /// Whether it has `tool` at all: beside its own two only what reads, and that the user lets run unasked in a chat.
    pub(super) fn has(&self, tool: &Tool) -> bool {
        match tool.mode() {
            Mode::Off => false,
            _ if browser::ALL.contains(&tool.name.as_str()) => false,
            _ if tool.name == FINDING => true,
            _ if tool.name == SEND => self.active,
            Mode::Allow => tool.effect == Effect::Reads && (!self.active || READS.contains(&tool.name.as_str())),
            Mode::Ask => false,
        }
    }

    /// Why it may not make this call.
    pub(super) fn check(&self, tool: &Tool, input: &Value) -> Result<(), String> {
        if !self.has(tool) {
            return Err("A scan may not use this tool.".into());
        }
        if tool.name == SEND && !self.may_send(input) {
            let names: Vec<String> = self.targets.iter().map(HttpService::url).collect();
            let but = if self.names.is_empty() { String::new() } else { format!(" but {}", self.names.join(", ")) };
            return Err(format!("This scan may only send to {}: one whole request at a time, that names no other site{but} in its target or in Host.", names.join(", ")));
        }
        Ok(())
    }

    /// Whether the request goes to a target and names no other site: one server may stand for several.
    fn may_send(&self, input: &Value) -> bool {
        let (Some(url), Some(request)) = (input["url"].as_str(), input["request"].as_str()) else { return false };
        let Ok((service, request)) = written(url, request.as_bytes()) else { return false };
        let target = request.request_target();
        let here = split_url(&target).map_or(target.starts_with('/') || target == "*", |(_, authority, _)| self.knows(authority));
        self.targets.contains(&service) && here && request.headers("Host").iter().all(|host| self.knows(host.trim())) && is_one_request(&request)
    }
}

/// The host that `authority` names, if it is the only one a server may find in it.
fn site(authority: &str) -> Option<&str> {
    split_authority(authority).filter(|_| !authority.contains('@')).map(|(host, _)| host)
}

/// The worst first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Critical,
    High,
    Medium,
    Low,
    Info,
}

/// The surest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Confidence {
    Certain,
    Firm,
    Tentative,
}

/// A weakness the agent could show.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Finding {
    #[serde(default)]
    pub id: String,
    pub title: String,
    pub severity: Severity,
    pub confidence: Confidence,
    /// Where it is: the address of the first of `requests`.
    #[serde(default)]
    pub url: String,
    /// The numbers of the recorded requests that show it.
    pub requests: Vec<i32>,
    pub detail: String,
    /// How to put it right.
    pub fix: String,
}

impl Severity {
    pub fn name(self) -> &'static str {
        match self {
            Severity::Critical => "Critical",
            Severity::High => "High",
            Severity::Medium => "Medium",
            Severity::Low => "Low",
            Severity::Info => "Info",
        }
    }
}

impl Confidence {
    pub fn name(self) -> &'static str {
        match self {
            Confidence::Certain => "Certain",
            Confidence::Firm => "Firm",
            Confidence::Tentative => "Tentative",
        }
    }
}

impl Finding {
    /// What a call of [`FINDING`] reports, as far as the call says.
    pub fn reported(input: &Value) -> Option<Self> {
        Self::deserialize(input).ok()
    }

    /// Whether `other` is the same weakness in the same place. The query is mostly what was tried.
    pub(super) fn is_also(&self, other: &Finding) -> bool {
        let place = |f: &Finding| f.url.split(['?', '#']).next().unwrap_or_default().to_string();
        place(self) == place(other) && self.title.eq_ignore_ascii_case(&other.title)
    }

    /// For a report, as Markdown. Its texts may repeat what a hostile page said: they stand in quotations, where they can
    /// neither pass for another finding nor hide the next one.
    pub fn markdown(&self) -> String {
        let numbers: Vec<String> = self.requests.iter().map(|n| format!("#{n}")).collect();
        let whole = format!(
            "## {}\n\n- Severity: {}\n- Confidence: {}\n- Address: {}\n- Requests: {}\n\n{}\n\n### Fix\n\n{}\n",
            written_out(&self.title),
            self.severity.name(),
            self.confidence.name(),
            written_out(&self.url),
            numbers.join(", "),
            markdown_text::quoted(&self.detail),
            markdown_text::quoted(&self.fix)
        );
        markdown_text::tame(&whole)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_fetches_nothing() {
        let img = "<img src='http://x/1'>";
        for (title, detail) in
            [("a", format!("See it.\n\n\t{img}")), ("a", "See it.\n\n\t![a](http://x/1)".into()), (&*format!("``` {img}"), "a".into()), (&format!("[c]: {img}"), "a".into())]
        {
            let finding = json!({"title": title, "severity": "low", "confidence": "firm", "requests": [1], "detail": detail, "fix": "`<b>`"});
            let text = Finding::reported(&finding).unwrap().markdown();
            assert!((text.contains("\\<img") || text.contains("!\\[a]")) && !text.contains(" <img") && !text.contains("![") && text.ends_with("> `<b>`\n"), "{text}");
        }
    }

    #[test]
    fn a_scan_names_only_what_the_user_chose() {
        let mut scan = Scan { active: true, targets: vec![HttpService::new("10.0.0.5", 443, true)], ..Scan::default() };
        for host in ["app.example:443", "APP.example", "10.0.0.5", "bank.example@app.example", ""] {
            scan.allow(host);
        }
        assert_eq!(scan.names, ["app.example"]);
        for (first, host, may) in [
            ("GET /a", "app.example", true),
            ("GET /a", "10.0.0.5:443", true),
            ("GET https://app.example/a", "app.example", true),
            ("GET /a", "bank.example", false),
            ("GET /a", "bank.example:80@app.example", false),
            ("GET http://bank.example\\@10.0.0.5/", "app.example", false),
            ("GET https://bank.example/a", "app.example", false),
        ] {
            let request = format!("{first} HTTP/1.1\nHost: {host}\n\n");
            assert_eq!(scan.may_send(&json!({"url": "https://10.0.0.5", "request": request})), may, "{request}");
            assert!(!scan.may_send(&json!({"url": "https://app.example", "request": request})), "it connects to the targets alone");
        }
    }
}
