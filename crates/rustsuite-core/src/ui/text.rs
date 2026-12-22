//! How labels and tooltips read.

/// Only the first letter is raised, and a letter after a digit ("2xx") is left.
pub fn sentence(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let Some(i) = chars.iter().position(|c| c.is_alphabetic()) else { return text.to_string() };
    if chars[i].is_uppercase() || (i > 0 && chars[i - 1].is_numeric()) {
        return text.to_string();
    }
    let mut out: String = chars[..i].iter().collect();
    out.extend(chars[i].to_uppercase());
    out.extend(&chars[i + 1..]);
    out
}

/// One written as HTML is left as it is.
pub fn tip(text: &str) -> String {
    if text.starts_with('<') { text.to_string() } else { sentence(text) }
}

pub fn truncate(s: &str, max: usize) -> String {
    let n = s.chars().count();
    if n <= max {
        return s.to_string();
    }
    let head: String = s.chars().take(25).collect();
    let tail: String = s.chars().skip(n.saturating_sub(30)).collect();
    format!("{head}...{tail}")
}

pub fn esc_html(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// The columns and rows a note of `len` characters asks for.
pub fn note_size(len: usize) -> (usize, usize) {
    let cols = len.clamp(24, 90);
    (cols, ((len as f64 / (cols as f64 * 0.9)).ceil() as usize).max(1))
}
