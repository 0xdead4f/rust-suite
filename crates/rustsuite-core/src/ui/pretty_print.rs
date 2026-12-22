//! The Pretty view's formatting of JSON, markup, CSS and JavaScript bodies. Only white space
//! changes; a body that is not what a function expects comes back as it was.

use crate::core::Bytes;
use std::sync::LazyLock;

pub struct PrettyPrint;

const INDENT: &str = "  ";
/// Deeper levels are indented no further: the body is the server's, and each line pays for its depth.
const MAX_INDENT: usize = 32;

const VOID: &[&str] = &["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source", "track", "wbr"];

static NEWLINE_RUN: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(?-u:\s)*\r?\n(?-u:\s)*").expect("static pattern"));

fn collapse_newlines(s: &str) -> String {
    NEWLINE_RUN.replace_all(s, " ").into_owned()
}

fn newline(out: &mut String, depth: usize) {
    out.push('\n');
    for _ in 0..depth.min(MAX_INDENT) {
        out.push_str(INDENT);
    }
}

fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

impl PrettyPrint {
    /// Bodies above this many characters are shown as they arrived.
    pub const MAX_CHARS: usize = 4_000_000;

    /// Break lines longer than `max` UTF-16 units into display lines; a surrogate pair is never split.
    pub fn wrap_long_lines(text: &str, max: i32) -> String {
        let Ok(max) = usize::try_from(max) else { return text.to_string() };
        if max == 0 || utf16_len(text) <= max {
            return text.to_string();
        }
        let mut out = String::with_capacity(text.len() + text.len() / max + 16);
        let mut chars = 0;
        let mut it = text.chars().peekable();
        while let Some(c) = it.next() {
            out.push(c);
            if c == '\r' || c == '\n' {
                chars = 0;
                continue;
            }
            chars += c.len_utf16();
            if chars >= max {
                if !matches!(it.peek(), Some('\r' | '\n')) {
                    out.push('\n');
                }
                chars = 0;
            }
        }
        out
    }

    /// Reformat a whole message by content type; the head is kept as it is.
    pub fn message(text: &str, content_type: &str) -> String {
        if utf16_len(text) > Self::MAX_CHARS {
            return text.to_string();
        }
        let split = text.find("\r\n\r\n").map(|i| i + 4).or_else(|| text.find("\n\n").map(|i| i + 2));
        let Some(split) = split else { return text.to_string() };
        let (head, body) = text.split_at(split);
        if body.trim().is_empty() {
            return text.to_string();
        }
        let ct = content_type.to_lowercase();
        let trimmed = Bytes::trim(body);
        let mut out = if ct.contains("json") || trimmed.starts_with('{') || trimmed.starts_with('[') {
            Self::json(body)
        } else if ct.contains("html") || ct.contains("xml") || trimmed.starts_with('<') {
            Self::markup(body)
        } else if ct.contains("css") {
            let mut out = String::new();
            Self::css(body.trim(), &mut out, 0);
            out.split_off(usize::from(out.starts_with('\n')))
        } else if ct.contains("javascript") || ct.contains("ecmascript") {
            Self::js(body)
        } else {
            return text.to_string();
        };
        // A body that ended its last line still does: the line after it stays.
        if out != body && body.ends_with('\n') && !out.ends_with('\n') {
            out.push('\n');
        }
        format!("{head}{out}")
    }

