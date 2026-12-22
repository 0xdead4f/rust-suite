//! The Help menu's windows.

use std::cell::RefCell;
use std::sync::Arc;

use gpui_kit::component::input::InputState;
use gpui_kit::*;
use rustsuite_core::core::SuiteContext;
use rustsuite_core::proxy::{EmbeddedBrowser, ProxyListener, StartPage};
use rustsuite_core::ui::{HelpActions, HelpActionsCheck, SystemFacts};
use rustsuite_ui::message_editor::clip;
use rustsuite_ui::theme::palette;
use rustsuite_ui::ui::{self, DialogKind, OptionDialog, UiFont as _};

use crate::project::state_io::in_background;

pub const PROXY_HELP_TITLE: &str = "proxy setup";

/// `listener` is the one a browser can use, `None` for the default.
pub fn proxy_help_text(listener: Option<&ProxyListener>) -> String {
    let host = listener.map(ProxyListener::bind_host).filter(|h| h != "0.0.0.0").unwrap_or_else(|| "127.0.0.1".to_string());
    format!(
        "1. Set your browser's HTTP and HTTPS proxy to {host} port {}.\n\
         2. Make it trust RustSuite's CA certificate, as below, then reload your target.\n\n\
         Traffic appears on the proxy history tab and builds the target site map.\n\n{}",
        listener.map_or(ProxyListener::DEFAULT_PORT, |l| l.port),
        StartPage::trust_steps(std::env::consts::OS)
    )
}

pub fn show_proxy_help(listener: Option<&ProxyListener>, window: &mut Window, cx: &mut App) {
    ui::message_dialog(window, cx, DialogKind::Info, PROXY_HELP_TITLE, proxy_help_text(listener));
}

pub fn show_diagnostics(window: &mut Window, cx: &mut App) {
    let screen = cx.primary_display().map(|d| {
        let s = d.bounds().size;
        (s.width.as_f32() as i32, s.height.as_f32() as i32)
    });
    in_background(
        window,
        cx,
        move || HelpActions::diagnostics(&SystemFacts::current(false, screen, EmbeddedBrowser::available())),
        |text, window, cx| {
            let Ok(text) = text else { return };
            let body: SharedString = text.clone().into();
            // The first option is drawn last.
            OptionDialog::new(HelpActions::DIAGNOSTICS_TITLE).width(560.0 + 2.0 * ui::em(16.0) + 2.0).buttons(&["Close", "Copy to clipboard"]).default_button(0).show(
                window,
                cx,
                move |_, cx| {
                    div()
                        .id("diagnostics-text")
                        .w(px(560.))
                        .h(px(260.))
                        .overflow_y_scroll()
                        .border_1()
                        .border_color(ui::grid())
                        .bg(palette().content)
                        .p(px(3.))
                        .mono_font(cx)
                        .text_color(palette().text)
                        .children(body.split('\n').map(|l| div().whitespace_nowrap().child(ui::text(l.to_string()))))
                        .into_any_element()
                },
                move |answer, _, cx| {
                    if answer == Some(1) {
                        clip(&text, cx);
                    }
                },
            );
        },
    );
}

pub fn show_browser_health(listener_running: bool, ca_ready: bool, window: &mut Window, cx: &mut App) {
    in_background(
        window,
        cx,
        move || HelpActions::browser_health(EmbeddedBrowser::find_binary().as_deref(), listener_running, ca_ready),
        |checks, window, cx| {
            let Ok(checks) = checks else { return };
            let checks = Arc::new(checks);
            OptionDialog::new(HelpActions::BROWSER_HEALTH_TITLE).width(ui::em(560.0)).show(window, cx, move |_, cx| health_table(&checks, cx).into_any_element(), |_, _, _| {});
        },
    );
}

fn health_table(checks: &[HelpActionsCheck], cx: &App) -> Stateful<Div> {
    let p = palette();
    let verdict_w = ["Pass", "Fail"].iter().map(|t| ui::text_width(t, ui::font_size(), true, cx)).fold(0.0, f32::max).ceil() + 6.0;
    let name_w = checks.iter().map(|c| ui::text_width(&c.name, ui::font_size(), false, cx)).fold(0.0, f32::max).ceil() + 6.0;
    div().id("browser-health").flex().flex_col().text_color(p.text).children(checks.iter().enumerate().map(|(i, c)| {
        div()
            .id(("health-row", i))
            .flex()
            .items_start()
            .child(div().flex_none().w(px(verdict_w)).p(px(3.)).bold_font().child(ui::text(if c.ok { "Pass" } else { "Fail" })))
            .child(div().flex_none().w(px(name_w)).p(px(3.)).child(ui::text(c.name.clone())))
            .child(div().flex_1().min_w_0().p(px(3.)).child(ui::text(c.detail.clone())))
    }))
}

/// Typed exactly, CLEAN removes the settings and the folder, and the application closes with no
/// question and no save.
pub fn clean_from_computer(ctx: &Arc<SuiteContext>, window: &mut Window, cx: &mut App) {
    let home = HelpActions::clean_home();
    let prompt = HelpActions::clean_prompt(&home);
    let state = cx.new(|cx| ui::field_state("", window, cx));
    let (body_state, focus_state) = (state.clone(), state.clone());
    let ctx = RefCell::new(Some(ctx.clone()));
    OptionDialog::new(HelpActions::CLEAN_TITLE).kind(DialogKind::Warning).buttons(&["Cancel", "OK"]).default_button(1).show(
        window,
        cx,
        move |_, _| {
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(div().flex().flex_col().children(prompt.split('\n').map(|l| div().min_h(px(ui::font_height())).child(ui::text(l.to_string())))))
                .child(ui::field(&body_state).id("clean-confirm"))
                .into_any_element()
        },
        move |answer, window, cx| {
            let typed = state.read(cx).value().to_string();
            let Some(ctx) = ctx.borrow_mut().take() else { return };
            if answer != Some(1) || !HelpActions::clean_confirmed(Some(&typed)) {
                return;
            }
            let home = home.clone();
            in_background(
                window,
                cx,
                move || HelpActions::clean_from_computer(&ctx, &home),
                |r, window, cx| {
                    // Either way the settings are gone and the stores closed: the application closes.
                    let (kind, text) = match r {
                        Ok(Ok(())) => (DialogKind::Info, HelpActions::CLEAN_DONE.to_string()),
                        Ok(Err(left)) => (DialogKind::Warning, left),
                        Err(panic) => return ui::message_dialog(window, cx, DialogKind::Error, HelpActions::CLEAN_TITLE, format!("Could not remove all data: {panic}")),
                    };
                    OptionDialog::new(HelpActions::CLEAN_TITLE).kind(kind).show(
                        window,
                        cx,
                        move |_, _| {
                            div().flex().flex_col().children(text.split('\n').map(|l| div().min_h(px(ui::font_height())).child(ui::text(l.to_string())))).into_any_element()
                        },
                        |_, _, cx| cx.quit(),
                    )
                },
            );
        },
    );
    window.defer(cx, move |window, cx| focus_state.update(cx, |s: &mut InputState, cx| s.focus(window, cx)));
}
