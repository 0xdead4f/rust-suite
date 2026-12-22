//! The Payloads pane: a chooser of payload sets and the set in front.

use std::collections::BTreeMap;
use std::sync::Arc;

use gpui_kit::component::IndexPath;
use gpui_kit::component::select::SelectEvent;
use gpui_kit::*;
use parking_lot::Mutex;
use rustsuite_core::intruder::{self as model, AttackType, Config};
use rustsuite_ui::sections;
use rustsuite_ui::theme::palette;
use rustsuite_ui::ui::{self, ComboItem, ComboState};

use crate::PositionsPanel;
use crate::payload_set::PayloadSet;

pub const MAX_SETS: usize = 8;

pub(crate) fn label_width(cx: &App) -> f32 {
    ui::column(96., "Payload position:", false, cx)
}

/// The panel's part of an attack configuration, read when it is wanted and on any thread: the lists
/// may be long.
#[derive(Clone)]
pub(crate) struct PayloadsConfig {
    chosen: usize,
    sets: Vec<Arc<Mutex<model::PayloadSet>>>,
}

impl PayloadsConfig {
    pub(crate) fn capture(&self) -> BTreeMap<String, String> {
        let mut m = BTreeMap::from([("set".to_string(), self.chosen.to_string())]);
        for (i, s) in self.sets.iter().enumerate() {
            model::payload_set_config(&mut s.lock(), &mut Config::Out(&mut m), &format!("{i}/"));
        }
        m
    }
}

pub struct PayloadsPanel {
    sets: Vec<Entity<PayloadSet>>,
    set_combo: Entity<ComboState>,
    items: Vec<String>,
    chosen: usize,
    shown: usize,
    attack: AttackType,
    positions: i32,
    active: usize,
}

impl PayloadsPanel {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let sets: Vec<Entity<PayloadSet>> = (0..MAX_SETS)
            .map(|i| {
                let set = cx.new(|cx| PayloadSet::new(i, window, cx));
                cx.subscribe(&set, |v: &mut Self, _, _: &crate::Changed, cx| v.refresh_counts(cx)).detach();
                set
            })
            .collect();
        let set_combo = cx.new(|cx| ui::combo_state(Vec::<String>::new(), None, window, cx));
        cx.subscribe(&set_combo, |v: &mut Self, _, e: &SelectEvent<Vec<ComboItem>>, cx| {
            let SelectEvent::Confirm(Some(value)) = e else { return };
            if let Some(i) = v.items.iter().position(|s| s.as_str() == value.as_ref()) {
                v.chose(i, cx);
            }
        })
        .detach();
        let mut v = PayloadsPanel { sets, set_combo, items: Vec::new(), chosen: 0, shown: 0, attack: AttackType::Sniper, positions: 0, active: 1 };
        v.set_attack(AttackType::Sniper, 0, window, cx);
        v
    }

    /// The attack type, the number of positions and the values they mark, which some payload types
    /// make their payloads from.
    pub fn follow(&mut self, positions: &Entity<PositionsPanel>, window: &mut Window, cx: &mut Context<Self>) {
        let (attack, marked) = positions.read_with(cx, |p, cx| (p.attack_type(), p.marked_text(cx)));
        let base = model::original_values(&marked);
        for s in &self.sets {
            s.read(cx).set_base(base.clone());
        }
        self.set_attack(attack, model::position_count(&marked), window, cx);
    }

    pub fn set_attack(&mut self, attack: AttackType, positions: i32, window: &mut Window, cx: &mut Context<Self>) {
        self.attack = attack;
        self.positions = positions;
        self.active = (attack.set_count(positions).max(1) as usize).min(MAX_SETS);
        let keep = self.chosen.min(self.active - 1);
        self.items = if positions == 0 {
            // Nothing is marked yet, so say so rather than offering set 1.
            vec!["No payload positions configured".to_string()]
        } else if self.active == 1 {
            // One set shared by every position is named for what it does.
            vec!["All payload positions".to_string()]
        } else {
            (1..=self.active).map(|i| i.to_string()).collect()
        };
        self.chosen = if positions == 0 { 0 } else { keep };
        if positions > 0 {
            self.shown = keep;
        }
        let (items, chosen) = (self.items.iter().map(ComboItem::new).collect(), self.chosen);
        self.set_combo.update(cx, |s, cx| {
            s.set_items(items, window, cx);
            s.set_selected_index(Some(IndexPath::new(chosen)), window, cx);
        });
        self.refresh_counts(cx);
    }

    pub fn select_set(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index < self.items.len() {
            self.set_combo.update(cx, |s, cx| s.set_selected_index(Some(IndexPath::new(index)), window, cx));
            self.chose(index, cx);
        }
    }

    fn chose(&mut self, index: usize, cx: &mut Context<Self>) {
        self.chosen = index;
        if self.positions > 0 {
            self.shown = index;
            self.refresh_counts(cx);
        }
    }

    pub fn active_sets(&self) -> Vec<Entity<PayloadSet>> {
        self.sets[..self.active].to_vec()
    }

    pub(crate) fn config(&self, cx: &App) -> PayloadsConfig {
        PayloadsConfig { chosen: self.chosen, sets: self.sets.iter().map(|s| s.read(cx).model().clone()).collect() }
    }

    pub fn capture(&self, cx: &App) -> BTreeMap<String, String> {
        self.config(cx).capture()
    }

    /// Call [`Self::follow`] or [`Self::set_attack`] first: it decides how many sets there are.
    pub fn apply(&mut self, m: &BTreeMap<String, String>, window: &mut Window, cx: &mut Context<Self>) {
        for (i, s) in self.sets.iter().enumerate() {
            s.update(cx, |s, cx| s.apply(&format!("{i}/"), m, window, cx));
        }
        if let Some(i) = m.get("set").and_then(|s| s.parse::<usize>().ok()) {
            self.select_set(i, window, cx);
        }
        self.refresh_counts(cx);
    }

    fn refresh_counts(&mut self, cx: &mut Context<Self>) {
        let c = self.sets[self.shown].read(cx).count();
        let payloads = if c < 0 { "unknown".to_string() } else { c.to_string() };
        let sizes: Vec<i32> = self.sets[..self.active].iter().map(|s| s.read(cx).count().max(0)).collect();
        let requests = self.attack.request_count(self.positions, &sizes).to_string();
        self.sets[self.shown].update(cx, |s, cx| {
            s.counts = [payloads.into(), requests.into()];
            cx.notify();
        });
        cx.notify();
    }
}

impl Render for PayloadsPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let combo =
            ui::tooltip(div().id("payload-set-combo").w_full(), ui::tip("Choose the payload set to configure; the attack type determines the number of payload sets available"))
                .child(ui::combo(&self.set_combo));
        let top = div().w_full().pt(px(10.)).pl(px(10.)).pb(px(5.)).pr(px(10.)).child(ui::labelled("Payload position:", label_width(cx), combo, 22.));
        let column = sections::column(0., [sections::fill(top).into_any_element(), sections::fill(div().child(self.sets[self.shown].clone())).into_any_element()]);
        div().size_full().bg(palette().bg).child(ui::scroll_column("payloads-column", column.w_full().bg(palette().bg)))
    }
}
