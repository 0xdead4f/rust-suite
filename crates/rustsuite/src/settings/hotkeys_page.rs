//! Settings > User interface > Hotkeys.

use std::sync::Arc;

use gpui_kit::component::input::InputEvent;
use gpui_kit::component::table::{Column, DataTable, TableDelegate, TableEvent, TableState};
use gpui_kit::*;
use rustsuite_core::core::{Settings, SuiteContext};
use rustsuite_core::ui::{Hotkeys, HotkeysAction, KeyPress};
use rustsuite_ui::glyphs::{self, Cap, Glyph, Join};
use rustsuite_ui::options_page::Part;
use rustsuite_ui::settings::settings_page::{Kind, SettingsPage, clear_prefix};
use rustsuite_ui::theme::{flat_table, palette};
use rustsuite_ui::ui::{self, Growth, OptionDialog, UiFont as _};

/// In proportion, at 13px.
const WIDTHS: [f32; 3] = [490.0, 248.0, 255.0];

pub struct HotkeysModel {
    settings: Arc<Settings>,
    shown: Vec<&'static HotkeysAction>,
    selected: Option<usize>,
    columns: Vec<Column>,
}

impl HotkeysModel {
    fn new(settings: &Arc<Settings>, width: f32) -> Self {
        let inner = width - 2.0;
        let total: f32 = WIDTHS.iter().sum();
        let columns = [("action", "Action"), ("category", "Category"), ("hotkey", "Hotkey")]
            .iter()
            .zip(WIDTHS)
            .enumerate()
            .map(|(i, ((key, name), w))| flat_table::column(*key, name, i == 0).width(px(inner * w / total)))
            .collect();
        HotkeysModel { settings: settings.clone(), shown: Hotkeys::ACTIONS.iter().collect(), selected: None, columns }
    }

    /// Matches the name, the category and the current hotkey, ignoring case.
    pub fn filter(&mut self, q: &str) {
        let n = q.trim().to_lowercase();
        let s = &self.settings;
        self.shown = Hotkeys::ACTIONS
            .iter()
            .filter(|a| n.is_empty() || a.name.to_lowercase().contains(&n) || a.category.to_lowercase().contains(&n) || Hotkeys::binding(Some(s), a).to_lowercase().contains(&n))
            .collect();
    }
}

impl flat_table::Selects for HotkeysModel {
    fn set_selected(&mut self, row: Option<usize>) {
        self.selected = row;
    }
}

impl TableDelegate for HotkeysModel {
    fn columns_count(&self, _: &App) -> usize {
        3
    }

    fn rows_count(&self, _: &App) -> usize {
        self.shown.len()
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        self.columns[col_ix].clone()
    }

    fn render_th(&mut self, col_ix: usize, _: &mut Window, _: &mut Context<TableState<Self>>) -> impl IntoElement {
        flat_table::th(("th", col_ix), self.columns[col_ix].name.clone(), None)
    }

