//! A small editable table persisted in one settings key: a line a row, a tab between cells.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::input::InputState;
use gpui_kit::component::table::{Column, DataTable, TableDelegate, TableEvent, TableState};
use gpui_kit::*;
use rustsuite_core::core::{Settings, SettingsWatch};
use rustsuite_core::ui::{KEYED_DEFAULT_BUTTONS, KEYED_MIN_HEIGHT, KeyedRows, choice_match, is_password_column, sentence};

use super::settings_page::follow;
use crate::sections;
use crate::theme::check_icon::check_icon;
use crate::theme::flat_button::FlatButton;
use crate::theme::flat_table;
use crate::ui::{self, ComboState, DialogKind, FormRow, OptionDialog};

/// Called with the new row once there is one, never to add nothing.
pub type RowSink = Box<dyn FnOnce(Vec<String>, &mut App)>;
type Adder = Rc<dyn Fn(RowSink, &mut Window, &mut App)>;
type Opener = Rc<dyn Fn(Vec<String>, &mut Window, &mut App)>;
/// What is wrong with a row.
type RowCheck = Rc<dyn Fn(&[String]) -> Option<&'static str>>;
type RowDone = Rc<dyn Fn(Vec<String>, &mut App)>;

pub struct KeyedModel {
    rows: KeyedRows,
    settings: Arc<Settings>,
    key: String,
    /// The model columns shown, in order.
    shown: Vec<usize>,
    columns: Vec<Column>,
    selected: Option<usize>,
}

impl KeyedModel {
    fn save(&self) {
        self.rows.save(&self.settings, &self.key);
    }
}

impl flat_table::Selects for KeyedModel {
    fn set_selected(&mut self, row: Option<usize>) {
        self.selected = row;
    }
}

impl TableDelegate for KeyedModel {
    fn columns_count(&self, _: &App) -> usize {
        self.columns.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        self.columns[col_ix].clone()
    }

    fn render_th(&mut self, col_ix: usize, _: &mut Window, _: &mut Context<TableState<Self>>) -> impl IntoElement {
        flat_table::th(("th", col_ix), self.columns[col_ix].name.clone(), None)
    }

