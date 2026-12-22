//! The search box over every tool, inner tab and Settings page. The frame draws it where
//! [`position`] puts it and closes it when told [`Closed`].

use std::ops::Range;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rustsuite_core::core::Settings;
use rustsuite_core::ui::{Hotkeys, SettingsDialog};
use rustsuite_ui::glyphs;
use rustsuite_ui::theme::palette;
use rustsuite_ui::ui::{self, UiFont as _};

use super::tool_row::capitalise;

actions!(command_palette, [SelectPrevious, SelectNext, RunSelected, Dismiss]);

/// The keys are bound under "CommandPalette > Input", ahead of the field's own.
pub const CONTEXT: &str = "CommandPalette";

pub const PLACEHOLDER: &str = "Type to search actions and settings";

pub const ROW_HEIGHT: f32 = 30.0;

pub const LIST_SIZE: (f32, f32) = (640.0, 400.0);

/// The list, 8px padding each side, the 1px border each side.
pub const WIDTH: f32 = LIST_SIZE.0 + 2.0 * 8.0 + 2.0;

pub fn bind_keys(cx: &mut App) {
    let at = Some("CommandPalette > Input");
    cx.bind_keys([
        KeyBinding::new("up", SelectPrevious, at),
        KeyBinding::new("down", SelectNext, at),
        KeyBinding::new("enter", RunSelected, at),
        KeyBinding::new("escape", Dismiss, at),
    ]);
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Go {
    Tool { tool: String, sub: Option<String> },
    Settings(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub text: String,
    pub go: Go,
    pub hotkey: Option<String>,
}

pub fn hotkey_for(tool: &str, settings: Option<&Settings>) -> Option<String> {
    Some(Hotkeys::binding_of(settings, &format!("Go to {}", capitalise(tool)))).filter(|b| !b.is_empty())
}

/// `tools` is each tool's name as its tab carries it, with its inner tab titles.
pub fn entries(tools: &[(String, Vec<String>)], settings: Option<&Settings>) -> Vec<Entry> {
    let mut out = Vec::new();
    for (name, subs) in tools {
        let tool = capitalise(name);
        out.push(Entry { text: format!("Go to {tool}"), go: Go::Tool { tool: name.clone(), sub: None }, hotkey: hotkey_for(name, settings) });
        for sub in subs {
            out.push(Entry { text: format!("Go to {tool} > {sub}"), go: Go::Tool { tool: name.clone(), sub: Some(sub.clone()) }, hotkey: None });
        }
    }
    out.extend(SettingsDialog::PAGES.iter().map(|p| Entry { text: p.path(), go: Go::Settings(p.path()), hotkey: None }));
    out
}

/// Indexes into `entries`; every row for a blank query.
pub fn filter(entries: &[Entry], query: &str) -> Vec<usize> {
    let n = query.trim().to_lowercase();
    entries.iter().enumerate().filter(|(_, e)| n.is_empty() || e.text.to_lowercase().contains(&n)).map(|(i, _)| i).collect()
}

/// Right-aligned under `anchor`, kept inside the window.
pub fn position(anchor: Bounds<Pixels>, window_size: Size<Pixels>, height: f32) -> Point<Pixels> {
    let x = (anchor.right().as_f32() - WIDTH).min(window_size.width.as_f32() - WIDTH).max(0.0);
    let y = (anchor.bottom().as_f32() + 4.0).min(window_size.height.as_f32() - height).max(0.0);
    point(px(x), px(y))
}

pub fn height() -> f32 {
    ui::tall(22.0) + 4.0 + LIST_SIZE.1 + 2.0 * 8.0 + 2.0
}

/// The row to run, none when dismissed. The owner takes the palette away before running it.
pub struct Closed(pub Option<Go>);

pub struct CommandPalette {
    entries: Vec<Entry>,
    shown: Vec<usize>,
    selected: Option<usize>,
    field: Entity<InputState>,
    scroll: UniformListScrollHandle,
    closed: bool,
    _subs: Vec<Subscription>,
}

impl EventEmitter<Closed> for CommandPalette {}

impl CommandPalette {
    pub fn new(entries: Vec<Entry>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field = cx.new(|cx| InputState::new(window, cx).placeholder(PLACEHOLDER));
        let subs = vec![
            cx.subscribe_in(&field, window, |this, field, e: &InputEvent, _, cx| match e {
                InputEvent::Change => {
                    let q = field.read(cx).value();
                    this.apply_filter(&q);
                    cx.notify();
                }
                InputEvent::Blur => this.close(None, cx),
                _ => {}
            }),
            cx.observe_window_activation(window, |this, window, cx| {
                if !window.is_window_active() {
                    this.close(None, cx);
                }
            }),
        ];
        field.update(cx, |f, cx| f.focus(window, cx));
        let mut palette = CommandPalette { entries, shown: Vec::new(), selected: None, field, scroll: UniformListScrollHandle::new(), closed: false, _subs: subs };
        palette.apply_filter("");
        palette
    }

    pub fn shown(&self) -> Vec<&str> {
        self.shown.iter().map(|&i| self.entries[i].text.as_str()).collect()
    }

    pub fn field(&self) -> &Entity<InputState> {
        &self.field
    }

    fn apply_filter(&mut self, q: &str) {
        self.shown = filter(&self.entries, q);
        self.selected = (!self.shown.is_empty()).then_some(0);
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
    }

    fn select(&mut self, i: usize, cx: &mut Context<Self>) {
        self.selected = Some(i);
        self.scroll.scroll_to_item(i, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn previous(&mut self, _: &SelectPrevious, _: &mut Window, cx: &mut Context<Self>) {
        if !self.shown.is_empty() {
            self.select(self.selected.unwrap_or(0).saturating_sub(1), cx);
        }
    }

    fn next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        if !self.shown.is_empty() {
            self.select(self.selected.map_or(0, |s| s + 1).min(self.shown.len() - 1), cx);
        }
    }

    fn run_selected(&mut self, _: &RunSelected, _: &mut Window, cx: &mut Context<Self>) {
        self.run(cx);
    }

    fn dismiss(&mut self, _: &Dismiss, _: &mut Window, cx: &mut Context<Self>) {
        self.close(None, cx);
    }

    fn run(&mut self, cx: &mut Context<Self>) {
        let go = self.selected.and_then(|s| self.shown.get(s)).map(|&i| self.entries[i].go.clone());
        self.close(go, cx);
    }

    fn close(&mut self, go: Option<Go>, cx: &mut Context<Self>) {
        if !std::mem::replace(&mut self.closed, true) {
            cx.emit(Closed(go));
        }
    }

    fn rows(&mut self, range: Range<usize>, _: &mut Window, cx: &mut Context<Self>) -> Vec<impl IntoElement + use<>> {
        range.filter_map(|row| Some((row, &self.entries[*self.shown.get(row)?]))).map(|(row, e)| self.row(row, e, cx)).collect()
    }

    fn row(&self, row: usize, e: &Entry, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette();
        let sel = self.selected == Some(row);
        let icon_colour = if sel { p.text } else { p.icon };
        let settings = matches!(e.go, Go::Settings(_));
        let icon = if settings { glyphs::gear(16.0, icon_colour) } else { glyphs::arrow(16.0, icon_colour, 0) };
        let (head, tail) = match e.text.find(" > ") {
            Some(at) => (e.text[..at].to_string(), Some(e.text[at + 3..].to_string())),
            None => (e.text.clone(), None),
        };
        let tail = tail.map(|t| div().text_color(p.muted).child(ui::text(format!("> {t}"))));
        let text = match head.strip_prefix("Go to ").filter(|_| !settings) {
            Some(rest) => div().flex().gap(px(4.)).child(ui::text("Go to")).child(div().flex().gap(px(4.)).bold_font().child(ui::text(rest.to_string())).children(tail)),
            None => div().flex().gap(px(4.)).child(ui::text(head)).children(tail),
        };
        div()
            .id(("palette-row", row))
            .w_full()
            .flex()
            .items_center()
            .gap(px(10.))
            .h(px(ROW_HEIGHT))
            .pl(px(10.))
            .pr(px(10.))
            .py(px(2.))
            .plain_font()
            .text_color(p.text)
            .when(sel, |d| d.bg(p.accent_light))
            .child(icon)
            .child(div().flex_1().min_w_0().whitespace_nowrap().overflow_hidden().child(text))
            .children(e.hotkey.clone().map(|k| div().flex_none().text_color(p.muted).child(ui::text(k))))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.selected = Some(row);
                this.run(cx);
            }))
            .test_support()
    }
}

impl Render for CommandPalette {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette();
        let count = self.shown.len();
        let list = uniform_list("palette-rows", count, cx.processor(Self::rows)).track_scroll(&self.scroll).size_full();
        div()
            .id("command-palette")
            .key_context(CONTEXT)
            .on_action(cx.listener(Self::previous))
            .on_action(cx.listener(Self::next))
            .on_action(cx.listener(Self::run_selected))
            .on_action(cx.listener(Self::dismiss))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close(None, cx)))
            // A press on a row must not take the focus from the field (which closes the palette)
            // before the click runs the row.
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .occlude()
            .flex()
            .flex_col()
            .gap(px(4.))
            .w(px(WIDTH))
            .p(px(8.))
            .bg(p.bg)
            .border_1()
            .border_color(p.border)
            .plain_font()
            .child(div().flex().items_center().gap(px(6.)).child(glyphs::search(16.0, p.icon)).child(div().flex_1().child(ui::field(&self.field).id("palette-field"))))
            .child(div().w(px(LIST_SIZE.0)).h(px(LIST_SIZE.1)).border_1().border_color(ui::grid()).bg(p.content).child(list))
            .test_support()
    }
}