    fn render_tr(&mut self, row_ix: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> Stateful<Div> {
        flat_table::tr(("hotkey-row", row_ix), row_ix, (self.selected == Some(row_ix)).then(ui::selection), cx)
    }

    fn render_td(&mut self, row_ix: usize, col_ix: usize, _: &mut Window, _: &mut Context<TableState<Self>>) -> impl IntoElement {
        let a = self.shown[row_ix];
        let cell = div().flex().items_center().plain_font().whitespace_nowrap().overflow_hidden().text_color(palette().text);
        match col_ix {
            0 => cell.gap(px(8.)).pl(px(8.)).child(mark(a.icon)).child(ui::text(a.name)),
            1 => cell.child(ui::text(a.category)),
            _ => cell.child(ui::text(Hotkeys::binding(Some(&self.settings), a))),
        }
    }
}

fn changed(table: &Entity<TableState<HotkeysModel>>, cx: &mut App) {
    table.update(cx, |t, cx| {
        t.delegate_mut().selected = None;
        t.clear_selection(cx);
        t.refresh(cx);
        cx.notify();
    });
}

pub fn hotkeys(ctx: &Arc<SuiteContext>, window: &mut Window, cx: &mut App) -> Entity<SettingsPage> {
    cx.new(|cx| {
        let s = ctx.settings().clone();
        let mut p = SettingsPage::new("settings-hotkeys");
        let g = ui::font_growth() as f32;
        // The table spans the page: 815 by 475 at the smallest font.
        let (w, h) = (815.0 + 89.0 * g, 475.0 + 27.0 * g);
        let table = cx.new(|cx| TableState::new(HotkeysModel::new(&s, w), window, cx));
        flat_table::follow_selection(&table, cx);
        let es = s.clone();
        cx.subscribe_in(&table, window, move |_, table, e: &TableEvent, window, cx| {
            if let TableEvent::DoubleClickedRow(ix) = e
                && let Some(&a) = table.read(cx).delegate().shown.get(*ix)
            {
                edit(&es, a, table, window, cx);
            }
        })
        .detach();
        let search = cx.new(|cx| ui::search_state(window, cx));
        let filtered = table.clone();
        cx.subscribe(&search, move |_, st, e: &InputEvent, cx| {
            if let InputEvent::Change = e {
                let q = st.read(cx).value().to_string();
                filtered.update(cx, |t, _| t.delegate_mut().filter(&q));
                changed(&filtered, cx);
            }
        })
        .detach();
        let (rs, rt) = (s.clone(), table.clone());
        let (ks, kt) = (s.clone(), table.clone());
        p.block(
            "Hotkeys",
            Kind::User,
            Some("Use these settings to configure hotkeys for common actions."),
            Some(std::rc::Rc::new(move |_, cx| {
                clear_prefix(&rs, "hotkey.");
                changed(&rt, cx);
            })),
            vec![
                Part::Text(
                    "Select an action and double-click it to change its hotkey. All hotkeys must use the Control key (or the Command key on a Mac), \
                     and may also use modifiers such as Shift."
                        .into(),
                    1.0,
                ),
                Part::Gap(6.0),
                Part::with(move |_, cx| ui::sized(ui::search_field(&search).id("hotkeys-search"), 233.0, Growth::Field, cx)),
                Part::Gap(10.0),
                Part::with(move |_, _| {
                    let (s, t) = (ks.clone(), kt.clone());
                    div()
                        .id("hotkeys-table")
                        .test_support()
                        .w(px(w))
                        .h(px(h))
                        .on_key_down(move |e: &KeyDownEvent, window, cx| {
                            if e.keystroke.key == "enter" && !e.keystroke.modifiers.modified() {
                                let picked = t.read(cx).delegate().selected.and_then(|r| t.read(cx).delegate().shown.get(r).copied());
                                if let Some(a) = picked {
                                    cx.stop_propagation();
                                    edit(&s, a, &t, window, cx);
                                }
                            }
                        })
                        .child(ui::table_box(flat_table::style(DataTable::new(&kt))))
                }),
            ],
        );
        p
    })
}

/// One key, one action: whichever had `chosen` before gives it up (an empty stored value unbinds an
/// action, overriding its default). The default itself is stored as no setting.
pub fn store_hotkey(s: &Settings, a: &HotkeysAction, chosen: &str) {
    let chosen = chosen.trim();
    if !chosen.is_empty() {
        for other in Hotkeys::ACTIONS {
            if other != a && chosen.eq_ignore_ascii_case(&Hotkeys::binding(Some(s), other)) {
                s.set(&Hotkeys::key(other), "");
            }
        }
    }
    if chosen == a.def {
        s.remove(&Hotkeys::key(a));
    } else {
        s.set(&Hotkeys::key(a), chosen);
    }
}

pub struct HotkeyCapture {
    settings: Arc<Settings>,
    action: &'static HotkeysAction,
    focus: FocusHandle,
    text: String,
    problem: String,
}

impl HotkeyCapture {
    pub fn new(settings: &Arc<Settings>, action: &'static HotkeysAction, cx: &mut Context<Self>) -> Self {
        HotkeyCapture { settings: settings.clone(), action, focus: cx.focus_handle(), text: Hotkeys::binding(Some(settings), action), problem: " ".into() }
    }

    pub fn press(&mut self, e: &KeyPress) {
        match Hotkeys::text(e) {
            None => self.problem = "A hotkey must use the Control key.".into(),
            Some(pressed) => {
                let other = Hotkeys::bound(Some(&self.settings), &pressed);
                self.problem = match other {
                    Some(o) if o != self.action => format!("Already assigned to \"{}\", which will be unassigned.", o.name),
                    _ => " ".into(),
                };
                self.text = pressed;
            }
        }
    }