    fn render_tr(&mut self, row_ix: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> Stateful<Div> {
        flat_table::tr(("row", row_ix), row_ix, (self.selected == Some(row_ix)).then(ui::selection), cx)
    }

    fn render_td(&mut self, row_ix: usize, col_ix: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        let c = self.shown[col_ix];
        if self.rows.enabled_column() && c == 0 {
            let on = self.rows.is_enabled(row_ix);
            return div()
                .id(("enabled", row_ix))
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .on_click(cx.listener(move |t, _: &ClickEvent, _, cx| {
                    let d = t.delegate_mut();
                    let now = !d.rows.is_enabled(row_ix);
                    d.rows.set_enabled(row_ix, now);
                    d.save();
                    cx.notify();
                }))
                .child(check_icon(false, on, true, false))
                .into_any_element();
        }
        flat_table::text_cell(self.rows.value_at(row_ix, c).to_string()).into_any_element()
    }
}

pub struct KeyedTable {
    id: ElementId,
    table: Entity<TableState<KeyedModel>>,
    buttons: Vec<&'static str>,
    width: f32,
    height: f32,
    button_width: f32,
    pitch: f32,
    gap: f32,
    widths: Option<Vec<f32>>,
    adder: Option<Adder>,
    choices: HashMap<String, Vec<String>>,
    check: Option<RowCheck>,
    on_open: Option<Opener>,
    follow: Option<SettingsWatch>,
}

impl KeyedTable {
    /// `cols` may start with "Enabled", a tick box. `buttons` are from Add, Edit, Remove, Up and
    /// Down; none asks for the first three.
    #[allow(clippy::too_many_arguments)]
    pub fn new(id: impl Into<ElementId>, settings: &Arc<Settings>, key: &str, cols: &[&str], height: f32, buttons: &[&'static str], window: &mut Window, cx: &mut App) -> Self {
        let mut rows = KeyedRows::new(cols);
        rows.read(settings, key);
        let shown: Vec<usize> = (0..cols.len()).collect();
        let model = KeyedModel { rows, settings: settings.clone(), key: key.to_string(), shown, columns: Vec::new(), selected: None };
        let table = cx.new(|cx| TableState::new(model, window, cx));
        flat_table::follow_selection(&table, cx);
        let buttons = if buttons.is_empty() { KEYED_DEFAULT_BUTTONS.to_vec() } else { buttons.to_vec() };
        let mut t = KeyedTable {
            id: id.into(),
            table,
            buttons,
            width: 540.0,
            height: height.max(KEYED_MIN_HEIGHT as f32),
            button_width: 87.0,
            pitch: 27.0,
            gap: 5.0,
            widths: None,
            adder: None,
            choices: HashMap::new(),
            check: None,
            on_open: None,
            follow: None,
        };
        t.lay_columns(cx);
        t
    }

    fn lay_columns(&mut self, cx: &mut App) {
        let widths = self.widths.clone();
        self.table.update(cx, |t, cx| {
            let d = t.delegate_mut();
            let names = d.rows.columns().to_vec();
            let cols: Vec<Column> = d.shown.iter().enumerate().map(|(i, &c)| flat_table::column(names[c].clone(), &names[c], i == 0)).collect();
            d.columns = match &widths {
                Some(w) => flat_table::exact_widths(cols, w),
                None => cols.into_iter().map(|c| c.width(px(75.))).collect(),
            };
            t.refresh(cx);
        });
    }

    /// Make new rows some other way than the form.
    pub fn adder(mut self, f: impl Fn(RowSink, &mut Window, &mut App) + 'static) -> Self {
        self.adder = Some(Rc::new(f));
        self
    }

    /// `width` is at 11px.
    pub fn size(mut self, width: f32, height: f32) -> Self {
        self.width = width;
        self.height = height;
        self
    }

    /// The buttons' width, the distance between their tops, and their gap to the table.
    pub fn buttons(mut self, width: f32, pitch: f32, gap: f32) -> Self {
        self.button_width = width;
        self.pitch = pitch;
        self.gap = gap;
        self
    }

    pub fn widths(mut self, widths: &[f32], cx: &mut App) -> Self {
        self.widths = Some(widths.to_vec());
        self.lay_columns(cx);
        self
    }

    /// Kept out of the table but still asked for when a row is added or edited.
    pub fn hide(mut self, column: &str, cx: &mut App) -> Self {
        self.table.update(cx, |t, _| {
            let d = t.delegate_mut();
            if let Some(i) = d.shown.iter().position(|&c| d.rows.columns()[c] == column) {
                d.shown.remove(i);
            }
        });
        self.lay_columns(cx);
        self
    }

    /// The form offers these values in a list.
    pub fn choices(mut self, column: &str, values: &[&str]) -> Self {
        self.choices.insert(column.to_string(), values.iter().map(|v| v.to_string()).collect());
        self
    }

    /// A row the form makes is taken only when `f` finds nothing wrong with it.
    pub fn check(mut self, f: impl Fn(&[String]) -> Option<&'static str> + 'static) -> Self {
        self.check = Some(Rc::new(f));
        self
    }

    /// A double click on a row; it is given the row's cells.
    pub fn on_open(mut self, f: impl Fn(Vec<String>, &mut Window, &mut App) + 'static) -> Self {
        self.on_open = Some(Rc::new(f));
        self
    }

    pub fn into_entity(mut self, window: &mut Window, cx: &mut App) -> Entity<KeyedTable> {
        cx.new(|cx: &mut Context<KeyedTable>| {
            cx.subscribe_in(&self.table, window, |this: &mut KeyedTable, table, e: &TableEvent, window, cx| {
                if let TableEvent::DoubleClickedRow(ix) = e
                    && let Some(open) = this.on_open.clone()
                {
                    let row = table.read(cx).delegate().rows.row(*ix).to_vec();
                    open(row, window, cx);
                }
            })
            .detach();
            let (s, k) = {
                let d = self.table.read(cx).delegate();
                (d.settings.clone(), d.key.clone())
            };
            let this = cx.weak_entity();
            self.follow = Some(follow(&s, &k, cx, move |cx| {
                let _ = this.update(cx, |t, cx| t.reload(cx));
            }));
            self
        })
    }

    /// Read the rows again if something else changed the key.
    pub fn reload(&mut self, cx: &mut App) {
        self.table.update(cx, |t, cx| {
            let d = t.delegate_mut();
            let (s, k) = (d.settings.clone(), d.key.clone());
            if d.rows.serialize() != s.get(&k, "") {
                d.rows.read(&s, &k);
                Self::changed(t, cx);
            }
        });
    }

    fn changed(t: &mut TableState<KeyedModel>, cx: &mut Context<TableState<KeyedModel>>) {
        t.delegate_mut().selected = None;
        t.clear_selection(cx);
        t.refresh(cx);
        cx.notify();
    }

    fn add_row(table: &Entity<TableState<KeyedModel>>, row: Vec<String>, cx: &mut App) {
        table.update(cx, |t, cx| {
            let d = t.delegate_mut();
            d.rows.add(row);
            d.save();
            Self::changed(t, cx);
        });
    }

    fn selected(&self, cx: &App) -> Option<usize> {
        self.table.read(cx).delegate().selected
    }

    fn press(&mut self, action: &str, window: &mut Window, cx: &mut Context<Self>) {
        let table = self.table.clone();
        match action {
            "Add" => match self.adder.clone() {
                Some(adder) => {
                    let sink_table = table.clone();
                    adder(Box::new(move |row, cx| Self::add_row(&sink_table, row, cx)), window, cx);
                }
                None => self.form(None, None, Rc::new(move |row, cx| Self::add_row(&table, row, cx)), window, cx),
            },
            "Edit" => {
                if let Some(i) = self.selected(cx) {
                    let editing = table.read(cx).delegate().rows.row(i).to_vec();
                    let done = move |row, cx: &mut App| {
                        table.update(cx, |t, cx| {
                            let d = t.delegate_mut();
                            d.rows.set(i, row);
                            d.save();
                            Self::changed(t, cx);
                        })
                    };
                    self.form(Some(editing), None, Rc::new(done), window, cx);
                }
            }
            "Remove" => {
                if let Some(i) = self.selected(cx) {
                    table.update(cx, |t, cx| {
                        let d = t.delegate_mut();
                        d.rows.remove(i);
                        d.save();
                        Self::changed(t, cx);
                    });
                }
            }
            "Up" | "Down" => {
                let by = if action == "Up" { -1 } else { 1 };
                table.update(cx, |t, cx| {
                    let d = t.delegate_mut();
                    let sel = d.selected;
                    if let Some(to) = d.rows.move_row(sel, by) {
                        d.save();
                        Self::changed(t, cx);
                        t.delegate_mut().selected = Some(to);
                        t.set_selected_row(to, cx);
                    }
                });
            }
            _ => {}
        }
    }

    /// `typed` is the row a form that was refused held.
    fn form(&self, editing: Option<Vec<String>>, typed: Option<Vec<String>>, done: RowDone, window: &mut Window, cx: &mut Context<Self>) {
        let model = self.table.read(cx).delegate().rows.clone();
        let cols = model.columns().to_vec();
        enum Field {
            Text(Entity<InputState>),
            Password(Entity<InputState>),
            Choice(Entity<ComboState>),
        }
        let mut fields: Vec<(usize, Field)> = Vec::new();
        for (c, name) in cols.iter().enumerate().skip(model.first_data_column()) {
            let value = typed.as_ref().or(editing.as_ref()).and_then(|e| e.get(c)).cloned().unwrap_or_default();
            let field = if let Some(values) = self.choices.get(name) {
                let at = choice_match(values, &value).or((!values.is_empty()).then_some(0));
                let items = values.clone();
                Field::Choice(cx.new(|cx| ui::combo_state(items, at, window, cx)))
            } else if is_password_column(name) {
                Field::Password(cx.new(|cx| ui::password_state(&value, window, cx)))
            } else {
                Field::Text(cx.new(|cx| ui::field_state(&value, window, cx)))
            };
            fields.push((c, field));
        }
        let fields = Rc::new(fields);
        let (body_fields, cols_for_body) = (fields.clone(), cols.clone());
        let title = format!("{} entry", if editing.is_none() { "Add" } else { "Edit" });
        let (this, check, name) = (cx.weak_entity(), self.check.clone(), title.clone());
        OptionDialog::new(title).buttons(&["OK", "Cancel"]).show(
            window,
            cx,
            move |_, cx| {
                let rows = body_fields
                    .iter()
                    .map(|(c, f)| {
                        let label = format!("{}:", cols_for_body[*c]);
                        match f {
                            Field::Text(s) | Field::Password(s) => FormRow::new(&label, ui::field(s)),
                            Field::Choice(s) => FormRow::new(&label, ui::combo(s)),
                        }
                    })
                    .collect();
                div().p(px(10.)).child(ui::form(rows, cx)).into_any_element()
            },
            move |answer, window, cx| {
                if answer != Some(0) {
                    return;
                }
                let mut values: Vec<Option<String>> = vec![None; cols.len()];
                for (c, f) in fields.iter() {
                    values[*c] = Some(match f {
                        Field::Password(s) => s.read(cx).value().to_string(),
                        Field::Choice(s) => s.read(cx).selected_value().map(|v| v.to_string()).unwrap_or_default(),
                        Field::Text(s) => s.read(cx).value().trim().to_string(),
                    });
                }
                let row = model.form_row(editing.as_deref(), &values);
                let Some(wrong) = check.as_ref().and_then(|c| c(&row)) else { return done(row, cx) };
                let (this, editing, done) = (this.clone(), editing.clone(), done.clone());
                OptionDialog::new(name.clone()).kind(DialogKind::Error).show(
                    window,
                    cx,
                    move |_, _| ui::text(wrong).into_any_element(),
                    move |_, window, cx| {
                        let _ = this.update(cx, |t, cx| t.form(editing.clone(), Some(row.clone()), done.clone(), window, cx));
                    },
                );
            },
        );
    }
}

impl Render for KeyedTable {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let table = sections::with_arrow((self.id.clone(), "arrow"), ui::table_box(flat_table::style(DataTable::new(&self.table))), self.width, self.height);
        let g = ui::font_growth() as f32;
        let buttons = self.buttons.iter().enumerate().map(|(i, &action)| {
            FlatButton::new(("keyed-button", i), sentence(action))
                .w(px(self.button_width + 4.0 * g))
                .h(px(ui::tall(22.)))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.press(action, window, cx)))
        });
        div().flex().flex_none().items_start().gap(px(self.gap)).child(div().flex().flex_col().flex_none().gap(px(self.pitch - 22.0)).children(buttons)).child(table)
    }
}
