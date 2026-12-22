//! The match and replace rules, for HTTP and for WebSocket messages.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::table::TableState;
use gpui_kit::*;
use parking_lot::RwLock;
use rustsuite_core::proxy::{MatchReplaceRule, ProxyServer};
use rustsuite_ui::bridge;
use rustsuite_ui::glyphs::{self, IconButton};
use rustsuite_ui::sections;
use rustsuite_ui::theme::palette;
use rustsuite_ui::ui::{self, FormRow, OptionDialog};

use crate::settings_parts::{self, Cell as Shown, DIALOG_INSETS, Rows};

const HTTP_COLUMNS: [&str; 7] = ["Enabled", "Item", "Name", "Match", "Replace", "Type", "Comment"];
const HTTP_WIDTHS: [f32; 7] = [59.0, 95.0, 130.0, 130.0, 165.0, 46.0, 148.0];
const WS_COLUMNS: [&str; 6] = ["Enabled", "Direction", "Match", "Replace", "Type", "Comment"];
const WS_WIDTHS: [f32; 6] = [60.0, 96.0, 131.0, 168.0, 48.0, 149.0];
const SCOPE: &str = "Only apply to in-scope items";
pub(crate) const HTTP_TITLE: &str = "HTTP match and replace rules";
pub(crate) const HTTP_DESCRIPTION: &str = "Use these settings to automatically replace parts of HTTP requests and responses passing through the Proxy.";
pub(crate) const WS_TITLE: &str = "WebSocket match and replace rules";
pub(crate) const WS_DESCRIPTION: &str = "Use these settings to automatically replace parts of WebSocket messages passing through the Proxy.";
const RULE_COLUMNS: usize = 30;

fn list(server: &ProxyServer, ws: bool) -> &RwLock<Vec<MatchReplaceRule>> {
    if ws { &server.ws_match_replace } else { &server.match_replace }
}

pub struct MatchReplaceRules {
    server: Arc<ProxyServer>,
    ws: bool,
    table: Entity<TableState<Rows>>,
}

pub fn block(server: &Arc<ProxyServer>, ws: bool, window: &mut Window, cx: &mut App) -> Entity<MatchReplaceRules> {
    cx.new(|cx| MatchReplaceRules::new(server, ws, window, cx))
}

