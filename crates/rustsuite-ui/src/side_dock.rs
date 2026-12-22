//! A view with panes beside it, opened by a strip of vertical tabs on the edge.

use std::rc::Rc;

use gpui_kit::component::resizable::{ResizableState, h_resizable, resizable_panel};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::glyphs::Glyph;
use crate::side_panel;
use crate::theme::palette;
use crate::ui;
use crate::vertical_tab::{self, vertical_tab};

/// The pane's opening width at 13px.
pub const WIDTH: f32 = 455.0;

#[derive(Clone)]
pub struct Item {
    pub name: SharedString,
    pub pane: AnyView,
    pub mark: Option<Glyph>,
}

impl Item {
    pub fn new(name: &str, pane: impl Into<AnyView>, mark: Option<Glyph>) -> Self {
        Item { name: name.to_string().into(), pane: pane.into(), mark }
    }
}

/// Which pane shows and where. The dock's owner keeps it, so that it outlives a tab change.
pub struct DockState {
    /// The `left` and `collapsed` it was last built with; other ones start it afresh.
    start: Option<(bool, bool)>,
    left: bool,
    shown: usize,
    open: bool,
    sized: bool,
    divider: Entity<ResizableState>,
}

impl DockState {
    pub fn new(cx: &mut App) -> Entity<DockState> {
        let divider = ui::divider(cx);
        cx.new(|_| DockState { start: None, left: false, shown: 0, open: false, sized: false, divider })
    }

    /// On this side, at its opening width.
    fn place(&mut self, left: bool, cx: &mut Context<Self>) {
        self.left = left;
        self.open = true;
        self.divider = ui::divider(cx);
        cx.notify();
    }
}

#[derive(IntoElement)]
pub struct SideDock {
    state: Entity<DockState>,
    main: AnyElement,
    items: Vec<Item>,
    left: bool,
    collapsed: bool,
    width: f32,
    gear_tip: SharedString,
    on_gear: crate::ui::Callback,
}

/// `main` is the view the panes stand beside; `collapsed` starts with only the strip showing.
pub fn build(
    state: &Entity<DockState>,
    main: impl IntoElement,
    items: Vec<Item>,
    left: bool,
    collapsed: bool,
    gear_tip: &str,
    on_gear: impl Fn(&mut Window, &mut App) + 'static,
) -> SideDock {
    SideDock { state: state.clone(), main: main.into_any_element(), items, left, collapsed, width: WIDTH, gear_tip: gear_tip.to_string().into(), on_gear: Rc::new(on_gear) }
}

impl SideDock {
    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }
}

impl RenderOnce for SideDock {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = palette();
        let state = self.state;
        let id = ElementId::from(("side-dock", state.entity_id()));
        let start = Some((self.left, self.collapsed));
        if state.read(cx).start != start {
            let divider = ui::divider(cx);
            state.update(cx, |s, _| *s = DockState { start, left: self.left, shown: 0, open: !self.collapsed, sized: false, divider });
        }
        let (left, shown, open) = {
            let s = state.read(cx);
            (s.left, s.shown.min(self.items.len().saturating_sub(1)), s.open)
        };
        let strip_w = vertical_tab::width() + 1.0;

        let tabs = self.items.iter().enumerate().map(|(i, it)| {
            let st = state.clone();
            let tab = vertical_tab((id.clone(), format!("tab-{i}")), &it.name).selected(open && i == shown).on_click(move |_, cx| {
                st.update(cx, |s, cx| {
                    s.shown = i;
                    if !s.open {
                        s.place(s.left, cx);
                    }
                    cx.notify();
                })
            });
            match &it.mark {
                Some(m) => tab.mark(m.clone()),
                None => tab,
            }
        });
        let gear_action = self.on_gear.clone();
        let strip = div()
            .flex()
            .flex_col()
            .flex_none()
            .h_full()
            .w(px(strip_w))
            .bg(p.bg)
            .border_color(ui::grid())
            .map(|d| if left { d.border_r_1() } else { d.border_l_1() })
            .child(div().flex_1().min_h_0().overflow_hidden().flex().flex_col().children(tabs))
            .child(side_panel::gear((id.clone(), "gear".to_string()), &self.gear_tip, move |window, cx| gear_action(window, cx)));

        let main = div().size_full().min_w_0().child(self.main);
        if !open || self.items.is_empty() {
            let divider = div().flex_none().w(px(1.)).h_full().bg(p.border);
            let measure = measure_once(state.clone(), strip_w + self.width + 420.0);
            return div()
                .id(id)
                .relative()
                .size_full()
                .flex()
                .map(|d| if left { d.child(strip).child(divider).child(main) } else { d.child(main).child(divider).child(strip) })
                .child(measure)
                .into_any_element();
        }

        let item = &self.items[shown];
        let (side_state, close_state) = (state.clone(), state.clone());
        let header = side_panel::header(
            (id.clone(), "header".to_string()),
            &item.name,
            if left { 0 } else { 1 },
            move |w, _, cx| side_state.update(cx, |s, cx| s.place(w == 0, cx)),
            move |_, cx| {
                close_state.update(cx, |s, cx| {
                    s.open = false;
                    cx.notify();
                })
            },
        );
        let side = div().flex().flex_col().flex_1().min_w_0().h_full().bg(p.bg).child(header).child(div().flex_1().min_h_0().child(item.pane.clone()));
        let dock = div().flex().size_full().bg(p.bg).map(|d| if left { d.child(strip).child(side) } else { d.child(side).child(strip) });
        let dock_panel = resizable_panel().size(px(strip_w + self.width)).fixed().child(dock);
        let main_panel = resizable_panel().child(main);
        let divider = state.read(cx).divider.clone();
        let group = h_resizable(("split", divider.entity_id())).with_state(&divider);
        let group = if left { group.child(dock_panel).child(main_panel) } else { group.child(main_panel).child(dock_panel) };
        let measure = measure_once(state, strip_w + self.width + 420.0);
        div().id(id).relative().size_full().child(group).child(measure).into_any_element()
    }
}

/// The first time the dock is laid out narrower than `room`, it closes its pane.
fn measure_once(state: Entity<DockState>, room: f32) -> impl IntoElement {
    canvas(
        move |bounds, _, cx| {
            if state.read(cx).sized {
                return;
            }
            let narrow = f32::from(bounds.size.width) < room;
            state.update(cx, |s, cx| {
                s.sized = true;
                if narrow && s.open {
                    s.open = false;
                    cx.notify();
                }
            });
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_full()
}
