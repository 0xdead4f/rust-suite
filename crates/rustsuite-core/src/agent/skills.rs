//! Skills: instructions for one kind of task, each a folder with a `SKILL.md`. They are read anew every time, so
//! an edit counts at once. One may come from a stranger: no name in it, or given by the model, leads out of its folder.

use std::collections::BTreeMap;
use std::fs::{self, DirEntry, File};
use std::io::{self, Read as _};
use std::path::{Component, Path, PathBuf};

use super::config;
use super::mcp_client::visible;

const FILE: &str = "SKILL.md";
const MAX_NAME: usize = 64;
const MAX_DESCRIPTION: usize = 500;
const MAX_FILE: u64 = 256 * 1024;
/// Of the files a skill comes with, how many are listed and how deep they are looked for.
const MAX_FILES: usize = 100;
const MAX_DEPTH: usize = 3;

pub struct Skill {
    pub name: String,
    /// One line.
    pub description: String,
    pub folder: PathBuf,
    /// One of Claude Code's, which are offered only if the user says so.
    pub shared: bool,
    /// Its author leaves it to the user to call for it, with / and its name.
    pub manual: bool,
}

/// Every skill found, switched off or not, by name.
pub fn all() -> Vec<Skill> {
    let shared = std::env::home_dir().filter(|_| config::get().claude_skills).map(|home| home.join(".claude").join("skills"));
    let mut all = BTreeMap::new();
    for (folder, shared) in std::iter::once((folder(), false)).chain(shared.map(|folder| (folder, true))) {
        let mut folders: Vec<PathBuf> = fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path()).collect();
        folders.sort();
        for skill in folders.into_iter().filter_map(|folder| skill(folder, shared)) {
            all.entry(skill.name.clone()).or_insert(skill);
        }
    }
    all.into_values().collect()
}

fn skill(folder: PathBuf, shared: bool) -> Option<Skill> {
    let (keys, _) = front_matter(&text(&folder, FILE).ok()?)?;
    let (name, description) = named(&keys, folder.file_name()?.to_str()?)?;
    Some(Skill { name, description, shared, manual: keys.get("disable-model-invocation").is_some_and(|v| v == "true"), folder })
}

/// The name, else that of its `place`, and the description, in one line.
pub(super) fn named(keys: &BTreeMap<String, String>, place: &str) -> Option<(String, String)> {
    let key = |name: &str| keys.get(name).map(String::as_str).unwrap_or_default();
    let plain = |name: &&str| (1..=MAX_NAME).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
    let name = [key("name"), place].into_iter().find(plain)?.to_string();
    let mut description = visible(key("description")).split_whitespace().collect::<Vec<_>>().join(" ");
    if description.len() > MAX_DESCRIPTION {
        description.truncate(description.floor_char_boundary(MAX_DESCRIPTION));
        description.push('…');
    }
    Some((name, description))
}

/// Those the user has not switched off.
pub fn usable() -> Vec<Skill> {
    let off = &config::get().skills_off;
    all().into_iter().filter(|s| !off.contains(&s.name)).collect()
}

/// Those the agent may use of its own accord.
pub fn enabled() -> Vec<Skill> {
    usable().into_iter().filter(|s| !s.manual).collect()
}

/// The instructions of a skill, or one of the files beside them.
pub fn read(name: &str, file: Option<&str>) -> Result<String, String> {
    let name = name.trim_start_matches('/');
    let Some(skill) = usable().into_iter().find(|s| s.name == name) else { return Err(format!("There is no skill called {name}.")) };
    if let Some(file) = file.filter(|f| !f.is_empty()) {
        return text(&skill.folder, file);
    }
    let whole = text(&skill.folder, FILE)?;
    let body = front_matter(&whole).map_or(whole.clone(), |(_, body)| body);
    let mut files = Vec::new();
    list(&skill.folder, "", MAX_DEPTH, &mut files);
    let beside = match files.len() {
        0 => String::new(),
        _ => format!(" It comes with these files, which you can read with this tool but not run: {}.", files.join(", ")),
    };
    Ok(format!("The user has installed these instructions for you to follow.{beside}\n\n{}", body.trim()))
}

/// One file of a folder of the user's, as a skill is. `file` is the model's word, and what is in the folder may be a stranger's.
pub(super) fn text(folder: &Path, file: &str) -> Result<String, String> {
    let file = Path::new(file.strip_prefix("./").unwrap_or(file));
    // A colon names a hidden stream of a file on Windows.
    let plain = |part: Component| matches!(part, Component::Normal(name) if name.to_str().is_some_and(|n| !n.starts_with('.') && !n.contains(':')));
    if !file.components().all(plain) {
        return Err("That is not the name of a file of the skill.".into());
    }
    let missing = || format!("The skill has no file {}.", file.display());
    // With every link in them followed, so that one which leads out of the folder shows.
    let (root, path) = folder.canonicalize().and_then(|root| Ok((root, folder.join(file).canonicalize()?))).map_err(|_| missing())?;
    if !path.starts_with(&root) || !path.is_file() {
        return Err(missing());
    }
    let mut bytes = Vec::new();
    File::open(&path).and_then(|f| f.take(MAX_FILE + 1).read_to_end(&mut bytes)).map_err(|e| format!("{} could not be read: {e}", file.display()))?;
    if bytes.len() as u64 > MAX_FILE {
        return Err(format!("{} is larger than {} KB.", file.display(), MAX_FILE / 1024));
    }
    String::from_utf8(bytes).map_err(|_| format!("{} is not a text file.", file.display()))
}

