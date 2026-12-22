//! A payload set's processing rules and its URL-encoding.

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::select::{Select, SelectEvent};
use gpui_kit::component::table::{Column, TableDelegate, TableState};
use gpui_kit::*;
use parking_lot::Mutex;
use rustsuite_core::intruder::{self as model, PayloadRules, Rule, RuleKind};
use rustsuite_ui::glyphs;
use rustsuite_ui::sections;
use rustsuite_ui::theme::check_icon::check_icon;
use rustsuite_ui::theme::flat_button::FlatButton;
use rustsuite_ui::theme::{flat_table, palette};
use rustsuite_ui::ui::{self, ComboItem, ComboState, FormRow, UiFont as _, val};

use crate::util::{self, Fit, Fitted, Selects};

pub struct RuleRows {
    set: Arc<Mutex<model::PayloadSet>>,
    rows: Vec<(bool, String)>,
    all_enabled: bool,
    selected: Option<usize>,
    fitted: Fitted,
}

impl RuleRows {
    fn reload(&mut self) {
        let set = self.set.lock();
        let p = &set.processor;
        self.rows = (0..p.rules.len()).map(|r| p.row(r)).collect();
        self.all_enabled = p.all_enabled();
    }
}

impl Fit for RuleRows {
    fn fitted(&mut self) -> &mut Fitted {
        &mut self.fitted
    }
}

impl Selects for RuleRows {
    fn set_selected(&mut self, row: Option<usize>) {
        self.selected = row;
    }
}

impl TableDelegate for RuleRows {
    fn columns_count(&self, _: &App) -> usize {
        2
    }

    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        self.fitted.columns[col_ix].clone()
    }

    fn render_th(&mut self, col_ix: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        if col_ix != 0 {
            return flat_table::th(("th", col_ix), self.fitted.columns[col_ix].name.clone(), None).into_any_element();
        }
        let p = palette();
        div()
            .id("enabled-header")
            .flex()
            .items_center()
            .size_full()
            .gap(px(11.))
            .pt(px(4.))
            .pb(px(4.))
            .pl(px(8.))
            .bg(p.header)
            .border_r_1()
            .border_b_1()
            .border_color(p.border)
            .plain_font()
            .text_color(p.text)
            .on_click(cx.listener(|t, _: &ClickEvent, _, cx| {
                let d = t.delegate_mut();
                if d.rows.is_empty() {
                    return;
                }
                d.set.lock().processor.toggle_all();
                d.reload();
                d.selected = None;
                t.clear_selection(cx);
                cx.notify();
            }))
            .child(check_icon(false, self.all_enabled, true, false))
            .child(ui::text("Enabled"))
            .into_any_element()
    }

    fn render_tr(&mut self, row_ix: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> Stateful<Div> {
        flat_table::tr(("row", row_ix), row_ix, (self.selected == Some(row_ix)).then(ui::selection), cx)
    }

    fn render_td(&mut self, row_ix: usize, col_ix: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        let Some((on, text)) = self.rows.get(row_ix).cloned() else { return div().into_any_element() };
        if col_ix == 1 {
            return div().plain_font().whitespace_nowrap().overflow_hidden().text_ellipsis().text_color(palette().text).child(ui::text(text)).into_any_element();
        }
        div()
            .id(("enabled", row_ix))
            .flex()
            .size_full()
            .items_center()
            .justify_center()
            .on_click(cx.listener(move |t, _: &ClickEvent, _, cx| {
                let d = t.delegate_mut();
                if let Some(r) = d.set.lock().processor.rules.get_mut(row_ix) {
                    r.enabled = !r.enabled;
                }
                d.reload();
                cx.notify();
            }))
            .child(check_icon(false, on, true, false))
            .into_any_element()
    }

    fn render_empty(&mut self, _: &mut Window, _: &mut Context<TableState<Self>>) -> impl IntoElement {
        div()
    }
}

pub struct PayloadProcessor {
    set: Arc<Mutex<model::PayloadSet>>,
    table: Entity<TableState<RuleRows>>,
    url_chars: Entity<InputState>,
}

