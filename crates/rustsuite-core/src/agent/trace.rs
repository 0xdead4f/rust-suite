//! What a chat did, step by step: each request to the model and each call of a tool, how long it took, what it used and
//! where it went. The messages of the chat hold what was said; this is the rest.

use std::cmp::Reverse;
use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;

use rig_core::completion::Usage;
use rig_core::message::Message;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::tools::Place;
use crate::core::{HttpService, LogEntry};
use crate::intruder::IntruderTool;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Step {
    /// When it began, in milliseconds since 1970.
    pub at: i64,
    /// For how many milliseconds it went on; none while it does, or when the suite was closed before its end.
    pub took: Option<u64>,
    pub did: Did,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Did {
    /// A request to the model.
    Asked {
        /// What answered, as far as the provider says: it may be another than was asked.
        model: String,
        /// None were counted when the answer broke off.
        tokens: Tokens,
        cost: f64,
        error: Option<String>,
    },
    /// A call of a tool.
    Called {
        place: Place,
        tool: String,
        ok: bool,
        /// How much of the time it waited for the user to allow it.
        waited: u64,
        visits: Vec<Visit>,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tokens {
    /// All that was sent, with what the provider had in its cache.
    pub input: u64,
    pub cached: u64,
    /// All that was written, reasoning included.
    pub output: u64,
    pub reasoning: u64,
}

impl From<&Usage> for Tokens {
    fn from(u: &Usage) -> Self {
        let count = |tokens: Option<u64>| tokens.unwrap_or(0);
        Tokens { input: count(u.input_tokens), cached: count(u.cached_input_tokens), output: count(u.output_tokens), reasoning: count(u.reasoning_tokens) }
    }
}

/// An address a call sent requests to, or read the recorded traffic of.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Visit {
    pub how: How,
    pub method: String,
    pub url: String,
    /// The status of the response, 0 without one.
    pub status: i32,
    /// How many requests: of an attack, those it was started with, though it may be stopped before the last.
    pub requests: u64,
    /// The numbers they have in the log. An attack has none yet when it starts: see [`logged`].
    #[serde(default)]
    pub logged: Vec<i32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum How {
    Sent,
    Attacked,
    Read,
}

/// A step of a chat or of one of its subagents.
#[derive(Clone, Debug)]
pub struct Entry {
    /// The name of the subagent.
    pub agent: Option<String>,
    pub step: Step,
    /// The message a call is in.
    pub(super) message: Option<Arc<Message>>,
}

impl Entry {
    /// The arguments of a call.
    pub fn input(&self) -> Value {
        let (Did::Called { place, .. }, Some(Message::Assistant(turn))) = (&self.step.did, self.message.as_deref()) else { return Value::Null };
        turn.tool_calls().nth(place.1).map_or(Value::Null, |call| Value::Object(call.function.arguments.clone()))
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Totals {
    /// Requests to the model, and those of them without an answer.
    pub asked: usize,
    pub unanswered: usize,
    pub tokens: Tokens,
    /// In US dollars, as far as that is known.
    pub cost: f64,
    pub calls: usize,
    pub failed: usize,
    /// Requests to the sites under test.
    pub sent: u64,
    /// The milliseconds in which something was done. What ran side by side counts once.
    pub took: u64,
    /// Those in which the user was waited for.
    pub waited: u64,
}

/// How often a tool was called.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Used {
    pub tool: String,
    pub calls: usize,
    pub failed: usize,
    /// The milliseconds it ran, without those it waited for the user.
    pub took: u64,
}

/// All visits to one address, whatever the query.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Address {
    pub how: How,
    pub method: String,
    pub url: String,
    pub requests: u64,
    /// The statuses that came back.
    pub statuses: BTreeSet<i32>,
    pub logged: BTreeSet<i32>,
}

impl Address {
    pub fn covers(&self, visit: &Visit) -> bool {
        self.how == visit.how && self.method == visit.method && self.url == bare(&visit.url)
    }
}

/// The URL without its query.
fn bare(url: &str) -> &str {
    url.split(['?', '#']).next().unwrap_or_default()
}

/// How many milliseconds these cover, each from its start for as long as it took.
fn covered(spans: impl Iterator<Item = (i64, u64)>) -> u64 {
    let mut spans: Vec<_> = spans.map(|(from, took)| (from, from.saturating_add_unsigned(took))).collect();
    spans.sort_unstable();
    let mut until = i64::MIN;
    let mut sum = 0;
    for (from, to) in spans {
        sum += u64::try_from(to.saturating_sub(from.max(until))).unwrap_or(0);
        until = until.max(to);
    }
    sum
}

pub fn totals(entries: &[Entry]) -> Totals {
    let mut all = Totals::default();
    for entry in entries {
        match &entry.step.did {
            Did::Asked { tokens, cost, error, .. } => {
                all.asked += 1;
                all.unanswered += usize::from(error.is_some());
                all.tokens.input += tokens.input;
                all.tokens.cached += tokens.cached;
                all.tokens.output += tokens.output;
                all.tokens.reasoning += tokens.reasoning;
                all.cost += cost;
            }
            Did::Called { ok, visits, .. } => {
                all.calls += 1;
                all.failed += usize::from(entry.step.took.is_some() && !ok);
                all.sent += visits.iter().filter(|v| v.how != How::Read).map(|v| v.requests).sum::<u64>();
            }
        }
    }
    all.took = covered(entries.iter().map(|e| (e.step.at, e.step.took.unwrap_or(0))));
    // A call asks before it does anything else.
    all.waited = covered(entries.iter().filter_map(|e| if let Did::Called { waited, .. } = e.step.did { Some((e.step.at, waited)) } else { None }));
    all
}

/// The tools by how often they were called.
pub fn tools(entries: &[Entry]) -> Vec<Used> {
    let mut all: Vec<Used> = Vec::new();
    for entry in entries {
        let Did::Called { tool, ok, waited, .. } = &entry.step.did else { continue };
        let at = all.iter().position(|u| u.tool == *tool).unwrap_or_else(|| {
            all.push(Used { tool: tool.clone(), calls: 0, failed: 0, took: 0 });
            all.len() - 1
        });
        all[at].calls += 1;
        all[at].failed += usize::from(entry.step.took.is_some() && !ok);
        all[at].took += entry.step.took.unwrap_or(0).saturating_sub(*waited);
    }
    all.sort_by_key(|u| Reverse(u.calls));
    all
}

/// Where it went: what was sent first, then what was only read, each in the order of the first visit.
pub fn addresses(entries: &[Entry]) -> Vec<Address> {
    let mut all: Vec<Address> = Vec::new();
    let visits = entries.iter().filter_map(|e| if let Did::Called { visits, .. } = &e.step.did { Some(visits) } else { None }).flatten();
    for visit in visits {
        let at = all.iter().position(|a| a.covers(visit)).unwrap_or_else(|| {
            let (method, url) = (visit.method.clone(), bare(&visit.url).into());
            all.push(Address { how: visit.how, method, url, requests: 0, statuses: BTreeSet::new(), logged: BTreeSet::new() });
            all.len() - 1
        });
        all[at].requests += visit.requests;
        all[at].statuses.extend(Some(visit.status).filter(|status| *status > 0));
        all[at].logged.extend(&visit.logged);
    }
    all.sort_by_key(|a| a.how);
    all
}

/// What the visits `wanted` sent or read, as far as `log` still has it.
/// ponytail: an attack is known by its site and time, so what two at once sent to one site is mixed up; give the entries the
/// number of their attack if that matters.
pub fn logged(entries: &[Entry], log: &[Arc<LogEntry>], wanted: impl Fn(&Visit) -> bool) -> Vec<Arc<LogEntry>> {
    let (mut numbers, mut attacks) = (HashSet::<i32>::new(), Vec::new());
    for entry in entries {
        let Did::Called { waited, visits, .. } = &entry.step.did else { continue };
        for visit in visits.iter().filter(|v| wanted(v)) {
            numbers.extend(&visit.logged);
            if visit.how == How::Attacked {
                attacks.push((entry.step.at.saturating_add_unsigned(*waited), HttpService::parse(&visit.url), visit.requests));
            }
        }
    }
    let mut attacked = |e: &LogEntry| {
        if e.tool() != IntruderTool::NAME {
            return false;
        }
        let attack = attacks.iter_mut().find(|(from, site, left)| *left > 0 && e.time() >= *from && site.as_ref() == Some(e.service()));
        attack.map(|(_, _, left)| *left -= 1).is_some()
    };
    log.iter().filter(|e| numbers.contains(&e.number()) || attacked(e)).cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::super::subagents;
    use super::*;

    fn entry(at: i64, took: Option<u64>, did: Did) -> Entry {
        Entry { agent: None, step: Step { at, took, did }, message: None }
    }

    fn called(at: i64, took: Option<u64>, (tool, ok, waited): (&str, bool, u64), visits: &[(How, &str, i32, u64)]) -> Entry {
        let visit = |&(how, url, status, requests): &(How, &str, i32, u64)| Visit { how, method: "GET".into(), url: url.into(), status, requests, logged: Vec::new() };
        entry(at, took, Did::Called { place: (0, 0), tool: tool.into(), ok, waited, visits: visits.iter().map(visit).collect() })
    }

    #[test]
    fn a_trace_adds_up() {
        let asked = |at, input, error: Option<&str>| {
            let tokens = Tokens { input, cached: input / 2, output: 10, reasoning: 4 };
            entry(at, Some(100), Did::Asked { model: "m".into(), tokens, cost: 0.5, error: error.map(str::to_string) })
        };
        let entries = [
            asked(0, 1000, None),
            // Two subagents' calls side by side, in the call that started them.
            called(100, Some(500), (subagents::TOOL, true, 0), &[]),
            called(200, Some(300), ("send_request", true, 100), &[(How::Sent, "http://a/x?id=1", 200, 1)]),
            called(250, Some(100), ("send_request", false, 80), &[(How::Sent, "http://a/x?id=2", 0, 1)]),
            called(1_000, Some(10), ("get_message", true, 0), &[(How::Read, "http://a/x", 200, 1)]),
            called(1_010, Some(40), ("start_attack", true, 0), &[(How::Attacked, "http://a/x", 0, 50)]),
            asked(2_000, 2000, Some("Busy")),
            called(3_000, None, ("send_request", false, 0), &[(How::Sent, "http://a/x?id=3", 404, 1)]),
        ];
        let all = totals(&entries);
        assert_eq!(all.tokens, Tokens { input: 3000, cached: 1500, output: 20, reasoning: 8 });
        assert_eq!((all.asked, all.unanswered, all.calls, all.failed, all.sent, all.cost), (2, 1, 6, 1, 53, 1.), "one that still runs has not failed");
        assert_eq!((all.took, all.waited), (100 + 500 + 50 + 100, 130), "what ran at the same time counts once");
        let used = tools(&entries);
        assert_eq!(used[0], Used { tool: "send_request".into(), calls: 3, failed: 1, took: 220 });
        assert_eq!(used.len(), 4);
        let went: Vec<_> = addresses(&entries).into_iter().map(|a| (a.how, a.url, a.requests, a.statuses.into_iter().collect::<Vec<_>>())).collect();
        assert_eq!(went, [(How::Sent, "http://a/x".into(), 3, vec![200, 404]), (How::Attacked, "http://a/x".into(), 50, vec![]), (How::Read, "http://a/x".into(), 1, vec![200])]);
        assert_eq!((totals(&[]), covered([(5, 10), (0, 100)].into_iter())), (Totals::default(), 100));
    }

    #[test]
    fn a_visit_is_found_again_in_the_log() {
        let entry = |tool: &str, host: &str| Arc::new(LogEntry::new(tool, HttpService::new(host, 80, false), None));
        let log = [entry("agent", "a"), entry("intruder", "a"), entry("intruder", "b"), entry("proxy", "a"), entry("intruder", "a"), entry("intruder", "a")];
        let found = |at: i64, how: How, requests: u64, logged: Vec<i32>| {
            let mut step = called(at, Some(5), ("a_tool", true, 0), &[(how, "http://a/x?id=1", 0, requests)]);
            let Did::Called { visits, .. } = &mut step.step.did else { unreachable!() };
            visits[0].logged = logged;
            let found = super::logged(&[step], &log, |v| v.url.starts_with("http://a/"));
            found.iter().map(|e| log.iter().position(|x| Arc::ptr_eq(x, e)).expect("one of them")).collect::<Vec<_>>()
        };
        assert_eq!(found(0, How::Sent, 2, vec![log[3].number(), log[0].number(), i32::MAX]), [0, 3], "without what has been deleted");
        assert_eq!(found(0, How::Attacked, 2, Vec::new()), [1, 4], "as many as it had, to its site");
        assert_eq!(found(log[5].time() + 1, How::Attacked, 2, Vec::new()), [0; 0], "none from before it");
    }
}
