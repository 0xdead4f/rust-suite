//! The include and exclude tables of a scope, as URL prefixes or (advanced) as regexes.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::input::InputState;
use gpui_kit::component::table::{Column, DataTable, TableDelegate, TableState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use parking_lot::RwLockWriteGuard;
use rustsuite_core::core::{ProjectOptions, Scope, ScopeListener, ScopeRule, SuiteContext};
use rustsuite_core::ui::{
    ListSelection, PREFIX_NOT_A_URL, SCOPE_ADVANCED_COLUMNS, SCOPE_ADVANCED_WIDTHS, SCOPE_EDIT_REGEX, SCOPE_NO_URL_ON_CLIPBOARD, SCOPE_NO_URLS_IN_FILE, SCOPE_PREFIX_COLUMNS,
    SCOPE_PREFIX_WIDTHS, SCOPE_PROTOCOLS, ScopeCell, add_url, commit_rule, prefix_dialog_ok, prefix_dialog_title, scope_cell, scope_cell_editable, seed_fields,
};

use crate::bridge;
use crate::file_chooser::{FileChooser, read_lines_then};
use crate::sections;
use crate::theme::check_icon::check_icon;
use crate::theme::flat_button::FlatButton;
use crate::theme::{flat_table, palette};
use crate::ui::{self, ComboState, DialogKind, FormRow, UiFont as _};

pub struct ScopeEditor {
    ctx: Arc<SuiteContext>,
    advanced_key: String,
    single: bool,
    advanced: bool,
    simple: [Entity<RulePanel>; 2],
    regex: [Entity<RulePanel>; 2],
    listener: Arc<dyn ScopeListener>,
}

impl ScopeEditor {
    pub fn new(ctx: &Arc<SuiteContext>, scope: &Arc<Scope>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::with_key(ctx, scope, ProjectOptions::SCOPE_ADVANCED, false, window, cx)
    }

    /// An editor for a scope other than the target's. `advanced_key` keeps its own tick; `single`
    /// shows one table of URLs and nothing to exclude.
    pub fn with_key(ctx: &Arc<SuiteContext>, scope: &Arc<Scope>, advanced_key: &str, single: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let advanced = ctx.settings().get_bool(advanced_key, false);
        let mut panel = |include: bool, regex: bool| cx.new(|cx| RulePanel::new(ctx.clone(), scope.clone(), include, regex, window, cx));
        let simple = [panel(true, false), panel(false, false)];
        let regex = [panel(true, true), panel(false, true)];
        let poster = bridge::connect(cx, |this: &mut ScopeEditor, _: Vec<()>, cx| this.refresh(cx));
        let listener: Arc<dyn ScopeListener> = Arc::new(move || {
            poster.post(());
        });
        ctx.add_scope_listener(listener.clone());
        ScopeEditor { ctx: ctx.clone(), advanced_key: advanced_key.to_string(), single, advanced, simple, regex, listener }
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        for p in self.simple.iter().chain(&self.regex) {
            p.update(cx, |p, cx| p.refresh(cx));
        }
        cx.notify();
    }

    fn set_advanced(&mut self, on: bool, cx: &mut Context<Self>) {
        self.advanced = on;
        self.ctx.settings().set_bool(&self.advanced_key, on);
        cx.notify();
    }
}

impl Drop for ScopeEditor {
    fn drop(&mut self) {
        self.ctx.remove_scope_listener(&self.listener);
    }
}

impl Render for ScopeEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity().downgrade();
        let tick = div().id("scope-advanced").flex().items_center().h(px(20.)).pl(px(2.)).map(|d| ui::tooltip(d, "edit the rules as protocol, host, port and file regexes")).child(
            ui::check("scope-advanced-tick", "Use advanced scope control", self.advanced).on_change(move |on, _, cx| {
                let _ = this.update(cx, |v, cx| v.set_advanced(on, cx));
            }),
        );
        let [include, exclude] = if self.advanced { self.regex.clone() } else { self.simple.clone() };
        let body = if self.single {
            include.into_any_element()
        } else {
            sections::column(
                0.0,
                [
                    sections::caption("Include in scope").into_any_element(),
                    sections::gap(10.0).into_any_element(),
                    include.into_any_element(),
                    sections::gap(20.0).into_any_element(),
                    sections::caption("Exclude from scope").into_any_element(),
                    sections::gap(10.0).into_any_element(),
                    exclude.into_any_element(),
                ],
            )
            .into_any_element()
        };
        let gap = 20.0 + ui::font_growth() as f32;
        sections::column(0.0, [tick.into_any_element(), sections::gap(gap).into_any_element(), body])
    }
}

