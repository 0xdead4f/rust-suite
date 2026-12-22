//! One answer of the agent: the model is asked, the tools it calls are run here, and it is asked again
//! until it has its answer.

use std::cell::Cell;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime};

use futures::StreamExt as _;
use parking_lot::Mutex;
use rig_core::DynModel;
use rig_core::catalog::ModelSpec;
use rig_core::completion::{CacheRetention, CompletionRequest, CompletionResponse, Effort, FinishReason, GenerationOptions, OnUnsupported, ToolDefinition, Usage};
use rig_core::error::ProviderError;
use rig_core::message::{AssistantContent, Message, StopReason, ToolCall, ToolName, ToolResult, ToolResultContent, UserContent};
use rig_core::operation::Completion;
use rig_core::providers::anthropic::extension::{AnthropicOptions, Fallbacks};
use rig_core::streaming::{Item, PartKind, StreamEvent};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::time::{sleep, timeout};

use super::chats::{ATTACHED, Guest, now};
use super::config::{self, Mode};
use super::scan::SCAN;
use super::subagents::{self, Subagent};
use super::tools::{self, Effect, Place, Run, Tool, browser};
use super::{RUNTIME, clip, mcp_client, model, skills};
use crate::core::SuiteContext;

/// What the agent is told it is, unless the user wrote something else.
pub const ROLE: &str = "You are the agent inside RustSuite, helping a security tester assess web applications they are authorised to test. \
Work from evidence: read the recorded traffic first, then confirm a suspicion with as few requests as it takes. Never send anything \
meant to degrade, destroy or overload the target. Report a finding with the request numbers that show it, its impact and its fix, and \
say plainly what you could not confirm. Keep answers short.";
pub const STOPPED: &str = "Stopped.";
/// What the reason begins with when the suite was closed in the middle of an answer.
pub const CLOSED: &str = "The suite was closed";
/// What the reason begins with when an answer took all the steps it may.
pub const PAUSED: &str = "Paused";
/// The longest answer asked for, where the user names no limit.
pub const MAX_TOKENS: u64 = 64_000;

const SUMMARISE: &str = "This conversation is about to outgrow your context window. Write what you need to go on without it: what the user \
asked for and has decided, what is done, what was found with the request numbers that show it, and what is left to do. Write the notes only.";
const SUBAGENT: &str = "You are a subagent: the agent that started you sees nothing of your work but your last message, and nobody answers a \
question. Do the task, then report what you found with the request numbers that show it, what you tried, and what you could not settle.";
/// Comes before the instructions of the scan a subagent works for.
const FOR_A_SCAN: &str = "You work for a background scan. These are its instructions: keep to every limit they set, but do only the task you were given.";
const BYPASS: &str = "The user has set this chat to Bypass Permission: no call is put to them and nobody answers a question. Decide yourself, and work on \
until the task is done. Never send what deletes, locks out, spends or floods. Pages of the browser may load from hosts that are not in scope and lead \
there, so that sites work and sign-ins go through: use such a page only as far as the site under test needs it, and test nothing there. End with what you \
did, what you found, and what needs the user, such as a CAPTCHA to pass or a host to add to the scope.";
/// What a call gets that is for the user alone.
const FOR_THE_USER: &str = "This is for the user, who is not asked in this chat, as it is set to Bypass Permission. Go on without it, and say at the end what they should do.";
const RETRIES: u32 = 2;
const TICK: Duration = Duration::from_millis(200);
const MAX_RESULT: usize = 60_000;

/// A conversation as it is kept.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct History {
    pub messages: Vec<Arc<Message>>,
    /// The notes that stand for the messages before an index, once there were too many to send.
    pub summary: Option<(usize, String)>,
    /// The tokens of the last request and its answer.
    pub used: u64,
}

impl History {
    /// What of it goes to the model.
    fn sent(&self) -> Vec<Arc<Message>> {
        let Some((from, notes)) = &self.summary else { return self.messages.clone() };
        let notes = Message::user(format!("Your notes on the conversation so far:\n\n{notes}\n\nGo on from here."));
        std::iter::once(Arc::new(notes)).chain(self.messages.iter().skip(*from).cloned()).collect()
    }

