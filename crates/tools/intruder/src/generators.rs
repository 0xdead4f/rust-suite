//! The configuration panels of the payload generators.

use std::any::Any;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};

use gpui_kit::component::IndexPath;
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::select::SelectEvent;
use gpui_kit::component::table::{Column, TableDelegate, TableState};
use gpui_kit::component::{Icon, IconName, Sizable as _};
use gpui_kit::*;
use parking_lot::Mutex;
use rustsuite_core::intruder as model;
use rustsuite_core::ui::{io_message, read_all_lines};
use rustsuite_ui::file_chooser::FileChooser;
use rustsuite_ui::theme::{self, flat_table, palette};
use rustsuite_ui::ui::{self, ComboItem, ComboState, DialogKind, FormRow, UiFont as _};

use crate::Changed;
use crate::util::{self, Fit, Fitted, Lines, Selects};

/// A generator's place in its payload set.
#[derive(Clone)]
pub(crate) struct Slot {
    pub set: Arc<Mutex<model::PayloadSet>>,
    pub index: usize,
}

impl Slot {
    fn with<G: 'static, R>(&self, f: impl FnOnce(&mut G) -> R) -> R {
        let mut set = self.set.lock();
        let generator: &mut dyn Any = set.generator_mut(self.index);
        f(generator.downcast_mut().expect("the generator kept at this slot"))
    }
}

fn field(text: &str, window: &mut Window, cx: &mut App) -> Entity<InputState> {
    cx.new(|cx| ui::field_state(text, window, cx))
}

fn bind<V: EventEmitter<Changed>, G: 'static>(field: &Entity<InputState>, slot: &Slot, set: fn(&mut G, String), cx: &mut Context<V>) {
    let slot = slot.clone();
    cx.subscribe(field, move |_, f, e: &InputEvent, cx| {
        if matches!(e, InputEvent::Change) {
            let text = f.read(cx).value().to_string();
            slot.with(|g: &mut G| set(g, text));
            cx.emit(Changed);
        }
    })
    .detach();
}

/// Leaves a field that already shows `text` alone, so its caret stays.
fn show(field: &Entity<InputState>, text: &str, window: &mut Window, cx: &mut App) {
    if field.read(cx).value() != text {
        let text = text.to_string();
        field.update(cx, |f, cx| f.set_value(text, window, cx));
    }
}

fn tick<V: EventEmitter<Changed>, G: 'static>(slot: &Slot, cx: &Context<V>, f: impl Fn(&mut G, bool) + 'static) -> impl Fn(bool, &mut Window, &mut App) + 'static {
    let slot = slot.clone();
    let me = cx.entity().downgrade();
    move |on, _, cx| {
        slot.with(|g: &mut G| f(g, on));
        let _ = me.update(cx, |_, cx| {
            cx.emit(Changed);
            cx.notify();
        });
    }
}

type ListsDir = Arc<dyn Fn() -> Option<PathBuf> + Send + Sync>;
static CUSTOM_LISTS: RwLock<Option<ListsDir>> = RwLock::new(None);

/// Where "Add from list..." finds its lists, asked each time the list opens.
pub fn set_custom_lists(f: impl Fn() -> Option<PathBuf> + Send + Sync + 'static) {
    *CUSTOM_LISTS.write().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(f));
}

fn custom_lists_dir() -> Option<PathBuf> {
    let f = CUSTOM_LISTS.read().unwrap_or_else(|e| e.into_inner()).clone();
    f.and_then(|f| f()).filter(|d| d.is_dir())
}

pub struct SimpleListGenerator {
    slot: Slot,
    table: Entity<TableState<Lines>>,
    entry: Entity<InputState>,
}

impl EventEmitter<Changed> for SimpleListGenerator {}