    /// For each line of `pretty`, the 1-based line of `raw` it begins, or 0 where it continues one
    /// already numbered. `None` when the texts are the same, or differ in more than white space.
    pub fn source_lines(raw: &str, pretty: &str) -> Option<Vec<usize>> {
        let r = raw.replace("\r\n", "\n");
        let p = pretty.replace("\r\n", "\n");
        if r == p {
            return None;
        }
        let raw_lines: Vec<&str> = r.split('\n').collect();
        let rc: Vec<char> = r.chars().collect();
        let lines: Vec<&str> = p.split('\n').collect();
        let mut out = vec![0; lines.len()];
        let (mut ri, mut rline, mut cur, mut last) = (0, 1, 0, 0);
        for (k, line) in lines.iter().enumerate() {
            let mut begun = false;
            for c in line.chars() {
                if char::is_whitespace(c) {
                    continue;
                }
                while ri < rc.len() && char::is_whitespace(rc[ri]) {
                    if rc[ri] == '\n' {
                        rline += 1;
                    }
                    ri += 1;
                }
                if ri >= rc.len() || rc[ri] != c {
                    return None;
                }
                if !begun {
                    begun = true;
                    if rline > last {
                        out[k] = rline;
                        last = rline;
                    }
                }
                ri += 1;
                cur = rline;
            }
            if !begun {
                // An empty line is the source's own when the next source line is empty too.
                let next = cur + 1;
                if next > last && next <= raw_lines.len() && raw_lines[next - 1].trim().is_empty() {
                    out[k] = next;
                    last = next;
                    cur = next;
                }
            }
        }
        Some(out)
    }

    /// One member per line, two spaces a level; values one after another (JSON lines) each start a
    /// line. Bracket kinds are not matched: `{]` passes.
    pub fn json(body: &str) -> String {
        let s: Vec<char> = Bytes::trim(body).chars().collect();
        if !matches!(s.first(), Some('{' | '[')) {
            return body.to_string();
        }
        let mut out = String::with_capacity(body.len() + body.len() / 4);
        let mut depth = 0usize;
        let mut in_string = false;
        let mut i = 0;
        while i < s.len() {
            let c = s[i];
            if in_string {
                out.push(c);
                if c == '\\' && i + 1 < s.len() {
                    i += 1;
                    out.push(s[i]);
                } else if c == '"' {
                    in_string = false;
                }
                i += 1;
                continue;
            }
            match c {
                '"' => {
                    in_string = true;
                    out.push(c);
                }
                '{' | '[' => {
                    if depth == 0 && !out.is_empty() {
                        out.push('\n');
                    }
                    out.push(c);
                    let mut next = i + 1;
                    while next < s.len() && char::is_whitespace(s[next]) {
                        next += 1;
                    }
                    if next < s.len() && matches!(s[next], '}' | ']') {
                        out.push(s[next]);
                        i = next;
                    } else {
                        depth += 1;
                        newline(&mut out, depth);
                    }
                }
                '}' | ']' => {
                    let Some(d) = depth.checked_sub(1) else { return body.to_string() };
                    depth = d;
                    newline(&mut out, depth);
                    out.push(c);
                }
                ',' => {
                    out.push(c);
                    newline(&mut out, depth);
                }
                ':' => out.push(c),
                _ => {
                    if !char::is_whitespace(c) {
                        out.push(c);
                    }
                }
            }
            i += 1;
        }
        if depth != 0 || in_string {
            return body.to_string();
        }
        out
    }

