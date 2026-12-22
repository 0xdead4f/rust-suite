//! Markdown of others, made safe to put into a file that any viewer may open.

use markdown::ParseOptions;
use markdown::mdast::Node;

/// `text` with every picture and all HTML in it written out, so that nothing is fetched. Code stays as it is, so it has to
/// be the whole text: what stands around a part decides what is code in it.
pub fn tame(text: &str) -> String {
    let mut text = text.to_string();
    loop {
        let mut live = Vec::new();
        let Ok(read) = markdown::to_mdast(&text, &ParseOptions::gfm()) else { return text };
        find(&read, &text, &mut live);
        if live.is_empty() {
            return text;
        }
        live.sort_unstable();
        // Without the HTML before it, what was code may be none.
        for at in live.into_iter().rev() {
            text.insert(at, '\\');
        }
    }
}

/// Where a backslash is missing that makes text of it. Readers differ in what they take for a tag, so it is every `<`.
fn find(node: &Node, text: &str, live: &mut Vec<usize>) {
    if let (Node::Text(_) | Node::Html(_) | Node::Image(_) | Node::ImageReference(_), Some(at)) = (node, node.position()) {
        let part = &text[at.start.offset..at.end.offset];
        let open = |i: &usize| text[..*i].bytes().rev().take_while(|b| *b == b'\\').count() % 2 == 0;
        let tags = part.match_indices('<').map(|(i, _)| at.start.offset + i).filter(open);
        live.extend(tags.chain(part.match_indices("![").map(|(i, _)| at.start.offset + i + 1)));
    }
    for child in node.children().into_iter().flatten() {
        find(child, text, live);
    }
}

/// `text` as a quotation, which whatever is left open in it ends with. What is code may be none in there: [`tame`] comes after.
pub fn quoted(text: &str) -> String {
    let text = text.trim().replace("\r\n", "\n").replace('\r', "\n");
    text.lines().map(|line| format!("> {line}")).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_quoted_stays_in_its_place() {
        let code = "Send `<script>` as\n\n```\n<img src=x>\n![a](b)\n```\n**now**";
        assert_eq!(tame(code), code, "code is shown as it is");
        assert_eq!(quoted("a\r## Not a finding\r\n```\nopen"), "> a\n> ## Not a finding\n> ```\n> open");
        let hostile = [
            "![a](http://x/1)",
            "a ![b][c]\n\n[c]: http://x/1",
            "<img src=http://x/1>",
            "- a\n  ```\n<img src=x>",
            "<div>\n![a](http://x/1)\n<b>\n</div>",
            "<!-- a -->\n    <img src=x>",
            "<p>\\\\<img src=x>",
        ];
        for text in hostile {
            let tamed = tame(text);
            let live = tamed.match_indices('<').filter(|(i, _)| tamed[..*i].bytes().rev().take_while(|b| *b == b'\\').count() % 2 == 0);
            assert!(live.count() == 0 && !tamed.contains("![") && tamed != text, "{tamed}");
        }
    }
}
