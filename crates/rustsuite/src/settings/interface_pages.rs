//! Settings > User interface: Side panel, Message editor and Display.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::IndexPath;
use gpui_kit::component::select::SelectEvent;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rustsuite_core::core::{Os, Settings, SuiteContext};
use rustsuite_core::ui::{CheckRows, MessageEditorModel as Names, UiScale};
use rustsuite_ui::glyphs::{self, Glyph};
use rustsuite_ui::options_page::{Part, build};
use rustsuite_ui::sections;
use rustsuite_ui::settings::check_table::CheckTable;
use rustsuite_ui::settings::settings_page::{self as sp, BoundRadios, Kind, SettingsPage, clear_prefix};
use rustsuite_ui::theme::{self, ThemeChoice, Themes, palette};
use rustsuite_ui::tool_icons;
use rustsuite_ui::ui::{self, ComboItem, DialogKind, FormRow, Growth, OptionDialog, UiFont as _};

use super::network_pages::HostList;
use super::project_pages::spun;
use crate::project::restart;

/// The insets of an in-window dialog, 16 each side.
const DIALOG_INSETS: f32 = 32.0;

fn font_size() -> i32 {
    ui::font_size().round() as i32
}

struct InspectorRows {
    settings: Arc<Settings>,
    names: RefCell<Vec<&'static str>>,
}

const INSPECTOR_WHAT: [&str; 3] = ["show", "open", "wrap"];

impl CheckRows for InspectorRows {
    fn count(&self) -> usize {
        self.names.borrow().len()
    }

    fn name(&self, row: usize) -> String {
        self.names.borrow()[row].to_string()
    }

    // The selection widget is always there, open and wrapped: it shows what is selected.
    fn locked(&self, row: usize) -> bool {
        self.names.borrow()[row] == "Selection"
    }

    fn get(&self, row: usize, column: usize) -> bool {
        self.locked(row) || self.settings.get_bool(&Names::inspector_key(self.names.borrow()[row], INSPECTOR_WHAT[column]), column == 0)
    }

    fn set(&self, row: usize, column: usize, value: bool) {
        self.settings.set_bool(&Names::inspector_key(self.names.borrow()[row], INSPECTOR_WHAT[column]), value);
    }

    fn move_row(&self, from: usize, to: usize) {
        let mut names = self.names.borrow_mut();
        let n = names.remove(from);
        names.insert(to, n);
        self.settings.set("inspector.order", &names.join("|"));
    }
}

pub fn side_panel(ctx: &Arc<SuiteContext>, _: &mut Window, cx: &mut App) -> Entity<SettingsPage> {
    cx.new(|cx| {
        let s = ctx.settings().clone();
        let mut p = SettingsPage::new("settings-side-panel");
        let pos = sp::radios(&s, "sidepanel.position", "right", &["left", "right"], &["Left", "Right"]);
        let mode = sp::radios(&s, "sidepanel.mode", "auto", &["auto", "collapsed"], &["Auto-expanded when there is enough space", "Always collapsed"]);
        let rs = s.clone();
        p.block(
            "Default side panel layout",
            Kind::User,
            Some("Use these settings to choose the default layout for side panels in all tools except Intruder."),
            Some(Rc::new(move |_, _| {
                rs.remove("sidepanel.position");
                rs.remove("sidepanel.mode");
            })),
            vec![Part::with(move |_, _| {
                div().flex().flex_none().items_start().child(sp::radio_group("Position", 15.0, &pos)).child(sp::group_rule()).child(sp::radio_group("Display mode", 12.0, &mode))
            })],
        );
        let rows = Rc::new(InspectorRows { settings: s.clone(), names: RefCell::new(Names::ordered_names(&s, "inspector.order", &Names::INSPECTOR_WIDGETS)) });
        let table = cx.new(|_| CheckTable::new(rows, "Widget", &["Show", "Open by default", "Wrap text"], &[83, 205, 120, 179, 150]));
        let rs = s.clone();
        p.block(
            "Inspector widgets",
            Kind::User,
            Some("Use these settings to adjust how widgets are displayed in the inspector."),
            Some(Rc::new(move |_, _| clear_prefix(&rs, "inspector."))),
            vec![Part::element(table)],
        );
        p
    })
}

