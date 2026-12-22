//! Settings > AI Agent > Skills.

use std::sync::Arc;

use gpui_kit::*;
use rustsuite_core::agent::{config, skills};
use rustsuite_ui::options_page::{Part, build};
use rustsuite_ui::settings::settings_page::{Kind as Scope, SettingsPage};
use rustsuite_ui::ui;

use super::change;
use super::files::{File, Files, Kind};
use crate::Agent;

const ABOUT: &str = "A skill is a folder with instructions for one kind of task. The agent reads one when a task calls for it, \
    or when your message begins with / and its name.";

const SKILLS: Kind = Kind { word: "skill", all, create: skills::create, folder: skills::folder, off: |c| &c.skills_off, off_mut: |c| &mut c.skills_off };

fn all() -> Vec<File> {
    let shared = config::get().claude_skills;
    let file = |s: skills::Skill| File { name: s.name, from: if s.shared { "Claude Code" } else { "RustSuite" }, about: s.description };
    skills::all().into_iter().filter(|s| shared || !s.shared).map(file).collect()
}

pub fn page(agent: &Arc<Agent>, window: &mut Window, cx: &mut App) -> Entity<SettingsPage> {
    let ctx = agent.ctx.clone();
    let view = cx.new(|cx| Files::new(SKILLS, &ctx, window, cx));
    let list = view.clone();
    let shared = build(move |_, _| {
        let (ctx, list) = (ctx.clone(), list.clone());
        ui::check("skills-shared", "Also use the skills of Claude Code (~/.claude/skills)", config::get().claude_skills).on_change(move |on, _, cx| {
            change(&ctx, cx, |c| c.claude_skills = on).ok();
            list.update(cx, |v, cx| v.reload(cx));
        })
    });
    cx.new(|_| {
        let mut page = SettingsPage::new("agent-skills");
        page.block("Skills", Scope::User, Some(ABOUT), None, vec![Part::with(move |_, _| div().w_full().child(view.clone())), Part::Element(shared)]);
        page
    })
}
