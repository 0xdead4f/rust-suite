//! The numbered-tab strip Repeater and Intruder use: closable pills, a "+" tab, a search mark and a
//! collapse chevron. The tabs are the owner's.

use std::rc::Rc;

use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::glyphs::{self, Cap, Glyph, Join};
use crate::theme::palette;
use crate::theme::pill_tabbed_pane::{AREA_INSETS, GAP, HEIGHT, pill};
use crate::ui::{self, UiFont as _};

type Index = crate::ui::Choice<usize>;
type Menu = Rc<dyn Fn(usize, PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu>;

fn fold_mark() -> Glyph {
    Glyph::new("tabstrip-fold", 11.0, 7.0, palette().text, |g| {
        g.stroke(1.3, Cap::Round, Join::Round);
        g.poly(&[(0.9, 6.1), (5.5, 1.0), (10.1, 6.1)], false, false);
    })
}

/// The tab the hotkey action `name` goes to from tab `at` of `len`, round past either end; `None`
/// for any other action.
pub fn tab_for_hotkey(name: &str, at: usize, len: usize) -> Option<usize> {
    let by = match name {
        "Go to next tab" => 1,
        "Go to previous tab" => len.checked_sub(1)?,
        _ => return None,
    };
    (at + by).checked_rem(len)
}

#[derive(IntoElement)]
pub struct TabStrip {
    id: ElementId,
    titles: Vec<SharedString>,
    selected: usize,
    content: Option<AnyElement>,
    on_select: Option<Index>,
    on_close: Option<Index>,
    on_rename: Option<Index>,
    on_new: Option<crate::ui::Callback>,
    menu: Option<Menu>,
}

pub fn wrap(id: impl Into<ElementId>, titles: Vec<SharedString>, selected: usize) -> TabStrip {
    TabStrip { id: id.into(), titles, selected, content: None, on_select: None, on_close: None, on_rename: None, on_new: None, menu: None }
}

impl TabStrip {
    pub fn content(mut self, content: impl IntoElement) -> Self {
        self.content = Some(content.into_any_element());
        self
    }

    /// Told a tab chosen by a press on it or by "Search tabs".
    pub fn on_select(mut self, f: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(f));
        self
    }

    /// Never called while there is only one tab.
    pub fn on_close(mut self, f: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(f));
        self
    }

    /// The new tab is expected to select itself.
    pub fn on_new(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_new = Some(Rc::new(f));
        self
    }

    /// Both are told the tab that was clicked.
    pub fn tab_menu(
        mut self,
        menu: impl Fn(usize, PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static,
        on_double_click: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.menu = Some(Rc::new(menu));
        self.on_rename = Some(Rc::new(on_double_click));
        self
    }
}

