//! JavaScript libraries with known weaknesses, told by their address, name, text or hash, with the list of Retire.js.

use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::{LazyLock, OnceLock};

use fancy_regex::Regex;
use indexmap::IndexMap;
use regex::{RegexSet, RegexSetBuilder};
use serde::Deserialize;
use sha1::{Digest, Sha1};

use super::Rule;
use crate::core::{Bytes, JavaPattern};
use crate::scanner::{Confidence, Exchange, Hit, Kind, Maturity, Severity};
use crate::ui::{Convert, TextCharset};

pub static RULES: &[Rule] =
    &[Rule { id: 10003, name: "Vulnerable JS Library (Powered by Retire.js)", maturity: Maturity::Release, check: |e, _, hits| hits.extend(scan(e, &REPOSITORY)) }];

static VULNERABLE: Kind = Kind {
    id: "10003",
    name: "Vulnerable JS Library",
    risk: Severity::Medium,
    confidence: Confidence::Firm,
    description: "The identified library appears to be vulnerable.",
    solution: "Upgrade to the latest version of the affected library.",
    references: &["https://top10.owasp.org/2021/A06_2021-Vulnerable_and_Outdated_Components/"],
    cwe: 1395,
    wasc: 0,
};

static REPOSITORY: LazyLock<Repository> = LazyLock::new(|| Repository::new(include_str!("data/jsrepository.json")));

/// In bytes. What is longer was made to keep us busy.
const MAX_VERSION: usize = 200;

/// The library whose patterns tell what to leave alone.
const EXEMPT: &str = "dont check";

fn scan(e: &Exchange, repository: &Repository) -> Option<Hit> {
    if e.status() != 200 || !e.has_type(&["html", "javascript"]) {
        return None;
    }
    let path = e.path();
    let name = Convert::url_decode(path.rsplit('/').next().unwrap_or_default(), TextCharset::UTF8);
    let content = if e.is_html() { Cow::Owned(e.html().elements("script").flat_map(|script| [script.outer(), "\n"]).collect::<String>()) } else { Cow::Borrowed(e.body()) };
    let inputs = [e.url(), &String::from_utf8_lossy(&name), &content];
    if repository.exempt.iter().zip(inputs).any(|(patterns, input)| patterns.find(input).next().is_some()) {
        return None;
    }
    let vulnerable = |(library, found): (usize, Found)| {
        let (name, vulnerabilities) = &repository.libraries[library];
        Some(hit(name, found.version, "", affecting(vulnerabilities, found.version)?).evidence(Bytes::trim(found.whole)))
    };
    let found = repository.known.iter().zip(inputs).find_map(|(patterns, input)| patterns.find(input).find_map(vulnerable));
    found.or_else(|| {
        let hash = Bytes::to_hex(&Sha1::digest(e.unpacked().body()));
        let (library, version) = repository.hashes.get(&hash)?;
        let (name, vulnerabilities) = &repository.libraries[*library];
        let note = format!("The library matched the known vulnerable hash {hash}.\n");
        Some(hit(name, version, &note, affecting(vulnerabilities, version).unwrap_or_default()))
    })
}

fn hit(library: &str, version: &str, note: &str, affecting: Vec<&Vulnerability>) -> Hit {
    let lines = |of: fn(&Vulnerability) -> &Vec<String>| {
        let mut all: Vec<&str> = Vec::new();
        for line in affecting.iter().flat_map(|v| of(v)) {
            if !all.contains(&line.as_str()) {
                all.push(line);
            }
        }
        all.iter().map(|line| format!("{line}\n")).collect::<String>()
    };
    let other = format!("The identified library {library}, version {version} is vulnerable.\n{}{note}{}", lines(|v| &v.identifiers.cve), lines(|v| &v.info));
    let risk = affecting.iter().map(|v| v.risk()).min().unwrap_or(VULNERABLE.risk);
    Hit { risk, ..VULNERABLE.hit().other(other) }
}

/// Those that `version` has. `None` for none, and for what does not look like a version.
fn affecting<'v>(vulnerabilities: &'v [Vulnerability], version: &str) -> Option<Vec<&'v Vulnerability>> {
    if version.len() > MAX_VERSION {
        return None;
    }
    let parts = split(version, &['.', '_', '-']);
    // One part alone is likely a hash that keeps a cached copy apart, as in `npm.moment.7a06f256.js`.
    if parts.len() == 1 || parts.iter().all(|part| !part.is_empty() && part.bytes().all(|b| b == b'0')) {
        return None;
    }
    let all: Vec<_> = vulnerabilities.iter().filter(|v| v.affects(version)).collect();
    (!all.is_empty()).then_some(all)
}

