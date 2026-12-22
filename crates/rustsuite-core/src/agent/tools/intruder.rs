//! Attacks, each in a window the user has too, and the setup of Intruder's tabs.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{Value, json};

use super::repeater::POLL;
use super::traffic::{page, page_of, written};
use super::{Effect, How, NO_SCOPE, Run, Tool, check_request, object, parse};
use crate::agent::turn::STOPPED;
use crate::core::{Bytes, HttpMessage, HttpService, LogEntry, NetworkConfig, ResourcePool, SuiteContext, java_regex};
use crate::intruder::{
    Attack, AttackType, CellValue, Config, IntruderTool as Intruder, LiveIntruder, MARK, Options, OptionsPanel, PayloadProcessor, PayloadRules, PayloadSet, Phase, Plan, Progress,
    Result as AttackResult, RuleKind, attacks, auto_place, describe_extract, options_config, original_values, payload_set_config, position_count, strip_markers, target_service,
};
use crate::proxy::proxy_server::fix_content_length;
use crate::ui::truncate;

const MAX_REQUESTS: i64 = 2000;
/// As many as a tab has panes for.
const MAX_SETS: i32 = 8;
const MAX_CONCURRENCY: i32 = 50;
const MAX_DELAY_MS: i32 = 60_000;
const MAX_WAIT_SECONDS: u64 = 60;
const MAX_ROWS: usize = 200;
const POOL: &str = "AI Agent";
/// The rules that take one value.
const RULES: [RuleKind; 6] = [RuleKind::Prefix, RuleKind::Suffix, RuleKind::Case, RuleKind::Encode, RuleKind::Decode, RuleKind::Hash];
/// The kinds of payload by their place in [`PayloadSet::labels`].
const LIST: usize = 0;
const RUNTIME_FILE: usize = 1;
const NUMBERS: usize = 2;
const BRUTE_FORCE: usize = 4;
const NULL: usize = 5;

pub(super) fn tools() -> Vec<Tool> {
    let attack = json!({"type": "integer", "description": "The attack's number"});
    vec![
        Tool::new(
            "start_attack",
            Effect::Sends,
            "Start an Intruder attack: one request sent many times, with payloads in place of its marked parts. It opens in a window of its own, where the user follows it and can stop it. At most 2000 requests; one that a payload takes out of scope is not sent, nor is a redirect out of scope followed. Returns at once: read it with attack_results.",
            object(
                json!({
                    "url": {"type": "string", "description": "Scheme, host and port to connect to, such as https://example.com:8443"},
                    "request": {"type": "string", "description": "The raw HTTP/1.1 request, with § before and after each part that payloads replace, such as GET /item?id=§1§ HTTP/1.1. Content-Length is corrected for you."},
                    "attack": setup_schema(),
                }),
                &["url", "request", "attack"],
            ),
            |run, args| start_attack(run, &parse(args)?),
        )
        .checked(|run, args| parse::<StartAttack>(args)?.plan(run.ctx).map(|_| None)),
        Tool::new(
            "control_attack",
            Effect::Changes,
            "Pause, resume or stop an attack that start_attack started. A stopped attack cannot be resumed; its results stay.",
            object(json!({"attack": attack, "action": {"type": "string", "enum": ["pause", "resume", "stop"]}}), &["attack", "action"]),
            |run, args| control_attack(run.ctx, &parse(args)?),
        )
        .freely(),
        Tool::new(
            "attack_results",
            Effect::Reads,
            "Read the attacks whose windows are open, the user's included. Without attack: list them. With attack: its progress and its results, one per line. With result too: that request or response in full. Request 0 is the unchanged request, to compare the others to.",
            object(
                json!({
                    "attack": attack,
                    "wait_seconds": {"type": "integer", "description": "First wait until the attack ends, at most this long (maximum 60)"},
                    "status": {"type": "integer", "description": "Only results with this status code"},
                    "contains": {"type": "string", "description": "Only results with this text in the payload, the error or a grep or extract column, ignoring case"},
                    "sort": {"type": "string", "enum": ["number", "status", "length", "time"]},
                    "descending": {"type": "boolean"},
                    "limit": {"type": "integer", "description": "At most this many results (default 50, maximum 200)"},
                    "result": {"type": "integer", "description": "The number of one result to read in full"},
                    "part": {"type": "string", "enum": ["request", "response"], "description": "Of that result (default response)"},
                    "offset": {"type": "integer", "description": "How many results to skip, or the byte of the one result to start at"},
                }),
                &[],
            ),
            |run, args| attack_results(run, &parse(args)?),
        ),
    ]
}

