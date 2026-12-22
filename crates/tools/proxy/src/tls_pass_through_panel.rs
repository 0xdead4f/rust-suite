//! The TLS pass-through list.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::table::TableState;
use gpui_kit::*;
use rustsuite_core::core::SuiteContext;
use rustsuite_core::proxy::TlsPassThrough;
use rustsuite_ui::bridge;
use rustsuite_ui::sections;
use rustsuite_ui::ui::{self, OptionDialog};

use crate::settings_parts::{self, Cell, DIALOG_INSETS, Rows, Watch};

const PROMPT: &str = "Host, with an optional port (for example *.example.com or api.example.com:8443):";
const AUTO: &str = "Automatically add entries on client TLS negotiation failure";
const KEYS: [&str; 2] = [TlsPassThrough::LIST_KEY, TlsPassThrough::AUTO_ADD_KEY];

pub struct TlsPassThroughPanel {
    ctx: Arc<SuiteContext>,
    rows: Rc<RefCell<Vec<String>>>,
    table: Entity<TableState<Rows>>,
    _watch: Watch,
}

impl TlsPassThroughPanel {
    pub fn new(ctx: &Arc<SuiteContext>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let rows = Rc::new(RefCell::new(TlsPassThrough::entries(ctx.settings())));
        let (count, cells) = (rows.clone(), rows.clone());
        // The one column takes the table's width, inside its outline.
        let table = Rows::new(&["Host / port"], &[514.0], move || count.borrow().len(), move |r, _| Cell::Text(cells.borrow().get(r).cloned().unwrap_or_default()))
            .multiple()
            .into_state(window, cx);
        let poster = bridge::connect(cx, |this: &mut Self, keys: Vec<&'static str>, cx| {
            if keys.contains(&TlsPassThrough::LIST_KEY) {
                this.reload(cx);
            }
            cx.notify();
        });
        let _watch = settings_parts::watch(ctx.settings(), &KEYS, poster);
        TlsPassThroughPanel { ctx: ctx.clone(), rows, table, _watch }
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        *self.rows.borrow_mut() = TlsPassThrough::entries(self.ctx.settings());
        settings_parts::reselect(&self.table, None, cx);
    }

    pub fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prompt(None, window, cx);
    }

    /// Edits the first selected entry, or adds one when none is selected.
    pub fn edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let row = self.table.read(cx).delegate().selection.first();
        self.prompt(row, window, cx);
    }

    pub fn remove(&mut self, cx: &mut Context<Self>) {
        let mut cur = TlsPassThrough::entries(self.ctx.settings());
        let selected = self.table.read(cx).delegate().selection.rows();
        for &i in selected.iter().rev() {
            if i < cur.len() {
                cur.remove(i);
            }
        }
        TlsPassThrough::set_entries(self.ctx.settings(), &cur);
    }

    pub fn paste(&mut self, cx: &mut Context<Self>) {
        let Some(data) = cx.read_from_clipboard().and_then(|c| c.text()) else { return };
        for line in data.split("\r\n").flat_map(|l| l.split(['\r', '\n'])) {
            TlsPassThrough::add(self.ctx.settings(), line);
        }
    }

    /// Asks for an entry, a new one when `row` is `None`.
    fn prompt(&mut self, row: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let cur = TlsPassThrough::entries(self.ctx.settings());
        if row.is_some_and(|r| r >= cur.len()) {
            return;
        }
        let initial = row.map_or("", |r| cur[r].as_str());
        let state = cx.new(|cx| ui::field_state(initial, window, cx));
        let title = if row.is_none() { "Add TLS pass-through target" } else { "Edit TLS pass-through target" };
        let width = (ui::text_width(PROMPT, ui::font_size(), false, cx).ceil() + DIALOG_INSETS).max(ui::em(420.0));
        let (body, focus, settings) = (state.clone(), state.clone(), self.ctx.settings().clone());
        OptionDialog::new(title).width(width).buttons(&["OK", "Cancel"]).show(
            window,
            cx,
            move |_, _| div().flex().flex_col().gap(px(6.)).child(ui::text(PROMPT)).child(ui::field(&body).id("tls-target")).into_any_element(),
            move |answer, _, cx| {
                if answer != Some(0) {
                    return;
                }
                let v = TlsPassThrough::normalise(&state.read(cx).value());
                if v.is_empty() {
                    return;
                }
                let Some(r) = row else {
                    TlsPassThrough::add(&settings, &v);
                    return;
                };
                let mut cur = TlsPassThrough::entries(&settings);
                if let Some(slot) = cur.get_mut(r) {
                    *slot = v;
                    TlsPassThrough::set_entries(&settings, &cur);
                }
            },
        );
        // Once the dialog has taken the focus, hand it to the field.
        window.defer(cx, move |window, cx| focus.update(cx, |s, cx| s.focus(window, cx)));
    }
}

impl Render for TlsPassThroughPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let buttons = settings_parts::sized_column(
            vec![
                ui::button("tls-add", "Add").on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.add(window, cx))),
                ui::button("tls-edit", "Edit").on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.edit(window, cx))),
                ui::button("tls-remove", "Remove").on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.remove(cx))),
                ui::button_tip("tls-paste", "Paste", "Add one entry per line from the clipboard").on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.paste(cx))),
            ],
            &["Add", "Edit", "Remove", "Paste"],
            cx,
        );
        let settings = self.ctx.settings().clone();
        let auto = div().flex().flex_none().items_center().h(px(20.)).pl(px(2.)).child(ui::check("tls-auto-add", AUTO, TlsPassThrough::auto_add(&settings)).on_change(
            move |on, window, _| {
                settings.set_bool(TlsPassThrough::AUTO_ADD_KEY, on);
                window.refresh();
            },
        ));
        sections::column(
            0.0,
            [
                sections::beside_table(buttons, settings_parts::table("tls-table", &self.table, 516.0, 150.0)).into_any_element(),
                sections::gap(5.0).into_any_element(),
                auto.into_any_element(),
            ],
        )
    }
}
