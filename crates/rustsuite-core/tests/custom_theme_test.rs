use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, Once};

use rustsuite_core::ui::{CustomTheme, PALETTE_ENTRIES, PaletteEntry, Prefs, ThemeBase, ThemeChoice, ThemeColor, ThemeError, Themes, base_colors, dark_preferred};

fn root() -> PathBuf {
    std::env::temp_dir().join(format!("rustsuite-custom-theme-test-{}", std::process::id()))
}

fn themes_dir() -> PathBuf {
    root().join("themes")
}

/// The themes folder, the settings file and `RUSTSUITE_THEME` are process-wide: cases that use
/// them run one at a time, each with an empty themes folder and no theme pref.
fn turn() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    static ENV: Once = Once::new();
    let guard = TURN.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: set once, before any case reads these variables, and only ever to these values.
    ENV.call_once(|| unsafe {
        std::env::set_var("RUSTSUITE_THEMES", themes_dir());
        std::env::set_var("RUSTSUITE_SETTINGS", root().join("settings.json"));
        std::env::remove_var("RUSTSUITE_THEME");
    });
    let _ = std::fs::remove_dir_all(themes_dir());
    Prefs::put(ThemeChoice::PREF, None);
    guard
}

fn parse(json: &str) -> CustomTheme {
    CustomTheme::parse(json).unwrap_or_else(|e| panic!("{json} did not parse: {e}"))
}

fn error(json: &str) -> ThemeError {
    match CustomTheme::parse(json) {
        Ok(t) => panic!("{json} parsed as {t:?}"),
        Err(e) => e,
    }
}