/// The files beside the instructions. Links are left out.
fn list(folder: &Path, prefix: &str, depth: usize, found: &mut Vec<String>) {
    let mut entries: Vec<DirEntry> = fs::read_dir(folder).into_iter().flatten().flatten().collect();
    entries.sort_by_key(DirEntry::file_name);
    for entry in entries {
        let (Ok(name), Ok(kind)) = (entry.file_name().into_string(), entry.file_type()) else { continue };
        let path = format!("{prefix}{name}");
        if found.len() == MAX_FILES || name.starts_with('.') || name.contains(char::is_control) || path == FILE {
            continue;
        }
        if kind.is_file() {
            found.push(path);
        } else if kind.is_dir() && depth > 0 {
            list(&entry.path(), &format!("{path}/"), depth - 1, found);
        }
    }
}

/// The keys between the two `---` a `SKILL.md` starts with, and what follows them. It reads the YAML skills are
/// written in: texts, plain, quoted or in blocks. What is nested is passed over.
pub(super) fn front_matter(text: &str) -> Option<(BTreeMap<String, String>, String)> {
    let mut lines = text.trim_start_matches('\u{feff}').lines().peekable();
    if lines.next()?.trim_end() != "---" {
        return None;
    }
    let mut keys = BTreeMap::new();
    loop {
        let line = lines.next()?;
        if line.trim_end() == "---" {
            return Some((keys, lines.collect::<Vec<_>>().join("\n")));
        }
        if line.starts_with([' ', '\t', '#', '-']) {
            continue;
        }
        let Some((key, value)) = line.split_once(':') else { continue };
        let value = if value.trim().starts_with('#') { "" } else { value.trim() };
        let mut more = Vec::new();
        // The entries of a list need not be indented, and may have comments.
        let entry = |l: &str| value.is_empty() && l.starts_with(['-', '#']) && l.trim_end() != "---";
        while let Some(line) = lines.next_if(|l| l.trim().is_empty() || l.starts_with([' ', '\t']) || entry(l)) {
            more.push(match line.trim() {
                note if value.is_empty() && note.starts_with('#') => "",
                entry if value.is_empty() && entry.starts_with('-') => entry.split(" #").next().unwrap_or_default(),
                line => line,
            });
        }
        let folded = |first: &str| std::iter::once(first).chain(more.iter().copied()).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ");
        let value = match value.chars().next() {
            Some('|') => more.join("\n"),
            Some('>') => folded(""),
            _ => scalar(&folded(value)),
        };
        keys.insert(key.trim().to_string(), value.trim().to_string());
    }
}

fn scalar(value: &str) -> String {
    let within = |quote: char| value.strip_prefix(quote).and_then(|v| v.strip_suffix(quote));
    if let Some(inside) = within('"') {
        return serde_json::from_str(value).unwrap_or_else(|_| inside.to_string());
    }
    if let Some(inside) = within('\'') {
        return inside.replace("''", "'");
    }
    value.split(" #").next().unwrap_or_default().to_string()
}

/// Where the user's own skills are.
pub fn folder() -> PathBuf {
    super::private_path("skills")
}

/// Whether a new skill or subagent can be called that.
pub(super) fn usable_name(name: &str) -> io::Result<()> {
    let part = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
    if name.len() <= MAX_NAME && name.split('-').all(part) {
        return Ok(());
    }
    Err(io::Error::new(io::ErrorKind::InvalidInput, "Use lowercase letters, digits and single hyphens for the name, up to 64."))
}

/// Start a skill from a template; gives the path of its `SKILL.md`.
pub fn create(name: &str) -> io::Result<PathBuf> {
    usable_name(name)?;
    let taken = || io::Error::new(io::ErrorKind::AlreadyExists, format!("There is already a skill called {name}."));
    if all().iter().any(|s| s.name == name) {
        return Err(taken());
    }
    fs::create_dir_all(folder())?;
    let folder = folder().join(name);
    fs::create_dir(&folder).map_err(|e| if e.kind() == io::ErrorKind::AlreadyExists { taken() } else { e })?;
    let file = folder.join(FILE);
    fs::write(
        &file,
        format!(
            "---\nname: {name}\ndescription: Say what this is for and when to use it. The agent decides by this line alone.\n---\n\n\
            Write here what the agent should do, step by step: what to look at first, which requests to send, what counts as a finding \
            and how to report it.\n\nLonger material, such as payload lists, can go into files beside this one. Name them here, and the \
            agent reads them when it needs them.\n"
        ),
    )?;
    Ok(file)
}
