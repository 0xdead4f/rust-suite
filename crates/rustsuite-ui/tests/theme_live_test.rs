//! A theme switched live reaches what views keep between frames, and a custom theme the shades
//! drawn next to the entries it sets.

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, App, AppContext as _, Hsla, TestAppContext, px, size};
use rustsuite_core::ui::MessageEditorModel;
use rustsuite_ui::glyphs::{self, Glyph};
use rustsuite_ui::message_editor::MessageEditor;
use rustsuite_ui::message_pair::MessagePair;
use rustsuite_ui::row_tree::{RowTree, TreeNode};
use rustsuite_ui::testing;
use rustsuite_ui::theme::check_icon::check_icon;
use rustsuite_ui::theme::{self, ENTRIES, Palette, ThemeChoice, Themes, hex, hexa};

/// `colors` are (key, 0xRRGGBB).
fn choose(name: &str, base: &str, colors: &[(&str, u32)], cx: &mut App) {
    let colors: Vec<String> = colors.iter().map(|(k, v)| format!("\"{k}\": \"#{v:06X}\"")).collect();
    let dir = Themes::dir().expect("RUSTSUITE_THEMES is set");
    std::fs::create_dir_all(&dir).unwrap();
    let text = format!("{{\"name\": \"{name}\", \"base\": \"{base}\", \"colors\": {{{}}}}}", colors.join(", "));
    std::fs::write(dir.join(Themes::file_name(name)), text).unwrap();
    assert_eq!(theme::choose(&ThemeChoice::Custom(name.into()), cx), Ok(()));
}

/// The outlines of an unticked box and an unticked radio.
fn unticked() -> [Hsla; 2] {
    [check_icon(false, false, true, false).colors()[0], check_icon(true, false, true, false).colors()[1]]
}

fn paint(cx: &mut TestAppContext, windows: &[AnyWindowHandle]) {
    cx.run_until_parked();
    for w in windows {
        cx.update_window(*w, |_, window, cx| window.render_frame(cx)).expect("the window is open");
    }
}

