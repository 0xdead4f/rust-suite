//! A settings page: titled blocks of controls bound to settings keys. Tick boxes and the override
//! switch follow their key when something else changes it; the other controls only store.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::ops::{Deref, DerefMut};
use std::rc::{Rc, Weak};
use std::sync::Arc;

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::select::{Select, SelectEvent};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rustsuite_core::core::{Settings, SettingsWatch};
use rustsuite_core::ui::{SelectionMode, combo_index, number_value, radio_index, user_home};

pub use rustsuite_core::ui::{Kind, clear_prefix};

use crate::file_chooser::FileChooser;
use crate::glyphs::{self, IconButton};
use crate::options_page::{Build, OptionsPage, Part, build};
use crate::sections;
use crate::small_switch;
use crate::theme::flat_button::FlatButton;
use crate::theme::palette;
use crate::ui::{self, Callback, ComboItem, ComboState, Growth, UiFont as _};

pub struct SettingsPage {
    page: OptionsPage,
    kinds: BTreeSet<Kind>,
    block_titles: Vec<String>,
    restorers: Vec<Callback>,
    kept: Vec<String>,
    restore_mark: bool,
    restored: Rc<RefCell<Option<Callback>>>,
}

impl Deref for SettingsPage {
    type Target = OptionsPage;
    fn deref(&self) -> &OptionsPage {
        &self.page
    }
}

impl DerefMut for SettingsPage {
    fn deref_mut(&mut self) -> &mut OptionsPage {
        &mut self.page
    }
}

impl SettingsPage {
    pub fn new(id: impl Into<ElementId>) -> Self {
        SettingsPage {
            page: OptionsPage::new(id),
            kinds: BTreeSet::new(),
            block_titles: Vec::new(),
            restorers: Vec::new(),
            kept: Vec::new(),
            restore_mark: false,
            restored: Rc::default(),
        }
    }

    pub fn kinds(&self) -> &BTreeSet<Kind> {
        &self.kinds
    }

    pub fn block_titles(&self) -> &[String] {
        &self.block_titles
    }

    /// The titles of the blocks `restore_all` does not change.
    pub fn kept(&self) -> &[String] {
        &self.kept
    }

    pub fn restore_all(&self, window: &mut Window, cx: &mut App) {
        for r in &self.restorers {
            r(window, cx);
        }
        if let Some(f) = &*self.restored.borrow() {
            f(window, cx);
        }
    }

    /// Called after a restore, by either way in, to show the page again with the settings' new values.
    pub fn on_restored(&self, f: Callback) {
        *self.restored.borrow_mut() = Some(f);
    }

    /// The next block shows the restore mark in place of the gear.
    pub fn restore_mark(&mut self) -> &mut Self {
        self.restore_mark = true;
        self
    }

    /// `restore` is `None` when the block has nothing to reset. Returns the section's index.
    pub fn block(&mut self, title: &str, kind: Kind, description: Option<&str>, restore: Option<Callback>, parts: Vec<Part>) -> usize {
        self.kinds.insert(kind);
        self.block_titles.push(title.to_string());
        if restore.is_none() {
            self.kept.push(title.to_string());
        }
        let restore = restore.map(|r| {
            self.restorers.push(r.clone());
            let restored = self.restored.clone();
            Rc::new(move |window: &mut Window, cx: &mut App| {
                r(window, cx);
                if let Some(f) = &*restored.borrow() {
                    f(window, cx);
                }
            }) as Callback
        });
        let n = self.block_titles.len();
        // The gear opens the section's own menu. A section whose only action is going back to its
        // defaults shows that instead.
        let plain = self.restore_mark && restore.is_some();
        self.restore_mark = false;
        let mark: Build = if plain {
            let r = restore.clone().expect("a plain mark restores");
            build(move |_, _| {
                let r = r.clone();
                mark_button(IconButton::new(("block-restore", n), glyphs::restore(21.0, palette().text)).tip("Restore defaults"), 6.0).on_click(move |_, window, cx| r(window, cx))
            })
        } else {
            build(move |_, _| {
                let restore = restore.clone();
                mark_button(IconButton::new(("block-gear", n), glyphs::gear(21.0, palette().text)).tip("Settings for this section"), 0.0).dropdown_menu(move |m, _, _| {
                    let item = PopupMenuItem::new("Restore defaults").disabled(restore.is_none());
                    m.item(match restore.clone() {
                        Some(r) => item.on_click(move |_, window, cx| r(window, cx)),
                        None => item,
                    })
                })
            })
        };
        // Where a block can be overridden for the project, the badge of the scope in force is lit.
        let switch = (kind == Kind::Both).then(|| parts.iter().filter_map(|p| if let Part::Override { on, .. } = p { Some(on.clone()) } else { None }).next_back()).flatten();
        let trailing = build(move |_, _| {
            let lit = (kind == Kind::Both).then(|| usize::from(switch.as_ref().is_some_and(|s| s.get())));
            sections::badges(kind.badges(), lit)
        });
        self.page.section_full(title, Some(description.unwrap_or("")), Some(mark), Some(trailing), parts)
    }
}