struct ViewRows {
    settings: Arc<Settings>,
    prefix: &'static str,
    names: RefCell<Vec<&'static str>>,
}

const VIEW_WHAT: [&str; 2] = ["show", "wrap"];

impl CheckRows for ViewRows {
    fn count(&self) -> usize {
        self.names.borrow().len()
    }

    fn name(&self, row: usize) -> String {
        self.names.borrow()[row].to_string()
    }

    // The text views wrap or not from their own toolbar; only the table views have the setting.
    fn has(&self, row: usize, column: usize) -> bool {
        column == 0 || !Names::view_shown_by_default(self.names.borrow()[row])
    }

    // Raw is always on offer: it is the message as it is.
    fn fixed(&self, row: usize, column: usize) -> bool {
        column == 0 && self.names.borrow()[row] == "Raw"
    }

    fn get(&self, row: usize, column: usize) -> bool {
        if self.fixed(row, column) {
            return true;
        }
        let name = self.names.borrow()[row];
        self.settings.get_bool(&Names::view_key(self.prefix, name, VIEW_WHAT[column]), column == 0 && Names::view_shown_by_default(name))
    }

    fn set(&self, row: usize, column: usize, value: bool) {
        self.settings.set_bool(&Names::view_key(self.prefix, self.names.borrow()[row], VIEW_WHAT[column]), value);
    }

    fn move_row(&self, from: usize, to: usize) {
        let mut names = self.names.borrow_mut();
        let n = names.remove(from);
        names.insert(to, n);
        self.settings.set(&format!("{}order", self.prefix), &names.join("|"));
    }
}

