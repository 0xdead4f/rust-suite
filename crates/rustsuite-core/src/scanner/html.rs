//! HTML as it was sent: its tags with their places in the text, so that a rule can quote what it saw. Nothing is put right
//! as a browser would, except that an element nobody closes ends where its parent does, that a form goes on until its own end
//! tag, and that what breaks off takes the rest of the page with it. Reading a page takes time in proportion to its length, whatever is in it.

use std::collections::HashMap;
use std::ops::Range;

use memchr::memmem;

use crate::ui::Convert;

/// How far up an end tag looks for its start: as deep as browsers nest elements.
const MAX_DEPTH: usize = 512;

const VOID: [&str; 18] =
    ["area", "base", "basefont", "bgsound", "br", "col", "embed", "frame", "hr", "img", "input", "isindex", "keygen", "link", "meta", "param", "source", "wbr"];
/// What is in them is text, whatever it looks like.
const RAW: [&str; 4] = ["script", "style", "textarea", "title"];
const CLOSES_P: [&str; 29] = [
    "address",
    "article",
    "aside",
    "blockquote",
    "center",
    "dir",
    "div",
    "dl",
    "fieldset",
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
    "menu",
    "nav",
    "ol",
    "p",
    "pre",
    "section",
    "table",
    "ul",
    "figure",
];

pub struct Html {
    text: String,
    elements: Vec<Node>,
    comments: Vec<Range<usize>>,
    doctypes: Vec<Range<usize>>,
}

struct Node {
    name: String,
    tag: Range<usize>,
    attributes: Vec<(String, Option<Range<usize>>)>,
    content_end: usize,
    end: usize,
    parent: Option<usize>,
}

/// One element of an [`Html`].
#[derive(Clone, Copy)]
pub struct Element<'a> {
    html: &'a Html,
    at: usize,
}

impl Html {
    pub fn new(text: impl Into<String>) -> Self {
        let mut html = Html { text: text.into(), elements: Vec::new(), comments: Vec::new(), doctypes: Vec::new() };
        Parser { html: &mut html, open: Vec::new(), names: HashMap::new(), form: None }.run();
        html
    }

    /// All of it.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// In the order of the text.
    pub fn all(&self) -> impl Iterator<Item = Element<'_>> {
        (0..self.elements.len()).map(|at| Element { html: self, at })
    }

    /// Those called `name`, which is in lower case.
    pub fn elements<'a>(&'a self, name: &'a str) -> impl Iterator<Item = Element<'a>> {
        self.all().filter(move |e| e.name() == name)
    }

    /// What is in each comment, without its `<!--` and `-->`.
    pub fn comments(&self) -> impl Iterator<Item = &str> {
        self.comments.iter().map(|r| &self.text[r.clone()])
    }

    /// Each `<!DOCTYPE ...>`, whole.
    pub fn doctypes(&self) -> impl Iterator<Item = &str> {
        self.doctypes.iter().map(|r| &self.text[r.clone()])
    }
}

impl<'a> Element<'a> {
    fn node(self) -> &'a Node {
        &self.html.elements[self.at]
    }

    /// In lower case.
    pub fn name(self) -> &'a str {
        &self.node().name
    }

    /// The value of the attribute `name`, which is in lower case, with its character references decoded. Empty for one
    /// without a value.
    pub fn attr(self, name: &str) -> Option<String> {
        self.attrs().find(|(n, _)| *n == name).map(|(_, v)| v)
    }

    /// Every attribute, its name in lower case, as [`attr`](Self::attr) has it.
    pub fn attrs(self) -> impl Iterator<Item = (&'a str, String)> {
        self.node().attributes.iter().map(move |(name, value)| (name.as_str(), value.clone().map_or_else(String::new, |v| Convert::html_decode(&self.html.text[v]))))
    }

    /// `<a href="/">`, as it was sent.
    pub fn start_tag(self) -> &'a str {
        &self.html.text[self.node().tag.clone()]
    }

    /// Between its tags.
    pub fn content(self) -> &'a str {
        &self.html.text[self.node().tag.end..self.node().content_end]
    }

    /// The whole element, with its tags.
    pub fn outer(self) -> &'a str {
        &self.html.text[self.range()]
    }

    /// Where in the text it is.
    pub fn range(self) -> Range<usize> {
        self.node().tag.start..self.node().end
    }

    pub fn parent(self) -> Option<Element<'a>> {
        self.node().parent.map(|at| Element { at, ..self })
    }

    /// Every element in it, however deep.
    pub fn descendants(self) -> impl Iterator<Item = Element<'a>> {
        let end = self.node().content_end;
        (self.at + 1..self.html.elements.len()).map(move |at| Element { at, ..self }).take_while(move |e| e.node().tag.start < end)
    }

    /// What a reader sees of its content: without tags, each run of white space one space.
    pub fn visible_text(self) -> String {
        let mut text = String::new();
        let mut at = self.node().tag.end;
        let hidden = |e: &Element| matches!(e.name(), "script" | "style");
        for e in self.descendants() {
            let tag = &e.node().tag;
            if tag.start >= at {
                push_text(&mut text, &self.html.text[at..tag.start]);
                text.extend((is_apart(e.name()) && !(is_word(e.name()) && in_address(&text))).then_some(' '));
                at = if hidden(&e) { e.range().end } else { tag.end };
            }
        }
        push_text(&mut text, &self.html.text[at.min(self.node().content_end)..self.node().content_end]);
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    }
}

