//! The resource pool chooser: pick an existing pool, or describe a new one.

use std::collections::BTreeMap;
use std::sync::Arc;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::table::{Column, TableDelegate, TableState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rustsuite_core::core::{DelayMode, ResourcePool};
use rustsuite_core::ui::{NewPoolForm, POOL_COLUMNS, POOL_WIDTHS, create_pool, existing_concurrency, existing_pool, pool_cells, pool_intro};

use crate::bridge;
use crate::sections;
use crate::theme::check_icon::check_icon;
use crate::theme::{flat_table, palette};
use crate::ui::{self, Growth, UiFont as _};

pub struct PoolRows {
    rows: Vec<[String; 6]>,
    columns: Vec<Column>,
    selected: Option<usize>,
    panel: WeakEntity<ResourcePoolPanel>,
}

impl PoolRows {
    fn read() -> Vec<[String; 6]> {
        ResourcePool::all().iter().map(|p| pool_cells(p)).collect()
    }
}

impl TableDelegate for PoolRows {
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

    // The radio says which pool is chosen; the row itself is not tinted.
    fn render_tr(&mut self, row_ix: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> Stateful<Div> {
        let panel = self.panel.clone();
        flat_table::tr(("pool", row_ix), row_ix, None, cx).on_mouse_down(MouseButton::Left, move |_, _, cx| {
            let _ = panel.update(cx, |p, cx| p.choose_row(row_ix, cx));
        })
    }

    fn render_td(&mut self, row_ix: usize, col_ix: usize, _: &mut Window, _: &mut Context<TableState<Self>>) -> impl IntoElement {
        let Some(row) = self.rows.get(row_ix) else { return div().into_any_element() };
        if col_ix == 0 {
            return div().size_full().flex().items_center().justify_center().child(check_icon(true, self.selected == Some(row_ix), true, false)).into_any_element();
        }
        flat_table::text_cell(row[col_ix - 1].clone()).into_any_element()
    }
}

pub struct ResourcePoolPanel {
    what: String,
    use_existing: bool,
    table: Entity<TableState<PoolRows>>,
    name: Entity<InputState>,
    limit_concurrent: bool,
    concurrent: Entity<InputState>,
    delay_on: bool,
    delay_ms: Entity<InputState>,
    delay_mode: DelayMode,
    increment_ms: Entity<InputState>,
    throttle_on: bool,
    throttle_429: bool,
    throttle_503: bool,
    throttle_other: bool,
    other_codes: Entity<InputState>,
}

impl ResourcePoolPanel {
    /// `what` runs in the pool, as the opening line names it: "task" or "attack".
    pub fn new(what: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let columns = POOL_COLUMNS.iter().zip(POOL_WIDTHS).enumerate().map(|(i, (n, w))| flat_table::column(*n, n, i == 0).width(px(ui::em(w))).min_width(px(24.))).collect();
        let rows = PoolRows::read();
        let selected = (!rows.is_empty()).then_some(0);
        let model = PoolRows { rows, columns, selected, panel: cx.entity().downgrade() };
        let table = cx.new(|cx| TableState::new(model, window, cx).row_selectable(false));
        let poster = bridge::connect(cx, |this: &mut ResourcePoolPanel, _: Vec<()>, cx| this.reload(cx));
        ResourcePool::add_listener(Arc::new(move || poster.post(())));
        let field = |window: &mut Window, cx: &mut Context<Self>| {
            let f = cx.new(|cx| ui::field_state("", window, cx));
            // Typing into the new pool's form chooses it.
            cx.subscribe(&f, |this: &mut ResourcePoolPanel, _, e: &InputEvent, cx| {
                match e {
                    InputEvent::Focus => this.use_existing = false,
                    InputEvent::Change => {}
                    _ => return,
                }
                cx.notify();
            })
            .detach();
            f
        };
        ResourcePoolPanel {
            what: what.to_string(),
            use_existing: true,
            table,
            name: field(window, cx),
            limit_concurrent: false,
            concurrent: field(window, cx),
            delay_on: false,
            delay_ms: field(window, cx),
            delay_mode: DelayMode::Fixed,
            increment_ms: field(window, cx),
            throttle_on: false,
            throttle_429: true,
            throttle_503: false,
            throttle_other: false,
            other_codes: field(window, cx),
        }
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let rows = PoolRows::read();
        self.table.update(cx, |t, cx| {
            let d = t.delegate_mut();
            let sel = d.selected.filter(|&s| s < rows.len());
            d.selected = sel.or((!rows.is_empty()).then_some(0));
            d.rows = rows;
            t.refresh(cx);
            cx.notify();
        });
        cx.notify();
    }

    fn choose_row(&mut self, row: usize, cx: &mut Context<Self>) {
        self.table.update(cx, |t, cx| {
            let d = t.delegate_mut();
            if row < d.rows.len() {
                d.selected = Some(row);
                cx.notify();
            }
        });
    }

    fn selected_row(&self, cx: &App) -> Option<usize> {
        self.table.read(cx).delegate().selected
    }

    fn form(&self, cx: &App) -> NewPoolForm {
        let text = |s: &Entity<InputState>| s.read(cx).value().to_string();
        NewPoolForm {
            name: text(&self.name),
            limit_concurrent: self.limit_concurrent,
            concurrent: text(&self.concurrent),
            delay_on: self.delay_on,
            delay_ms: text(&self.delay_ms),
            delay_mode: self.delay_mode,
            increment_ms: text(&self.increment_ms),
            throttle_on: self.throttle_on,
            throttle_429: self.throttle_429,
            throttle_503: self.throttle_503,
            throttle_other: self.throttle_other,
            other_codes: text(&self.other_codes),
        }
    }

    /// Creating a new pool registers it for other tasks, and the panel then shows it as the chosen
    /// existing one.
    pub fn selected(&mut self, cx: &mut Context<Self>) -> Arc<ResourcePool> {
        if self.use_existing {
            return existing_pool(self.selected_row(cx));
        }
        let (pool, row) = create_pool(&self.form(cx));
        self.use_existing = true;
        self.reload(cx);
        if let Some(r) = row {
            self.choose_row(r, cx);
        }
        pool
    }

    pub fn concurrency(&self, cx: &App) -> i32 {
        if self.use_existing { existing_concurrency(self.selected_row(cx)) } else { self.form(cx).concurrency() }
    }

    /// The form, for a saved attack configuration. The pool picked in the table is not kept.
    pub fn capture(&self, cx: &App) -> BTreeMap<String, String> {
        let text = |s: &Entity<InputState>| s.read(cx).value().to_string();
        let mode = match self.delay_mode {
            DelayMode::Fixed => "fixed",
            DelayMode::Random => "random",
            DelayMode::Increment => "increment",
        };
        [
            ("existing", self.use_existing.to_string()),
            ("name", text(&self.name)),
            ("limit", self.limit_concurrent.to_string()),
            ("concurrent", text(&self.concurrent)),
            ("delay", self.delay_on.to_string()),
            ("delayMs", text(&self.delay_ms)),
            ("mode", mode.to_string()),
            ("incrementMs", text(&self.increment_ms)),
            ("throttle", self.throttle_on.to_string()),
            ("429", self.throttle_429.to_string()),
            ("503", self.throttle_503.to_string()),
            ("other", self.throttle_other.to_string()),
            ("otherCodes", text(&self.other_codes)),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect()
    }

    /// A key the state lacks leaves its control as it is.
    pub fn apply(&mut self, state: &BTreeMap<String, String>, window: &mut Window, cx: &mut Context<Self>) {
        let flag = |key: &str, v: &mut bool| {
            if let Some(s) = state.get(key) {
                *v = s == "true";
            }
        };
        flag("existing", &mut self.use_existing);
        flag("limit", &mut self.limit_concurrent);
        flag("delay", &mut self.delay_on);
        flag("throttle", &mut self.throttle_on);
        flag("429", &mut self.throttle_429);
        flag("503", &mut self.throttle_503);
        flag("other", &mut self.throttle_other);
        match state.get("mode").map(String::as_str) {
            Some("fixed") => self.delay_mode = DelayMode::Fixed,
            Some("random") => self.delay_mode = DelayMode::Random,
            Some("increment") => self.delay_mode = DelayMode::Increment,
            _ => {}
        }
        let fields = [("name", &self.name), ("concurrent", &self.concurrent), ("delayMs", &self.delay_ms), ("incrementMs", &self.increment_ms), ("otherCodes", &self.other_codes)];
        for (key, field) in fields {
            if let Some(s) = state.get(key)
                && field.read(cx).value() != s.as_str()
            {
                let s = s.clone();
                field.update(cx, |f, cx| f.set_value(s, window, cx));
            }
        }
        cx.notify();
    }
}

/// With `picks`, the change also chooses "Create new resource pool".
fn change(this: WeakEntity<ResourcePoolPanel>, f: impl Fn(&mut ResourcePoolPanel, bool) + 'static, picks: bool) -> impl Fn(bool, &mut Window, &mut App) + 'static {
    move |on, _, cx| {
        let _ = this.update(cx, |v, cx| {
            f(v, on);
            if picks {
                v.use_existing = false;
            }
            cx.notify();
        });
    }
}

fn boxed(control: ui::Check) -> Div {
    div().flex().flex_none().items_center().pl(px(2.)).h(px(ui::tall(20.))).child(control)
}

fn indent(e: impl IntoElement) -> Div {
    div().flex().pl(px(14.)).child(e)
}

/// The field stands 204px into the column whatever the label's length.
fn lead(control: ui::Check, indent: f32, field: AnyElement, unit: Option<&str>) -> Div {
    let inset = (indent - 2.0).max(0.0);
    let width = 204.0 + (10.5 * ui::font_growth() as f32).round() - inset;
    div()
        .flex()
        .items_center()
        .pl(px(inset))
        .child(div().flex().flex_none().items_center().w(px(width)).h(px(ui::tall(22.))).pl(px(2.)).child(control))
        .child(field)
        .when_some(unit, |d, u| d.child(div().w(px(10.))).child(div().plain_font().text_color(palette().text).child(crate::ui::text(u.to_string()))))
}

impl Render for ResourcePoolPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette();
        let g = ui::font_growth() as f32;
        let this = cx.entity().downgrade();
        let set = |f: fn(&mut ResourcePoolPanel, bool), picks: bool| change(this.clone(), f, picks);
        let number = |s: &Entity<InputState>, enabled: bool| {
            let f = if enabled { ui::field(s) } else { ui::disabled_field(s) };
            ui::sized(f, 64.0, Growth::Field, cx).into_any_element()
        };
        let (d, t) = (self.delay_on, self.throttle_on);
        let mode = |m: DelayMode| {
            change(
                this.clone(),
                move |v: &mut ResourcePoolPanel, on: bool| {
                    if on {
                        v.delay_mode = m;
                    }
                },
                false,
            )
        };
        let table = div().w_full().h(px(254.0 + 40.0 * g)).border_1().border_color(ui::grid()).bg(p.content).child(flat_table::wide(&self.table, cx));
        let name_row = div()
            .flex()
            .items_center()
            .gap(px(5.))
            .w_full()
            .h(px(ui::tall(22.)))
            .child(ui::label("Name:").flex_none())
            .child(div().flex_1().min_w_0().child(ui::field(&self.name)));
        let codes = if t && self.throttle_other { ui::field(&self.other_codes) } else { ui::disabled_field(&self.other_codes) };
        let parts: Vec<AnyElement> = vec![
            sections::text(&pool_intro(&self.what)).into_any_element(),
            sections::gap(15.0).into_any_element(),
            boxed(ui::radio("pool-existing", "Use existing resource pool", self.use_existing).on_change(set(|v, _| v.use_existing = true, false))).into_any_element(),
            sections::gap(10.0).into_any_element(),
            table.into_any_element(),
            sections::gap(10.0).into_any_element(),
            boxed(ui::radio("pool-new", "Create new resource pool", !self.use_existing).on_change(set(|v, _| v.use_existing = false, false))).into_any_element(),
            sections::gap(10.0).into_any_element(),
            name_row.into_any_element(),
            sections::gap(5.0).into_any_element(),
            lead(
                ui::check("pool-limit", "Maximum concurrent requests:", self.limit_concurrent).on_change(set(|v, on| v.limit_concurrent = on, true)),
                0.0,
                number(&self.concurrent, self.limit_concurrent),
                None,
            )
            .into_any_element(),
            sections::gap(5.0).into_any_element(),
            lead(ui::check("pool-delay", "Delay between requests:", d).on_change(set(|v, on| v.delay_on = on, true)), 0.0, number(&self.delay_ms, d), Some("milliseconds"))
                .into_any_element(),
            sections::gap(5.0).into_any_element(),
            indent(boxed(ui::radio("pool-fixed", "Fixed", self.delay_mode == DelayMode::Fixed).disabled(!d).on_change(mode(DelayMode::Fixed)))).into_any_element(),
            sections::gap(5.0).into_any_element(),
            indent(boxed(ui::radio("pool-random", "With random variations", self.delay_mode == DelayMode::Random).disabled(!d).on_change(mode(DelayMode::Random))))
                .into_any_element(),
            sections::gap(5.0).into_any_element(),
            lead(
                ui::radio("pool-increment", "Increase delay in increments of", self.delay_mode == DelayMode::Increment).disabled(!d).on_change(mode(DelayMode::Increment)),
                16.0,
                number(&self.increment_ms, d && self.delay_mode == DelayMode::Increment),
                Some("milliseconds"),
            )
            .into_any_element(),
            sections::gap(5.0).into_any_element(),
            boxed(ui::check("pool-throttle", "Automatic throttling", t).on_change(set(|v, on| v.throttle_on = on, true))).into_any_element(),
            sections::gap(10.0).into_any_element(),
            indent(boxed(ui::check("pool-429", "429", self.throttle_429).disabled(!t).on_change(set(|v, on| v.throttle_429 = on, false)))).into_any_element(),
            sections::gap(10.0).into_any_element(),
            indent(boxed(ui::check("pool-503", "503", self.throttle_503).disabled(!t).on_change(set(|v, on| v.throttle_503 = on, false)))).into_any_element(),
            sections::gap(9.0).into_any_element(),
            indent(boxed(ui::check("pool-other", "Other", self.throttle_other).disabled(!t).on_change(set(|v, on| v.throttle_other = on, false)))).into_any_element(),
            ui::label("CSV format (e.g. 504,505)").pl(px(34.)).into_any_element(),
            sections::gap(2.0).into_any_element(),
            div().flex().pl(px(32.)).child(ui::sized(codes, 214.0, Growth::Field, cx)).into_any_element(),
        ];
        let column = div()
            .flex()
            .flex_col()
            .items_start()
            .w_full()
            .pt(px(15.))
            .pl(px(10.))
            .pb(px(5.))
            .pr(px(10.))
            .bg(p.bg)
            .children(parts.into_iter().map(|e| div().w_full().flex().child(e)));
        div().size_full().bg(p.bg).child(ui::scroll_column("resource-pool-page", column))
    }
}