    /// Each tag on its own line, two spaces a level. HTML's implied ends (`<li>` after `<li>`, a
    /// block after `<p>`, ...) are honoured unless the text is XML; comments, CDATA, script, pre and
    /// textarea are kept as written.
    pub fn markup(body: &str) -> String {
        let s: Vec<char> = Bytes::trim(body).chars().collect();
        if s.first() != Some(&'<') {
            return body.to_string();
        }
        let html = !starts_at(&s, 0, "<?xml");
        let n = s.len();
        let mut out = String::with_capacity(body.len() + body.len() / 3);
        let mut open: Vec<String> = Vec::new();
        let mut i = 0;
        while i < n {
            if s[i] == '<' {
                let comment = starts_at(&s, i, "<!--");
                let cdata = starts_at(&s, i, "<![CDATA[");
                let end = match (comment, cdata) {
                    (true, _) => find_at(&s, "-->", i).map_or(n, |e| e + 3),
                    (_, true) => find_at(&s, "]]>", i).map_or(n, |e| e + 3),
                    _ => tag_end(&s, i),
                };
                let tag: String = s[i..end].iter().collect();
                let name = tag_name(&s[i..end]);
                let closing = tag.starts_with("</");
                let declaration = tag.starts_with("<!") || tag.starts_with("<?");
                let self_closing = tag.ends_with("/>") || declaration || VOID.contains(&name.as_str());
                if closing {
                    // Looked for among the nearest only, or stray end tags would cost the whole depth each.
                    let near = open.len().saturating_sub(1000);
                    if let Some(k) = open[near..].iter().rposition(|o| *o == name) {
                        open.truncate(near + k);
                    }
                } else if html && !declaration {
                    while open.last().is_some_and(|top| implied_end(top, &name)) {
                        open.pop();
                    }
                }
                if !out.is_empty() {
                    newline(&mut out, open.len());
                }
                out.push_str(&tag);
                i = end;
                if !closing && !self_closing {
                    open.push(name.clone());
                    let depth = open.len();
                    if matches!(name.as_str(), "script" | "style" | "pre" | "textarea") {
                        // Script, style, pre and textarea content as written, indented as one block.
                        let close = index_of_ignore_case(&s, &format!("</{name}"), i).unwrap_or(n);
                        let raw: String = s[i..close].iter().collect();
                        let raw = raw.trim();
                        if !raw.is_empty() && name == "style" {
                            Self::css(raw, &mut out, depth);
                        } else if !raw.is_empty() {
                            let mut lines: Vec<&str> = raw.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).collect();
                            while lines.last().is_some_and(|l| l.is_empty()) {
                                lines.pop();
                            }
                            for line in lines {
                                newline(&mut out, depth);
                                out.push_str(line.trim());
                            }
                        }
                        i = close;
                    }
                }
            } else {
                let next = (i..n).find(|&j| s[j] == '<').unwrap_or(n);
                let text: String = s[i..next].iter().collect();
                let text = text.trim();
                if !text.is_empty() {
                    newline(&mut out, open.len());
                    out.push_str(&collapse_newlines(text));
                }
                i = next;
            }
        }
        out
    }

    /// One statement to a line, two spaces a brace. A `;` or `,` inside brackets (`for (;;)`,
    /// `f(a, b)`) is not a break, and the source's own line breaks are kept.
    // ponytail: a regular expression is told from a division by the char before it only; a
    // `/` after `)` or a name is division, so `if (x) /re/.test(y)` misreads (display only).
    pub fn js(body: &str) -> String {
        let s: Vec<char> = Bytes::trim(body).chars().collect();
        let n = s.len();
        let mut out = String::with_capacity(body.len() + body.len() / 4);
        // Open brackets inside each open brace (a function's body inside `(function(){` starts at 0).
        let (mut parens, mut i) = (vec![0usize], 0);
        let mut bol = true; // at the start of a line: no space owed
        let mut last = ' '; // the last char written that is not white space
        let put = |out: &mut String, text: &[char], bol: &mut bool, last: &mut char| {
            out.extend(text);
            *bol = false;
            if let Some(&c) = text.iter().rev().find(|c| !char::is_whitespace(**c)) {
                *last = c;
            }
        };
        while i < n {
            let c = s[i];
            if c == '"' || c == '\'' || c == '`' {
                let end = string_end(&s, i);
                put(&mut out, &s[i..end], &mut bol, &mut last);
                i = end;
                continue;
            }
            if c == '/' && s.get(i + 1) == Some(&'/') {
                let end = (i..n).find(|&j| s[j] == '\n').unwrap_or(n);
                put(&mut out, &s[i..end], &mut bol, &mut last);
                newline(&mut out, parens.len() - 1);
                bol = true;
                i = end + 1;
                continue;
            }
            if c == '/' && s.get(i + 1) == Some(&'*') {
                let end = find_at(&s, "*/", i + 2).map_or(n, |e| e + 2);
                put(&mut out, &s[i..end], &mut bol, &mut last);
                i = end;
                continue;
            }
            if c == '/' && "(,=:[!&|?{};+-*%<>~^".contains(last) {
                let mut class = false;
                let mut j = i + 1;
                let limit = n.min(i + 10_000); // each unfinished one on a line is read this far again
                while j < limit && s[j] != '\n' && (class || s[j] != '/') {
                    match s[j] {
                        '\\' if s.get(j + 1) != Some(&'\n') => j += 1,
                        '[' => class = true,
                        ']' => class = false,
                        _ => {}
                    }
                    j += 1;
                }
                // Unterminated on its line: a division after all.
                if j < n && s[j] == '/' {
                    let end = (j + 1..n).find(|&k| !s[k].is_ascii_alphabetic()).unwrap_or(n);
                    put(&mut out, &s[i..end], &mut bol, &mut last);
                    i = end;
                    continue;
                }
            }
            if char::is_whitespace(c) {
                let end = (i..n).find(|&j| !char::is_whitespace(s[j])).unwrap_or(n);
                if s[i..end].contains(&'\n') {
                    if !bol {
                        newline(&mut out, parens.len() - 1);
                        bol = true;
                    }
                } else if !bol {
                    out.push(' ');
                }
                i = end;
                continue;
            }
            let top = parens.len() - 1;
            match c {
                '(' | '[' => parens[top] += 1,
                ')' | ']' => parens[top] = parens[top].saturating_sub(1),
                '{' => parens.push(0),
                '}' => {
                    if top == 0 {
                        return body.to_string();
                    }
                    parens.pop();
                    if bol {
                        // A line already begun (by the source's own break) at the inner depth.
                        out.truncate(out.rfind('\n').unwrap_or(0));
                        newline(&mut out, top - 1);
                    } else if !out.ends_with('{') {
                        newline(&mut out, top - 1);
                    }
                }
                _ => {}
            }
            put(&mut out, &s[i..=i], &mut bol, &mut last);
            i += 1;
            let at = (i..n).find(|&j| !char::is_whitespace(s[j])).unwrap_or(n);
            let next = s.get(at).copied();
            let breaks = match c {
                '{' => next != Some('}'),
                ';' | ',' => parens[parens.len() - 1] == 0,
                '}' => {
                    let word: String = s[at..].iter().take_while(|c| c.is_ascii_alphabetic()).collect();
                    !matches!(next, Some(';' | ',' | ')' | ']' | '.' | '(')) && !matches!(word.as_str(), "else" | "catch" | "finally")
                }
                _ => false,
            };
            if breaks && next.is_some() {
                newline(&mut out, parens.len() - 1);
                bol = true;
                i = at;
            }
        }
        if parens.len() != 1 {
            return body.to_string();
        }
        out
    }

    /// A style sheet appended to `out` at `depth`, one declaration to a line. `raw` is already stripped.
    pub fn css(raw: &str, out: &mut String, depth: usize) {
        let r: Vec<char> = raw.chars().collect();
        let n = r.len();
        let mut level = 0usize;
        let mut line = String::new();
        let mut i = 0;
        while i < n {
            let c = r[i];
            if c == '"' || c == '\'' {
                let j = string_end(&r, i);
                line.extend(&r[i..j]);
                i = j - 1;
            } else if c == '/' && i + 1 < n && r[i + 1] == '*' {
                let j = find_at(&r, "*/", i + 2).map_or(n, |j| j + 2);
                line.extend(&r[i..j]);
                i = j - 1;
            } else if c == '(' {
                // url(...) and the like: taken whole, so a ; or } inside is not a break.
                let (mut open, mut j) = (1, i + 1);
                while j < n && open > 0 {
                    match r[j] {
                        '(' => open += 1,
                        ')' => open -= 1,
                        _ => {}
                    }
                    j += 1;
                }
                let part: String = r[i..j].iter().collect();
                line.push_str(&collapse_newlines(&part));
                i = j - 1;
            } else if c == '{' {
                css_line(out, depth + level, &mut line, "{");
                level += 1;
            } else if c == ';' {
                css_line(out, depth + level, &mut line, ";");
            } else if c == '}' {
                if !line.trim().is_empty() {
                    css_line(out, depth + level, &mut line, "");
                }
                level = level.saturating_sub(1);
                line.clear();
                css_line(out, depth + level, &mut line, "}");
            } else if char::is_whitespace(c) {
                // Runs of space collapse to one; none at the start of a line or after a colon or comma.
                if line.chars().next_back().is_some_and(|l| !" :,".contains(l)) {
                    line.push(' ');
                }
            } else {
                if (c == ':' || c == ',') && line.ends_with(' ') && level > 0 {
                    line.pop();
                }
                line.push(c);
            }
            i += 1;
        }
        if !line.trim().is_empty() {
            css_line(out, depth + level, &mut line, "");
        }
    }
}

