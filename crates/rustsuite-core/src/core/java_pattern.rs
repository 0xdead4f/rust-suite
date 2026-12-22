//! User patterns in `java.util.regex` syntax, which saved rules are written in, over `fancy_regex`.
//! It differs in what `.`, `$` and `\R` take for a line end, in ASCII-only `\w \d \s \b` and case
//! folding, and in its inline flags. A pattern that does not compile gives `None`.

use fancy_regex::Regex;
use std::sync::Arc;

/// Line terminators outside `UNIX_LINES`, as class members.
const TERMINATORS: &str = r"\n\r\x{85}\x{2028}\x{2029}";
const WORD: &str = "0-9A-Za-z_";

pub struct JavaPattern;

impl JavaPattern {
    pub const UNIX_LINES: u32 = 0x01;
    pub const CASE_INSENSITIVE: u32 = 0x02;
    pub const COMMENTS: u32 = 0x04;
    pub const MULTILINE: u32 = 0x08;
    pub const DOTALL: u32 = 0x20;
    pub const UNICODE_CASE: u32 = 0x40;
    pub const UNICODE_CHARACTER_CLASS: u32 = 0x100;

    pub fn compile(re: &str, flags: u32) -> Option<Regex> {
        Regex::new(&Self::syntax(re, flags)?).ok()
    }

    /// For rules applied to every message.
    pub fn cached(re: &str, flags: u32) -> Option<Arc<Regex>> {
        super::java_regex::memo_regex(flags, re, || Self::compile(re, flags))
    }

    pub fn syntax(re: &str, flags: u32) -> Option<String> {
        let mut flags = flags;
        if flags & Self::UNICODE_CHARACTER_CLASS != 0 {
            flags |= Self::UNICODE_CASE;
        }
        let mut t = Translator { s: re.chars().collect(), i: 0, out: String::with_capacity(re.len() * 2), flags, stack: Vec::new(), groups: 0 };
        t.sequence()?;
        Some(t.out)
    }

    /// Every match replaced by the literal text. An empty match right where a non-empty one ended
    /// counts, so `.*` gives two replacements in "abc". `None` when the backtracking limit is reached.
    pub fn replace_all(re: &Regex, text: &str, replacement: &str) -> Option<String> {
        let mut out = String::with_capacity(text.len());
        let mut append = 0;
        let mut search = 0;
        while search <= text.len() {
            let Some(m) = re.find_from_pos(text, search).ok()? else {
                break;
            };
            out.push_str(&text[append..m.start()]);
            out.push_str(replacement);
            append = m.end();
            search = if m.start() == m.end() {
                match text[m.end()..].chars().next() {
                    Some(c) => m.end() + c.len_utf8(),
                    None => break,
                }
            } else {
                m.end()
            };
        }
        out.push_str(&text[append..]);
        Some(out)
    }
}

enum ClassAtom {
    Char(char),
    /// Class members, or a nested class.
    Set(String),
    /// The characters of a `\Q..\E` quote.
    Quoted(Vec<char>),
}

struct Translator {
    s: Vec<char>,
    i: usize,
    out: String,
    flags: u32,
    /// The flags to restore at each open group's `)`.
    stack: Vec<u32>,
    /// Capturing groups opened so far, which decide how `\12` is read.
    groups: u32,
}

impl Translator {
    fn has(&self, f: u32) -> bool {
        self.flags & f != 0
    }
    fn peek(&self) -> Option<char> {
        self.s.get(self.i).copied()
    }
    fn peek_at(&self, k: usize) -> Option<char> {
        self.s.get(self.i + k).copied()
    }
    fn next(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.i += 1;
        Some(c)
    }

    fn skip_comments(&mut self) {
        if !self.has(JavaPattern::COMMENTS) {
            return;
        }
        while let Some(c) = self.peek() {
            if matches!(c, ' ' | '\t' | '\n' | '\x0B' | '\x0C' | '\r') {
                self.i += 1;
            } else if c == '#' {
                while let Some(c) = self.peek() {
                    if self.is_line_separator(c) {
                        break;
                    }
                    self.i += 1;
                }
            } else {
                break;
            }
        }
    }