impl SimpleListGenerator {
    pub(crate) fn new(slot: Slot, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let table = cx.new(|cx| TableState::new(Lines::new("item", "item", 300.0, cx), window, cx));
        util::follow_selection(&table, cx);
        let entry = cx.new(|cx| ui::field_state("", window, cx).placeholder("Enter a new item"));
        cx.subscribe_in(&entry, window, |v, _, e: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = e {
                v.add_entry(window, cx);
            }
        })
        .detach();
        let mut v = SimpleListGenerator { slot, table, entry };
        v.load(window, cx);
        v
    }

    pub(crate) fn load(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let rows = self.slot.with(|g: &mut model::SimpleListGenerator| g.items.clone());
        self.table.update(cx, |t, cx| {
            let d = t.delegate_mut();
            d.rows = rows;
            if d.selected.is_some_and(|s| s >= d.rows.len()) {
                d.selected = None;
                t.clear_selection(cx);
            }
            t.refresh(cx);
            cx.notify();
        });
        cx.notify();
    }

    fn edit(&mut self, window: &mut Window, cx: &mut Context<Self>, f: impl FnOnce(&mut model::SimpleListGenerator)) {
        self.slot.with(f);
        self.load(window, cx);
        cx.emit(Changed);
    }

    fn add_all(&mut self, items: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.edit(window, cx, move |g| g.items.extend(items));
    }

    fn add_entry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let t = self.entry.read(cx).value().to_string();
        if t.is_empty() {
            return;
        }
        self.add_all(vec![t], window, cx);
        self.entry.update(cx, |e, cx| e.set_value("", window, cx));
    }

    fn delete_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let sel = self.table.read(cx).delegate().selected;
        self.edit(window, cx, move |g| {
            if let Some(r) = sel.filter(|&r| r < g.items.len()) {
                g.items.remove(r);
            }
        });
        util::select(&self.table, None, cx);
    }

    fn paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
            self.add_all(model::split_lines(&text), window, cx);
        }
    }

    fn load_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        FileChooser::new().show_open_dialog(window, cx, move |path, window, cx| {
            let Some(path) = path else { return };
            let _ = me.update(cx, |_, cx| {
                cx.spawn_in(window, async move |this, cx| {
                    let p = path.clone();
                    let read = cx.background_executor().spawn(async move { model::read_file_lines(&p) }).await;
                    let _ = this.update_in(cx, |v: &mut Self, window, cx| match read {
                        Ok(lines) => v.add_all(lines, window, cx),
                        Err(e) => ui::message_dialog(window, cx, DialogKind::Info, "Message", format!("Could not read file: {}", io_message(&e, &path))),
                    });
                })
                .detach();
            });
        });
    }

    fn add_from_list(&mut self, index: usize, file: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        if index == 0 {
            return;
        }
        match file {
            Some(path) => {
                cx.spawn_in(window, async move |this, cx| {
                    let p = path.clone();
                    let read = cx.background_executor().spawn(async move { read_all_lines(&p) }).await;
                    let _ = this.update_in(cx, |v: &mut Self, window, cx| match read {
                        Ok(lines) => v.add_all(lines, window, cx),
                        Err(msg) => {
                            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                            ui::message_dialog(window, cx, DialogKind::Error, "Add from list", format!("Could not read {name}: {msg}"))
                        }
                    });
                })
                .detach();
            }
            None => self.add_all(model::built_in(index - 1), window, cx),
        }
    }
}

impl Render for SimpleListGenerator {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette();
        let buttons = vec![
            ui::button("list-paste", "Paste").on_click(cx.listener(|v, _: &ClickEvent, window, cx| v.paste(window, cx))),
            ui::button_tip("list-load", "Load...", "Load payloads from a file").on_click(cx.listener(|v, _: &ClickEvent, window, cx| v.load_file(window, cx))),
            ui::button("list-remove", "Remove").on_click(cx.listener(|v, _: &ClickEvent, window, cx| v.delete_selected(window, cx))),
            ui::button("list-clear", "Clear").on_click(cx.listener(|v, _: &ClickEvent, window, cx| v.edit(window, cx, |g| g.items.clear()))),
            ui::button_tip("list-dedupe", "Deduplicate", "Remove duplicate items, keeping the first occurrence of each")
                .on_click(cx.listener(|v, _: &ClickEvent, window, cx| v.edit(window, cx, |g| g.deduplicate()))),
        ];
        let (column, w) = util::button_column(buttons, cx);
        let add = ui::button("list-add", "Add").w(px(w)).on_click(cx.listener(|v, _: &ClickEvent, window, cx| v.add_entry(window, cx)));
        let me = cx.entity().downgrade();
        let from_list = ui::Trigger::new("from-list")
            .w_full()
            .h(px(ui::tall(22.)))
            .pl(px(8.))
            .pr(px(6.))
            .border_1()
            .border_color(p.field_border)
            .rounded(px(theme::RADIUS))
            .bg(p.field_bg)
            .child(div().flex_1().min_w_0().plain_font().text_color(p.text).child(ui::text(model::BUILT_IN_NAMES[0])))
            .child(Icon::new(IconName::ChevronDown).xsmall().text_color(p.icon))
            .dropdown_menu(move |mut m, _, _| {
                let choices: Vec<(String, Option<PathBuf>)> = match custom_lists_dir() {
                    Some(dir) => std::iter::once((model::BUILT_IN_NAMES[0].to_string(), None)).chain(model::custom_lists(&dir).into_iter().map(|(p, n)| (n, Some(p)))).collect(),
                    None => model::BUILT_IN_NAMES.iter().map(|n| (n.to_string(), None)).collect(),
                };
                for (i, (name, file)) in choices.into_iter().enumerate() {
                    let me = me.clone();
                    m = m.item(PopupMenuItem::new(name).on_click(move |_, window, cx| {
                        let file = file.clone();
                        let _ = me.update(cx, |v, cx| v.add_from_list(i, file, window, cx));
                    }));
                }
                m
            });
        div()
            .flex()
            .flex_col()
            .w_full()
            .child(div().flex().w_full().gap(px(5.)).child(column).child(div().flex_1().min_w_0().h(px(150.)).child(util::fitted_table(&self.table, false))))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .pt(px(5.))
                    .pb(px(15.))
                    .child(div().flex().items_center().w_full().gap(px(5.)).child(add).child(div().flex_1().min_w_0().child(ui::field(&self.entry).id("list-entry"))))
                    .child(div().w_full().pt(px(5.)).child(from_list)),
            )
    }
}

