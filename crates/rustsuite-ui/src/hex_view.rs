//! A 16-column hex editor over a message's bytes, with an offset and an ASCII column.

use std::rc::Rc;

use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::theme::palette;
use crate::ui::{self, UiFont as _};

use rustsuite_core::ui::HexView as Model;

/// Told a committed cell: its row, its column and the text typed.
pub type CommitListener = Rc<dyn Fn(usize, usize, String, &mut Window, &mut App)>;

/// Shares of the width the offset column leaves.
const BYTE_W: f32 = 26.0;
const ASCII_W: f32 = 160.0;
const ROW_H: f32 = 18.0;

fn column_w(col: usize, cx: &App) -> Length {
    match col {
        // Eight digits and the cell's padding and border.
        0 => px(ui::mono_width("00000000", cx) + 4.0).into(),
        17 => relative(ASCII_W / (16.0 * BYTE_W + ASCII_W)).into(),
        _ => relative(BYTE_W / (16.0 * BYTE_W + ASCII_W)).into(),
    }
}

/// The offset column, then the rest in a box of their own, which their widths are shares of.
fn columns(mut cells: impl Iterator<Item = AnyElement>) -> [AnyElement; 2] {
    let offset = cells.next().expect("the offset column");
    [offset, div().flex().flex_1().min_w_0().h_full().children(cells).into_any_element()]
}

/// (row, column)
type Cell = (usize, usize);

pub struct HexView {
    data: Vec<u8>,
    editable: bool,
    focus: FocusHandle,
    /// The anchor and the lead.
    sel: Option<(Cell, Cell)>,
    editing: Option<(Cell, Entity<InputState>)>,
    on_commit: Option<CommitListener>,
    scroll: UniformListScrollHandle,
    _subs: Vec<Subscription>,
}

impl HexView {
    pub fn new(editable: bool, cx: &mut Context<Self>) -> Self {
        HexView { data: Vec::new(), editable, focus: cx.focus_handle(), sel: None, editing: None, on_commit: None, scroll: UniformListScrollHandle::new(), _subs: Vec::new() }
    }

    pub fn set_data(&mut self, data: Vec<u8>, cx: &mut Context<Self>) {
        if self.data != data {
            self.data = data;
            self.editing = None;
            cx.notify();
        }
    }

    /// Called after the byte is written here.
    pub fn on_commit(&mut self, f: impl Fn(usize, usize, String, &mut Window, &mut App) + 'static) {
        self.on_commit = Some(Rc::new(f));
    }

    fn rows(&self) -> usize {
        Model::row_count(self.data.len())
    }

    fn selected(&self, (r, c): Cell) -> bool {
        self.sel.is_some_and(|((ar, ac), (lr, lc))| (ar.min(lr)..=ar.max(lr)).contains(&r) && (ac.min(lc)..=ac.max(lc)).contains(&c))
    }