    fn set(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.text = text.to_string();
        self.problem = " ".into();
        window.focus(&self.focus, cx);
        cx.notify();
    }
}

impl Render for HotkeyCapture {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette();
        let focused = self.focus.is_focused(window);
        let field = div()
            .id("hotkey-capture")
            .test_support()
            .track_focus(&self.focus)
            .flex()
            .items_center()
            .w(px(ui::columns_width(18, cx)))
            .h(px(ui::tall(22.)))
            .px(px(5.))
            .border_1()
            .border_color(if focused { p.control } else { p.field_border })
            .rounded(px(3.))
            .bg(p.field_bg)
            .plain_font()
            .text_color(p.text)
            .whitespace_nowrap()
            .overflow_hidden()
            .child(ui::text(self.text.clone()))
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                let k = e.keystroke.key.as_str();
                // Tab, Enter and Escape are the dialog's.
                if matches!(k, "tab" | "enter" | "escape") {
                    return;
                }
                let Some(press) = ui::key_press(&e.keystroke) else { return };
                cx.stop_propagation();
                this.press(&press);
                cx.notify();
            }));
        let def = self.action.def;
        div()
            .flex()
            .flex_col()
            .gap(px(5.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .child(field)
                    .child(ui::button("hotkey-reset", "Reset to default").on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.set(def, window, cx))))
                    .child(ui::button("hotkey-clear", "Clear").on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.set("", window, cx)))),
            )
            .child(div().id("hotkey-problem").plain_font().text_color(p.accent).child(ui::text(self.problem.clone())))
    }
}

fn edit(s: &Arc<Settings>, a: &'static HotkeysAction, table: &Entity<TableState<HotkeysModel>>, window: &mut Window, cx: &mut App) {
    let capture = cx.new(|cx| HotkeyCapture::new(s, a, cx));
    let focus = capture.read(cx).focus.clone();
    let shown = capture.clone();
    let question: SharedString = format!("Press the new hotkey for \"{}\":", a.name).into();
    let width = ui::columns_width(18, cx) + ui::text_width("Reset to default", ui::font_size(), true, cx) + ui::text_width("Clear", ui::font_size(), true, cx) + 80.0 + 32.0;
    let width = width.max(ui::text_width(&question, ui::font_size(), false, cx) + 52.0);
    let (s, table) = (s.clone(), table.clone());
    OptionDialog::new("Edit hotkey").width(width).buttons(&["OK", "Cancel"]).show(
        window,
        cx,
        move |_, _| div().flex().flex_col().gap(px(5.)).p(px(10.)).child(ui::label(&question)).child(shown.clone()).into_any_element(),
        move |answer, _, cx| {
            if answer == Some(0) {
                let chosen = capture.read(cx).text.clone();
                store_hotkey(&s, a, &chosen);
                changed(&table, cx);
            }
        },
    );
    window.focus(&focus, cx);
}

fn mark(name: &str) -> Glyph {
    let c = palette().text;
    match name {
        "sparkle" => glyphs::sparkle(14.0, c),
        "send" => glyphs::arrow(14.0, c, 0),
        "plus" => glyphs::plus_ring(14.0, c),
        "copy" => glyphs::copy(14.0, c),
        "trash" => glyphs::trash(14.0, c),
        "minus" | "save" | "sitemap" | "globe" | "note" => drawn(name, c),
        _ => Glyph::blank(14.0, 14.0),
    }
}

fn drawn(name: &str, c: Hsla) -> Glyph {
    let key = format!("hotkey-mark-{name}");
    let name = name.to_string();
    Glyph::new(&key, 14.0, 14.0, c, move |g| {
        g.stroke(1.2, Cap::Round, Join::Round);
        match name.as_str() {
            "minus" => {
                g.ellipse(1.0, 1.0, 11.5, 11.5, false);
                g.line(4.0, 7.0, 10.0, 7.0);
            }
            "save" => {
                g.poly(&[(2.0, 2.0), (9.5, 2.0), (12.0, 4.5), (12.0, 12.0), (2.0, 12.0)], true, false);
                g.round_rect(4.5, 7.5, 5.0, 4.5, 1.0, false);
                g.line(4.5, 2.0, 4.5, 4.5);
                g.line(4.5, 4.5, 8.5, 4.5);
            }
            "sitemap" => {
                g.line(3.0, 2.0, 3.0, 12.0);
                g.line(3.0, 4.5, 9.0, 4.5);
                g.line(3.0, 9.5, 7.0, 9.5);
                g.ellipse(9.0, 3.0, 3.0, 3.0, true);
                g.line(9.0, 9.5, 12.5, 9.5);
                g.line(10.75, 7.75, 10.75, 11.25);
            }
            "globe" => {
                g.ellipse(1.0, 1.0, 12.0, 12.0, false);
                g.ellipse(4.5, 1.0, 5.0, 12.0, false);
                g.line(1.0, 7.0, 13.0, 7.0);
            }
            _ => {
                g.poly(&[(2.5, 1.5), (8.5, 1.5), (11.5, 4.5), (11.5, 12.5), (2.5, 12.5)], true, false);
                g.line(5.0, 6.5, 9.0, 6.5);
                g.line(5.0, 9.5, 9.0, 9.5);
            }
        }
    })
}
