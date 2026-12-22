//! Custom themes: the user's own palettes, kept as JSON files (docs/themes.md) in
//! `~/.rustsuite/themes`. A theme file names the colours it changes; every other takes its base
//! theme's value.

use std::collections::HashSet;
use std::fmt;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use super::Prefs;
use crate::core::os;

/// The palette, one line a colour: its key in a theme file, the UI `Palette`'s field, its light and
/// dark values, and (the doc comment, which docs/themes.md repeats) what it colours. The UI's
/// `Palette` and [`PALETTE_ENTRIES`] both expand from it.
#[macro_export]
macro_rules! palette_table {
    ($m:ident) => {
        $m! {
            "Page and surfaces" {
                /// The page: the background of panels, menus, tab bars and scrollbar tracks.
                BG bg = 0xFBFBFB, 0x323334;
                /// Tables, trees, lists, editors and text areas: the content that sits on the page.
                CONTENT content = 0xFFFFFF, 0x2B2B2B;
                /// Raised surfaces: buttons, toolbars, pills and segmented bars.
                SURFACE surface = 0xEEEEEE, 0x424244;
                /// A surface or grey button under the pointer, and code blocks in advisories.
                SURFACE_2 surface_2 = 0xE4E4E4, 0x4A4A4D;
                /// A surface or grey button being pressed, and the marks of a disabled ticked control.
                SURFACE_3 surface_3 = 0xD8D8D8, 0x525255;
                /// Cards and other raised panels that sit on the page.
                CARD card = 0xFFFFFF, 0x323334;
                /// Table, list and tree headers.
                HEADER header = 0xEEEEEE, 0x424244;
                /// Window chrome: the menu bar, the title bar and the status bar.
                CHROME chrome = 0xFBFBFB, 0x323334;
            }
            "Text and lines" {
                /// Text, and the marks drawn beside it.
                TEXT text = 0x2B2B2B, 0xC5C7C8;
                /// Secondary text: hints, notes, captions, placeholders and line numbers.
                MUTED muted = 0x6B6B6B, 0x9EA0A1;
                /// The label of a disabled control: dimmed, but still easy to read.
                DISABLED_TEXT disabled_text = 0x4B4B4B, 0x7D7F81;
                /// The titles of unselected tabs.
                TAB_TEXT tab_text = 0x2B2B2B, 0xC5C7C8;
                /// The selected tab's title and headings (bold labels too, in a dark theme).
                TAB_TEXT_ON tab_text_on = 0x000000, 0xFFFFFF;
                /// Strokes of small drawn icons: gears, arrows, help marks, the file chooser's marks.
                ICON icon = 0x555555, 0xC5C7C8;
                /// Hairlines and outlines: table grids, cards, dividers, menu rules, the rule beside line numbers.
                BORDER border = 0xDFDFDF, 0x525255;
                /// Error messages in text.
                ERROR_RED error_red = 0xCC0000, 0xFF6B68;
            }
            "Accent" {
                /// The accent: the primary button, the selected tab's underline, links and progress bars.
                ACCENT accent = 0xCE422B, 0xE0533A;
                /// The accent under the pointer or pressed: primary buttons and links.
                ACCENT_DARK accent_dark = 0xB53320, 0xCE422B;
                /// Selection: selected rows, text and menu items.
                ACCENT_LIGHT accent_light = 0xCADAF0, 0x2C5175;
                /// The zebra stripe of tables and lists.
                ACCENT_FAINT accent_faint = 0xFAFAFA, 0x333333;
                /// The bar across the foot of the selected pill tab (Intruder's Positions, Payloads...).
                PILL_BAR pill_bar = 0xE5533B, 0xE0533A;
            }
            "Controls" {
                /// Switched-on controls: ticks, radios, switches, segments and chips; the focus ring.
                CONTROL control = 0x26639C, 0x26649D;
                /// The tint behind a selected card or list row, a drop target and the out-of-scope banner.
                CONTROL_TINT control_tint = 0xEAEFF5, 0x323945;
                /// The fill of an unselected segment in a segmented control.
                SEGMENT_OFF segment_off = 0xDFDFDF, 0x525255;
                /// The track of a switched-off switch.
                TOGGLE_OFF toggle_off = 0xB8BCC2, 0x525255;
                /// The fill of a read-only field.
                FIELD field = 0xFBFBFB, 0x323334;
                /// The fill of a field or combo box that can be typed in or chosen from.
                FIELD_BG field_bg = 0xFBFBFB, 0x323334;
                /// The outline of a field, combo box, tick box or radio button you can use.
                FIELD_BORDER field_border = 0xC9C9C9, 0x6A6A6C;
                /// The outline of an ordinary (grey) button.
                BUTTON_BORDER button_border = 0xDFDFDF, 0x424244;
                /// The scrollbar thumb.
                SCROLL_THUMB scroll_thumb = 0xDFDFDF, 0x525255;
                /// The scrollbar thumb under the pointer.
                SCROLL_THUMB_HOVER scroll_thumb_hover = 0xC9C9C9, 0x6A6A6C;
            }
            "Status" {
                /// Success: a finished task, a running service.
                OK ok = 0x3A9A4B, 0x5CC46E;
                /// The background of search matches in message views.
                HIGHLIGHT highlight = 0xFFF176, 0x7A6000;
            }
            "Message text" {
                /// Message text that carries no syntax colour.
                CODE_TEXT code_text = 0x141414, 0xBABABA;
                /// Header names and JSON keys.
                CODE_NAME code_name = 0x000075, 0xD1E8F9;
                /// Parameter, cookie and attribute names.
                CODE_PARAM code_param = 0x0000C0, 0xBBCDFF;
                /// Parameter, cookie and attribute values.
                CODE_VALUE code_value = 0xA01010, 0xA5C35B;
                /// Markup tag names.
                CODE_TAG code_tag = 0xB000C0, 0xBBCDFF;
                /// Markup comments and declarations.
                CODE_COMMENT code_comment = 0x005A00, 0x9EA0A1;
                /// JSON strings.
                CODE_STRING code_string = 0x005A00, 0xE9C063;
                /// JSON numbers.
                CODE_NUMBER code_number = 0x0B7285, 0xA5C35B;
                /// A message's start line (no view colours it yet).
                CODE_START code_start = 0x8A1F1F, 0xD1E8F9;
                /// JSON keys apart from names (no view colours it yet).
                CODE_KEY code_key = 0x9A4A0A, 0xBBCDFF;
                /// The band behind the line the caret is on.
                CURRENT_LINE current_line = 0xF0F0F0, 0x35383A;
            }
            "Hex view" {
                /// The hex view's offset column.
                HEX_OFFSET hex_offset = 0x888888, 0xA0A0A0;
                /// The hex view's text column.
                HEX_ASCII hex_ascii = 0x335588, 0xBBCDFF;
            }
            "Differences" {
                /// Comparisons: the background of deleted runs.
                DIFF_DELETED diff_deleted = 0xF7C9C9, 0x6B2B2B;
                /// Comparisons: the background of added runs.
                DIFF_ADDED diff_added = 0xCBE8CB, 0x2B5B2B;
                /// Comparisons: the background of modified runs.
                DIFF_MODIFIED diff_modified = 0xC7DCF5, 0x2B4566;
            }
        }
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PaletteEntry {
    /// As theme files write it (`ACCENT_LIGHT`).
    pub key: &'static str,
    /// The UI `Palette`'s field (`accent_light`), which theme files also accept.
    pub field: &'static str,
    /// 0xRRGGBB in the built-in light theme.
    pub light: u32,
    /// 0xRRGGBB in the built-in dark theme.
    pub dark: u32,
    /// The group the docs list it under.
    pub group: &'static str,
    doc: &'static str,
}

macro_rules! entries {
    ($($group:literal { $(#[doc = $doc:literal] $key:ident $field:ident = $light:literal, $dark:literal;)* })*) => {
        /// The order theme files are written in.
        pub const PALETTE_ENTRIES: &[PaletteEntry] = &[$($(PaletteEntry {
            key: stringify!($key),
            field: stringify!($field),
            light: $light,
            dark: $dark,
            group: $group,
            doc: $doc,
        },)*)*];
    };
}

palette_table!(entries);

impl PaletteEntry {
    pub fn description(&self) -> &'static str {
        self.doc.trim()
    }

    pub fn base_value(&self, dark: bool) -> ThemeColor {
        ThemeColor::rgb(if dark { self.dark } else { self.light })
    }

    pub fn index(key: &str) -> Option<usize> {
        PALETTE_ENTRIES.iter().position(|e| e.key == key || e.field == key)
    }
}

pub fn base_colors(dark: bool) -> Vec<ThemeColor> {
    PALETTE_ENTRIES.iter().map(|e| e.base_value(dark)).collect()
}

/// 0xRRGGBBAA, written `#RRGGBB` or `#RRGGBBAA`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ThemeColor(pub u32);

impl ThemeColor {
    pub const fn rgb(rgb: u32) -> ThemeColor {
        ThemeColor((rgb << 8) | 0xFF)
    }

    /// Without the alpha: 0xRRGGBB.
    pub fn rgb24(self) -> u32 {
        self.0 >> 8
    }

    /// 0 (clear) to 255 (opaque).
    pub fn alpha(self) -> u8 {
        self.0 as u8
    }

    pub fn parse(text: &str) -> Result<ThemeColor, String> {
        let t = text.trim();
        let bad = || format!("\"{text}\" is not a colour: write #RRGGBB or #RRGGBBAA");
        let digits = t.strip_prefix('#').filter(|d| (d.len() == 6 || d.len() == 8) && d.bytes().all(|b| b.is_ascii_hexdigit())).ok_or_else(bad)?;
        let v = u32::from_str_radix(digits, 16).map_err(|_| bad())?;
        Ok(if digits.len() == 6 { ThemeColor::rgb(v) } else { ThemeColor(v) })
    }
}

impl fmt::Display for ThemeColor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.alpha() == 0xFF { write!(f, "#{:06X}", self.rgb24()) } else { write!(f, "#{:08X}", self.0) }
    }
}

/// The built-in theme a custom theme starts from. It gives every colour the file leaves out, and
/// decides whether the theme counts as dark.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ThemeBase {
    #[default]
    Light,
    Dark,
}

impl ThemeBase {
    pub fn of(dark: bool) -> ThemeBase {
        if dark { ThemeBase::Dark } else { ThemeBase::Light }
    }

    pub fn is_dark(self) -> bool {
        self == ThemeBase::Dark
    }

    pub fn name(self) -> &'static str {
        if self.is_dark() { "dark" } else { "light" }
    }

    fn parse(text: &str) -> Option<ThemeBase> {
        let t = text.trim();
        if t.eq_ignore_ascii_case("dark") {
            Some(ThemeBase::Dark)
        } else if t.eq_ignore_ascii_case("light") {
            Some(ThemeBase::Light)
        } else {
            None
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ThemeError {
    /// Not JSON, or not a JSON object.
    Json(String),
    /// A top-level field that is unknown, missing or wrong.
    Field {
        field: String,
        problem: String,
    },
    /// A colour whose key is not in the palette, or whose value is not a colour.
    Color {
        key: String,
        problem: String,
    },
    NotFound(String),
    Io(String),
}

impl fmt::Display for ThemeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ThemeError::Json(m) => write!(f, "not a theme file: {m}"),
            ThemeError::Field { field, problem } => write!(f, "\"{field}\" {problem}"),
            ThemeError::Color { key, problem } => write!(f, "colors.{key}: {problem}"),
            ThemeError::NotFound(name) => write!(f, "there is no theme named \"{name}\""),
            ThemeError::Io(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for ThemeError {}

fn field_error(field: &str, problem: impl Into<String>) -> ThemeError {
    ThemeError::Field { field: field.into(), problem: problem.into() }
}

fn io_error(path: &Path, e: std::io::Error) -> ThemeError {
    ThemeError::Io(format!("{}: {e}", path.display()))
}

/// A name trimmed, or why it cannot name a theme.
fn checked_name(name: &str) -> Result<String, ThemeError> {
    let n = name.trim();
    let problem = if n.is_empty() {
        "is empty"
    } else if n.chars().count() > 64 {
        "is longer than 64 characters"
    } else if n.chars().any(char::is_control) {
        "holds a control character"
    } else {
        return Ok(n.to_string());
    };
    Err(field_error("name", problem))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomTheme {
    pub name: String,
    pub base: ThemeBase,
    pub author: String,
    pub description: String,
    /// One per [`PALETTE_ENTRIES`] entry; `None` takes the base's value.
    colors: Vec<Option<ThemeColor>>,
}

impl CustomTheme {
    pub fn new(name: &str, base: ThemeBase) -> CustomTheme {
        CustomTheme { name: name.trim().to_string(), base, author: String::new(), description: String::new(), colors: vec![None; PALETTE_ENTRIES.len()] }
    }

    /// An unknown field or colour key, or a value that is not a colour, is an error.
    pub fn parse(json: &str) -> Result<CustomTheme, ThemeError> {
        let json = unmarked(json);
        if json.trim().is_empty() {
            return Err(ThemeError::Json("the file is empty".into()));
        }
        let value: Value = serde_json::from_str(json).map_err(|e| ThemeError::Json(e.to_string()))?;
        let Value::Object(map) = value else { return Err(ThemeError::Json("a theme is a JSON object".into())) };
        if let Some(other) = map.keys().find(|k| !["name", "base", "author", "description", "colors"].contains(&k.as_str())) {
            return Err(field_error(other, "is not a theme field: a theme has name, base, author, description and colors"));
        }
        let text = |field: &str| match map.get(field) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(s)) => Ok(Some(s.clone())),
            Some(_) => Err(field_error(field, "must be text")),
        };
        let name = checked_name(&text("name")?.ok_or_else(|| field_error("name", "is missing"))?)?;
        let base = match text("base")? {
            None => ThemeBase::Light,
            Some(b) => ThemeBase::parse(&b).ok_or_else(|| field_error("base", format!("must be \"light\" or \"dark\", not \"{b}\"")))?,
        };
        let mut theme = CustomTheme::new(&name, base);
        theme.author = text("author")?.unwrap_or_default();
        theme.description = text("description")?.unwrap_or_default();
        match map.get("colors") {
            None | Some(Value::Null) => {}
            Some(Value::Object(colors)) => {
                for (key, value) in colors {
                    let bad = |problem: String| ThemeError::Color { key: key.clone(), problem };
                    let i = PaletteEntry::index(key).ok_or_else(|| bad("is not a colour of the palette (docs/themes.md lists them)".into()))?;
                    let Value::String(text) = value else { return Err(bad("must be text such as \"#RRGGBB\"".into())) };
                    let color = ThemeColor::parse(text).map_err(bad)?;
                    if theme.colors[i].is_some() {
                        let e = &PALETTE_ENTRIES[i];
                        return Err(bad(format!("is given twice (as {} and as {})", e.key, e.field)));
                    }
                    theme.colors[i] = Some(color);
                }
            }
            Some(_) => return Err(field_error("colors", "must be an object of colours, such as {\"BG\": \"#2E3440\"}")),
        }
        Ok(theme)
    }

    /// In palette order, the base's colour where the theme sets none.
    pub fn resolved(&self) -> Vec<ThemeColor> {
        PALETTE_ENTRIES.iter().zip(&self.colors).map(|(e, c)| c.unwrap_or_else(|| e.base_value(self.base.is_dark()))).collect()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeInfo {
    pub name: String,
    pub base: ThemeBase,
    pub author: String,
    pub description: String,
    /// Bundled with the suite: read-only.
    pub preset: bool,
    /// `None` for a preset.
    pub path: Option<PathBuf>,
    /// Why the file cannot be used, when it is broken.
    pub problem: Option<String>,
}

impl ThemeInfo {
    fn of(t: &CustomTheme, path: Option<PathBuf>) -> ThemeInfo {
        ThemeInfo { name: t.name.clone(), base: t.base, author: t.author.clone(), description: t.description.clone(), preset: path.is_none(), path, problem: None }
    }
}

const PRESETS: &[&str] = &[
    include_str!("../../../rustsuite-ui/themes/high-contrast.json"),
    include_str!("../../../rustsuite-ui/themes/nord.json"),
    include_str!("../../../rustsuite-ui/themes/solarized-dark.json"),
];

/// Without the byte order mark some editors write first.
fn unmarked(text: &str) -> &str {
    text.strip_prefix('\u{feff}').unwrap_or(text)
}

/// A file read as far as it goes: its JSON object, if it is one.
fn peek(path: &Path) -> Option<Map<String, Value>> {
    match serde_json::from_str(unmarked(&std::fs::read_to_string(path).ok()?)).ok()? {
        Value::Object(map) => Some(map),
        _ => None,
    }
}

fn peek_name(map: &Map<String, Value>) -> Option<String> {
    map.get("name").and_then(Value::as_str).map(|n| n.trim().to_string()).filter(|n| !n.is_empty())
}

fn peek_base(map: &Map<String, Value>) -> Option<ThemeBase> {
    map.get("base").and_then(Value::as_str).and_then(ThemeBase::parse)
}

pub struct Themes;

impl Themes {
    /// `RUSTSUITE_THEMES` when set.
    pub fn dir() -> Option<PathBuf> {
        if let Some(p) = std::env::var_os("RUSTSUITE_THEMES") {
            return Some(PathBuf::from(p));
        }
        std::env::home_dir().map(|h| h.join(".rustsuite").join("themes"))
    }

    /// "Solarized Dark" is `solarized-dark.json`.
    pub fn file_name(name: &str) -> String {
        let mut stem = String::new();
        for c in name.trim().chars() {
            if c.is_ascii_alphanumeric() || c == '.' || c == '_' {
                stem.push(c.to_ascii_lowercase());
            } else if !stem.ends_with('-') {
                stem.push('-');
            }
        }
        let stem: String = stem.trim_matches(['-', '.']).chars().take(64).collect();
        format!("{}.json", os::guard_file_name(if stem.is_empty() { "theme" } else { &stem }))
    }

    fn files() -> Vec<PathBuf> {
        let Some(entries) = Self::dir().and_then(|d| std::fs::read_dir(d).ok()) else { return Vec::new() };
        let mut files: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file() && p.extension().is_some_and(|x| x.eq_ignore_ascii_case("json")))
            .filter(|p| !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')))
            .collect();
        files.sort();
        files
    }

    /// The first file (by file name) whose theme has that name, as [`Themes::list`] shows it; else the
    /// file its name gives, when that one is too broken to say whose it is.
    fn find(name: &str) -> Option<PathBuf> {
        let named = |p: &Path| peek(p).and_then(|m| peek_name(&m));
        if let Some(path) = Self::files().into_iter().find(|p| named(p).as_deref() == Some(name)) {
            return Some(path);
        }
        let path = Self::dir()?.join(Self::file_name(name));
        (path.is_file() && named(&path).is_none()).then_some(path)
    }

    /// The themes folder is there but cannot be read, or there is no such theme.
    fn missing(name: &str) -> ThemeError {
        let unreadable = Self::dir().and_then(|dir| std::fs::read_dir(&dir).err().filter(|e| e.kind() != std::io::ErrorKind::NotFound).map(|e| (dir, e)));
        match unreadable {
            Some((dir, e)) => ThemeError::Io(format!("the themes folder {} cannot be read: {e}", dir.display())),
            None => ThemeError::NotFound(name.to_string()),
        }
    }

    pub fn presets() -> Vec<CustomTheme> {
        PRESETS.iter().filter_map(|t| CustomTheme::parse(t).ok()).collect()
    }

    fn preset(name: &str) -> Option<CustomTheme> {
        Self::presets().into_iter().find(|t| t.name == name)
    }

    /// The user's themes (a broken file listed with its problem), then the presets their names do not
    /// hide, sorted by name.
    pub fn list() -> Vec<ThemeInfo> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for path in Self::files() {
            let read = std::fs::read_to_string(&path).map_err(|e| io_error(&path, e)).and_then(|t| CustomTheme::parse(&t));
            let info = match read {
                Ok(t) => ThemeInfo::of(&t, Some(path)),
                Err(e) => {
                    let map = peek(&path);
                    let name = map.as_ref().and_then(peek_name);
                    let name = name.unwrap_or_else(|| path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
                    let base = map.as_ref().and_then(peek_base).unwrap_or_default();
                    ThemeInfo { name, base, author: String::new(), description: String::new(), preset: false, path: Some(path), problem: Some(e.to_string()) }
                }
            };
            if seen.insert(info.name.clone()) {
                out.push(info);
            }
        }
        for t in Self::presets() {
            if seen.insert(t.name.clone()) {
                out.push(ThemeInfo::of(&t, None));
            }
        }
        out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then_with(|| a.name.cmp(&b.name)));
        out
    }

    /// The user's file of that name, else the preset.
    pub fn load(name: &str) -> Result<CustomTheme, ThemeError> {
        if let Some(path) = Self::find(name) {
            let text = std::fs::read_to_string(&path).map_err(|e| io_error(&path, e))?;
            return CustomTheme::parse(&text);
        }
        Self::preset(name).ok_or_else(|| Self::missing(name))
    }

    /// Read as far as its file allows: a broken one still says.
    pub fn base_of(name: &str) -> Option<ThemeBase> {
        match Self::find(name) {
            Some(path) => peek(&path).as_ref().and_then(peek_base),
            None => Self::preset(name).map(|t| t.base),
        }
    }
}

/// Which theme the interface shows: the pref `ui.theme` (or `RUSTSUITE_THEME`), `light`, `dark`
/// or `custom:<name>`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ThemeChoice {
    #[default]
    Light,
    Dark,
    Custom(String),
}

impl ThemeChoice {
    pub const PREF: &'static str = "ui.theme";

    /// Anything that is neither `dark` nor `custom:<name>` is light.
    pub fn parse(value: &str) -> ThemeChoice {
        let v = value.trim();
        if v.eq_ignore_ascii_case("dark") {
            return ThemeChoice::Dark;
        }
        match v.get(..7).filter(|p| p.eq_ignore_ascii_case("custom:")).map(|_| v[7..].trim()) {
            Some(name) if !name.is_empty() => ThemeChoice::Custom(name.to_string()),
            _ => ThemeChoice::Light,
        }
    }

    pub fn value(&self) -> String {
        match self {
            ThemeChoice::Light => "light".into(),
            ThemeChoice::Dark => "dark".into(),
            ThemeChoice::Custom(name) => format!("custom:{name}"),
        }
    }

    /// The pref alone.
    pub fn saved() -> ThemeChoice {
        Prefs::get(Self::PREF).map(|v| Self::parse(&v)).unwrap_or_default()
    }

    /// `RUSTSUITE_THEME` wins over the pref.
    pub fn preferred() -> ThemeChoice {
        match std::env::var("RUSTSUITE_THEME") {
            Ok(flag) => Self::parse(&flag),
            Err(_) => Self::saved(),
        }
    }

    pub fn save(&self) {
        Prefs::put(Self::PREF, Some(&self.value()));
    }

    /// A custom theme's base, and light when there is no such theme.
    pub fn is_dark(&self) -> bool {
        match self {
            ThemeChoice::Light => false,
            ThemeChoice::Dark => true,
            ThemeChoice::Custom(name) => Themes::base_of(name).is_some_and(ThemeBase::is_dark),
        }
    }

    /// A custom theme that is missing or broken gives way to its base, else to light, with the reason.
    pub fn resolve(&self) -> ResolvedTheme {
        let ThemeChoice::Custom(name) = self else {
            let dark = self.is_dark();
            return ResolvedTheme { choice: self.clone(), dark, colors: base_colors(dark), problem: None };
        };
        match Themes::load(name) {
            Ok(t) => ResolvedTheme { choice: self.clone(), dark: t.base.is_dark(), colors: t.resolved(), problem: None },
            Err(e) => {
                let dark = self.is_dark();
                let file = Themes::find(name).and_then(|p| p.file_name().map(|f| format!("{}: ", f.to_string_lossy()))).unwrap_or_default();
                let mut why = format!("{file}{e}");
                // A sentence of its own ("There is no theme named ..."); a file name keeps its case.
                if let (true, Some(first)) = (file.is_empty(), why.get_mut(..1)) {
                    first.make_ascii_uppercase();
                }
                let problem = format!("The theme \"{name}\" could not be used, so the {} theme is shown instead. {why}", ThemeBase::of(dark).name());
                ResolvedTheme { choice: self.clone(), dark, colors: base_colors(dark), problem: Some(problem) }
            }
        }
    }
}

impl fmt::Display for ThemeChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.value())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedTheme {
    pub choice: ThemeChoice,
    pub dark: bool,
    /// In palette order.
    pub colors: Vec<ThemeColor>,
    /// Why a custom theme could not be used.
    pub problem: Option<String>,
}