impl MatchReplaceRules {
    pub fn new(server: &Arc<ProxyServer>, ws: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (columns, widths): (&[&str], &[f32]) = if ws { (&WS_COLUMNS, &WS_WIDTHS) } else { (&HTTP_COLUMNS, &HTTP_WIDTHS) };
        let (count, cells, me) = (server.clone(), server.clone(), cx.entity().downgrade());
        let opener = me.clone();
        let table =
            Rows::new(columns, widths, move || list(&count, ws).read().len(), move |r, c| list(&cells, ws).read().get(r).map_or(Shown::Text(String::new()), |x| cell(x, ws, c)))
                .on_check(move |r, _, on, _, cx| {
                    me.update(cx, |this, cx| {
                        if let Some(x) = list(&this.server, this.ws).write().get_mut(r) {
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
        let poster = bridge::connect(cx, |_: &mut Self, _: Vec<()>, cx| cx.notify());
        server.on_listeners_changed(Arc::new(move || poster.post(())));
        MatchReplaceRules { server: server.clone(), ws, table }
    }

    pub fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        rule_dialog(None, self.ws, window, cx, move |r, _, cx| {
            me.update(cx, |this, cx| {
                list(&this.server, this.ws).write().push(r);
                this.server.settings_edited();
                settings_parts::reselect(&this.table, None, cx);
            })
            .ok();
        });
    }

    pub fn edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = settings_parts::selected(&self.table, cx) else { return };
        let Some(from) = list(&self.server, self.ws).read().get(i).cloned() else { return };
        let me = cx.entity().downgrade();
        rule_dialog(Some(&from), self.ws, window, cx, move |r, _, cx| {
            me.update(cx, |this, cx| {
                if let Some(slot) = list(&this.server, this.ws).write().get_mut(i) {
                    *slot = r;
                }
                this.server.settings_edited();
                cx.notify();
            })
            .ok();
        });
    }

    pub fn remove(&mut self, cx: &mut Context<Self>) {
        settings_parts::remove_selected(&self.table, list(&self.server, self.ws), cx);
        self.server.settings_edited();
    }

    fn move_by(&mut self, delta: isize, cx: &mut Context<Self>) {
        settings_parts::move_selected(&self.table, list(&self.server, self.ws), delta, cx);
        self.server.settings_edited();
    }

    pub fn restore_defaults(&mut self, cx: &mut Context<Self>) {
        *list(&self.server, self.ws).write() = if self.ws { Vec::new() } else { MatchReplaceRule::defaults() };
        self.server.settings_edited();
        settings_parts::reselect(&self.table, None, cx);
    }

    fn in_scope_only(&self) -> bool {
        let o = self.server.options.read();
        if self.ws { o.ws_match_replace_in_scope_only } else { o.match_replace_in_scope_only }
    }
}

fn cell(x: &MatchReplaceRule, ws: bool, c: usize) -> Shown {
    let text = |s: &str| Shown::Text(s.to_string());
    let kind = if x.literal { "Literal" } else { "Regex" };
    match (ws, c) {
        (_, 0) => Shown::Check(x.enabled),
        (_, 1) => Shown::Text(MatchReplaceRule::shown(&x.kind)),
        (false, 2) => text(&x.name),
        (true, 2) | (false, 3) => text(&x.r#match),
        (true, 3) | (false, 4) => text(&x.replace),
        (true, 4) | (false, 5) => text(kind),
        _ => text(&x.comment),
    }
}

impl Render for MatchReplaceRules {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let k = usize::from(self.ws);
        let buttons = ui::button_column(vec![
            ui::button_tip(("mr-add", k), "Add", "add a rule").on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.add(window, cx))),
            ui::button_tip(("mr-edit", k), "Edit", "Change the selected rule").on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.edit(window, cx))),
            ui::button_tip(("mr-remove", k), "Remove", "Remove the selected rule").on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.remove(cx))),
            ui::button_tip(("mr-up", k), "Up", "Move the selected rule earlier").on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.move_by(-1, cx))),
            ui::button_tip(("mr-down", k), "Down", "Move the selected rule later").on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.move_by(1, cx))),
        ]);
        let server = self.server.clone();
        let ws = self.ws;
        let scope = div().flex().flex_none().items_center().h(px(21.)).pl(px(2.)).child(ui::check(("mr-scope", k), SCOPE, self.in_scope_only()).on_change(move |on, window, _| {
            let mut o = server.options.write();
            if ws {
                o.ws_match_replace_in_scope_only = on;
            } else {
                o.match_replace_in_scope_only = on;
            }
            drop(o);
            server.settings_edited();
            window.refresh();
        }));
        let (id, width) = if self.ws { ("ws-match-replace-table", 654.0) } else { ("match-replace-table", 786.0) };
        sections::column(
            0.0,
            [
                scope.into_any_element(),
                sections::gap(12.0).into_any_element(),
                sections::beside_table(buttons, settings_parts::table(id, &self.table, width, 150.0)).into_any_element(),
            ],
        )
    }
}