impl Render for SettingsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.page.element(window, cx)
    }
}

fn mark_button(b: IconButton, top: f32) -> IconButton {
    b.pt(px(top)).pb(px(0.)).pl(px(0.)).pr(px(0.)).items_start()
}

/// Run `apply` on the UI thread each time `key` changes, until the guard returned is dropped.
pub fn follow(settings: &Arc<Settings>, key: &str, cx: &App, apply: impl Fn(&mut App) + 'static) -> SettingsWatch {
    let (tx, rx) = async_channel::unbounded::<()>();
    let want = key.to_string();
    let watch = settings.watch(move |k| {
        if k == want {
            let _ = tx.try_send(());
        }
    });
    cx.spawn(async move |cx| {
        while rx.recv().await.is_ok() {
            cx.update(|cx| apply(cx));
        }
    })
    .detach();
    watch
}

fn key_id(prefix: &str, key: &str) -> ElementId {
    ElementId::Name(format!("{prefix}:{key}").into())
}

struct CheckState {
    on: Cell<bool>,
    enabled: Cell<bool>,
    _follow: SettingsWatch,
}

/// Stores its state on every change, and follows the key.
#[derive(Clone, IntoElement)]
pub struct BoundCheck {
    id: ElementId,
    text: SharedString,
    settings: Arc<Settings>,
    key: SharedString,
    state: Rc<CheckState>,
}

pub fn check(settings: &Arc<Settings>, key: &str, def: bool, text: &str, cx: &App) -> BoundCheck {
    let state = Rc::new_cyclic(|weak: &Weak<CheckState>| {
        let (weak, s, k) = (weak.clone(), settings.clone(), key.to_string());
        let _follow = follow(settings, key, cx, move |cx| {
            if let Some(st) = weak.upgrade() {
                let v = s.get_bool(&k, def);
                if st.on.replace(v) != v {
                    cx.refresh_windows();
                }
            }
        });
        CheckState { on: Cell::new(settings.get_bool(key, def)), enabled: Cell::new(true), _follow }
    });
    BoundCheck { id: key_id("check", key), text: SharedString::from(text.to_string()), settings: settings.clone(), key: SharedString::from(key.to_string()), state }
}

impl BoundCheck {
    pub fn is_selected(&self) -> bool {
        self.state.on.get()
    }

    /// A change is stored.
    pub fn set_selected(&self, on: bool) {
        if self.state.on.replace(on) != on {
            self.settings.set_bool(&self.key, on);
        }
    }

    pub fn set_enabled(&self, on: bool) {
        self.state.enabled.set(on);
    }

    pub fn is_enabled(&self) -> bool {
        self.state.enabled.get()
    }

    pub fn element(&self) -> ui::Check {
        let this = self.clone();
        ui::check(self.id.clone(), &self.text, self.state.on.get()).disabled(!self.state.enabled.get()).on_change(move |on, window, _| {
            this.set_selected(on);
            window.refresh();
        })
    }
}

impl RenderOnce for BoundCheck {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        self.element()
    }
}

