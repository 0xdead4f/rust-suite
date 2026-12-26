//! The scanner: rules that look for weaknesses in what the site sends. They are ported from ZAP, whose ids they keep
//! (see `NOTICE.md`). Those in [`passive`] only read recorded traffic.

pub mod active;
pub mod exchange;
pub use exchange::Exchange;
pub mod html;
pub use html::{Element, Html};
pub mod passive;

use std::borrow::Cow;

use crate::agent::mcp_client::written_out;
use crate::agent::scan::Finding;
pub use crate::agent::scan::{Confidence, Severity};
use crate::core::{LogEntry, SuiteContext};
use crate::issues::address;
use crate::ui::truncate;

/// How readily a rule raises something: a low threshold brings more of it, and more false positives.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Threshold {
    Low,
    #[default]
    Medium,
    High,
}

/// How well tried ZAP holds a rule to be.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Maturity {
    Release,
    Beta,
    Alpha,
}

/// One kind of thing that a rule raises, and what there is to say about each of them.
#[derive(Debug, PartialEq, Eq)]
pub struct Kind {
    /// ZAP's alert reference: the rule's id, and which of its kinds where it has several, as in `10054-2`.
    pub id: &'static str,
    pub name: &'static str,
    pub risk: Severity,
    pub confidence: Confidence,
    pub description: &'static str,
    pub solution: &'static str,
    pub references: &'static [&'static str],
    /// 0 for none.
    pub cwe: u32,
    /// Of the WASC threat classification; 0 for none.
    pub wasc: u32,
}

impl Kind {
    pub fn hit(&'static self) -> Hit {
        Hit {
            kind: self,
            name: self.name.into(),
            risk: self.risk,
            confidence: self.confidence,
            description: self.description.into(),
            solution: self.solution.into(),
            param: String::new(),
            evidence: String::new(),
            other: String::new(),
        }
    }
}

/// What a rule found in one exchange. It starts out as its [`Kind`] says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub kind: &'static Kind,
    pub name: Cow<'static, str>,
    pub risk: Severity,
    pub confidence: Confidence,
    pub description: Cow<'static, str>,
    pub solution: Cow<'static, str>,
    /// The header, cookie or parameter it is about.
    pub param: String,
    /// The part of the message that shows it, as it is there.
    pub evidence: String,
    /// What else there is to say about this one.
    pub other: String,
}

impl Hit {
    pub fn param(self, param: impl Into<String>) -> Self {
        Hit { param: param.into(), ..self }
    }

    pub fn evidence(self, evidence: impl Into<String>) -> Self {
        Hit { evidence: evidence.into(), ..self }
    }

    pub fn other(self, other: impl Into<String>) -> Self {
        Hit { other: other.into(), ..self }
    }

    /// Put it on the list of findings: `e` shows it.
    pub fn report(self, ctx: &SuiteContext, e: &LogEntry) {
        let kind = self.kind;
        let url = address(e);
        let mut place = code(url.split('?').next().unwrap_or_default());
        for (name, value) in [("in", &self.param), ("evidence", &self.evidence)] {
            if !value.trim().is_empty() {
                place.push_str(&format!(", {name} {}", code(value)));
            }
        }
        let classes = [("CWE", kind.cwe), ("WASC", kind.wasc)].into_iter().filter(|(_, n)| *n > 0).map(|(name, n)| format!("{name}-{n}"));
        let note = plain(&self.other.chars().take(5_000).collect::<String>());
        let about = [plain(&self.description), note.clone(), classes.collect::<Vec<_>>().join(", ")];
        let detail = about.into_iter().filter(|text| !text.is_empty()).collect::<Vec<_>>().join("\n\n");
        let mut fix = plain(&self.solution);
        if !kind.references.is_empty() {
            fix.push_str("\n\nMore about it:\n");
            fix.extend(kind.references.iter().map(|link| format!("\n- {link}")));
        }
        let finding = Finding { id: String::new(), title: self.name.into_owned(), severity: self.risk, confidence: self.confidence, url, requests: vec![e.number()], detail, fix };
        ctx.issues().detected(kind.id, finding, &place, &note);
    }
}

