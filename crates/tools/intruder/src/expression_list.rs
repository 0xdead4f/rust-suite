//! A list of expressions with Paste, Load, Remove, Clear and Add.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::table::TableState;
use gpui_kit::*;
use rustsuite_core::intruder as model;
use rustsuite_core::ui::io_message;
use rustsuite_ui::file_chooser::FileChooser;
use rustsuite_ui::ui::{self, DialogKind};

use crate::Changed;
use crate::util::{self, Lines};

pub struct ExpressionList {
    table: Entity<TableState<Lines>>,
    entry: Entity<InputState>,
}

impl EventEmitter<Changed> for ExpressionList {}

impl ExpressionList {
    pub fn new(items: &[&str], window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut lines = Lines::new("expression", "Expression", 200.0, cx);
        lines.rows = items.iter().map(|s| s.to_string()).collect();
        let table = cx.new(|cx| TableState::new(lines, window, cx));
        util::follow_selection(&table, cx);
        let entry = cx.new(|cx| ui::field_state("", window, cx).placeholder("Enter a new item"));
        cx.subscribe_in(&entry, window, |this, _, e: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = e {
                this.add_entry(window, cx);
            }
        })
        .detach();
        ExpressionList { table, entry }
    }

    pub fn items(&self, cx: &App) -> Vec<String> {
        self.table.read(cx).delegate().rows.iter().filter(|s| !s.is_empty()).cloned().collect()
    }

    pub fn set(&mut self, items: Vec<String>, cx: &mut Context<Self>) {
        self.edit(cx, move |rows| *rows = items);
    }

    fn add_all(&mut self, lines: Vec<String>, cx: &mut Context<Self>) {
        self.edit(cx, |rows| rows.extend(lines.into_iter().filter(|l| !l.is_empty())));
    }

    fn edit(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Vec<String>)) {
        self.table.update(cx, |t, cx| {
            let d = t.delegate_mut();
            f(&mut d.rows);
            if d.selected.is_some_and(|s| s >= d.rows.len()) {
                d.selected = None;
                t.clear_selection(cx);
            }
            t.refresh(cx);
            cx.notify();
        });
        cx.emit(Changed);
        cx.notify();
    }

    fn add_entry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let t = rustsuite_core::core::Bytes::trim(&self.entry.read(cx).value()).to_string();
        if t.is_empty() {
            return;
        }
        self.add_all(vec![t], cx);
        self.entry.update(cx, |e, cx| e.set_value("", window, cx));
    }

    fn remove(&mut self, cx: &mut Context<Self>) {
        if let Some(r) = self.table.read(cx).delegate().selected {
            self.edit(cx, move |rows| {
                if r < rows.len() {
                    rows.remove(r);
                }
            });
            util::select(&self.table, None, cx);
        }
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) else { return };
        self.add_all(model::split_lines(&text), cx);
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        FileChooser::new().show_open_dialog(window, cx, move |path, window, cx| {
            let Some(path) = path else { return };
            let _ = me.update(cx, |_, cx| {
                cx.spawn_in(window, async move |this, cx| {
                    let p = path.clone();
                    let read = cx.background_executor().spawn(async move { model::read_file_lines(&p) }).await;
                    let _ = this.update_in(cx, |v: &mut Self, window, cx| match read {
                        Ok(lines) => v.add_all(lines, cx),
                        Err(e) => ui::message_dialog(window, cx, DialogKind::Error, "Load", format!("Could not read the file: {}", io_message(&e, &path))),
                    });
                })
                .detach();
            });
        });
    }
}

impl Render for ExpressionList {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let buttons = vec![
            ui::button("expr-paste", "Paste").on_click(cx.listener(|v, _: &ClickEvent, _, cx| v.paste(cx))),
            ui::button_tip("expr-load", "Load...", "Load expressions from a file, one per line").on_click(cx.listener(|v, _: &ClickEvent, window, cx| v.load(window, cx))),
            ui::button("expr-remove", "Remove").on_click(cx.listener(|v, _: &ClickEvent, _, cx| v.remove(cx))),
            ui::button("expr-clear", "Clear").on_click(cx.listener(|v, _: &ClickEvent, _, cx| v.edit(cx, |rows| rows.clear()))),
        ];
        let (column, w) = util::button_column(buttons, cx);
        let add = ui::button("expr-add", "Add").w(px(w)).on_click(cx.listener(|v, _: &ClickEvent, window, cx| v.add_entry(window, cx)));
        div()
            .flex()
            .flex_col()
            .w_full()
            .gap(px(5.))
            .child(div().flex().w_full().gap(px(5.)).child(column).child(div().flex_1().min_w_0().h(px(150.)).child(util::fitted_table(&self.table, false))))
            .child(div().flex().items_center().w_full().gap(px(5.)).child(add).child(div().flex_1().min_w_0().child(ui::field(&self.entry))))
    }
}
