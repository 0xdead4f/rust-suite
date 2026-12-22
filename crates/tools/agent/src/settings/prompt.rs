//! Settings > AI Agent > Prompt.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::input::{InputEvent, TextareaState};
use gpui_kit::*;
use rustsuite_core::agent::config::{self, Config};
use rustsuite_core::agent::scan::SCAN;
use rustsuite_core::agent::tools::INSTRUCTIONS;
use rustsuite_core::agent::turn::ROLE;
use rustsuite_ui::options_page::Part;
use rustsuite_ui::settings::settings_page::{Kind, SettingsPage};
use rustsuite_ui::ui;

use super::{area, change, on_closed};
use crate::Agent;

/// Instructions the user can write in place of `default`.
struct Text {
    id: &'static str,
    height: f32,
    default: &'static str,
    kept: fn(&mut Config) -> &mut Option<String>,
}

pub fn page(agent: &Arc<Agent>, window: &mut Window, cx: &mut App) -> Entity<SettingsPage> {
    let (role, restore) = editor(agent, Text { id: "agent-prompt-text", height: 260., default: ROLE, kept: |c| &mut c.prompt }, window, cx);
    let (scan, restore_scan) = editor(agent, Text { id: "agent-prompt-scan", height: 200., default: SCAN, kept: |c| &mut c.scan_prompt }, window, cx);
    cx.new(|_| {
        let mut page = SettingsPage::new("agent-prompt");
        let about = "What the agent is told to be and to do. A change holds from the next question on, in open chats too.";
        page.block("Instructions", Kind::User, Some(about), Some(restore), vec![role]);
        let about = "What it is told on top of that when you choose AI scan. A change holds from the next scan on.";
        page.block("Background scans", Kind::User, Some(about), Some(restore_scan), vec![scan]);
        page.block(
            "Always added",
            Kind::User,
            Some("This follows your instructions whatever they are, and then the names and descriptions of the skills and subagents that are on."),
            None,
            vec![Part::text(INSTRUCTIONS)],
        );
        page
    })
}

/// A text area that keeps what is typed into it, and what puts the default back.
fn editor(agent: &Arc<Agent>, Text { id, height, default, kept }: Text, window: &mut Window, cx: &mut App) -> (Part, ui::Callback) {
    let now = kept(&mut Config::clone(&config::get())).clone().unwrap_or_else(|| default.into());
    let text = cx.new(|cx| TextareaState::new(window, cx).default_value(now.clone()));
    // Only what was typed is saved: a page left open must not put old instructions back.
    let saved = Rc::new(RefCell::new(now));
    let (ctx, last) = (agent.ctx.clone(), saved.clone());
    let store = Rc::new(move |typed: &str, cx: &mut App| {
        let own = Some(typed.trim()).filter(|t| !t.is_empty() && *t != default).map(str::to_string);
        if *last.borrow() != typed && change(&ctx, cx, |c| *kept(c) = own).is_ok() {
            last.replace(typed.into());
        }
    });
    let typed = store.clone();
    window
        .subscribe(&text, cx, move |text, e: &InputEvent, window, cx| {
            if let InputEvent::Blur = e {
                if text.read(cx).value().trim().is_empty() {
                    text.update(cx, |t, cx| t.set_value(default, window, cx));
                }
                typed(&text.read(cx).value().clone(), cx);
            }
        })
        .detach();
    let left = text.clone();
    on_closed(window, cx, move |cx| store(&left.read(cx).value().clone(), cx));

    let (ctx, shown, last) = (agent.ctx.clone(), text.clone(), saved.clone());
    let restore: ui::Callback = Rc::new(move |window, cx| {
        if change(&ctx, cx, |c| *kept(c) = None).is_ok() {
            shown.update(cx, |t, cx| t.set_value(default, window, cx));
            last.replace(default.into());
        }
    });
    let part = Part::with(move |window, cx| {
        let unsaved = !text.focus_handle(cx).is_focused(window) && *saved.borrow() != text.read(cx).value().as_str();
        let note = unsaved.then(|| ui::note("This could not be saved. The agent goes by the instructions saved before.", cx).pt(px(5.)));
        div().w_full().on_mouse_down_out(ui::end_typing(&text)).child(area(id, &text, height, cx)).children(note)
    });
    (part, restore)
}