fn at_or_above(version: &str, other: &str) -> bool {
    let (a, b) = (split(version, &['.', '-']), split(other, &['.', '-']));
    for i in 0..a.len().max(b.len()) {
        let (a, b) = (a.get(i).copied().unwrap_or("0"), b.get(i).copied().unwrap_or("0"));
        match (number(a), number(b)) {
            (Some(a), Some(b)) => match a.cmp(&b) {
                Ordering::Less => return false,
                Ordering::Greater => return true,
                Ordering::Equal => {}
            },
            // A release is above what comes before it, as in `1.0.0-beta`.
            (None, None) => return a > b,
            (a, _) => return a.is_some(),
        }
    }
    true
}

fn number(part: &str) -> Option<u64> {
    (!part.is_empty() && part.bytes().all(|b| b.is_ascii_digit())).then(|| part.parse().unwrap_or(u64::MAX))
}

/// The parts of a version, without the empty ones at its end.
fn split<'v>(version: &'v str, separators: &[char]) -> Vec<&'v str> {
    let mut parts: Vec<_> = version.split(separators).collect();
    while parts.len() > 1 && parts.last() == Some(&"") {
        parts.pop();
    }
    parts
}

struct Repository {
    libraries: Vec<(String, Vec<Vulnerability>)>,
    /// For the address, the name of the file and the text; those of [`EXEMPT`] apart.
    known: [Patterns; 3],
    exempt: [Patterns; 3],
    /// Of a whole file: its library and version.
    hashes: HashMap<String, (usize, String)>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Entry {
    vulnerabilities: Vec<Vulnerability>,
    extractors: Extractors,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Extractors {
    uri: Vec<String>,
    filename: Vec<String>,
    filecontent: Vec<String>,
    hashes: IndexMap<String, String>,
}

/// It affects the versions from `at_or_above` up to, not including, `below`. Either may be empty.
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Vulnerability {
    at_or_above: String,
    below: String,
    severity: String,
    identifiers: Identifiers,
    info: Vec<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Identifiers {
    #[serde(rename = "CVE")]
    cve: Vec<String>,
}

impl Vulnerability {
    fn affects(&self, version: &str) -> bool {
        let bounded = !(self.at_or_above.is_empty() && self.below.is_empty());
        bounded && (self.at_or_above.is_empty() || at_or_above(version, &self.at_or_above)) && (self.below.is_empty() || !at_or_above(version, &self.below))
    }

    fn risk(&self) -> Severity {
        match self.severity.to_lowercase().as_str() {
            "critical" | "high" => Severity::High,
            "low" => Severity::Low,
            _ => Severity::Medium,
        }
    }
}

impl Repository {
    /// Empty when `json` is not a list of libraries.
    fn new(json: &str) -> Self {
        let entries: IndexMap<String, Entry> = serde_json::from_str(json).unwrap_or_default();
        let (mut libraries, mut hashes) = (Vec::new(), HashMap::new());
        let (mut known, mut exempt): ([Vec<_>; 3], [Vec<_>; 3]) = Default::default();
        for (i, (name, Entry { vulnerabilities, extractors })) in entries.into_iter().enumerate() {
            let into = if name == EXEMPT { &mut exempt } else { &mut known };
            for (all, patterns) in into.iter_mut().zip([extractors.uri, extractors.filename, extractors.filecontent]) {
                all.extend(patterns.iter().map(|p| (i, Pattern::new(p))));
            }
            for (hash, version) in extractors.hashes {
                hashes.entry(hash.to_lowercase()).or_insert((i, version));
            }
            libraries.push((name, vulnerabilities));
        }
        Repository { libraries, known: known.map(Patterns::new), exempt: exempt.map(Patterns::new), hashes }
    }
}

/// Patterns for one kind of text, each with the library it is of.
struct Patterns {
    all: Vec<(usize, Pattern)>,
    /// What a text must have in it for each of them to match, all looked for in one go.
    literals: RegexSet,
}

impl Patterns {
    fn new(all: Vec<(usize, Pattern)>) -> Self {
        let literals = all.iter().map(|(_, p)| regex::escape(&p.literal));
        // Room for every state there can be, so that no text makes the search start over and slow down.
        let literals = RegexSetBuilder::new(literals).dfa_size_limit(32 << 20).build().expect("escaped text");
        Patterns { all, literals }
    }

    /// The first match of each that has one, and the library.
    fn find<'t>(&self, text: &'t str) -> impl Iterator<Item = (usize, Found<'t>)> {
        self.literals.matches(text).into_iter().filter_map(move |i| {
            let (library, pattern) = &self.all[i];
            Some((*library, pattern.find(text)?))
        })
    }
}

struct Found<'t> {
    /// Empty when the pattern has no group.
    version: &'t str,
    whole: &'t str,
}

/// It is compiled when a text first has its literal, as most never do.
struct Pattern {
    source: String,
    literal: String,
    parts: OnceLock<Option<Vec<Part>>>,
}

/// A pattern such as `="(1.2)".{20,8000}moment` is run as two, `="(1.2)"` and `moment`, and the gap between them measured:
/// as one, each place where it may start would be followed for the whole length of the gap.
// ponytail: the matches of a part do not overlap, and each is taken one way only. One that starts inside another, or that
// could end sooner or later just where the gap is at its limit, needs a search that goes back.
struct Part {
    regex: Regex,
    /// What a match has to match as well, where `regex` alone allows too much.
    exact: Option<Regex>,
    /// Between it and the next.
    gap: Option<Gap>,
}

struct Gap {
    /// What may not be in it.
    stop: Option<Regex>,
    /// In characters.
    min: usize,
    max: usize,
    /// Whether it is as short as it can be, not as long.
    lazy: bool,
}

/// Where a part matched together with all that comes after it.
#[derive(Clone, Copy)]
struct Span {
    start: usize,
    end: usize,
    /// Where the part with the version starts.
    versioned: usize,
}

impl Pattern {
    fn new(pattern: &str) -> Self {
        let source = translate(pattern);
        Pattern { literal: literal(&source), source, parts: OnceLock::new() }
    }