/// One past the quote that ends the string starting at `from`; a backslash escapes what follows it.
fn string_end(s: &[char], from: usize) -> usize {
    let mut j = from + 1;
    while j < s.len() && s[j] != s[from] {
        j += if s[j] == '\\' { 2 } else { 1 };
    }
    s.len().min(j + 1)
}

/// An open `top` is closed by the start of `name`.
fn implied_end(top: &str, name: &str) -> bool {
    const BLOCKS: &[&str] = &[
        "address",
        "article",
        "aside",
        "blockquote",
        "details",
        "div",
        "dl",
        "fieldset",
        "figcaption",
        "figure",
        "footer",
        "form",
        "h1",
        "h2",
        "h3",
        "h4",
        "h5",
        "h6",
        "header",
        "hr",
        "main",
        "nav",
        "ol",
        "p",
        "pre",
        "section",
        "table",
        "ul",
    ];
    match top {
        "p" => BLOCKS.contains(&name) || matches!(name, "li" | "dt" | "dd"),
        "li" => name == "li",
        "dt" | "dd" => matches!(name, "dt" | "dd"),
        "option" => matches!(name, "option" | "optgroup"),
        "optgroup" => name == "optgroup",
        "td" | "th" => matches!(name, "td" | "th" | "tr" | "tbody" | "thead" | "tfoot"),
        "tr" => matches!(name, "tr" | "tbody" | "thead" | "tfoot"),
        "thead" | "tbody" | "tfoot" => matches!(name, "tbody" | "thead" | "tfoot"),
        _ => false,
    }
}

