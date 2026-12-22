//! Settings > AI Agent > Tools: what each tool may do.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::table::TableState;
use gpui_kit::*;
use rustsuite_core::agent::config::Mode;
use rustsuite_core::agent::tools::{self, Effect, Tool};
use rustsuite_core::core::SuiteContext;
use rustsuite_ui::options_page::Part;
use rustsuite_ui::sections;
use rustsuite_ui::settings::rows_table::{Cell, Rows, reselect, selected, table};
use rustsuite_ui::settings::settings_page::{Kind, SettingsPage};
use rustsuite_ui::ui;

use super::{HEARD, change};
use crate::Agent;

const ABOUT: &str = "Allow lets the agent use a tool at once, Ask has it wait for your yes, and Off hides the tool from it. \
    The choice on a heading goes for every tool listed under it.";
/// In the order of their columns, the first of which is [`FIRST`].
const MODES: [Mode; 3] = [Mode::Allow, Mode::Ask, Mode::Off];
const FIRST: usize = 2;

pub fn page(agent: &Arc<Agent>, window: &mut Window, cx: &mut App) -> Entity<SettingsPage> {
    let view = cx.new(|cx| Tools::new(&agent.ctx, window, cx));
    let ctx = agent.ctx.clone();
    let restore: ui::Callback = Rc::new(move |_, cx| {
        change(&ctx, cx, |c| c.tools.clear()).ok();
    });
    cx.new(|_| {
        let mut page = SettingsPage::new("agent-tools");
        page.block("Tools", Kind::User, Some(ABOUT), Some(restore), vec![Part::with(move |_, _| div().w_full().child(view.clone()))]);
        page
    })
}

/// A tool, or the heading of some. What is chosen on it goes for all of its tools.
pub(super) struct Line {
    pub heading: bool,
    pub name: String,
    pub about: String,
    pub tools: Vec<Rc<Tool>>,
}

/// What a tool does when `mode` is chosen for it.
fn held_to(tool: &Tool, mode: Mode) -> Mode {
    if tool.effect == Effect::Grants && mode == Mode::Allow { Mode::Ask } else { mode }
}

impl Line {
    pub fn cell(&self, column: usize) -> Cell {
        match column {
            0 if self.heading => Cell::Heading(self.name.clone()),
            0 => Cell::Text(self.name.clone()),
            1 => Cell::Text(self.about.clone()),
            _ => match MODES[column - FIRST] {
                Mode::Allow if self.tools.iter().all(|t| t.effect == Effect::Grants) => Cell::Text(String::new()),
                mode => Cell::Radio(self.tools.iter().all(|t| t.mode() == held_to(t, mode))),
            },
        }
    }

    pub fn choose(&self, mode: Mode, ctx: &SuiteContext, cx: &mut App) {
        change(ctx, cx, |c| {
            for tool in &self.tools {
                c.tools.remove(&tool.name);
                c.tools.remove(&tool.key);
                match held_to(tool, mode) {
                    mode if mode == tool.starts => {}
                    Mode::Off => drop(c.tools.insert(tool.name.clone(), Mode::Off)),
                    mode => drop(c.tools.insert(tool.key.clone(), mode)),
                }
            }
        })
        .ok();
    }
}

/// The tools that hold `filter`, under the headings of their groups.
fn list(all: &[Rc<Tool>], filter: &str) -> Vec<Line> {
    let filter = filter.trim().to_lowercase();
    let holds = |t: &Tool| [&t.name, &t.description, &t.group].iter().any(|text| text.to_lowercase().contains(&filter));
    let found: Vec<&Rc<Tool>> = all.iter().filter(|t| holds(t)).collect();
    let mut lines = Vec::new();
    for group in found.chunk_by(|a, b| a.group == b.group) {
        lines.push(Line { heading: true, name: group[0].group.clone(), about: String::new(), tools: group.iter().copied().cloned().collect() });
        lines.extend(group.iter().map(|t| Line {
            heading: false,
            name: t.name.clone(),
            about: t.description.lines().next().unwrap_or_default().to_string(),
            tools: vec![(*t).clone()],
        }));
    }
    lines
}

struct Tools {
    filter: Entity<InputState>,
    all: Vec<Rc<Tool>>,
    lines: Rc<RefCell<Vec<Line>>>,
    table: Entity<TableState<Rows>>,
    heard: usize,
}

impl Tools {
    fn new(ctx: &Arc<SuiteContext>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| ui::search_state(window, cx));
        cx.subscribe(&filter, |v, _, e: &InputEvent, cx| {
            if let InputEvent::Change = e {
                v.show(cx);
            }
        })
        .detach();
        let lines = Rc::new(RefCell::new(Vec::<Line>::new()));
        let (count, cells, chosen, ctx) = (lines.clone(), lines.clone(), lines.clone(), ctx.clone());
        let table = Rows::new(
            &["Tool", "What it does", "Allow", "Ask", "Off"],
            &[190., 400., 50., 50., 50.],
            move || count.borrow().len(),
            move |r, c| cells.borrow().get(r).map_or(Cell::Text(String::new()), |l| l.cell(c)),
        )
        .on_check(move |r, c, _, _, cx| {
            if let Some(line) = chosen.borrow().get(r) {
                line.choose(MODES[c - FIRST], &ctx, cx);
            }
        })
        .into_state(window, cx);
        let mut tools = Tools { filter, all: Vec::new(), lines, table, heard: 0 };
        tools.reload(cx);
        tools
    }

    /// The tools as they are now. It reads the skills' files, hence the background.
    fn reload(&mut self, cx: &mut Context<Self>) {
        self.heard = HEARD.load(Ordering::Relaxed);
        cx.spawn(async move |this, cx| {
            let all = cx.background_executor().spawn(async { tools::all() }).await;
            this.update(cx, |v, cx| {
                v.all = all.into_iter().map(Rc::new).collect();
                v.show(cx);
            })
            .ok();
        })
        .detach();
    }

    fn show(&mut self, cx: &mut Context<Self>) {
        *self.lines.borrow_mut() = list(&self.all, &self.filter.read(cx).value());
        reselect(&self.table, None, cx);
        cx.notify();
    }
}

impl Render for Tools {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.heard != HEARD.load(Ordering::Relaxed) {
            self.reload(cx);
        }
        let lines = self.lines.borrow();
        let tool = selected(&self.table, cx).and_then(|r| lines.get(r)).filter(|l| !l.heading).map(|l| &l.tools[0]);
        let about = tool.map(|t| {
            let always = if t.effect == Effect::Grants { " It gives the agent more to reach, so it always waits for your yes." } else { "" };
            sections::text(&format!("{}{always}", ui::truncate(&t.description, 2000)))
        });
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(div().w(px(ui::wide(240.))).child(ui::search_field(&self.filter).id("tools-filter")))
            .child(table("tools-table", &self.table, 750., ui::tall(380.)))
            .children(about)
    }
}