    fn is_line_separator(&self, c: char) -> bool {
        if self.has(JavaPattern::UNIX_LINES) { c == '\n' } else { matches!(c, '\n' | '\r' | '\u{85}' | '\u{2028}' | '\u{2029}') }
    }

    fn sequence(&mut self) -> Option<()> {
        loop {
            self.skip_comments();
            let Some(c) = self.next() else {
                // An unclosed group.
                return self.stack.is_empty().then_some(());
            };
            match c {
                '(' => {
                    self.group_open()?;
                    continue;
                }
                ')' => {
                    self.flags = self.stack.pop()?;
                    self.out.push(')');
                }
                '|' => {
                    self.out.push('|');
                    continue;
                }
                '[' => self.class()?,
                '\\' => self.escape()?,
                '.' => self.dot(),
                '^' => self.caret(),
                '$' => self.dollar(self.has(JavaPattern::MULTILINE)),
                // Nothing to repeat.
                '*' | '+' | '?' | '{' => return None,
                c => self.literal(c),
            }
            self.quantifier()?;
        }
    }

    /// After `(`. A flags-only group `(?i)` changes the flags of the enclosing group.
    fn group_open(&mut self) -> Option<()> {
        if self.peek() != Some('?') {
            self.stack.push(self.flags);
            self.groups += 1;
            self.out.push('(');
            return Some(());
        }
        self.i += 1;
        let saved = self.flags;
        let head = match self.peek()? {
            ':' => "(?:",
            '=' => "(?=",
            '!' => "(?!",
            '>' => "(?>",
            '<' if self.peek_at(1) == Some('=') => {
                self.i += 1;
                "(?<="
            }
            '<' if self.peek_at(1) == Some('!') => {
                self.i += 1;
                "(?<!"
            }
            '<' => {
                self.i += 1;
                let mut name = String::new();
                while let Some(c) = self.peek().filter(|c| c.is_ascii_alphanumeric()) {
                    name.push(c);
                    self.i += 1;
                }
                if !name.starts_with(|c: char| c.is_ascii_alphabetic()) || self.next() != Some('>') {
                    return None;
                }
                self.stack.push(saved);
                self.groups += 1;
                self.out.push_str("(?<");
                self.out.push_str(&name);
                self.out.push('>');
                return Some(());
            }
            _ => {
                // Inline flags, (?idmsuxU-idmsuxU) or (?flags:X).
                let mut on = true;
                loop {
                    let c = self.next()?;
                    let bit = match c {
                        'i' => JavaPattern::CASE_INSENSITIVE,
                        'd' => JavaPattern::UNIX_LINES,
                        'm' => JavaPattern::MULTILINE,
                        's' => JavaPattern::DOTALL,
                        'u' => JavaPattern::UNICODE_CASE,
                        'x' => JavaPattern::COMMENTS,
                        'U' => JavaPattern::UNICODE_CHARACTER_CLASS | JavaPattern::UNICODE_CASE,
                        // CANON_EQ: accepted, not applied.
                        'c' => 0,
                        '-' if on => {
                            on = false;
                            continue;
                        }
                        ')' => return Some(()),
                        ':' => break,
                        _ => return None,
                    };
                    if on {
                        self.flags |= bit;
                    } else {
                        self.flags &= !bit;
                    }
                }
                self.stack.push(saved);
                self.out.push_str("(?:");
                return Some(());
            }
        };
        self.i += 1;
        self.stack.push(saved);
        self.out.push_str(head);
        Some(())
    }

    /// `* + ? {n} {n,} {n,m}`, then `?` (lazy) or `+` (possessive).
    fn quantifier(&mut self) -> Option<()> {
        self.skip_comments();
        match self.peek() {
            Some(c @ ('*' | '+' | '?')) => {
                self.i += 1;
                self.out.push(c);
            }
            Some('{') => {
                self.i += 1;
                let lo = self.number()?;
                let mut q = format!("{{{lo}");
                if self.peek() == Some(',') {
                    self.i += 1;
                    q.push(',');
                    if self.peek().is_some_and(|c| c.is_ascii_digit()) {
                        let hi = self.number()?;
                        if hi < lo {
                            return None;
                        }
                        q.push_str(&hi.to_string());
                    }
                }
                if self.next() != Some('}') {
                    return None;
                }
                q.push('}');
                self.out.push_str(&q);
            }
            _ => return Some(()),
        }
        self.skip_comments();
        if let Some(c @ ('?' | '+')) = self.peek() {
            self.i += 1;
            self.out.push(c);
        }
        Some(())
    }

