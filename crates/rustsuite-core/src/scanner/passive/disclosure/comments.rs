//! The rule on suspicious comments, those of a page and those in its scripts, and what finds the latter.

use std::ops::Range;
use std::sync::LazyLock;

use memchr::memmem;
use regex::Regex;

use super::kinds::SUSPICIOUS_COMMENT;
use crate::scanner::{Exchange, Hit, Threshold};

/// Of these the first that is in a comment is what it is reported for.
const WORDS: [&str; 16] = ["TODO", "FIXME", "BUG", "BUGS", "XXX", "QUERY", "DB", "ADMIN", "ADMINISTRATOR", "USER", "USERNAME", "SELECT", "WHERE", "FROM", "LATER", "DEBUG"];
/// How many characters of a comment are told, and how many on either side of the word are its evidence.
const TOLD: usize = 128;
const AROUND: usize = 20;

pub fn suspicious_comments(e: &Exchange, _: Threshold, hits: &mut Vec<Hit>) {
    static PATTERNS: LazyLock<[Regex; WORDS.len()]> = LazyLock::new(|| WORDS.map(|word| Regex::new(&format!(r"(?i-u)\b{word}\b")).expect("static pattern")));
    if !e.is_text() || e.is_font() {
        return;
    }
    // For each word the first comment with it, where in that it is, and how many there are.
    let mut found: [Option<(String, Range<usize>, usize)>; WORDS.len()] = Default::default();
    let mut look_at = |comment: &str| {
        if let Some((i, word)) = PATTERNS.iter().enumerate().find_map(|(i, re)| Some((i, re.find(comment)?.range()))) {
            found[i].get_or_insert_with(|| (comment.to_string(), word, 0)).2 += 1;
        }
    };
    if e.is_javascript() {
        script_comments(e.body()).into_iter().for_each(look_at);
    } else {
        // One that ends where the page does has nothing that closes it, and is not looked at.
        let end = |text: &str| text.as_bytes().as_ptr_range().end;
        let closed = |comment: &&str| end(comment) != end(e.html().text());
        e.html().comments().filter(closed).for_each(|comment| look_at(&format!("<!--{comment}-->")));
        e.html().elements("script").flat_map(|script| script_comments(script.content())).for_each(look_at);
    }
    for (word, (comment, at, count)) in WORDS.iter().zip(found).filter_map(|(word, found)| Some((word, found?))) {
        let times = if count > 1 { format!("{count} times, the first ") } else { String::new() };
        let told: String = comment.chars().take(TOLD).collect();
        hits.push(
            SUSPICIOUS_COMMENT
                .hit()
                .evidence(around(&comment, at))
                .other(format!("The following pattern was used: \\b{word}\\b and was detected {times}in likely comment: \"{told}\".")),
        );
    }
}

/// What is at `at` in `text`, with [`AROUND`] characters more on either side.
fn around(text: &str, at: Range<usize>) -> &str {
    let start = text[..at.start].char_indices().rev().take(AROUND).last().map_or(at.start, |(i, _)| i);
    let end = text[at.end..].char_indices().nth(AROUND).map_or(text.len(), |(i, _)| at.end + i);
    &text[start..end]
}

/// How each block starts and ends, and whether it is a comment. That a script has HTML comments is ZAP's reading: browsers
/// take only the line.
const BLOCKS: [(&str, &str, bool); 3] = [("/*", "*/", true), ("<!--", "-->", true), ("<![CDATA[", "]]>", false)];

/// After one of these a `/` starts a regular expression. After any other word it divides.
const OPERATORS: [&str; 16] = ["await", "case", "default", "delete", "do", "else", "extends", "in", "instanceof", "new", "of", "return", "throw", "typeof", "void", "yield"];

