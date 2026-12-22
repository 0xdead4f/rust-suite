//! The request with its `§` payload markers, and the attack type.

use std::ops::Range;
use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::IndexPath;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::{
    Editor, EditorState, InputEvent, InputState, RangeDecoration, RangeDecorationCollection, RangeDecorationStyle, TabSize, TextDecoration, TextDecorationCollection,
};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::select::SelectEvent;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rustsuite_core::core::{Bytes, HttpMessage};
use rustsuite_core::intruder::{self as model, AttackType, MARK};
use rustsuite_ui::glyphs::{self, Cap, Glyph, Join};
use rustsuite_ui::line_gutter::LineGutter;
use rustsuite_ui::message_editor::search_bar;
use rustsuite_ui::theme::{self, hex, palette};
use rustsuite_ui::tool::MenuBuilder;
use rustsuite_ui::ui::{self, ComboItem, ComboState, DialogKind, Growth, UiFont as _};

use crate::Changed;
use crate::util;

pub const DEFAULT_REQUEST: &str = "POST /example?p1=§p1val§&p2=§p2val§ HTTP/1.0\r\nCookie: c=§cval§\r\nContent-Length: 17\r\n\r\np3=§p3val§&p4=§p4val§";

const ROW_PAD: f32 = 15.0;

pub struct PositionsPanel {
    area: Entity<EditorState>,
    fills: RangeDecorationCollection,
    inks: TextDecorationCollection,
    attack: Entity<ComboState>,
    attack_ix: usize,
    search: Entity<InputState>,
    search_at: usize,
    search_hits: usize,
    start: Option<ui::Callback>,
    menu: Option<MenuBuilder>,
    start_hidden: bool,
    append_placement: Rc<dyn Fn() -> bool>,
    target: Option<AnyView>,
    wrap: bool,
    /// The selection the markers were last painted for.
    painted_selection: Range<usize>,
    highlights: String,
    positions: String,
    length: String,
}

impl EventEmitter<Changed> for PositionsPanel {}

fn marker_fill() -> Hsla {
    if theme::is_dark() { hex(0x4A4A4A) } else { hex(0xDEDEDE) }
}

fn marker_text() -> Hsla {
    if theme::is_dark() { hex(0xFF8A80) } else { hex(0xA01010) }
}

fn circled_play() -> Glyph {
    Glyph::new("intruder-circled-play-14", 14., 14., hex(0xFFFFFF), |g| {
        g.stroke(1.2, Cap::Square, Join::Miter);
        g.ellipse(1., 1., 12., 12., false);
        g.poly(&[(5.6, 4.4), (9.6, 7.), (5.6, 9.6)], true, true);
    })
}