    fn number(&mut self) -> Option<u32> {
        let mut n: u32 = 0;
        let mut any = false;
        while let Some(d) = self.peek().and_then(|c| c.to_digit(10)) {
            n = n.checked_mul(10)?.checked_add(d)?;
            self.i += 1;
            any = true;
        }
        any.then_some(n)
    }

    fn dot(&mut self) {
        if self.has(JavaPattern::DOTALL) {
            self.out.push_str("(?s:.)");
        } else if self.has(JavaPattern::UNIX_LINES) {
            self.out.push_str(r"[^\n]");
        } else {
            self.out.push_str(&format!("[^{TERMINATORS}]"));
        }
    }

    fn caret(&mut self) {
        let s = if !self.has(JavaPattern::MULTILINE) {
            r"\A"
        } else if self.has(JavaPattern::UNIX_LINES) {
            r"(?:(?!\z)(?:\A|(?<=\n)))"
        } else {
            // After any terminator but not between \r and \n, and never at the very end.
            r"(?:(?!\z)(?:\A|(?<=[\n\x{85}\x{2028}\x{2029}])|(?<=\r)(?!\n)))"
        };
        self.out.push_str(s);
    }

    /// `$` (and `\Z` with `multiline` false).
    fn dollar(&mut self, multiline: bool) {
        let s = match (multiline, self.has(JavaPattern::UNIX_LINES)) {
            (false, false) => r"(?:\z|(?=\r\n\z)|(?<!\r)(?=\n\z)|(?=[\r\x{85}\x{2028}\x{2029}]\z))",
            (false, true) => r"(?:\z|(?=\n\z))",
            (true, false) => r"(?:\z|(?=[\r\x{85}\x{2028}\x{2029}])|(?<!\r)(?=\n))",
            (true, true) => r"(?:\z|(?=\n))",
        };
        self.out.push_str(s);
    }

    /// Case folding is ASCII only, unless `UNICODE_CASE`.
    fn literal(&mut self, c: char) {
        if self.has(JavaPattern::CASE_INSENSITIVE) {
            if self.has(JavaPattern::UNICODE_CASE) {
                if c.is_alphabetic() {
                    self.out.push_str(&format!("(?i:{})", esc(c)));
                    return;
                }
            } else if c.is_ascii_alphabetic() {
                self.out.push_str(&format!("[{}{}]", c.to_ascii_lowercase(), c.to_ascii_uppercase()));
                return;
            }
        }
        self.out.push_str(&esc(c));
    }

    /// After `\`, outside a class.
    fn escape(&mut self) -> Option<()> {
        let c = self.next()?;
        match c {
            '1'..='9' => {
                // Another digit counts only while that names a group opened so far.
                let mut n = c.to_digit(10)?;
                while let Some(d) = self.peek().and_then(|c| c.to_digit(10)) {
                    let m = n * 10 + d;
                    if m > self.groups {
                        break;
                    }
                    n = m;
                    self.i += 1;
                }
                let ci = if self.has(JavaPattern::CASE_INSENSITIVE) { "i" } else { "" };
                self.out.push_str(&format!("(?{ci}:\\{n})"));
            }
            'k' => {
                if self.next() != Some('<') {
                    return None;
                }
                let mut name = String::new();
                loop {
                    match self.next()? {
                        '>' => break,
                        c if c.is_ascii_alphanumeric() => name.push(c),
                        _ => return None,
                    }
                }
                let ci = if self.has(JavaPattern::CASE_INSENSITIVE) { "i" } else { "" };
                self.out.push_str(&format!("(?{ci}:\\k<{name}>)"));
            }
            'Q' => {
                for c in self.quoted() {
                    self.literal(c);
                }
            }
            'A' => self.out.push_str(r"\A"),
            'z' => self.out.push_str(r"\z"),
            'G' => self.out.push_str(r"\G"),
            'Z' => self.dollar(false),
            'b' | 'B' => {
                if self.peek() == Some('{') {
                    return None;
                }
                let s = if self.has(JavaPattern::UNICODE_CHARACTER_CLASS) {
                    if c == 'b' { r"\b".to_string() } else { r"\B".to_string() }
                } else if c == 'b' {
                    format!("(?:(?<=[{WORD}])(?![{WORD}])|(?<![{WORD}])(?=[{WORD}]))")
                } else {
                    format!("(?:(?<=[{WORD}])(?=[{WORD}])|(?<![{WORD}])(?![{WORD}]))")
                };
                self.out.push_str(&s);
            }
            'R' => self.out.push_str(r"(?:\r\n|[\n\x0B\x0C\r\x{85}\x{2028}\x{2029}])"),
            _ => match self.escaped_atom(c, false)? {
                ClassAtom::Char(c) => self.literal(c),
                ClassAtom::Set(s) => self.out.push_str(&s),
                ClassAtom::Quoted(_) => return None,
            },
        }
        Some(())
    }