pub struct RuntimeFileGenerator {
    slot: Slot,
    path: Entity<InputState>,
    count: String,
}

impl EventEmitter<Changed> for RuntimeFileGenerator {}

impl RuntimeFileGenerator {
    pub(crate) fn new(slot: Slot, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let path = cx.new(|cx| {
            let mut s = ui::field_state("", window, cx);
            s.set_readonly(true, cx);
            s
        });
        let mut v = RuntimeFileGenerator { slot, path, count: "no file selected".into() };
        v.load(window, cx);
        v
    }

    pub(crate) fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let path = self.slot.with(|g: &mut model::RuntimeFileGenerator| g.path.clone());
        show(&self.path, &path.as_ref().map(|p| p.display().to_string()).unwrap_or_default(), window, cx);
        if path.is_some() {
            self.count_lines(window, cx);
        } else {
            self.count = "no file selected".into();
        }
        cx.notify();
    }

    /// Counts a copy off the UI thread and puts it back.
    fn count_lines(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut copy = self.slot.with(|g: &mut model::RuntimeFileGenerator| g.clone());
        cx.spawn_in(window, async move |this, cx| {
            let (copy, label) = cx
                .background_executor()
                .spawn(async move {
                    let label = copy.count_lines();
                    (copy, label)
                })
                .await;
            let _ = this.update(cx, |v: &mut Self, cx| {
                v.slot.with(|g: &mut model::RuntimeFileGenerator| {
                    if g.path == copy.path {
                        *g = copy;
                    }
                });
                v.count = label;
                cx.emit(Changed);
                cx.notify();
            });
        })
        .detach();
    }

    fn choose(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        FileChooser::new().show_open_dialog(window, cx, move |path, window, cx| {
            let Some(path) = path else { return };
            let _ = me.update(cx, |v, cx| {
                let path = std::path::absolute(&path).unwrap_or(path);
                v.slot.with(|g: &mut model::RuntimeFileGenerator| g.path = Some(path));
                v.load(window, cx);
                cx.emit(Changed);
            });
        });
    }
}

impl Render for RuntimeFileGenerator {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let choose = ui::button("runtime-choose", "select file ...").on_click(cx.listener(|v, _: &ClickEvent, window, cx| v.choose(window, cx)));
        ui::vbox([
            ui::form(vec![FormRow::new("File:", div().flex().items_center().w_full().gap(px(5.)).child(div().flex_1().min_w_0().child(ui::field(&self.path))).child(choose))], cx)
                .into_any_element(),
            ui::label(&self.count).into_any_element(),
        ])
        .w_full()
    }
}

pub struct NumbersGenerator {
    slot: Slot,
    fields: [Entity<InputState>; 3],
}

impl EventEmitter<Changed> for NumbersGenerator {}

impl NumbersGenerator {
    pub(crate) fn new(slot: Slot, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let fields = [field("1", window, cx), field("100", window, cx), field("1", window, cx)];
        bind(&fields[0], &slot, |g: &mut model::NumbersGenerator, t| g.from = t, cx);
        bind(&fields[1], &slot, |g: &mut model::NumbersGenerator, t| g.to = t, cx);
        bind(&fields[2], &slot, |g: &mut model::NumbersGenerator, t| g.step = t, cx);
        let mut v = NumbersGenerator { slot, fields };
        v.load(window, cx);
        v
    }

    pub(crate) fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (f, t, s) = self.slot.with(|g: &mut model::NumbersGenerator| (g.from.clone(), g.to.clone(), g.step.clone()));
        show(&self.fields[0], &f, window, cx);
        show(&self.fields[1], &t, window, cx);
        show(&self.fields[2], &s, window, cx);
        cx.notify();
    }
}