fn plural(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

impl PositionsPanel {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let area = cx.new(|cx| {
            EditorState::new(window, cx)
                .line_number(false)
                .folding(false)
                .searchable(false)
                .context_menu(false)
                .soft_wrap(false)
                .tab_size(TabSize { tab_size: 8, hard_tabs: true })
                .auto_close(false)
                .smart_indent(false)
                .indent_guides(false)
                .default_value(DEFAULT_REQUEST)
        });
        let fills = area.update(cx, |s, cx| s.create_range_decorations_collection(Vec::new(), cx));
        let inks = area.update(cx, |s, cx| s.create_decorations_collection(Vec::new(), cx));
        cx.subscribe(&area, |this, _, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change) {
                this.counts(cx);
            }
        })
        .detach();
        cx.observe(&area, |this, area, cx| {
            if area.read(cx).selected_range() != this.painted_selection {
                this.paint_markers(cx);
            }
        })
        .detach();
        let labels: Vec<&str> = AttackType::ordered().iter().map(|t| t.label()).collect();
        let attack = cx.new(|cx| ui::combo_state(labels, Some(0), window, cx));
        cx.subscribe(&attack, |this, _, e: &SelectEvent<Vec<ComboItem>>, cx| {
            if let SelectEvent::Confirm(Some(v)) = e
                && let Some(i) = AttackType::ordered().iter().position(|t| t.label() == v.as_ref())
            {
                this.attack_ix = i;
                cx.emit(Changed);
                cx.notify();
            }
        })
        .detach();
        let search = cx.new(|cx| ui::search_state(window, cx));
        cx.subscribe(&search, |this, _, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change) {
                this.search_at = 0;
                this.paint_markers(cx);
            }
        })
        .detach();
        let mut panel = PositionsPanel {
            area,
            fills,
            inks,
            attack,
            attack_ix: 0,
            search,
            search_at: 0,
            search_hits: 0,
            start: None,
            menu: None,
            start_hidden: false,
            append_placement: Rc::new(|| false),
            target: None,
            wrap: false,
            painted_selection: 0..0,
            highlights: String::new(),
            positions: String::new(),
            length: String::new(),
        };
        panel.counts(cx);
        panel
    }

    pub fn set_start_action(&mut self, f: impl Fn(&mut Window, &mut App) + 'static) {
        self.start = Some(Rc::new(f));
    }

    /// How an attack's own window shows its positions: without Start attack.
    pub fn hide_start(&mut self, cx: &mut Context<Self>) {
        self.start_hidden = true;
        cx.notify();
    }

    pub fn set_target_row(&mut self, target: impl Into<AnyView>, cx: &mut Context<Self>) {
        self.target = Some(target.into());
        cx.notify();
    }

    pub fn set_request(&mut self, req: Option<&HttpMessage>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(req) = req else { return };
        let text = Bytes::str(req.raw());
        self.set_text(text, window, cx);
        self.auto_place(window, cx);
    }

    pub fn attack_type(&self) -> AttackType {
        AttackType::ordered()[self.attack_ix]
    }

    pub fn set_attack_type(&mut self, t: AttackType, window: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = AttackType::ordered().iter().position(|o| *o == t) else { return };
        self.attack.update(cx, |s, cx| s.set_selected_index(Some(IndexPath::new(i)), window, cx));
        if i != self.attack_ix {
            self.attack_ix = i;
            cx.emit(Changed);
        }
        cx.notify();
    }

    /// The request's right-click menu.
    pub fn set_menu(&mut self, f: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static) {
        self.menu = Some(Rc::new(f));
    }

    /// Whether Auto puts an empty position after each value (true) or wraps it, asked each time.
    pub fn set_append_placement(&mut self, f: impl Fn() -> bool + 'static) {
        self.append_placement = Rc::new(f);
    }

    pub fn marked_text(&self, cx: &App) -> String {
        self.area.read(cx).value().to_string()
    }

    pub fn set_marked_text(&mut self, s: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.set_text(s.to_string(), window, cx);
    }

    pub fn position_count(&self, cx: &App) -> i32 {
        model::position_count(&self.marked_text(cx))
    }

    pub fn clear_positions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = model::strip_markers(&self.marked_text(cx));
        self.set_text(text, window, cx);
    }

    fn set_text(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.area.update(cx, |a, cx| a.set_value(text, window, cx));
        self.counts(cx);
    }

    fn add_marker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let r = self.area.read(cx).selected_range();
        let mark = MARK.to_string();
        self.area.update(cx, |a, cx| {
            if r.end > r.start {
                a.set_selected_range(r.end..r.end, cx);
                a.insert(mark.clone(), window, cx);
                a.set_selected_range(r.start..r.start, cx);
                a.insert(mark.clone(), window, cx);
            } else {
                a.set_selected_range(r.start..r.start, cx);
                a.insert(format!("{mark}{mark}"), window, cx);
            }
        });
        self.counts(cx);
    }

    fn auto_place(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = model::auto_place(&self.marked_text(cx), (self.append_placement)());
        self.set_text(text, window, cx);
        self.area.update(cx, |a, cx| a.set_selected_range(0..0, cx));
    }

    fn counts(&mut self, cx: &mut Context<Self>) {
        let text = self.marked_text(cx);
        self.positions = plural(model::position_count(&text) as usize, "payload position");
        self.length = format!("Length: {}", text.encode_utf16().count());
        self.paint_markers(cx);
        cx.emit(Changed);
        cx.notify();
    }

    /// Each position on a grey block with its text in the marker colour, then the search hits.
    /// A position spanning lines keeps the plain block; a selected one shows the selection.
    fn paint_markers(&mut self, cx: &mut Context<Self>) {
        let (text, sel) = {
            let a = self.area.read(cx);
            (a.value().to_string(), a.selected_range())
        };
        self.painted_selection = sel.clone();
        let mut fills = Vec::new();
        let mut inks = Vec::new();
        for r in model::marked_ranges(&text) {
            let one_line = !text[r.clone()].contains(['\n', '\r']);
            let selected = sel.start < sel.end && sel.start <= r.start && sel.end >= r.end;
            if !(one_line && selected) {
                fills.push(RangeDecoration::new(r.clone()).with_style(RangeDecorationStyle::Fill).with_color(marker_fill()));
            }
            if one_line {
                inks.push(TextDecoration::new(r, HighlightStyle { color: Some(marker_text()), ..Default::default() }));
            }
        }
        let q = self.search.read(cx).value().to_string();
        let hits = util::find_ignoring_case(&text, &q);
        self.search_hits = hits.len();
        fills.extend(hits.into_iter().map(|r| RangeDecoration::new(r).with_style(RangeDecorationStyle::Fill).with_color(palette().control_tint)));
        self.fills.set(fills, cx);
        self.inks.set(inks, cx);
        // With nothing searched for, the tinted payload positions are the highlights.
        let shown = if q.is_empty() { model::position_count(&text) as usize } else { self.search_hits };
        self.highlights = plural(shown, "highlight");
        cx.notify();
    }

    pub(crate) fn hotkey(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match name {
            "Search in editor" => self.search.update(cx, |s, cx| {
                s.focus(window, cx);
                s.select_all(window, cx);
            }),
            "Next search result in editor" => self.step(1, window, cx),
            "Previous search result in editor" => self.step(-1, window, cx),
            _ => return false,
        }
        true
    }

    fn step(&mut self, dir: i32, window: &mut Window, cx: &mut Context<Self>) {
        let q = self.search.read(cx).value().to_string();
        if q.is_empty() {
            return;
        }
        let at = util::find_ignoring_case(&self.marked_text(cx), &q);
        if at.is_empty() {
            return;
        }
        let n = at.len() as i32;
        self.search_at = ((self.search_at as i32 + dir + n) % n) as usize;
        let r = at[self.search_at].clone();
        self.area.update(cx, |a, cx| {
            a.set_selected_range(r, cx);
            a.focus(window, cx);
        });
    }

    fn set_wrap(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.wrap = on;
        self.area.update(cx, |a, cx| a.set_soft_wrap(on, window, cx));
        cx.notify();
    }

    fn band(content: impl IntoElement) -> Div {
        div().flex().items_center().w_full().flex_none().h(px(ui::tall(52.))).pt(px(ROW_PAD)).pb(px(ROW_PAD)).pl(px(15.)).pr(px(15.)).bg(palette().content).child(content)
    }

    fn rule() -> Div {
        div().w_full().flex_none().h(px(1.)).bg(ui::grid())
    }
}