impl PayloadProcessor {
    pub fn new(set: Arc<Mutex<model::PayloadSet>>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let enabled = if ui::font_growth() > 0 { 102. } else { 114. };
        let columns = vec![
            flat_table::column("enabled", model::PayloadProcessor::COLUMNS[0], true).width(px(enabled)).min_width(px(enabled)).max_width(px(enabled)),
            flat_table::column("rule", model::PayloadProcessor::COLUMNS[1], false).width(px(200.)),
        ];
        let rows = RuleRows { set: set.clone(), rows: Vec::new(), all_enabled: false, selected: None, fitted: Fitted::new(columns, vec![(enabled, true), (200., false)]) };
        let table = cx.new(|cx| TableState::new(rows, window, cx));
        util::follow_selection(&table, cx);
        let chars = set.lock().processor.url_chars.clone();
        let url_chars = cx.new(|cx| ui::field_state(&chars, window, cx));
        cx.subscribe(&url_chars, |v: &mut Self, f, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change) {
                v.set.lock().processor.url_chars = f.read(cx).value().to_string();
            }
        })
        .detach();
        let mut v = PayloadProcessor { set, table, url_chars };
        v.load(window, cx);
        v
    }

    pub(crate) fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chars = self.set.lock().processor.url_chars.clone();
        if self.url_chars.read(cx).value() != chars {
            self.url_chars.update(cx, |f, cx| f.set_value(chars, window, cx));
        }
        self.refresh(true, cx);
    }

    fn refresh(&mut self, clear: bool, cx: &mut Context<Self>) {
        self.table.update(cx, |t, _| t.delegate_mut().reload());
        if clear {
            util::select(&self.table, None, cx);
        } else {
            self.table.update(cx, |t, cx| t.refresh(cx));
        }
        cx.notify();
    }

    fn selected(&self, cx: &App) -> Option<usize> {
        self.table.read(cx).delegate().selected
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        show_rule_dialog(None, window, cx, move |rule, _, cx| {
            let _ = me.update(cx, |v, cx| {
                v.set.lock().processor.rules.push(rule);
                v.refresh(true, cx);
            });
        });
    }

    fn edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.selected(cx) else { return };
        let Some(existing) = self.set.lock().processor.rules.get(i).cloned() else { return };
        let me = cx.entity().downgrade();
        show_rule_dialog(Some(&existing), window, cx, move |rule, _, cx| {
            let _ = me.update(cx, |v, cx| {
                if let Some(r) = v.set.lock().processor.rules.get_mut(i) {
                    *r = rule;
                }
                v.refresh(false, cx);
            });
        });
    }

    fn remove(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.selected(cx) else { return };
        self.set.lock().processor.remove(Some(i));
        self.refresh(true, cx);
    }

    fn move_rule(&mut self, delta: i32, cx: &mut Context<Self>) {
        let sel = self.selected(cx);
        let to = self.set.lock().processor.move_rule(sel, delta);
        if let Some(to) = to {
            self.refresh(true, cx);
            util::select(&self.table, Some(to), cx);
        }
    }
}

impl Render for PayloadProcessor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let encode_on = self.set.lock().processor.encode_on;
        let buttons = vec![
            ui::button_tip("rule-add", "Add", "Add a processing rule").on_click(cx.listener(|v, _: &ClickEvent, window, cx| v.add(window, cx))),
            ui::button_tip("rule-edit", "Edit", "Edit the selected rule").on_click(cx.listener(|v, _: &ClickEvent, window, cx| v.edit(window, cx))),
            ui::button_tip("rule-remove", "Remove", "Delete the selected rule").on_click(cx.listener(|v, _: &ClickEvent, _, cx| v.remove(cx))),
            ui::button_tip("rule-up", "Up", "Run the selected rule earlier").on_click(cx.listener(|v, _: &ClickEvent, _, cx| v.move_rule(-1, cx))),
            ui::button_tip("rule-down", "Down", "Run the selected rule later").on_click(cx.listener(|v, _: &ClickEvent, _, cx| v.move_rule(1, cx))),
        ];
        let (column, _) = util::button_column(buttons, cx);
        let rules_row = div().flex().w_full().gap(px(5.)).child(column).child(div().flex_1().min_w(px(200.)).h(px(150.)).child(util::fitted_table(&self.table, true).size_full()));
        let set = self.set.clone();
        let tick =
            ui::check("encode-on", model::PayloadProcessor::ENCODE_LABEL, encode_on).on_change(val(cx, move |_: &mut Self, on: bool, _, _| set.lock().processor.encode_on = on));
        let encoding = ui::form(vec![FormRow::element(tick, ui::field(&self.url_chars))], cx);
        sections::column(
            0.,
            [
                div()
                    .w_full()
                    .child(ui::section(
                        "payload-processing",
                        "Payload processing",
                        Some("You can define rules to perform various processing tasks on each payload before it is used."),
                        rules_row,
                    ))
                    .into_any_element(),
                div()
                    .w_full()
                    .child(ui::section(
                        "payload-encoding",
                        "Payload encoding",
                        Some("This setting can be used to URL-encode selected characters within the final payload, for safe transmission within HTTP requests."),
                        encoding,
                    ))
                    .into_any_element(),
            ],
        )
        .w_full()
    }
}