/// Whether the text of an element `name` is apart from that around it: of all but those that mark up a part of a word. A link
/// and code are whole words, but see [`is_word`].
fn is_apart(name: &str) -> bool {
    let of_words = [
        "abbr", "acronym", "b", "bdi", "bdo", "big", "cite", "data", "del", "dfn", "em", "font", "i", "ins", "label", "mark", "nobr", "q", "s", "script", "small", "span",
        "strike", "strong", "style", "sub", "sup", "time", "u", "var", "wbr",
    ];
    !of_words.contains(&name)
}

/// Those that are apart, unless an address goes on into them, or a `/` comes right after them.
fn is_word(name: &str) -> bool {
    matches!(name, "a" | "code" | "kbd" | "samp" | "tt")
}

/// Whether `text` ends in an address that may go on, such as `/api/`, and not in a `/` between two words.
fn in_address(text: &str) -> bool {
    // No further back, so that a long word before many tags is not read for each of them.
    text.strip_suffix('/').and_then(|text| text.chars().rev().take(256).find(|c| *c == '/' || c.is_whitespace())) == Some('/')
}

/// `part` has no start tag in it, but may have end tags and comments.
fn push_text(text: &mut String, mut part: &str) {
    // How far from the end of `part` the last of each is, so that none is looked for in vain again and again.
    let [last_comment, last_tag] = ["-->", ">"].map(|close| part.rfind(close).map_or(usize::MAX, |at| part.len() - at));
    while let Some(lt) = part.find('<') {
        text.push_str(&Convert::html_decode(&part[..lt]));
        let rest = &part[lt..];
        let (close, last) = if rest.starts_with("<!--") { ("-->", last_comment) } else { (">", last_tag) };
        let closes = rest.len() >= last && rest[1..].starts_with(['/', '!', '?']);
        let Some(end) = closes.then(|| rest.find(close)).flatten() else {
            text.push('<');
            part = &rest[1..];
            continue;
        };
        let apart = rest.starts_with("</")
            && name_at(rest.as_bytes(), 2).is_some_and(|name| {
                let name = rest[name].to_ascii_lowercase();
                is_apart(&name) && !(is_word(&name) && rest[end + close.len()..].starts_with('/'))
            });
        text.extend(apart.then_some(' '));
        part = &rest[end + close.len()..];
    }
    text.push_str(&Convert::html_decode(part));
}

struct Parser<'h> {
    html: &'h mut Html,
    /// The elements not closed yet, the innermost last.
    open: Vec<usize>,
    /// How many of [`open`](Self::open) have each name, so that an end tag without a start costs nothing.
    names: HashMap<String, usize>,
    /// The last form, if something around it ended before its own end tag came.
    form: Option<usize>,
}

