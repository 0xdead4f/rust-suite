//! One interception rule chain with its switch and buttons.

use std::sync::Arc;

use gpui_kit::component::table::TableState;
use gpui_kit::*;
use parking_lot::RwLock;
use rustsuite_core::proxy::{ProxyRule, ProxyServer};
use rustsuite_ui::bridge;
use rustsuite_ui::sections;
use rustsuite_ui::settings::settings_page::BoundCheck;
use rustsuite_ui::ui::{self, Growth, UiFont as _};

use crate::intercept_rule_dialog;
use crate::settings_parts::{self, Cell, Rows};

const COLUMNS: [&str; 5] = ["Enabled", "Operator", "Match type", "Relationship", "Condition"];
const WIDTHS: [f32; 5] = [60.0, 60.0, 96.0, 119.0, 179.0];
const BUTTONS: [&str; 5] = ["Add", "Edit", "Remove", "Up", "Down"];

pub struct InterceptRulesPanel {
    server: Arc<ProxyServer>,
    response: bool,
    on: BoundCheck,
    /// Whether interception was off when the panel was made or the listeners last changed.
    master_off: bool,
    table: Entity<TableState<Rows>>,
}

fn rules(server: &ProxyServer, response: bool) -> &RwLock<Vec<ProxyRule>> {
    if response { &server.response_rules } else { &server.request_rules }
}

impl InterceptRulesPanel {
    pub fn new(server: &Arc<ProxyServer>, response: bool, on: BoundCheck, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (count, cells, me) = (server.clone(), server.clone(), cx.entity().downgrade());
        let opener = me.clone();
        let table = Rows::new(
            &COLUMNS,
            &WIDTHS,
            move || rules(&count, response).read().len(),
            move |r, c| rules(&cells, response).read().get(r).map_or(Cell::Text(String::new()), |x| cell(x, r, c)),
        )
        .on_check(move |r, _, on, _, cx| {
            me.update(cx, |this, cx| {
                if let Some(x) = rules(&this.server, this.response).write().get_mut(r) {
                    x.enabled = on;
                }
                this.server.settings_edited();
                cx.notify();
            })
            .ok();
        })
        .on_open(move |_, window, cx| {
            opener.update(cx, |this, cx| this.edit(window, cx)).ok();
        })
        .into_state(window, cx);
        let poster = bridge::connect(cx, |this: &mut Self, _: Vec<()>, cx| {
            this.master_off = !this.server.options.read().intercepting_enabled;
            cx.notify();
        });
        server.on_listeners_changed(Arc::new(move || poster.post(())));
        let master_off = !server.options.read().intercepting_enabled;
        InterceptRulesPanel { server: server.clone(), response, on, master_off, table }
    }

    pub fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let first = rules(&self.server, self.response).read().is_empty();
        let me = cx.entity().downgrade();
        intercept_rule_dialog::show(None, self.response, first, window, cx, move |r, _, cx| {
            me.update(cx, |this, cx| {
                rules(&this.server, this.response).write().push(r);
                this.server.settings_edited();
                settings_parts::reselect(&this.table, None, cx);
            })
            .ok();
        });
    }

    pub fn edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = settings_parts::selected(&self.table, cx) else { return };
        let Some(existing) = rules(&self.server, self.response).read().get(i).cloned() else { return };
        let me = cx.entity().downgrade();
        intercept_rule_dialog::show(Some(&existing), self.response, i == 0, window, cx, move |r, _, cx| {
            me.update(cx, |this, cx| {
                if let Some(slot) = rules(&this.server, this.response).write().get_mut(i) {
                    *slot = r;
                }
                this.server.settings_edited();
                cx.notify();
            })
            .ok();
        });
    }

    pub fn remove(&mut self, cx: &mut Context<Self>) {
        settings_parts::remove_selected(&self.table, rules(&self.server, self.response), cx);
        self.server.settings_edited();
    }

    fn move_by(&mut self, delta: isize, cx: &mut Context<Self>) {
        settings_parts::move_selected(&self.table, rules(&self.server, self.response), delta, cx);
        self.server.settings_edited();
    }
}

/// The first rule starts the chain, so it has no operator.
fn cell(x: &ProxyRule, r: usize, c: usize) -> Cell {
    match c {
        0 => Cell::Check(x.enabled),
        1 => Cell::Text(if r == 0 { String::new() } else { ui::sentence(&x.boolean_op) }),
        2 => Cell::Text(ui::sentence(&x.match_item)),
        3 => Cell::Text(ui::sentence(&x.relationship)),
        _ => Cell::Text(x.condition.clone()),
    }
}

impl Render for InterceptRulesPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let k = usize::from(self.response);
        let buttons = settings_parts::sized_column(
            vec![
                ui::button_tip(("rule-add", k), "Add", "Add a rule to the chain").on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.add(window, cx))),
                ui::button_tip(("rule-edit", k), "Edit", "Edit the selected rule").on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.edit(window, cx))),
                ui::button_tip(("rule-remove", k), "Remove", "Delete the selected rule").on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.remove(cx))),
                ui::button_tip(("rule-up", k), "Up", "Evaluate the selected rule earlier").on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.move_by(-1, cx))),
                ui::button_tip(("rule-down", k), "Down", "Evaluate the selected rule later").on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.move_by(1, cx))),
            ],
            &BUTTONS,
            cx,
        );
        let note = div().flex_none().plain_font().italic().whitespace_nowrap().text_color(ui::error_red()).child(ui::text(if self.master_off {
            "Master interception is turned off"
        } else {
            ""
        }));
        let switch = ui::sized(div().flex().flex_none().items_center().pt(px(2.)), 700.0, Growth::Field, cx)
            .child(div().flex_none().pl(px(2.)).child(self.on.element()))
            .child(div().flex_none().w(px(7.)))
            .child(note);
        let id = if self.response { "response-rules-table" } else { "request-rules-table" };
        sections::column(
            0.0,
            [
                switch.into_any_element(),
                sections::gap(8.0).into_any_element(),
                sections::beside_table(buttons, settings_parts::table(id, &self.table, 516.0, 150.0)).into_any_element(),
            ],
        )
        .w_full()
    }
}
