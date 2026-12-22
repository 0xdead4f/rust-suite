//! Subagents: helpers the agent hands a task to. Each works on its own, with instructions and a history of its own, and
//! gives back a report. Some are built in; the user adds others as files, which are read anew every time.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::PathBuf;

use super::config;
use super::skills::{front_matter, named, text, usable_name};

pub const TOOL: &str = "subagent";
/// A question may start this many, each with as many steps as the chat itself.
pub const MAX_HELPERS: usize = 20;
const READERS: &str = "site_map, list_history, get_message, find_links, list_websocket_messages, transform, skill";

pub struct Subagent {
    pub name: String,
    /// What it is for, in one line: the agent chooses by it.
    pub description: String,
    pub prompt: String,
    /// What answers in place of the model of the settings, as `provider/model`.
    pub model: Option<String>,
    /// The tools it may use; `None` for all the agent has.
    pub tools: Option<Vec<String>>,
    /// Whether it is the user's own.
    pub own: bool,
}

/// Name, description, instructions, and whether it only reads.
const BUILT_IN: [(&str, &str, &str, bool); 4] = [
    ("general", "Any task that fits none of the others.", "You carry out one task for the agent of a web security suite.", false),
    (
        "scout",
        "Maps part of an application from the recorded traffic: its pages, parameters, roles and what looks worth a test. Sends nothing.",
        "You map an application from the traffic that was recorded of it. List what it has, page by page: method, path, parameters, who may \
        use it, and what the server does with each input. Say which places look worth a test and why, the most promising first, each with the \
        number of a request that shows it.",
        true,
    ),
    (
        "tester",
        "Tests one suspicion, or one kind of weakness on a few requests, and says what it found.",
        "You test whether a web application has one weakness. Start from a recorded request that works. Change one thing at a time, and compare \
        each answer with that of the unchanged request. Use as few requests as it takes, and none that deletes, locks out, spends or floods. \
        Say for each thing you tried what the server did.",
        false,
    ),
    (
        "verifier",
        "Tries to disprove a finding before it is reported.",
        "You are given a suspected weakness, and try to prove it wrong. Read the evidence yourself rather than trust the description. Repeat the \
        request that is said to show it next to one that should behave the same if it were nothing. Look for the harmless explanation: a \
        public page, a cached answer, the user's own data, an error every input gives. End with one word, CONFIRMED or DISPROVED, and why.",
        false,
    ),
];

/// Every subagent there is, switched off or not, by name. A file takes the place of a built-in one of its name.
pub fn all() -> Vec<Subagent> {
    let built_in = BUILT_IN.map(|(name, description, prompt, reads)| Subagent {
        name: name.into(),
        description: description.into(),
        prompt: prompt.into(),
        model: None,
        tools: reads.then(|| list(READERS)),
        own: false,
    });
    let mut files: Vec<PathBuf> = fs::read_dir(folder()).into_iter().flatten().flatten().map(|entry| entry.path()).collect();
    files.sort();
    let mut own = BTreeMap::new();
    for agent in files.into_iter().filter_map(read) {
        own.entry(agent.name.clone()).or_insert(agent);
    }
    let mut all: BTreeMap<String, Subagent> = built_in.into_iter().map(|agent| (agent.name.clone(), agent)).collect();
    all.extend(own);
    all.into_values().collect()
}

fn read(file: PathBuf) -> Option<Subagent> {
    if file.extension()? != "md" {
        return None;
    }
    let (keys, prompt) = front_matter(&text(&folder(), file.file_name()?.to_str()?).ok()?)?;
    let (name, description) = named(&keys, file.file_stem()?.to_str()?)?;
    // A model of another program's, such as `sonnet`, names none here.
    let model = keys.get("model").filter(|m| m.contains('/')).cloned();
    // With the key and no names it has none: that is not a way to say all.
    Some(Subagent { name, description, prompt: prompt.trim().into(), model, tools: keys.get("tools").map(|names| list(names)), own: true })
}

/// The names in a list, however YAML has it: between commas, in brackets, or after a dash each.
fn list(names: &str) -> Vec<String> {
    names.split(|c: char| c.is_whitespace() || ",[]\"'".contains(c)).filter(|name| !name.is_empty() && *name != "-").map(str::to_string).collect()
}

/// Those the user has not switched off.
pub fn usable() -> Vec<Subagent> {
    let off = &config::get().subagents_off;
    all().into_iter().filter(|a| !off.contains(&a.name)).collect()
}

/// Where the user's own subagents are.
pub fn folder() -> PathBuf {
    super::private_path("agents")
}

/// Start a subagent from a template; gives the path of its file.
pub fn create(name: &str) -> io::Result<PathBuf> {
    usable_name(name)?;
    fs::create_dir_all(folder())?;
    let file = folder().join(format!("{name}.md"));
    let mut new = fs::File::create_new(&file)
        .map_err(|e| if e.kind() == io::ErrorKind::AlreadyExists { io::Error::new(e.kind(), format!("There is already a subagent called {name}.")) } else { e })?;
    let text = format!(
        "---\nname: {name}\ndescription: Say what this is for and when to use it. The agent decides by this line alone.\n\
        # Without these two it has the model and the tools of the agent.\n# model: anthropic/claude-haiku-5-5\n# tools: {READERS}\n---\n\n\
        Write here what the subagent is and how it should work. It sees only this and the task the agent gives it, and its last message is \
        its report.\n"
    );
    io::Write::write_all(&mut new, text.as_bytes())?;
    Ok(file)
}