    /// `None` for one that does not compile.
    fn parts(&self) -> Option<&[Part]> {
        self.parts.get_or_init(|| compile(&self.source)).as_deref()
    }

    fn find<'t>(&self, text: &'t str) -> Option<Found<'t>> {
        let parts = self.parts()?;
        let versioned = parts.iter().position(|p| p.regex.captures_len() > 1);
        let mut after: Vec<Span> = Vec::new();
        for (i, part) in parts.iter().enumerate().rev() {
            let mut reach = part.gap.as_ref().map(|gap| Reach::new(gap, text));
            let spans = part.regex.find_iter(text).map_while(Result::ok).filter_map(|m| {
                let mut span = Span { start: m.start(), end: m.end(), versioned: m.start() };
                if let Some(reach) = &mut reach {
                    let next = reach.next(m.end(), &after)?;
                    span.end = next.end;
                    if versioned != Some(i) {
                        span.versioned = next.versioned;
                    }
                }
                if let Some(exact) = &part.exact {
                    exact.find_from_pos(&text[..m.end()], m.start()).ok()?.filter(|found| found.range() == m.range())?;
                }
                Some(span)
            });
            after = spans.take(if i == 0 { 1 } else { usize::MAX }).collect();
            if after.is_empty() {
                return None;
            }
        }
        let span = after.first()?;
        let version = match versioned {
            Some(i) => parts[i].regex.captures_from_pos(text, span.versioned).ok()??.get(1)?.as_str(),
            None => "",
        };
        Some(Found { version, whole: &text[span.start..span.end] })
    }
}

/// Goes along with the matches of a part, to tell how far the next may be from the end of each.
struct Reach<'t> {
    gap: &'t Gap,
    text: &'t str,
    end: usize,
    /// The least and the most that `end` and the gap come to.
    near: usize,
    far: usize,
    stop: usize,
}

impl<'t> Reach<'t> {
    fn new(gap: &'t Gap, text: &'t str) -> Self {
        Reach { gap, text, end: 0, near: skip(text, 0, gap.min), far: skip(text, 0, gap.max), stop: 0 }
    }

    /// The one of `after` that follows a match that ends at `end`, which is not before that of the last call.
    fn next(&mut self, end: usize, after: &[Span]) -> Option<Span> {
        let chars = self.text[self.end..end].chars().count();
        self.end = end;
        self.near = skip(self.text, self.near, chars);
        self.far = skip(self.text, self.far, chars);
        if self.stop < end {
            let stop = self.gap.stop.as_ref().and_then(|stop| stop.find_from_pos(self.text, end).ok()?);
            self.stop = stop.map_or(self.text.len(), |m| m.start());
        }
        let last = self.far.min(self.stop);
        let within = after.get(after.partition_point(|s| s.start < self.near)..after.partition_point(|s| s.start <= last))?;
        if self.gap.lazy { within.first() } else { within.last() }.copied()
    }
}

/// `n` characters on from `at`, or the end.
fn skip(text: &str, at: usize, n: usize) -> usize {
    let mut rest = text[at..].chars();
    if n > 0 {
        rest.nth(n - 1);
    }
    text.len() - rest.as_str().len()
}

/// The marks of the list as a pattern. A version that nothing comes after ends at a space.
fn translate(pattern: &str) -> String {
    const VERSION: &str = r"[0-9][0-9a-z._\-]+?";
    let mut re = pattern.replace("§§version§§", VERSION).replace("{}", r"\{\}");
    if re.strip_suffix(')').is_some_and(|re| re.ends_with(VERSION)) {
        re.push_str(r"\s");
    }
    fixed_lookbehind(&re)
}

