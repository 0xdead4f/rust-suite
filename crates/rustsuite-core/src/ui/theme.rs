//! Which palette and font size the interface starts with.

use super::{Prefs, ThemeChoice, UiScale};
use crate::core::os;
use std::sync::OnceLock;

pub const DEFAULT_FONT_SIZE: i32 = 11;

/// The launch flag wins over the saved choice; a custom theme counts by its base.
pub fn dark_preferred() -> bool {
    ThemeChoice::preferred().is_dark()
}

pub fn zebra() -> bool {
    Prefs::get("ui.zebra").as_deref() != Some("off")
}

/// Read once at startup. Where GPUI does not scale the windows by the chosen scale, it enlarges
/// the text.
pub fn base_font_size() -> i32 {
    let size = chosen_font_size() as f64;
    let scale = if UiScale::scales_windows() { 1.0 } else { UiScale::desired() };
    ((size * scale).round() as i32).clamp(9, 32)
}

fn chosen_font_size() -> i32 {
    let v = std::env::var("RUSTSUITE_FONT_SIZE").ok().or_else(|| Prefs::get("ui.fontSize"));
    if let Some(n) = v.and_then(|v| v.trim().parse::<i32>().ok()) {
        return n.clamp(9, 24);
    }
    match desktop_font_size() {
        d if d > 0 => d,
        _ => DEFAULT_FONT_SIZE,
    }
}

/// GNOME's interface font, such as "Noto Sans 10", read once; `None` off Linux or when the
/// desktop does not say.
pub fn desktop_font_name() -> Option<&'static str> {
    static NAME: OnceLock<Option<String>> = OnceLock::new();
    NAME.get_or_init(|| {
        if !cfg!(target_os = "linux") {
            return None;
        }
        let out = os::command("gsettings").args(["get", "org.gnome.desktop.interface", "font-name"]).output().ok().filter(|o| o.status.success())?;
        Some(String::from_utf8_lossy(&out.stdout).trim().trim_matches('\'').to_string())
    })
    .as_deref()
}

/// In pixels at 96 dpi, or 0 when the desktop does not say. GNOME's text scaling is not applied
/// here: X11 has it in the window scale already, and on Wayland the interface theme applies it.
pub fn desktop_font_size() -> i32 {
    pixel_size(desktop_font_name(), 96.0)
}

/// "Noto Sans 10" at 96 dpi is 13 pixels; 0 when the name carries no size.
pub fn pixel_size(font_name: Option<&str>, dpi: f64) -> i32 {
    let Some(name) = font_name else { return 0 };
    let re = regex::Regex::new(r"(\d+(?:\.\d+)?)\s*$").expect("valid pattern");
    let Some(m) = re.captures(name.trim()) else { return 0 };
    let px = m[1].parse::<f64>().unwrap_or(0.0) * dpi / 72.0;
    if !(9.0..=24.0).contains(&px) { 0 } else { (px + 0.4).floor() as i32 }
}

/// The family a font name starts with: "Noto Sans" of "Noto Sans 10". Style words stay
/// ("DejaVu Sans Bold"), so such a name matches no installed family.
pub fn font_family(font_name: &str) -> &str {
    let name = font_name.trim();
    match name.rsplit_once(char::is_whitespace) {
        Some((family, size)) if size.parse::<f64>().is_ok() => family.trim_end_matches([' ', ',']),
        _ => name,
    }
}