/// True when the press closes the dialog.
type Press = Rc<dyn Fn(&mut Window, &mut App) -> bool>;

/// `done` gets the rule on OK; a prefix that is not a URL is reported and the dialog stays.
fn prefix_dialog(window: &mut Window, cx: &mut App, include: bool, editing: Option<ScopeRule>, done: impl Fn(ScopeRule, &mut Window, &mut App) + 'static) {
    let title = SharedString::from(prefix_dialog_title(include, editing.is_some()));
    let start = editing.as_ref().and_then(|e| e.prefix.clone()).unwrap_or_default();
    let prefix = cx.new(|cx| ui::field_state(&start, window, cx));
    let subdomains = Rc::new(Cell::new(editing.as_ref().is_some_and(|e| e.subdomains)));
    let ok: Press = Rc::new({
        let (title, prefix, subdomains) = (title.clone(), prefix.clone(), subdomains.clone());
        move |window, cx| match prefix_dialog_ok(editing.as_ref(), &prefix.read(cx).value(), subdomains.get()) {
            None => {
                ui::message_dialog(window, cx, DialogKind::Info, title.clone(), PREFIX_NOT_A_URL);
                false
            }
            Some(r) => {
                done(r, window, cx);
                true
            }
        }
    });
    let label_w = ui::text_width("Prefix:", ui::font_size(), false, cx).ceil();
    let width = 32.0 + (label_w + 5.0 + ui::columns_width(ui::FIELD_COLUMNS, cx)).max(ui::text_width("Specify a prefix for URLs you want to match.", ui::font_size(), false, cx));
    let focus = prefix.clone();
    window.open_dialog(cx, move |dialog, _, cx| {
        let paste = {
            let prefix = prefix.clone();
            ui::button_tip("prefix-paste", "Paste URL", "fill the prefix from the clipboard").on_click(move |_, window, cx| {
                if let Some(t) = cx.read_from_clipboard().and_then(|c| c.text()) {
                    let t = rustsuite_core::core::Bytes::trim(&t).to_string();
                    prefix.update(cx, |s, cx| s.set_value(t, window, cx));
                }
            })
        };
        let tick = {
            let subdomains = subdomains.clone();
            ui::check("prefix-subdomains", "Include subdomains", subdomains.get()).on_change(move |on, window, _| {
                subdomains.set(on);
                window.refresh();
            })
        };
        let ok_button = {
            let ok = ok.clone();
            ui::primary_button("prefix-ok", "OK", Some("add the prefix")).on_click(move |_, window, cx| {
                if ok(window, cx) {
                    window.close_dialog(cx);
                }
            })
        };
        let cancel = ui::button("prefix-cancel", "Cancel").on_click(|_, window, cx| window.close_dialog(cx));
        let form = div()
            .flex()
            .flex_col()
            .items_start()
            .child(ui::label("Specify a prefix for URLs you want to match."))
            .child(sections::gap(12.0))
            .child(ui::form(vec![FormRow::new("Prefix:", ui::field(&prefix))], cx))
            .child(sections::gap(10.0))
            .child(tick)
            .child(sections::gap(12.0))
            .child(paste);
        let ok = ok.clone();
        dialog.title(title.clone()).w(px(width)).bg(palette().bg).overlay_closable(false).on_ok(move |_, window, cx| ui::on_close_button(window, cx) || ok(window, cx)).child(
            div().flex().flex_col().plain_font().text_color(palette().text).child(form).child(div().flex().justify_end().gap(px(6.)).pt(px(6.)).child(ok_button).child(cancel)),
        )
    });
    window.defer(cx, move |window, cx| focus.update(cx, |s, cx| s.focus(window, cx)));
}

