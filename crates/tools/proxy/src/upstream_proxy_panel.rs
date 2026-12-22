//! The rules that route matching destinations through an upstream proxy.

use std::cell::Cell as Flag;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::input::InputState;
use gpui_kit::component::table::TableState;
use gpui_kit::*;
use rustsuite_core::core::{Bytes, SuiteContext, UpstreamProxy, UpstreamProxyManager, UpstreamProxyType};
use rustsuite_ui::ui::{self, FormRow, OptionDialog};

use crate::settings_parts::{self, Cell, DIALOG_INSETS, Rows};

const COLUMNS: [&str; 6] = ["Enabled", "Destination host", "Proxy host", "Proxy port", "Auth type", "Username"];
const WIDTHS: [f32; 6] = [60.0, 149.0, 150.0, 60.0, 60.0, 61.0];
const LABELS: [&str; 6] = ["type", "proxy host", "proxy port", "username (HTTP only)", "password", "destination host (blank = all, *.example.com allowed)"];
const BUTTON_GAP: f32 = 10.0;

pub struct UpstreamProxyPanel {
    ctx: Arc<SuiteContext>,
    table: Entity<TableState<Rows>>,
}

impl UpstreamProxyPanel {
    pub fn new(ctx: &Arc<SuiteContext>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (count, cells, me) = (ctx.clone(), ctx.clone(), cx.entity().downgrade());
        let table = Rows::new(
            &COLUMNS,
            &WIDTHS,
            // ponytail: each read copies the (short) rule list; a read guard in core if it grows.
            move || count.upstream_proxies().rules().len(),
            move |r, c| cells.upstream_proxies().rules().get(r).map_or(Cell::Text(String::new()), |p| cell(p, c)),
        )
        .on_check(move |r, _, on, _, cx| {
            me.update(cx, |this, cx| {
                let mgr = this.mgr();
                if let Some(p) = mgr.rules_mut().get_mut(r) {
                    p.enabled = on;
                }
                mgr.save();
                cx.notify();
            })
            .ok();
        })
        .into_state(window, cx);
        UpstreamProxyPanel { ctx: ctx.clone(), table }
    }

    fn mgr(&self) -> &Arc<UpstreamProxyManager> {
        self.ctx.upstream_proxies()
    }

    pub fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        edit_rule(&UpstreamProxy::default(), window, cx, move |p, _, cx| {
            me.update(cx, |this, cx| {
                this.mgr().rules_mut().push(p);
                this.persist(cx);
            })
            .ok();
        });
    }

    pub fn edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = settings_parts::selected(&self.table, cx) else { return };
        let Some(current) = self.mgr().rules().get(i).cloned() else { return };
        let me = cx.entity().downgrade();
        edit_rule(&current, window, cx, move |p, _, cx| {
            me.update(cx, |this, cx| {
                if let Some(slot) = this.mgr().rules_mut().get_mut(i) {
                    *slot = p;
                }
                this.persist(cx);
            })
            .ok();
        });
    }

    pub fn remove(&mut self, cx: &mut Context<Self>) {
        let Some(i) = settings_parts::selected(&self.table, cx) else { return };
        {
            let mut rules = self.mgr().rules_mut();
            if i >= rules.len() {
                return;
            }
            rules.remove(i);
        }
        self.persist(cx);
    }

    /// The first rule that matches is used, so their order matters.
    fn move_by(&mut self, by: isize, cx: &mut Context<Self>) {
        let Some(i) = settings_parts::selected(&self.table, cx) else { return };
        let j = {
            let mut rules = self.mgr().rules_mut();
            let Some(j) = i.checked_add_signed(by).filter(|&j| j < rules.len()) else { return };
            rules.swap(i, j);
            j
        };
        self.persist(cx);
        settings_parts::reselect(&self.table, Some(j), cx);
    }

    fn persist(&mut self, cx: &mut Context<Self>) {
        self.mgr().save();
        settings_parts::reselect(&self.table, None, cx);
    }
}

fn cell(p: &UpstreamProxy, c: usize) -> Cell {
    match c {
        0 => Cell::Check(p.enabled),
        1 => Cell::Text(if p.host_pattern.trim().is_empty() { "*".into() } else { p.host_pattern.clone() }),
        2 => Cell::Text(p.host.clone()),
        3 => Cell::Text(p.port.to_string()),
        4 => Cell::Text(match p.kind {
            UpstreamProxyType::Http if p.user.is_empty() => "None".into(),
            UpstreamProxyType::Http => "Basic".into(),
            k => k.to_string(),
        }),
        _ => Cell::Text(p.user.clone()),
    }
}

