//! The rules behind the Intruder configuration views: the target, the position markers, the custom
//! lists, and the attack configuration the views hold.

use super::config_text::MARK;
use super::generators::*;
use super::options_panel::OptionsPanel;
use super::payload_processor::{Rule, RuleKind};
use super::payload_set::PayloadSet;
use super::response_grep::Extract;
use crate::core::{Bytes, HttpMessage, HttpService, ParamType};
use std::any::Any;
use std::collections::BTreeMap;
use std::fmt::Display;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::str::FromStr;

/// The target typed as `http[s]://host[:port][/...]`; a port that is not a number keeps the
/// scheme's default.
pub fn target_service(url: &str) -> HttpService {
    let s = Bytes::trim(url);
    let secure = s.to_lowercase().starts_with("https://");
    let lower = s.to_ascii_lowercase();
    let mut rest = if lower.starts_with("https://") {
        &s[8..]
    } else if lower.starts_with("http://") {
        &s[7..]
    } else {
        s
    };
    if let Some(slash) = rest.find('/') {
        rest = &rest[..slash];
    }
    let mut port = if secure { 443 } else { 80 };
    if let Some(colon) = rest.rfind(':').filter(|&c| c > 0 && !rest[c..].contains(']')) {
        if let Ok(p) = rest[colon + 1..].parse::<i32>() {
            port = p;
        }
        rest = &rest[..colon];
    }
    HttpService::new(rest, port, secure)
}

pub fn strip_markers(s: &str) -> String {
    s.chars().filter(|&c| c != MARK).collect()
}

/// Each matched pair of markers is one position.
pub fn position_count(s: &str) -> i32 {
    (s.chars().filter(|&c| c == MARK).count() / 2) as i32
}

/// Byte ranges, each from its opening marker to just past its closing one; an unpaired last marker
/// marks nothing.
pub fn marked_ranges(s: &str) -> Vec<Range<usize>> {
    let marks: Vec<usize> = s.char_indices().filter(|&(_, c)| c == MARK).map(|(i, _)| i).collect();
    marks.as_chunks::<2>().0.iter().map(|[a, b]| *a..*b + MARK.len_utf8()).collect()
}

/// Mark every URL, cookie and body parameter's value anew; with `append`, an empty position is put
/// after each value instead of around it.
pub fn auto_place(text: &str, append: bool) -> String {
    let text = strip_markers(text);
    let chars: Vec<char> = text.chars().collect();
    // The message is the text's Latin-1 bytes, so a byte offset is a char index.
    let msg = HttpMessage::new(Bytes::bytes(&text));
    let mut ranges: Vec<(usize, usize)> =
        msg.parameters().iter().filter(|p| p.kind() != ParamType::Header).map(|p| (p.value_start(), p.value_end())).filter(|&(vs, ve)| ve >= vs && ve <= chars.len()).collect();
    // From the end, so earlier offsets stay valid.
    ranges.sort_by_key(|r| std::cmp::Reverse(r.0));
    let mut out = chars;
    for (vs, ve) in ranges {
        out.insert(ve, MARK);
        out.insert(if append { ve } else { vs }, MARK);
    }
    out.into_iter().collect()
}

/// The files of `dir` that are not hidden, in path order, each named without a `.txt`, `.lst` or
/// `.list` ending.
pub fn custom_lists(dir: &Path) -> Vec<(PathBuf, String)> {
    let Ok(read) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut files: Vec<PathBuf> = read.flatten().map(|e| e.path()).filter(|p| p.is_file() && !p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with('.'))).collect();
    files.sort();
    files
        .into_iter()
        .map(|p| {
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let shown = [".txt", ".lst", ".list"].iter().find_map(|x| name.strip_suffix(x)).unwrap_or(&name).to_string();
            (p, shown)
        })
        .collect()
}

pub fn describe_extract(x: &Extract) -> String {
    if !x.regex.is_empty() {
        return format!("regex: {}", x.regex);
    }
    let start = if x.start_after.is_empty() { "from the start".to_string() } else { format!("after \"{}\"", x.start_after) };
    let end = if x.end_at.is_empty() { "to the end of the line".to_string() } else { format!("up to \"{}\"", x.end_at) };
    format!("{start} {end}")
}

pub fn extract_row(x: &Extract) -> String {
    let name = if x.name.trim().is_empty() { String::new() } else { format!("{}: ", Bytes::trim(&x.name)) };
    format!("{name}{}", describe_extract(x))
}