impl Parser<'_> {
    fn run(&mut self) {
        let mut at = 0;
        while let Some(lt) = memchr::memchr(b'<', &self.html.text.as_bytes()[at..]).map(|i| at + i) {
            at = self.markup(lt).unwrap_or(lt + 1);
        }
        let end = self.html.text.len();
        while let Some(i) = self.open.pop() {
            self.close(i, end, end);
        }
    }

    /// What starts at `lt`: where it ends, or `None` if it is only text.
    fn markup(&mut self, lt: usize) -> Option<usize> {
        let b = self.html.text.as_bytes();
        // Where `what` is and where it ends, both the end of the page when it is not there.
        let find = |from: usize, what: &[u8]| memmem::find(&b[from..], what).map_or((b.len(), b.len()), |i| (from + i, from + i + what.len()));
        match b.get(lt + 1)? {
            b'!' if b[lt..].starts_with(b"<!--") => {
                let (end, after) = find(lt + 4, b"-->");
                self.html.comments.push(lt + 4..end);
                Some(after)
            }
            b'!' if b[lt..].starts_with(b"<![CDATA[") => Some(find(lt, b"]]>").1),
            b'!' => {
                let end = find(lt, b">").1;
                if b.get(lt + 2..lt + 9).is_some_and(|name| name.eq_ignore_ascii_case(b"doctype")) {
                    self.html.doctypes.push(lt..end);
                }
                Some(end)
            }
            b'?' => Some(find(lt, b">").1),
            b'/' => {
                let name = name_at(b, lt + 2)?;
                let end = find(lt, b">").1;
                let name = self.html.text[name].to_ascii_lowercase();
                self.end_tag(&name, lt, end);
                Some(end)
            }
            _ => self.start_tag(lt),
        }
    }

    fn start_tag(&mut self, lt: usize) -> Option<usize> {
        let b = self.html.text.as_bytes();
        let name = name_at(b, lt + 1)?;
        let Some((attributes, end)) = attributes(&self.html.text, name.end) else { return Some(b.len()) };
        let name = self.html.text[name].to_ascii_lowercase();
        self.close_before(&name, lt);
        if name == "form" {
            self.form = None;
        }
        let at = self.html.elements.len();
        let raw = RAW.contains(&name.as_str());
        // Browsers take what follows a `<script src="a.js"/>` for its text, unless it is in an `<svg>`. Here it has none, so that
        // nothing after it is missed.
        let closed = raw && self.html.text[lt..end].ends_with("/>");
        let void = VOID.contains(&name.as_str()) || closed;
        self.html.elements.push(Node { name: name.clone(), tag: lt..end, attributes, content_end: end, end, parent: self.open.last().copied() });
        if raw && !closed {
            let (content_end, whole) = raw_end(self.html.text.as_bytes(), end, &name);
            (self.html.elements[at].content_end, self.html.elements[at].end) = (content_end, whole);
            return Some(whole);
        }
        if !void {
            self.open.push(at);
            *self.names.entry(name).or_default() += 1;
        }
        Some(end)
    }

    /// End those that the start of a `name` ends, as an item of a list ends the one before it.
    fn close_before(&mut self, name: &str, at: usize) {
        let (ends, within): (&[&str], &[&str]) = match name {
            "li" => (&["li"], &["ul", "ol", "menu", "dir"]),
            "dt" | "dd" => (&["dt", "dd"], &["dl"]),
            "option" => (&["option"], &["select", "datalist", "optgroup"]),
            "optgroup" => (&["optgroup", "option"], &["select"]),
            "td" | "th" => (&["td", "th"], &["tr", "table"]),
            "tr" => (&["tr", "td", "th"], &["table", "tbody", "thead", "tfoot"]),
            "tbody" | "thead" | "tfoot" => (&["tbody", "thead", "tfoot", "tr", "td", "th"], &["table"]),
            _ if CLOSES_P.contains(&name) => (&["p"], &["table", "td", "th", "button", "object", "caption"]),
            _ => return,
        };
        // The outermost of them that nothing of `within` is around.
        if !ends.iter().any(|e| self.names.get(*e).is_some_and(|n| *n > 0)) {
            return;
        }
        let mut cut = None;
        for (i, &open) in self.open.iter().enumerate().rev().take(MAX_DEPTH) {
            let open = self.html.elements[open].name.as_str();
            if within.contains(&open) {
                break;
            }
            if ends.contains(&open) {
                cut = Some(i);
            }
        }
        if let Some(cut) = cut {
            self.close_from(cut, at, at);
        }
    }

    fn end_tag(&mut self, name: &str, lt: usize, end: usize) {
        if self.names.get(name).is_none_or(|n| *n == 0) {
            // As in a browser, it went on until now.
            if name == "form"
                && let Some(form) = self.form.take()
            {
                let node = &mut self.html.elements[form];
                (node.content_end, node.end) = (lt, end);
            }
            return;
        }
        let found = self.open.iter().enumerate().rev().take(MAX_DEPTH).find(|(_, i)| self.html.elements[**i].name == name).map(|(i, _)| i);
        if let Some(i) = found {
            self.close_from(i, lt, end);
        }
    }

    /// Close the `i`th of those open, whose end tag is at `lt..end`, and with it all in it.
    fn close_from(&mut self, i: usize, lt: usize, end: usize) {
        while self.open.len() > i {
            let Some(last) = self.open.pop() else { return };
            self.close(last, lt, if self.open.len() == i { end } else { lt });
        }
    }

    fn close(&mut self, element: usize, content_end: usize, end: usize) {
        let node = &mut self.html.elements[element];
        (node.content_end, node.end) = (content_end, end);
        if node.name == "form" {
            self.form = (content_end == end).then_some(element);
        }
        if let Some(n) = self.names.get_mut(&node.name) {
            *n -= 1;
        }
    }
}