/// Spells out the lengths a lookbehind may have, as it is only supported with one: `(?<=a{1,2}b)` is `(?<=ab|aab)`.
fn fixed_lookbehind(re: &str) -> String {
    let Some((before, rest)) = re.split_once("(?<=") else { return re.to_string() };
    let Some((inside, after)) = rest.split_once(')') else { return re.to_string() };
    let mut all = vec![String::new()];
    for (atom, repeat) in atoms(inside) {
        let times = bounds(repeat).filter(|(_, max, _)| *max <= 4).map(|(min, max, _)| min..=max);
        all = match times {
            Some(times) => all.iter().flat_map(|one| times.clone().map(move |n| one.clone() + &atom.repeat(n))).collect(),
            None => all.iter().map(|one| format!("{one}{atom}{repeat}")).collect(),
        };
    }
    format!("{before}(?<={}){after}", all.join("|"))
}

/// Each thing that `re` matches in turn, outside of any group, and what says how often.
fn atoms(mut re: &str) -> impl Iterator<Item = (&str, &str)> {
    std::iter::from_fn(move || {
        let (atom, rest) = (!re.is_empty()).then(|| re.split_at(atom_len(re)))?;
        let (repeat, rest) = rest.split_at(repeat_len(rest));
        re = rest;
        Some((atom, repeat))
    })
}

/// Of the character, escape, class or group that `re` starts with.
fn atom_len(re: &str) -> usize {
    let (mut groups, mut class) = (0usize, false);
    let mut chars = re.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => _ = chars.next(),
            '[' => class = true,
            ']' => class = false,
            '(' if !class => groups += 1,
            ')' if !class => groups = groups.saturating_sub(1),
            _ => {}
        }
        if groups == 0 && !class {
            break;
        }
    }
    re.len() - chars.as_str().len()
}

fn repeat_len(re: &str) -> usize {
    let len = match re.as_bytes().first() {
        Some(b'*' | b'+' | b'?') => 1,
        Some(b'{') => re.find('}').map_or(re.len(), |i| i + 1),
        _ => return 0,
    };
    len + usize::from(matches!(re.as_bytes().get(len), Some(b'?' | b'+')))
}

/// Of `{1,20}` and `{1,20}?`: the least, the most and whether the least is tried first.
fn bounds(repeat: &str) -> Option<(usize, usize, bool)> {
    let (range, lazy) = repeat.strip_prefix('{')?.split_once('}')?;
    let (min, max) = range.split_once(',')?;
    (lazy != "+").then_some((min.parse().ok()?, max.parse().ok()?, lazy == "?"))
}

/// The longest text that is in all that `re` matches.
fn literal(re: &str) -> String {
    let (mut longest, mut run) = (String::new(), String::new());
    for (atom, repeat) in atoms(re) {
        let mut chars = atom.chars();
        let c = match (chars.next(), chars.next(), chars.next()) {
            (Some('|'), None, _) => return String::new(),
            (Some('.' | '^' | '$'), None, _) => None,
            (Some(c), None, _) => Some(c),
            (Some('\\'), Some(c), None) if !c.is_alphanumeric() => Some(c),
            _ => None,
        };
        run.extend(c.filter(|_| repeat.is_empty()));
        if run.len() > longest.len() {
            longest.clone_from(&run);
        }
        if c.is_none() || !repeat.is_empty() {
            run.clear();
        }
    }
    longest
}

/// What only a slow search can tell: a lookbehind, and that a character is the same as one before (the list repeats no
/// longer groups). A quick one goes without, and what it finds is then looked at again.
static BACKTRACKING: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"\(\?<=[^)]*\)|\\[1-9]").expect("static pattern"));

fn compile(re: &str) -> Option<Vec<Part>> {
    let (mut parts, mut groups) = (Vec::new(), 0);
    let mut part = |re: &str, gap| {
        // Empty groups for those of the parts before, so that a `\2` means the same.
        let re = "()".repeat(groups) + re;
        let relaxed = BACKTRACKING.replace_all(&re, |c: &regex::Captures| if c[0].starts_with('(') { "" } else { r"[\s\S]" });
        let regex = JavaPattern::compile(&relaxed, 0)?;
        let exact = if relaxed == re { None } else { Some(JavaPattern::compile(&re, 0)?) };
        groups = regex.captures_len() - 1;
        parts.push(Part { regex, exact, gap });
        Some(())
    };
    let (mut start, mut at) = (0, 0);
    let whole = atoms(re).any(|(atom, _)| atom == "|");
    for (atom, repeat) in atoms(re) {
        let end = at + atom.len() + repeat.len();
        if let Some((min, max, lazy)) = bounds(repeat)
            && let Some(stop) = stop(atom)
            && start < at
            && end < re.len()
            && !whole
        {
            let stop = if stop.is_empty() { None } else { Some(JavaPattern::compile(&stop, 0)?) };
            part(&re[start..at], Some(Gap { stop, min, max, lazy }))?;
            start = end;
        }
        at = end;
    }
    part(&re[start..], None)?;
    Some(parts)
}