fn views_table(s: &Arc<Settings>, prefix: &'static str, views: &'static [&'static str], cx: &mut App) -> (Entity<CheckTable>, ui::Callback) {
    let rows = Rc::new(ViewRows { settings: s.clone(), prefix, names: RefCell::new(Names::ordered_names(s, &format!("{prefix}order"), views)) });
    let s = s.clone();
    (cx.new(|_| CheckTable::new(rows, "Type", &["Show", "Wrap text"], &[0, 242, 244, 241])), Rc::new(move |_, _| clear_prefix(&s, prefix)))
}

/// Those this build can decode.
pub const CHARSETS: [&str; 37] = [
    "Big5",
    "EUC-JP",
    "EUC-KR",
    "GB18030",
    "GB2312",
    "GBK",
    "IBM866",
    "ISO-2022-JP",
    "ISO-8859-1",
    "ISO-8859-13",
    "ISO-8859-15",
    "ISO-8859-16",
    "ISO-8859-2",
    "ISO-8859-3",
    "ISO-8859-4",
    "ISO-8859-5",
    "ISO-8859-6",
    "ISO-8859-7",
    "ISO-8859-8",
    "KOI8-R",
    "KOI8-U",
    "Shift_JIS",
    "US-ASCII",
    "UTF-16",
    "UTF-16BE",
    "UTF-16LE",
    "UTF-8",
    "windows-1250",
    "windows-1251",
    "windows-1252",
    "windows-1253",
    "windows-1254",
    "windows-1255",
    "windows-1256",
    "windows-1257",
    "windows-1258",
    "x-UTF-16LE-BOM",
];

pub fn message_editor(ctx: &Arc<SuiteContext>, window: &mut Window, cx: &mut App) -> Entity<SettingsPage> {
    cx.new(|cx| {
        let s = ctx.settings().clone();
        let mut p = SettingsPage::new("settings-message-editor");
        let (requests, reset_requests) = views_table(&s, "editor.request.", &Names::REQUEST_VIEWS, cx);
        let (responses, reset_responses) = views_table(&s, "editor.response.", &Names::RESPONSE_VIEWS, cx);
        p.block(
            "Message editor request views",
            Kind::User,
            Some("Use these settings to adjust which views are available from the toolbar above each request and in which order they appear."),
            Some(reset_requests),
            vec![Part::element(requests)],
        );
        p.block(
            "Message editor response views",
            Kind::User,
            Some("Use these settings to adjust which views are available from the toolbar above each response and in which order they appear."),
            Some(reset_responses),
            vec![Part::element(responses)],
        );

        let font = Rc::new(RefCell::new(SharedString::from(s.get("editor.font", &format!("Monospaced {}pt", font_size())))));
        let (fs, ffont) = (s.clone(), font.clone());
        let font_row = Part::with(move |_, cx| {
            let p = palette();
            let (s, font) = (fs.clone(), ffont.clone());
            let shown = div()
                .id("editor-font")
                .flex()
                .items_center()
                .justify_center()
                .h(px(ui::tall(22.)))
                .border_1()
                .border_color(p.field_border)
                .rounded(px(3.))
                .bg(p.field_bg)
                .whitespace_nowrap()
                .overflow_hidden()
                .child(ui::text(ffont.borrow().clone()));
            let change = ui::button("editor-font-change", "Change font ...").on_click(move |_, window, cx| change_font(&s, &font, window, cx));
            sp::line(
                22.0,
                vec![
                    sections::caption("Font:").into_any_element(),
                    sp::strut(5.0),
                    ui::sized(shown, 314.0, Growth::Field, cx).into_any_element(),
                    sp::strut(5.0),
                    change.into_any_element(),
                ],
            )
        });
        let mut parts = vec![font_row, Part::Gap(10.0)];
        for (key, def, text) in [
            ("editor.display.highlightRequest", true, "Highlight request syntax"),
            ("editor.display.highlightResponse", true, "Highlight response syntax"),
            ("editor.display.prettyByDefault", true, "Pretty print by default"),
            ("editor.display.hideDecodedOnHover", false, "Hide decoded text on hover"),
        ] {
            parts.push(Part::toggle(sp::check(&s, key, def, text, cx)));
        }
        let rs = s.clone();
        p.block(
            "HTTP message display",
            Kind::User,
            Some("Use these settings to control how HTTP messages are displayed."),
            Some(Rc::new(move |_, _| clear_prefix(&rs, "editor.display."))),
            parts,
        );

        let cs = sp::radios(
            &s,
            "editor.charset",
            "auto",
            &["auto", "platform", "raw", "specific"],
            &["Recognize automatically based on message headers", "Use the platform default (UTF-8)", "Display as raw bytes", "Use a specific character set:"],
        );
        let charset = sp::combo(&s, "editor.charset.name", &CHARSETS, "UTF-8", window, cx);
        let mut parts: Vec<Part> = cs.parts().into_iter().take(3).collect();
        let c3 = cs.clone();
        parts.push(Part::with(move |_, _| ui::row([c3.radio(3).into_any_element(), charset.element().into_any_element()])));
        let rs = s.clone();
        p.block(
            "Character sets",
            Kind::User,
            Some("The character set used to display message bodies."),
            Some(Rc::new(move |_, _| {
                rs.set("editor.charset", "auto");
                rs.set("editor.charset.name", "UTF-8");
            })),
            parts,
        );

        let rs = s.clone();
        p.block(
            "HTML rendering",
            Kind::User,
            Some("Controls whether the Render view may fetch images, stylesheets and scripts referenced by a page."),
            Some(Rc::new(move |_, _| rs.set_bool("render.allowHttp", false))),
            vec![Part::toggle(sp::check(&s, "render.allowHttp", false, "Make additional HTTP requests if required to render the page", cx))],
        );

        let search = [
            sp::check(&s, "editor.search.caseSensitive", false, "Case sensitive", cx),
            sp::check(&s, "editor.search.regex", false, "Regex", cx),
            sp::check(&s, "editor.search.autoScroll", false, "Auto-scroll to match when text changes", cx),
        ];
        let rs = s.clone();
        p.block(
            "HTTP message search",
            Kind::User,
            Some("Default options for the search bar at the bottom of each message editor."),
            Some(Rc::new(move |_, _| clear_prefix(&rs, "editor.search."))),
            vec![Part::with(move |_, _| ui::row(search.iter().map(|c| c.clone().into_any_element())))],
        );

        for (title, description, key, list, defaults) in [
            (
                "Hide request headers",
                "Headers that the Pretty view collapses by default, so that the relevant part of a request is immediately visible.",
                "editor.hideRequestHeaders",
                "editor.hideRequestHeaders.list",
                &Names::HIDDEN_REQUEST_HEADERS[..],
            ),
            (
                "Hide response headers",
                "Headers that the Pretty view collapses by default in responses.",
                "editor.hideResponseHeaders",
                "editor.hideResponseHeaders.list",
                &Names::HIDDEN_RESPONSE_HEADERS[..],
            ),
        ] {
            let list_box = cx.new(|cx| HostList::new(&s, list, defaults, "Enter a new header", 120.0, window, cx));
            let rs = s.clone();
            p.block(
                title,
                Kind::User,
                Some(description),
                Some(Rc::new(move |_, _| {
                    rs.set_bool(key, false);
                    rs.set(list, "");
                })),
                vec![
                    Part::toggle(sp::check(&s, key, false, "Hide the following headers by default:", cx)),
                    Part::with(move |_, _| div().w(px(ui::button_block(1).0 + 5.0 + 420.0)).child(list_box.clone())),
                ],
            );
        }
        p
    })
}

/// The size starts at the interface font size, not the stored one.
fn change_font(s: &Arc<Settings>, font: &Rc<RefCell<SharedString>>, window: &mut Window, cx: &mut App) {
    let mut families = cx.text_system().all_font_names();
    families.sort();
    families.dedup();
    let stored = s.get("editor.font", &format!("Monospaced {}pt", font_size()));
    let family = stored
        .rsplit_once(' ')
        .filter(|(_, size)| size.strip_suffix("pt").is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit())))
        .map_or(stored.as_str(), |(f, _)| f);
    let at = families.iter().position(|f| f == family).unwrap_or(0);
    let fam = cx.new(|cx| ui::combo_state(families.clone(), (!families.is_empty()).then_some(at), window, cx));
    let size = cx.new(|cx| ui::field_state(&font_size().to_string(), window, cx));
    let width = ui::text_width("Family:", ui::font_size(), false, cx).ceil() + 5.0 + ui::columns_width(ui::FIELD_COLUMNS, cx) + 20.0 + DIALOG_INSETS;
    let body = (fam.clone(), size.clone());
    let (s, font) = (s.clone(), font.clone());
    OptionDialog::new("Message editor font").width(width).buttons(&["OK", "Cancel"]).show(
        window,
        cx,
        move |_, cx| {
            let (fam, size) = &body;
            div()
                .p(px(10.))
                .child(ui::form(vec![FormRow::new("Family:", ui::combo(fam)), FormRow::natural("Size:", ui::short_field(size, cx).id("editor-font-size"))], cx))
                .into_any_element()
        },
        move |answer, _, cx| {
            if answer != Some(0) {
                return;
            }
            let Some(family) = fam.read(cx).selected_value().cloned() else { return };
            let n = spun(&size.read(cx).value(), font_size(), 6, 40);
            let v = format!("{family} {n}pt");
            s.set("editor.font", &v);
            *font.borrow_mut() = v.into();
            cx.refresh_windows();
        },
    );
}