impl Render for NumbersGenerator {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (random, hex) = self.slot.with(|g: &mut model::NumbersGenerator| (g.random, g.hex));
        let s = &self.slot;
        ui::vbox([
            ui::form(
                vec![
                    FormRow::natural("From:", ui::short_field(&self.fields[0], cx).id("numbers-from")),
                    FormRow::natural("To:", ui::short_field(&self.fields[1], cx).id("numbers-to")),
                    FormRow::natural("Step:", ui::short_field(&self.fields[2], cx).id("numbers-step")),
                ],
                cx,
            )
            .into_any_element(),
            ui::row([
                ui::radio("num-seq", "sequential", !random).on_change(tick(s, cx, |g: &mut model::NumbersGenerator, _| g.random = false)).into_any_element(),
                ui::radio("num-rnd", "random", random).on_change(tick(s, cx, |g: &mut model::NumbersGenerator, _| g.random = true)).into_any_element(),
            ])
            .into_any_element(),
            ui::row([
                ui::radio("num-dec", "decimal", !hex).on_change(tick(s, cx, |g: &mut model::NumbersGenerator, _| g.hex = false)).into_any_element(),
                ui::radio("num-hex", "hex", hex).on_change(tick(s, cx, |g: &mut model::NumbersGenerator, _| g.hex = true)).into_any_element(),
            ])
            .into_any_element(),
        ])
        .w_full()
    }
}

const DATE_UNITS: [&str; 4] = ["days", "weeks", "months", "years"];

pub struct DatesGenerator {
    slot: Slot,
    fields: [Entity<InputState>; 4],
    unit: Entity<ComboState>,
}

impl EventEmitter<Changed> for DatesGenerator {}

impl DatesGenerator {
    pub(crate) fn new(slot: Slot, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let fields = [field("2020-01-01", window, cx), field("2020-12-31", window, cx), field("1", window, cx), field("yyyy-MM-dd", window, cx)];
        bind(&fields[0], &slot, |g: &mut model::DatesGenerator, t| g.from = t, cx);
        bind(&fields[1], &slot, |g: &mut model::DatesGenerator, t| g.to = t, cx);
        bind(&fields[2], &slot, |g: &mut model::DatesGenerator, t| g.step = t, cx);
        // The format is read when the payloads are made; changing it changes no count.
        let s = slot.clone();
        cx.subscribe(&fields[3], move |_, f, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change) {
                let t = f.read(cx).value().to_string();
                s.with(|g: &mut model::DatesGenerator| g.pattern = t);
            }
        })
        .detach();
        let unit = cx.new(|cx| ui::combo_state(DATE_UNITS, Some(0), window, cx));
        let s = slot.clone();
        cx.subscribe(&unit, move |_, _, e: &SelectEvent<Vec<ComboItem>>, cx| {
            if let SelectEvent::Confirm(Some(v)) = e
                && let Some(i) = DATE_UNITS.iter().position(|u| *u == v.as_ref())
            {
                s.with(|g: &mut model::DatesGenerator| g.unit = i);
                cx.emit(Changed);
            }
        })
        .detach();
        let mut v = DatesGenerator { slot, fields, unit };
        v.load(window, cx);
        v
    }

    pub(crate) fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (f, t, s, u, p) = self.slot.with(|g: &mut model::DatesGenerator| (g.from.clone(), g.to.clone(), g.step.clone(), g.unit, g.pattern.clone()));
        for (fld, text) in self.fields.iter().zip([f, t, s, p]) {
            show(fld, &text, window, cx);
        }
        self.unit.update(cx, |c, cx| c.set_selected_index(Some(IndexPath::new(u.min(3))), window, cx));
        cx.notify();
    }
}

impl Render for DatesGenerator {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let step = ui::row([ui::short_field(&self.fields[2], cx).into_any_element(), ui::combo(&self.unit).w(px(ui::wide(90.))).into_any_element()]);
        ui::vbox([ui::form(
            vec![
                FormRow::new("From:", ui::field(&self.fields[0])),
                FormRow::new("To:", ui::field(&self.fields[1])),
                FormRow::new("Step:", step),
                FormRow::new("Format:", ui::field(&self.fields[3])),
            ],
            cx,
        )
        .into_any_element()])
        .w_full()
    }
}

pub struct BruteForcerGenerator {
    slot: Slot,
    fields: [Entity<InputState>; 3],
}

impl EventEmitter<Changed> for BruteForcerGenerator {}

impl BruteForcerGenerator {
    pub(crate) fn new(slot: Slot, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let fields = [field("abcdefghijklmnopqrstuvwxyz0123456789", window, cx), field("1", window, cx), field("3", window, cx)];
        bind(&fields[0], &slot, |g: &mut model::BruteForcerGenerator, t| g.charset = t, cx);
        bind(&fields[1], &slot, |g: &mut model::BruteForcerGenerator, t| g.min = t, cx);
        bind(&fields[2], &slot, |g: &mut model::BruteForcerGenerator, t| g.max = t, cx);
        let mut v = BruteForcerGenerator { slot, fields };
        v.load(window, cx);
        v
    }

    pub(crate) fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (c, a, b) = self.slot.with(|g: &mut model::BruteForcerGenerator| (g.charset.clone(), g.min.clone(), g.max.clone()));
        for (fld, text) in self.fields.iter().zip([c, a, b]) {
            show(fld, &text, window, cx);
        }
        cx.notify();
    }
}