pub struct RuleModel {
    rules: Vec<ScopeRule>,
    advanced: bool,
    columns: Vec<Column>,
    selection: ListSelection,
    panel: WeakEntity<RulePanel>,
}

impl TableDelegate for RuleModel {
    fn columns_count(&self, _: &App) -> usize {
        self.columns.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.rules.len()
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        self.columns[col_ix].clone()
    }

    fn render_th(&mut self, col_ix: usize, _: &mut Window, _: &mut Context<TableState<Self>>) -> impl IntoElement {
        flat_table::th(("th", col_ix), self.columns[col_ix].name.clone(), None)
    }

    fn render_tr(&mut self, row_ix: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> Stateful<Div> {
        let on = row_ix < self.rules.len() && self.selection.contains(row_ix);
        let panel = self.panel.clone();
        flat_table::tr(("rule", row_ix), row_ix, on.then(ui::selection), cx).on_mouse_down(MouseButton::Left, move |e, _, cx| {
            let (toggle, extend) = (e.modifiers.secondary(cx), e.modifiers.shift);
            let _ = panel.update(cx, |p, cx| p.press_row(row_ix, toggle, extend, cx));
        })
    }

    fn render_td(&mut self, row_ix: usize, col_ix: usize, _: &mut Window, _: &mut Context<TableState<Self>>) -> impl IntoElement {
        let Some(rule) = self.rules.get(row_ix) else { return div().into_any_element() };
        match scope_cell(rule, self.advanced, col_ix) {
            ScopeCell::Tick(on) if scope_cell_editable(rule, self.advanced, col_ix) => {
                let panel = self.panel.clone();
                div()
                    .id(("tick", row_ix * 8 + col_ix))
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_click(move |_, _, cx| {
                        let _ = panel.update(cx, |p, cx| p.toggle(row_ix, col_ix, cx));
                    })
                    .child(check_icon(false, on, true, false))
                    .into_any_element()
            }
            ScopeCell::Tick(on) => flat_table::tick(on).into_any_element(),
            ScopeCell::Text(t) => flat_table::text_cell(t).into_any_element(),
        }
    }
}

pub struct RulePanel {
    ctx: Arc<SuiteContext>,
    scope: Arc<Scope>,
    include: bool,
    advanced: bool,
    table: Entity<TableState<RuleModel>>,
    protocol: Entity<ComboState>,
    host: Entity<InputState>,
    port: Entity<InputState>,
    file: Entity<InputState>,
    /// None once the rules change, as another may be in its place.
    editing_row: Option<usize>,
}

impl RulePanel {
    fn new(ctx: Arc<SuiteContext>, scope: Arc<Scope>, include: bool, advanced: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (names, widths): (&[&str], &[f32]) = if advanced { (&SCOPE_ADVANCED_COLUMNS, &SCOPE_ADVANCED_WIDTHS) } else { (&SCOPE_PREFIX_COLUMNS, &SCOPE_PREFIX_WIDTHS) };
        let columns = names.iter().enumerate().map(|(i, n)| flat_table::column(*n, n, i == 0)).collect();
        let columns = flat_table::exact_widths(columns, widths);
        let rules = if include { scope.include() } else { scope.exclude() };
        let model = RuleModel { rules, advanced, columns, selection: ListSelection::default(), panel: cx.entity().downgrade() };
        let table = cx.new(|cx| TableState::new(model, window, cx).row_selectable(false));
        RulePanel {
            ctx,
            scope,
            include,
            advanced,
            table,
            protocol: cx.new(|cx| ui::combo_state(SCOPE_PROTOCOLS, Some(0), window, cx)),
            host: cx.new(|cx| ui::field_state("", window, cx)),
            port: cx.new(|cx| ui::field_state("", window, cx)),
            file: cx.new(|cx| ui::field_state("", window, cx)),
            editing_row: None,
        }
    }