fn css_line(out: &mut String, depth: usize, line: &mut String, end: &str) {
    let text = line.trim().to_string();
    line.clear();
    // Nothing to end, or a lone ; after a closing brace, adds nothing.
    if text.is_empty() && (end.is_empty() || end == ";") {
        return;
    }
    newline(out, depth);
    out.push_str(&text);
    out.push_str(end);
}

fn starts_at(s: &[char], at: usize, needle: &str) -> bool {
    needle.chars().enumerate().all(|(j, c)| s.get(at + j) == Some(&c))
}

fn find_at(s: &[char], needle: &str, from: usize) -> Option<usize> {
    (from..s.len()).find(|&k| starts_at(s, k, needle))
}

/// One past the closing `>` of the tag starting at `from`, honouring quoted attribute values.
fn tag_end(s: &[char], from: usize) -> usize {
    let mut quote = None;
    for (i, &c) in s.iter().enumerate().skip(from + 1) {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c == '>' => return i + 1,
            None => {}
        }
    }
    s.len()
}

fn tag_name(tag: &[char]) -> String {
    let i = if starts_at(tag, 0, "</") { 2 } else { 1 };
    let mut j = i;
    while j < tag.len() && (tag[j].is_alphanumeric() || tag[j] == '-' || tag[j] == ':') {
        j += 1;
    }
    tag[i..j].iter().collect::<String>().to_lowercase()
}

/// `needle` is lower-case ASCII. Each char is compared in place, as lower-casing the whole text
/// could move the offsets.
fn index_of_ignore_case(s: &[char], needle: &str, from: usize) -> Option<usize> {
    let nd: Vec<char> = needle.chars().collect();
    let lower = |c: char| {
        let mut l = c.to_lowercase();
        match (l.next(), l.next()) {
            (Some(x), None) => x,
            _ => c,
        }
    };
    (from..s.len()).find(|&k| k + nd.len() <= s.len() && s[k..k + nd.len()].iter().zip(&nd).all(|(&a, &b)| lower(a) == b))
}