const FACTORS: [&str; 7] = ["1.0", "1.25", "1.5", "1.75", "2.0", "2.5", "3.0"];

pub fn display(ctx: &Arc<SuiteContext>, window: &mut Window, cx: &mut App) -> Entity<SettingsPage> {
    cx.new(|cx| {
        let s = ctx.settings().clone();
        let mut p = SettingsPage::new("settings-display");
        // Unset, the size follows the desktop.
        let size = sp::combo(&s, "ui.fontSize", &["10", "11", "12", "13", "14", "15", "16", "18", "20"], &font_size().to_string(), window, cx);
        let chooser = cx.new(|cx| ThemeRow::new(window, cx));
        let theme_row = Part::with(move |_, _| {
            let label = sections::caption("Theme:").min_w(px(54.)).h(px(18.)).flex().items_center();
            div().pt(px(5.)).h(px(25.)).child(sp::line(22.0, vec![label.into_any_element(), sp::strut(2.0), chooser.clone().into_any_element()]))
        });
        let rs = s.clone();
        p.block(
            "Appearance",
            Kind::User,
            Some("Use these settings to control the appearance of the user interface. Changing the theme applies it to every panel."),
            Some(Rc::new(move |_, _| rs.remove("ui.fontSize"))),
            vec![
                Part::with(move |_, cx| {
                    sp::line(
                        22.0,
                        vec![sections::caption("Font size:").into_any_element(), sp::strut(5.0), ui::sized(size.element(), 72.0, Growth::Chooser, cx).into_any_element()],
                    )
                }),
                theme_row,
            ],
        );

        // "Configure" means a scale chosen by hand; left alone, the system's own setting applies.
        let scaling = Rc::new(Scaling { configure: Cell::new(UiScale::has_saved()), system_dpi: Cell::new(false) });
        let desired = format!("{:?}", UiScale::desired());
        let factor = cx.new(|cx| ui::combo_state(FACTORS, Some(FACTORS.iter().position(|f| *f == desired).unwrap_or(0)), window, cx));
        let (fctx, fsc) = (ctx.clone(), scaling.clone());
        cx.subscribe_in(&factor, window, move |_, combo, e: &SelectEvent<Vec<ComboItem>>, window, cx| {
            if let SelectEvent::Confirm(Some(v)) = e {
                change_scale(&fctx, &fsc, combo, v, window, cx);
            }
        })
        .detach();
        let (c1, c2, c3) = (scaling.clone(), scaling.clone(), scaling.clone());
        let (about, label) = scaling_words(Os::WINDOWS);
        p.restore_mark().block(
            "Scaling",
            Kind::User,
            Some(about),
            Some(Rc::new(|_, _| UiScale::clear_saved())),
            vec![
                Part::Toggle(build(move |_, _| {
                    let sc = c1.clone();
                    ui::check("display-configure-scaling", "Configure scaling settings", c1.configure.get()).on_change(move |on, window, _| {
                        // Ticked, it starts from the system's setting; unticked, nothing is chosen
                        // by hand any more.
                        sc.configure.set(on);
                        sc.system_dpi.set(on);
                        UiScale::clear_saved();
                        window.refresh();
                    })
                })),
                Part::with(move |_, _| {
                    let sc = c2.clone();
                    let check = ui::check("display-system-dpi", "Use system DPI settings", c2.system_dpi.get()).disabled(!c2.configure.get()).on_change(move |on, window, _| {
                        sc.system_dpi.set(on);
                        if on {
                            UiScale::clear_saved();
                        }
                        window.refresh();
                    });
                    div().pt(px(4.)).pl(px(32.)).child(check)
                }),
                Part::with(move |_, cx| {
                    let manual = c3.manual();
                    let label = sections::caption(label).when(!manual, |l| l.text_color(palette().disabled_text));
                    let combo = ui::sized(ui::combo(&factor).disabled(!manual), 72.0, Growth::Chooser, cx);
                    div().pt(px(4.)).pl(px(30.)).child(sp::line(22.0, vec![label.into_any_element(), sp::strut(5.0), combo.into_any_element()]))
                }),
            ],
        );

        let merge = !Os::MAC;
        let rs = s.clone();
        p.block(
            "Title bar appearance",
            Kind::User,
            Some(
                "Choose whether the top-level menu is merged with your system's title bar. Disable this to use your operating system's window styling. \
                 Restart for any changes to take effect.",
            ),
            Some(Rc::new(move |_, _| rs.set_bool("ui.mergeTitleBar", merge))),
            vec![Part::toggle(sp::check(&s, "ui.mergeTitleBar", merge, "Merge top-level menu with system title bar", cx))],
        );

        let zebra = sp::radios(&s, "ui.zebra", "on", &["on", "off"], &["Zebra stripe", "No zebra stripe"]);
        let rs = s.clone();
        p.block(
            "Table appearance",
            Kind::User,
            Some("Use this setting to control the interface and behaviour of your tables."),
            Some(Rc::new(move |_, cx| {
                rs.set("ui.zebra", "on");
                let _ = theme::reload(cx);
            })),
            vec![Part::with(move |_, _| table_previews(&zebra))],
        );

        let actions = cx.new(|_| TitleActions::new(&s));
        let rs = s.clone();
        p.block(
            "Title bar actions",
            Kind::User,
            Some("Choose the actions shown as icons in the title bar, and the order in which they appear. The settings cog is always shown at the end."),
            Some(Rc::new(move |_, cx| {
                rs.set("ui.titleActions", "");
                cx.refresh_windows();
            })),
            vec![Part::text("Use the arrows to reorder. Click the X to remove."), Part::element(actions)],
        );
        p
    })
}

