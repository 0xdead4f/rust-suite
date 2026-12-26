//! The passive scan: what of the traffic it reads, and which rules it reads it with.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::table::TableState;
use gpui_kit::*;
use rustsuite_core::core::{Settings, SuiteContext};
use rustsuite_core::scanner::passive::{PassiveScanner, RULES, Rule};
use rustsuite_core::scanner::{Maturity, Threshold};
use rustsuite_ui::settings::rows_table::{Cell, Rows, reselect, table};
use rustsuite_ui::theme::palette;
use rustsuite_ui::ui::{self, UiFont as _};
use rustsuite_ui::{bridge, sections};

const ABOUT: &str = "These rules only read what the Proxy, the Repeater and the crawler send and receive, and put what they find in the Issue tab. \
    A rule set to Low finds more, and more that is none. The choice on a heading goes for every rule listed under it.";
/// In the order of their columns, the first of which is [`FIRST`].
const CHOICES: [Option<Threshold>; 4] = [None, Some(Threshold::Low), Some(Threshold::Medium), Some(Threshold::High)];
const FIRST: usize = 2;

/// A rule, or the heading of some. What is chosen on it goes for all of its rules.
struct Line {
    heading: Option<&'static str>,
    rules: Vec<&'static Rule>,
}

impl Line {
    fn cell(&self, column: usize, settings: &Settings) -> Cell {
        match (column, self.heading) {
            (0, Some(heading)) => Cell::Heading(heading.into()),
            (0, None) => Cell::Text(self.rules[0].name.into()),
            (1, Some(_)) => Cell::Text(String::new()),
            (1, None) => Cell::Text(self.rules[0].id.to_string()),
            _ => Cell::Radio(self.rules.iter().all(|r| r.threshold(settings) == CHOICES[column - FIRST])),
        }
    }
}

/// The rules that hold `filter`, under the headings of how well tried they are.
fn list(filter: &str) -> Vec<Line> {
    let filter = filter.trim().to_lowercase();
    let mut lines = Vec::new();
    for (maturity, heading) in [(Maturity::Release, "Release"), (Maturity::Beta, "Beta, off unless you turn them on"), (Maturity::Alpha, "Alpha, off unless you turn them on")] {
        let holds = |r: &&&Rule| r.maturity == maturity && (r.name.to_lowercase().contains(&filter) || r.id.to_string().contains(&filter));
        let mut rules: Vec<&'static Rule> = RULES.iter().filter(holds).copied().collect();
        if rules.is_empty() {
            continue;
        }
        rules.sort_by_key(|r| r.name);
        lines.push(Line { heading: Some(heading), rules: rules.clone() });
        lines.extend(rules.into_iter().map(|rule| Line { heading: None, rules: vec![rule] }));
    }
    lines
}

pub struct RulesView {
    ctx: Arc<SuiteContext>,
    scanner: Arc<PassiveScanner>,
    pub filter: Entity<InputState>,
    lines: Rc<RefCell<Vec<Line>>>,
    table: Entity<TableState<Rows>>,
}

impl RulesView {
    pub fn new(ctx: &Arc<SuiteContext>, scanner: &Arc<PassiveScanner>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| ui::search_state(window, cx));
        cx.subscribe(&filter, |v, filter, e: &InputEvent, cx| {
            if let InputEvent::Change = e {
                *v.lines.borrow_mut() = list(&filter.read(cx).value());
                reselect(&v.table, None, cx);
                cx.notify();
            }
        })
        .detach();
        let lines = Rc::new(RefCell::new(list("")));
        let (count, cells, chosen) = (lines.clone(), lines.clone(), lines.clone());
        let (read, write) = (ctx.settings().clone(), ctx.settings().clone());
        let table = Rows::new(
            &["Rule", "Id", "Off", "Low", "Medium", "High"],
            &[420., 60., 60., 60., 60., 60.],
            move || count.borrow().len(),
            move |r, c| cells.borrow().get(r).map_or(Cell::Text(String::new()), |l| l.cell(c, &read)),
        )
        .on_check(move |r, c, _, window, _| {
            if let Some(line) = chosen.borrow().get(r) {
                Rule::set_thresholds(&line.rules, &write, CHOICES[c - FIRST]);
                window.refresh();
            }
        })
        .into_state(window, cx);
        let done = bridge::connect(cx, |_: &mut Self, _: Vec<()>, cx| cx.notify());
        scanner.listen(move || {
            done.post(());
        });
        RulesView { ctx: ctx.clone(), scanner: scanner.clone(), filter, lines, table }
    }

    fn switch(&self, id: &'static str, text: &str, key: &'static str, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let on = self.ctx.settings().get_bool(key, true);
        ui::check(id, text, on).on_change(ui::val(cx, move |v: &mut Self, on: bool, _, cx| {
            v.ctx.settings().set_bool(key, on);
            cx.notify();
        }))
    }
}

impl Render for RulesView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette();
        let left = self.scanner.left();
        let told = if left == 0 { "Nothing is waiting to be scanned".to_string() } else { format!("{left} left to scan") };
        let now = ui::button_tip("rules-scan", "Scan the history", "Read all that was recorded so far with the rules that are on").disabled(left > 0);
        let now = now.on_click(cx.listener(|v, _, _, cx| {
            v.scanner.scan(&v.ctx.store().all());
            cx.notify();
        }));
        let bar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(12.))
            .child(self.switch("rules-on", "Scan new traffic", PassiveScanner::ENABLED, cx))
            .child(self.switch("rules-scope", "Only what is in scope, when there is a scope", PassiveScanner::IN_SCOPE, cx))
            .child(now)
            .child(div().text_color(p.muted).child(ui::text(told)));
        let page = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .p(px(12.))
            .plain_font()
            .text_color(p.text)
            .child(bar)
            .child(div().max_w(px(ui::em(760.))).child(sections::text(ABOUT)))
            .child(div().w(px(ui::wide(240.))).child(ui::search_field(&self.filter).id("rules-filter")))
            .child(table("rules-table", &self.table, 750., ui::tall(480.)));
        div().size_full().bg(p.bg).child(ui::scroll_column("rules-page", page))
    }
}