impl Render for BruteForcerGenerator {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        ui::vbox([ui::form(
            vec![
                FormRow::new("Character set:", ui::field(&self.fields[0])),
                FormRow::natural("Min length:", ui::short_field(&self.fields[1], cx)),
                FormRow::natural("Max length:", ui::short_field(&self.fields[2], cx)),
            ],
            cx,
        )
        .into_any_element()])
        .w_full()
    }
}

pub struct NullPayloadsGenerator {
    slot: Slot,
    count: Entity<InputState>,
}

impl EventEmitter<Changed> for NullPayloadsGenerator {}

impl NullPayloadsGenerator {
    pub(crate) fn new(slot: Slot, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let count = field("100", window, cx);
        bind(&count, &slot, |g: &mut model::NullPayloadsGenerator, t| g.count_field = t, cx);
        let mut v = NullPayloadsGenerator { slot, count };
        v.load(window, cx);
        v
    }

    pub(crate) fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let c = self.slot.with(|g: &mut model::NullPayloadsGenerator| g.count_field.clone());
        show(&self.count, &c, window, cx);
        cx.notify();
    }
}

impl Render for NullPayloadsGenerator {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let indefinite = self.slot.with(|g: &mut model::NullPayloadsGenerator| g.indefinite);
        let s = &self.slot;
        ui::vbox([
            ui::row([
                ui::radio("null-fixed", "generate", !indefinite).on_change(tick(s, cx, |g: &mut model::NullPayloadsGenerator, _| g.indefinite = false)).into_any_element(),
                ui::short_field(&self.count, cx).into_any_element(),
                ui::label("payloads").into_any_element(),
            ])
            .into_any_element(),
            ui::row([ui::radio("null-indefinite", "continue indefinitely", indefinite)
                .on_change(tick(s, cx, |g: &mut model::NullPayloadsGenerator, _| g.indefinite = true))
                .into_any_element()])
            .into_any_element(),
        ])
        .w_full()
    }
}

pub struct SubstitutionRows {
    cells: Vec<[Entity<InputState>; 2]>,
    selected: Option<usize>,
    fitted: Fitted,
}

impl Fit for SubstitutionRows {
    fn fitted(&mut self) -> &mut Fitted {
        &mut self.fitted
    }
}

impl Selects for SubstitutionRows {
    fn set_selected(&mut self, row: Option<usize>) {
        self.selected = row;
    }
}

impl TableDelegate for SubstitutionRows {
    fn columns_count(&self, _: &App) -> usize {
        2
    }

    fn rows_count(&self, _: &App) -> usize {
        self.cells.len()
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        self.fitted.columns[col_ix].clone()
    }

    fn render_th(&mut self, col_ix: usize, _: &mut Window, _: &mut Context<TableState<Self>>) -> impl IntoElement {
        flat_table::th(("th", col_ix), self.fitted.columns[col_ix].name.clone(), None)
    }

    fn render_tr(&mut self, row_ix: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> Stateful<Div> {
        flat_table::tr(("row", row_ix), row_ix, (self.selected == Some(row_ix)).then(ui::selection), cx)
    }

    fn render_td(&mut self, row_ix: usize, col_ix: usize, _: &mut Window, _: &mut Context<TableState<Self>>) -> impl IntoElement {
        match self.cells.get(row_ix) {
            Some(c) => Input::new(&c[col_ix]).appearance(false).text_size(px(ui::font_size())).w_full().into_any_element(),
            None => div().into_any_element(),
        }
    }

    fn render_empty(&mut self, _: &mut Window, _: &mut Context<TableState<Self>>) -> impl IntoElement {
        div()
    }
}

pub struct CharacterSubstitutionGenerator {
    slot: Slot,
    table: Entity<TableState<SubstitutionRows>>,
}

impl EventEmitter<Changed> for CharacterSubstitutionGenerator {}

impl CharacterSubstitutionGenerator {
    pub(crate) fn new(slot: Slot, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let columns = flat_table::set_widths(vec![flat_table::column("from", "from", true), flat_table::column("to", "to", false)], &[120., 120.], cx);
        let rows = SubstitutionRows { cells: Vec::new(), selected: None, fitted: Fitted::new(columns, vec![(120., false), (120., false)]) };
        let table = cx.new(|cx| TableState::new(rows, window, cx));
        util::follow_selection(&table, cx);
        let mut v = CharacterSubstitutionGenerator { slot, table };
        v.load(window, cx);
        v
    }

