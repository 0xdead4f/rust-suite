//! The palettes, the interface font size, and `init`, which applies the chosen theme to
//! gpui-component's stock widgets.

pub mod check_icon;
pub mod dialog_icon;
pub mod flat_button;
pub mod flat_combo_box;
pub mod flat_scroll_bar;
pub mod flat_split_pane;
pub mod flat_tabbed_pane;
pub mod flat_table;
pub mod pill_tabbed_pane;
pub mod rounded_border;

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use gpui_kit::component::scroll::ScrollbarMode;
use gpui_kit::component::{Theme as Gc, ThemeMode};
use gpui_kit::*;
use parking_lot::{Mutex, RwLock};

pub use rustsuite_core::ui::DEFAULT_FONT_SIZE;
pub use rustsuite_core::ui::{CustomTheme, PALETTE_ENTRIES as ENTRIES, PaletteEntry, ResolvedTheme, ThemeBase, ThemeChoice, ThemeColor, ThemeError, ThemeInfo, Themes};

pub fn hex(rgb: u32) -> Hsla {
    gpui_kit::rgb(rgb).into()
}

pub fn hexa(rgb: u32, alpha: u8) -> Hsla {
    gpui_kit::rgba((rgb << 8) | alpha as u32).into()
}

macro_rules! palette {
    ($($group:literal { $(#[doc = $doc:literal] $NAME:ident $field:ident = $light:literal, $dark:literal;)* })*) => {
        #[derive(Clone, Copy, Debug, PartialEq)]
        pub struct Palette { $($(#[doc = $doc] pub $field: Hsla,)*)* }

        impl Palette {
            pub fn of(dark: bool) -> Palette {
                Palette { $($($field: hex(if dark { $dark } else { $light }),)*)* }
            }

            /// In [`ENTRIES`]' order.
            fn from_colors(colors: &[ThemeColor]) -> Palette {
                let mut c = colors.iter().map(|c| hsla(*c));
                Palette { $($($field: c.next().unwrap_or_default(),)*)* }
            }

            /// In [`ENTRIES`]' order.
            pub fn colors(&self) -> impl Iterator<Item = Hsla> {
                [$($(self.$field,)*)*].into_iter()
            }
        }
    };
}

// The table lives in rustsuite-core, which reads and checks theme files against it.
rustsuite_core::palette_table!(palette);

pub fn hsla(c: ThemeColor) -> Hsla {
    gpui_kit::rgba(c.0).into()
}

static LIGHT: OnceLock<Palette> = OnceLock::new();
static DARK: OnceLock<Palette> = OnceLock::new();
/// None shows the built-in palette [`IS_DARK`] names.
static CUSTOM: RwLock<Option<&'static Palette>> = RwLock::new(None);
static IS_DARK: AtomicBool = AtomicBool::new(false);
/// The theme chosen, and why a custom one gave way to its base.
static CHOSEN: RwLock<(ThemeChoice, Option<String>)> = RwLock::new((ThemeChoice::Light, None));

pub fn palette() -> &'static Palette {
    CUSTOM.read().unwrap_or_else(|| builtin(is_dark()))
}

fn builtin(dark: bool) -> &'static Palette {
    if dark { DARK.get_or_init(|| Palette::of(true)) } else { LIGHT.get_or_init(|| Palette::of(false)) }
}

/// Keep a custom palette for good, so [`palette`] can lend it out.
fn intern(p: Palette) -> &'static Palette {
    // ponytail: every distinct custom palette shown stays for the process (under 1 KB each), so
    // `palette()` can stay `&'static`. Return `Palette` by value (it is `Copy`) if that ever
    // matters.
    static SHOWN: Mutex<Vec<&'static Palette>> = Mutex::new(Vec::new());
    let mut shown = SHOWN.lock();
    if let Some(&kept) = shown.iter().find(|k| ***k == p) {
        return kept;
    }
    let kept: &'static Palette = Box::leak(Box::new(p));
    shown.push(kept);
    kept
}

/// `built_in`, a shade the built-in themes draw next to `entry`, while the theme on show leaves
/// `entry` alone; else `entry`'s colour at its opacity, so no surface keeps a colour the theme
/// cannot change.
pub fn shade(entry: fn(&Palette) -> Hsla, built_in: Hsla) -> Hsla {
    let e = entry(palette());
    if e == entry(builtin(is_dark())) { built_in } else { Hsla { a: e.a * built_in.a, ..e } }
}

/// `c`, taken while `made` was on show, as the palette on show paints it: the colour of one of
/// `made`'s entries becomes that entry's colour now, at the same opacity; any other is kept.
pub fn recolour(c: Hsla, made: &Palette) -> Hsla {
    let now = palette();
    if std::ptr::eq(made, now) || made == now {
        return c;
    }
    // ponytail: two entries of one colour are told apart by palette order (the first wins), and
    // colours mixed from the palette (blends) stay as made until their view makes them
    // again.
    let same = |m: &Hsla| (m.h, m.s, m.l) == (c.h, c.s, c.l) && m.a > 0.0;
    match made.colors().zip(now.colors()).find(|(m, _)| same(m)) {
        Some((m, n)) => Hsla { a: (n.a * c.a / m.a).min(1.0), ..n },
        None => c,
    }
}

/// Whether the theme was switched since `made`, which then becomes the palette on show: for views
/// that keep palette colours inside a widget's state.
pub fn switched(made: &mut &'static Palette) -> bool {
    let now = palette();
    let was: &Palette = std::mem::replace(made, now);
    !std::ptr::eq(was, now)
}

/// A custom theme is as dark as its base.
pub fn is_dark() -> bool {
    IS_DARK.load(Ordering::Relaxed)
}

/// The palette only; [`apply`] also restyles the stock widgets.
pub fn configure(dark: bool) {
    point(None, dark);
}

fn point(custom: Option<&'static Palette>, dark: bool) {
    *CUSTOM.write() = custom;
    IS_DARK.store(dark, Ordering::Relaxed);
}

/// GPUI's text scale as f32 bits: GNOME's on Wayland, 1 elsewhere (X11 has it in the window scale).
static TEXT_SCALE: AtomicU32 = AtomicU32::new(1f32.to_bits());

/// Read once at startup: `RUSTSUITE_FONT_SIZE`, else the pref `ui.fontSize` (9 to 24), else the
/// desktop's, else 11; times `ui.scale` where the windows are not scaled by it; times the desktop's
/// text scale.
pub fn font_size() -> i32 {
    static SIZE: OnceLock<i32> = OnceLock::new();
    let size = *SIZE.get_or_init(rustsuite_core::ui::base_font_size) as f32;
    (size * f32::from_bits(TEXT_SCALE.load(Ordering::Relaxed))).round() as i32
}

fn follow_text_scale(cx: &mut App) {
    TEXT_SCALE.store(cx.text_scale_factor().to_bits(), Ordering::Relaxed);
    cx.on_text_scale_factor_change(|cx| {
        TEXT_SCALE.store(cx.text_scale_factor().to_bits(), Ordering::Relaxed);
        let custom = CUSTOM.read().copied();
        install(custom, is_dark(), cx);
    })
    .detach();
}

/// The desktop's interface family, when installed: GPUI cannot draw a family it lacks.
fn desktop_family(cx: &App) -> Option<SharedString> {
    static FAMILY: OnceLock<Option<SharedString>> = OnceLock::new();
    FAMILY
        .get_or_init(|| {
            let family = rustsuite_core::ui::font_family(rustsuite_core::ui::desktop_font_name()?);
            cx.text_system().all_font_names().iter().any(|n| n == family).then(|| family.to_string().into())
        })
        .clone()
}

/// Shared by buttons, fields and cards.
pub const RADIUS: f32 = 4.0;

pub fn ui_font_family(cx: &App) -> SharedString {
    cx.global::<Gc>().font_family.clone()
}

pub fn mono_font_family(cx: &App) -> SharedString {
    cx.global::<Gc>().mono_font_family.clone()
}

pub fn choice() -> ThemeChoice {
    CHOSEN.read().0.clone()
}

/// Why the chosen custom theme is not on show but its base is.
pub fn problem() -> Option<String> {
    CHOSEN.read().1.clone()
}

/// Call once, before any window opens. A custom theme that cannot be used gives way to its base;
/// [`problem`] says why.
pub fn init(cx: &mut App) {
    gpui_kit::init(cx);
    follow_text_scale(cx);
    let _ = show(ThemeChoice::preferred().resolve(), cx);
    gpui_kit::component::set_icon_resolver(cx, |path, _| crate::glyphs::stock_icon(path));
}

/// Switch live and keep the choice as the pref `ui.theme`. A missing or broken custom theme gives
/// way to its base (else light), and the error says why.
pub fn choose(choice: &ThemeChoice, cx: &mut App) -> Result<(), String> {
    choice.save();
    show(choice.resolve(), cx)
}

/// Read the choice afresh, after its file or the zebra stripe changed.
pub fn reload(cx: &mut App) -> Result<(), String> {
    show(ThemeChoice::preferred().resolve(), cx)
}

fn show(r: ResolvedTheme, cx: &mut App) -> Result<(), String> {
    let custom = match (&r.choice, &r.problem) {
        (ThemeChoice::Custom(_), None) => Some(Palette::from_colors(&r.colors)),
        _ => None,
    };
    install(custom, r.dark, cx);
    if let Some(problem) = &r.problem {
        rustsuite_core::core::Debug::error(problem, None);
    }
    let result = r.problem.clone().map_or(Ok(()), Err);
    *CHOSEN.write() = (r.choice, r.problem);
    result
}

/// Switch live without storing the pref; [`choose`] stores it.
pub fn apply(dark: bool, cx: &mut App) {
    install(None, dark, cx);
    *CHOSEN.write() = (if dark { ThemeChoice::Dark } else { ThemeChoice::Light }, None);
}

fn install(custom: Option<Palette>, dark: bool, cx: &mut App) {
    point(custom.map(intern), dark);
    // Changing the mode reloads that mode's registered colours, so set ours in a second edit.
    Gc::change(if dark { ThemeMode::Dark } else { ThemeMode::Light }, None, cx);
    let p = *palette();
    let zebra = rustsuite_core::ui::zebra();
    let fs = px(font_size() as f32);
    let family = desktop_family(cx);
    Gc::update(cx, |t| {
        let white = gpui_kit::white();
        let clear = gpui_kit::transparent_black();
        let c = &mut t.colors;
        c.background = p.bg;
        c.foreground = p.text;
        c.border = p.border;
        c.accent = p.accent_light;
        c.accent_foreground = p.text;
        c.muted = p.surface;
        c.muted_foreground = p.muted;
        c.primary = p.accent;
        c.primary_hover = p.accent_dark;
        c.primary_active = p.accent_dark;
        c.primary_foreground = white;
        c.secondary = p.surface;
        c.secondary_hover = p.surface_2;
        c.secondary_active = p.surface_3;
        c.secondary_foreground = p.text;
        c.button = p.surface;
        c.button_hover = p.surface_2;
        c.button_active = p.surface_3;
        c.button_foreground = p.text;
        c.button_secondary = p.surface;
        c.button_secondary_hover = p.surface_2;
        c.button_secondary_active = p.surface_3;
        c.button_secondary_foreground = p.text;
        c.button_primary = p.accent;
        c.button_primary_hover = p.accent_dark;
        c.button_primary_active = p.accent_dark;
        c.button_primary_foreground = white;
        c.input = p.field_border;
        c.ring = p.control;
        c.caret = p.text;
        c.selection = p.accent_light;
        c.popover = p.bg;
        c.popover_foreground = p.text;
        c.list = p.content;
        c.list_active = p.accent_light;
        c.list_active_border = p.control;
        c.list_even = if zebra { p.accent_faint } else { p.content };
        c.list_head = p.header;
        c.list_hover = p.content;
        c.table = p.content;
        c.table_even = if zebra { p.accent_faint } else { p.content };
        c.table_hover = p.content;
        c.table_active = p.accent_light;
        c.table_active_border = p.control;
        c.table_head = p.header;
        c.table_head_foreground = p.text;
        c.table_foot = p.header;
        c.table_foot_foreground = p.text;
        c.table_row_border = clear;
        c.scrollbar = p.bg;
        c.scrollbar_thumb = p.scroll_thumb;
        c.scrollbar_thumb_hover = p.scroll_thumb_hover;
        c.tab_bar = p.bg;
        c.tab_bar_segmented = p.surface;
        c.tab = p.bg;
        c.tab_active = p.bg;
        c.tab_foreground = p.tab_text;
        c.tab_active_foreground = p.tab_text_on;
        c.title_bar = p.chrome;
        c.title_bar_border = p.border;
        c.status_bar = p.chrome;
        c.status_bar_border = p.border;
        c.switch = p.toggle_off;
        c.switch_thumb = white;
        c.progress_bar = p.accent;
        c.slider_bar = p.control;
        c.slider_thumb = white;
        c.link = p.accent;
        c.link_hover = p.accent_dark;
        c.link_active = p.accent_dark;
        c.danger = hex(0xD51F3D);
        c.danger_foreground = white;
        c.success = p.ok;
        c.success_foreground = white;
        c.warning = hex(0xE08A1E);
        c.warning_foreground = white;
        c.info = p.control;
        c.info_foreground = white;
        c.drag_border = p.control;
        c.drop_target = p.control_tint;
        c.window_border = p.border;
        c.overlay = clear;
        c.sidebar = p.bg;
        c.sidebar_border = p.border;
        c.sidebar_foreground = p.text;
        c.sidebar_accent = p.accent_light;
        c.sidebar_accent_foreground = p.text;
        c.sidebar_primary = p.accent;
        c.sidebar_primary_foreground = white;
        c.accordion = p.bg;
        c.group_box = p.card;
        c.group_box_foreground = p.text;
        c.description_list_label = p.surface;
        c.description_list_label_foreground = p.text;
        c.skeleton = p.surface_2;
        if let Some(f) = family {
            t.font_family = f;
        }
        t.font_size = fs;
        t.mono_font_size = fs;
        t.radius = px(RADIUS);
        t.radius_lg = px(RADIUS);
        t.shadow = false;
        t.focus_ring = false;
        t.scrollbar_mode = ScrollbarMode::Always;
    });
    // Every theme edit rebuilds gpui-base's styles (scrollbars, split handles) from scratch, once
    // now and again after the font is resolved, so lay ours over them both times.
    restyle_base(cx);
    cx.defer(restyle_base);
}

fn restyle_base(cx: &mut App) {
    flat_scroll_bar::install(cx);
    flat_split_pane::install(cx);
    cx.refresh_windows();
}
