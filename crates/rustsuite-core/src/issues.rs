//! The findings of the project, which the Issue tool manages: those the agent and the scanner report, and those the user
//! writes down.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::agent::markdown_text;
use crate::agent::mcp_client::written_out;
use crate::agent::scan::{Confidence, Finding, Severity};
use crate::core::{Bytes, CopyOnWriteList, HttpMessage, HttpService, LogEntry, SuiteContext, rooted};

/// What the user makes of a finding.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    #[default]
    Unconfirmed,
    Confirmed,
    FalsePositive,
}

impl Status {
    pub const ALL: [Status; 3] = [Status::Unconfirmed, Status::Confirmed, Status::FalsePositive];

    pub fn name(self) -> &'static str {
        match self {
            Status::Unconfirmed => "Unconfirmed",
            Status::Confirmed => "Confirmed",
            Status::FalsePositive => "False positive",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Issue {
    #[serde(flatten)]
    pub finding: Finding,
    #[serde(default)]
    pub status: Status,
    #[serde(default)]
    pub notes: String,
    /// The chat that reported it; none for one the user wrote.
    #[serde(default)]
    pub chat: Option<String>,
    /// What the scanner's rule that reported it calls it, as in `10054-2`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule: Option<String>,
    /// Where the scanner saw it, whatever became of the description.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub places: Vec<String>,
    /// The title and address it was reported with, by which it is known again whatever the user made of them.
    #[serde(default)]
    pub reported: Option<(String, String)>,
    /// Whether the user wrote or changed it. The agent and the scanner only add requests to one like that.
    #[serde(default)]
    pub edited: bool,
    /// In milliseconds since 1970.
    #[serde(default)]
    pub created: i64,
}

impl Issue {
    /// One of the user's own, about nothing yet.
    pub fn new(title: &str, severity: Severity) -> Self {
        let finding = Finding {
            id: String::new(),
            title: title.into(),
            severity,
            confidence: Confidence::Certain,
            url: String::new(),
            requests: Vec::new(),
            detail: String::new(),
            fix: String::new(),
        };
        Issue { edited: true, ..Self::of(finding, None) }
    }

    fn of(finding: Finding, chat: Option<&str>) -> Self {
        let id = if finding.id.is_empty() { Bytes::to_hex(&rand::random::<[u8; 8]>()) } else { finding.id };
        Issue {
            reported: chat.map(|_| (finding.title.clone(), finding.url.clone())),
            finding: Finding { id, ..finding },
            status: Status::default(),
            notes: String::new(),
            chat: chat.map(str::to_string),
            rule: None,
            places: Vec::new(),
            edited: false,
            created: chrono::Utc::now().timestamp_millis(),
        }
    }

    /// What it is called and where it is, now and as the agent had it.
    fn names(&self) -> impl Iterator<Item = (&String, &String)> {
        std::iter::once((&self.finding.title, &self.finding.url)).chain(self.reported.as_ref().map(|(title, url)| (title, url)))
    }

    /// Whether `finding` is the same weakness in the same place.
    fn is_also(&self, finding: &Finding) -> bool {
        self.names().any(|(title, url)| finding.is(title, url))
    }

    fn shares_request(&self, finding: &Finding) -> bool {
        self.finding.requests.iter().any(|n| finding.requests.contains(n))
    }

    /// Have `entries` show it too. The first of all gives it its address, unless it has one.
    pub fn tag(&mut self, entries: &[Arc<LogEntry>]) {
        for e in entries.iter().filter(|e| e.number() > 0) {
            if self.finding.url.is_empty() {
                self.finding.url = address(e);
            }
            if !self.finding.requests.contains(&e.number()) {
                self.finding.requests.push(e.number());
            }
        }
    }

    /// For a report, as Markdown. Its texts may repeat what a hostile page said: they stand in quotations, where they can
    /// neither pass for another finding nor hide the next one.
    pub fn markdown(&self) -> String {
        let f = &self.finding;
        let numbers = f.requests.iter().map(|n| format!("#{n}")).collect::<Vec<_>>().join(", ");
        let mut whole = format!("## {}\n\n", written_out(&f.title));
        for (name, value) in
            [("Severity", f.severity.name()), ("Confidence", f.confidence.name()), ("Status", self.status.name()), ("Address", &written_out(&f.url)), ("Requests", &numbers)]
        {
            if !value.is_empty() {
                whole.push_str(&format!("- {name}: {value}\n"));
            }
        }
        for (heading, text) in [("", &f.detail), ("### Fix\n\n", &f.fix), ("### Notes\n\n", &self.notes)] {
            if !text.trim().is_empty() {
                whole.push_str(&format!("\n{heading}{}\n", markdown_text::quoted(text)));
            }
        }
        markdown_text::tame(&whole)
    }
}

/// Where a request went, which is not always what its first line says.
pub fn address(e: &LogEntry) -> String {
    let query = e.request_query();
    format!("{}{}{}{query}", e.service().url(), rooted(&e.request_path()), if query.is_empty() { "" } else { "?" })
}

/// The entry of the history that is this exchange, or a copy recorded now: a finding knows its requests by their numbers.
pub fn recorded(ctx: &SuiteContext, service: &HttpService, request: &HttpMessage, response: Option<&HttpMessage>) -> Arc<LogEntry> {
    let sizes = (request.raw().len(), response.map_or(0, |r| r.raw().len()));
    // The sizes first: a message may have to be read back from the disk.
    let same = |e: &Arc<LogEntry>| {
        (e.request_header_bytes() + e.request_body_bytes(), e.response_header_bytes() + e.response_body_bytes()) == sizes
            && e.service() == service
            && e.request().as_deref() == Some(request)
            && e.response().as_deref() == response
    };
    if let Some(e) = ctx.store().all().iter().rev().find(|e| same(e)) {
        return e.clone();
    }
    let e = Arc::new(LogEntry::new(Issues::TOOL, service.clone(), request.copy()));
    if let Some(response) = response {
        e.set_response(response.copy());
    }
    ctx.store().add(&e);
    e
}

/// What became of the finding `f` that a chat reported: the user may have corrected it since, or a surer report taken its place.
pub fn reported(ctx: &SuiteContext, f: &Finding) -> Option<Issue> {
    let first = ctx.store().all().iter().find(|e| f.requests.first() == Some(&e.number())).map(|e| address(e));
    // A copy of a project may lack the request, and then the title has to do.
    let known = first.is_some();
    let f = Finding { url: first.unwrap_or_default(), ..f.clone() };
    let titled = |i: &Issue| i.names().any(|(title, _)| title.eq_ignore_ascii_case(&f.title));
    let same = ctx.issues().all().into_iter().filter(|i| i.is_also(&f) || (titled(i) && (!known || i.shares_request(&f))));
    // The query may tell one page from another.
    same.max_by_key(|i| (i.shares_request(&f), i.names().any(|(_, url)| *url == f.url)))
}

type Listener = dyn Fn() + Send + Sync;

/// A rule, a title and a site.
type Origin = (String, String, Option<HttpService>);

pub struct Issues {
    list: Mutex<Vec<Issue>>,
    /// What this build cannot read of the project's, which goes back into the file as it is.
    unread: Mutex<Vec<Value>>,
    /// Where in the list the one of a rule, a title and a site was last, so that a long list is not gone through for each hit.
    last: Mutex<HashMap<Origin, usize>>,
    listeners: CopyOnWriteList<Listener>,
    /// Counts what is worth saving.
    changes: Arc<AtomicI64>,
}

impl Issues {
    /// The name of the tool that shows them.
    pub const TOOL: &'static str = "issue";
    /// How many requests the scanner gives one issue, and how many places in each. More of the same tell nothing new.
    pub(crate) const MAX_PLACES: usize = 20;
    /// How long the scanner makes a description, in bytes, with what it has to say about single places.
    const MAX_DETAIL: usize = 50_000;

    pub(crate) fn new(changes: Arc<AtomicI64>) -> Self {
        Issues { list: Mutex::default(), unread: Mutex::default(), last: Mutex::default(), listeners: CopyOnWriteList::default(), changes }
    }

    /// `f` is called on any thread, after each change.
    pub fn listen(&self, f: impl Fn() + Send + Sync + 'static) {
        self.listeners.add(Arc::new(f));
    }

    fn changed(&self) {
        self.changes.fetch_add(1, Ordering::SeqCst);
        self.tell();
    }

    fn tell(&self) {
        self.listeners.snapshot().iter().for_each(|f| f());
    }

    /// The oldest first.
    pub fn all(&self) -> Vec<Issue> {
        self.list.lock().clone()
    }

    pub fn get(&self, id: &str) -> Option<Issue> {
        self.list.lock().iter().find(|i| i.finding.id == id).cloned()
    }

    pub fn is_empty(&self) -> bool {
        self.list.lock().is_empty() && self.unread.lock().is_empty()
    }

    /// Gives its id.
    pub fn add(&self, issue: Issue) -> String {
        let issue = Issue { finding: Issue::of(issue.finding, None).finding, ..issue };
        let id = issue.finding.id.clone();
        self.list.lock().push(issue);
        self.changed();
        id
    }

    /// Change one as the user says.
    pub fn edit(&self, id: &str, edit: impl FnOnce(&mut Issue)) {
        {
            let mut list = self.list.lock();
            let Some(issue) = list.iter_mut().find(|i| i.finding.id == id) else { return };
            let before = issue.clone();
            edit(issue);
            if *issue == before {
                return;
            }
            issue.edited = true;
        }
        self.changed();
    }

    pub fn remove(&self, ids: &[String]) {
        self.list.lock().retain(|i| !ids.contains(&i.finding.id));
        self.changed();
    }

    /// Put what the agent found in `chat` on the list, in place of what it reported before for the same address or
    /// requests with less to show for it. What the user made of a finding stands. Either way it says what the agent is told.
    pub(crate) fn report(&self, chat: &str, finding: Finding) -> Result<&'static str, &'static str> {
        {
            // An id is not the model's to give.
            let finding = Finding { id: String::new(), ..finding };
            let mut list = self.list.lock();
            if list.iter().any(|i| i.status == Status::FalsePositive && i.is_also(&finding)) {
                return Err("The user has marked this finding as a false positive. Do not report it again.");
            }
            let as_good = |i: &Issue| i.is_also(&finding) && (i.finding.confidence, i.finding.severity) <= (finding.confidence, finding.severity);
            if list.iter().any(as_good) {
                return Err("The list has this finding for this address already.");
            }
            if let Some(users) = list.iter_mut().find(|i| i.edited && i.is_also(&finding)) {
                let more: Vec<i32> = finding.requests.into_iter().filter(|n| !users.finding.requests.contains(n)).collect();
                users.finding.requests.extend(more);
            } else {
                // With another query it may be another page: that one stays.
                let former = |i: &Issue| i.is_also(&finding) && (i.finding.url == finding.url || i.shares_request(&finding));
                let kept: Vec<Issue> = list.extract_if(.., |i| former(i)).collect();
                let mut issue = Issue::of(finding, Some(chat));
                if let Some(first) = kept.first() {
                    (issue.finding.id, issue.created) = (first.finding.id.clone(), first.created);
                }
                // Those of the scanner show it too. It may have an issue of its own beside the agent's.
                if let Some(scanners) = kept.into_iter().find(|i| i.rule.is_some()) {
                    let more: Vec<i32> = scanners.finding.requests.into_iter().filter(|n| !issue.finding.requests.contains(n)).collect();
                    issue.finding.requests.extend(more);
                    (issue.rule, issue.places) = (scanners.rule, scanners.places);
                }
                list.push(issue);
            }
        }
        self.changed();
        Ok("It is on the list of findings.")
    }

    /// Put what a rule of the scanner found on the list. One issue stands for all that a rule finds under one title on one
    /// site: each new `place`, a line of Markdown, goes to the end of its description with the request that shows it, as
    /// long as there are not many. `note` is what `finding` says about this place; it goes with it if it is new.
    pub(crate) fn detected(&self, rule: &str, finding: Finding, place: &str, note: &str) {
        let site = HttpService::parse(&finding.url);
        {
            let mut list = self.list.lock();
            // A release without the scanner drops the rule when it saves the project.
            let same = |i: &Issue| {
                let reported = i.reported.as_ref().filter(|_| i.rule.as_deref().map_or(i.chat.is_none(), |r| r == rule));
                reported.is_some_and(|(title, url)| title.eq_ignore_ascii_case(&finding.title) && HttpService::parse(url) == site)
            };
            let mut last = self.last.lock();
            let at = last.entry((rule.to_string(), finding.title.clone(), site.clone())).or_insert(usize::MAX);
            if !list.get(*at).is_some_and(same) {
                *at = list.iter().position(same).unwrap_or(list.len());
            }
            match list.get_mut(*at) {
                Some(i) if i.status == Status::FalsePositive || i.finding.requests.len() >= Self::MAX_PLACES || i.places.iter().any(|p| p == place) => return,
                Some(i) => {
                    let new: Vec<i32> = finding.requests.into_iter().filter(|n| !i.finding.requests.contains(n)).collect();
                    i.finding.requests.extend(new);
                    i.places.push(place.into());
                    i.rule = Some(rule.into());
                    // What the user or the agent made of it stands. A release without the scanner drops the places too, but not
                    // their lines.
                    if !i.edited && i.chat.is_none() && !i.finding.detail.lines().any(|line| line.strip_prefix("- ") == Some(place)) {
                        let detail = &mut i.finding.detail;
                        // The note as a whole: a line of it may be a part of another one.
                        let indented = format!("\n\n  {}", note.replace("\n\n", "\n\n  "));
                        let told = |text: &str| format!("{detail}\n").contains(&format!("{text}\n"));
                        let new = !note.is_empty() && !place.ends_with(&format!("`{note}`")) && !told(&indented) && !told(&format!("\n\n{note}"));
                        detail.push_str(&format!("\n- {place}"));
                        if new && detail.len() + note.len() <= Self::MAX_DETAIL {
                            detail.push_str(&indented);
                        }
                        i.finding.severity = i.finding.severity.min(finding.severity);
                    }
                }
                None => {
                    let reported = Some((finding.title.clone(), finding.url.clone()));
                    let most = Self::MAX_PLACES;
                    let detail = format!("{}\n\nSeen at (at most {most} requests, and {most} places in each):\n\n- {place}", finding.detail);
                    let issue = Issue::of(Finding { detail, ..finding }, None);
                    list.push(Issue { rule: Some(rule.into()), places: vec![place.into()], reported, ..issue });
                }
            }
        }
        self.changed();
    }

    /// Take over what an earlier release kept with the chat `id`.
    pub(crate) fn adopt(&self, chat: &str, findings: Vec<Finding>) {
        if !findings.is_empty() {
            self.take_in(findings.into_iter().map(|f| Issue::of(f, Some(chat))));
        }
    }

    fn take_in(&self, issues: impl Iterator<Item = Issue>) {
        {
            let mut list = self.list.lock();
            for issue in issues {
                // The file may not have all of its requests, and another one is not to pass for them.
                LogEntry::count_from(issue.finding.requests.iter().copied().max().unwrap_or(0));
                if !list.iter().any(|i| i.finding.id == issue.finding.id) {
                    list.push(issue);
                }
            }
        }
        self.tell();
    }

    /// How many the chat `id` has, and the worst of them, without what turned out to be nothing.
    pub fn of_chat(&self, id: &str) -> (usize, Option<Severity>) {
        let list = self.list.lock();
        let of = || list.iter().filter(|i| i.chat.as_deref() == Some(id) && i.status != Status::FalsePositive).map(|i| i.finding.severity);
        (of().count(), of().min())
    }

    pub fn save(&self) -> Option<Value> {
        if self.is_empty() {
            return None;
        }
        let mut issues: Vec<Value> = self.all().iter().filter_map(|i| serde_json::to_value(i).ok()).collect();
        issues.extend(self.unread.lock().iter().cloned());
        Some(json!({"v": 1, "issues": issues}))
    }

    /// Beside what is there: the agent may have restored findings of its chats first.
    pub fn restore(&self, mut state: Value) {
        let Value::Array(saved) = state["issues"].take() else { return };
        let mut issues = Vec::new();
        for one in saved {
            match Issue::deserialize(&one) {
                Ok(issue) if !issue.finding.id.is_empty() => issues.push(issue),
                _ => self.unread.lock().push(one),
            }
        }
        self.take_in(issues.into_iter());
    }

    /// Another project takes the place of this one.
    pub fn clear(&self) {
        self.list.lock().clear();
        self.unread.lock().clear();
        self.last.lock().clear();
        self.tell();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(title: &str, severity: &str, confidence: &str, url: &str, requests: &[i32]) -> Finding {
        Finding::reported(&json!({"title": title, "severity": severity, "confidence": confidence, "url": url, "requests": requests, "detail": "d", "fix": "f"})).unwrap()
    }

    #[test]
    fn what_the_user_made_of_a_finding_stands() {
        let ctx = SuiteContext::new();
        let issues = ctx.issues();
        let hole = |severity, confidence, url, requests: &[i32]| found("Hole in id", severity, confidence, url, requests);
        assert!(issues.report("a", hole("high", "tentative", "http://x/a?id=1", &[1])).is_ok());
        let first = issues.all().remove(0);
        assert!(issues.report("b", hole("high", "firm", "http://x/a?id=1", &[2])).is_ok());
        let now = issues.all();
        assert_eq!((now.len(), &now[0].finding.id, now[0].finding.requests.as_slice()), (1, &first.finding.id, &[2][..]), "the surer one takes its place");
        assert_eq!((issues.of_chat("a"), issues.of_chat("b")), ((0, None), (1, Some(Severity::High))));

        let (id, stamp) = (now[0].finding.id.clone(), ctx.change_stamp());
        issues.edit(&id, |_| {});
        assert!(!issues.get(&id).unwrap().edited && ctx.change_stamp() == stamp, "nothing was changed");
        issues.edit(&id, |i| {
            i.finding.severity = Severity::Low;
            i.notes = "Behind the login".into();
        });
        assert!(ctx.change_stamp() > stamp);
        assert!(issues.report("c", hole("high", "certain", "http://x/a?id=9", &[2, 7])).is_ok());
        let now = issues.all();
        assert_eq!((now.len(), now[0].finding.severity, now[0].finding.requests.as_slice()), (1, Severity::Low, &[2, 7][..]), "it only gets the requests");

        issues.edit(&id, |i| i.status = Status::FalsePositive);
        assert!(issues.report("c", hole("critical", "certain", "http://x/a?id=5", &[8])).unwrap_err().contains("false positive"));
        issues.edit(&id, |i| (i.finding.title, i.finding.url) = ("No hole".into(), "http://x/".into()));
        assert!(issues.report("c", hole("critical", "certain", "http://x/a", &[8])).unwrap_err().contains("false positive"), "whatever it is called now");
        for (url, id) in [("http://x/b", "1"), ("http://x/c", "1")] {
            let given = Finding { id: id.into(), ..hole("low", "firm", url, &[8]) };
            assert!(issues.report("c", given).is_ok(), "another place is another finding");
        }
        assert_eq!(issues.of_chat("b"), (0, None));
        issues.remove(&[id]);
        let left = issues.all();
        assert!(left.len() == 2 && left[0].finding.id != left[1].finding.id);
    }

    #[test]
    fn a_report_leads_to_what_became_of_it() {
        let ctx = SuiteContext::new();
        let sent = |path: &str| ctx.record("agent", HttpService::new("x", 80, false), HttpMessage::new(format!("GET {path} HTTP/1.1\r\n\r\n").into_bytes())).number();
        let report = |chat: &str, confidence: &str, path: &str| {
            let n = sent(path);
            let f = found("Hole in id", "high", confidence, "", &[n]);
            ctx.issues().report(chat, Finding { url: format!("http://x{path}"), ..f.clone() }).unwrap();
            f
        };
        let (a, b) = (report("1", "firm", "/a?id=1"), report("1", "firm", "/b"));
        let now = |f: &Finding| reported(&ctx, f).map(|i| i.finding.url);
        assert_eq!((now(&a).as_deref(), now(&b).as_deref()), (Some("http://x/a?id=1"), Some("http://x/b")), "one title at two places");
        let surer = report("2", "certain", "/a?id=1");
        ctx.issues().report("2", found("Hole in id", "critical", "certain", "http://x/a?page=2", &[sent("/a?page=2")])).unwrap();
        assert_eq!(reported(&ctx, &a).map(|i| i.chat), Some(Some("2".into())), "the one that took its place");
        let id = reported(&ctx, &surer).unwrap().finding.id;
        ctx.issues().edit(&id, |i| (i.finding.title, i.finding.url) = ("IDOR".into(), "http://x/".into()));
        assert_eq!(reported(&ctx, &a).map(|i| i.finding.title).as_deref(), Some("IDOR"));
        assert!(reported(&ctx, &Finding { requests: vec![i32::MAX], ..b.clone() }).is_some(), "its request is not in this copy of the project");
        let gone = now(&b).map(|url| ctx.issues().all().into_iter().filter(|i| i.finding.url == url).map(|i| i.finding.id).collect::<Vec<_>>()).unwrap();
        ctx.issues().remove(&gone);
        assert_eq!(now(&b), None);
    }

    #[test]
    fn a_project_keeps_them_and_what_it_cannot_read() {
        let issues = SuiteContext::new().issues().clone();
        assert!(issues.save().is_none());
        let id = issues.add(Issue { notes: "mine".into(), status: Status::Confirmed, ..Issue::new("Weak cookie", Severity::Medium) });
        issues.adopt("old", vec![Finding { id: "1".into(), ..found("Old", "low", "firm", "http://x/", &[3]) }]);
        let mut saved = issues.save().unwrap();
        let was = issues.all();
        issues.clear();
        assert!(issues.is_empty());
        let later = json!({"title": "Of a later release", "severity": "apocalyptic"});
        saved["issues"].as_array_mut().unwrap().push(later.clone());
        issues.adopt("old", vec![Finding { id: "1".into(), ..found("Old", "low", "firm", "http://x/", &[3]) }]);
        issues.restore(saved);
        assert_eq!(issues.all().len(), 2, "none is there twice");
        assert_eq!(issues.get(&id), was.iter().find(|i| i.finding.id == id).cloned());
        assert!(issues.save().unwrap()["issues"].as_array().unwrap().contains(&later));
    }

    #[test]
    fn an_exchange_is_recorded_once() {
        let ctx = SuiteContext::new();
        let service = HttpService::new("shop.example", 443, true);
        let message = |text: &str| HttpMessage::new(text.as_bytes().to_vec());
        let (request, response) = (message("GET /a?b=1 HTTP/1.1\r\nHost: shop.example\r\n\r\n"), message("HTTP/1.1 200 OK\r\n\r\nhello"));
        let sent = ctx.record("repeater", service.clone(), request.clone());
        sent.set_response(response.clone());
        assert!(Arc::ptr_eq(&recorded(&ctx, &service, &request, Some(&response)), &sent));
        let copy = recorded(&ctx, &service, &request, None);
        assert_eq!((ctx.store().size(), copy.tool()), (2, Issues::TOOL));
        let mut issue = Issue::new("a", Severity::Info);
        issue.tag(&[copy.clone(), sent.clone(), copy.clone()]);
        assert_eq!((issue.finding.requests, issue.finding.url.as_str()), (vec![copy.number(), sent.number()], "https://shop.example/a?b=1"));
    }

    #[test]
    fn a_report_fetches_nothing() {
        let img = "<img src='http://x/1'>";
        for (title, detail) in
            [("a", format!("See it.\n\n\t{img}")), ("a", "See it.\n\n\t![a](http://x/1)".into()), (&*format!("``` {img}"), "a".into()), (&format!("[c]: {img}"), "a".into())]
        {
            let mut issue = Issue::new(title, Severity::Low);
            (issue.finding.detail, issue.notes) = (detail, "`<b>`".into());
            let text = issue.markdown();
            assert!((text.contains("\\<img") || text.contains("!\\[a]")) && !text.contains(" <img") && !text.contains("![") && text.ends_with("> `<b>`\n"), "{text}");
            assert!(!text.contains("Address") && !text.contains("### Fix"), "what it does not have is left out: {text}");
        }
    }
}