    /// The text of `\Q..\E` (to the end of the pattern when there is no `\E`).
    fn quoted(&mut self) -> Vec<char> {
        let mut v = Vec::new();
        while let Some(c) = self.next() {
            if c == '\\' && self.peek() == Some('E') {
                self.i += 1;
                break;
            }
            v.push(c);
        }
        v
    }

    /// Inside a class, sets are bare members (`0-9`) or a nested class; outside, a whole class.
    fn escaped_atom(&mut self, c: char, in_class: bool) -> Option<ClassAtom> {
        let set = |members: &str, negated: bool| {
            ClassAtom::Set(if negated {
                format!("[^{members}]")
            } else if in_class {
                members.to_string()
            } else {
                format!("[{members}]")
            })
        };
        let unicode = self.has(JavaPattern::UNICODE_CHARACTER_CLASS);
        Some(match c {
            'w' | 'W' | 'd' | 'D' | 's' | 'S' if unicode => ClassAtom::Set(format!("\\{c}")),
            'w' => set(WORD, false),
            'W' => set(WORD, true),
            'd' => set("0-9", false),
            'D' => set("0-9", true),
            's' => set(r" \t\n\x0B\x0C\r", false),
            'S' => set(r" \t\n\x0B\x0C\r", true),
            'h' | 'H' => set(r" \t\xA0\x{1680}\x{180E}\x{2000}-\x{200A}\x{202F}\x{205F}\x{3000}", c == 'H'),
            'v' | 'V' => set(r"\n\x0B\x0C\r\x{85}\x{2028}\x{2029}", c == 'V'),
            'p' | 'P' => {
                let name: String = if self.peek() == Some('{') {
                    self.i += 1;
                    let mut name = String::new();
                    loop {
                        match self.next()? {
                            '}' => break,
                            c => name.push(c),
                        }
                    }
                    name
                } else {
                    self.next()?.to_string()
                };
                if unicode { ClassAtom::Set(format!("\\{c}{{{name}}}")) } else { set(&property(&name, self.has(JavaPattern::CASE_INSENSITIVE))?, c == 'P') }
            }
            '0' => {
                // Octal: \0n, \0nn, \0mnn (m <= 3).
                let oct = |c: Option<char>| c.and_then(|c| c.to_digit(8));
                let n = oct(self.next())?;
                let mut v = n;
                if let Some(m) = oct(self.peek()) {
                    self.i += 1;
                    v = n * 8 + m;
                    if let Some(o) = oct(self.peek()).filter(|_| n <= 3) {
                        self.i += 1;
                        v = v * 8 + o;
                    }
                }
                ClassAtom::Char(char::from_u32(v)?)
            }
            'x' => {
                let v = if self.peek() == Some('{') {
                    self.i += 1;
                    let mut v: u32 = 0;
                    let mut any = false;
                    loop {
                        match self.next()? {
                            '}' if any => break,
                            c => {
                                v = v.checked_mul(16)?.checked_add(c.to_digit(16)?)?;
                                any = true;
                            }
                        }
                    }
                    v
                } else {
                    self.hex(2)?
                };
                ClassAtom::Char(char::from_u32(v)?)
            }
            'u' => {
                let hi = self.hex(4)?;
                if (0xD800..0xDC00).contains(&hi) && self.peek() == Some('\\') && self.peek_at(1) == Some('u') {
                    let at = self.i;
                    self.i += 2;
                    match self.hex(4) {
                        Some(lo) if (0xDC00..0xE000).contains(&lo) => {
                            return Some(ClassAtom::Char(char::from_u32(0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00))?));
                        }
                        _ => self.i = at,
                    }
                }
                ClassAtom::Char(char::from_u32(hi)?)
            }
            'c' => ClassAtom::Char(char::from_u32(self.next()? as u32 ^ 64)?),
            'a' => ClassAtom::Char('\x07'),
            'e' => ClassAtom::Char('\x1B'),
            'f' => ClassAtom::Char('\x0C'),
            'n' => ClassAtom::Char('\n'),
            'r' => ClassAtom::Char('\r'),
            't' => ClassAtom::Char('\t'),
            'Q' => ClassAtom::Quoted(self.quoted()),
            // Any other letter or digit is an unsupported escape.
            c if c.is_ascii_alphanumeric() => return None,
            c => ClassAtom::Char(c),
        })
    }

    fn hex(&mut self, n: usize) -> Option<u32> {
        let mut v = 0;
        for _ in 0..n {
            v = v * 16 + self.next()?.to_digit(16)?;
        }
        Some(v)
    }

    /// After `[`: a whole class, closed under case.
    fn class(&mut self) -> Option<()> {
        let unicode_ci = self.has(JavaPattern::CASE_INSENSITIVE) && self.has(JavaPattern::UNICODE_CASE);
        if unicode_ci {
            self.out.push_str("(?i:");
        }
        self.class_body()?;
        if unicode_ci {
            self.out.push(')');
        }
        Some(())
    }

    fn class_body(&mut self) -> Option<()> {
        self.out.push('[');
        if self.peek() == Some('^') {
            self.i += 1;
            self.out.push('^');
        }
        let mut first = true;
        loop {
            self.skip_comments();
            match self.peek()? {
                // A `]` before any member is a member.
                ']' if !first => {
                    self.i += 1;
                    self.out.push(']');
                    return Some(());
                }
                '[' => {
                    self.i += 1;
                    self.class_body()?;
                }
                '&' if self.peek_at(1) == Some('&') => {
                    self.i += 2;
                    self.out.push_str("&&");
                }
                _ => self.class_range()?,
            }
            first = false;
        }
    }

    fn class_atom(&mut self) -> Option<ClassAtom> {
        let c = self.next()?;
        if c != '\\' {
            return Some(ClassAtom::Char(c));
        }
        let e = self.next()?;
        self.escaped_atom(e, true)
    }

    fn class_range(&mut self) -> Option<()> {
        let lo = match self.class_atom()? {
            ClassAtom::Char(c) => c,
            ClassAtom::Set(s) => {
                self.out.push_str(&s);
                return Some(());
            }
            ClassAtom::Quoted(mut v) => {
                // The last quoted character can start a range.
                let Some(last) = v.pop() else { return Some(()) };
                for c in v {
                    self.class_char(c);
                }
                last
            }
        };
        self.skip_comments();
        if self.peek() == Some('-') && !matches!(self.peek_at(1), Some(']' | '[') | None) {
            self.i += 1;
            self.skip_comments();
            let (hi, rest) = match self.class_atom()? {
                ClassAtom::Char(c) => (c, Vec::new()),
                ClassAtom::Quoted(v) if !v.is_empty() => (v[0], v[1..].to_vec()),
                _ => return None,
            };
            if hi < lo {
                return None;
            }
            self.class_span(lo, hi);
            for c in rest {
                self.class_char(c);
            }
            return Some(());
        }
        self.class_char(lo);
        Some(())
    }

    fn ascii_ci(&self) -> bool {
        self.has(JavaPattern::CASE_INSENSITIVE) && !self.has(JavaPattern::UNICODE_CASE)
    }

    fn class_char(&mut self, c: char) {
        // `[:alpha:]` is a set of characters here but an ASCII class to the regex engine, whatever is done
        // to escape the `:`. A range cannot be read that way.
        if c == ':' {
            self.out.push_str(":-:");
            return;
        }
        self.out.push_str(&esc(c));
        if self.ascii_ci() && c.is_ascii_alphabetic() {
            let other = if c.is_ascii_lowercase() { c.to_ascii_uppercase() } else { c.to_ascii_lowercase() };
            self.out.push(other);
        }
    }

    /// With the other case of the ASCII letters in it.
    fn class_span(&mut self, lo: char, hi: char) {
        self.out.push_str(&format!("{}-{}", esc(lo), esc(hi)));
        if self.ascii_ci() {
            let (a, b) = (lo.max('a'), hi.min('z'));
            if a <= b {
                self.out.push_str(&format!("{}-{}", a.to_ascii_uppercase(), b.to_ascii_uppercase()));
            }
            let (a, b) = (lo.max('A'), hi.min('Z'));
            if a <= b {
                self.out.push_str(&format!("{}-{}", a.to_ascii_lowercase(), b.to_ascii_lowercase()));
            }
        }
    }
}