/// The comments of a script, whole. None for one without `//` and `/*`. What is in strings, templates and regular
/// expressions is none, but for what a template puts in with `${`. Every part of the script is read a few times at most.
fn script_comments(js: &str) -> Vec<&str> {
    let b = js.as_bytes();
    let mut comments = Vec::new();
    if !js.contains("//") && !js.contains("/*") {
        return comments;
    }
    let last_end = BLOCKS.map(|(_, end, _)| memmem::rfind(b, end.as_bytes()));
    // How many braces are open in each `${` that is.
    let mut templates: Vec<usize> = Vec::new();
    // For each quote up to where it is known to have no other, so that this is not looked for from each one of them.
    let mut alone = [0; 128];
    // Whether the last thing was a value, so that a `/` divides it.
    let mut value = false;
    let mut at = 0;
    while let Some(&c) = b.get(at) {
        let next = at + 1;
        let block = BLOCKS.iter().zip(last_end).find(|((start, ..), last)| b[at..].starts_with(start.as_bytes()) && last.is_some_and(|last| last >= at + start.len()));
        if let Some((&(start, end, is_comment), _)) = block {
            let from = at + start.len();
            let after = memmem::find(&b[from..], end.as_bytes()).map_or(b.len(), |i| from + i + end.len());
            if is_comment {
                comments.push(&js[at..after]);
            }
            at = after;
            continue;
        }
        at = match c {
            b'/' if b.get(next) == Some(&b'/') => {
                let end = js[at..].find(['\n', '\r', '\u{2028}', '\u{2029}']).map_or(b.len(), |i| at + i);
                comments.push(&js[at..end]);
                end
            }
            b'/' if value => {
                value = false;
                next
            }
            b'"' | b'\'' | b'/' if at >= alone[usize::from(c)] => match literal_end(b, at) {
                Ok(end) => {
                    value = true;
                    end
                }
                Err(end) => {
                    alone[usize::from(c)] = end;
                    next
                }
            },
            b'`' | b'}' if c == b'`' || templates.last() == Some(&0) => {
                if c == b'}' {
                    templates.pop();
                }
                let (end, code) = template_end(b, next);
                if code {
                    templates.push(0);
                }
                value = !code;
                end
            }
            b'{' | b'}' => {
                if let Some(open) = templates.last_mut() {
                    *open = if c == b'{' { *open + 1 } else { *open - 1 };
                }
                value = false;
                next
            }
            b'+' | b'-' if b.get(next) == Some(&c) => {
                value = true;
                next + 1
            }
            _ if is_word(&c) => {
                let end = b[at..].iter().position(|c| !is_word(c)).map_or(b.len(), |i| at + i);
                value = !OPERATORS.iter().any(|word| word.as_bytes() == &b[at..end]);
                end
            }
            _ => {
                value = matches!(c, b')' | b']') || value && (c.is_ascii_whitespace() || matches!(c, b'"' | b'\'' | b'\\'));
                next
            }
        };
    }
    comments
}

fn is_word(c: &u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'_' | b'$' | 0x80..)
}

/// After the string or the regular expression that starts at `at`. The error is where its line ends without it.
fn literal_end(b: &[u8], at: usize) -> Result<usize, usize> {
    let quote = b[at];
    // In a regular expression, whether in `[...]`, where a `/` is one like any other.
    let mut class = false;
    let mut i = at + 1;
    while let Some(&c) = b.get(i) {
        match c {
            b'\\' if b[i + 1..].starts_with(b"\r\n") => i += 2,
            b'\\' => i += 1,
            b'\r' | b'\n' => return Err(i),
            b'[' if quote == b'/' => class = true,
            b']' => class = false,
            _ if c == quote && !class => return Ok(i + 1),
            _ => {}
        }
        i += 1;
    }
    Err(b.len())
}

