//! The suite as a whole: its state, the scope, the settings a model may change, and the project file.

use std::fmt::Write as _;
use std::ops::RangeInclusive;

use serde::Deserialize;
use serde_json::{Value, json};

use super::proxy::interception;
use super::{Effect, Run, Tool, object, parse, proxy, rule_text, target, traffic, web_sockets};
use crate::core::{HttpService, ProjectOptions, ScopeRule, SuiteContext};
use crate::intruder::IntruderSettings;
use crate::proxy::{ProxyServer, ProxyTool};
use crate::repeater::RepeaterSettingsPanel as Repeater;
use crate::ui::{AlertsPanel, ProjectSizeDialog, StateIO, file_name};

const ALERTS: usize = 20;
/// Names under a country's domain that its registry gives out, as `co` in `co.uk`.
const REGISTRIES: [&str; 13] = ["ac", "co", "com", "edu", "go", "gob", "gov", "mil", "ne", "net", "or", "org", "sch"];

pub(super) fn tools() -> Vec<Tool> {
    vec![
        Tool::new(
            "suite_status",
            Effect::Reads,
            "What is open and running: the project, the proxy, interception and how many messages it holds, the open WebSockets, the latest alerts, and the settings set_setting can change (get_proxy lists those of the proxy).",
            object(json!({}), &[]),
            |run, _| Ok(status(run)),
        ),
        Tool::new(
            "edit_scope",
            Effect::Grants,
            "Add or remove a rule of Target scope. A rule is a URL prefix: https://example.com covers that host, https://example.com/app only the paths that start like that. The user is asked each time, so propose only what belongs to the test, and an exclude rule for what must not be touched.",
            object(
                json!({
                    "action": {"type": "string", "enum": ["add", "remove"]},
                    "list": {"type": "string", "enum": ["include", "exclude"]},
                    "prefix": {"type": "string", "description": "Scheme, host, and where needed a port and path"},
                    "subdomains": {"type": "boolean", "description": "Cover the subdomains of the host as well (default false)"},
                }),
                &["action", "list", "prefix"],
            ),
            |run, args| edit_scope(run.ctx, &parse(args)?),
        ),
        Tool::new(
            "set_setting",
            Effect::Changes,
            "Change one setting of the suite. suite_status and get_proxy list those that can be changed, with their values; all others are the user's alone.",
            object(json!({"key": {"type": "string"}, "value": {"type": "string", "description": "true, false, a number or one of the words listed for it"}}), &["key", "value"]),
            |run, args| set_setting(run.ctx, &parse(args)?),
        ),
        Tool::new("save_project", Effect::Changes, "Save the open project to its file.", object(json!({}), &[]), |run, _| save_project(run.ctx)).freely(),
    ]
}

fn status(run: &Run) -> String {
    let ctx = run.ctx;
    let mut out = String::new();
    let file = ctx.project_file();
    let _ = match &file {
        Some(f) => writeln!(out, "Project: {}, {} on disk", file_name(f), ProjectSizeDialog::human(f.metadata().map_or(0, |m| m.len() as i64))),
        None => writeln!(out, "Project: temporary, not saved to a file"),
    };
    let _ = match traffic::in_scope(run) {
        Ok(entries) => writeln!(out, "Requests recorded in scope: {}", entries.count()),
        Err(why) => writeln!(out, "{why}"),
    };
    let _ = match proxy(ctx) {
        Ok(server) => writeln!(out, "Proxy: {}\n{}", ProxyServer::summary(&server.listeners()), interception(ctx, &server)),
        Err(why) => writeln!(out, "{why}"),
    };
    for c in web_sockets::open(ctx) {
        let _ = writeln!(out, "Open WebSocket: connection {} to {}{}", c.id, c.service.as_ref().map(HttpService::url).unwrap_or_default(), c.path);
    }
    let alerts = ctx.alerts();
    out.push_str("\nLatest alerts, newest first:\n");
    for r in 0..alerts.len().min(ALERTS) {
        let [time, tool, message] = [0, 1, 2].map(|c| AlertsPanel::value_at(&alerts, r, c));
        let _ = writeln!(out, "{time} {tool}: {}", guarded(ctx, &message));
    }
    let _ = write!(out, "\nSettings:\n{}", settings_text(ctx, false));
    out
}