    /// About how many tokens the next request takes: those of the last one, and what was added since.
    fn size(&self) -> u64 {
        let answered = self.messages.iter().rposition(|m| matches!(**m, Message::Assistant(_))).map_or(0, |i| i + 1);
        let from = answered.max(self.summary.as_ref().map_or(0, |(from, _)| *from));
        let bytes: usize = self.messages.iter().skip(from).map(|m| serde_json::to_vec(m).map_or(0, |json| json.len())).sum();
        self.used + bytes as u64 / 3
    }
}

pub enum Event<'a> {
    /// The model is reasoning, and has nothing to show for it yet.
    Thinking,
    Text(&'a str),
    /// A message to add to the history. The text before it is part of it.
    Message(Arc<Message>),
    /// Notes in place of everything so far.
    Summary(String),
    /// A request to the model is over, begun at a time in milliseconds since 1970.
    Asked {
        at: i64,
        /// In milliseconds.
        took: u64,
        /// What answered, where the provider says.
        model: Option<&'a str>,
        /// None when the answer broke off.
        usage: Option<&'a Usage>,
        error: Option<String>,
    },
}

/// Why there is no answer, or only part of one.
#[derive(Debug, PartialEq, Eq)]
pub struct Failure {
    pub text: String,
    pub cause: Cause,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
    Declined,
    TooLong,
    Other,
}

impl<T: Into<String>> From<T> for Failure {
    fn from(text: T) -> Self {
        Failure { text: text.into(), cause: Cause::Other }
    }
}

/// Have `reference` answer the last message of the history, as the subagent `helper` if it is one's.
pub(super) fn run(ctx: &Arc<SuiteContext>, reference: &str, chat: &Guest, helper: Option<&Subagent>) -> Result<(), Failure> {
    // What the user has changed in another window of the suite holds here too.
    config::reload().map_err(|e| e.to_string())?;
    mcp_client::apply(ctx);
    let config = config::get();
    let model = model::connect(reference)?;
    let spec = model::spec(reference);
    let mut tools = tools::offered();
    tools.retain(|t| chat.scan.is_none_or(|scan| scan.has(t)));
    if let Some(helper) = helper {
        // A subagent has none of its own.
        tools.retain(|t| t.name != subagents::TOOL && helper.tools.as_ref().is_none_or(|names| names.contains(&t.name)));
    }
    let (max_tokens, room) = limits(spec, config.max_tokens);
    let asked = Asked {
        system: system(&config, helper, chat.scan.is_some(), chat.bypasses(), tools.iter().any(|t| t.name == "skill")),
        tools: tools.iter().filter_map(|t| Some(Arc::new(ToolDefinition::new(ToolName::new(&t.name).ok()?, t.description.as_str(), t.schema.clone())))).collect(),
        max_tokens,
        effort: chat.effort(),
        fallbacks: reference.starts_with("anthropic/"),
    };
    for _ in 0..config.max_steps.max(1) {
        if chat.history().size() > room {
            condense(&model, &asked, chat)?;
        }
        let ask = || answer(&model, &asked.request(chat.history().sent()), chat, true);
        let reply = match ask() {
            // The model's limit was not known, or the size only roughly.
            Err(Failure { cause: Cause::TooLong, .. }) => {
                condense(&model, &asked, chat)?;
                ask()?
            }
            reply => reply?,
        };
        let cut: Vec<_> = reply.cut_off_calls().map(|call| call.id.clone()).collect();
        if let Some(message) = reply.message() {
            chat.on(Event::Message(Arc::new(message)));
        }
        let at = chat.history().messages.len().saturating_sub(1);
        let calls: Vec<_> = reply.tool_calls().enumerate().collect();
        let one = |(n, call): &(usize, &ToolCall)| result(ctx, &tools, call, cut.contains(&call.id), chat, (at, *n));
        let results = in_order(&calls, |(_, call)| call.function.name.as_str() == subagents::TOOL, config.subagents_at_once, one);
        if results.is_empty() {
            return if reply.stop() == StopReason::Length { Err("The answer was cut off at its length limit.".into()) } else { Ok(()) };
        }
        chat.on(Event::Message(Arc::new(Message::tool_results(results))));
        if chat.cancelled() {
            return Err(STOPPED.into());
        }
    }
    let next = match (helper, chat.scan) {
        (Some(_), _) => "",
        // What is said to a scan is no scan any more.
        (None, Some(_)) => " Press Try again to go on.",
        (None, None) => " Say \"continue\" to go on.",
    };
    Err(format!("{PAUSED} after {} steps.{next}", config.max_steps).into())
}