impl RenderOnce for TabStrip {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = palette();
        // The collapse chevron moves the row between the top and the bottom of the pane.
        let bottom = window.use_keyed_state((self.id.clone(), "bottom".to_string()), cx, |_, _| false);
        let at_bottom = *bottom.read(cx);
        let n = self.titles.len();
        let fh = ui::font_height();
        let tabs = self.titles.iter().enumerate().map(|(i, title)| {
            let sel = i == self.selected;
            let lw = ui::text_width(title, ui::font_size(), false, cx).ceil();
            // Room for the close mark whether or not it is showing: only the selected tab shows it.
            let w = (lw + 37.0).max(44.0);
            let label_x = if sel { 7.0 } else { ((w - lw) / 2.0).floor() - 1.0 };
            let label_y = ((HEIGHT - 3.0 - fh) / 2.0).floor() + 2.0;
            let on_close = self.on_close.clone();
            let close = glyphs::button((self.id.clone(), format!("close-{i}")), glyphs::trimmed(glyphs::cross(13.0, p.text)), "Close tab", move |window, cx| {
                if let Some(f) = &on_close
                    && n > 1
                {
                    f(i, window, cx);
                }
            })
            .pt(px(0.))
            .pb(px(0.))
            .pl(px(0.))
            .pr(px(0.))
            .absolute()
            .left(px(w - 17.0))
            .top(px(9.));
            let head = div()
                .size_full()
                .relative()
                .child(div().absolute().left(px(label_x)).top(px(label_y)).plain_font().line_height(px(fh)).whitespace_nowrap().text_color(p.tab_text_on).child(title.clone()))
                .when(sel, |d| d.child(close));
            let (on_select, on_rename) = (self.on_select.clone(), self.on_rename.clone());
            let tab = pill((self.id.clone(), format!("tab-{i}")), w, sel, true, head).mr(px(GAP)).on_mouse_down(MouseButton::Left, move |e, window, cx| {
                if e.click_count == 2 {
                    if let Some(f) = &on_rename {
                        f(i, window, cx);
                    }
                } else if let Some(f) = &on_select {
                    f(i, window, cx);
                }
            });
            match self.menu.clone() {
                Some(menu) => tab.context_menu(move |m, window, cx| menu(i, m, window, cx)).into_any_element(),
                None => tab.into_any_element(),
            }
        });
        let plus_glyph = glyphs::trimmed(glyphs::plus(15.0, p.text));
        let plus_w = plus_glyph.width() + 8.0;
        let on_new = self.on_new.clone();
        let plus = pill((self.id.clone(), "plus".to_string()), plus_w, false, false, div().size_full().flex().items_center().justify_center().child(plus_glyph))
            .mr(px(GAP))
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                if let Some(f) = &on_new {
                    f(window, cx);
                }
            });

        let titles = self.titles.clone();
        let (find_select, find_new) = (self.on_select.clone(), self.on_new.clone());
        let find = glyphs::button((self.id.clone(), "find".to_string()), glyphs::trimmed(glyphs::search_left(16.0, p.text)), "Search tabs", move |window, cx| {
            let (titles, on_select, on_new) = (titles.clone(), find_select.clone(), find_new.clone());
            ui::input_dialog(window, cx, "Input", "Tab name or number:", move |q, window, cx| {
                if q.trim().is_empty() {
                    return;
                }
                let q = q.to_lowercase();
                if let Some(i) = titles.iter().position(|t| t.to_lowercase().contains(&q)) {
                    if let Some(f) = &on_select {
                        f(i, window, cx);
                    }
                } else if "+".contains(q.as_str())
                    && let Some(f) = &on_new
                {
                    f(window, cx);
                }
            });
        })
        .pt(px(0.))
        .pb(px(0.))
        .pl(px(0.))
        .pr(px(0.));
        let fold = glyphs::button((self.id.clone(), "fold".to_string()), fold_mark(), "Collapse the tab strip", move |_, cx| {
            bottom.update(cx, |b, cx| {
                *b = !*b;
                cx.notify();
            })
        })
        .pt(px(0.))
        .pb(px(0.))
        .pl(px(0.))
        .pr(px(0.));
        let [top, left, below, right] = AREA_INSETS;
        let row = div()
            .relative()
            .flex_none()
            .w_full()
            .min_h(px(top + HEIGHT + below))
            .child(div().flex().flex_wrap().items_start().pt(px(top)).pl(px(left)).pb(px(below)).pr(px(right)).children(tabs).child(plus))
            .child(div().absolute().right(px(13.)).top_0().h(px(top + HEIGHT + below)).flex().items_center().gap(px(9.)).child(find).child(fold));
        let rule = div().flex_none().w_full().h(px(1.)).bg(p.border);
        let body = div().flex_1().min_h_0().children(self.content);
        div().id(self.id).size_full().flex().flex_col().map(|d| if at_bottom { d.child(body).child(rule).child(row) } else { d.child(row).child(rule).child(body) })
    }
}

/// Where the selection lands after some tabs closed, by the ids before and after: the selected
/// index is kept, less one for each tab closed before it. `None` when that is the "+" tab, which
/// opens a new one.
pub fn tab_landing(before: &[u64], after: &[u64], selected: Option<u64>) -> Option<usize> {
    let at = selected.and_then(|id| before.iter().position(|x| *x == id)).unwrap_or(0);
    let landing = at - before[..at].iter().filter(|x| !after.contains(x)).count();
    (landing < after.len()).then_some(landing)
}

#[cfg(test)]
mod tests {
    use super::tab_landing;

    #[test]
    fn the_selection_keeps_its_place_when_tabs_close() {
        let abc = [1, 2, 3];
        // C closes while A is selected: A keeps its place.
        assert_eq!(tab_landing(&abc, &[1, 2], Some(1)), Some(0));
        // The selected C, the last tab, closes: the place is now "+".
        assert_eq!(tab_landing(&abc, &[1, 2], Some(3)), None);
        // The selected B closes: C takes its place.
        assert_eq!(tab_landing(&abc, &[1, 3], Some(2)), Some(1));
        // All but B close while C is selected.
        assert_eq!(tab_landing(&abc, &[2], Some(3)), None);
        // All but the selected A close.
        assert_eq!(tab_landing(&abc, &[1], Some(1)), Some(0));
    }
}
