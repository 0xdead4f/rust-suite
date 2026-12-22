//! Every colour changes with the theme, and sampled ones keep their values.

use gpui_kit::{Hsla, Rgba};
use rustsuite_ui::theme;

fn rgb(c: Hsla) -> (i32, i32, i32) {
    let c = Rgba::from(c);
    let ch = |v: f32| (v * 255.0).round() as i32;
    (ch(c.r), ch(c.g), ch(c.b))
}

fn hex(c: Hsla) -> String {
    let (r, g, b) = rgb(c);
    format!("#{r:02X}{g:02X}{b:02X}")
}

/// Perceived brightness, 0 (black) to 255 (white).
fn luma(c: Hsla) -> i32 {
    let (r, g, b) = rgb(c);
    (0.299 * r as f64 + 0.587 * g as f64 + 0.114 * b as f64) as i32
}

// One case, because the palette is process-wide.
#[test]
fn theme_palette() {
    assert!(!theme::ENTRIES.is_empty(), "the palette has reassignable colours");
    for e in theme::ENTRIES {
        assert_ne!(e.light, e.dark, "{} is left at the other theme's value", e.key);
    }
    theme::configure(false);
    let light = *theme::palette();
    theme::configure(true);
    let dark = *theme::palette();
    assert_ne!(hex(light.control_tint), hex(dark.control_tint), "the palette follows configure");

    theme::configure(false);
    let p = theme::palette();
    assert_eq!(hex(p.control), "#26639C", "the control blue");
    assert_eq!(hex(p.control_tint), "#EAEFF5", "the selection tint");
    assert_eq!(hex(p.segment_off), "#DFDFDF", "the unselected segment");
    assert_eq!(hex(p.accent), "#CE422B", "the accent is the logo's rust red");

    assert!(luma(p.control_tint) > 200, "the light theme's selection tint is pale, so dark text reads on it");
    assert!(luma(p.text) < 100, "the light theme's text is dark");
    theme::configure(true);
    let p = theme::palette();
    assert!(luma(p.control_tint) < 90, "the dark theme's selection tint is dark, so light text reads on it");
    assert!(luma(p.text) > 150, "the dark theme's text is light");

    theme::configure(false); // leave the palette as the suite found it
}