/// A WebSocket rule with nothing to match is dropped.
fn rule_dialog(from: Option<&MatchReplaceRule>, ws: bool, window: &mut Window, cx: &mut App, done: impl Fn(MatchReplaceRule, &mut Window, &mut App) + 'static) {
    let types: &'static [&'static str] = if ws { &MatchReplaceRule::WS_TYPES } else { &MatchReplaceRule::TYPES };
    let at = from.and_then(|f| types.iter().position(|t| *t == f.kind)).unwrap_or(0);
    let shown: Vec<String> = types.iter().map(|t| MatchReplaceRule::shown(t)).collect();
    let kind = cx.new(|cx| ui::combo_state(shown.clone(), Some(at), window, cx));
    let field = |text: &str, window: &mut Window, cx: &mut App| cx.new(|cx| ui::field_state(text, window, cx));
    let name = field(from.map_or("", |r| r.name.as_str()), window, cx);
    let r#match = field(from.map_or("", |r| r.r#match.as_str()), window, cx);
    let replace = field(from.map_or("", |r| r.replace.as_str()), window, cx);
    let comment = field(from.map_or("", |r| r.comment.as_str()), window, cx);
    let regex = Rc::new(Cell::new(from.is_none_or(|f| !f.literal)));
    let labels: &[&str] = if ws { &["Direction:", "Match:", "Replace:", "Comment:"] } else { &["Type:", "Name:", "Match:", "Replace:", "Comment:"] };
    let label_w = labels.iter().map(|l| ui::text_width(&ui::sentence(l), ui::font_size(), false, cx).ceil()).fold(0.0, f32::max);
    let width = (label_w + 5.0 + ui::columns_width(RULE_COLUMNS, cx) + DIALOG_INSETS).max(ui::em(420.0));
    let title = format!("{}{} match/replace rule", if from.is_none() { "Add" } else { "Edit" }, if ws { " WebSocket" } else { "" });
    let body = (kind.clone(), name.clone(), r#match.clone(), replace.clone(), comment.clone(), regex.clone());
    let (enabled, done) = (from.is_none_or(|f| f.enabled), Rc::new(done));
    OptionDialog::new(title).width(width).buttons(&["OK", "Cancel"]).show(
        window,
        cx,
        move |_, cx| {
            let (kind, name, r#match, replace, comment, regex) = &body;
            let tipped = |id: &'static str, tip: &'static str, input: Input| ui::tooltip(div().id(id).w_full(), tip).child(input);
            let match_tip = if ws { "Text to match in a message" } else { "Text to match; leave blank to add a new header" };
            let replace_tip = if ws { "Replacement text" } else { "Replacement text; leave blank to remove a matched header" };
            let flag = regex.clone();
            let mut rows = vec![FormRow::new(if ws { "Direction:" } else { "Type:" }, ui::combo(kind))];
            if !ws {
                rows.push(FormRow::new("Name:", ui::field(name).id("rule-name")));
            }
            rows.push(FormRow::new("Match:", tipped("rule-match-tip", match_tip, ui::field(r#match).id("rule-match"))));
            rows.push(FormRow::new("Replace:", tipped("rule-replace-tip", replace_tip, ui::field(replace).id("rule-replace"))));
            rows.push(FormRow::new("Comment:", ui::field(comment).id("rule-comment")));
            rows.push(FormRow::new(
                "",
                ui::check("rule-regex", "Regex match", regex.get()).on_change(move |on, window, _| {
                    flag.set(on);
                    window.refresh();
                }),
            ));
            ui::form(rows, cx).into_any_element()
        },
        move |answer, window, cx| {
            if answer != Some(0) {
                return;
            }
            let text = |s: &Entity<InputState>| s.read(cx).value().to_string();
            if ws && text(&r#match).trim().is_empty() {
                return;
            }
            let i = kind.read(cx).selected_value().and_then(|v| shown.iter().position(|s| s.as_str() == v.as_ref())).unwrap_or(0);
            let mut r = MatchReplaceRule::new(enabled, types[i], &text(&r#match), &text(&replace), &text(&comment));
            r.name = text(&name);
            r.literal = !regex.get();
            let done = done.clone();
            window.defer(cx, move |window, cx| done(r, window, cx));
        },
    );
}

fn options(id: &'static str, rules: &Entity<MatchReplaceRules>) -> impl IntoElement {
    let rules = rules.clone();
    IconButton::new(id, glyphs::gear(21.0, palette().text)).tip("Options").pt(px(0.)).pb(px(0.)).pl(px(0.)).pr(px(0.)).items_start().dropdown_menu(move |m, _, _| {
        let rules = rules.clone();
        m.item(PopupMenuItem::new("Restore defaults").on_click(move |_, _, cx| rules.update(cx, |r, cx| r.restore_defaults(cx))))
    })
}

pub struct MatchReplacePanel {
    http: Entity<MatchReplaceRules>,
    ws: Entity<MatchReplaceRules>,
}

impl MatchReplacePanel {
    pub fn new(server: &Arc<ProxyServer>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        MatchReplacePanel { http: block(server, false, window, cx), ws: block(server, true, window, cx) }
    }
}

impl Render for MatchReplacePanel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        sections::page(
            "match-replace",
            vec![
                sections::section(HTTP_TITLE, Some(HTTP_DESCRIPTION)).second(options("mr-http-options", &self.http)).child(self.http.clone()).into_any_element(),
                sections::section(WS_TITLE, Some(WS_DESCRIPTION)).second(options("mr-ws-options", &self.ws)).child(self.ws.clone()).into_any_element(),
            ],
        )
    }
}
