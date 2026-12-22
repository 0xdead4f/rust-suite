//! The editor's delete-line shortcut.

pub struct EditorKeys;

/// `caret` is a UTF-8 byte offset.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditorKeysResult {
    pub text: String,
    pub caret: usize,
}

impl EditorKeys {
    /// The caret goes to the same column, in UTF-16 units, of the line that moves up, clamped to its
    /// length.
    pub fn delete_line(text: Option<&str>, caret: usize) -> EditorKeysResult {
        let Some(text) = text else { return EditorKeysResult { text: String::new(), caret: 0 } };
        let mut caret = caret.min(text.len());
        while !text.is_char_boundary(caret) {
            caret -= 1;
        }
        let start = text[..caret].rfind('\n').map_or(0, |i| i + 1);
        let cut = text[caret..].find('\n').map_or(text.len(), |i| caret + i + 1);
        let out = format!("{}{}", &text[..start], &text[cut..]);
        let col: usize = text[start..caret].encode_utf16().count();
        let next_end = out[start..].find('\n').map_or(out.len(), |i| start + i);
        let mut at = start;
        let mut units = 0;
        for c in out[start..next_end].chars() {
            if units + c.len_utf16() > col {
                break;
            }
            units += c.len_utf16();
            at += c.len_utf8();
        }
        EditorKeysResult { text: out, caret: at }
    }
}