impl Render for PositionsPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette();
        let outlined = self.start_hidden;
        let help = glyphs::IconButton::new("attack-help", glyphs::help(21., p.text)).tip("Intruder").p(px(0.)).on_click(|_, window, cx| {
            ui::message_dialog(
                window,
                cx,
                DialogKind::Info,
                "Intruder",
                "Choose an attack type, mark the payload positions in the request below, then configure the payloads on the right and start the attack.",
            )
        });
        let combo = div()
            .id("attack-type")
            .flex_1()
            .min_w_0()
            .map(|d| ui::tooltip(d, ui::tip("The attack type determines the way in which payloads are assigned to payload positions")))
            .child(ui::combo(&self.attack).when(outlined, |c| c.bg(p.content)));
        let start = self.start.clone();
        let start_button = ui::sized(
            ui::primary_button("start-attack", "Start attack", Some("Launch the attack with the current configuration"))
                .icon(circled_play())
                .gap(px(10.))
                .justify_start()
                .pt(px(3.))
                .pl(px(11.))
                .pb(px(3.))
                .pr(px(10.))
                .on_click(move |_, window, cx| {
                    if let Some(f) = &start {
                        f(window, cx)
                    }
                }),
            124.,
            Growth::Text { text: "Start attack", bold: true },
            cx,
        );
        let attack_row = Self::band(div().flex().items_center().w_full().gap(px(10.)).child(help).child(combo).when(!self.start_hidden, |d| d.child(start_button)));

        let marker = |id: &'static str, text: &str, tip: &str| ui::button_tip(id, text, tip).outlined(outlined);
        let pos_row = Self::band(
            div()
                .flex()
                .items_center()
                .child(ui::label("Positions").h(px(ui::tall(22.))).flex().items_center())
                .child(div().w(px(10.)))
                .child(marker("add-mark", "Add §", "Insert a payload marker").on_click(cx.listener(|v, _: &ClickEvent, window, cx| v.add_marker(window, cx))))
                .child(div().w(px(5.)))
                .child(marker("clear-mark", "Clear §", "Clear all payload markers").on_click(cx.listener(|v, _: &ClickEvent, window, cx| v.clear_positions(window, cx))))
                .child(div().w(px(5.)))
                .child(
                    marker("auto-mark", "Auto §", "Automatically set a payload at each URL, cookie and body parameter")
                        .on_click(cx.listener(|v, _: &ClickEvent, window, cx| v.auto_place(window, cx))),
                ),
        );
        let target = Self::band(div().w_full().children(self.target.clone()));
        let header = div().flex().flex_col().w_full().flex_none().child(attack_row).child(Self::rule()).child(target).child(Self::rule()).child(pos_row).child(Self::rule());

        let editor = Editor::new(&self.area)
            .appearance(false)
            .bordered(false)
            .xsmall()
            .font_family(theme::mono_font_family(cx))
            .text_size(px(ui::font_size()))
            .line_height(px(ui::font_height()))
            .text_color(p.text)
            .h_full();
        let menu = self.menu.clone();
        let body = div()
            .id("positions-area")
            .flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .bg(p.content)
            .map(|d| {
                ui::tooltip(d, ui::tip("Use the § marker to define the beginning and end of each payload position; the inserted payload will replace the text between the markers"))
            })
            .child(LineGutter::new(&self.area))
            .child(div().flex_1().min_w_0().h_full().pt(px(2.)).pl(px(5.)).pb(px(2.)).pr(px(4.)).child(editor))
            .test_support()
            .context_menu(move |m, window, cx| match &menu {
                Some(build) => build(m, window, cx),
                None => m,
            });

        let me = cx.entity().downgrade();
        let (prev, next, menu_me) = (me.clone(), me.clone(), me.clone());
        let footer = search_bar("positions-search", &self.search)
            .on_help(|window, cx| {
                ui::message_dialog(
                    window,
                    cx,
                    DialogKind::Info,
                    "Payload positions",
                    "Select a value and press Add § to mark it, or press Auto § to mark every parameter. Each marked pair is one payload position.",
                )
            })
            .on_settings_menu(move |m, _, cx| {
                let wrap = menu_me.upgrade().is_some_and(|v| v.read(cx).wrap);
                let (w, c) = (menu_me.clone(), menu_me.clone());
                m.item(PopupMenuItem::new("Wrap lines").checked(wrap).on_click(move |_, window, cx| {
                    let _ = w.update(cx, |v, cx| v.set_wrap(!wrap, window, cx));
                }))
                .item(PopupMenuItem::new("Clear payload positions").on_click(move |_, window, cx| {
                    let _ = c.update(cx, |v, cx| v.clear_positions(window, cx));
                }))
            })
            .on_prev(move |window, cx| {
                let _ = prev.update(cx, |v, cx| v.step(-1, window, cx));
            })
            .on_next(move |window, cx| {
                let _ = next.update(cx, |v, cx| v.step(1, window, cx));
            })
            .count(div().plain_font().child(ui::text(self.highlights.clone())))
            .count(div().plain_font().child(ui::text(self.positions.clone())))
            .count(div().plain_font().child(ui::text(self.length.clone())));

        div().size_full().flex().flex_col().bg(p.bg).text_color(p.text).plain_font().child(header).child(body).child(footer)
    }
}