fn name_at(b: &[u8], from: usize) -> Option<Range<usize>> {
    b.get(from).filter(|c| c.is_ascii_alphabetic())?;
    let len = b[from..].iter().position(|c| c.is_ascii_whitespace() || matches!(c, b'>' | b'/' | b'<')).unwrap_or(b.len() - from);
    Some(from..from + len)
}

type Attributes = Vec<(String, Option<Range<usize>>)>;

/// The attributes from `at` on, and where the tag ends. `None` for a tag that does not end. The first of a name counts.
fn attributes(text: &str, mut at: usize) -> Option<(Attributes, usize)> {
    let b = text.as_bytes();
    let mut all: Attributes = Vec::new();
    let blank = |at: &mut usize| {
        while b.get(*at).is_some_and(u8::is_ascii_whitespace) {
            *at += 1;
        }
    };
    loop {
        blank(&mut at);
        match b.get(at)? {
            b'>' => return Some((all, at + 1)),
            b'/' => {
                at += 1;
                continue;
            }
            _ => {}
        }
        // A name may start with `=`.
        let start = at;
        at += 1;
        while !matches!(b.get(at)?, b'=' | b'>' | b'/') && !b[at].is_ascii_whitespace() {
            at += 1;
        }
        let name = text[start..at].to_lowercase();
        blank(&mut at);
        let mut value = None;
        if b.get(at) == Some(&b'=') {
            at += 1;
            blank(&mut at);
            let quote = *b.get(at)?;
            if matches!(quote, b'"' | b'\'') {
                let end = at + 1 + memchr::memchr(quote, &b[at + 1..])?;
                value = Some(at + 1..end);
                at = end + 1;
            } else {
                let start = at;
                while *b.get(at)? != b'>' && !b[at].is_ascii_whitespace() {
                    at += 1;
                }
                value = Some(start..at);
            }
        }
        if all.len() < MAX_DEPTH && !all.iter().any(|(n, _)| *n == name) {
            all.push((name, value));
        }
    }
}