/// What a class that takes nearly everything does not take, itself a class. Empty for nothing.
fn stop(class: &str) -> Option<String> {
    match class {
        "." => Some(r"[\n\r\x{85}\x{2028}\x{2029}]".into()),
        r"[\s\S]" => Some(String::new()),
        _ => class.strip_prefix("[^").map(|rest| format!("[{rest}")),
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;
    use crate::scanner::passive::testing::{exchange, hits};

    /// What ZAP's tests need of its own test list.
    const LIBRARIES: &str = r##"{
        "hash-test-entry": {
            "vulnerabilities": [
                { "below": "0.0.2", "severity": "low", "identifiers": { "CVE": ["CVE-XXXX-XXX0", "CVE-XXXX-XXX1"] },
                  "info": ["http://example.com/hash-test-entry", "http://example.com/hash-test-entry2"] },
                { "below": "0.0.3", "severity": "low", "identifiers": { "CVE": ["CVE-XXXX-XXX2", "CVE-XXXX-XXX0"] },
                  "info": ["http://example.com/hash-test-entry", "http://example.com/hash-test-entry2"] }
            ],
            "extractors": { "func": [""], "filename": ["hash-test-entry-(§§version§§)(.min)?\\.js"], "filecontent": ["/\\*!? hash-test-entry v(§§version§§)"],
                "hashes": { "E19cea51d7542303f6e8949a0ae27dd3509ea566": "0.0.1", "8843d7f92416211de9ebb963ff4ce28125932878": "9.9.9" } }
        },
        "jquery": {
            "vulnerabilities": [{ "below": "3.5.0", "severity": "medium", "identifiers": { "summary": "XSS" }, "info": ["https://blog.jquery.com/2020/04/10/jquery-3-5-0-released/"] }],
            "extractors": { "uri": ["/(§§version§§)/jquery(\\.min)?\\.js"], "filename": ["jquery-(§§version§§)(\\.min)?\\.js"] }
        },
        "angularjs": {
            "vulnerabilities": [{ "below": "1.6.5", "severity": "low", "identifiers": {}, "info": ["https://github.com/angular/angular.js/"] }],
            "extractors": { "uri": ["/(§§version§§)/angular(\\.min)?\\.js"], "filename": ["angular(?:js)?-(§§version§§)(.min)?\\.js"] }
        },
        "bootstrap": {
            "vulnerabilities": [{ "below": "3.4.0", "severity": "medium", "identifiers": { "issue": "20184", "CVE": ["CVE-2018-14042"] }, "info": ["https://github.com/twbs/bootstrap/issues/20184"] }],
            "extractors": { "filecontent": ["/\\*!? Bootstrap v(§§version§§)", "\\* Bootstrap v(§§version§§)", "/\\*! Bootstrap v(§§version§§)"] }
        },
        "moment.js": {
            "vulnerabilities": [{ "below": "2.29.2", "severity": "high" }],
            "extractors": { "filename": ["moment(?:-|\\.)(§§version§§)(?:-min)?\\.js"] }
        },
        "lodash": { "vulnerabilities": [{ "below": "4.17.5", "severity": "low" }], "extractors": { "uri": ["/(§§version§§)/lodash(\\.min)?\\.js"] } },
        "dont check": { "extractors": { "uri": ["^http[s]?://(ssl|www).google-analytics.com/ga.js", "^http[s]?://apis.google.com/js/plusone.js"] } }
    }"##;

    fn scan_test(url: &str, status: u16, content_type: &str, body: &str) -> Option<Hit> {
        static TEST: LazyLock<Repository> = LazyLock::new(|| Repository::new(LIBRARIES));
        scan(&exchange(&format!("GET {url} HTTP/1.1\n\n"), &format!("HTTP/1.1 {status} X\nContent-Type: {content_type}\n\n{body}")), &TEST)
    }

    #[test]
    fn a_vulnerable_library_is_told_by_its_address_name_or_text() {
        const HTML: &str = "<html><head></head><body><H1>Some Heading</H1></body></html>";
        const JS: &str = "text/javascript";
        let bootstrap =
            |version: &str| format!("/*!\n * Bootstrap v{version} (http://getbootstrap.com)\n * Copyright 2011-2016 Twitter, Inc.\n * Licensed under the MIT license\n */");
        let angular = "http://example.com/ajax/libs/angularjs/1.2.19/angular.min.js";
        let (old, new) = (bootstrap("3.3.7"), bootstrap("3.4.0"));
        let script = format!("<p>1</p><script>1</script><SCRIPT src=x>{old}</SCRIPT>");
        for (url, status, content_type, body, expected) in [
            (angular, 403, JS, HTML, None),
            (angular, 200, JS, HTML, Some((Severity::Low, "/1.2.19/angular.min.js"))),
            ("http://example.com/ajax/libs/000-000-0000-00/lodash.min.js", 200, JS, HTML, None),
            ("http://example.com/CommonElements/js/jquery-3.1.1.min.js", 200, JS, HTML, Some((Severity::Medium, "jquery-3.1.1.min.js"))),
            ("http://example.com/CommonElements/js/jquery-3_1_1.min.js", 200, JS, HTML, Some((Severity::Medium, "jquery-3_1_1.min.js"))),
            ("http://example.com/CommonElements/js/jquery-3-1-1.min.js", 200, JS, HTML, Some((Severity::Medium, "jquery-3-1-1.min.js"))),
            ("http://example.com/CommonElements/js/%6Aquery-3.1.1.min.js?v=1", 200, JS, HTML, Some((Severity::Medium, "jquery-3.1.1.min.js"))),
            ("http://example.com/CommonElements/js/npm.moment.7a06f256.js", 200, JS, HTML, None),
            ("http://example.com/angular.min.js", 200, JS, &old, Some((Severity::Medium, "* Bootstrap v3.3.7"))),
            ("http://example.com/angular.min.js", 200, JS, &new, None),
            ("http://example.com/", 200, "text/html", &old, None),
            ("http://example.com/", 200, "text/html", &script, Some((Severity::Medium, "* Bootstrap v3.3.7"))),
            ("https://www.google-analytics.com/ga.js", 200, JS, &old, None),
        ] {
            let hit = scan_test(url, status, content_type, body);
            assert_eq!(hit.as_ref().map(|h| (h.risk, h.evidence.as_str())), expected, "{url} {body}");
        }
    }

    #[test]
    fn only_pages_and_scripts_are_looked_at() {
        for (content_type, file) in [
            ("text/css", "style.css"),
            ("text/css", "style.scss"),
            ("", "style.css"),
            ("text/css", ""),
            ("text/css", "styles"),
            ("video/mp4", "foo.mp4"),
            ("image/gif", ""),
            ("image/gif", "foo.gif"),
            ("", "image/gif"),
            ("text/css", "jquery-3.1.1.min.js"),
        ] {
            assert_eq!(scan_test(&format!("https://www.example.com/assets/{file}"), 200, content_type, "x"), None, "{content_type} {file}");
        }
    }

    #[test]
    fn a_file_is_known_by_its_hash() {
        let body = "/*!\n * Hash test content v0.0.1\n * Copyright 2011-2016 Null, Inc.\n * Licensed under the MIT license\n */";
        let hit = scan_test("http://example.com/hash.js", 200, "text/javascript", body).unwrap();
        assert_eq!((hit.risk, hit.confidence, hit.evidence.as_str(), hit.kind.cwe), (Severity::Low, Confidence::Firm, "", 1395));
        assert_eq!(
            hit.other,
            "The identified library hash-test-entry, version 0.0.1 is vulnerable.\nCVE-XXXX-XXX0\nCVE-XXXX-XXX1\nCVE-XXXX-XXX2\n\
             The library matched the known vulnerable hash e19cea51d7542303f6e8949a0ae27dd3509ea566.\nhttp://example.com/hash-test-entry\nhttp://example.com/hash-test-entry2\n"
        );
        // It is raised even if nothing is known of that version.
        let hit = scan_test("http://example.com/hash.js", 200, "text/javascript", "foobar").unwrap();
        assert_eq!((hit.risk, hit.other.lines().count()), (Severity::Medium, 2));
    }

    #[test]
    fn versions_are_compared_part_by_part() {
        for (a, b, expected) in [
            ("0.0.1", "0.0.0", true),
            ("0.1.0", "0.0.9", true),
            ("0.10.1", "0.9.0", true),
            ("0.0.10", "0.0.9", true),
            ("0.0.10", "0.0.09", true),
            ("0.1", "0.0.1", true),
            ("0.2.0", "0.1", true),
            ("0.0.1-beta", "0.0.1-alpha", true),
            ("0.0.1", "0.0.1-alpha", true),
            ("0.0.1", "0.0.1", true),
            ("0.1.1", "0.1.1", true),
            ("0.1.0", "0.1", true),
            ("0.0.1", "0.0.2", false),
            ("0.0.9", "0.0.10", false),
            ("0.1.1", "0.1.2", false),
            ("0.0.9", "0.1", false),
            ("0.1", "0.2.0", false),
            ("99999999999999999999.1", "1", true),
        ] {
            assert_eq!(at_or_above(a, b), expected, "{a} {b}");
        }
    }

    #[test]
    fn a_version_is_read_as_far_as_it_goes() {
        let (name, content) = (r"bootstrap-(§§version§§)(\.min)?\.js", r"/\*!? Bootstrap v(§§version§§)");
        for (pattern, text, expected) in [
            (name, "bootstrap-3.1.1.min.js", "3.1.1"),
            (name, "bootstrap-3_1_1.min.js", "3_1_1"),
            (name, "bootstrap-3-1-1.min.js", "3-1-1"),
            (name, "bootstrap-3.1.1.js", "3.1.1"),
            (name, "bootstrap-3.1.1-alpha.js", "3.1.1-alpha"),
            (name, "bootstrap-3.1.1-beta1.js", "3.1.1-beta1"),
            (content, "/* Bootstrap v3.1.1-beta1 (foobar)", "3.1.1-beta1"),
            (content, "/* Bootstrap v3.1.1-beta1\n", "3.1.1-beta1"),
            (content, "/* Bootstrap v3.1.1\r\n", "3.1.1"),
            (content, "/* Bootstrap v3.1.1\t(foorbar)", "3.1.1"),
        ] {
            assert_eq!(Pattern::new(pattern).find(text).map(|f| f.version), Some(expected), "{text}");
        }
    }

    #[test]
    fn the_severity_gives_the_risk() {
        for (severity, risk) in
            [("", Severity::Medium), ("below", Severity::Medium), ("low", Severity::Low), ("medium", Severity::Medium), ("high", Severity::High), ("Critical", Severity::High)]
        {
            assert_eq!(Vulnerability { severity: severity.into(), ..Default::default() }.risk(), risk, "{severity}");
        }
    }

    #[test]
    fn a_list_may_leave_things_out() {
        assert!(Repository::new("{ }").libraries.is_empty() && Repository::new("not json").libraries.is_empty());
        for empty in [r#"{ "lib": { } }"#, r#"{ "lib": { "vulnerabilities": [ ] } }"#, r#"{ "lib": { "extractors": { } } }"#] {
            let r = Repository::new(empty);
            assert_eq!((r.libraries.len(), r.libraries[0].0.as_str(), r.libraries[0].1.len(), r.hashes.len()), (1, "lib", 0, 0), "{empty}");
            assert!(r.known.iter().all(|p| p.all.is_empty()));
        }
        let r = Repository::new(
            r#"{ "lib": {
                "vulnerabilities": [{ "atOrAbove": "atorabove", "below": "below", "severity": "high", "cwe": ["cwe 1"], "info": ["info 1", "info 2"],
                    "identifiers": { "CVE": ["cve 1", "cve 2"], "bug": "bug", "summary": "summary", "githubID": "githubid", "PR": "pr", "issue": "issue" } }],
                "extractors": { "func": ["func 1"], "filecontentreplace": ["x"], "uri": ["uri 1", "uri 2", "§§version§§"], "filename": ["filename 1", "filename 2", "§§version§§"],
                    "filecontent": ["filecontent 1", "filecontent 2", "§§version§§"], "hashes": { "hash 1": "version 1", "hash 2": "version 2", "§§version§§": "§§version§§" } } } }"#,
        );
        let v = &r.libraries[0].1[0];
        assert_eq!((v.at_or_above.as_str(), v.below.as_str(), v.risk()), ("atorabove", "below", Severity::High));
        assert_eq!((&v.identifiers.cve, &v.info), (&vec!["cve 1".to_string(), "cve 2".into()], &vec!["info 1".to_string(), "info 2".into()]));
        for (patterns, name) in r.known.iter().zip(["uri", "filename", "filecontent"]) {
            let sources: Vec<_> = patterns.all.iter().map(|(_, p)| p.source.clone()).collect();
            assert_eq!(sources, [format!("{name} 1"), format!("{name} 2"), r"[0-9][0-9a-z._\-]+?".into()]);
        }
        assert_eq!((r.hashes.len(), &r.hashes["§§version§§"].1), (3, &"§§version§§".to_string()));
    }

    #[test]
    fn a_gap_is_as_long_as_the_pattern_says() {
        for (pattern, text, expected) in [
            (r#"="(§§version§§)".{2,4}end"#, r#"="1.2"éend"#, None),
            (r#"="(§§version§§)".{2,4}end"#, r#"="1.2"ééend"#, Some(("1.2", r#"="1.2"ééend"#))),
            (r#"="(§§version§§)".{2,4}end"#, r#"="1.2"ééééend"#, Some(("1.2", r#"="1.2"ééééend"#))),
            (r#"="(§§version§§)".{2,4}end"#, r#"="1.2"ééééé="1.3"éééend"#, Some(("1.3", r#"="1.3"éééend"#))),
            (r#"="(§§version§§)".{2,4}end"#, "=\"1.2\"é\néend", None),
            (r#"="(§§version§§)"[\s\S]{2,4}end"#, "=\"1.2\"é\néend", Some(("1.2", "=\"1.2\"é\néend"))),
            (r#"="(§§version§§)"[^,\n]{2,4}end"#, "=\"1.2\"é,éend", None),
            // As long as it can be, or as short.
            (r"a.{0,9}b", "-axbxbxb-", Some(("", "axbxbxb"))),
            (r"a.{0,9}?b", "-axbxbxb-", Some(("", "axb"))),
            // The version may be on either side, and there may be more than one gap.
            (r"a.{0,9}b=(§§version§§);.{1,2}c", "a b=1.1;c a b=1.2;-c", Some(("1.2", "a b=1.2;-c"))),
            (r"a(b.{1,2}|c)(d)", "abxd", Some(("bx", "abxd"))),
            (r"a.{1,2}b|c", "-c", Some(("", "c"))),
            // The same character again, and what has to be before a place.
            (r#"="(§§version§§)",.{1,9}(.)\.fn=(\2)\.x"#, r#"="1.2", a.fn=b.x="1.3", c.fn=c.x"#, Some(("1.3", r#"="1.3", c.fn=c.x"#))),
            (r#"="(§§version§§)(?<=[0-9]{1,2}\.[0-9]{1,2})"[\s\S]{1,3}end"#, r#"="1.b" end="1.23" end"#, Some(("1.23", r#"="1.23" end"#))),
            (r"(§§version§§){}", "1.2{}", Some(("1.2", "1.2{}"))),
        ] {
            assert_eq!(Pattern::new(pattern).find(text).map(|f| (f.version, f.whole)), expected, "{pattern} {text}");
        }
    }

    #[test]
    fn every_pattern_of_the_list_compiles() {
        let all: Vec<_> = REPOSITORY.known.iter().chain(&REPOSITORY.exempt).flat_map(|p| &p.all).collect();
        assert_eq!((REPOSITORY.libraries.len(), all.len(), REPOSITORY.hashes.len()), (80, 342, 18));
        for (library, pattern) in all {
            let name = &REPOSITORY.libraries[*library].0;
            assert!(pattern.parts().is_some(), "{name}: {}", pattern.source);
            assert!(!pattern.literal.is_empty(), "{name}: {}", pattern.source);
        }
        for v in REPOSITORY.libraries.iter().flat_map(|(_, v)| v) {
            assert!(["critical", "high", "medium", "low"].contains(&v.severity.to_lowercase().as_str()), "{}", v.severity);
        }
    }

    #[test]
    fn the_list_knows_real_libraries() {
        for (url, body, library, risk) in [
            ("https://example.com/1.12.4/jquery.min.js", "", "jquery, version 1.12.4", Severity::Medium),
            ("https://example.com/a.js", "/*! jQuery v1.12.4 | (c) jQuery Foundation */", "jquery, version 1.12.4", Severity::Medium),
            ("https://example.com/a.js", r#"var i="4.17.4",f=200;var s="__lodash_hash_undefined__""#, "lodash, version 4.17.4", Severity::High),
            ("https://example.com/a.js", "/**\n * @license AngularJS v1.8.2\n */", "angularjs, version 1.8.2", Severity::High),
        ] {
            let found = hits(&RULES[0], &format!("GET {url} HTTP/1.1\n\n"), &format!("HTTP/1.1 200 OK\nContent-Type: application/javascript\n\n{body}"));
            assert_eq!((found.len(), found[0].risk), (1, risk), "{found:?}");
            assert!(found[0].other.starts_with(&format!("The identified library {library} is vulnerable.\nCVE-")), "{}", found[0].other);
        }
    }

    #[test]
    fn a_large_script_takes_no_time() {
        let literals: String = REPOSITORY.known[2].all.iter().map(|(_, p)| p.literal.clone() + " ").collect();
        let took = |start: &str, unit: &str, len: usize| {
            let body = start.to_string() + &unit.repeat(len / unit.len());
            let e = exchange("GET /a.js HTTP/1.1\n\n", &format!("HTTP/1.1 200 OK\nContent-Type: text/javascript\n\n{body}"));
            e.body();
            let started = Instant::now();
            assert_eq!(scan(&e, &REPOSITORY), None);
            started.elapsed()
        };
        let ordinary = took("", "function f(a,b){var c=a.version=\"x\";return'/* \u{e9} */'+b.fn.prototype[c]||{jquery:1}}\n", 2_000_000);
        assert!(ordinary < Duration::from_secs(1), "{ordinary:?}");
        // With something for every pattern to look at.
        for unit in ["=\"9.9.1\",", "\u{e9}'9.9.1'", "/*!* ", "9", "\n", "a.fn=b.prototype={jquery:", "AngularJS v1.1", &literals] {
            let hostile = took(&literals, unit, 500_000);
            assert!(hostile < Duration::from_secs(10), "{unit}: {hostile:?}");
        }
    }
}