    fn press(&mut self, cell: Cell, extend: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.commit(window, cx);
        self.sel = Some(match (extend, self.sel) {
            (true, Some((anchor, _))) => (anchor, cell),
            _ => (cell, cell),
        });
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn drag(&mut self, cell: Cell, cx: &mut Context<Self>) {
        if let Some((anchor, lead)) = self.sel
            && lead != cell
        {
            self.sel = Some((anchor, cell));
            cx.notify();
        }
    }

    fn edit(&mut self, cell: Cell, text: String, window: &mut Window, cx: &mut Context<Self>) {
        if !Model::is_cell_editable(self.editable, self.data.len(), cell.0, cell.1) {
            return;
        }
        let end = text.len();
        let input = cx.new(|cx| InputState::new(window, cx).default_value(text));
        self._subs = vec![cx.subscribe_in(&input, window, |this, _, e: &InputEvent, window, cx| match e {
            InputEvent::PressEnter { .. } | InputEvent::Blur => this.commit(window, cx),
            _ => {}
        })];
        // What is typed goes after the value, so the last two digits are the byte.
        input.update(cx, |s, cx| {
            s.set_selected_range(end..end, cx);
            s.focus(window, cx);
        });
        self.editing = Some((cell, input));
        cx.notify();
    }

    fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(((row, col), input)) = self.editing.take() else { return };
        self._subs.clear();
        let text = input.read(cx).value().to_string();
        Model::set_value_at(&mut self.data, row, col, &text);
        if let Some(f) = self.on_commit.clone() {
            f(row, col, text, window, cx);
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.take().is_some() {
            self._subs.clear();
            self.focus.focus(window, cx);
            cx.notify();
        }
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.is_some() {
            if e.keystroke.key == "escape" {
                self.cancel(window, cx);
                cx.stop_propagation();
            }
            return;
        }
        let Some((anchor, (r, c))) = self.sel else { return };
        let m = &e.keystroke.modifiers;
        let rows = self.rows().max(1);
        let to = match e.keystroke.key.as_str() {
            "left" => Some((r, c.saturating_sub(1))),
            "right" => Some((r, (c + 1).min(Model::COLUMNS - 1))),
            "up" => Some((r.saturating_sub(1), c)),
            "down" => Some(((r + 1).min(rows - 1), c)),
            _ => None,
        };
        if let Some(cell) = to {
            self.sel = Some((if m.shift { anchor } else { cell }, cell));
            self.scroll.scroll_to_item(cell.0, ScrollStrategy::Nearest);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if matches!(e.keystroke.key.as_str(), "enter" | "f2") {
            self.edit((r, c), Model::value_at(&self.data, r, c), window, cx);
            cx.stop_propagation();
            return;
        }
        if let Some(ch) = e.keystroke.key_char.as_deref().filter(|k| !m.control && !m.platform && !m.alt && !k.chars().any(char::is_control)) {
            let text = Model::value_at(&self.data, r, c) + ch;
            self.edit((r, c), text, window, cx);
            cx.stop_propagation();
        }
    }

    fn render_row(&self, row: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = palette();
        let zebra = row % 2 == 1;
        let cells = (0..Model::COLUMNS).map(|col| {
            let sel = self.selected((row, col));
            let fg = match col {
                _ if sel => p.text,
                0 => p.hex_offset,
                17 => p.hex_ascii,
                _ => p.text,
            };
            let base = div()
                .id(("hex-cell", row * Model::COLUMNS + col))
                .flex()
                .items_center()
                .h_full()
                .flex_none()
                .w(column_w(col, cx))
                .overflow_hidden()
                .whitespace_nowrap()
                .px(px(1.))
                .text_color(fg)
                .when(sel, |d| d.bg(p.accent_light))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                        if e.click_count >= 2 {
                            this.press((row, col), false, window, cx);
                            this.edit((row, col), Model::value_at(&this.data, row, col), window, cx);
                            // The view's own focus handling would take the focus back from the cell.
                            window.prevent_default();
                        } else {
                            this.press((row, col), e.modifiers.shift, window, cx);
                        }
                    }),
                )
                .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, cx| {
                    if e.pressed_button == Some(MouseButton::Left) {
                        this.drag((row, col), cx);
                    }
                }));
            match &self.editing {
                Some((cell, input)) if *cell == (row, col) => {
                    base.on_mouse_down_out(ui::end_typing(input)).child(Input::new(input).appearance(false).mono_font(cx).xsmall()).test_support().into_any_element()
                }
                _ => base
                    .child(
                        div()
                            .w_full()
                            .text_ellipsis()
                            .map(|d| match col {
                                0 => d.text_right(),
                                17 => d.text_left(),
                                _ => d.text_center(),
                            })
                            .child(Model::value_at(&self.data, row, col)),
                    )
                    .test_support()
                    .into_any_element(),
            }
        });
        div().id(("hex-row", row)).flex().w_full().h(px(ROW_H)).bg(if zebra { ui::zebra() } else { p.content }).children(columns(cells))
    }
}

impl Focusable for HexView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for HexView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette();
        // ponytail: the header's height is approximated (font line + 9).
        let header =
            div().flex().flex_none().w_full().h(px(ui::font_height() + 9.0)).bg(p.header).border_b_1().border_color(p.border).children(columns((0..Model::COLUMNS).map(|col| {
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .h_full()
                    .w(column_w(col, cx))
                    .border_r_1()
                    .border_color(p.border)
                    .text_color(p.text)
                    .child(Model::column_name(col))
                    .into_any_element()
            })));
        let rows = self.rows();
        div()
            .id("hex-view")
            .track_focus(&self.focus)
            .key_context("HexView")
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| this.key(e, window, cx)))
            .size_full()
            .flex()
            .flex_col()
            .bg(p.content)
            .border_1()
            .border_color(ui::grid())
            .mono_font(cx)
            .child(header)
            .child(
                uniform_list("hex-rows", rows, cx.processor(|this, range: std::ops::Range<usize>, _, cx| range.map(|row| this.render_row(row, cx)).collect::<Vec<_>>()))
                    .track_scroll(&self.scroll)
                    .flex_1()
                    .w_full(),
            )
    }
}