impl Render for UpstreamProxyPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let buttons = [
            ui::button_tip("upstream-add", "Add", "Add an upstream proxy rule").on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.add(window, cx))),
            ui::button("upstream-edit", "Edit").on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.edit(window, cx))),
            ui::button("upstream-remove", "Remove").on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.remove(cx))),
            ui::button_tip("upstream-up", "Up", "Try the selected rule earlier").on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.move_by(-1, cx))),
            ui::button_tip("upstream-down", "Down", "Try the selected rule later").on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.move_by(1, cx))),
        ];
        let (w, h) = (87.0 + 4.0 * ui::font_growth() as f32, ui::tall(22.));
        let n = buttons.len() as f32;
        let column = div().flex().flex_col().flex_none().gap(px(BUTTON_GAP)).children(buttons.into_iter().map(|b| b.w(px(w)).h(px(h))));
        let height = n * h + (n - 1.0) * BUTTON_GAP;
        div().flex().flex_none().items_start().gap(px(10.)).child(column).child(settings_parts::table("upstream-table", &self.table, 540.0, height))
    }
}

fn edit_rule(p: &UpstreamProxy, window: &mut Window, cx: &mut App, done: impl Fn(UpstreamProxy, &mut Window, &mut App) + 'static) {
    let types = UpstreamProxyType::values();
    let kind = cx.new(|cx| ui::combo_state(types.iter().map(|t| t.name()), types.iter().position(|t| *t == p.kind), window, cx));
    let field = |text: &str, window: &mut Window, cx: &mut App| cx.new(|cx| ui::field_state(text, window, cx));
    let host = field(&p.host, window, cx);
    let port = field(&p.port.to_string(), window, cx);
    let user = field(&p.user, window, cx);
    let pass = cx.new(|cx| ui::password_state(&p.pass, window, cx));
    let pattern = field(&p.host_pattern, window, cx);
    let enabled = Rc::new(Flag::new(p.enabled));
    let label_w = LABELS.iter().map(|l| ui::text_width(&ui::sentence(l), ui::font_size(), false, cx).ceil()).fold(0.0, f32::max);
    let width = (label_w + 5.0 + ui::columns_width(ui::FIELD_COLUMNS, cx) + DIALOG_INSETS).max(ui::em(420.0));
    let body = (kind.clone(), host.clone(), port.clone(), user.clone(), pass.clone(), pattern.clone(), enabled.clone());
    let (p, done) = (p.clone(), Rc::new(done));
    OptionDialog::new("upstream proxy").width(width).buttons(&["OK", "Cancel"]).show(
        window,
        cx,
        move |_, cx| {
            let (kind, host, port, user, pass, pattern, enabled) = &body;
            let flag = enabled.clone();
            ui::form(
                vec![
                    FormRow::new(LABELS[0], ui::combo(kind)),
                    FormRow::new(LABELS[1], ui::field(host).id("upstream-host")),
                    FormRow::natural(LABELS[2], ui::short_field(port, cx).id("upstream-port")),
                    FormRow::new(LABELS[3], ui::field(user).id("upstream-user")),
                    FormRow::new(LABELS[4], ui::field(pass).id("upstream-password")),
                    FormRow::new(LABELS[5], ui::field(pattern).id("upstream-pattern")),
                    FormRow::new(
                        "",
                        ui::check("upstream-enabled", "enabled", enabled.get()).on_change(move |on, window, _| {
                            flag.set(on);
                            window.refresh();
                        }),
                    ),
                ],
                cx,
            )
            .into_any_element()
        },
        move |answer, window, cx| {
            if answer != Some(0) {
                return;
            }
            let text = |s: &Entity<InputState>| s.read(cx).value().to_string();
            let mut out = p.clone();
            out.kind = kind.read(cx).selected_value().and_then(|v| UpstreamProxyType::value_of(v)).unwrap_or(out.kind);
            out.host = Bytes::trim(&text(&host)).to_string();
            // A port that is not a number leaves the one it had.
            if let Ok(n) = Bytes::trim(&text(&port)).parse::<i32>() {
                out.port = n;
            }
            out.user = Bytes::trim(&text(&user)).to_string();
            out.pass = text(&pass);
            out.host_pattern = Bytes::trim(&text(&pattern)).to_string();
            out.enabled = enabled.get();
            let done = done.clone();
            window.defer(cx, move |window, cx| done(out, window, cx));
        },
    );
}