/// Stores its text (or the number it holds) on every change; does not follow the key.
#[derive(Clone, IntoElement)]
pub struct BoundText {
    state: Entity<InputState>,
    settings: Arc<Settings>,
    key: SharedString,
    /// For a number field, its default.
    number: Option<i32>,
    columns: usize,
    width_at11: Option<f32>,
}

pub fn text(settings: &Arc<Settings>, key: &str, def: &str, cols: usize, window: &mut Window, cx: &mut App) -> BoundText {
    bound_field(settings, key, &settings.get(key, def), cols, None, window, cx)
}

pub fn number(settings: &Arc<Settings>, key: &str, def: i32, cols: usize, window: &mut Window, cx: &mut App) -> BoundText {
    bound_field(settings, key, &settings.get_int(key, def).to_string(), cols, Some(def), window, cx)
}

fn bound_field(settings: &Arc<Settings>, key: &str, value: &str, cols: usize, number: Option<i32>, window: &mut Window, cx: &mut App) -> BoundText {
    let state = cx.new(|cx| {
        let field = ui::field_state(value, window, cx).validate(move |t, _| number.is_none() || number_value(t).is_some_and(|n| n >= 0));
        match number {
            Some(def) => field.placeholder(def.to_string()),
            None => field,
        }
    });
    let (s, k) = (settings.clone(), key.to_string());
    cx.subscribe(&state, move |st, e: &InputEvent, cx| {
        if let InputEvent::Change = e {
            store_text(&s, &k, &st.read(cx).value(), number);
        }
    })
    .detach();
    BoundText { state, settings: settings.clone(), key: SharedString::from(key.to_string()), number, columns: cols, width_at11: None }
}

/// A blank number field stores its default; one that holds no number stores nothing.
fn store_text(s: &Settings, key: &str, text: &str, number: Option<i32>) {
    match number {
        None => s.set(key, text),
        Some(def) => {
            if let Some(n) = if text.trim().is_empty() { Some(def) } else { number_value(text) } {
                s.set_int(key, n);
            }
        }
    }
}

impl BoundText {
    /// `width_at11` wide at 11px, grown as a field grows.
    pub fn sized(mut self, width_at11: f32) -> Self {
        self.width_at11 = Some(width_at11);
        self
    }

    pub fn state(&self) -> &Entity<InputState> {
        &self.state
    }

    pub fn text(&self, cx: &App) -> String {
        self.state.read(cx).value().to_string()
    }

    /// Shown and stored.
    pub fn set_text(&self, text: &str, window: &mut Window, cx: &mut App) {
        let t = text.to_string();
        self.state.update(cx, |s, cx| s.set_value(t, window, cx));
        store_text(&self.settings, &self.key, text, self.number);
    }

    pub fn element(&self, cx: &App) -> Input {
        let f = ui::field(&self.state);
        match self.width_at11 {
            Some(w) => ui::sized(f, w, Growth::Field, cx),
            None => f.w(px(ui::columns_width(self.columns, cx))),
        }
    }
}

impl RenderOnce for BoundText {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        self.element(cx)
    }
}

/// `values[i]` is stored when the i-th radio is chosen.
#[derive(Clone)]
pub struct BoundRadios {
    key: SharedString,
    labels: Rc<Vec<SharedString>>,
    values: Rc<Vec<String>>,
    def: SharedString,
    enabled: Rc<Cell<bool>>,
    settings: Arc<Settings>,
}

pub fn radios(settings: &Arc<Settings>, key: &str, def: &str, values: &[&str], labels: &[&str]) -> BoundRadios {
    BoundRadios {
        key: SharedString::from(key.to_string()),
        labels: Rc::new(labels.iter().map(|l| SharedString::from(l.to_string())).collect()),
        values: Rc::new(values.iter().map(|v| v.to_string()).collect()),
        def: SharedString::from(def.to_string()),
        enabled: Rc::new(Cell::new(true)),
        settings: settings.clone(),
    }
}

impl BoundRadios {
    pub fn len(&self) -> usize {
        self.labels.len()
    }