/// Where the text of a template stops that goes on at `at`, and whether that is for code, after `${`, or its end.
fn template_end(b: &[u8], mut at: usize) -> (usize, bool) {
    while let Some(&c) = b.get(at) {
        match c {
            b'`' => return (at + 1, false),
            b'$' if b.get(at + 1) == Some(&b'{') => return (at + 2, true),
            b'\\' => at += 2,
            _ => at += 1,
        }
    }
    (b.len(), false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scanner::passive::testing::hits;
    use crate::scanner::{Confidence, Severity};

    /// The evidence and what else there is to say of what a page of this type has.
    fn suspicious(path: &str, content_type: &str, body: &str) -> Vec<(String, String)> {
        let rule = super::super::RULES.iter().find(|r| r.id == 10027).unwrap();
        let hits = hits(rule, &format!("GET http://example.com{path} HTTP/1.1"), &format!("HTTP/1.1 200 OK\nContent-Type: {content_type}\n\n{body}"));
        assert!(hits.iter().all(|h| (h.risk, h.confidence) == (Severity::Info, Confidence::Firm)));
        hits.into_iter().map(|h| (h.evidence, h.other)).collect()
    }

    fn other(word: &str, times: &str, comment: &str) -> String {
        format!("The following pattern was used: \\b{word}\\b and was detected {times}in likely comment: \"{comment}\".")
    }

    #[test]
    fn suspicious_comments_are_found_once_for_each_word() {
        let (js, html) = ("text/javascript;charset=ISO-8859-1", "text/html;charset=ISO-8859-1");
        let after_array = |comment: &str| format!("myArray = [\"success\",\"FIXME\"]\n{comment}\nLine 3\n");
        let (two, twice) = ("// FIXME: DO something", "2 times, the first ");
        for (content_type, body, found) in [
            (js, after_array("/* FIXME: admin:admin01$ */"), Some(other("FIXME", "", "/* FIXME: admin:admin01$ */"))),
            (js, after_array("/*FIXME: admin:admin01$*/"), Some(other("FIXME", "", "/*FIXME: admin:admin01$*/"))),
            (js, after_array("// FIXME: admin:admin01$"), Some(other("FIXME", "", "// FIXME: admin:admin01$"))),
            (js, after_array("//FIXME: admin:admin01$"), Some(other("FIXME", "", "//FIXME: admin:admin01$"))),
            (js, after_array("Line 2"), None),
            (js, "Some text <script>Some Script Element FixMeNot: DO something </script>\nLine 2\n".into(), None),
            (js, format!("Some text <script>Some Script Element {two}\n{two} else </script>\nLine 2\n"), Some(other("FIXME", twice, two))),
            (js, "Some <script>text, nothing suspicious here...</script>\nLine 2\n".into(), None),
            (js, "function fooFunction() {\n  var bar = 'Some text // ADMINISTRATOR fake comment';\n}\n".into(), None),
            (js, "function fooFunction() {\n  var bar = 'Some text /* ADMINISTRATOR fake comment */';\n}\n".into(), None),
            (html, "Some text <!-- FIXME: foo bar -->\n<!-- FIXME: foo bar --> <H1>Heading</H1>\n".into(), Some(other("FIXME", twice, "<!-- FIXME: foo bar -->"))),
            (
                html,
                "<h1>Some text <script>Some Script Element // todo DO something\n</script></h1>\n<b>No script here</b>\n".into(),
                Some(other("TODO", "", "// todo DO something")),
            ),
            (html, "<h1>Some text <script>myArray = [\"admin\", \"password\"]\n</script></h1>\n<b>No script here</b>\n".into(), None),
            (html, "<h1>Some text <script>Some Html Element Fix: DO something </script></h1>\n<b>No script here</b>\n".into(), None),
            (
                html,
                "<h1>Some text <!--Some Html comment FixMe: DO something --></h1>\n<b>No script here</b>\n".into(),
                Some(other("FIXME", "", "<!--Some Html comment FixMe: DO something -->")),
            ),
            (html, "<h1>Some text <!--Some Html comment Fix: DO something --></h1>\n<b>No script here</b>\n".into(), None),
            (html, "<!-- TODO: never closed".into(), None),
            (html, "<!-- TODO --> <!-- TODO ".into(), Some(other("TODO", "", "<!-- TODO -->"))),
            (html, "<h1>Some text <!-- Nothing special here --></h1>\n<b>Welcome to Zaproxy</b>\n".into(), None),
            (html, String::new(), None),
            ("application/octet-stream;charset=ISO-8859-1", "Some text <script>Some Script Element // FixMe: DO something </script>\nLine 2\n".into(), None),
            (html, "<script>\n<![CDATA[\nvar x = 10;\nif (x > 5) {\n// ... some code ...\n}\n]]>\n</script>\n".into(), None),
            (html, "<script><!--\nconst x = \"Not FixMe which would be a FP.\";\n--></script>\n".into(), None),
            (html, "<script>\n<!-- TODO comment\nconsole.log(\"a\"); <!-- TODO comment\nconsole.log(\"b\");\n--> TODO comment\n<!-- TODO comment -->\n</script>\n".into(), None),
            // No more than is of use of a long one.
            ("text/javascript", format!("// TODO {}", "\u{e9}".repeat(200)), Some(other("TODO", "", &format!("// TODO {}", "\u{e9}".repeat(120))))),
        ] {
            assert_eq!(suspicious("/", content_type, &body).into_iter().map(|(_, other)| other).collect::<Vec<_>>(), Vec::from_iter(found), "{body}");
        }
        for path in ["/shop-icons.woff", "/shop-icons.TTF"] {
            assert_eq!(suspicious(path, "text/html", "<!-- FixMe: DO something -->"), []);
        }
    }

    #[test]
    fn the_evidence_is_the_word_and_what_is_around_it() {
        for (comment, evidence) in [
            ("// FIXME", "// FIXME"),
            ("// FIXME         1         2|", "// FIXME         1         2"),
            ("// |2         1         FIXME", "2         1         FIXME"),
            ("// |2         1         FIXME         1         2|", "2         1         FIXME         1         2"),
            ("// \u{e9}\u{e9}2      \u{e9}\u{e9}1         FIXME         1         \u{e9}\u{e9}", "\u{e9}2      \u{e9}\u{e9}1         FIXME         1         \u{e9}"),
        ] {
            assert_eq!(suspicious("/", "application/javascript", comment)[0].0, evidence);
        }
    }

    #[test]
    fn comments_of_a_script_are_told_from_what_looks_like_them() {
        for (js, comments) in [
            ("a // b\r\nc /* d\n * e */ f // g", vec!["// b", "/* d\n * e */", "// g"]),
            ("a = 'it\\'s // no'; b = \"\\\\\"; // yes", vec!["// yes"]),
            ("a = 'one \\\n // no'; b = 'two \\\r\n // no' // yes", vec!["// yes"]),
            ("a = /[/*'\"]\\/\\/ /g; // yes", vec!["// yes"]),
            ("a.replace(/\"/g, '') // yes", vec!["// yes"]),
            ("return /'/.test(a) // yes", vec!["// yes"]),
            ("a = b / c; d = '/'; // yes", vec!["// yes"]),
            ("a = (b) / 2 / c[0] / 3; d++ / 4 // yes '", vec!["// yes '"]),
            ("a = `x // no ${b + `/* no */ ${{c: 1}.c /* yes */}` /* and */} // no \\` // no`; // yes", vec!["/* yes */", "/* and */", "// yes"]),
            // Quotes that nothing closes are only themselves.
            ("don't // yes\n5\" /* this */", vec!["// yes", "/* this */"]),
            ("a = 1 /* never closed // yes", vec!["// yes"]),
            ("a <!-- b\n--> // yes", vec!["<!-- b\n-->", "// yes"]),
            ("<![CDATA[ // no ]]> // yes", vec!["// yes"]),
            ("a = `never closed // no", vec![]),
            ("} } } ${ /* yes */ }", vec!["/* yes */"]),
            ("\u{e9} = '\\\u{e9}' // \u{e9}\u{2028}'", vec!["// \u{e9}"]),
        ] {
            assert_eq!(script_comments(js), comments, "{js}");
        }
    }

    #[test]
    fn a_hostile_script_takes_no_longer_than_another() {
        let started = std::time::Instant::now();
        for part in ["/*", "/**/", "<!--", "'\\'", "\"\\\"", "/[", "/\\/", "=/a", "`${", "`${{", "`", "}", "'\"", "//\n", "/*\n", "<![CDATA[", "\u{e9}"] {
            script_comments(&format!("//\n{}", part.repeat(200_000)));
        }
        assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());
    }
}