    fn rules_mut(&self) -> RwLockWriteGuard<'_, Vec<ScopeRule>> {
        if self.include { self.scope.include_mut() } else { self.scope.exclude_mut() }
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.editing_row = None;
        let rules = if self.include { self.scope.include() } else { self.scope.exclude() };
        self.table.update(cx, |t, cx| {
            let d = t.delegate_mut();
            d.rules = rules;
            d.selection.clear();
            t.refresh(cx);
            cx.notify();
        });
        cx.notify();
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.refresh(cx);
        self.ctx.scope_changed();
    }

    fn press_row(&mut self, row: usize, toggle: bool, extend: bool, cx: &mut Context<Self>) {
        self.table.update(cx, |t, cx| {
            let d = t.delegate_mut();
            if row < d.rules.len() {
                d.selection.press(row, toggle, extend);
                cx.notify();
            }
        });
    }

    fn toggle(&mut self, row: usize, col: usize, cx: &mut Context<Self>) {
        {
            let mut rules = self.rules_mut();
            let Some(r) = rules.get_mut(row) else { return };
            if col == 0 {
                r.enabled = !r.enabled;
            } else {
                r.subdomains = !r.subdomains;
            }
        }
        self.changed(cx);
    }

    fn selected(&self, cx: &App) -> Option<usize> {
        self.table.read(cx).delegate().selection.first()
    }

    fn press(&mut self, action: &str, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.entity().downgrade();
        match (action, self.advanced) {
            ("Add", true) => self.commit(window, cx),
            ("Edit", true) => self.begin_edit(window, cx),
            ("Add", false) => prefix_dialog(window, cx, self.include, None, move |r, _, cx| {
                let _ = this.update(cx, |p, cx| {
                    p.rules_mut().push(r);
                    p.changed(cx);
                });
            }),
            ("Edit", false) => {
                let Some(i) = self.selected(cx) else { return };
                let Some(rule) = self.table.read(cx).delegate().rules.get(i).cloned() else { return };
                if !rule.is_prefix() {
                    ui::message_dialog(window, cx, DialogKind::Info, "Edit rule", SCOPE_EDIT_REGEX);
                    return;
                }
                let was = rule.prefix.clone();
                prefix_dialog(window, cx, self.include, Some(rule), move |r, _, cx| {
                    let _ = this.update(cx, |p, cx| {
                        {
                            let mut rules = p.rules_mut();
                            // The scope may have changed in another window while the dialog was
                            // open.
                            match rules.get_mut(i).filter(|slot| slot.prefix == was) {
                                Some(slot) => *slot = r,
                                None => rules.push(r),
                            }
                        }
                        p.changed(cx);
                    });
                });
            }
            ("Remove", _) => {
                let rows = self.table.read(cx).delegate().selection.rows();
                {
                    let mut rules = self.rules_mut();
                    for &i in rows.iter().rev() {
                        if i < rules.len() {
                            rules.remove(i);
                        }
                    }
                }
                self.changed(cx);
            }
            ("Paste URL", _) => {
                let text = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
                let added = add_url(&mut self.rules_mut(), &text);
                if added {
                    self.changed(cx);
                } else {
                    ui::message_dialog(window, cx, DialogKind::Info, "Paste URL", SCOPE_NO_URL_ON_CLIPBOARD);
                }
            }
            ("Load ...", _) => {
                let mut fc = FileChooser::new();
                fc.set_dialog_title("Load URLs");
                fc.show_open_dialog(window, cx, move |path, window, cx| {
                    let Some(path) = path else { return };
                    let _ = this.update(cx, |_, cx| read_lines_then(path, window, cx, |p: &mut RulePanel, read, window, cx| p.load(read, window, cx)));
                });
            }
            _ => {}
        }
    }

    fn load(&mut self, read: Result<Vec<String>, String>, window: &mut Window, cx: &mut Context<Self>) {
        let lines = match read {
            Ok(lines) => lines,
            Err(msg) => {
                ui::message_dialog(window, cx, DialogKind::Warning, "Load URLs", format!("Could not read the file: {msg}"));
                return;
            }
        };
        let added = {
            let mut rules = self.rules_mut();
            lines.iter().filter(|l| add_url(&mut rules, l)).count()
        };
        if added > 0 {
            self.changed(cx);
        } else {
            ui::message_dialog(window, cx, DialogKind::Info, "Load URLs", SCOPE_NO_URLS_IN_FILE);
        }
    }

    fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let protocol = self.protocol.read(cx).selected_value().map(|v| v.to_string()).unwrap_or_else(|| SCOPE_PROTOCOLS[0].to_string());
        let (host, port, file) = (self.host.read(cx).value().to_string(), self.port.read(cx).value().to_string(), self.file.read(cx).value().to_string());
        {
            let mut rules = self.rules_mut();
            let editing = self.editing_row.and_then(|i| rules.get(i).cloned());
            let r = commit_rule(editing.as_ref(), &protocol, &host, &port, &file);
            match self.editing_row.filter(|&i| i < rules.len()) {
                Some(i) => rules[i] = r,
                None => rules.push(r),
            }
        }
        for f in [&self.host, &self.port, &self.file] {
            f.update(cx, |s, cx| s.set_value("", window, cx));
        }
        self.changed(cx);
    }

    fn begin_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.selected(cx) else { return };
        let Some(rule) = self.table.read(cx).delegate().rules.get(i).cloned() else { return };
        let seed = seed_fields(&rule);
        if let Some(at) = seed.protocol.and_then(|p| SCOPE_PROTOCOLS.iter().position(|x| *x == p)) {
            self.protocol.update(cx, |s, cx| s.set_selected_index(Some(gpui_kit::component::IndexPath::new(at)), window, cx));
        }
        for (field, text) in [(&self.host, seed.host), (&self.port, seed.port), (&self.file, seed.file)] {
            if let Some(t) = text {
                field.update(cx, |s, cx| s.set_value(t, window, cx));
            }
        }
        self.editing_row = Some(i);
        cx.notify();
    }

    fn entry(&self, cx: &App) -> Div {
        let fs = ui::font_size();
        let widest = SCOPE_PROTOCOLS.iter().map(|p| ui::text_width(&ui::sentence(p), fs, false, cx)).fold(0.0, f32::max);
        let field_w = ui::columns_width(ui::FIELD_COLUMNS, cx);
        let tipped = |id: &'static str, tip: &'static str| div().id(id).flex_none().map(|d| ui::tooltip(d, tip));
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(px(5.))
            .gap_y(px(2.))
            .pl(px(5.))
            .pt(px(2.))
            .pb(px(2.))
            .child(ui::label("New rule:"))
            // As wide as its longest item and its 20px arrow.
            .child(tipped("rule-protocol", "choose the protocol to match").w(px(widest + 36.0)).child(ui::combo(&self.protocol)))
            .child(tipped("rule-host", "hostname regex or IP range to match (leave blank to match any)").w(px(field_w)).child(ui::field(&self.host)))
            .child(tipped("rule-port", "port regex to match (leave blank to match any)").child(ui::short_field(&self.port, cx)))
            .child(tipped("rule-file", "file regex to match (leave blank to match any)").w(px(field_w)).child(ui::field(&self.file)))
    }
}

impl Render for RulePanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let labels = [if self.editing_row.is_some() { "Update" } else { "Add" }, "Edit", "Remove", "Paste URL", "Load ..."];
        let tips =
            ["add the item", "edit the selected item", "remove the selected item", "add the URL on the clipboard as an item", "add every URL listed in a file, one per line"];
        let actions = ["Add", "Edit", "Remove", "Paste URL", "Load ..."];
        let width = ui::sized_alike(97.0, &labels, true, cx);
        let buttons: Vec<FlatButton> = (0..5)
            .map(|i| {
                let action = actions[i];
                ui::button_tip(("rule-button", i), labels[i], tips[i])
                    .w(px(width))
                    .h(px(ui::tall(22.)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.press(action, window, cx)))
            })
            .collect();
        let id = ElementId::from(("scope-rules", cx.entity_id().as_u64() as usize));
        let table = sections::with_arrow(id, ui::table_box(flat_table::style(DataTable::new(&self.table))), 540.0, 150.0);
        div().flex().flex_col().gap(px(5.)).child(sections::beside_table(ui::button_column(buttons), table)).when(self.advanced, |d| d.child(self.entry(cx)))
    }
}
