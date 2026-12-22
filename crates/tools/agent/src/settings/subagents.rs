//! Settings > AI Agent > Subagents.

use std::cell::RefCell;
use std::sync::Arc;

use gpui_kit::component::select::{SearchableVec, SelectEvent, SelectState};
use gpui_kit::*;
use rustsuite_core::agent::config::{self, Config};
use rustsuite_core::agent::{model, subagents};
use rustsuite_ui::options_page::{Part, build, field_row};
use rustsuite_ui::settings::settings_page::{Kind as Scope, SettingsPage};
use rustsuite_ui::ui;

use super::files::{File, Files, Kind};
use super::models::{Choice, choices, number};
use super::{change, on_typed};
use crate::Agent;

const ABOUT: &str = "The agent hands parts of a large task to subagents. Each works in a chat of its own, under the one it is for, asks you before \
    it does what the agent would ask about, and gives back a report.";
const OWN: &str = "Each is one Markdown file: at its head a name, a description the agent chooses by, and if you like a model and the tools it may \
    use; under that its instructions. One of your own takes the place of a built-in one with the same name.";
const SAME: &str = "The model of the chat";

const SUBAGENTS: Kind = Kind { word: "subagent", all, create: subagents::create, folder: subagents::folder, off: |c| &c.subagents_off, off_mut: |c| &mut c.subagents_off };

fn all() -> Vec<File> {
    let file = |a: subagents::Subagent| {
        let mut about = a.description;
        if let Some(model) = a.model {
            about.push_str(&format!("\nModel: {model}"));
        }
        if let Some(tools) = a.tools {
            about.push_str(&format!("\nTools: {}", if tools.is_empty() { "none".into() } else { tools.join(", ") }));
        }
        File { name: a.name, from: if a.own { "You" } else { "Built in" }, about }
    };
    subagents::all().into_iter().map(file).collect()
}

/// The model subagents use; "" is that of the chat.
fn chosen() -> SharedString {
    config::get().subagent_model.clone().unwrap_or_default().into()
}

pub fn page(agent: &Arc<Agent>, window: &mut Window, cx: &mut App) -> Entity<SettingsPage> {
    let ctx = agent.ctx.clone();
    fn offered() -> SearchableVec<Choice> {
        let same = Choice { reference: "".into(), title: SAME.into() };
        SearchableVec::new(std::iter::once(same).chain(choices(&model::providers(), config::get().subagent_model.as_deref())).collect::<Vec<_>>())
    }
    let model = cx.new(|cx| SelectState::new(offered(), None, window, cx).searchable(true));
    model.update(cx, |m, cx| m.set_selected_value(&chosen(), window, cx));
    let saving = ctx.clone();
    window
        .subscribe(&model, cx, move |model, e: &SelectEvent<SearchableVec<Choice>>, window, cx| {
            if let SelectEvent::Confirm(Some(reference)) = e {
                let reference = Some(reference.to_string()).filter(|r| !r.is_empty());
                change(&saving, cx, |c| c.subagent_model = reference).ok();
                // What could not be saved is not shown as chosen.
                model.update(cx, |m, cx| m.set_selected_value(&chosen(), window, cx));
            }
        })
        .detach();
    let most = number(&config::get().subagents_at_once.to_string(), "", window, cx);
    let saving = ctx.clone();
    on_typed(&most, window, cx, move |text, cx| {
        let typed = if text.is_empty() { Some(Config::default().subagents_at_once) } else { text.parse().ok().filter(|n| (1..=MOST).contains(n)) };
        if let Some(n) = typed.filter(|n| *n != config::get().subagents_at_once) {
            change(&saving, cx, |c| c.subagents_at_once = n).ok();
        }
        config::get().subagents_at_once.to_string()
    });
    let view = cx.new(|cx| Files::new(SUBAGENTS, &ctx, window, cx));
    cx.new(|_| {
        let mut page = SettingsPage::new("agent-subagents");
        let filled = RefCell::new(config::get());
        let model = build(move |window, cx| {
            // Another page may have added a provider or its key since, or taken one away.
            let now = config::get();
            if !Arc::ptr_eq(&filled.replace(now.clone()), &now) {
                let model = model.clone();
                window.defer(cx, move |window, cx| {
                    model.update(cx, |m, cx| {
                        m.set_items(offered(), window, cx);
                        m.set_selected_value(&chosen(), window, cx);
                    });
                });
            }
            ui::combo(&model).id("subagent-model").search_placeholder("Search").w(px(ui::wide(360.)))
        });
        let most = build(move |_, cx| div().on_mouse_down_out(ui::end_typing(&most)).child(ui::short_field(&most, cx).id("subagents-most").w(px(ui::wide(90.)))));
        let rows = vec![
            field_row("Model:", model, None),
            field_row("At the same time:", most, Some(&format!("at most, of one chat, and {} in all for one question", subagents::MAX_HELPERS))),
        ];
        page.block("Subagents", Scope::User, Some(ABOUT), None, rows);
        page.block("Available", Scope::User, Some(OWN), None, vec![Part::with(move |_, _| div().w_full().child(view.clone()))]);
        page
    })
}

/// Each holds a connection and a thread, and providers limit how much is asked at once.
const MOST: usize = 16;