/// Also safe inside a class.
fn esc(c: char) -> String {
    regex::escape(c.encode_utf8(&mut [0; 4]))
}

/// `\p{name}` as class members. Blocks (`In..`, `blk=`) and `java..Identifier..` are refused: the
/// engine has no tables for them.
fn property(name: &str, case_insensitive: bool) -> Option<String> {
    if let Some(members) = posix(name, case_insensitive) {
        return Some(members.to_string());
    }
    // With CASE_INSENSITIVE the case classes take every cased letter.
    let cased = r"\p{Lu}\p{Ll}\p{Lt}";
    let (key, value) = name.split_once('=').unwrap_or(("", name));
    let java = match value {
        _ if !key.is_empty() => None,
        "javaLowerCase" | "javaUpperCase" | "javaTitleCase" if case_insensitive => Some(cased),
        "javaLowerCase" => Some(r"\p{Lowercase}"),
        "javaUpperCase" => Some(r"\p{Uppercase}"),
        "javaTitleCase" => Some(r"\p{Lt}"),
        "javaAlphabetic" => Some(r"\p{Alphabetic}"),
        "javaIdeographic" => Some(r"\p{Ideographic}"),
        "javaDigit" => Some(r"\p{Nd}"),
        "javaDefined" => Some(r"\P{Cn}"),
        "javaLetter" => Some(r"\p{L}"),
        "javaLetterOrDigit" => Some(r"\p{L}\p{Nd}"),
        "javaSpaceChar" => Some(r"\p{Zs}\p{Zl}\p{Zp}"),
        "javaWhitespace" => Some(r"\t-\r\x1C-\x20\x{1680}\x{2000}-\x{2006}\x{2008}-\x{200A}\x{2028}\x{2029}\x{205F}\x{3000}"),
        "javaISOControl" => Some(r"\x00-\x1F\x7F-\x{9F}"),
        "javaMirrored" => Some(r"\p{Bidi_Mirrored}"),
        _ => None,
    };
    if let Some(members) = java {
        return Some(members.to_string());
    }
    let category = |v: &str| -> Option<String> {
        Some(match v {
            "Lu" | "Ll" | "Lt" if case_insensitive => cased.to_string(),
            "LD" => r"\p{L}\p{Nd}".to_string(),
            "L1" => r"\x00-\xFF".to_string(),
            "all" => r"\x00-\x{10FFFF}".to_string(),
            "Cn" | "Lu" | "Ll" | "Lt" | "Lm" | "Lo" | "Mn" | "Me" | "Mc" | "Nd" | "Nl" | "No" | "Zs" | "Zl" | "Zp" | "Cc" | "Cf" | "Co" | "Cs" | "Pd" | "Ps" | "Pe" | "Pc"
            | "Po" | "Sm" | "Sc" | "Sk" | "So" | "Pi" | "Pf" | "L" | "M" | "N" | "Z" | "C" | "P" | "S" | "LC" => format!(r"\p{{{v}}}"),
            _ => return None,
        })
    };
    match key.to_ascii_lowercase().as_str() {
        "sc" | "script" => Some(format!(r"\p{{sc={value}}}")),
        "gc" | "general_category" => category(value),
        "" => match value.strip_prefix("Is") {
            // A binary property, a category or a script; the regex engine checks the name.
            Some(rest) => match rest.to_ascii_uppercase().as_str() {
                "LOWERCASE" | "UPPERCASE" | "TITLECASE" if case_insensitive => Some(cased.to_string()),
                _ => category(rest).or_else(|| Some(format!(r"\p{{{rest}}}"))),
            },
            None => category(value),
        },
        _ => None,
    }
}