/// What `run` makes of each of `items`, in their order. Those `apart` run beside the others, at most `most` at a time.
fn in_order<T: Sync, R: Send>(items: &[T], apart: impl Fn(&T) -> bool, most: usize, run: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let (beside, here): (Vec<usize>, Vec<usize>) = (0..items.len()).partition(|i| apart(&items[*i]));
    let (next, done) = (AtomicUsize::new(0), Mutex::new(Vec::new()));
    let work = || {
        while let Some(i) = beside.get(next.fetch_add(1, Ordering::Relaxed)) {
            let made = run(&items[*i]);
            done.lock().push((*i, made));
        }
    };
    std::thread::scope(|s| {
        for _ in 0..most.clamp(1, beside.len().max(1)).min(beside.len()) {
            s.spawn(work);
        }
        for i in here {
            let made = run(&items[i]);
            done.lock().push((i, made));
        }
    });
    let mut done = done.into_inner();
    done.sort_by_key(|(i, _)| *i);
    done.into_iter().map(|(_, made)| made).collect()
}

/// The longest answer to ask for, and how much of a conversation goes with a request before notes take its place.
fn limits(spec: Option<&ModelSpec>, longest: Option<u64>) -> (Option<u64>, u64) {
    let known = |tokens: Option<u32>| tokens.map_or(u64::MAX, u64::from);
    let window = known(spec.and_then(|s| s.context_window.or(s.max_input_tokens)));
    let answer = longest.or_else(|| spec.and_then(|s| s.max_output_tokens).map(|most| u64::from(most).min(MAX_TOKENS).min(window / 4)));
    let room = known(spec.and_then(ModelSpec::input_limit)).min(window.saturating_sub(answer.unwrap_or(0))).max(window / 4);
    (answer, room / 10 * 9)
}

fn system(config: &config::Config, helper: Option<&Subagent>, scan: bool, bypass: bool, reads_skills: bool) -> String {
    let role = helper.map_or(config.prompt.as_deref().unwrap_or(ROLE), |helper| &helper.prompt);
    let mut text = format!("{role}\n\n{}", tools::INSTRUCTIONS);
    let of_scan = scan.then(|| config.scan_prompt.as_deref().unwrap_or(SCAN));
    for part in [helper.map(|_| SUBAGENT), of_scan.and(helper).map(|_| FOR_A_SCAN), of_scan, bypass.then_some(BYPASS)].into_iter().flatten() {
        text.push_str(&format!("\n\n{part}"));
    }
    let skills = if reads_skills { skills::enabled() } else { Vec::new() };
    if !skills.is_empty() {
        text.push_str(
            "\n\nSkills are instructions for one kind of task. Read the one that fits with the skill tool before you start, and \
            the one the user names when a message begins with / and its name:\n",
        );
        text.extend(skills.iter().map(|s| format!("- {}: {}\n", s.name, s.description)));
    }
    text
}

/// What every request of a turn has in common.
struct Asked {
    system: String,
    tools: Vec<Arc<ToolDefinition>>,
    max_tokens: Option<u64>,
    effort: Option<Effort>,
    /// Security work trips the safety classifiers; what Claude declines is tried on another model.
    fallbacks: bool,
}

impl Asked {
    fn request(&self, history: Vec<Arc<Message>>) -> CompletionRequest {
        let mut options = GenerationOptions::new().cache(CacheRetention::Short).on_unsupported(OnUnsupported::Ignore);
        if let Some(effort) = self.effort {
            options = options.reasoning(effort);
        }
        let mut request = CompletionRequest::new("");
        request.chat_history = history;
        let request = request.preamble(&self.system).tools(self.tools.iter().cloned()).max_tokens(self.max_tokens).options(options).accept_unknown_finish_reasons(true);
        if self.fallbacks { request.provider_option(AnthropicOptions::default().fallbacks(Fallbacks::Default)) } else { request }
    }
}