struct ThemeRow {
    combo: Entity<ui::ComboState>,
    _sub: Subscription,
}

impl ThemeRow {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut listed = Themes::list();
        // Yours, then the presets, then those that cannot be used: choosing one of those says why.
        listed.sort_by_key(|t| (t.problem.is_some(), t.preset));
        let mut names: Vec<String> = listed.into_iter().map(|t| t.name).collect();
        let mut at = (!names.is_empty()).then_some(0);
        if let ThemeChoice::Custom(n) = theme::choice() {
            at = names.iter().position(|t| *t == n).or_else(|| {
                // Chosen but not usable: listed by its name rather than as some other theme.
                names.push(n);
                Some(names.len() - 1)
            });
        }
        let combo = cx.new(|cx| ui::combo_state(names, at, window, cx));
        let _sub = cx.subscribe_in(&combo, window, |this, _, e: &SelectEvent<Vec<ComboItem>>, window, cx| {
            if let SelectEvent::Confirm(Some(name)) = e {
                this.choose(ThemeChoice::Custom(name.to_string()), window, cx);
            }
        });
        ThemeRow { combo, _sub }
    }

    fn choose(&mut self, choice: ThemeChoice, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(why) = theme::choose(&choice, cx) {
            ui::message_dialog(window, cx, DialogKind::Warning, "Theme", why);
        }
        cx.notify();
    }
}

