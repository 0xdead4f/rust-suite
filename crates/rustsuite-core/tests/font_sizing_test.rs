use rustsuite_core::ui::{font_family, pixel_size};

#[test]
fn a_desktop_font_name_gives_its_family() {
    assert_eq!(font_family("Noto Sans 10"), "Noto Sans");
    assert_eq!(font_family(" Ubuntu Sans 11 "), "Ubuntu Sans");
    assert_eq!(font_family("Cantarell, 10.5"), "Cantarell", "a family list's comma");
    assert_eq!(font_family("Adwaita Sans"), "Adwaita Sans", "no size");
    assert_eq!(font_family("DejaVu Sans Bold 10"), "DejaVu Sans Bold", "style words stay");
}

#[test]
fn a_desktop_font_name_and_resolution_give_a_pixel_size() {
    assert_eq!(pixel_size(Some("Noto Sans 10"), 96.0), 13, "10pt at 96 dpi");
    assert_eq!(pixel_size(Some("Sans 8"), 96.0), 11, "8pt at 96 dpi");
    assert_eq!(pixel_size(Some("Ubuntu 11"), 96.0), 15, "11pt at 96 dpi");
    assert_eq!(pixel_size(Some("DejaVu Sans Bold 10.5"), 96.0), 14, "a fractional size");
}

#[test]
fn a_name_with_no_size_or_an_absurd_one_gives_nothing() {
    assert_eq!(pixel_size(None, 96.0), 0, "no name");
    assert_eq!(pixel_size(Some("Noto Sans"), 96.0), 0, "no size");
    assert_eq!(pixel_size(Some("Noto Sans 2"), 96.0), 0, "too small to be real");
    assert_eq!(pixel_size(Some("Noto Sans 40"), 96.0), 0, "too large to be real");
}