fn text_of(m: &mut model::RuleDialog, i: usize) -> &mut String {
    match i {
        0 => &mut m.prefix,
        1 => &mut m.suffix,
        2 => &mut m.match_regex,
        3 => &mut m.replace,
        4 => &mut m.from,
        5 => &mut m.length,
        6 => &mut m.rfrom,
        7 => &mut m.rlength,
        8 => &mut m.skip,
        _ => &mut m.base_placeholder,
    }
}

fn list_of(m: &mut model::RuleDialog, i: usize) -> &mut usize {
    match i {
        0 => &mut m.case,
        1 => &mut m.encoding,
        2 => &mut m.decoding,
        3 => &mut m.hash,
        _ => &mut m.raw,
    }
}

/// Every rule type has fields of its own, so nothing typed for one shows up in another.
pub struct RuleDialogView {
    model: model::RuleDialog,
    kind: Entity<ComboState>,
    texts: Vec<Entity<InputState>>,
    lists: Vec<Entity<ComboState>>,
    on_ok: ui::Choice<Rule>,
}

impl RuleDialogView {
    fn new(existing: Option<&Rule>, on_ok: ui::Choice<Rule>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut model = model::RuleDialog::new(existing);
        let pick = usize::from(existing.is_none());
        let mut kinds: Vec<String> = Vec::new();
        if pick == 1 {
            kinds.push(model::RuleDialog::PICK.to_string());
        }
        kinds.extend(RuleKind::VALUES.iter().map(|k| k.label().to_string()));
        let at = model.kind.and_then(|k| RuleKind::VALUES.iter().position(|v| *v == k)).map_or(0, |i| i + pick);
        let kind = cx.new(|cx| ui::combo_state(kinds, Some(at), window, cx));
        cx.subscribe(&kind, |v: &mut Self, _, e: &SelectEvent<Vec<ComboItem>>, cx| {
            if let SelectEvent::Confirm(Some(label)) = e {
                v.model.kind = RuleKind::VALUES.iter().copied().find(|k| k.label() == label.as_ref());
                cx.notify();
            }
        })
        .detach();
        let texts: Vec<Entity<InputState>> = (0..10)
            .map(|i| {
                let text = text_of(&mut model, i).clone();
                let field = cx.new(|cx| ui::field_state(&text, window, cx));
                cx.subscribe(&field, move |v: &mut Self, f, e: &InputEvent, cx| {
                    if matches!(e, InputEvent::Change) {
                        *text_of(&mut v.model, i) = f.read(cx).value().to_string();
                    }
                })
                .detach();
                field
            })
            .collect();
        let strings = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let options = [strings(&PayloadRules::CASES), strings(&PayloadRules::ENCODINGS), strings(&PayloadRules::DECODINGS), PayloadRules::hashes(), strings(&PayloadRules::RAW)];
        let lists = options
            .into_iter()
            .enumerate()
            .map(|(i, items)| {
                let at = *list_of(&mut model, i);
                let values = items.clone();
                let list = cx.new(|cx| ui::combo_state(items, Some(at), window, cx));
                cx.subscribe(&list, move |v: &mut Self, _, e: &SelectEvent<Vec<ComboItem>>, _| {
                    if let SelectEvent::Confirm(Some(s)) = e
                        && let Some(ix) = values.iter().position(|x| x.as_str() == s.as_ref())
                    {
                        *list_of(&mut v.model, i) = ix;
                    }
                })
                .detach();
                list
            })
            .collect();
        RuleDialogView { model, kind, texts, lists, on_ok }
    }

    /// False while no type is chosen, which keeps the window open.
    fn accept(&self, window: &mut Window, cx: &mut App) -> bool {
        let Some(rule) = self.model.accept() else { return false };
        (self.on_ok)(rule, window, cx);
        true
    }

