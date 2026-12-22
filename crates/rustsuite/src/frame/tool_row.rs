//! The main tab row: one tab per tool, with its unread dot.

use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rustsuite_core::ui::MessageActions;
use rustsuite_ui::glyphs::{self, Glyph};
use rustsuite_ui::theme::flat_tabbed_pane::{LABEL_INSET, TAB_INSETS, shown_title, tab_height};
use rustsuite_ui::theme::palette;
use rustsuite_ui::ui::{self, UiFont as _};

pub const DOT: &str = " \u{2022}";

/// The width kept clear at the row's right end for the icon strip.
pub const TAB_ROW_RESERVE: f32 = 124.0;

pub const SCROLL_BUTTON: f32 = 16.0;

/// Between the agent's icon and its title.
const ICON_GAP: f32 = 5.0;

/// A tool's name, or its tab's title, as shown.
pub fn capitalise(s: &str) -> String {
    if is_agent(s) { s.replacen(MessageActions::AGENT, "AI Agent", 1) } else { shown_title(s) }
}

fn is_agent(title: &str) -> bool {
    plain_title(title) == MessageActions::AGENT
}

/// The agent's icon, which carries the accent: as the colour of the title it would be too faint in some themes.
fn agent_icon() -> Glyph {
    glyphs::sparkle(ui::font_height().min(16.0), palette().accent)
}

pub fn plain_title(title: &str) -> String {
    title.strip_suffix(DOT).unwrap_or(title).to_string()
}

/// 15px before the title, 15 + 3 after.
pub fn tab_width(title: &str, cx: &App) -> f32 {
    let icon = if is_agent(title) { agent_icon().width() + ICON_GAP } else { 0.0 };
    icon + ui::text_width(&capitalise(title), ui::font_size(), false, cx) + LABEL_INSET + TAB_INSETS[3] + 3.0
}

/// Scrolls back to a tab before `first`, and on by whole tabs until `selected` fits in `room`.
pub fn first_visible(widths: &[f32], room: f32, selected: usize, first: usize) -> usize {
    if selected >= widths.len() {
        return first.min(widths.len().saturating_sub(1));
    }
    if selected < first {
        return selected;
    }
    let mut first = first;
    while first < selected && widths[first..=selected].iter().sum::<f32>() > room {
        first += 1;
    }
    first
}

type Chosen = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// Tabs that do not fit scroll by whole tabs behind two arrow buttons. A tab is chosen on the
/// press. Each tab is `(id, i)` for headless tests.
#[derive(IntoElement)]
pub struct ToolRow {
    id: ElementId,
    titles: Vec<SharedString>,
    selected: Option<usize>,
    first: usize,
    width: f32,
    on_select: Option<Chosen>,
    on_scroll: Option<Chosen>,
    strip: Option<AnyElement>,
}

impl ToolRow {
    pub fn new(id: impl Into<ElementId>, titles: Vec<SharedString>, selected: Option<usize>, width: f32) -> Self {
        ToolRow { id: id.into(), titles, selected, first: 0, width, on_select: None, on_scroll: None, strip: None }
    }

    /// The first tab in view; the ones before it are scrolled past.
    pub fn first(mut self, first: usize) -> Self {
        self.first = first;
        self
    }

    pub fn on_select(mut self, f: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(f));
        self
    }

    pub fn on_scroll(mut self, f: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_scroll = Some(Rc::new(f));
        self
    }

    pub fn strip(mut self, strip: impl IntoElement) -> Self {
        self.strip = Some(strip.into_any_element());
        self
    }
}

impl RenderOnce for ToolRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = palette();
        let h = tab_height();
        let widths: Vec<f32> = self.titles.iter().map(|t| tab_width(t, cx)).collect();
        let area = (self.width - TAB_ROW_RESERVE).max(0.0);
        let scrolls = widths.iter().sum::<f32>() > area;
        let room = if scrolls { (area - 2.0 * SCROLL_BUTTON).max(0.0) } else { area };
        let first = if scrolls { self.first.min(self.titles.len().saturating_sub(1)) } else { 0 };
        let last_fits = widths[first..].iter().sum::<f32>() <= room;
        let id = self.id.clone();
        let tabs = self.titles.iter().enumerate().skip(first).map(|(i, title)| {
            let sel = Some(i) == self.selected;
            let agent = is_agent(title);
            let under = if sel { p.bg } else { p.content };
            let on_select = self.on_select.clone();
            div()
                .id((id.clone(), i.to_string()))
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .h(px(h))
                .pl(px(LABEL_INSET))
                .pr(px(TAB_INSETS[3] + 3.0))
                .bg(if agent { under.blend(p.accent.opacity(0.1)) } else { under })
                .when(agent, |d| d.gap(px(ICON_GAP)).child(agent_icon()))
                .child(
                    div()
                        .relative()
                        .top(px(1.0))
                        .plain_font()
                        .line_height(px(ui::font_height()))
                        .text_color(if sel || agent { p.tab_text_on } else { p.tab_text })
                        .whitespace_nowrap()
                        .child(ui::text(capitalise(title))),
                )
                .when(sel, |d| d.child(div().absolute().left_0().right_0().bottom_0().h(px(3.)).bg(p.accent)))
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    if let Some(f) = &on_select {
                        f(i, window, cx);
                    }
                })
                .test_support()
        });
        let arrow = |dir: u8, enabled: bool, to: usize| {
            let on_scroll = self.on_scroll.clone();
            let colour = if enabled { p.icon } else { p.border };
            div()
                .id((self.id.clone(), if dir == 3 { "back" } else { "on" }))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .w(px(SCROLL_BUTTON))
                .h(px(h))
                .child(glyphs::chevron(12.0, colour, dir, 1.2))
                .when(enabled, |d| {
                    d.cursor_pointer().on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cx.stop_propagation();
                        if let Some(f) = &on_scroll {
                            f(to, window, cx);
                        }
                    })
                })
                .test_support()
        };
        let arrows = scrolls.then(|| div().flex().flex_none().child(arrow(3, first > 0, first.saturating_sub(1))).child(arrow(0, !last_fits, first + 1)));
        div()
            .id(self.id.clone())
            .relative()
            .flex()
            .flex_col()
            .flex_none()
            .w_full()
            .bg(p.content)
            .child(div().flex().items_center().h(px(h)).w_full().child(div().flex().flex_none().h_full().w(px(room)).overflow_hidden().children(tabs)).children(arrows))
            .child(div().w_full().h(px(1.)).bg(p.border))
            .when_some(self.strip, |d, strip| d.child(div().absolute().top_0().right(px(11.)).h(px(h)).flex().items_center().child(strip)))
    }
}