    pub(crate) fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.slot.with(|g: &mut model::CharacterSubstitutionGenerator| g.rows.clone());
        let cells: Vec<[Entity<InputState>; 2]> = rows.iter().map(|(a, b)| [self.cell(a, window, cx), self.cell(b, window, cx)]).collect();
        self.table.update(cx, |t, cx| {
            t.delegate_mut().cells = cells;
            t.delegate_mut().selected = None;
            t.clear_selection(cx);
            t.refresh(cx);
            cx.notify();
        });
        cx.notify();
    }

    fn cell(&self, text: &str, window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        let state = field(text, window, cx);
        cx.subscribe(&state, |v, s, e: &InputEvent, cx| match e {
            InputEvent::Change => {
                v.store(cx);
                cx.emit(Changed);
            }
            InputEvent::Focus => {
                let row = v.table.read(cx).delegate().cells.iter().position(|c| c[0] == s || c[1] == s);
                if row.is_some() {
                    util::select(&v.table, row, cx);
                }
            }
            _ => {}
        })
        .detach();
        state
    }

    fn store(&mut self, cx: &mut Context<Self>) {
        let rows: Vec<(String, String)> = self.table.read(cx).delegate().cells.iter().map(|c| (c[0].read(cx).value().to_string(), c[1].read(cx).value().to_string())).collect();
        self.slot.with(|g: &mut model::CharacterSubstitutionGenerator| g.rows = rows);
    }

    fn edit(&mut self, window: &mut Window, cx: &mut Context<Self>, f: impl FnOnce(&mut Vec<(String, String)>)) {
        self.slot.with(|g: &mut model::CharacterSubstitutionGenerator| f(&mut g.rows));
        self.load(window, cx);
        cx.emit(Changed);
    }
}

impl Render for CharacterSubstitutionGenerator {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let buttons = vec![
            ui::button("subst-add", "add").on_click(cx.listener(|v, _: &ClickEvent, window, cx| v.edit(window, cx, |r| r.push((String::new(), String::new()))))),
            ui::button("subst-delete", "delete").on_click(cx.listener(|v, _: &ClickEvent, window, cx| {
                let sel = v.table.read(cx).delegate().selected;
                v.edit(window, cx, move |r| {
                    if let Some(i) = sel.filter(|&i| i < r.len()) {
                        r.remove(i);
                    }
                })
            })),
            ui::button("subst-clear", "clear").on_click(cx.listener(|v, _: &ClickEvent, window, cx| v.edit(window, cx, |r| r.clear()))),
        ];
        let (column, _) = util::button_column(buttons, cx);
        div().flex().w_full().gap(px(8.)).child(div().flex_1().min_w_0().h(px(150.)).child(util::fitted_table(&self.table, true))).child(column)
    }
}

const CASE_MODES: [&str; 5] = ["no change", "to lower case", "to upper case", "to Propername", "to ProperName"];

pub struct CaseSubstitutionGenerator {
    slot: Slot,
}

impl EventEmitter<Changed> for CaseSubstitutionGenerator {}

impl CaseSubstitutionGenerator {
    pub(crate) fn new(slot: Slot, _: &mut Window, _: &mut Context<Self>) -> Self {
        CaseSubstitutionGenerator { slot }
    }

    pub(crate) fn load(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
    }
}

impl Render for CaseSubstitutionGenerator {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let modes = self.slot.with(|g: &mut model::CaseSubstitutionGenerator| g.modes);
        ui::vbox(CASE_MODES.iter().enumerate().map(|(i, text)| {
            ui::check(("case-mode", i), text, modes[i]).on_change(tick(&self.slot, cx, move |g: &mut model::CaseSubstitutionGenerator, on| g.modes[i] = on)).into_any_element()
        }))
        .w_full()
    }
}

pub struct CustomIteratorGenerator {
    slot: Slot,
    position: Entity<ComboState>,
    shown: usize,
    list: Entity<TextareaState>,
    separator: Entity<InputState>,
}

impl EventEmitter<Changed> for CustomIteratorGenerator {}

const POSITIONS: [&str; 8] = ["1", "2", "3", "4", "5", "6", "7", "8"];