/// The setup of an attack, for start_attack and send_to.
pub(super) fn setup_schema() -> Value {
    let rule_values = [&PayloadRules::CASES[..], &PayloadRules::ENCODINGS, &PayloadRules::DECODINGS].concat().join(", ");
    json!({
        "type": "object",
        "description": "Sniper puts one payload set into each position in turn, battering_ram the same payload into all at once. Pitchfork and cluster_bomb take a payload set for each position: pitchfork goes through them together, cluster_bomb tries every combination.",
        "properties": {
            "type": {"type": "string", "enum": AttackType::ordered().map(|t| t.name().to_lowercase()), "description": "Default sniper"},
            "payloads": {
                "type": "array",
                "description": "The payload sets, each with one of list, numbers, brute_force or repeat",
                "items": {
                    "type": "object",
                    "properties": {
                        "list": {"type": "array", "items": {"type": "string"}},
                        "numbers": {
                            "type": "object",
                            "properties": {"from": {"type": "integer"}, "to": {"type": "integer"}, "step": {"type": "integer"}},
                            "required": ["from", "to"],
                            "additionalProperties": false,
                        },
                        "brute_force": {
                            "type": "object",
                            "description": "Every string of these characters",
                            "properties": {"characters": {"type": "string"}, "min": {"type": "integer"}, "max": {"type": "integer"}},
                            "required": ["characters", "min", "max"],
                            "additionalProperties": false,
                        },
                        "repeat": {"type": "integer", "description": "Send the request unchanged this many times"},
                        "rules": {
                            "type": "array",
                            "description": "Applied to each payload in order",
                            "items": {
                                "type": "object",
                                "properties": {
                                    "rule": {"type": "string", "enum": RULES.map(RuleKind::label)},
                                    "value": {"type": "string", "description": format!("The text to add, the hash, such as MD5 or SHA-256, or one of: {rule_values}")},
                                },
                                "required": ["rule", "value"],
                                "additionalProperties": false,
                            },
                        },
                        "url_encode": {"type": "boolean", "description": "URL-encode reserved characters after the rules (default true). Turn it off for JSON, XML and headers."},
                    },
                    "additionalProperties": false,
                },
            },
            "grep": {"type": "array", "items": {"type": "string"}, "description": "Texts to look for in each response, ignoring case; each gets a column that says whether it is there"},
            "grep_regex": {"type": "boolean", "description": "The texts of grep are regular expressions"},
            "extract": {
                "type": "array",
                "description": "Parts to copy out of each response, each into a column: what stands between after and up_to, or the first group of regex",
                "items": {
                    "type": "object",
                    "properties": {"name": {"type": "string"}, "after": {"type": "string"}, "up_to": {"type": "string"}, "regex": {"type": "string"}},
                    "additionalProperties": false,
                },
            },
            "follow_redirects": {"type": "boolean", "description": "Follow redirects within scope (default false)"},
            "concurrency": {"type": "integer", "description": "Requests under way at once, 1 to 50 (default 10)"},
            "delay_ms": {"type": "integer", "description": "Milliseconds each of those waits before its next request (default 0)"},
        },
        "required": ["payloads"],
        "additionalProperties": false,
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Setup {
    #[serde(rename = "type")]
    type_: Option<String>,
    payloads: Vec<Payloads>,
    #[serde(default)]
    grep: Vec<String>,
    #[serde(default)]
    grep_regex: bool,
    #[serde(default)]
    extract: Vec<Extract>,
    #[serde(default)]
    follow_redirects: bool,
    concurrency: Option<i32>,
    delay_ms: Option<i32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Payloads {
    list: Option<Vec<String>>,
    numbers: Option<Numbers>,
    brute_force: Option<BruteForce>,
    repeat: Option<u32>,
    #[serde(default)]
    rules: Vec<Rule>,
    url_encode: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Numbers {
    from: i64,
    to: i64,
    step: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BruteForce {
    characters: String,
    min: u32,
    max: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rule {
    rule: String,
    value: String,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Extract {
    name: String,
    after: String,
    up_to: String,
    regex: String,
}

/// The suite's text has a character for each byte, so a message can hold any.
fn latin(text: &str) -> String {
    Bytes::str(text.as_bytes())
}

/// A marked request as a model writes it, as the suite has it.
pub(super) fn marked(text: &str) -> Result<String, String> {
    let parts: Vec<String> = text.split(MARK).map(latin).collect();
    if parts.len().is_multiple_of(2) {
        return Err("Every § that opens a position needs one that closes it.".into());
    }
    if parts.iter().any(|p| p.contains(MARK)) {
        return Err("The request has a character that holds the byte A7, which marks a position. URL-encode that character.".into());
    }
    Ok(parts.join("§"))
}

/// And back, for the model to read.
fn shown(marked: &str) -> String {
    marked.split(MARK).map(Bytes::utf8).collect::<Vec<_>>().join("§")
}

impl Setup {
    fn attack_type(&self) -> Result<AttackType, String> {
        let name = self.type_.as_deref().unwrap_or("sniper");
        AttackType::value_of(&name.to_uppercase()).ok_or_else(|| format!("{name} is not an attack type."))
    }

    /// The attack as Intruder's panes save it.
    fn config(&self, positions: i32) -> Result<BTreeMap<String, String>, String> {
        if positions == 0 {
            return Err("Put § before and after each part of the request that payloads replace.".into());
        }
        let type_ = self.attack_type()?;
        let sets = type_.set_count(positions);
        if self.payloads.len() as i32 != sets || sets > MAX_SETS {
            return Err(format!("With {positions} positions a {} takes {sets} payload sets, of which there may be {MAX_SETS}; {} were given.", type_.label(), self.payloads.len()));
        }
        let mut config = BTreeMap::from([("attackType".to_string(), type_.name().to_string())]);
        let mut put = |key: String, value: String| {
            config.insert(key, value);
        };
        for (i, set) in self.payloads.iter().enumerate() {
            set.config(&format!("payloads/{i}/"), &mut put)?;
        }
        for x in self.extract.iter().map(|x| &x.regex).chain(self.grep.iter().filter(|_| self.grep_regex)) {
            java_regex(&latin(x), true, false).ok_or_else(|| format!("{x} is not a regular expression."))?;
        }
        if self.extract.iter().any(|x| x.regex.is_empty() && x.after.is_empty()) {
            return Err("Each extract needs after or regex.".into());
        }
        let settings = [
            ("retries", "0".to_string()),
            ("fullPayloads", "true".into()),
            ("follow", if self.follow_redirects { "2" } else { "0" }.into()),
            ("matchNoHeaders", "false".into()),
            ("matchRegex", self.grep_regex.to_string()),
            ("flagMatches", (!self.grep.is_empty()).to_string()),
            ("extract", (!self.extract.is_empty()).to_string()),
            ("extracts", self.extract.len().to_string()),
        ];
        settings.into_iter().for_each(|(key, value)| put(format!("settings/{key}"), value));
        if !self.grep.is_empty() {
            put("settings/grep".into(), self.grep.len().to_string());
        }
        for (i, text) in self.grep.iter().enumerate() {
            put(format!("settings/grep/{i}"), latin(text));
        }
        for (i, x) in self.extract.iter().enumerate() {
            for (key, value) in [("name", &x.name), ("after", &x.after), ("upTo", &x.up_to), ("regex", &x.regex)] {
                put(format!("settings/extracts/{i}/{key}"), latin(value));
            }
        }
        let pool = [
            ("existing", "false".to_string()),
            ("name", POOL.into()),
            ("limit", "true".into()),
            ("concurrent", self.concurrency().to_string()),
            ("delay", (self.delay_ms() > 0).to_string()),
            ("delayMs", self.delay_ms().to_string()),
            ("mode", "fixed".into()),
            ("throttle", "true".into()),
        ];
        pool.into_iter().for_each(|(key, value)| put(format!("pool/{key}"), value));
        Ok(config)
    }

    fn concurrency(&self) -> i32 {
        self.concurrency.unwrap_or(10).clamp(1, MAX_CONCURRENCY)
    }

    fn delay_ms(&self) -> i32 {
        self.delay_ms.unwrap_or(0).clamp(0, MAX_DELAY_MS)
    }

    fn plan(&self, ctx: &SuiteContext, svc: HttpService, marked: String) -> Result<Plan, String> {
        let positions = position_count(&marked);
        let (config, type_) = (self.config(positions)?, self.attack_type()?);
        let saved = Intruder::under(&config, "payloads/");
        let sets: Vec<PayloadSet> = (0..self.payloads.len()).map(|i| payload_set(&saved, i)).collect();
        let sizes: Vec<i32> = sets.iter().map(PayloadSet::count).collect();
        let requests = type_.request_count(positions, &sizes) + 1; // the unchanged request
        if requests > MAX_REQUESTS || sizes.iter().any(|&n| i64::from(n) > MAX_REQUESTS) {
            return Err(format!("An attack may have {MAX_REQUESTS} requests, and a payload set as many payloads. This one has {requests} requests, from sets of {sizes:?}."));
        }
        let payloads: Vec<Vec<String>> = sets.iter().map(|s| s.payloads("")).collect();
        let errors = Intruder::attack_errors(positions, &payloads, false, svc.host());
        if !errors.is_empty() {
            return Err(errors.join(" "));
        }
        let mut panel = OptionsPanel::new();
        options_config(&mut panel, &mut Config::In(&Intruder::under(&config, "settings/")));
        let pool = ResourcePool::new(POOL);
        pool.set_concurrent(self.concurrency());
        pool.set_delay_on(self.delay_ms() > 0);
        pool.set_delay_ms(self.delay_ms());
        pool.set_throttle_on(true);
        Ok(Plan {
            svc,
            marked,
            update_host: false,
            type_,
            positions,
            payloads,
            grep: panel.response_grep(),
            options: Options { in_scope_only: true, ..panel.engine_options() },
            follow: panel.follow_redirects(),
            http2: panel.prefers_http2(Some(ctx.settings())),
            pool: Arc::new(pool),
            config,
        })
    }

    /// In a new tab of Intruder, for the user to start. A request that was `recorded` has no marks, whatever its bytes are.
    pub(super) fn open(&self, ctx: &SuiteContext, svc: &HttpService, request: &HttpMessage, recorded: bool, caption: Option<&str>) -> Result<String, String> {
        let mut marked = Bytes::str(request.raw());
        if recorded || position_count(&marked) == 0 {
            marked = auto_place(&marked, false);
        }
        let positions = position_count(&marked);
        let config = Intruder::config_cell(&self.config(positions)?);
        live(ctx)?.open([caption.unwrap_or_default().to_string(), svc.url(), marked, "false".into(), config]);
        Ok(format!("Opened in intruder, with {positions} positions. Nothing is sent until the user starts the attack."))
    }
}

impl Payloads {
    fn config(&self, prefix: &str, put: &mut impl FnMut(String, String)) -> Result<(), String> {
        let mut set = |key: &str, value: String| put(format!("{prefix}{key}"), value);
        match (&self.list, &self.numbers, &self.brute_force, self.repeat) {
            (Some(list), None, None, None) => {
                set("type", LIST.to_string());
                set("list", list.len().to_string());
                for (i, item) in list.iter().enumerate() {
                    set(&format!("list/{i}"), latin(item));
                }
            }
            (None, Some(n), None, None) => {
                set("type", NUMBERS.to_string());
                for (key, value) in [("from", n.from), ("to", n.to), ("step", n.step.unwrap_or(1))] {
                    set(&format!("numbers/{key}"), value.to_string());
                }
            }
            (None, None, Some(b), None) => {
                set("type", BRUTE_FORCE.to_string());
                set("brute/charset", latin(&b.characters));
                set("brute/min", b.min.to_string());
                set("brute/max", b.max.to_string());
            }
            (None, None, None, Some(n)) => {
                set("type", NULL.to_string());
                set("null/count", n.to_string());
            }
            _ => return Err("Give each payload set one of list, numbers, brute_force or repeat.".into()),
        }
        set("rule", self.rules.len().to_string());
        for (i, r) in self.rules.iter().enumerate() {
            let known = match RULES.into_iter().find(|k| k.label() == r.rule) {
                Some(RuleKind::Prefix | RuleKind::Suffix) => true,
                Some(RuleKind::Case) => PayloadRules::CASES.contains(&r.value.as_str()),
                Some(RuleKind::Encode) => PayloadRules::ENCODINGS.contains(&r.value.as_str()),
                Some(RuleKind::Decode) => PayloadRules::DECODINGS.contains(&r.value.as_str()),
                Some(RuleKind::Hash) => PayloadRules::hashes().contains(&r.value),
                _ => false,
            };
            if !known {
                return Err(format!("There is no rule {} with the value {}.", r.rule, r.value));
            }
            set(&format!("rule/{i}/kind"), r.rule.clone());
            set(&format!("rule/{i}/a"), latin(&r.value));
        }
        set("encode", self.url_encode.unwrap_or(true).to_string());
        // White space too, which would end the request's target or its line.
        set("encode/chars", format!("{} \r\n", PayloadProcessor::DEFAULT_URL_CHARS));
        Ok(())
    }
}

fn payload_set(config: &BTreeMap<String, String>, index: usize) -> PayloadSet {
    let mut set = PayloadSet::new();
    payload_set_config(&mut set, &mut Config::In(config), &format!("{index}/"));
    set
}

fn live(ctx: &SuiteContext) -> Result<Arc<dyn LiveIntruder>, String> {
    ctx.tools().iter().find_map(|t| t.live_intruder()).ok_or_else(|| "Intruder is not open.".into())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StartAttack {
    url: String,
    request: String,
    attack: Setup,
}

impl StartAttack {
    fn plan(&self, ctx: &SuiteContext) -> Result<Plan, String> {
        let (svc, request) = written(&self.url, &Bytes::bytes(&marked(&self.request)?))?;
        let marked = Bytes::str(request.raw());
        let mut unchanged = base(&marked);
        fix_content_length(&mut unchanged);
        check_request(ctx, &svc, &unchanged)?;
        self.attack.plan(ctx, svc, marked)
    }
}

fn start_attack(run: &Run, a: &StartAttack) -> Result<String, String> {
    let (live, plan) = (live(run.ctx)?, a.plan(run.ctx)?);
    if plan.http2 {
        // Asked here, where Stop is still heard: Intruder would ask before it opens the attack, and the answer is kept.
        NetworkConfig::speaks_http2(&plan.svc);
    }
    if (run.stopped)() {
        return Err(STOPPED.into());
    }
    let went = LogEntry::link(plan.svc.clone(), base(&plan.marked));
    let attack = live.start(plan).ok_or("The attack's window could not be opened.")?;
    let total = attack.progress().total;
    run.visited(&went, How::Attacked, total as u64, Vec::new());
    Ok(format!("Attack {} has started, with {total} requests.", attack.number))
}

/// The request without its marks.
pub(super) fn base(marked: &str) -> HttpMessage {
    HttpMessage::new(Bytes::bytes(&strip_markers(marked)))
}

fn visible(ctx: &SuiteContext, svc: &HttpService, marked: &str) -> bool {
    ctx.scope().is_in_scope(svc, base(marked).path().as_str())
}

fn attack(ctx: &SuiteContext, number: i32) -> Result<Arc<Attack>, String> {
    let found = attacks().into_iter().find(|a| a.number == number && visible(ctx, &a.svc, &a.marked));
    found.ok_or_else(|| format!("No attack {number} has its window open and its target in scope."))
}

fn state(a: &Attack, p: &Progress) -> String {
    let phase = match p.phase {
        Phase::Running => "running",
        Phase::Paused if p.held => "paused by the user",
        Phase::Paused => "paused",
        Phase::Stopped => "stopped",
        Phase::Finished => "finished",
    };
    let of = if a.in_scope_only { "" } else { ", started by the user" };
    format!("Attack {} of {}, {}{of}: {phase}, {} of {} requests done.", a.number, a.svc.url(), a.type_.label(), p.results.len(), p.total)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ControlAttack {
    attack: i32,
    action: String,
}

fn control_attack(ctx: &SuiteContext, a: &ControlAttack) -> Result<String, String> {
    let attack = attack(ctx, a.attack)?;
    if !attack.in_scope_only {
        return Err("The user started that attack, and only they control it.".into());
    }
    match a.action.as_str() {
        "pause" => _ = attack.set_paused(true, false),
        "resume" if !attack.set_paused(false, false) => return Err("The user paused the attack. Ask them to resume it.".into()),
        "resume" => {}
        "stop" => attack.stop(),
        other => return Err(format!("{other} is neither pause, resume nor stop.")),
    }
    Ok(state(&attack, &attack.progress()))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AttackResults {
    attack: Option<i32>,
    #[serde(default)]
    wait_seconds: u64,
    status: Option<i32>,
    contains: Option<String>,
    sort: Option<String>,
    #[serde(default)]
    descending: bool,
    limit: Option<usize>,
    result: Option<i32>,
    part: Option<String>,
    #[serde(default)]
    offset: usize,
}

fn attack_results(run: &Run, a: &AttackResults) -> Result<String, String> {
    let ctx = run.ctx;
    if ctx.scope().is_empty() {
        return Err(NO_SCOPE.into());
    }
    let Some(number) = a.attack else {
        let list: Vec<String> = attacks().iter().filter(|a| visible(ctx, &a.svc, &a.marked)).map(|a| state(a, &a.progress())).collect();
        return Ok(if list.is_empty() { "No attack on a target in scope has its window open.".into() } else { list.join("\n") });
    };
    let attack = attack(ctx, number)?;
    let until = Instant::now() + Duration::from_secs(a.wait_seconds.min(MAX_WAIT_SECONDS));
    while attack.progress().phase == Phase::Running && Instant::now() < until && !(run.stopped)() {
        thread::sleep(POLL);
    }
    let progress = attack.progress();
    // The user's attacks are not held to the scope.
    let seen = |r: &&AttackResult| attack.in_scope_only || r.request.as_ref().is_some_and(|q| ctx.scope().is_in_scope(&attack.svc, q.path().as_str()));
    if let Some(n) = a.result {
        let r = progress.results.iter().find(|r| r.number == n).filter(seen).ok_or_else(|| format!("There is no result {n} in scope yet."))?;
        let message = match a.part.as_deref() {
            Some("request") => r.request.clone(),
            None | Some("response") => r.response.clone(),
            Some(part) => return Err(format!("{part} is neither request nor response.")),
        };
        let error = r.error.clone();
        drop(progress);
        return message.map(|m| page(m, a.offset, "attack_results")).ok_or_else(|| error.unwrap_or_else(|| "The attack did not keep it.".into()));
    }
    let mut out = state(&attack, &progress);
    let _ = write!(out, "\nnumber | payload | status | length | ms");
    for c in &attack.columns {
        let _ = write!(out, " | {:?}", as_typed(c));
    }
    out.push_str(" | error\n");
    let key: fn(&AttackResult) -> i64 = match a.sort.as_deref() {
        None | Some("number") => |r| r.number.into(),
        Some("status") => |r| r.status.into(),
        Some("length") => |r| r.length.into(),
        Some("time") => |r| r.millis,
        Some(other) => return Err(format!("Results are not sorted by {other}.")),
    };
    let text = a.contains.as_ref().map(|t| t.to_lowercase());
    let wanted = |r: &&AttackResult| a.status.is_none_or(|s| r.status == s) && seen(r) && text.as_ref().is_none_or(|t| searched(r).to_lowercase().contains(t));
    let mut found: Vec<&AttackResult> = progress.results.iter().filter(wanted).collect();
    found.sort_by_key(|r| key(r));
    if a.descending {
        found.reverse();
    }
    let matching = found.len();
    let mut shown = 0;
    for r in found.into_iter().skip(a.offset).take(a.limit.unwrap_or(50).min(MAX_ROWS)) {
        shown += 1;
        out.push_str(&row(r));
        out.push('\n');
    }
    let next = a.offset.saturating_add(shown);
    if next < matching {
        let _ = writeln!(out, "[{shown} of {matching} results; continue with offset {next}]");
    }
    Ok(out)
}

fn cell(value: &CellValue) -> String {
    match value {
        CellValue::Null => String::new(),
        CellValue::Int(n) => n.to_string(),
        CellValue::Long(n) => n.to_string(),
        CellValue::Bool(on) => on.to_string(),
        CellValue::Str(s) => format!("{:?}", as_typed(s)),
    }
}

fn searched(r: &AttackResult) -> String {
    let columns: Vec<String> = r.extra.iter().map(cell).collect();
    format!("{}\n{}\n{}", as_typed(r.payload.as_deref().unwrap_or_default()), r.error.as_deref().unwrap_or_default(), columns.join("\n"))
}

fn row(r: &AttackResult) -> String {
    let payload = truncate(&as_typed(r.payload.as_deref().unwrap_or_default()), 200);
    let mut row = format!("{} | {payload:?} | {} | {} | {}", r.number, r.status, r.length, r.millis);
    for value in &r.extra {
        let _ = write!(row, " | {}", cell(value));
    }
    let _ = write!(row, " | {}", r.error.as_deref().unwrap_or_default());
    row
}

/// Writes a line for each tab with a target in scope; gives how many others there are.
pub(super) fn list(ctx: &SuiteContext, out: &mut String) -> usize {
    let Ok(live) = live(ctx) else { return 0 };
    let mut hidden = 0;
    for (id, row) in live.tabs() {
        let (svc, marked) = (target_service(&row[Intruder::S_TARGET]), &row[Intruder::S_MARKED]);
        if !visible(ctx, &svc, marked) {
            hidden += 1;
            continue;
        }
        let request = base(marked);
        let _ = writeln!(out, "intruder {id} {:?} {} {}{}: {} positions", row[Intruder::S_TITLE], request.method(), svc.url(), request.path(), position_count(marked));
    }
    hidden
}

/// One of Intruder's tabs for get_tab.
pub(super) fn describe(ctx: &SuiteContext, id: u64, offset: usize) -> Result<String, String> {
    if ctx.scope().is_empty() {
        return Err(NO_SCOPE.into());
    }
    let tab = live(ctx)?.tabs().into_iter().find(|(i, row)| *i == id && visible(ctx, &target_service(&row[Intruder::S_TARGET]), &row[Intruder::S_MARKED]));
    let (_, row) = tab.ok_or_else(|| format!("No Intruder tab {id} has a target in scope."))?;
    let marked = &row[Intruder::S_MARKED];
    let mut out = String::new();
    if offset == 0 {
        let config = Intruder::saved_config(&row).unwrap_or_default();
        let type_ = config.get("attackType").and_then(|t| AttackType::value_of(t)).unwrap_or_default();
        let _ = writeln!(out, "{:?}, target {}, {}", row[Intruder::S_TITLE], row[Intruder::S_TARGET], type_.label());
        let payloads = Intruder::under(&config, "payloads/");
        for i in 0..type_.set_count(position_count(marked)).min(MAX_SETS) as usize {
            describe_set(&payloads, i, marked, &mut out);
        }
        let mut panel = OptionsPanel::new();
        options_config(&mut panel, &mut Config::In(&Intruder::under(&config, "settings/")));
        if panel.flag_matches {
            let _ = writeln!(out, "grep: {:?}", panel.grep_list.iter().map(|text| as_typed(text)).collect::<Vec<_>>());
        }
        for x in panel.extracts.iter().filter(|_| panel.extract_on) {
            let _ = writeln!(out, "extract {:?}: {}", as_typed(&x.name), as_typed(&describe_extract(x)));
        }
        let _ = writeln!(out, "follow redirects: {}\n", panel.engine_options().redirects);
    }
    Ok(out + &page_of(shown(marked).as_bytes(), offset, "get_tab"))
}

/// What the user typed is text already; what the agent set has a character for each byte.
fn as_typed(s: &str) -> String {
    let bytes: Result<Vec<u8>, _> = s.chars().map(u8::try_from).collect();
    bytes.ok().and_then(|b| String::from_utf8(b).ok()).unwrap_or_else(|| s.into())
}

fn describe_set(config: &BTreeMap<String, String>, index: usize, marked: &str, out: &mut String) {
    const SAMPLES: usize = 10;
    let mut set = payload_set(config, index);
    set.set_base(original_values(marked));
    let _ = write!(out, "payload set {}:{}", index + 1, set.labels()[set.selected]);
    // The file is the user's own, named by a project that may not be.
    if set.selected != RUNTIME_FILE {
        let _ = write!(out, ", {} payloads", set.count());
    }
    if set.selected == LIST {
        let samples: Vec<String> = (0..SAMPLES).map_while(|n| config.get(&format!("{index}/list/{n}")).map(|text| as_typed(text))).collect();
        let _ = write!(out, ", the first {samples:?}");
    }
    for r in set.processor.rules.iter().filter(|r| r.enabled) {
        let _ = write!(out, "; {}", as_typed(&r.describe()));
    }
    out.push('\n');
}

#[cfg(test)]
mod tests {
    use super::as_typed;

    #[test]
    fn text_reads_the_same_whoever_set_it() {
        for text in ["plain", "não", "日本", "é", "£5"] {
            let by_the_agent: String = text.bytes().map(char::from).collect();
            assert_eq!((as_typed(text).as_str(), as_typed(&by_the_agent).as_str()), (text, text));
        }
    }
}