impl Render for ThemeRow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let choice = theme::choice();
        let this = cx.entity().downgrade();
        let pick = move |c: Option<ThemeChoice>| {
            let this = this.clone();
            move |_: bool, window: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |v, cx| {
                    let custom = v.combo.read(cx).selected_value().map(|n| ThemeChoice::Custom(n.to_string()));
                    if let Some(c) = c.clone().or(custom) {
                        v.choose(c, window, cx);
                    }
                });
            }
        };
        div()
            .flex()
            .items_center()
            .gap(px(30.))
            .child(ui::radio("theme-light", "Light", choice == ThemeChoice::Light).on_change(pick(Some(ThemeChoice::Light))))
            .child(ui::radio("theme-dark", "Dark", choice == ThemeChoice::Dark).on_change(pick(Some(ThemeChoice::Dark))))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .child(ui::radio("theme-custom", "Custom", matches!(choice, ThemeChoice::Custom(_))).on_change(pick(None)))
                    .child(ui::sized(ui::combo(&self.combo), 160.0, Growth::Chooser, cx)),
            )
    }
}

struct Scaling {
    configure: Cell<bool>,
    system_dpi: Cell<bool>,
}

impl Scaling {
    /// The factor is chosen by hand only with configure on and the system's DPI off.
    fn manual(&self) -> bool {
        self.configure.get() && !self.system_dpi.get()
    }
}

/// Windows scales the whole interface to each display itself, so the scale here only enlarges text.
fn scaling_words(windows: bool) -> (&'static str, &'static str) {
    if windows {
        ("Windows scales the interface to each display. Use these settings to enlarge the text further. Changing the text scale restarts the application.", "Text scale:")
    } else {
        ("Use these settings to control the appearance on high-resolution displays. Changing the scale factor restarts the application.", "Scale factor:")
    }
}