impl CustomIteratorGenerator {
    pub(crate) fn new(slot: Slot, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let position = cx.new(|cx| ui::combo_state(POSITIONS, Some(0), window, cx));
        cx.subscribe_in(&position, window, |v, _, e: &SelectEvent<Vec<ComboItem>>, window, cx| {
            if let SelectEvent::Confirm(Some(p)) = e
                && let Some(i) = POSITIONS.iter().position(|x| *x == p.as_ref())
            {
                v.store(cx);
                v.shown = i;
                v.load(window, cx);
            }
        })
        .detach();
        let list = cx.new(|cx| TextareaState::new(window, cx).rows(6));
        let separator = field("", window, cx);
        cx.subscribe(&list, |v, _, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change) {
                v.edited(cx);
            }
        })
        .detach();
        cx.subscribe(&separator, |v, _, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change) {
                v.edited(cx);
            }
        })
        .detach();
        let mut v = CustomIteratorGenerator { slot, position, shown: 0, list, separator };
        v.load(window, cx);
        v
    }

    fn edited(&mut self, cx: &mut Context<Self>) {
        self.store(cx);
        cx.emit(Changed);
    }

    fn store(&mut self, cx: &mut Context<Self>) {
        let (items, sep, at) = (self.list.read(cx).value().to_string(), self.separator.read(cx).value().to_string(), self.shown);
        self.slot.with(|g: &mut model::CustomIteratorGenerator| {
            g.items[at] = items;
            g.separators[at] = sep;
        });
    }

    pub(crate) fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.shown;
        let (items, sep) = self.slot.with(|g: &mut model::CustomIteratorGenerator| (g.items[at].clone(), g.separators[at].clone()));
        if self.list.read(cx).value() != items {
            self.list.update(cx, |l, cx| l.set_value(items, window, cx));
        }
        show(&self.separator, &sep, window, cx);
        self.position.update(cx, |c, cx| c.set_selected_index(Some(IndexPath::new(at)), window, cx));
        cx.notify();
    }
}

impl Render for CustomIteratorGenerator {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette();
        let items = div().w(px(320.)).h(px(120.)).border_1().border_color(ui::grid()).bg(p.content).child(Textarea::new(&self.list).appearance(false).h_full().mono_font(cx));
        ui::vbox([
            ui::note(
                "Each position holds a list of items, one per line. Each payload combines one item from every non-empty position, each followed by that position's separator.",
                cx,
            )
            .into_any_element(),
            ui::form(
                vec![
                    FormRow::natural("position:", ui::combo(&self.position).w(px(ui::wide(60.)))),
                    FormRow::new("items for this position:", items),
                    FormRow::natural("separator after this position:", ui::short_field(&self.separator, cx)),
                ],
                cx,
            )
            .into_any_element(),
        ])
        .w_full()
    }
}

pub struct CharacterBlocksGenerator {
    slot: Slot,
    fields: [Entity<InputState>; 4],
}

impl EventEmitter<Changed> for CharacterBlocksGenerator {}

impl CharacterBlocksGenerator {
    pub(crate) fn new(slot: Slot, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let fields = [field("A", window, cx), field("100", window, cx), field("1000", window, cx), field("100", window, cx)];
        bind(&fields[0], &slot, |g: &mut model::CharacterBlocksGenerator, t| g.base = t, cx);
        bind(&fields[1], &slot, |g: &mut model::CharacterBlocksGenerator, t| g.min = t, cx);
        bind(&fields[2], &slot, |g: &mut model::CharacterBlocksGenerator, t| g.max = t, cx);
        bind(&fields[3], &slot, |g: &mut model::CharacterBlocksGenerator, t| g.step = t, cx);
        let mut v = CharacterBlocksGenerator { slot, fields };
        v.load(window, cx);
        v
    }

    pub(crate) fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let vals = self.slot.with(|g: &mut model::CharacterBlocksGenerator| [g.base.clone(), g.min.clone(), g.max.clone(), g.step.clone()]);
        for (fld, text) in self.fields.iter().zip(vals) {
            show(fld, &text, window, cx);
        }
        cx.notify();
    }
}

impl Render for CharacterBlocksGenerator {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        ui::form(
            vec![
                FormRow::natural("base string:", ui::field(&self.fields[0]).w(px(ui::columns_width(12, cx)))),
                FormRow::natural("min length:", ui::short_field(&self.fields[1], cx)),
                FormRow::natural("max length:", ui::short_field(&self.fields[2], cx)),
                FormRow::natural("step:", ui::short_field(&self.fields[3], cx)),
            ],
            cx,
        )
    }
}

pub struct CharacterFrobberGenerator {
    slot: Slot,
    literal: Entity<InputState>,
}

impl EventEmitter<Changed> for CharacterFrobberGenerator {}

impl CharacterFrobberGenerator {
    pub(crate) fn new(slot: Slot, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let literal = field("", window, cx);
        bind(&literal, &slot, |g: &mut model::CharacterFrobberGenerator, t| g.literal = t, cx);
        CharacterFrobberGenerator { slot, literal }
    }

    pub(crate) fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let l = self.slot.with(|g: &mut model::CharacterFrobberGenerator| g.literal.clone());
        show(&self.literal, &l, window, cx);
        cx.notify();
    }
}

impl Render for CharacterFrobberGenerator {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let from_string = self.slot.with(|g: &mut model::CharacterFrobberGenerator| g.from_string);
        let s = &self.slot;
        ui::vbox([
            ui::label("operate on:").into_any_element(),
            ui::radio("frob-base", "base value of payload position", !from_string)
                .on_change(tick(s, cx, |g: &mut model::CharacterFrobberGenerator, _| g.from_string = false))
                .into_any_element(),
            ui::row([
                ui::radio("frob-string", "specific string:", from_string)
                    .on_change(tick(s, cx, |g: &mut model::CharacterFrobberGenerator, _| g.from_string = true))
                    .into_any_element(),
                ui::field(&self.literal).w(px(ui::columns_width(ui::FIELD_COLUMNS, cx))).into_any_element(),
            ])
            .into_any_element(),
        ])
        .w_full()
    }
}