/// US-ASCII POSIX classes (`\p{Lower}`..), as class members. With `CASE_INSENSITIVE`, `Lower` and
/// `Upper` are every ASCII letter.
fn posix(name: &str, case_insensitive: bool) -> Option<&'static str> {
    Some(match name {
        "Lower" if case_insensitive => "a-zA-Z",
        "Upper" if case_insensitive => "a-zA-Z",
        "Lower" => "a-z",
        "Upper" => "A-Z",
        "ASCII" => r"\x00-\x7F",
        "Alpha" => "a-zA-Z",
        "Digit" => "0-9",
        "Alnum" => "a-zA-Z0-9",
        "Punct" => r"\x21-\x2F\x3A-\x40\x5B-\x60\x7B-\x7E",
        "Graph" => r"\x21-\x7E",
        "Print" => r"\x20-\x7E",
        "Blank" => r" \t",
        "Cntrl" => r"\x00-\x1F\x7F",
        "XDigit" => "0-9a-fA-F",
        "Space" => r" \t\n\x0B\x0C\r",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::JavaPattern as P;

    fn find(re: &str, flags: u32, text: &str) -> bool {
        P::compile(re, flags).expect(re).is_match(text).unwrap()
    }
    fn replace(re: &str, flags: u32, text: &str, rep: &str) -> String {
        P::replace_all(&P::compile(re, flags).expect(re), text, rep).unwrap()
    }

    #[test]
    fn dot_and_dollar_stop_at_carriage_returns() {
        let ml = P::CASE_INSENSITIVE | P::MULTILINE;
        assert_eq!(replace("^Referer.*$", ml, "Host: a\r\nReferer: x\r\nAccept: */*\r\n", ""), "Host: a\r\n\r\nAccept: */*\r\n");
        assert!(!find("a.b", 0, "a\rb"));
        assert!(!find("a.b", 0, "a\u{85}b"));
        assert!(find("a.b", P::DOTALL, "a\rb"));
        assert!(find("(?s)a.b", 0, "a\nb"));
        assert!(find("a.b", P::UNIX_LINES, "a\rb"));
        // A lone `$` also matches before a final terminator, and only there.
        assert!(find("x$", 0, "x\r\n"));
        assert!(find("x$", 0, "x\n"));
        assert!(!find("x$", 0, "x\n\n"));
        assert!(!find("x\r$", 0, "x\r\n"));
        // Multi-line `^` never matches at the very end of the text.
        assert_eq!(replace("^", P::MULTILINE, "a\nb\n", "X"), "Xa\nXb\n");
        assert_eq!(replace("^", P::MULTILINE, "a\r\nb", "X"), "Xa\r\nXb");
        assert_eq!(replace("$", P::MULTILINE, "a\r\nb", "X"), "aX\r\nbX");
    }

    #[test]
    fn replacements_are_literal() {
        assert_eq!(replace("^User-Agent.*$", P::CASE_INSENSITIVE | P::MULTILINE, "user-agent: x", "U: $1 \\o/"), "U: $1 \\o/");
        assert_eq!(replace(".*", 0, "abc", "X"), "XX");
        assert_eq!(replace("a*", 0, "baaa", "X"), "XbXX");
        assert_eq!(replace("", 0, "ab", "-"), "-a-b-");
    }

    #[test]
    fn case_folding_is_ascii_unless_unicode_case() {
        let ci = P::CASE_INSENSITIVE;
        assert!(find("abc", ci, "xABCx"));
        assert!(!find("é", ci, "É"));
        assert!(find("é", ci | P::UNICODE_CASE, "É"));
        assert!(find("[a-c]", ci, "B"));
        assert!(!find("[à-þ]", ci, "À"));
        assert!(find("[x-~]", ci, "X"));
        assert!(!find("[^a-z]", ci, "Q"));
        assert!(find("(?i)abc", 0, "ABC"));
        assert!(!find("a(?-i)b", ci, "AB"));
        // Inline flags last to the end of the enclosing group, across `|`.
        assert!(!find("a(?-i)b|c", ci, "C"));
        assert!(find("(a(?-i)b)|c", ci, "C"));
        assert!(find("(?i:a)b", 0, "Ab") && !find("(?i:a)b", 0, "AB"));
        assert!(find("(a)\\1", ci, "aA"));
    }

    #[test]
    fn classes_and_escapes_keep_their_meanings() {
        assert!(!find("\\w", 0, "é"));
        assert!(find("\\w", P::UNICODE_CHARACTER_CLASS, "é"));
        assert!(!find("\\s", 0, "\u{a0}"));
        assert!(find("\\h", 0, "\u{a0}"));
        assert!(find("\\v", 0, "\u{2028}"));
        assert!(!find("\\v", 0, "v"));
        assert!(find("^\\R$", 0, "\r\n"));
        // `\b` is ASCII like `\w`, so "é" ends the word.
        assert!(find("\\bcaf\\b", 0, "café"));
        assert!(!find("\\bcaf\\b", P::UNICODE_CHARACTER_CLASS, "café"));
        assert!(find("\\bcaf", 0, "x caf"));
        assert!(find("[\\w-]+@", 0, "a-b@"));
        assert!(find("[^\\d]", 0, "a") && !find("[^\\d]", 0, "1"));
        assert!(find("\\p{Lower}", 0, "a") && !find("\\p{Lower}", 0, "é"));
        assert!(find("\\p{Lower}", P::CASE_INSENSITIVE, "A"));
        assert!(find("\\x41\\u0042\\x{43}\\0104\\cA", 0, "ABCD\x01"));
        assert!(find("\\Qa.b\\E", 0, "a.b") && !find("\\Qa.b\\E", 0, "axb"));
        assert!(find("^\\Qshop.test\\E$", P::CASE_INSENSITIVE, "Shop.Test"));
        assert!(find("[\\Q]\\E]", 0, "]"));
        assert!(find("[]a]", 0, "]"));
        assert!(find("[a-z&&[^aeiou]]", 0, "b") && !find("[a-z&&[^aeiou]]", 0, "a"));
        assert!(find("[-a]", 0, "-") && find("[a-]", 0, "-"));
        assert!(find("a\\Z", 0, "a\r\n") && !find("a\\z", 0, "a\n"));
        assert!(find("\\<a\\>", 0, "<a>"));
        assert!(find("a{2}", 0, "aa") && find("a{2,}", 0, "aaa") && find("a{1,2}?", 0, "a"));
        assert!(find("(?<n>a)\\k<n>", 0, "aa"));
        assert!(find("(?x) a b # comment ( [\n c", 0, "abc"));
        assert!(find("\\d+", 0, "42"));
        assert!(find("(^gif$|^jpg$|^js$)", P::CASE_INSENSITIVE, "JS"));
        // A nested `[:alpha:]` is the characters `:alph`, not a POSIX class.
        assert_eq!(replace("[[:alpha:]]", 0, "a:b", "X"), "XXb");
        // The case properties widen under CASE_INSENSITIVE; java* names are known.
        assert!(!find("\\p{Lu}", 0, "a") && find("\\p{Lu}", P::CASE_INSENSITIVE, "a"));
        assert!(find("\\p{javaLowerCase}", 0, "é") && !find("\\p{javaLowerCase}", 0, "É"));
        assert!(find("\\p{IsLatin}\\p{L}\\p{gc=Nd}", 0, "éa1"));
    }

    #[test]
    fn malformed_patterns_do_not_compile() {
        for bad in ["(", "a)", "[a", "*a", "a**", "{", "x{", "x{,2}", "x{2,1}", "\\", "\\y", "\\E", "[b-a]", "(?<1a>x)", "(?q)", "\\x4", "\\p{Latin}"] {
            assert!(P::compile(bad, 0).is_none(), "{bad}");
        }
        for good in ["(?)", "a]", "}", "x{1}+", "(?i-m:x)", "a|", "()"] {
            assert!(P::compile(good, 0).is_some(), "{good}");
        }
    }
}
