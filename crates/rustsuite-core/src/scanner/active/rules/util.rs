//! Small helpers the active rules share.

/// `text` for a note, kept short and on one line so it reads well in a finding.
pub fn show(text: &str) -> String {
    let text: String = text.chars().take(160).collect();
    format!("`{}`", text.replace(['\n', '\r', '`'], " "))
}