fn color(t: &CustomTheme, key: &str) -> ThemeColor {
    t.resolved()[PaletteEntry::index(key).unwrap_or_else(|| panic!("{key}"))]
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn names() -> Vec<(String, bool)> {
    Themes::list().into_iter().map(|t| (t.name, t.preset)).collect()
}

#[test]
fn a_theme_file_names_its_colours_by_constant_or_field_name() {
    let t =
        parse(r##"{"name": " Nord ", "base": "dark", "author": "A. Author", "description": "Cold.", "colors": {"ACCENT": "#88C0D0", "bg": "#2e3440", "BORDER": "#11223380"}}"##);
    assert_eq!(t.name, "Nord", "the name is trimmed");
    assert_eq!(t.base, ThemeBase::Dark);
    assert_eq!((t.author.as_str(), t.description.as_str()), ("A. Author", "Cold."));
    assert_eq!(color(&t, "ACCENT"), ThemeColor::rgb(0x88C0D0));
    assert_eq!(color(&t, "BG"), ThemeColor::rgb(0x2E3440), "given by its field name");
    assert_eq!(color(&t, "accent"), color(&t, "ACCENT"), "either name reads it");
    assert_eq!(color(&t, "border").alpha(), 0x80, "#RRGGBBAA keeps its alpha");
    assert_eq!(color(&t, "TEXT"), ThemeColor::rgb(0xC5C7C8), "not set: the base's");
}

#[test]
fn a_colour_left_out_takes_the_base_value() {
    let t = parse(r##"{"name": "x", "base": "dark", "colors": {"BG": "#010203"}}"##);
    let all = t.resolved();
    assert_eq!(all.len(), PALETTE_ENTRIES.len());
    for (e, c) in PALETTE_ENTRIES.iter().zip(&all) {
        let want = if e.key == "BG" { ThemeColor::rgb(0x010203) } else { ThemeColor::rgb(e.dark) };
        assert_eq!(*c, want, "{}", e.key);
    }
    let plain = parse(r#"{"name": "x"}"#);
    assert_eq!(plain.base, ThemeBase::Light, "no base is light");
    assert_eq!(plain.resolved(), base_colors(false), "and every colour is the light theme's");
    assert_eq!(parse(r#"{"name": "x", "base": "dark", "colors": null}"#).resolved(), base_colors(true));
}

#[test]
fn an_unknown_key_or_a_bad_value_is_an_error_naming_it() {
    let cases: &[(&str, &str, &str)] = &[
        (r##"{"name": "x", "colors": {"ACCNT": "#FFFFFF"}}"##, "colors.ACCNT", "not a colour of the palette"),
        (r##"{"name": "x", "colors": {"BG": "#12345"}}"##, "colors.BG", "\"#12345\" is not a colour"),
        (r##"{"name": "x", "colors": {"BG": "#GGGGGG"}}"##, "colors.BG", "#RRGGBB or #RRGGBBAA"),
        (r##"{"name": "x", "colors": {"BG": "FFFFFF"}}"##, "colors.BG", "not a colour"),
        (r##"{"name": "x", "colors": {"TEXT": 255}}"##, "colors.TEXT", "must be text"),
        (r##"{"name": "x", "colors": {"BG": "#000000", "bg": "#FFFFFF"}}"##, "colors.", "given twice (as BG and as bg)"),
        (r##"{"name": "x", "colours": {}}"##, "\"colours\"", "is not a theme field"),
        (r##"{"base": "dark"}"##, "\"name\"", "is missing"),
        (r##"{"name": "   "}"##, "\"name\"", "is empty"),
        (r##"{"name": 7}"##, "\"name\"", "must be text"),
        (r##"{"name": "x", "base": "blue"}"##, "\"base\"", "\"light\" or \"dark\", not \"blue\""),
        (r##"{"name": "x", "colors": ["#FFFFFF"]}"##, "\"colors\"", "must be an object"),
        (r##"{"name": "x""##, "not a theme file", "EOF"),
        (r##"["name"]"##, "not a theme file", "a JSON object"),
    ];
    for (json, key, problem) in cases {
        let e = error(json).to_string();
        assert!(e.contains(key) && e.contains(problem), "{json}: {e:?} should name {key:?} and say {problem:?}");
    }
    assert!(matches!(error(r##"{"name": "x", "colors": {"ACCNT": "#FFFFFF"}}"##), ThemeError::Color { key, .. } if key == "ACCNT"));
    assert!(matches!(error(r##"{"name": "x", "base": "blue"}"##), ThemeError::Field { field, .. } if field == "base"));
}

#[test]
fn colours_read_and_write_as_hex() {
    assert_eq!(ThemeColor::parse("#abcdef"), Ok(ThemeColor::rgb(0xABCDEF)));
    assert_eq!(ThemeColor::parse(" #ABCDEF80 "), Ok(ThemeColor(0xABCDEF80)));
    assert_eq!(ThemeColor::rgb(0xABCDEF).to_string(), "#ABCDEF", "opaque: no alpha");
    assert_eq!(ThemeColor(0xABCDEF80).to_string(), "#ABCDEF80");
    assert_eq!(ThemeColor(0xABCDEF80).rgb24(), 0xABCDEF);
    for bad in ["ABCDEF", "#ABC", "#ABCDEFA", "#ABCDEF0011", "#ABCDEG", "", "#+BCDEF"] {
        assert!(ThemeColor::parse(bad).is_err(), "{bad:?} is not a colour");
    }
}

#[test]
fn a_file_name_keeps_to_safe_characters() {
    assert_eq!(Themes::file_name("Solarized Dark"), "solarized-dark.json");
    assert_eq!(Themes::file_name("Nord"), "nord.json");
    assert_eq!(Themes::file_name("a/b\\c:d*e?f"), "a-b-c-d-e-f.json");
    assert_eq!(Themes::file_name("../../etc/passwd"), "etc-passwd.json", "no way out of the folder");
    assert_eq!(Themes::file_name("Thème Ünï  2.0"), "th-me-n-2.0.json");
    assert_eq!(Themes::file_name("  "), "theme.json");
    assert_eq!(Themes::file_name("CON"), "con_.json", "a Windows device name");
    assert_eq!(Themes::file_name("lpt1"), "lpt1_.json");
    assert_eq!(Themes::file_name("aux.dark"), "aux_.dark.json", "one with a dot too");
    assert_eq!(Themes::file_name(&"x".repeat(100)), format!("{}.json", "x".repeat(64)));
}

#[test]
fn the_folder_lists_and_loads_themes() {
    let _turn = turn();
    assert_eq!(Themes::dir(), Some(themes_dir()), "RUSTSUITE_THEMES names the folder");
    let presets = vec![("High Contrast".to_string(), true), ("Nord".to_string(), true), ("Solarized Dark".to_string(), true)];
    assert_eq!(names(), presets, "an empty folder lists the presets");

    write(&themes_dir().join("zed.json"), r##"{"name": "Zed", "colors": {"ACCENT": "#123456"}}"##);
    write(&themes_dir().join("alpha.json"), r#"{"name": "alpha", "base": "dark"}"#);
    let listed = names();
    let order: Vec<&str> = listed.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(order, ["alpha", "High Contrast", "Nord", "Solarized Dark", "Zed"], "sorted by name, whatever the case");
    assert!(listed.iter().all(|(n, preset)| *preset == ["High Contrast", "Nord", "Solarized Dark"].contains(&n.as_str())), "the presets are marked: {listed:?}");
    assert_eq!(Themes::load("Zed").map(|t| color(&t, "ACCENT")), Ok(ThemeColor::rgb(0x123456)));

    write(&themes_dir().join("broken.json"), r#"{"name": "Broken", "base": "dark", "colors": {"BG": "nope"}}"#);
    write(&themes_dir().join("junk.json"), "{");
    write(&themes_dir().join("notes.txt"), "not a theme");
    let all = Themes::list();
    let broken = all.iter().find(|t| t.name == "Broken").expect("the broken theme is listed");
    assert_eq!(broken.base, ThemeBase::Dark, "its base read as far as it goes");
    assert!(broken.problem.as_deref().is_some_and(|p| p.contains("colors.BG")), "{broken:?}");
    let junk = all.iter().find(|t| t.name == "junk").expect("a file that is not JSON is listed by its file name");
    assert!(junk.problem.is_some() && junk.path == Some(themes_dir().join("junk.json")));
    assert!(!all.iter().any(|t| t.name == "notes"), "only .json files are themes");
    assert!(matches!(Themes::load("Broken"), Err(ThemeError::Color { key, .. }) if key == "BG"));
    assert_eq!(Themes::load("Gone"), Err(ThemeError::NotFound("Gone".into())));

    // The user's theme of a preset's name takes its place, until it is gone.
    write(&themes_dir().join("nord.json"), r#"{"name": "Nord"}"#);
    let nord: Vec<_> = Themes::list().into_iter().filter(|t| t.name == "Nord").collect();
    assert_eq!(nord.len(), 1, "listed once");
    assert!(!nord[0].preset);
    assert_eq!(Themes::load("Nord").map(|t| t.base), Ok(ThemeBase::Light));
    std::fs::remove_file(themes_dir().join("nord.json")).unwrap();
    assert_eq!(Themes::load("Nord").map(|t| t.base), Ok(ThemeBase::Dark), "the preset is back");
}

#[test]
fn the_choice_is_light_dark_or_a_custom_theme() {
    for (value, want) in [
        ("dark", ThemeChoice::Dark),
        ("DARK", ThemeChoice::Dark),
        ("light", ThemeChoice::Light),
        ("", ThemeChoice::Light),
        ("blue", ThemeChoice::Light),
        ("custom:Nord", ThemeChoice::Custom("Nord".into())),
        (" Custom: Solarized Dark ", ThemeChoice::Custom("Solarized Dark".into())),
        ("custom:", ThemeChoice::Light),
    ] {
        assert_eq!(ThemeChoice::parse(value), want, "{value:?}");
    }
    assert_eq!(ThemeChoice::Custom("Nord".into()).value(), "custom:Nord");
    assert_eq!(ThemeChoice::Dark.to_string(), "dark");

    let _turn = turn();
    assert_eq!(ThemeChoice::preferred(), ThemeChoice::Light, "light when nothing is saved");
    ThemeChoice::Custom("Nord".into()).save();
    assert_eq!(Prefs::get("ui.theme").as_deref(), Some("custom:Nord"));
    assert_eq!(ThemeChoice::preferred(), ThemeChoice::Custom("Nord".into()));
    assert!(dark_preferred(), "Nord's base is dark");
    ThemeChoice::Custom("High Contrast".into()).save();
    assert!(!dark_preferred(), "High Contrast's base is light");
    ThemeChoice::Custom("Missing".into()).save();
    assert!(!dark_preferred(), "a theme that is not there is light");

    // SAFETY: inside the turn, which every case that reads the environment takes.
    unsafe { std::env::set_var("RUSTSUITE_THEME", "custom:Nord") };
    let flagged = (ThemeChoice::preferred(), dark_preferred());
    unsafe { std::env::set_var("RUSTSUITE_THEME", "dark") };
    let dark = ThemeChoice::preferred();
    unsafe { std::env::remove_var("RUSTSUITE_THEME") };
    assert_eq!(flagged, (ThemeChoice::Custom("Nord".into()), true), "RUSTSUITE_THEME wins over the pref");
    assert_eq!(dark, ThemeChoice::Dark);
    assert_eq!(ThemeChoice::saved(), ThemeChoice::Custom("Missing".into()), "the flag is not saved");
}

#[test]
fn a_missing_or_broken_custom_theme_gives_way_to_its_base() {
    let _turn = turn();
    let nord = ThemeChoice::Custom("Nord".into()).resolve();
    assert_eq!((nord.dark, nord.problem.clone()), (true, None));
    assert_eq!(nord.colors, Themes::load("Nord").unwrap().resolved());
    let light = ThemeChoice::Light.resolve();
    assert_eq!((light.dark, light.colors, light.problem), (false, base_colors(false), None));

    write(&themes_dir().join("broken.json"), r#"{"name": "Broken", "base": "dark", "colors": {"BG": "nope"}}"#);
    let broken = ThemeChoice::Custom("Broken".into()).resolve();
    assert!(broken.dark, "its base, read as far as the file goes");
    assert_eq!(broken.colors, base_colors(true));
    let why = broken.problem.expect("it says why");
    assert!(why.contains("\"Broken\"") && why.contains("dark theme") && why.contains("broken.json") && why.contains("colors.BG"), "{why}");

    let missing = ThemeChoice::Custom("Missing".into()).resolve();
    assert_eq!((missing.dark, missing.colors), (false, base_colors(false)), "no theme: light");
    assert!(missing.problem.is_some_and(|p| p.contains("no theme named \"Missing\"")));

    write(&themes_dir().join("garbled.json"), "{ not json");
    let garbled = ThemeChoice::Custom("Garbled".into()).resolve();
    assert!(!garbled.dark, "no base to read: light");
    assert!(garbled.problem.is_some_and(|p| p.contains("garbled.json") && p.contains("not a theme file")));
}

#[test]
fn a_byte_order_mark_is_skipped_and_an_empty_file_says_so() {
    let _turn = turn();
    let marked = parse("\u{feff}{\"name\": \"Marked\", \"colors\": {\"BG\": \"#102030\"}}");
    assert_eq!(color(&marked, "BG"), ThemeColor::rgb(0x102030), "as some editors save UTF-8");
    assert_eq!(error("").to_string(), "not a theme file: the file is empty");
    assert_eq!(error(" \n").to_string(), "not a theme file: the file is empty");

    write(&themes_dir().join("marked.json"), "\u{feff}{\"name\": \"Marked\", \"base\": \"dark\"}");
    write(&themes_dir().join("empty.json"), "");
    let all = Themes::list();
    let marked = all.iter().find(|t| t.name == "Marked").expect("a marked file is listed by its theme's name");
    assert_eq!((marked.base, marked.problem.clone()), (ThemeBase::Dark, None));
    assert_eq!(Themes::load("Marked").map(|t| t.base), Ok(ThemeBase::Dark));
    let empty = all.iter().find(|t| t.name == "empty").expect("an empty file is listed by its file name");
    assert_eq!(empty.problem.as_deref(), Some("not a theme file: the file is empty"));
    let shown = ThemeChoice::Custom("empty".into()).resolve();
    assert!(!shown.dark && shown.problem.as_deref().is_some_and(|p| p.contains("empty.json: not a theme file: the file is empty")), "{shown:?}");
}

#[test]
fn of_two_files_that_name_one_theme_the_first_is_used_throughout() {
    let _turn = turn();
    write(&themes_dir().join("a-twin.json"), r##"{"name": "Twin", "colors": {"BG": "#111111"}}"##);
    write(&themes_dir().join("twin.json"), r##"{"name": "Twin", "colors": {"BG": "#222222"}}"##);
    let twins: Vec<_> = Themes::list().into_iter().filter(|t| t.name == "Twin").collect();
    assert_eq!(twins.len(), 1, "listed once");
    assert_eq!(twins[0].path, Some(themes_dir().join("a-twin.json")), "the first by file name");
    let twin = Themes::load("Twin").unwrap();
    assert_eq!(color(&twin, "BG"), ThemeColor::rgb(0x111111), "the listed one is the one loaded");
    assert_eq!(ThemeChoice::Custom("Twin".into()).resolve().colors, twin.resolved(), "and the one shown");
    std::fs::remove_file(themes_dir().join("a-twin.json")).unwrap();
    assert_eq!(color(&Themes::load("Twin").unwrap(), "BG"), ThemeColor::rgb(0x222222), "the other takes over once it is gone");
}

#[cfg(unix)]
#[test]
fn a_themes_folder_that_cannot_be_read_is_reported() {
    use std::os::unix::fs::PermissionsExt;
    let _turn = turn();
    write(&themes_dir().join("locked.json"), r#"{"name": "Locked", "base": "dark"}"#);
    let mode = |m: u32| std::fs::set_permissions(themes_dir(), std::fs::Permissions::from_mode(m)).unwrap();
    mode(0o000);
    let (unreadable, load, listed, shown) = (std::fs::read_dir(themes_dir()).is_err(), Themes::load("Locked"), names(), ThemeChoice::Custom("Locked".into()).resolve());
    mode(0o755);
    if !unreadable {
        return; // run as root, which reads any folder
    }
    assert!(matches!(&load, Err(ThemeError::Io(m)) if m.starts_with("the themes folder ") && m.contains("cannot be read")), "{load:?}");
    assert_eq!(listed.len(), 3, "the presets are still there: {listed:?}");
    assert!(!shown.dark, "no base to read: light");
    assert!(shown.problem.as_deref().is_some_and(|p| p.contains("could not be used") && p.contains("The themes folder ")), "{shown:?}");
}

/// WCAG relative luminance of 0xRRGGBB.
fn luminance(rgb: u32) -> f64 {
    let lin = |c: u32| {
        let c = c as f64 / 255.0;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * lin((rgb >> 16) & 255) + 0.7152 * lin((rgb >> 8) & 255) + 0.0722 * lin(rgb & 255)
}

fn contrast(a: u32, b: u32) -> f64 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// The pairs a theme must keep apart, and by how much (WCAG contrast). "#FFF" is the white drawn on
/// the accent and switched-on controls.
const LEGIBLE: &[(&str, &[&str], f64)] = &[
    (
        "TEXT",
        &[
            "BG",
            "CONTENT",
            "SURFACE",
            "SURFACE_2",
            "SURFACE_3",
            "CARD",
            "HEADER",
            "CHROME",
            "FIELD",
            "FIELD_BG",
            "ACCENT_LIGHT",
            "ACCENT_FAINT",
            "CONTROL_TINT",
            "CURRENT_LINE",
            "DIFF_DELETED",
            "DIFF_ADDED",
            "DIFF_MODIFIED",
        ],
        4.5,
    ),
    ("TEXT", &["HIGHLIGHT"], 3.0),
    ("MUTED", &["BG", "CONTENT", "CARD", "SURFACE"], 3.0),
    ("DISABLED_TEXT", &["BG"], 3.0),
    ("DISABLED_TEXT", &["SURFACE"], 2.4),
    ("TAB_TEXT", &["BG"], 4.5),
    ("TAB_TEXT_ON", &["BG", "SURFACE"], 4.5),
    ("ICON", &["BG", "CONTENT", "SURFACE"], 3.0),
    ("ERROR_RED", &["BG", "CONTENT"], 4.5),
    ("OK", &["BG", "CONTENT"], 3.0),
    ("HEX_OFFSET", &["CONTENT"], 3.0),
    ("#FFF", &["ACCENT", "ACCENT_DARK", "CONTROL"], 3.0),
    ("BORDER", &["BG", "CONTENT"], 1.2),
    ("FIELD_BORDER", &["FIELD_BG"], 1.5),
    ("TOGGLE_OFF", &["BG"], 1.3),
    ("SCROLL_THUMB", &["BG"], 1.2),
    ("SCROLL_THUMB_HOVER", &["SCROLL_THUMB"], 1.1),
    ("ACCENT_LIGHT", &["CONTENT"], 1.2),
    ("CONTROL", &["CONTENT"], 2.0),
    ("ACCENT", &["BG"], 2.5),
    ("PILL_BAR", &["SURFACE"], 2.0),
];

/// The colours of message text, which must read on the content and on the caret's line.
const CODE: &[&str] = &["CODE_TEXT", "CODE_NAME", "CODE_PARAM", "CODE_VALUE", "CODE_TAG", "CODE_COMMENT", "CODE_STRING", "CODE_NUMBER", "CODE_START", "CODE_KEY", "HEX_ASCII"];

/// Where `colors` (palette order) falls short of [`LEGIBLE`] and of [`CODE`]'s 4.5 on the
/// content and 4.0 on the current line.
fn shortfalls(colors: &[ThemeColor]) -> Vec<String> {
    let of = |key: &str| if key == "#FFF" { 0xFFFFFF } else { colors[PaletteEntry::index(key).unwrap_or_else(|| panic!("{key}"))].rgb24() };
    let code = CODE.iter().flat_map(|c| [(*c, &["CONTENT"] as &[&str], 4.5), (*c, &["CURRENT_LINE"] as &[&str], 4.0)]);
    let mut short = Vec::new();
    for (fg, bgs, need) in LEGIBLE.iter().copied().chain(code) {
        for bg in bgs {
            let c = contrast(of(fg), of(bg));
            if c < need {
                short.push(format!("{fg} on {bg}: {c:.2} < {need}"));
            }
        }
    }
    short
}

#[test]
fn the_presets_are_complete_legible_and_bundled() {
    let presets = Themes::presets();
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../rustsuite-ui/themes");
    let mut on_disk: Vec<PathBuf> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")).collect();
    on_disk.sort();
    assert_eq!(presets.len(), on_disk.len(), "every file in {} is bundled", dir.display());
    assert!(presets.len() >= 3);
    for path in on_disk {
        let text = std::fs::read_to_string(&path).unwrap();
        let t = parse(&text);
        assert!(presets.contains(&t), "{} is bundled", path.display());
        assert_eq!(path.file_name().unwrap().to_string_lossy(), Themes::file_name(&t.name), "{} is named after its theme", path.display());
        assert!(!t.author.is_empty() && !t.description.is_empty(), "{} says who made it and what it is", t.name);
        // Parsing refuses an unknown or repeated key, so as many keys as entries is every colour.
        let set = serde_json::from_str::<serde_json::Value>(&text).unwrap()["colors"].as_object().map_or(0, |c| c.len());
        assert_eq!(set, PALETTE_ENTRIES.len(), "{} sets every colour", t.name);
        assert_eq!(shortfalls(&t.resolved()), Vec::<String>::new(), "{} is legible", t.name);
    }
    let names: Vec<&str> = presets.iter().map(|t| t.name.as_str()).collect();
    assert!(names.contains(&"High Contrast") && names.contains(&"Nord") && names.contains(&"Solarized Dark"), "{names:?}");
    assert!(presets.iter().any(|t| t.base == ThemeBase::Light) && presets.iter().any(|t| t.base == ThemeBase::Dark));
}

#[test]
fn the_built_in_themes_meet_the_same_bar() {
    assert_eq!(shortfalls(&base_colors(false)), Vec::<String>::new(), "light");
    assert_eq!(shortfalls(&base_colors(true)), Vec::<String>::new(), "dark");
}

#[test]
fn every_entry_has_a_key_a_field_a_description_and_a_group() {
    let mut keys = std::collections::HashSet::new();
    let mut groups: Vec<&str> = Vec::new();
    for e in PALETTE_ENTRIES {
        assert!(keys.insert(e.key), "{} is listed twice", e.key);
        assert_eq!(e.field, e.key.to_lowercase(), "{}'s field is its name in lower case", e.key);
        let d = e.description();
        assert!(!d.is_empty() && !d.contains('\n') && d.ends_with('.') && d.starts_with(char::is_uppercase), "{}: one line describes it: {d:?}", e.key);
        assert!(!e.group.is_empty());
        if groups.last() != Some(&e.group) {
            assert!(!groups.contains(&e.group), "the {} group is in one piece", e.group);
            groups.push(e.group);
        }
        assert_eq!(PaletteEntry::index(e.key), PaletteEntry::index(e.field));
    }
    assert_eq!(PaletteEntry::index("BG"), Some(0));
    assert_eq!(PaletteEntry::index("Bg"), None, "the Java name or the field name, nothing between");
    assert_eq!(base_colors(false)[0], ThemeColor::rgb(0xFBFBFB), "the light page");
    assert_eq!(base_colors(true)[0], ThemeColor::rgb(0x323334), "the dark page");
}

/// The key table of docs/themes.md, as PALETTE_ENTRIES gives it.
fn key_table() -> String {
    let mut out = String::new();
    let mut group = "";
    for e in PALETTE_ENTRIES {
        if e.group != group {
            group = e.group;
            out.push_str(&format!("\n### {group}\n\n| Key | What it colours | Light | Dark |\n|---|---|---|---|\n"));
        }
        out.push_str(&format!("| `{}` | {} | `{}` | `{}` |\n", e.key, e.description(), ThemeColor::rgb(e.light), ThemeColor::rgb(e.dark)));
    }
    out
}

#[test]
fn the_docs_key_table_is_the_palette() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/themes.md");
    let doc = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let (start, end) = ("<!-- key table: generated from PALETTE_ENTRIES -->\n", "\n<!-- end of key table -->");
    let from = doc.find(start).map(|i| i + start.len()).expect("the start marker");
    let to = doc.find(end).expect("the end marker");
    let want = key_table();
    assert!(doc.get(from..to) == Some(want.as_str()), "{} disagrees with PALETTE_ENTRIES; its table should be:\n{start}{want}{end}", path.display());
}

#[test]
fn the_docs_examples_are_theme_files() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/themes.md");
    let doc = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let examples: Vec<&str> = doc.split("```json\n").skip(1).map(|b| b.split("```").next().unwrap_or_default()).collect();
    assert!(!examples.is_empty(), "docs/themes.md shows a theme file");
    for json in examples {
        if let Err(e) = CustomTheme::parse(json) {
            panic!("an example of docs/themes.md is not a theme file ({e}):\n{json}");
        }
    }
}