    pub fn is_empty(&self) -> bool {
        self.labels.is_empty()
    }

    /// Read each time: another page may set the same key.
    pub fn selected(&self) -> Option<usize> {
        let values: Vec<&str> = self.values.iter().take(self.len()).map(String::as_str).collect();
        radio_index(&values, &self.settings.get(&self.key, &self.def))
    }

    pub fn select(&self, i: usize) {
        if self.selected() != Some(i) {
            self.settings.set(&self.key, &self.values[i]);
        }
    }

    pub fn set_enabled(&self, on: bool) {
        self.enabled.set(on);
    }

    pub fn radio(&self, i: usize) -> ui::Check {
        let this = self.clone();
        let id = ElementId::Name(format!("radio:{}:{i}", self.key).into());
        ui::radio(id, &self.labels[i], self.selected() == Some(i)).disabled(!self.enabled.get()).on_change(move |_, window, _| {
            this.select(i);
            window.refresh();
        })
    }

    /// Each radio on a line of its own.
    pub fn parts(&self) -> Vec<Part> {
        (0..self.len())
            .map(|i| {
                let r = self.clone();
                Part::Toggle(build(move |_, _| r.radio(i)))
            })
            .collect()
    }
}

/// A caption over a row of radios standing `between` apart.
pub fn radio_group(caption: &str, between: f32, radios: &BoundRadios) -> Div {
    let g = ui::font_growth();
    let row =
        div().flex().flex_none().items_center().children((0..radios.len()).map(|i| div().flex_none().pl(px(2.)).when(i > 0, |d| d.ml(px(between))).child(radios.radio(i).gap(7.))));
    sections::column(
        0.0,
        [
            sections::caption(caption).h(px(13.0 + 2.0 * g as f32)).flex().items_center().into_any_element(),
            sections::gap(14.0 + (g / 2) as f32).into_any_element(),
            row.into_any_element(),
        ],
    )
}

/// The upright rule between two radio groups on one line.
pub fn group_rule() -> Div {
    div().relative().flex_none().w(px(83.)).h(px(ui::tall(46.))).child(div().absolute().left(px(42.)).top_0().bottom_0().w(px(1.)).bg(palette().border))
}

/// Starts on the last item whose text is the stored one (else the first) and stores each choice;
/// does not follow the key.
#[derive(Clone, IntoElement)]
pub struct BoundCombo {
    state: Entity<ComboState>,
    width: f32,
}

pub fn combo(settings: &Arc<Settings>, key: &str, items: &[&str], def: &str, window: &mut Window, cx: &mut App) -> BoundCombo {
    let current = settings.get(key, def);
    let at = combo_index(items, &current).or((!items.is_empty()).then_some(0));
    let owned: Vec<String> = items.iter().map(|s| s.to_string()).collect();
    let state = cx.new(|cx| ui::combo_state(owned, at, window, cx));
    let (s, k) = (settings.clone(), key.to_string());
    cx.subscribe(&state, move |_, e: &SelectEvent<Vec<ComboItem>>, _| {
        let SelectEvent::Confirm(v) = e;
        if let Some(v) = v {
            s.set(&k, v);
        }
    })
    .detach();
    BoundCombo { state, width: ui::combo_width(items, cx) }
}

impl BoundCombo {
    pub fn element(&self) -> Select<Vec<ComboItem>> {
        ui::combo(&self.state).w(px(self.width))
    }
}

impl RenderOnce for BoundCombo {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        self.element()
    }
}

/// A path field (40 columns, or `width` at 11px when not 0) and the button that picks the path.
#[derive(Clone)]
pub struct PathParts {
    pub field: BoundText,
    pub button_text: SharedString,
    pub folder: bool,
}

#[allow(clippy::too_many_arguments)]
pub fn path(settings: &Arc<Settings>, key: &str, def: &str, folder: bool, button_text: &str, width: f32, window: &mut Window, cx: &mut App) -> PathParts {
    let mut field = text(settings, key, def, 40, window, cx);
    if width > 0.0 {
        field = field.sized(width);
    }
    PathParts { field, button_text: SharedString::from(button_text.to_string()), folder }
}

