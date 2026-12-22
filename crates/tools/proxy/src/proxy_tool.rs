//! The Proxy tool's tabs, its settings panes and the out-of-scope logging question.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::*;
use rustsuite_core::core::{SuiteContext, ToolModule};
use rustsuite_core::proxy::{ProxyServer, ProxyTool};
use rustsuite_ui::theme::{dialog_icon, palette};
use rustsuite_ui::tool::{Tab, ToolUi};
use rustsuite_ui::ui::{self, DialogKind, OptionDialog, UiFont as _};
use rustsuite_ui::{bridge, settings_dialog, shell};

use crate::browser_settings_panel::browser_settings_panel;
use crate::history_panel::HistoryPanel;
use crate::intercept_panel::InterceptPanel;
use crate::match_replace_panel::MatchReplacePanel;
use crate::options_panel::options_panel;
use crate::settings_parts::DIALOG_INSETS;
use crate::web_sockets_panel::WebSocketsPanel;

pub const TABS: [&str; 5] = ["Intercept", "HTTP history", "WebSockets history", "Match and replace", "Proxy settings"];

pub struct ProxyUi {
    tool: Arc<ProxyTool>,
    ctx: Arc<SuiteContext>,
    /// `None` when the proxy could not be made.
    intercept: Option<Entity<InterceptPanel>>,
}

impl ProxyUi {
    pub fn new(ctx: &Arc<SuiteContext>) -> Self {
        ProxyUi { tool: ProxyTool::new(), ctx: ctx.clone(), intercept: None }
    }

    pub fn core(&self) -> &Arc<ProxyTool> {
        &self.tool
    }
}

impl ToolUi for ProxyUi {
    fn module(&self) -> Arc<dyn ToolModule> {
        self.tool.clone()
    }

    fn tabs(&mut self, window: &mut Window, cx: &mut App) -> Vec<Tab> {
        match self.tool.retry_server(&self.ctx) {
            Ok(server) => {
                let tabs = tabs(&self.ctx, &self.tool, &server, window, cx);
                self.intercept = tabs[0].view.clone().downcast().ok();
                tabs
            }
            Err(why) => failed(why, cx),
        }
    }

    fn hotkey(&self, name: &str, shown: Option<usize>, _: &mut Window, cx: &mut App) -> bool {
        self.intercept.as_ref().is_some_and(|t| t.update(cx, |t, cx| t.hotkey(name, shown == Some(0), cx)))
    }

    fn always_tabbed(&self) -> bool {
        self.tool.always_tabbed()
    }
}

pub fn tabs(ctx: &Arc<SuiteContext>, tool: &Arc<ProxyTool>, server: &Arc<ProxyServer>, window: &mut Window, cx: &mut App) -> Vec<Tab> {
    tool.bind_options();
    let weak = Arc::downgrade(tool);
    tool.set_out_of_scope_prompt(Some(Arc::new(move || {
        let weak = weak.clone();
        bridge::invoke_later(move |cx| {
            shell::with_main_window(cx, move |window, cx| {
                if let Some(tool) = weak.upgrade() {
                    ask_out_of_scope(&tool, window, cx);
                }
            })
        });
    })));
    let intercept = cx.new(|cx| InterceptPanel::new(ctx, server, window, cx));
    let history = cx.new(|cx| HistoryPanel::new(ctx, tool, server, window, cx));
    let web_sockets = cx.new(|cx| WebSocketsPanel::new(ctx, window, cx));
    let match_replace = cx.new(|cx| MatchReplacePanel::new(server, window, cx));
    let (c, s) = (ctx.clone(), server.clone());
    settings_dialog::register("Proxy", move |window, cx| options_panel(&c, &s, window, cx).into(), cx);
    let c = ctx.clone();
    settings_dialog::register("Browser", move |_, cx| browser_settings_panel(&c, cx).into(), cx);
    vec![
        Tab::new(TABS[0], intercept),
        Tab::new(TABS[1], history),
        Tab::new(TABS[2], web_sockets),
        Tab::new(TABS[3], match_replace),
        settings_dialog::launcher(TABS[4], "Proxy", cx),
    ]
}

/// The tab shown when the proxy could not be made; `why` also goes into Settings > Proxy.
pub fn failed(why: String, cx: &mut App) -> Vec<Tab> {
    let pane = why.clone();
    settings_dialog::register("Proxy", move |_, cx| cx.new(|_| FailedNote { text: pane.clone(), pane: true }).into(), cx);
    vec![Tab::new("proxy", cx.new(|_| FailedNote { text: why, pane: false }))]
}

struct FailedNote {
    text: String,
    pane: bool,
}

impl Render for FailedNote {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = palette();
        let note = div().w_full().plain_font().text_color(p.text).child(ui::text(self.text.clone()));
        if self.pane { note } else { div().size_full().bg(p.bg).child(note) }
    }
}

pub fn ask_out_of_scope(tool: &Arc<ProxyTool>, window: &mut Window, cx: &mut App) {
    if !tool.should_ask_out_of_scope() {
        return;
    }
    let tool = tool.clone();
    out_of_scope_dialog(window, cx, move |stop, always, _, _| tool.answer_out_of_scope(stop, always));
}

/// `on_answer(stop, always)`; closing the window answers nothing.
pub fn out_of_scope_dialog(window: &mut Window, cx: &mut App, on_answer: impl Fn(bool, bool, &mut Window, &mut App) + 'static) {
    let m = ui::text_width("m", ui::font_size(), false, cx).round().max(1.);
    let note_width = (440. / m).floor() * m;
    let always = Rc::new(Cell::new(false));
    let ticked = always.clone();
    let [yes, no] = ProxyTool::OUT_OF_SCOPE_BUTTONS;
    OptionDialog::new(ProxyTool::OUT_OF_SCOPE_TITLE)
        .kind(DialogKind::Question)
        .buttons(&[no, yes])
        .default_button(1)
        .width(dialog_icon::SIZE + ui::em(12.) + note_width + DIALOG_INSETS)
        .show(
            window,
            cx,
            move |_, cx| {
                let tick = ticked.clone();
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(ui::note(ProxyTool::OUT_OF_SCOPE_QUESTION, cx).w(px(note_width)))
                    .child(ui::check("out-of-scope-always", ProxyTool::OUT_OF_SCOPE_ALWAYS, ticked.get()).on_change(move |on, window, _| {
                        tick.set(on);
                        window.refresh();
                    }))
                    .into_any_element()
            },
            move |answer, window, cx| {
                if let Some(i) = answer {
                    on_answer(i == 1, always.get(), window, cx);
                }
            },
        );
}
