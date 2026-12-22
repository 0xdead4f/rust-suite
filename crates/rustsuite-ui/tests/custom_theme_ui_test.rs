//! Custom themes on screen: the saved choice, switching live, and giving way to the base.

use gpui_kit::component::Theme as Gc;
use gpui_kit::{App, Hsla, Rgba, TestAppContext};
use rustsuite_ui::theme::{self, Palette, PaletteEntry, ThemeChoice, ThemeColor, Themes};

fn hex(c: Hsla) -> String {
    let r = Rgba::from(c);
    let ch = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    ThemeColor((ch(r.r) << 24) | (ch(r.g) << 16) | (ch(r.b) << 8) | ch(r.a)).to_string()
}

fn shown(cx: &App) -> (String, String, String, String, bool, bool) {
    let p = theme::palette();
    let gc = Gc::global(cx);
    (hex(p.bg), hex(p.text), hex(gc.colors.background), hex(gc.colors.foreground), gc.is_dark(), theme::is_dark())
}

// One case, because the palette, the pref and the themes folder are process-wide.
#[gpui_kit::test]
fn a_custom_theme_colours_the_palette_and_the_stock_widgets(cx: &mut TestAppContext) {
    let root = std::env::temp_dir().join(format!("rustsuite-custom-theme-ui-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    // SAFETY: this is the binary's only test, and nothing has read the environment yet.
    unsafe {
        std::env::set_var("RUSTSUITE_THEMES", root.join("themes"));
        std::env::set_var("RUSTSUITE_SETTINGS", root.join("settings.json"));
        std::env::remove_var("RUSTSUITE_THEME");
    }

    ThemeChoice::Custom("Solarized Dark".into()).save();
    cx.update(rustsuite_ui::init);
    cx.update(|cx| {
        assert_eq!(theme::choice(), ThemeChoice::Custom("Solarized Dark".into()));
        assert_eq!(theme::problem(), None);
        let solarized = Themes::load("Solarized Dark").unwrap().resolved();
        assert!(theme::palette().colors().eq(solarized.iter().map(|c| theme::hsla(*c))), "every colour is the theme's");
        let s = |k: &str| solarized[PaletteEntry::index(k).unwrap()].to_string();
        assert_eq!(shown(cx), (s("BG"), s("TEXT"), s("BG"), s("TEXT"), true, true));
    });

    cx.update(|cx| {
        assert_eq!(theme::choose(&ThemeChoice::Custom("Nord".into()), cx), Ok(()));
        assert_eq!(ThemeChoice::saved(), ThemeChoice::Custom("Nord".into()));
        assert_eq!(shown(cx), ("#2E3440".into(), "#D8DEE9".into(), "#2E3440".into(), "#D8DEE9".into(), true, true));
        let p = theme::palette();
        let c = &Gc::global(cx).colors;
        assert_eq!((c.primary, c.list, c.table_active, c.ring, c.scrollbar_thumb), (p.accent, p.content, p.accent_light, p.control, p.scroll_thumb));
        assert_eq!(hex(p.pill_bar), "#D08770", "the pill tabs' bar");
        assert_eq!(hex(p.error_red), "#E08A92", "error text");
    });

    // A light-base theme takes the light theme's colours for the rest.
    std::fs::create_dir_all(root.join("themes")).unwrap();
    std::fs::write(root.join("themes").join("paper.json"), r##"{"name": "Paper", "colors": {"BG": "#F4ECD8", "text": "#3B2F2F"}}"##).unwrap();
    cx.update(|cx| {
        assert_eq!(theme::choose(&ThemeChoice::Custom("Paper".into()), cx), Ok(()));
        assert_eq!(shown(cx), ("#F4ECD8".into(), "#3B2F2F".into(), "#F4ECD8".into(), "#3B2F2F".into(), false, false));
        assert_eq!(theme::palette().content, Palette::of(false).content, "a colour left out is the base's");
    });

    // A file changed on disk shows on reload.
    std::fs::write(root.join("themes").join("paper.json"), r##"{"name": "Paper", "colors": {"ACCENT": "#8B3A1A"}}"##).unwrap();
    cx.update(|cx| {
        assert_eq!(theme::reload(cx), Ok(()), "reload reads the file again");
        assert_eq!(hex(theme::palette().accent), "#8B3A1A");
        assert_eq!(hex(Gc::global(cx).colors.primary), "#8B3A1A");
        assert_eq!(hex(theme::palette().bg), hex(Palette::of(false).bg));
    });

    // A broken file gives way to its base, and says why.
    std::fs::write(root.join("themes").join("broken.json"), r#"{"name": "Broken", "base": "dark", "colors": {"BG": "nope"}}"#).unwrap();
    cx.update(|cx| {
        let why = theme::choose(&ThemeChoice::Custom("Broken".into()), cx).expect_err("a broken theme is refused");
        assert!(why.contains("broken.json") && why.contains("colors.BG"), "{why}");
        assert_eq!(theme::problem(), Some(why));
        assert_eq!(theme::choice(), ThemeChoice::Custom("Broken".into()), "still the choice");
        assert_eq!(*theme::palette(), Palette::of(true), "the dark theme, its base");
        let dark = Palette::of(true);
        assert_eq!(shown(cx), (hex(dark.bg), hex(dark.text), hex(dark.bg), hex(dark.text), true, true));
    });

    // A missing theme gives way to light.
    cx.update(|cx| {
        assert!(theme::choose(&ThemeChoice::Custom("Missing".into()), cx).is_err());
        assert!(theme::problem().is_some_and(|p| p.contains("Missing")));
        assert_eq!(*theme::palette(), Palette::of(false));
        assert!(!theme::is_dark() && !Gc::global(cx).is_dark());

        assert_eq!(theme::choose(&ThemeChoice::Dark, cx), Ok(()));
        assert_eq!((*theme::palette(), theme::problem(), theme::is_dark()), (Palette::of(true), None, true));
        theme::apply(false, cx);
        assert_eq!((*theme::palette(), theme::choice(), theme::is_dark()), (Palette::of(false), ThemeChoice::Light, false));
        assert_eq!(ThemeChoice::saved(), ThemeChoice::Dark, "apply leaves the pref alone");
    });

    let _ = std::fs::remove_dir_all(&root);
}