impl PathParts {
    pub fn button(&self, id: impl Into<ElementId>) -> FlatButton {
        let (field, folder) = (self.field.clone(), self.folder);
        ui::button(id, &self.button_text).on_click(move |_, window, cx| {
            let now = field.text(cx);
            let start = if now.trim().is_empty() { user_home().to_string_lossy().into_owned() } else { now };
            let mut fc = FileChooser::starting_in(&start);
            if folder {
                fc.set_file_selection_mode(SelectionMode::DirectoriesOnly);
            }
            let field = field.clone();
            fc.show_open_dialog(window, cx, move |path, window, cx| {
                if let Some(f) = path {
                    field.set_text(&std::path::absolute(&f).unwrap_or(f).to_string_lossy(), window, cx);
                }
            });
        })
    }

    pub fn row(&self, id: impl Into<ElementId>, cx: &App) -> Div {
        ui::row([self.field.element(cx).into_any_element(), self.button(id).into_any_element()])
    }
}

pub fn path_row(settings: &Arc<Settings>, key: &str, def: &str, folder: bool, button_text: &str, window: &mut Window, cx: &mut App) -> PathParts {
    path(settings, key, def, folder, button_text, 0.0, window, cx)
}

/// The "Override options for this project only" row; its switch follows the key.
pub fn override_row(settings: &Arc<Settings>, key: &str, cx: &App) -> Part {
    let on = Rc::new(Cell::new(settings.get_bool(key, false)));
    let weak = Rc::downgrade(&on);
    let (s, k) = (settings.clone(), key.to_string());
    let guard = Rc::new(follow(settings, key, cx, move |cx| {
        if let Some(on) = weak.upgrade() {
            on.set(s.get_bool(&k, false));
            cx.refresh_windows();
        }
    }));
    let (s, k, state) = (settings.clone(), key.to_string(), on.clone());
    let id = key_id("override", key);
    let draw = build(move |_, _| {
        let _keep = &guard;
        let p = palette();
        let flip = {
            let (s, k, state) = (s.clone(), k.clone(), state.clone());
            move |now: bool, window: &mut Window, _: &mut App| {
                state.set(now);
                s.set_bool(&k, now);
                window.refresh();
            }
        };
        let text_flip = flip.clone();
        let current = state.get();
        div().w_full().pb(px(10.)).child(
            div()
                .relative()
                .w_full()
                .h(px(ui::tall(42.)))
                .bg(p.content)
                .border_1()
                .border_color(p.border)
                .child(div().absolute().left(px(12.)).top_0().bottom_0().flex().items_center().child(small_switch::small_switch(id.clone(), current).on_toggle(flip)))
                .child(
                    div()
                        .absolute()
                        .left(px(46.0 + 2.0 * ui::font_growth() as f32))
                        .right(px(0.))
                        .top_0()
                        .bottom_0()
                        .flex()
                        .items_center()
                        .plain_font()
                        .text_color(p.text)
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| text_flip(!current, window, cx))
                        .child(crate::ui::text(ui::sentence("Override options for this project only"))),
                ),
        )
    });
    Part::Override { on, build: draw }
}

/// A horizontal gap in a [`line()`].
pub fn strut(width: f32) -> AnyElement {
    div().flex_none().w(px(width)).into_any_element()
}

/// Components centred on one line `tall(height)` high.
pub fn line(height: f32, parts: Vec<AnyElement>) -> Div {
    div().flex().flex_none().items_center().h(px(ui::tall(height))).children(parts.into_iter().map(|e| div().flex_none().child(e)))
}

pub fn labelled(label: &str, items: Vec<AnyElement>) -> Div {
    let big = ui::font_growth() > 0;
    let row = div().flex().flex_none().items_center().child(ui::label(label).flex_none().when(big, |l| l.pr(px(10.)))).children(items);
    if big { row } else { row.gap(px(6.)).pl(px(6.)).pt(px(2.)).pb(px(2.)) }
}
