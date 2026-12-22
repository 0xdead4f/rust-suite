//! Adds or edits one interception rule.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::component::IndexPath;
use gpui_kit::component::select::SelectEvent;
use gpui_kit::*;
use rustsuite_core::core::Bytes;
use rustsuite_core::proxy::ProxyRule;
use rustsuite_ui::ui::{self, ComboItem, ComboState, FormRow, OptionDialog};

const OPERATORS: [&str; 2] = ["and", "or"];

fn at(items: &[&str], value: &str) -> Option<usize> {
    items.iter().position(|i| *i == value).or((!items.is_empty()).then_some(0))
}

/// `first` says the rule starts the chain, so it has no operator to join it to anything.
pub fn show(existing: Option<&ProxyRule>, response: bool, first: bool, window: &mut Window, cx: &mut App, done: impl Fn(ProxyRule, &mut Window, &mut App) + 'static) {
    let is_new = existing.is_none();
    let r = existing.cloned().unwrap_or_default();
    let items: &'static [&'static str] = if response { &ProxyRule::RESPONSE_ITEMS } else { &ProxyRule::REQUEST_ITEMS };
    let rels = Rc::new(Cell::new(ProxyRule::relationships_for(&r.match_item, response)));
    let op = cx.new(|cx| ui::combo_state(OPERATORS, at(&OPERATORS, &r.boolean_op), window, cx));
    let item = cx.new(|cx| ui::combo_state(items.iter().copied(), at(items, &r.match_item), window, cx));
    let rel = cx.new(|cx| ui::combo_state(rels.get().iter().copied(), at(rels.get(), &r.relationship), window, cx));
    let condition = cx.new(|cx| ui::field_state(&r.condition, window, cx));
    let enabled = Rc::new(Cell::new(ProxyRule::takes_condition(&r.match_item)));

    let (to_rel, to_rels, to_cond, to_enabled) = (rel.clone(), rels.clone(), condition.clone(), enabled.clone());
    window
        .subscribe(&item, cx, move |_, e: &SelectEvent<Vec<ComboItem>>, window, cx| {
            let SelectEvent::Confirm(Some(chosen)) = e else { return };
            let now = ProxyRule::relationships_for(chosen, response);
            to_rels.set(now);
            to_rel.update(cx, |s, cx| {
                s.set_items(now.iter().map(|t| ComboItem::new(*t)).collect(), window, cx);
                s.set_selected_index((!now.is_empty()).then(|| IndexPath::new(0)), window, cx);
            });
            to_enabled.set(ProxyRule::takes_condition(chosen));
            if !to_enabled.get() {
                to_cond.update(cx, |s, cx| s.set_value("", window, cx));
            }
        })
        .detach();

    let title = if is_new { "Add interception rule" } else { "Edit interception rule" };
    let body = (op.clone(), item.clone(), rel.clone(), condition.clone(), enabled.clone());
    let done = Rc::new(done);
    OptionDialog::new(title).buttons(&["OK", "Cancel"]).show(
        window,
        cx,
        move |_, cx| {
            let (op, item, rel, condition, enabled) = &body;
            let natural = |state: &Entity<ComboState>, values: &[&str], disabled: bool| div().w(px(ui::combo_width(values, cx))).child(ui::combo(state).disabled(disabled));
            let condition = if enabled.get() { ui::field(condition) } else { ui::disabled_field(condition) };
            let form = ui::form(
                vec![
                    FormRow::natural("Boolean operator:", natural(op, &OPERATORS, first)),
                    FormRow::natural("Match type:", natural(item, items, false)),
                    FormRow::natural("Relationship:", natural(rel, rels.get(), false)),
                    FormRow::new("Condition:", condition.id("rule-condition")),
                ],
                cx,
            );
            div().pt(px(10.)).pl(px(12.)).pb(px(10.)).pr(px(12.)).child(form).into_any_element()
        },
        move |answer, window, cx| {
            if answer != Some(0) {
                return;
            }
            let chosen = |s: &Entity<ComboState>| s.read(cx).selected_value().map(|v| v.to_string()).unwrap_or_default();
            let mut out = r.clone();
            out.boolean_op = if first { "or".into() } else { chosen(&op) };
            out.match_item = chosen(&item);
            out.relationship = chosen(&rel);
            out.condition = if enabled.get() { Bytes::trim(&condition.read(cx).value()).to_string() } else { String::new() };
            if is_new {
                out.enabled = true;
            }
            let done = done.clone();
            window.defer(cx, move |window, cx| done(out, window, cx));
        },
    );
}