fn change_scale(ctx: &Arc<SuiteContext>, sc: &Scaling, combo: &Entity<ui::ComboState>, v: &SharedString, window: &mut Window, cx: &mut App) {
    if !sc.manual() {
        return;
    }
    let Ok(want) = v.parse::<f64>() else { return };
    let now = UiScale::desired();
    if (want - now).abs() < 0.001 && UiScale::has_saved() {
        return;
    }
    let (actx, back) = (ctx.clone(), combo.clone());
    // Putting the old factor back sends no event here, so it needs no guard against itself.
    restart::ask(
        window,
        cx,
        ctx,
        "the new scale",
        move |_, _| crate::app::restart(&actx, want),
        move |window, cx| {
            let at = FACTORS.iter().position(|f| *f == format!("{now:?}")).unwrap_or(0);
            back.update(cx, |c, cx| c.set_selected_index(Some(IndexPath::new(at)), window, cx));
        },
    );
}

fn choose_zebra(zebra: &BoundRadios, i: usize, window: &mut Window, cx: &mut App) {
    zebra.select(i);
    // Shows the theme again, which reads the stripe afresh (an error is logged there).
    let _ = theme::reload(cx);
    window.refresh();
}

fn table_previews(zebra: &BoundRadios) -> Div {
    let g = ui::font_growth() as f32;
    let k = 1.0 + g / 16.0;
    let (tw, th) = ((162.0 * k).round(), (89.0 * k).round());
    let second = 2.0 + tw + 67.0;
    let radio = |i: usize, x: f32| {
        let z = zebra.clone();
        div()
            .absolute()
            .left(px(x))
            .top(px(th + 16.0))
            .w(px(200.))
            .h(px(ui::tall(18.)))
            .flex()
            .items_center()
            .child(zebra.radio(i).on_change(move |_, window, cx| choose_zebra(&z, i, window, cx)))
    };
    div()
        .relative()
        .flex_none()
        .w(px((432.0 * k).round()))
        .h(px(th + 35.0 + g))
        .child(table_preview(zebra, 0, true, 2.0, tw, th, k))
        .child(table_preview(zebra, 1, false, second, tw, th, k))
        .child(radio(0, 2.0))
        .child(radio(1, second))
}

fn table_preview(zebra: &BoundRadios, i: usize, striped: bool, x: f32, w: f32, h: f32, k: f32) -> Stateful<Div> {
    let p = palette();
    let on = zebra.selected() == Some(i);
    let z = zebra.clone();
    let rows = (0..3).map(move |r| {
        let y = (12.0 + 26.0 * r as f32) * k;
        let fill = if theme::is_dark() { p.bg } else { theme::hex(0xFAFAFA) };
        div()
            .absolute()
            .left(px(13.0 * k))
            .top(px(y))
            .w(px(w))
            .h(px(26.0 * k))
            .flex()
            .items_center()
            .pl(px(10.0 * k))
            .when(striped && r == 1, |d| d.bg(fill))
            .text_size(px(13.0 * k))
            .text_color(p.text)
            .child(ui::text("Data"))
    });
    div()
        .id(("table-preview", i))
        .absolute()
        .left(px(x))
        .top(px(2.))
        .w(px(w))
        .h(px(h))
        .rounded(px(4.0 * k))
        .overflow_hidden()
        .bg(p.control_tint)
        .cursor_pointer()
        .child(div().absolute().left(px(13.0 * k)).top(px(12.0 * k)).size_full().bg(p.content))
        .children(rows)
        .child(div().absolute().inset_0().rounded(px(4.0 * k)).when(on, |d| d.border_2().border_color(p.control)).when(!on, |d| d.border_1().border_color(p.border)))
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            if z.selected() != Some(i) {
                choose_zebra(&z, i, window, cx);
            }
        })
}

pub struct TitleActions {
    settings: Arc<Settings>,
    order: Vec<String>,
}