pub struct BitFlipperGenerator {
    slot: Slot,
    literal: Entity<InputState>,
}

impl EventEmitter<Changed> for BitFlipperGenerator {}

impl BitFlipperGenerator {
    pub(crate) fn new(slot: Slot, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let literal = field("", window, cx);
        bind(&literal, &slot, |g: &mut model::BitFlipperGenerator, t| g.literal = t, cx);
        BitFlipperGenerator { slot, literal }
    }

    pub(crate) fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let l = self.slot.with(|g: &mut model::BitFlipperGenerator| g.literal.clone());
        show(&self.literal, &l, window, cx);
        cx.notify();
    }
}

impl Render for BitFlipperGenerator {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (from_string, as_hex, bits) = self.slot.with(|g: &mut model::BitFlipperGenerator| (g.from_string, g.as_hex, g.bits));
        let s = &self.slot;
        let bit_row =
            div().flex().items_center().gap(px(4.)).children((0..8).map(|i| {
                ui::check(("bit", i), &(i + 1).to_string(), bits[i]).on_change(tick(s, cx, move |g: &mut model::BitFlipperGenerator, on| g.bits[i] = on)).into_any_element()
            }));
        ui::vbox([
            ui::label("operate on:").into_any_element(),
            ui::radio("flip-base", "base value of payload position", !from_string)
                .on_change(tick(s, cx, |g: &mut model::BitFlipperGenerator, _| g.from_string = false))
                .into_any_element(),
            ui::row([
                ui::radio("flip-string", "specific string:", from_string).on_change(tick(s, cx, |g: &mut model::BitFlipperGenerator, _| g.from_string = true)).into_any_element(),
                ui::field(&self.literal).w(px(ui::columns_width(ui::FIELD_COLUMNS, cx))).into_any_element(),
            ])
            .into_any_element(),
            ui::label("format of original data:").into_any_element(),
            ui::row([
                ui::radio("flip-literal", "literal value", !as_hex).on_change(tick(s, cx, |g: &mut model::BitFlipperGenerator, _| g.as_hex = false)).into_any_element(),
                ui::radio("flip-hex", "ASCII hex", as_hex).on_change(tick(s, cx, |g: &mut model::BitFlipperGenerator, _| g.as_hex = true)).into_any_element(),
            ])
            .into_any_element(),
            ui::label("select bits to flip (1 is the least significant):").into_any_element(),
            bit_row.into_any_element(),
        ])
        .w_full()
    }
}

macro_rules! generators {
    ($($field:ident: $ty:ident = $ix:literal),* $(,)?) => {
        pub struct Generators {
            $(pub $field: Entity<$ty>,)*
        }

        impl Generators {
            pub(crate) fn new<V: 'static>(set: &Arc<Mutex<model::PayloadSet>>, window: &mut Window, cx: &mut Context<V>, changed: fn(&mut V, &mut Context<V>)) -> Self {
                $(
                    let slot = Slot { set: set.clone(), index: $ix };
                    let $field = cx.new(|cx| $ty::new(slot, window, cx));
                    cx.subscribe(&$field, move |v, _, _: &Changed, cx| changed(v, cx)).detach();
                )*
                Generators { $($field,)* }
            }

            pub fn view(&self, index: usize) -> AnyView {
                match index {
                    $($ix => self.$field.clone().into(),)*
                    _ => self.simple_list.clone().into(),
                }
            }

            pub(crate) fn load(&self, window: &mut Window, cx: &mut App) {
                $(self.$field.update(cx, |g, cx| g.load(window, cx));)*
            }
        }
    };
}

generators! {
    simple_list: SimpleListGenerator = 0,
    runtime_file: RuntimeFileGenerator = 1,
    numbers: NumbersGenerator = 2,
    dates: DatesGenerator = 3,
    brute_forcer: BruteForcerGenerator = 4,
    null_payloads: NullPayloadsGenerator = 5,
    character_substitution: CharacterSubstitutionGenerator = 6,
    case_substitution: CaseSubstitutionGenerator = 7,
    custom_iterator: CustomIteratorGenerator = 8,
    character_blocks: CharacterBlocksGenerator = 9,
    character_frobber: CharacterFrobberGenerator = 10,
    bit_flipper: BitFlipperGenerator = 11,
}

pub fn labels() -> Vec<String> {
    model::PayloadSet::new().labels().iter().map(|l| l.trim().to_string()).collect()
}