    fn card(&self, cx: &Context<Self>) -> AnyElement {
        let t = |i: usize| ui::field(&self.texts[i]).id(("rule-text", i));
        let rows = |n: usize| px(n as f32 * (ui::font_height() + 6.0));
        let list = |i: usize| -> Select<Vec<ComboItem>> { ui::combo(&self.lists[i]).w_full() };
        let row = |label: &str, b: AnyElement| {
            div().flex().items_center().w_full().gap(px(5.)).child(ui::label(label).flex_none()).child(div().flex_1().min_w_0().child(b)).into_any_element()
        };
        let Some(kind) = self.model.kind else { return div().into_any_element() };
        match kind {
            RuleKind::Prefix => row("Prefix:", t(0).into_any_element()),
            RuleKind::Suffix => row("Suffix:", t(1).into_any_element()),
            RuleKind::MatchReplace => ui::form(vec![FormRow::new("Match regex:", t(2)), FormRow::new("Replace with:", t(3))], cx).into_any_element(),
            RuleKind::Substring => ui::form(vec![FormRow::new("From:", t(4)), FormRow::new("Length:", t(5))], cx).into_any_element(),
            RuleKind::ReverseSubstring => ui::form(vec![FormRow::new("From:", t(6)), FormRow::new("Length:", t(7))], cx).into_any_element(),
            RuleKind::Case => list(0).into_any_element(),
            RuleKind::Encode => list(1).menu_max_h(rows(PayloadRules::ENCODINGS.len())).into_any_element(),
            RuleKind::Decode => list(2).into_any_element(),
            RuleKind::Hash => list(3).menu_max_h(rows(15)).into_any_element(),
            RuleKind::Raw => list(4).into_any_element(),
            RuleKind::Skip => row("Match regex:", t(8).into_any_element()),
            RuleKind::Base => row("Placeholder to replace:", t(9).into_any_element()),
        }
    }
}

impl Render for RuleDialogView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette();
        let g = ui::font_growth() as f32;
        let size = |b: FlatButton| b.w(px(86.)).h(px(26. + 2. * g));
        let ok = size(ui::button("rule-ok", "OK")).disabled(self.model.kind.is_none()).on_click(cx.listener(|v, _: &ClickEvent, window, cx| {
            if v.accept(window, cx) {
                window.close_dialog(cx);
            }
        }));
        let cancel = size(ui::button("rule-cancel", "Cancel")).on_click(|_, window, cx| window.close_dialog(cx));
        let kind = ui::combo(&self.kind).menu_max_h(px((RuleKind::VALUES.len() + 1) as f32 * (ui::font_height() + 6.0)));
        let middle = div().flex().flex_col().w_full().gap(px(6.)).child(kind).child(div().w_full().child(self.card(cx)));
        let top = div().flex().flex_col().flex_1().min_w_0().gap(px(18.)).child(ui::label(model::RuleDialog::GUIDANCE)).child(middle);
        div()
            .flex()
            .flex_col()
            .w_full()
            .min_h(px(230. + 20. * g))
            .gap(px(10.))
            .plain_font()
            .text_color(p.text)
            .child(div().flex().flex_1().w_full().child(div().flex_none().pr(px(10.)).child(glyphs::help(17., p.text))).child(top))
            .child(div().flex().justify_end().gap(px(6.)).child(ok).child(cancel))
    }
}

/// Adds a rule (`None`) or edits one; `on_ok` is given the rule when OK is chosen.
pub fn show_rule_dialog(existing: Option<&Rule>, window: &mut Window, cx: &mut App, on_ok: impl Fn(Rule, &mut Window, &mut App) + 'static) {
    let title = model::RuleDialog::title(existing);
    let on_ok: ui::Choice<Rule> = Rc::new(on_ok);
    let view = cx.new(|cx| RuleDialogView::new(existing, on_ok, window, cx));
    let width = 600. + 40. * ui::font_growth() as f32;
    window.open_dialog(cx, move |dialog, _, _| {
        let enter = view.clone();
        dialog
            .title(title)
            .w(px(width))
            .bg(palette().bg)
            .pt(px(18.))
            .pl(px(16.))
            .pb(px(14.))
            .pr(px(10.))
            .overlay_closable(false)
            .on_ok(move |_, window, cx| ui::on_close_button(window, cx) || enter.update(cx, |v, cx| v.accept(window, cx)))
            .child(view.clone())
    });
}