/// An attack configuration being taken from the views' models (`Out`) or put back into them
/// (`In`), each setting as text under its own key. A key the configuration lacks leaves its
/// setting alone.
pub enum Config<'a> {
    Out(&'a mut BTreeMap<String, String>),
    In(&'a BTreeMap<String, String>),
}

impl Config<'_> {
    pub fn text(&mut self, key: &str, v: &mut String) {
        match self {
            Config::Out(m) => {
                m.insert(key.to_string(), v.clone());
            }
            Config::In(m) => {
                if let Some(s) = m.get(key) {
                    v.clone_from(s);
                }
            }
        }
    }

    pub fn flag(&mut self, key: &str, v: &mut bool) {
        let mut s = v.to_string();
        self.text(key, &mut s);
        *v = s == "true";
    }

    /// Text that is not a number leaves it alone.
    pub fn number<T: Display + FromStr>(&mut self, key: &str, v: &mut T) {
        let mut s = v.to_string();
        self.text(key, &mut s);
        if let Ok(n) = s.parse() {
            *v = n;
        }
    }

    /// A list: its length under `key`, each item under `key/n` (`make` stands a new one up).
    pub fn list<T>(&mut self, key: &str, v: &mut Vec<T>, make: impl Fn() -> T, mut each: impl FnMut(&mut Self, &str, &mut T)) {
        let mut n = v.len();
        self.number(key, &mut n);
        if let Config::In(m) = self {
            n = n.min(m.len().max(v.len())); // a length from a file: each item has a key of its own
        }
        v.resize_with(n, make);
        for (i, item) in v.iter_mut().enumerate() {
            each(self, &format!("{key}/{i}"), item);
        }
    }
}

fn generator<T: 'static>(set: &mut PayloadSet, index: usize) -> &mut T {
    let generator: &mut dyn Any = set.generator_mut(index);
    generator.downcast_mut().expect("the generator kept at this place in the stack")
}

/// One payload set under `p`; every generator keeps its own fields, the selected one or not.
pub fn payload_set_config(set: &mut PayloadSet, c: &mut Config, p: &str) {
    let k = |name: &str| format!("{p}{name}");
    let count = set.labels().len();
    c.number(&k("type"), &mut set.selected);
    set.selected = set.selected.min(count - 1);
    c.list(&k("list"), &mut generator::<SimpleListGenerator>(set, 0).items, String::new, |c, k, s| c.text(k, s));
    let g = generator::<RuntimeFileGenerator>(set, 1);
    let mut path = g.path.as_ref().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
    c.text(&k("file"), &mut path);
    g.path = (!path.is_empty()).then(|| PathBuf::from(path));
    let g = generator::<NumbersGenerator>(set, 2);
    c.text(&k("numbers/from"), &mut g.from);
    c.text(&k("numbers/to"), &mut g.to);
    c.text(&k("numbers/step"), &mut g.step);
    c.flag(&k("numbers/random"), &mut g.random);
    c.flag(&k("numbers/hex"), &mut g.hex);
    let g = generator::<DatesGenerator>(set, 3);
    c.text(&k("dates/from"), &mut g.from);
    c.text(&k("dates/to"), &mut g.to);
    c.text(&k("dates/step"), &mut g.step);
    c.number(&k("dates/unit"), &mut g.unit);
    g.unit = g.unit.min(3);
    c.text(&k("dates/format"), &mut g.pattern);
    let g = generator::<BruteForcerGenerator>(set, 4);
    c.text(&k("brute/charset"), &mut g.charset);
    c.text(&k("brute/min"), &mut g.min);
    c.text(&k("brute/max"), &mut g.max);
    let g = generator::<NullPayloadsGenerator>(set, 5);
    c.flag(&k("null/indefinite"), &mut g.indefinite);
    c.text(&k("null/count"), &mut g.count_field);
    c.list(&k("substitution"), &mut generator::<CharacterSubstitutionGenerator>(set, 6).rows, Default::default, |c, k, r| {
        c.text(&format!("{k}/from"), &mut r.0);
        c.text(&format!("{k}/to"), &mut r.1);
    });
    for (i, on) in generator::<CaseSubstitutionGenerator>(set, 7).modes.iter_mut().enumerate() {
        c.flag(&k(&format!("case/{i}")), on);
    }
    let g = generator::<CustomIteratorGenerator>(set, 8);
    for i in 0..POSITIONS {
        c.text(&k(&format!("iterator/{i}/items")), &mut g.items[i]);
        c.text(&k(&format!("iterator/{i}/separator")), &mut g.separators[i]);
    }
    let g = generator::<CharacterBlocksGenerator>(set, 9);
    c.text(&k("blocks/base"), &mut g.base);
    c.text(&k("blocks/min"), &mut g.min);
    c.text(&k("blocks/max"), &mut g.max);
    c.text(&k("blocks/step"), &mut g.step);
    let g = generator::<CharacterFrobberGenerator>(set, 10);
    c.flag(&k("frobber/string"), &mut g.from_string);
    c.text(&k("frobber/literal"), &mut g.literal);
    let g = generator::<BitFlipperGenerator>(set, 11);
    c.flag(&k("flipper/string"), &mut g.from_string);
    c.text(&k("flipper/literal"), &mut g.literal);
    c.flag(&k("flipper/hex"), &mut g.as_hex);
    for (i, on) in g.bits.iter_mut().enumerate() {
        c.flag(&k(&format!("flipper/bit/{i}")), on);
    }
    let pp = &mut set.processor;
    let mut known = Vec::new();
    c.list(
        &k("rule"),
        &mut pp.rules,
        || Rule::new(RuleKind::Prefix),
        |c, k, r| {
            c.flag(&format!("{k}/enabled"), &mut r.enabled);
            let mut kind = r.kind.label().to_string();
            c.text(&format!("{k}/kind"), &mut kind);
            let found = RuleKind::VALUES.iter().copied().find(|x| x.label() == kind);
            known.push(found.is_some());
            r.kind = found.unwrap_or(r.kind);
            c.text(&format!("{k}/a"), &mut r.a);
            c.text(&format!("{k}/b"), &mut r.b);
            c.number(&format!("{k}/from"), &mut r.from);
            c.number(&format!("{k}/length"), &mut r.length);
        },
    );
    // A rule of a kind this build lacks, from an older build's configuration, is dropped.
    let mut known = known.into_iter();
    pp.rules.retain(|_| known.next().unwrap_or(true));
    c.flag(&k("encode"), &mut pp.encode_on);
    c.text(&k("encode/chars"), &mut pp.url_chars);
}