/// `text`, which a site may have written, as code in one line of Markdown, where it cannot be anything else.
fn code(text: &str) -> String {
    let text = truncate(text.trim(), 200).replace(|c: char| c.is_control() || c.is_whitespace(), " ");
    let text = written_out(&text);
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let (fence, space) = ("`".repeat(longest + 1), if longest > 0 { " " } else { "" });
    format!("{fence}{space}{text}{space}{fence}")
}

/// `text`, which is no Markdown, so that it reads as it is there: a paragraph for each line.
fn plain(text: &str) -> String {
    let mut out = String::new();
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        // These make a heading, a quotation or a list only where a line starts.
        if line.starts_with(['#', '>', '-', '+', '=']) {
            out.push('\\');
        }
        for c in written_out(line).chars() {
            // What starts with `www.` is made a link too.
            let www = c == '.' && out.as_bytes().last_chunk::<3>().is_some_and(|w| w.eq_ignore_ascii_case(b"www"));
            if www || matches!(c, '\\' | '`' | '*' | '_' | '<' | '[' | '~' | '&') {
                out.push('\\');
            }
            out.push(c);
        }
    }
    // An address that is made a link would show the backslashes in it.
    out.replace("://", "\\://")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{HttpMessage, HttpService};
    use crate::issues::{Issue, Status};

    static KIND: Kind = Kind {
        id: "1-2",
        name: "Leak",
        risk: Severity::Low,
        confidence: Confidence::Firm,
        description: "The <form> leaks.\n- *all*",
        solution: "Close it.",
        references: &["https://example.org/leak"],
        cwe: 200,
        wasc: 0,
    };

    fn entry(url: &str) -> LogEntry {
        let service = HttpService::parse(url).unwrap();
        let path = url.splitn(4, '/').nth(3).unwrap();
        let e = LogEntry::new("proxy", service, HttpMessage::new(format!("GET /{path} HTTP/1.1\r\n\r\n").into_bytes()));
        e.renumber();
        e
    }

    #[test]
    fn one_issue_stands_for_what_a_rule_finds_on_a_site() {
        let ctx = SuiteContext::new();
        let issues = ctx.issues();
        let (first, longer, other) = (entry("http://a.example/x?id=1"), entry("http://a.example/xy"), entry("https://a.example/x"));
        KIND.hit().param("X-Leak").evidence("``a\n<b>``").report(&ctx, &first);
        KIND.hit().report(&ctx, &longer);
        // The same place again, under another query.
        KIND.hit().report(&ctx, &entry("http://a.example/xy?again"));
        let mut all = issues.all();
        assert_eq!(all.len(), 1);
        let issue = all.remove(0);
        assert_eq!((issue.finding.title.as_str(), issue.finding.severity, issue.rule.as_deref()), ("Leak", Severity::Low, Some("1-2")));
        assert_eq!(issue.finding.requests, [first.number(), longer.number()]);
        assert_eq!(
            issue.finding.detail,
            "The \\<form> leaks.\n\n\\- \\*all\\*\n\nCWE-200\n\nSeen at (at most 20 requests, and 20 places in each):\n\n- `http://a.example/x`, in `X-Leak`, evidence ``` ``a <b>`` ```\n- `http://a.example/xy`"
        );
        assert_eq!(issue.finding.fix, "Close it.\n\nMore about it:\n\n- https://example.org/leak");

        KIND.hit().report(&ctx, &other);
        assert_eq!(issues.all().len(), 2, "another site is another finding");
        issues.edit(&issue.finding.id, |i| (i.finding.title, i.finding.detail) = ("Mine".into(), "My words".into()));
        let more = entry("http://a.example/z");
        KIND.hit().report(&ctx, &more);
        let now = issues.get(&issue.finding.id).unwrap();
        assert_eq!((now.finding.title.as_str(), now.finding.detail.as_str(), now.finding.requests.last()), ("Mine", "My words", Some(&more.number())), "it only gets the request");
        KIND.hit().report(&ctx, &entry("http://a.example/z"));
        assert_eq!(issues.get(&issue.finding.id).unwrap().finding.requests.len(), 3, "the same place again tells nothing new");
        issues.edit(&issue.finding.id, |i| i.status = Status::FalsePositive);
        KIND.hit().report(&ctx, &entry("http://a.example/new"));
        assert_eq!((issues.all().len(), issues.get(&issue.finding.id).unwrap().finding.requests.len()), (2, 3), "what is none stays none");
        for n in 0..100 {
            KIND.hit().report(&ctx, &entry(&format!("https://a.example/{n}")));
        }
        assert_eq!(issues.all()[1].finding.requests.len(), crate::issues::Issues::MAX_PLACES);

        let saved = issues.save().unwrap();
        issues.clear();
        issues.restore(saved);
        KIND.hit().report(&ctx, &entry("http://a.example/later"));
        assert_eq!(issues.all().len(), 2, "it is known again after the project was opened anew");
    }

    #[test]
    fn a_note_is_new_though_its_lines_are_parts_of_others() {
        let ctx = SuiteContext::new();
        for (path, evidence, note) in [("a", "10.0.0.12", "10.0.0.12"), ("b", "10.0.0.5", "10.0.0.5\n10.0.0.1"), ("c", "10.0.0.7", "10.0.0.7")] {
            KIND.hit().evidence(evidence).other(note).report(&ctx, &entry(&format!("http://a.example/{path}")));
        }
        let detail = ctx.issues().all().remove(0).finding.detail;
        let places =
            "- `http://a.example/a`, evidence `10.0.0.12`\n- `http://a.example/b`, evidence `10.0.0.5`\n\n  10.0.0.5\n\n  10.0.0.1\n- `http://a.example/c`, evidence `10.0.0.7`";
        assert!(detail.ends_with(places), "{detail}");
    }

    #[test]
    fn a_release_without_the_scanner_does_no_harm() {
        let ctx = SuiteContext::new();
        let issues = ctx.issues();
        KIND.hit().report(&ctx, &entry("http://a.example/x"));
        let mut saved = issues.save().unwrap();
        let of = saved["issues"][0].as_object_mut().unwrap();
        assert!(of.remove("rule").is_some() && of.remove("places").is_some());
        issues.clear();
        issues.restore(saved);
        for path in ["x", "y", "x"] {
            KIND.hit().report(&ctx, &entry(&format!("http://a.example/{path}")));
        }
        let detail = issues.all().remove(0).finding.detail;
        assert_eq!(issues.all().len(), 1);
        assert!(detail.ends_with(":\n\n- `http://a.example/x`\n- `http://a.example/y`"), "{detail}");
    }

    #[test]
    fn the_agent_takes_over_what_the_scanner_has() {
        let ctx = SuiteContext::new();
        let issues = ctx.issues();
        let e = entry("http://a.example/x");
        let report = |confidence| {
            let finding = Finding { confidence, requests: vec![1], url: "http://a.example/x".into(), ..Issue::new("Leak", Severity::Low).finding };
            issues.report("chat", finding).unwrap();
        };
        report(Confidence::Tentative);
        KIND.hit().report(&ctx, &e);
        assert_eq!(issues.all().len(), 2);
        report(Confidence::Certain);
        let all = issues.all();
        assert_eq!((all.len(), all[0].rule.as_deref(), all[0].places.len()), (1, Some("1-2"), 1));
        assert_eq!(all[0].finding.requests, [1, e.number()]);
    }

    #[test]
    fn text_makes_no_links() {
        let shown = ["see www.b.example/x_y?a&b", "(WWW.b", "awww.b", "https://www.b/_"].map(plain);
        assert_eq!(shown, ["see www\\.b.example/x\\_y?a\\&b", "(WWW\\.b", "awww\\.b", "https\\://www\\.b/\\_"]);
    }

    #[test]
    fn what_a_rule_says_about_a_place_stands_there_once() {
        let ctx = SuiteContext::new();
        for (path, note) in [("a", "One_1 at https://b.example/x_y?a&b\nMore."), ("b", "Two\nMore."), ("c", "Two\nMore.")] {
            KIND.hit().other(note).report(&ctx, &entry(&format!("http://a.example/{path}")));
        }
        let detail = ctx.issues().all().remove(0).finding.detail;
        let (saved, places) = (ctx.issues().save().unwrap(), ctx.issues().all()[0].places.clone());
        assert_eq!(places.len(), 3);
        ctx.issues().clear();
        ctx.issues().restore(saved);
        assert_eq!(ctx.issues().all()[0].places, places);
        assert!(detail.contains("One\\_1 at https\\://b.example/x\\_y?a\\&b\n\nMore."), "{detail}");
        assert!(detail.ends_with("- `http://a.example/a`\n- `http://a.example/b`\n\n  Two\n\n  More.\n- `http://a.example/c`"), "{detail}");
    }
}