/// Where the text that starts at `from` ends, and its element `name` with it.
fn raw_end(b: &[u8], from: usize, name: &str) -> (usize, usize) {
    let mut at = from;
    while let Some(lt) = memmem::find(&b[at..], b"</").map(|i| at + i) {
        let after = lt + 2 + name.len();
        if b.len() > after && b[lt + 2..after].eq_ignore_ascii_case(name.as_bytes()) && matches!(b[after], b'>' | b'/' | b' ' | b'\t' | b'\r' | b'\n' | 0x0c) {
            return (lt, memchr::memchr(b'>', &b[after..]).map_or(b.len(), |i| after + i + 1));
        }
        at = lt + 2;
    }
    (b.len(), b.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outers(html: &Html, name: &str) -> Vec<String> {
        html.elements(name).map(|e| e.outer().to_string()).collect()
    }

    #[test]
    fn elements_have_their_place_attributes_and_content() {
        let html = Html::new(r#"<!DOCTYPE html><!-- a <a href=x> --><BODY><A HREF="/a?b=1&amp;c" download Data-x='"'>on <b>e</b></A><img src=/i.png/><br/></body>"#);
        let a = html.elements("a").next().unwrap();
        assert_eq!(a.attrs().collect::<Vec<_>>(), [("href", "/a?b=1&c".to_string()), ("download", String::new()), ("data-x", "\"".into())]);
        assert_eq!((a.start_tag(), a.content(), a.visible_text().as_str()), (r#"<A HREF="/a?b=1&amp;c" download Data-x='"'>"#, "on <b>e</b>", "on e"));
        assert_eq!((a.parent().map(Element::name), a.descendants().count()), (Some("body"), 1));
        assert_eq!(html.elements("img").next().and_then(|e| e.attr("src")).as_deref(), Some("/i.png/"));
        assert_eq!((html.comments().collect::<Vec<_>>(), html.doctypes().collect::<Vec<_>>()), (vec![" a <a href=x> "], vec!["<!DOCTYPE html>"]));
    }

    #[test]
    fn what_a_script_holds_is_text() {
        let html = Html::new("<script>if (a<b) x('<p>');</SCRIPT ><style>a</style><textarea><p></textarea><p>1<script>");
        assert_eq!(outers(&html, "p"), ["<p>1<script>"]);
        assert_eq!(html.elements("script").map(Element::content).collect::<Vec<_>>(), ["if (a<b) x('<p>');", ""]);
    }

    #[test]
    fn elements_nobody_closes_end_with_their_parent() {
        let html = Html::new("<ul><li>1<ul><li>2</ul><li>3</ul><form><input name=a><p>x<div>y</div></form></b><select><option>1<option>2</select>");
        assert_eq!(outers(&html, "li"), ["<li>1<ul><li>2</ul>", "<li>2", "<li>3"]);
        assert_eq!((outers(&html, "p"), outers(&html, "option")), (vec!["<p>x".to_string()], vec!["<option>1".into(), "<option>2".into()]));
        assert_eq!(outers(&html, "form"), ["<form><input name=a><p>x<div>y</div></form>"]);
    }

    #[test]
    fn nothing_after_a_tag_that_closes_itself_is_missed() {
        for front in ["<svg><defs><style/></defs></svg>", "<svg><title/></svg>", "<title/>", "<textarea name=a />", "<script src=a />"] {
            assert_eq!(Html::new(format!("{front}<a href=/x>x</a>")).elements("a").count(), 1, "{front}");
        }
    }

    #[test]
    fn text_is_apart_only_where_a_reader_sees_it_so() {
        for (html, text) in [
            ("<p><b>http://a.example/</b>x<!-- -->y<i>z</i></p>", "http://a.example/xyz"),
            ("<div>a<br>b<ul><li>c<li>d</ul>e<table><tr><td>f</td><td>g</table></div>", "a b c d e f g"),
            ("<div>1<P>2</P >3</div>", "1 2 3"),
            ("<div><details><summary>a</summary>b</details>c<button>d</button>e<img src=i>f<svg><title>g</title></svg></div>", "a b c d e f g"),
            ("<div>Call <code>/api/v1/users</code>, then <a href=x>http://a.example/docs</a>.</div>", "Call /api/v1/users , then http://a.example/docs ."),
        ] {
            assert_eq!(Html::new(html).elements(if html.starts_with("<p") { "p" } else { "div" }).next().unwrap().visible_text(), text);
        }
    }

    #[test]
    fn a_form_goes_on_until_its_own_end() {
        let html = Html::new("<table><tr><form><td><input name=a></td></tr><tr><td><input name=b></td></tr></form></table><input name=c>");
        let form = html.elements("form").next().unwrap();
        assert!(form.outer().contains("name=b") && !form.outer().contains("name=c"), "{}", form.outer());
        assert_eq!(outers(&Html::new("<div><form></div><form>2</form></form>"), "form"), ["<form>", "<form>2</form>"]);
    }

    #[test]
    fn markup_that_breaks_off_is_text() {
        for text in
            ["", "<", "<a", "<a href", "<a href=", "<a href='x", "</", "</a", "<!--", "<!", "<![CDATA[", "1 < 2 <3", "<a \u{e9}=\u{20ac}", "<!doc>", "<!\u{e9}\u{e9}\u{e9}\u{e9}>"]
        {
            assert_eq!(Html::new(text).all().count(), 0, "{text}");
        }
    }

    #[test]
    fn a_hostile_page_takes_no_longer_than_another() {
        let started = std::time::Instant::now();
        for part in ["<b>", "</b>", "<i><li></i>", "<p><div>", "<a b c d e>", "<", "<!--", "<![CDATA[>", "<script>", "</a", "<a b", "<a x='>'", "<a x='>"] {
            let html = Html::new("<li><ul>".to_string() + &"<b>".repeat(20_000) + &part.repeat(20_000));
            assert!(html.all().count() >= 20_002);
        }
        for part in ["&", "< ", "</ ", "<!", "<!--", "&amp"] {
            let text = part.repeat(100_000);
            let html = Html::new(format!("<p title='{text}'>{text}"));
            let p = html.elements("p").next().unwrap();
            assert!(p.attr("title").is_some() && p.visible_text().len() <= 2 * text.len());
        }
        assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());
    }
}