impl TitleActions {
    pub const ALL: [&'static str; 3] = ["Open browser", "Open command palette", "Open search window"];

    pub fn new(settings: &Arc<Settings>) -> Self {
        let cur = settings.get("ui.titleActions", "");
        let order = if cur.is_empty() { Self::ALL[..2].iter().map(|a| a.to_string()).collect() } else { cur.split('|').map(str::to_string).collect() };
        TitleActions { settings: settings.clone(), order }
    }

    // Removing every action stores "", which brings the defaults back next time.
    fn save(&self, cx: &mut Context<Self>) {
        self.settings.set("ui.titleActions", &self.order.join("|"));
        // The main window shows the actions.
        cx.refresh_windows();
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let missing: Vec<&str> = Self::ALL.iter().copied().filter(|a| !self.order.iter().any(|o| o == a)).collect();
        if missing.is_empty() {
            return;
        }
        let pick = cx.new(|cx| ui::combo_state(missing.clone(), Some(0), window, cx));
        let shown = pick.clone();
        let me = cx.entity().downgrade();
        let width = ui::text_width("Action:", ui::font_size(), false, cx).ceil() + 5.0 + ui::columns_width(ui::FIELD_COLUMNS, cx) + DIALOG_INSETS;
        OptionDialog::new("Add title bar action").width(width).buttons(&["OK", "Cancel"]).show(
            window,
            cx,
            move |_, _| div().flex().flex_col().gap(px(6.)).child(ui::text("Action:")).child(ui::combo(&shown)).into_any_element(),
            move |answer, _, cx| {
                if answer != Some(0) {
                    return;
                }
                let Some(v) = pick.read(cx).selected_value().cloned() else { return };
                let _ = me.update(cx, |this, cx| {
                    this.order.push(v.to_string());
                    this.save(cx);
                });
            },
        );
    }
}

impl Render for TitleActions {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette();
        let n = self.order.len();
        let add = glyphs::IconButton::new("title-action-add", glyphs::plus(16.0, p.icon))
            .tip("Add an action")
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.add(window, cx)));
        let rows = self.order.iter().enumerate().map(|(i, name)| {
            let icon: Glyph = match name.as_str() {
                "Open command palette" => glyphs::chevron(16.0, p.icon, 0, 0.0),
                "Open browser" => tool_icons::browser(),
                _ => glyphs::search(16.0, p.icon),
            };
            let button = |which: usize, glyph: Glyph, tip: &str| glyphs::IconButton::new(("title-action", i * 3 + which), glyph).tip(tip.to_string());
            div()
                .id(("title-action-row", i))
                .flex()
                .items_center()
                .gap(px(8.))
                .w_full()
                .max_w(px(420.))
                .max_h(px(32.))
                .pt(px(4.))
                .pb(px(4.))
                .pl(px(8.))
                .pr(px(8.))
                .mb(px(4.))
                .bg(p.surface)
                .child(div().flex().flex_1().items_center().gap(px(4.)).plain_font().text_color(p.text).child(icon).child(ui::text(name.clone())))
                .child(
                    div()
                        .flex()
                        .gap(px(2.))
                        .child(button(0, glyphs::arrow(14.0, p.icon, 2), "Move up").on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if i > 0 {
                                this.order.swap(i - 1, i);
                                this.save(cx);
                            }
                        })))
                        .child(button(1, glyphs::arrow(14.0, p.icon, 1), "Move down").on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if i + 1 < n {
                                this.order.swap(i, i + 1);
                                this.save(cx);
                            }
                        })))
                        .child(button(2, glyphs::cross(14.0, p.icon), "Remove").on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.order.remove(i);
                            this.save(cx);
                        }))),
                )
        });
        div().flex().flex_col().w_full().gap(px(4.)).child(div().flex().justify_end().w_full().child(add)).child(div().flex().flex_col().w_full().children(rows))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn on_windows_the_scale_is_worded_as_text_size() {
        let (about, label) = super::scaling_words(true);
        assert_eq!(label, "Text scale:");
        assert!(about.contains("enlarge the text") && !about.contains("scale factor"), "{about}");
        assert_eq!(super::scaling_words(false).1, "Scale factor:");
    }
}
