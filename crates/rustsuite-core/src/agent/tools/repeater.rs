//! The tabs open in Repeater and Intruder, and the sends of a Repeater tab.

use std::fmt::Write as _;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use serde::Deserialize;
use serde_json::json;

use super::traffic::{page, service, written};
use super::{AMBIGUOUS, Effect, How, NO_SCOPE, OUT_OF_SCOPE, Run, Tool, check_scope, intruder, object, parse};
use crate::agent::turn::STOPPED;
use crate::core::{HttpMessage, HttpService, LogEntry, SuiteContext};
use crate::repeater::{LiveRepeater, RepeaterTab, RepeaterTool, SendRefused, Snapshot, TabEdit};

const MAX_SENDS: usize = 50;
pub(super) const POLL: Duration = Duration::from_millis(50);

pub(super) fn tools() -> Vec<Tool> {
    let tab = json!({"type": "integer", "description": "A Repeater tab's number, from list_tabs"});
    vec![
        Tool::new(
            "list_tabs",
            Effect::Reads,
            "List the tabs open in Repeater and Intruder whose target is in scope: tool, tab number, title, target and request, and how a Repeater tab's last send went.",
            object(json!({}), &[]),
            |run, _| list_tabs(run.ctx),
        ),
        Tool::new(
            "get_tab",
            Effect::Reads,
            "Read one tab. Of a Repeater tab: its notes and past sends, then its request or response as it stands, or those of one past send. Of an Intruder tab: its attack type, payloads and settings, then the request with § around each payload position. Long texts come in pages: pass the offset the previous page ended at.",
            object(
                json!({
                    "tool": {"type": "string", "enum": ["repeater", "intruder"]},
                    "tab": {"type": "integer", "description": "The tab's number, from list_tabs"},
                    "part": {"type": "string", "enum": ["request", "response"], "description": "Default request"},
                    "send": {"type": "integer", "description": "The number of a past send of a Repeater tab"},
                    "offset": {"type": "integer", "description": "Byte to start at (default 0)"},
                }),
                &["tool", "tab"],
            ),
            |run, args| get_tab(run.ctx, &parse(args)?),
        ),
        Tool::new(
            "edit_tab",
            Effect::Changes,
            "Change a Repeater tab, of yours or of the user, or close it; what you leave out stays. The user sees it change and can undo a new request. Sends nothing: follow it with repeater_send.",
            object(
                json!({
                    "tab": tab,
                    "url": {"type": "string", "description": "A new target: scheme, host and port, such as https://example.com:8443"},
                    "request": {"type": "string", "description": "A new raw HTTP/1.1 request, whole. Content-Length is corrected for you."},
                    "title": {"type": "string"},
                    "notes": {"type": "string", "description": "Text to add below the tab's notes"},
                    "close": {"type": "boolean"},
                }),
                &["tab"],
            ),
            |run, args| edit_tab(run.ctx, &parse(args)?),
        )
        .checked(|run, args| meant(run.ctx, parse::<EditTab>(args)?.tab, false)),
        Tool::new(
            "repeater_send",
            Effect::Sends,
            "Send a Repeater tab's request as it stands and read the response, which the user sees in the tab too. Follows redirects only when the tab does, and only within scope.",
            object(json!({"tab": tab}), &["tab"]),
            |run, args| send(run, &parse(args)?),
        )
        .checked(|run, args| meant(run.ctx, parse::<Send>(args)?.tab, true)),
    ]
}

fn open(ctx: &SuiteContext) -> Option<Arc<dyn LiveRepeater>> {
    ctx.tools().iter().find_map(|t| t.live_repeater())
}

fn live(ctx: &SuiteContext) -> Result<Arc<dyn LiveRepeater>, String> {
    open(ctx).ok_or_else(|| "Repeater is not open.".into())
}

/// The tab opened last.
pub(super) fn newest_tab(ctx: &SuiteContext) -> Option<u64> {
    open(ctx)?.model().request_tabs().last().map(RepeaterTab::id)
}