/// An alert without the names of hosts that are not in scope and of places on this computer.
/// ponytail: told by the dots and slashes in a word, so a host of one bare word stays in; alerts that name their host apart if that matters.
fn guarded(ctx: &SuiteContext, message: &str) -> String {
    let word = |w: &str| {
        let name = w.trim_matches(|c: char| c.is_ascii_punctuation() && !"/\\[]".contains(c));
        let known = || {
            let urls = if name.contains("://") { vec![name.to_string()] } else { ["https", "http"].map(|s| format!("{s}://{name}")).to_vec() };
            urls.iter().filter_map(|url| target(url)).any(|(service, path)| ctx.scope().is_in_scope(&service, path.as_str()))
        };
        if name.contains(['.', '/', '\\']) && !known() { w.replace(name, "[hidden]") } else { w.to_string() }
    };
    message.split_whitespace().map(word).collect::<Vec<_>>().join(" ")
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Change {
    Add,
    Remove,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum List {
    Include,
    Exclude,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EditScope {
    action: Change,
    list: List,
    prefix: String,
    #[serde(default)]
    subdomains: bool,
}

fn edit_scope(ctx: &SuiteContext, a: &EditScope) -> Result<String, String> {
    let rule = scope_rule(&a.prefix, a.subdomains)?;
    let name = if matches!(a.list, List::Include) { "include" } else { "exclude" };
    let text = rule_text(&rule);
    {
        let mut rules = if matches!(a.list, List::Include) { ctx.scope().include_mut() } else { ctx.scope().exclude_mut() };
        let at = rules.iter().position(|r| r.prefix == rule.prefix);
        match (&a.action, at) {
            (Change::Add, Some(i)) => rules[i] = rule,
            (Change::Add, None) => rules.push(rule),
            (Change::Remove, Some(i)) => drop(rules.remove(i)),
            (Change::Remove, None) => return Err(format!("There is no {name} rule for {}; site_map lists the rules.", rule.describe())),
        }
    }
    ctx.scope_changed();
    Ok(if a.action == Change::Add { format!("Target scope now has the rule: {name} {text}") } else { format!("Removed from Target scope: {name} {text}") })
}

/// The rule for a prefix, if it names one site: the user is to see at a glance what they agree to.
fn scope_rule(prefix: &str, subdomains: bool) -> Result<ScopeRule, String> {
    let refused = || format!("{prefix} does not name a site. Give one URL such as https://example.com, without a wildcard or a user name.");
    let rule = ScopeRule::prefix(prefix, subdomains).ok_or_else(refused)?;
    let service =
        rule.prefix.as_deref().filter(|p| !prefix.contains('@') && (p.starts_with("https://") || p.starts_with("http://"))).and_then(HttpService::parse).ok_or_else(refused)?;
    let host = service.host().trim_matches('.');
    if !host.contains(|c: char| c.is_ascii_alphanumeric()) || !host.chars().all(|c| c.is_ascii_alphanumeric() || "-_.:[]".contains(c)) {
        return Err(refused());
    }
    let registry = match host.split('.').collect::<Vec<_>>()[..] {
        [_] => true,
        [name, country] => country.len() == 2 && REGISTRIES.contains(&name),
        _ => false,
    };
    if subdomains && registry {
        return Err(format!("The subdomains of {host} belong to many owners. Add the sites under test one by one."));
    }
    Ok(rule)
}

enum Values {
    Switch,
    Number(RangeInclusive<i32>),
    OneOf(&'static [&'static str]),
}

struct Setting {
    key: String,
    default: String,
    values: Values,
    about: &'static str,
}

/// The proxy's options that take a protection off the pages of every site the browser visits, in scope or not.
const UNGUARD: [&str; 5] = ["stripSecurityHeaders", "removeSecure", "httpsToHttp", "removeAllJs", "removeJsValidation"];

/// The settings a model may change. Credentials, where traffic goes, files, and what keeps the user safe are not among them.
fn settings() -> Vec<Setting> {
    let setting = |key: &str, default: &str, values: Values, about: &'static str| Setting { key: key.into(), default: default.into(), values, about };
    let switch = |key: &str, on: bool, about: &'static str| setting(key, if on { "true" } else { "false" }, Values::Switch, about);
    let seconds = |key: &str, default: &str, about: &'static str| setting(key, default, Values::Number(0..=86_400), about);
    let mut all: Vec<Setting> =
        ProxyTool::OPTIONS.iter().filter(|o| !UNGUARD.contains(&o.key)).map(|o| switch(&format!("{}{}", ProxyTool::OPTION_PREFIX, o.key), o.default, o.label)).collect();
    all.push(switch(ProjectOptions::LOG_OUT_OF_SCOPE, true, "Record traffic that is not in scope"));
    all.push(switch("http.http2", true, "Use HTTP/2 if the server supports it"));
    all.push(switch("http.keepAlive", false, "Use keep-alive for HTTP/1 if the server supports it"));
    all.push(switch("http.unpackGzip", true, "Unpack gzip / deflate in responses"));
    all.push(seconds("timeout.connect", "120", "Seconds to wait for a connection, 0 for ever"));
    all.push(seconds("timeout.read", "120", "Seconds to wait for a response, 0 for ever"));
    all.push(setting(ProjectOptions::BODY_CAP_KB, "0", Values::Number(0..=2_000_000), "KB of each body a saved project keeps, 0 for all of it"));
    all.extend(Repeater::CHECKS.map(|(key, about)| switch(key, Repeater::default_of(key) == "true", about)));
    // Not "always", which follows a redirect out of scope.
    all.push(setting(Repeater::FOLLOW, Repeater::default_of(Repeater::FOLLOW), Values::OneOf(&["never", "onsite", "inscope"]), "Redirects Repeater follows"));
    all.push(seconds(Repeater::STREAM_TIMEOUT, Repeater::default_of(Repeater::STREAM_TIMEOUT), "Seconds Repeater reads a stream for, 0 for ever"));
    all.push(setting(IntruderSettings::AUTO_PLACE, "replace", Values::OneOf(&["replace", "append"]), "What Intruder's Auto does to a parameter's value"));
    all.push(setting(IntruderSettings::NEW_TAB, "default", Values::OneOf(&["default", "first", "last"]), "What a new Intruder tab starts with"));
    all
}

/// The settings of the proxy, or the others, one per line with their values.
pub(super) fn settings_text(ctx: &SuiteContext, of_proxy: bool) -> String {
    let mut out = String::new();
    for s in settings().iter().filter(|s| s.key.starts_with("proxy.") == of_proxy) {
        let _ = write!(out, "{} = {} ({}", s.key, ctx.settings().get(&s.key, &s.default), s.about.trim_end_matches(':'));
        if let Values::OneOf(words) = s.values {
            let _ = write!(out, ": {}", words.join(", "));
        }
        out.push_str(")\n");
    }
    out
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SetSetting {
    key: String,
    value: Value,
}

fn set_setting(ctx: &SuiteContext, a: &SetSetting) -> Result<String, String> {
    let Some(s) = settings().into_iter().find(|s| s.key == a.key) else {
        return Err(format!("{} is not a setting you can change. suite_status and get_proxy list those that are; ask the user for any other.", a.key));
    };
    let value = a.value.as_str().map_or_else(|| a.value.to_string(), |v| v.trim().to_string());
    let (fits, wanted) = match &s.values {
        Values::Switch => (value == "true" || value == "false", "true or false".to_string()),
        Values::Number(range) => (value.parse().is_ok_and(|n| range.contains(&n)), format!("a number from {} to {}", range.start(), range.end())),
        Values::OneOf(words) => (words.contains(&value.as_str()), words.join(" or ")),
    };
    if !fits {
        return Err(format!("{} takes {wanted}.", s.key));
    }
    let before = ctx.settings().get(&s.key, &s.default);
    ctx.settings().set(&s.key, &value);
    Ok(format!("{} is now {value}; it was {before}.", s.key))
}

fn save_project(ctx: &SuiteContext) -> Result<String, String> {
    let Some(file) = ctx.project_file() else {
        return Err("This project is temporary. Ask the user to save it to a file with RustSuite > Save state.".into());
    };
    let name = file_name(&file);
    match StateIO::save_project(ctx) {
        Ok(true) => {
            ctx.alert("suite", &format!("state saved to {name}"));
            Ok(format!("Saved {name}."))
        }
        Ok(false) => Ok(format!("{name} is up to date.")),
        Err(e) => Err(format!("{name} could not be saved: {e}")),
    }
}