// One case, because the palette on show is process-wide.
#[gpui_kit::test]
fn a_theme_switched_live_reaches_what_views_keep(cx: &mut TestAppContext) {
    let root = std::env::temp_dir().join(format!("rustsuite-theme-live-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    // SAFETY: this is the binary's only test, and nothing has read the environment yet.
    unsafe {
        std::env::set_var("RUSTSUITE_THEMES", root.join("themes"));
        std::env::set_var("RUSTSUITE_SETTINGS", root.join("settings.json"));
        std::env::remove_var("RUSTSUITE_THEME");
    }
    let (light, dark) = (Palette::of(false), Palette::of(true));
    // No grey, so none is a built-in's.
    let loud: Vec<(&str, u32)> = ENTRIES.iter().enumerate().map(|(i, e)| (e.key, 0x10_20_30 + i as u32 * 0x01_02_03)).collect();

    let (tree_window, tree) = testing::open(cx, size(px(300.), px(200.)), |_, cx| {
        cx.new(|cx| {
            let p = theme::palette();
            let mut t = RowTree::new(cx).background(p.content);
            t.set_roots(vec![TreeNode::new("a", "Muted").color(p.muted).icon(glyphs::gear(16.0, p.icon)), TreeNode::new("b", "Plain")], cx);
            t
        })
    });
    let (pair_window, pair) = testing::open(cx, size(px(600.), px(400.)), |window, cx| {
        let req = cx.new(|cx| MessageEditor::new(None, MessageEditorModel::REQUEST, true, window, cx));
        let resp = cx.new(|cx| MessageEditor::new(None, MessageEditorModel::RESPONSE, false, window, cx));
        cx.new(|cx| MessagePair::new(req, resp, cx))
    });
    let windows = [tree_window, pair_window];
    paint(cx, &windows);
    let mark = cx.update(|_| glyphs::gear(16.0, theme::palette().icon));
    let faint = cx.update(|_| glyphs::gear(16.0, theme::palette().icon.opacity(0.5)));
    let red = cx.update(|_| {
        Glyph::new("theme-live-red", 4.0, 4.0, hex(0xD51F3D), |g| {
            g.rect(0.0, 0.0, 4.0, 4.0, true);
        })
    });
    let mut made = theme::palette();
    assert!(!theme::switched(&mut made), "nothing switched yet");

    let built_in = hex(0xB0AFAF);
    let wash = hexa(0xEC673A, 120);
    cx.update(|cx| {
        assert_eq!(*theme::palette(), light);
        assert_eq!(theme::shade(|p| p.toggle_off, built_in), built_in, "a built-in theme keeps its own shade");
        assert_eq!(theme::shade(|p| p.accent, wash), wash);
        let t = tree.read(cx);
        assert_eq!((t.node("a").unwrap().text_color(), t.node("b").unwrap().text_color(), t.fill()), (light.muted, light.text, light.content));
        assert_eq!(pair.read(cx).blank_background(), light.content);
        assert_eq!(mark.colors(), vec![light.icon]);
        assert_eq!(unticked(), [hex(0xB5B5B5); 2], "the light theme's own shade");
    });

    // What was kept takes the new theme's colours.
    cx.update(|cx| choose("Loud", "light", &loud, cx));
    paint(cx, &windows);
    assert!(theme::switched(&mut made), "a switch is seen once");
    assert!(!theme::switched(&mut made));
    let l = *theme::palette();
    for (a, b) in l.colors().zip(light.colors()) {
        assert_ne!(a, b, "every loud colour is its own");
    }
    cx.update(|cx| {
        assert!(!theme::is_dark());
        assert_eq!(theme::shade(|p| p.toggle_off, built_in), l.toggle_off, "the theme's entry replaces the shade");
        assert_eq!(theme::shade(|p| p.accent, wash), Hsla { a: wash.a, ..l.accent }, "at the shade's opacity");
        let t = tree.read(cx);
        assert_eq!((t.node("a").unwrap().text_color(), t.node("b").unwrap().text_color(), t.fill()), (l.muted, l.text, l.content));
        assert_eq!(t.node("a").unwrap().icon.as_ref().map(Glyph::colors), Some(vec![l.icon]), "a node's mark");
        assert_eq!(pair.read(cx).blank_background(), l.content);
        assert_eq!(mark.colors(), vec![l.icon], "a kept mark");
        assert_eq!(faint.colors(), vec![l.icon.opacity(0.5)], "at the opacity it was given");
        assert_eq!(red.colors(), vec![hex(0xD51F3D)], "a colour of no entry stays");
        assert_eq!(theme::recolour(hex(0x123456), &light), hex(0x123456));
        assert_eq!(theme::recolour(light.muted, &light), l.muted);
        assert_eq!(unticked(), [l.field_border; 2], "outlined as a field is");
    });

    // A theme that leaves an entry alone keeps the shades drawn next to it.
    cx.update(|cx| {
        choose("Paper", "light", &[("BG", 0xF4ECD8)], cx);
        assert_eq!(theme::shade(|p| p.toggle_off, built_in), built_in);
        assert_eq!(theme::shade(|p| p.bg, hex(0xEBF1F6)), hex(0xF4ECD8));
        assert_eq!(unticked(), [hex(0xB5B5B5); 2]);
    });

    // A dark theme that leaves FIELD_BORDER alone outlines boxes in its SURFACE_3.
    cx.update(|cx| {
        choose("Slate", "dark", &[("SURFACE_3", 0x40506A)], cx);
        assert_eq!(unticked(), [hex(0x40506A); 2]);
    });

    cx.update(|cx| choose("Loud Dark", "dark", &loud, cx));
    paint(cx, &windows);
    let d = *theme::palette();
    for (a, b) in d.colors().zip(dark.colors()) {
        assert_ne!(a, b, "every loud colour is its own");
    }
    cx.update(|cx| {
        assert!(theme::is_dark());
        assert_eq!(theme::shade(|p| p.border, hex(0x555555)), d.border);
        let t = tree.read(cx);
        assert_eq!((t.node("a").unwrap().text_color(), t.fill()), (d.muted, d.content));
        assert_eq!(pair.read(cx).blank_background(), d.content);
        assert_eq!(mark.colors(), vec![d.icon]);
        assert_eq!(unticked(), [d.field_border; 2]);
    });

    // The built-in dark theme keeps its own shades; back in light, all is as it was.
    cx.update(|cx| theme::apply(true, cx));
    paint(cx, &windows);
    cx.update(|cx| {
        assert_eq!(theme::shade(|p| p.border, hex(0x555555)), hex(0x555555));
        assert_eq!(tree.read(cx).node("a").unwrap().text_color(), dark.muted);
        assert_eq!(mark.colors(), vec![dark.icon]);
        assert_eq!(unticked(), [dark.surface_3; 2]);
    });
    cx.update(|cx| theme::apply(false, cx));
    paint(cx, &windows);
    assert!(theme::switched(&mut made));
    cx.update(|cx| {
        let t = tree.read(cx);
        assert_eq!((t.node("a").unwrap().text_color(), t.fill()), (light.muted, light.content));
        assert_eq!(pair.read(cx).blank_background(), light.content);
        assert_eq!(mark.colors(), vec![light.icon]);
    });
    let _ = std::fs::remove_dir_all(&root);
}
