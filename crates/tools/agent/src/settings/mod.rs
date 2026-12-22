//! Settings > AI Agent. What is set here is kept in `agent::config` and secret files, never in `Settings`,
//! which project files carry.

use std::cell::RefCell;
use std::io;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::input::{InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::*;
use rustsuite_core::agent::config::{self, Config};
use rustsuite_core::agent::mcp_client;
use rustsuite_core::core::{HttpService, SuiteContext};
use rustsuite_ui::settings::settings_page::SettingsPage;
use rustsuite_ui::theme::palette;
use rustsuite_ui::ui::{self, DialogKind, OptionDialog, UiFont as _};
use rustsuite_ui::{bridge, settings_dialog};

use crate::{Agent, NAME, tab_leaves};

mod files;
mod mcp;
mod models;
mod prompt;
mod skills;
mod subagents;
#[cfg(test)]
pub(crate) mod tests;
mod tools;

type Page = fn(&Arc<Agent>, &mut Window, &mut App) -> Entity<SettingsPage>;

/// Counts what `mcp_client` tells of, for the page that keeps a list of the tools.
static HEARD: AtomicUsize = AtomicUsize::new(0);

pub fn register(agent: &Arc<Agent>, cx: &mut App) {
    mcp_client::listen(|| {
        HEARD.fetch_add(1, Ordering::Relaxed);
        bridge::invoke_later(|cx| cx.refresh_windows());
    });
    let pages: [(&str, Page); 6] =
        [("Models", models::page), ("Prompt", prompt::page), ("Tools", tools::page), ("Subagents", subagents::page), ("MCP", mcp::page), ("Skills", skills::page)];
    for (name, page) in pages {
        let agent = agent.clone();
        settings_dialog::register(&format!("AI Agent > {name}"), move |window, cx| page(&agent, window, cx).into(), cx);
    }
}

/// Raise an alert over what went wrong, and give it back for a form to show.
fn told(ctx: &SuiteContext, what: &str, result: io::Result<()>) -> Result<(), String> {
    result.map_err(|e| {
        let why = format!("{what}: {e}");
        ctx.alert(NAME, &why);
        why
    })
}

/// Change the agent's settings. The pages read them as they draw, so they show what is in force either way.
fn change(ctx: &SuiteContext, cx: &mut App, edit: impl FnOnce(&mut Config)) -> Result<(), String> {
    cx.refresh_windows();
    told(ctx, "The agent's settings could not be saved", config::change(edit))
}

/// Runs `end` when the window closes: what has the caret in it then gets no Blur.
fn on_closed(window: &Window, cx: &mut App, end: impl Fn(&mut App) + 'static) {
    let (id, kept) = (window.window_handle().window_id(), Rc::new(RefCell::new(None)));
    let mine = kept.clone();
    let closed = cx.on_window_closed(move |cx, closed| {
        if closed == id {
            end(cx);
            mine.take();
        }
    });
    kept.replace(Some(closed));
}

/// Hands `take` what was typed into `field` once the typing ends; the field then shows what `take` gives back.
fn on_typed(field: &Entity<InputState>, window: &mut Window, cx: &mut App, take: impl Fn(&str, &mut App) -> String + 'static) {
    // Only what was typed is taken: a page left open must not put an old value back.
    let last = RefCell::new(field.read(cx).value().to_string());
    let take = Rc::new(move |text: &str, cx: &mut App| {
        if *last.borrow() != text {
            let now = take(text.trim(), cx);
            last.replace(now);
        }
        last.borrow().clone()
    });
    let (left, at_end) = (field.clone(), take.clone());
    on_closed(window, cx, move |cx| {
        let text = left.read(cx).value();
        at_end(&text, cx);
    });
    window
        .subscribe(field, cx, move |field, e: &InputEvent, window, cx| {
            if let InputEvent::Blur | InputEvent::PressEnter { .. } = e {
                let text = field.read(cx).value();
                let now = take(&text, cx);
                if now != text.as_str() {
                    field.update(cx, |f, cx| f.set_value(now, window, cx));
                }
            }
        })
        .detach();
}

fn area(id: &'static str, state: &Entity<TextareaState>, height: f32, cx: &App) -> impl IntoElement + use<> {
    let text = Textarea::new(state).appearance(false).h_full().mono_font(cx);
    tab_leaves(div()).id(id).test_support().w_full().h(px(ui::tall(height))).border_1().border_color(ui::grid()).bg(palette().content).child(text)
}

type Body = Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>;
type Submit = Rc<dyn Fn(&mut Window, &mut App) -> Result<(), String>>;

/// A form that comes back as typed for as long as `submit` finds something wrong with it.
fn form(title: &str, button: &'static str, body: Body, submit: Submit, window: &mut Window, cx: &mut App) {
    let (title, drawn) = (title.to_string(), body.clone());
    OptionDialog::new(title.clone()).width(ui::em(560.)).buttons(&[button, "Cancel"]).show(
        window,
        cx,
        move |window, cx| drawn(window, cx),
        move |answer, window, cx| {
            if answer != Some(0) {
                return;
            }
            let Err(wrong) = submit(window, cx) else { return };
            let (title, body, submit) = (title.clone(), body.clone(), submit.clone());
            OptionDialog::new(title.clone()).kind(DialogKind::Error).show(
                window,
                cx,
                move |_, _| div().child(ui::text(wrong.clone())).into_any_element(),
                move |_, window, cx| form(&title, button, body.clone(), submit.clone(), window, cx),
            );
        },
    );
}

fn confirm_removal(question: String, window: &mut Window, cx: &mut App, remove: impl Fn(&mut Window, &mut App) + 'static) {
    OptionDialog::new("Remove").kind(DialogKind::Warning).buttons(&["Remove", "Cancel"]).default_button(1).show(
        window,
        cx,
        move |_, _| div().child(ui::text(question.clone())).into_any_element(),
        move |answer, window, cx| {
            if answer == Some(0) {
                remove(window, cx);
            }
        },
    );
}

fn web_address(url: &str) -> Result<(), String> {
    let web = ["http://", "https://"].iter().any(|scheme| url.starts_with(scheme));
    if web && HttpService::parse(url).is_some() { Ok(()) } else { Err("The address must be a whole one, such as http://127.0.0.1:8000/v1.".into()) }
}

/// The lines that hold something.
fn lines(text: &str) -> Vec<String> {
    text.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect()
}