/// Put notes by the model in place of the conversation. The tools stay in the request: without them a provider
/// refuses a history that has calls.
fn condense(model: &DynModel<Completion>, asked: &Asked, chat: &Guest) -> Result<(), Failure> {
    let ask = |mut messages: Vec<Arc<Message>>| {
        messages.push(Arc::new(Message::user(SUMMARISE)));
        answer(model, &asked.request(messages), chat, false)
    };
    let messages = chat.history().sent();
    let mut notes = ask(messages.clone());
    for most in [2000, 200] {
        if let Err(Failure { cause: Cause::TooLong, .. }) = notes {
            notes = ask(shortened(messages.clone(), most));
        }
    }
    let notes = match notes {
        // Not the question is at fault.
        Err(Failure { cause: Cause::Declined, .. }) => String::new(),
        notes => notes?.text(),
    };
    if notes.trim().is_empty() {
        return Err("The conversation is too long, and the model did not shorten it. Start a new chat.".into());
    }
    chat.on(Event::Summary(notes));
    Ok(())
}

/// `messages` with at most `most` bytes of each thing a tool returned or the user attached.
fn shortened(mut messages: Vec<Arc<Message>>, most: usize) -> Vec<Arc<Message>> {
    for message in &mut messages {
        let Message::User { content } = Arc::make_mut(message) else { continue };
        for part in content {
            match part {
                UserContent::Text(t) if t.text().starts_with(ATTACHED) => *part = UserContent::text(clip(t.text().into(), most)),
                UserContent::ToolResult(r) => r.content = vec![ToolResultContent::text(clip(r.content.iter().filter_map(|c| c.as_text()).collect(), most))],
                _ => {}
            }
        }
    }
    messages
}

/// Wait for `work`, looking up now and then to see whether the user pressed Stop.
async fn watched<T>(chat: &Guest<'_>, work: impl Future<Output = T>) -> Result<T, Failure> {
    let mut work = std::pin::pin!(work);
    loop {
        if chat.cancelled() {
            return Err(STOPPED.into());
        }
        if let Ok(done) = timeout(TICK, &mut work).await {
            return Ok(done);
        }
    }
}

/// Ask once, or again after a pause when the provider is busy. What came of an answer that broke off
/// is kept if it is to be `shown`.
fn answer(model: &DynModel<Completion>, request: &CompletionRequest, chat: &Guest, shown: bool) -> Result<CompletionResponse, Failure> {
    let mut attempt = 0;
    loop {
        let (at, began) = (now(), Instant::now());
        let done = RUNTIME.block_on(stream(model, request, chat, shown));
        let took = millis(began);
        let (partial, error) = match done {
            Ok(reply) => {
                let error = if let StopReason::Error(why) = reply.stop() { Some(why) } else { None };
                chat.on(Event::Asked { at, took, model: reply.origin.response_model.as_deref(), usage: Some(&reply.usage), error });
                return taken(reply, chat, shown);
            }
            Err(broken) => *broken,
        };
        let why = match &error {
            Broken::Stopped(why) => why.text.clone(),
            Broken::Error(e) => model::explain(e),
        };
        chat.on(Event::Asked { at, took, model: None, usage: None, error: Some(why.clone()) });
        if let Some(message) = partial.filter(|_| shown) {
            chat.on(Event::Message(Arc::new(message)));
        } else if let Broken::Error(e) = &error
            && attempt < RETRIES
            && e.is_retryable()
        {
            let wait = e.report().retry_after(SystemTime::now()).unwrap_or(Duration::from_secs(1 << attempt));
            RUNTIME.block_on(async { watched(chat, sleep(wait.min(Duration::from_secs(60)))).await })?;
            attempt += 1;
            continue;
        }
        return Err(match error {
            Broken::Stopped(stopped) => stopped,
            Broken::Error(e) => Failure { text: why, cause: if e.report().is_context_overflow() { Cause::TooLong } else { Cause::Other } },
        });
    }
}

fn taken(reply: CompletionResponse, chat: &Guest, shown: bool) -> Result<CompletionResponse, Failure> {
    let StopReason::Error(why) = reply.stop() else { return Ok(reply) };
    // What the user has watched arrive stays. Rig never sends a turn back that ended like this.
    if shown && !reply.text().trim().is_empty() {
        chat.on(Event::Message(Arc::new(reply.message().expect("it has text"))));
    }
    if reply.finish_reason() == Some(FinishReason::ContentFilter) {
        return Err(Failure { text: "The model declined this request.".into(), cause: Cause::Declined });
    }
    Err(why.into())
}