/// The Settings pane, each control by key.
pub fn options_config(o: &mut OptionsPanel, c: &mut Config) {
    let flags = [
        ("contentLength", &mut o.update_content_length),
        ("connection", &mut o.set_connection_header),
        ("storeRequests", &mut o.store_requests),
        ("storeResponses", &mut o.store_responses),
        ("fullPayloads", &mut o.store_full_payloads),
        ("saveToProject", &mut o.save_to_project),
        ("baseline", &mut o.baseline_request),
        ("dos", &mut o.dos_mode),
        ("autoPause", &mut o.auto_pause),
        ("pauseAppears", &mut o.pause_appears),
        ("pauseRegex", &mut o.pause_regex),
        ("pauseCase", &mut o.pause_case),
        ("flagMatches", &mut o.flag_matches),
        ("matchRegex", &mut o.match_regex),
        ("matchCase", &mut o.match_case),
        ("matchNoHeaders", &mut o.match_no_headers),
        ("extract", &mut o.extract_on),
        ("payloadGrep", &mut o.payload_grep),
        ("payloadCase", &mut o.payload_case),
        ("payloadNoHeaders", &mut o.payload_no_headers),
        ("payloadPreEncoded", &mut o.payload_pre_encoded),
        ("redirectCookies", &mut o.redirect_cookies),
        ("h1Override", &mut o.h1_override),
        ("h1Reuse", &mut o.h1_reuse),
        ("h2Override", &mut o.h2_override),
        ("h2Default", &mut o.h2_default),
    ];
    for (key, v) in flags {
        c.flag(key, v);
    }
    c.text("retries", &mut o.retries);
    c.text("retryPause", &mut o.retry_pause);
    c.text("extractMax", &mut o.extract_max);
    c.number("follow", &mut o.follow);
    o.follow = o.follow.min(3);
    c.list("pause", &mut o.pause_list, String::new, |c, k, s| c.text(k, s));
    c.list("grep", &mut o.grep_list, String::new, |c, k, s| c.text(k, s));
    c.list("extracts", &mut o.extracts, Extract::default, |c, k, x| {
        c.text(&format!("{k}/name"), &mut x.name);
        c.text(&format!("{k}/after"), &mut x.start_after);
        c.text(&format!("{k}/upTo"), &mut x.end_at);
        c.text(&format!("{k}/regex"), &mut x.regex);
        c.flag(&format!("{k}/case"), &mut x.case_sensitive);
        c.flag(&format!("{k}/noHeaders"), &mut x.exclude_headers);
        c.number(&format!("{k}/max"), &mut x.max_length);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rule_of_an_unknown_kind_is_skipped_on_load() {
        let m: BTreeMap<String, String> = [("rule", "2"), ("rule/0/kind", "Invoke extension"), ("rule/1/kind", "Add suffix"), ("rule/1/a", "!")]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let mut set = PayloadSet::new();
        payload_set_config(&mut set, &mut Config::In(&m), "");
        assert_eq!(set.processor.rules.len(), 1);
        assert_eq!((set.processor.rules[0].kind, set.processor.rules[0].a.as_str()), (RuleKind::Suffix, "!"));
    }

    #[test]
    fn a_list_is_no_longer_than_the_configuration_that_holds_it() {
        let m = BTreeMap::from([("list".to_string(), usize::MAX.to_string()), ("list/0".to_string(), "a".to_string())]);
        let mut v: Vec<String> = Vec::new();
        Config::In(&m).list("list", &mut v, String::new, |c, k, s| c.text(k, s));
        assert_eq!(v, ["a", ""]);
        Config::In(&BTreeMap::new()).list("list", &mut v, String::new, |c, k, s| c.text(k, s));
        assert_eq!(v, ["a", ""], "a key that is not there leaves the list alone");
    }
}