fn in_scope(ctx: &SuiteContext, service: &HttpService, request: &HttpMessage) -> bool {
    ctx.scope().is_in_scope(service, request.path().as_str())
}

fn sent_in_scope(ctx: &SuiteContext, s: &Snapshot) -> bool {
    in_scope(ctx, &s.svc, &HttpMessage::new(s.request.clone()))
}

fn gone(id: u64) -> String {
    format!("No Repeater tab {id} has a target in scope.")
}

/// The tab, if it is one the model may see, and its request.
fn tab<'a>(ctx: &SuiteContext, model: &'a RepeaterTool, id: u64) -> Result<(&'a RepeaterTab, HttpMessage), String> {
    if ctx.scope().is_empty() {
        return Err(NO_SCOPE.into());
    }
    let tab = model.request_tabs().iter().find(|t| t.id() == id).ok_or_else(|| gone(id))?;
    let request = HttpMessage::new(tab.request.clone());
    if in_scope(ctx, &tab.service(), &request) { Ok((tab, request)) } else { Err(gone(id)) }
}

fn list_tabs(ctx: &SuiteContext) -> Result<String, String> {
    if ctx.scope().is_empty() {
        return Err(NO_SCOPE.into());
    }
    let mut out = String::new();
    let mut hidden = 0;
    if let Some(live) = open(ctx) {
        let model = live.model();
        for t in model.request_tabs() {
            let request = HttpMessage::new(t.request.clone());
            if !in_scope(ctx, &t.service(), &request) {
                hidden += 1;
                continue;
            }
            let _ = write!(out, "repeater {} {:?} {} {}{}: {}", t.id(), t.title, request.method(), t.service().url(), request.path(), t.status());
            if !t.response().raw().is_empty() {
                let _ = write!(out, ", {}", t.response().status_code());
            }
            out.push('\n');
        }
    }
    hidden += intruder::list(ctx, &mut out);
    if hidden > 0 {
        let _ = writeln!(out, "[{hidden} more without a target in scope]");
    }
    Ok(if out.is_empty() { "No tab is open.".into() } else { out })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GetTab {
    tool: String,
    tab: u64,
    part: Option<String>,
    send: Option<usize>,
    #[serde(default)]
    offset: usize,
}

fn get_tab(ctx: &SuiteContext, a: &GetTab) -> Result<String, String> {
    if a.tool == "intruder" {
        return intruder::describe(ctx, a.tab, a.offset);
    }
    let live = live(ctx)?;
    let mut out = String::new();
    let (request, response) = {
        let model = live.model();
        let (t, request) = tab(ctx, &model, a.tab)?;
        if let Some(n) = a.send {
            let sent =
                n.checked_sub(1).and_then(|i| t.history().get(i)).filter(|s| sent_in_scope(ctx, s)).ok_or_else(|| format!("No send {n} of this tab went to a target in scope."))?;
            (HttpMessage::new(sent.request.clone()), sent.response.clone())
        } else {
            if a.offset == 0 {
                let _ = writeln!(out, "{:?}, {}: {}", t.title, t.target_label(), t.status());
                for (i, s) in t.history().iter().enumerate().rev().take(MAX_SENDS).filter(|(_, s)| sent_in_scope(ctx, s)) {
                    let _ = writeln!(out, "send {}: {} {} {}", i + 1, HttpMessage::new(s.request.clone()).start_line(), s.status, s.size);
                }
                if !t.notes.is_empty() {
                    let _ = writeln!(out, "notes: {}", t.notes);
                }
                out.push('\n');
            }
            // The response on show may answer a send from before the tab's target changed.
            let answered = usize::try_from(t.history_pos()).ok().and_then(|i| t.history().get(i));
            (request, answered.is_none_or(|s| sent_in_scope(ctx, s)).then(|| t.response().clone()))
        }
    };
    let message = match a.part.as_deref() {
        None | Some("request") => request,
        Some("response") => response.filter(|r| !r.raw().is_empty()).ok_or("There is no response.")?,
        Some(part) => return Err(format!("{part} is neither request nor response.")),
    };
    Ok(out + &page(message, a.offset, "get_tab"))
}

/// The tab of that number as the user knows it, and with `whole` what it would send.
fn meant(ctx: &SuiteContext, id: u64, whole: bool) -> Result<Option<String>, String> {
    let live = live(ctx)?;
    let model = live.model();
    let (t, request) = tab(ctx, &model, id)?;
    let title = format!("{:?}, {}", t.title, t.target_label());
    Ok(Some(if whole { format!("{title}\n\n{}", String::from_utf8_lossy(request.raw())) } else { title }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EditTab {
    tab: u64,
    url: Option<String>,
    request: Option<String>,
    title: Option<String>,
    notes: Option<String>,
    #[serde(default)]
    close: bool,
}

fn edit_tab(ctx: &SuiteContext, a: &EditTab) -> Result<String, String> {
    let live = live(ctx)?;
    let (target, current) = {
        let model = live.model();
        let (t, request) = tab(ctx, &model, a.tab)?;
        (t.service(), request)
    };
    let target = a.url.as_deref().map_or(Ok(target), service)?;
    let request = a.request.as_ref().map(|r| written(&target.url(), r.as_bytes())).transpose()?.map(|(_, r)| r);
    check_scope(ctx, &target, &request.as_ref().unwrap_or(&current).path())?;
    let edit = TabEdit { service: a.url.is_some().then_some(target), request, title: a.title.clone(), notes: a.notes.clone(), close: a.close };
    if !live.edit(a.tab, edit) {
        return Err(gone(a.tab));
    }
    if a.close && live.model().index_of(a.tab).is_some() {
        return Err("Repeater keeps its last tab open.".into());
    }
    Ok(format!("{} tab {}.", if a.close { "Closed" } else { "Changed" }, a.tab))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Send {
    tab: u64,
}

fn send(run: &Run, a: &Send) -> Result<String, String> {
    let live = live(run.ctx)?;
    let before = run.ctx.store().size();
    let went = {
        let model = live.model();
        let (t, request) = tab(run.ctx, &model, a.tab)?;
        LogEntry::link(t.service(), request)
    };
    let worker = live.send(a.tab).ok_or_else(|| gone(a.tab))?.map_err(|refused| match refused {
        SendRefused::NoTarget => "The tab has no target. Set one with edit_tab.".to_string(),
        SendRefused::InvalidPort => "The tab's port is not a number.".into(),
        SendRefused::OutOfScope => format!("The tab's request {OUT_OF_SCOPE}"),
        SendRefused::Ambiguous => AMBIGUOUS.into(),
        SendRefused::Busy => "The tab is sending already.".into(),
    })?;
    while !worker.is_finished() && !worker.is_cancelled() {
        if (run.stopped)() {
            live.cancel(a.tab);
            run.visited(&went, How::Sent, 1, Vec::new());
            return Err(STOPPED.into());
        }
        thread::sleep(POLL);
    }
    let sent = {
        let model = live.model();
        model.index_of(a.tab).and_then(|i| model.tab(i).history().last().cloned())
    };
    let mut logged = None;
    if let Some(response) = sent.as_ref().and_then(|sent| sent.response.as_ref()) {
        went.set_response(response.copy());
        // It was recorded before the worker finished, perhaps beside what other tabs and tools sent.
        let new = (before..run.ctx.store().size()).filter_map(|i| run.ctx.store().get(i));
        logged = new.filter(|e| e.tool() == "repeater").find(|e| e.response().as_deref() == Some(response)).map(|e| e.number());
    }
    // ponytail: the first address only; note each redirect the tab followed when the model of a send keeps them.
    run.visited(&went, How::Sent, 1, logged.into_iter().collect());
    let sent = sent.ok_or("The tab was closed before the response came.")?;
    let response = sent.response.ok_or(sent.status.clone())?;
    Ok(format!("{}. {}\n\n{}", sent.status, sent.size, page(response, 0, "get_tab")))
}