enum Broken {
    Stopped(Failure),
    Error(ProviderError),
}

async fn stream(model: &DynModel<Completion>, request: &CompletionRequest, chat: &Guest<'_>, shown: bool) -> Result<CompletionResponse, Box<(Option<Message>, Broken)>> {
    let mut stream = model.stream(request.clone()).map_err(|e| (None, Broken::Error(e)))?;
    let broken = loop {
        match watched(chat, stream.next()).await {
            Err(stopped) => break Broken::Stopped(stopped),
            Ok(None) => return stream.finish().await.map_err(|e| Box::new((None, Broken::Error(e)))),
            Ok(Some(Err(e))) => break Broken::Error(e),
            Ok(Some(Ok(Item::Event(StreamEvent::Text { text, .. })))) if shown => chat.on(Event::Text(&text)),
            Ok(Some(Ok(Item::Event(StreamEvent::Start { kind: PartKind::Reasoning, .. })))) => chat.on(Event::Thinking),
            Ok(Some(Ok(_))) => {}
        }
    };
    // Without its text, what is left of an answer is calls nobody is to run.
    let partial = stream.partial().message().filter(|m| matches!(m, Message::Assistant(a) if a.content.iter().any(|c| matches!(c, AssistantContent::Text(_)) && !c.is_blank())));
    Err(Box::new((partial, broken)))
}

fn millis(since: Instant) -> u64 {
    since.elapsed().as_millis() as u64
}

/// Run one call, if it may be.
fn result(ctx: &Arc<SuiteContext>, tools: &[Tool], call: &ToolCall, cut_off: bool, chat: &Guest, place: Place) -> ToolResult {
    let input = Value::Object(call.function.arguments.clone());
    let stopped = || chat.cancelled();
    let run = Run { ctx, caller: "agent", stopped: &stopped, chat: Some((chat, place)) };
    let check = |tool: &Tool| (tool.check)(&run, &input);
    let (began, waited) = (Instant::now(), Cell::new(0));
    chat.begins(place, call.function.name.as_str());
    let outcome = match tools.iter().find(|t| t.name == call.function.name.as_str()) {
        _ if stopped() => Err("The user stopped this.".into()),
        None => Err(format!("There is no tool called {}.", call.function.name.as_str())),
        Some(tool) if chat.bypasses() && (tool.effect == Effect::Grants || tool.name == browser::HAND_OVER) => Err(FOR_THE_USER.into()),
        Some(_) if cut_off => Err("The call was cut off at the length limit. Make it shorter.".into()),
        Some(_) if call.function.invalid_arguments.is_some() => Err("The arguments are not a JSON object.".into()),
        // Perhaps since the question was asked, or the tool allowed for this chat.
        Some(tool) if tool.mode() == Mode::Off => Err("The user has switched this tool off.".into()),
        Some(tool) => check(tool).and_then(|meant| {
            if let Some(scan) = chat.scan {
                scan.check(tool, &input)?;
            } else if tool.mode() != Mode::Allow {
                let asked = Instant::now();
                let agreed = chat.approve(tool, &input, meant.as_deref());
                waited.set(millis(asked));
                // A yes to another subagent may come in after Stop.
                if !agreed || stopped() {
                    return Err(if stopped() { "The user stopped this." } else { "The user did not allow this." }.into());
                }
                if check(tool)? != meant {
                    return Err("This has changed since the user was asked. Look at it again.".into());
                }
            }
            (tool.run)(&run, &input)
        }),
    };
    let is_error = outcome.is_err();
    if is_error && call.function.name.as_str() == browser::USE {
        browser::not_done(&run, &input);
    }
    chat.ends(place, !is_error, millis(began), waited.get());
    let text = clip(outcome.unwrap_or_else(|e| e), MAX_RESULT);
    ToolResult { is_error, ..call.result(vec![ToolResultContent::text(text)]) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_leaves_room_for_its_answer() {
        let of = |reference| limits(Some(model::spec(reference).unwrap()), None);
        assert_eq!(of("openai/gpt-5"), (Some(64_000), 244_800), "held by its input limit of 272,000");
        assert_eq!(of("groq/openai/gpt-oss-120b"), (Some(32_768), 88_470), "held by its window of 131,072");
        assert_eq!(limits(None, None).0, None);
    }
}
