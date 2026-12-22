//! What is under the conversation: the question being written, what is attached to it, and the model it goes to.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::input::{Enter, Escape, IndentInline, MoveDown, MoveUp, Textarea};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::select::{SearchableVec, Select, SelectGroup, SelectItem};
use gpui_kit::component::{Icon, IconName, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rustsuite_core::agent::chats::{Attachment, Line, State};
use rustsuite_core::agent::config::Effort;
use rustsuite_core::agent::mcp_client::written_out;
use rustsuite_core::agent::skills::{self, Skill};
use rustsuite_core::agent::{config, model};
use rustsuite_ui::theme::{RADIUS, flat_combo_box, palette};
use rustsuite_ui::ui::{self, DialogKind, OptionDialog, UiFont as _};
use rustsuite_ui::{glyphs, settings_dialog, shell};

use super::Chat;
use super::conversation::chip;
use crate::{NAME, tab_leaves};

/// More than these are narrowed down by typing on.
const MAX_SKILLS: usize = 8;

const START: [(&str, &str); 3] = [
    ("Map the application", "Map the application in scope: its hosts, what each part does and where it takes input."),
    ("Check the latest requests", "Look at the latest requests for weaknesses, and say which to test first."),
    ("Explain what is tested", "Explain what is being tested: what the application does, how users sign in and what it is built with."),
];
const START_ATTACHED: [(&str, &str); 3] = [
    ("Explain it", "Explain what is attached: what it is for and what each part of it does."),
    ("Find weaknesses", "Look for weaknesses in what is attached, and say how sure you are of each."),
    ("Suggest tests", "Suggest tests for what is attached, the most promising first."),
];

pub type Models = SearchableVec<SelectGroup<Choice>>;

/// A model to choose, or with no reference the way to Settings.
#[derive(Clone)]
pub struct Choice {
    reference: SharedString,
    name: SharedString,
    provider: SharedString,
}

impl SelectItem for Choice {
    type Value = SharedString;

    fn title(&self) -> SharedString {
        self.name.clone()
    }

    fn value(&self) -> &SharedString {
        &self.reference
    }

    fn matches(&self, query: &str) -> bool {
        let query = query.to_lowercase();
        self.reference.is_empty() || [&self.name, &self.provider, &self.reference].iter().any(|text| text.to_lowercase().contains(&query))
    }
}

/// A question that is written anew, and what was in the input before.
pub(super) struct Editing {
    /// Its number, from 0.
    pub nth: usize,
    draft: String,
    attached: Vec<Attachment>,
}

impl Chat {
    /// Read which models and skills there are, away from this thread: that reads files.
    pub(super) fn look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let read = cx.background_executor().spawn(async {
            let mut groups: Vec<SelectGroup<Choice>> = Vec::new();
            for provider in model::providers().iter().filter(|p| p.ready()) {
                let choice = |m: model::Model| Choice { reference: m.reference.into(), name: m.name.into(), provider: provider.name.clone().into() };
                let group = SelectGroup::new(provider.name.clone()).items(model::models(provider).into_iter().map(choice));
                if !group.items.is_empty() {
                    groups.push(group);
                }
            }
            (groups, skills::usable())
        });
        self.looking = cx.spawn_in(window, async move |this, cx| {
            let (mut groups, skills) = read.await;
            this.update_in(cx, |v, window, cx| {
                v.ready = Some(!groups.is_empty());
                v.skills = skills;
                groups.push(SelectGroup::new("Settings").item(Choice { reference: "".into(), name: "Set up models...".into(), provider: "".into() }));
                v.models.update(cx, |m, cx| {
                    m.set_items(SearchableVec::new(groups), window, cx);
                    m.set_selected_value(&v.model.clone().into(), window, cx);
                });
                cx.notify();
            })
            .ok();
        });
    }

    pub(super) fn choose(&mut self, reference: &str, window: &mut Window, cx: &mut Context<Self>) {
        if reference.is_empty() {
            self.models.update(cx, |m, cx| m.set_selected_value(&self.model.clone().into(), window, cx));
            return settings(window, cx);
        }
        self.model = reference.to_string();
        let (model, ctx) = (self.model.clone(), self.agent.ctx.clone());
        cx.background_executor()
            .spawn(async move {
                if let Err(e) = config::change(|c| c.model = model) {
                    ctx.alert(NAME, &format!("The choice of model could not be saved: {e}"));
                }
            })
            .detach();
        cx.notify();
    }

    /// What "Ask AI" sent goes to a new chat, in front and ready for the question.
    pub(super) fn take(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let sent = self.agent.sink.take();
        let made = cx.background_executor().spawn(async move { sent.into_iter().map(|one| (one.made)().0).collect::<Vec<_>>() });
        cx.spawn_in(window, async move |this, cx| {
            let made = made.await;
            this.update_in(cx, |v, window, cx| {
                if made.is_empty() {
                    return;
                }
                if v.open.is_some() || v.findings.is_some() {
                    v.show(None, window, cx);
                }
                for one in made {
                    if !v.attached.contains(&one) {
                        v.attached.push(one);
                    }
                }
                shell::select_tool(NAME, cx);
                // It may come from a window of its own, such as the results of an attack.
                shell::with_main_window(cx, |window, _| window.activate_window());
                cx.defer_in(window, |v, window, cx| v.input.update(cx, |i, cx| i.focus(window, cx)));
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value().trim().to_string();
        if text.is_empty() || self.shown.state != State::Idle {
            return;
        }
        if let (Some(nth), Some(id)) = (self.editing.as_ref().map(|e| e.nth), self.open.clone()) {
            let attached = std::mem::take(&mut self.attached);
            self.leave_edit(window, cx);
            self.again(&id, nth, Some((&attached, &text)), window, cx);
        } else if self.ask(&text, window, cx) {
            self.input.update(cx, |i, cx| i.set_value("", window, cx));
        }
    }

    /// Put the question in row `i` into the input, to be sent in place of what it was.
    pub(super) fn edit(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_edit(window, cx);
        let (Some(nth), Some(Line::User { text, .. })) = (self.asked(i), self.shown.rows.get(i).map(|row| &row.lines[0])) else { return };
        let text = text.clone();
        self.editing = Some(Editing { nth, draft: self.input.read(cx).value().to_string(), attached: std::mem::take(&mut self.attached) });
        self.input.update(cx, |i, cx| {
            let end = text.len();
            i.set_value(text, window, cx);
            i.set_selected_range(end..end, cx);
            i.focus(window, cx);
        });
        cx.notify();
    }

    /// Edit no more, and go on with what was in the input before.
    pub(super) fn leave_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(edit) = self.editing.take() {
            self.attached = edit.attached;
            self.input.update(cx, |i, cx| i.set_value(edit.draft, window, cx));
            cx.notify();
        }
    }

    /// Put the question with this number once more. It asks first when more than an answer would go, or come again.
    pub(super) fn rerun(&mut self, nth: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.open.clone() else { return };
        let Some((at, _)) = self.shown.rows.iter().enumerate().filter(|(_, row)| row.asks()).nth(nth) else { return };
        let after = &self.shown.rows[at + 1..];
        let used = after.iter().any(|row| row.lines.iter().any(|line| matches!(line, Line::Call { .. })));
        let goes = match after.iter().filter(|row| row.asks()).count() {
            0 if !used => return self.again(&id, nth, None, window, cx),
            0 => "Its answer is replaced.".into(),
            1 => "Its answer is replaced, and the question after it is deleted.".into(),
            n => format!("Its answer is replaced, and the {n} questions after it are deleted."),
        };
        let stays = if used { " The agent may use its tools again. What it has sent stays in HTTP history, and what it has found on the list of findings." } else { "" };
        let (view, text) = (cx.entity().downgrade(), SharedString::from(goes + stays));
        OptionDialog::new("Rerun this question?").kind(DialogKind::Question).buttons(&["Cancel", "Rerun"]).primary(1).show(
            window,
            cx,
            move |_, _| ui::text(text.clone()).into_any_element(),
            move |answer, window, cx| {
                if answer == Some(1) {
                    view.update(cx, |v, cx| v.again(&id, nth, None, window, cx)).ok();
                }
            },
        );
    }

    /// Ask the question with this number of the chat `id` again, unless that is no longer on show, or at work.
    fn again(&mut self, id: &str, nth: usize, edited: Option<(&[Attachment], &str)>, window: &mut Window, cx: &mut Context<Self>) {
        if self.open.as_deref() != Some(id) || self.shown.state != State::Idle {
            return;
        }
        // The question that is edited may be one of those that go.
        self.leave_edit(window, cx);
        self.agent.chats.rerun(id, nth, &self.model, edited);
        self.begin_pages(id);
        self.answer_shows(window, cx);
    }

    /// The answer to what was just asked is in the conversation, at its end.
    fn answer_shows(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.traced = false;
        self.refresh(window, cx);
        self.shown.scroller.update(cx, |s, cx| s.scroll_to_end(cx));
    }

    /// Put a question to the open chat, or a new one; not while it is at work on another.
    fn ask(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.shown.state != State::Idle {
            return false;
        }
        let id = self.agent.chats.send(self.open.as_deref(), &self.model, &std::mem::take(&mut self.attached), text);
        self.begin_pages(&id);
        if self.open.as_ref() == Some(&id) {
            self.answer_shows(window, cx);
        } else {
            self.show(Some(id), window, cx);
        }
        true
    }

    /// What an empty chat offers to ask.
    pub(super) fn suggestions(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let offered = if self.attached.is_empty() { START } else { START_ATTACHED };
        let button = |(i, (name, question)): (usize, (&str, &'static str))| {
            let ask = cx.listener(move |v, _: &ClickEvent, window, cx| {
                v.ask(question, window, cx);
            });
            ui::button_tip(("agent-start", i), name, question).on_click(ask).into_any_element()
        };
        offered.into_iter().enumerate().map(button).collect()
    }

    /// The skills whose name goes on from what is typed after a "/".
    fn offered(&self, cx: &App) -> Vec<&Skill> {
        let text = self.input.read(cx).value();
        match text.strip_prefix('/') {
            Some(typed) if self.skill.is_some() && !typed.contains(char::is_whitespace) => {
                let typed = typed.to_lowercase();
                self.skills.iter().filter(|s| s.name.to_lowercase().contains(&typed)).take(MAX_SKILLS).collect()
            }
            _ => Vec::new(),
        }
    }

    /// Take the skill at `at` of those offered; false when there is none.
    fn complete(&mut self, at: Option<usize>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(text) = at.and_then(|at| Some(format!("/{} ", self.offered(cx).get(at)?.name))) else { return false };
        self.input.update(cx, |i, cx| {
            let end = text.len();
            i.set_value(text, window, cx);
            i.set_selected_range(end..end, cx);
        });
        self.skill = None;
        cx.notify();
        true
    }

    /// Go up or down the skills offered; false when there are none.
    fn step(&mut self, down: bool, cx: &mut Context<Self>) -> bool {
        let (count, Some(at)) = (self.offered(cx).len(), self.skill) else { return false };
        if count == 0 {
            return false;
        }
        self.skill = Some((at + if down { 1 } else { count - 1 }) % count);
        cx.notify();
        true
    }

    fn skill_list(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let p = palette();
        let offered = self.offered(cx);
        let rows = offered.iter().enumerate().map(|(i, skill)| {
            div()
                .id(("agent-skill", i))
                .role(Role::ListBoxOption)
                .aria_label(format!("/{}. {}", skill.name, skill.description))
                .aria_selected(self.skill == Some(i))
                .test_support()
                .flex()
                .gap(px(8.))
                .px(px(8.))
                .py(px(4.))
                .cursor_pointer()
                .when(self.skill == Some(i), |d| d.bg(p.accent_light))
                .child(div().flex_none().bold_font().child(ui::text(format!("/{}", skill.name))))
                .child(div().flex_1().min_w_0().truncate().text_color(p.muted).child(ui::text(skill.description.clone())))
                // The focus stays where the typing is.
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(cx.listener(move |v, _, window, cx| {
                    v.complete(Some(i), window, cx);
                }))
        });
        let rows: Vec<_> = rows.collect();
        (!rows.is_empty()).then(|| {
            div()
                .id("agent-skills")
                .role(Role::ListBox)
                .aria_label("Skills")
                .absolute()
                .left_0()
                .right_0()
                .bottom_full()
                .mb(px(4.))
                .occlude()
                .flex()
                .flex_col()
                .bg(p.content)
                .border_1()
                .border_color(p.border)
                .shadow_md()
                .plain_font()
                .text_color(p.text)
                .children(rows)
        })
    }

    fn model_picker(&self) -> impl IntoElement {
        let max = flat_combo_box::MAX_ROWS as f32 * (ui::font_height() + 6.);
        Select::new(&self.models)
            .id("agent-model")
            .placeholder(model::name(&self.model))
            .accessibility_label("Model")
            .search_placeholder("Search models")
            .menu_width(px(ui::em(320.)))
            .menu_max_h(px(max))
            .h(px(ui::tall(22.)))
            .bg(palette().content)
            .border_color(transparent_black())
            .rounded(px(RADIUS))
            .text_size(px(ui::font_size()))
    }

    /// How long the model thinks, unless there is nothing to choose.
    fn effort_picker(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let (levels, own) = model::efforts(&self.model);
        if levels.is_empty() {
            return None;
        }
        let now = self.open.as_deref().map_or_else(|| config::get().effort, |id| self.agent.chats.with(id, |c| c.effort).flatten());
        let own = own.map_or("Model's own".to_string(), |own| format!("Model's own ({})", own.as_str()));
        let label = now.map_or("Effort".to_string(), |now| format!("Effort: {}", now.as_str()));
        let view = cx.entity().downgrade();
        // It looks like the model picker beside it.
        let p = palette();
        let button = ui::Trigger::new("agent-effort-menu")
            .role(Role::Button)
            .aria_label(label.clone())
            .h(px(ui::tall(22.)))
            .px(px(8.))
            .gap(px(6.))
            .rounded(px(RADIUS))
            .plain_font()
            .text_color(p.text)
            .hover(|s| s.bg(p.accent_light))
            .map(|d| ui::tooltip(d, "How long the model thinks before it answers. More takes longer and costs more"))
            .child(ui::text(label))
            .child(Icon::new(IconName::ChevronDown).xsmall().text_color(p.icon));
        let menu = button.dropdown_menu_with_anchor(Anchor::BottomLeft, move |menu, _, _| {
            let choices = std::iter::once((None, own.clone())).chain(levels.iter().map(|level| (Some(*level), ui::sentence(level.as_str()))));
            choices.fold(menu, |menu, (effort, name)| {
                let view = view.clone();
                menu.item(PopupMenuItem::new(name).checked(effort == now).on_click(move |_, _, cx| {
                    view.update(cx, |v, cx| v.think(effort, cx)).ok();
                }))
            })
        });
        Some(div().id("agent-effort").flex_none().child(menu).test_support())
    }

    /// Have the open chat think that long from its next question on, and every chat that begins later.
    fn think(&mut self, effort: Option<Effort>, cx: &mut Context<Self>) {
        if let Some(id) = &self.open {
            self.agent.chats.set_effort(id, effort);
        }
        // Not in the background: the next question may begin a chat right away.
        if let Err(e) = config::change(|c| c.effort = effort) {
            self.agent.ctx.alert(NAME, &format!("The choice of effort could not be saved: {e}"));
        }
        cx.notify();
    }

    /// In place of the input, for what a subagent does.
    pub(super) fn errand(&self, cx: &mut Context<Self>) -> Div {
        let p = palette();
        let stop = (self.shown.state != State::Idle)
            .then(|| ui::button_tip("agent-stop", "Stop", "Stop the chat this is for, with all its subagents").on_click(cx.listener(|v, _, _, _| v.stop())));
        let back = ui::button("agent-return", "Back to the chat").track_focus(&self.back).on_click(cx.listener(|v, _, window, cx| v.back(window, cx)));
        let text = div().flex_1().min_w_0().text_color(p.muted).child(ui::text("A subagent did this on its own. It gives its last message to the chat as its report."));
        div().flex_none().flex().items_center().gap(px(8.)).p(px(10.)).border_t_1().border_color(ui::grid()).plain_font().child(text).children(stop).child(back)
    }

    fn stop(&self) {
        if let Some(id) = &self.open {
            self.agent.chats.stop(id);
        }
    }

    pub(super) fn composer(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = palette();
        let chips = self.attached.iter().enumerate().map(|(i, a)| {
            let remove = ui::act(cx, move |v: &mut Self, _, _| {
                if i < v.attached.len() {
                    v.attached.remove(i);
                }
            });
            let cross = glyphs::button(("agent-detach", i), glyphs::cross(12., p.icon), "Do not attach this", remove);
            let cross = cross.role(Role::Button).aria_label(format!("Do not attach {}", written_out(&a.label)));
            div().flex().items_center().pl(px(8.)).rounded(px(RADIUS)).bg(p.surface).child(chip(&a.label)).child(cross)
        });
        let chips = div().flex().flex_wrap().gap(px(6.)).children(chips);
        let chips = (!self.attached.is_empty()).then(|| div().max_h(px(ui::tall(84.))).overflow_y_scrollbar().child(chips));

        let input = div()
            .id("agent-input")
            .capture_action(cx.listener(|v, enter: &Enter, window, cx| {
                if !enter.shift && v.complete(v.skill, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|v, _: &IndentInline, window, cx| {
                if v.complete(v.skill, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .map(tab_leaves)
            .capture_action(cx.listener(|v, _: &MoveUp, _, cx| {
                if v.step(false, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|v, _: &MoveDown, _, cx| {
                if v.step(true, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|v, _: &Escape, window, cx| {
                if !v.offered(cx).is_empty() {
                    v.skill = None;
                    cx.notify();
                    cx.stop_propagation();
                } else if v.editing.is_some() {
                    v.leave_edit(window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(Textarea::new(&self.input).appearance(false).aria_label("Question").plain_font().text_color(p.text))
            .test_support();
        let go = if self.shown.state == State::Idle {
            let empty = self.input.read(cx).value().trim().is_empty();
            ui::primary_button("agent-send", "Send", None).disabled(empty).on_click(cx.listener(|v, _, window, cx| v.send(window, cx)))
        } else {
            ui::button("agent-stop", "Stop").on_click(cx.listener(|v, _, _, _| v.stop()))
        };
        let usage = self.shown.usage.clone().map(|text| div().min_w_0().truncate().text_color(p.muted).child(ui::text(text)));
        let model = div().w(px(ui::em(180.))).min_w_0().child(self.model_picker());
        let bypass = self.agent.chats.bypasses(self.open.as_deref());
        let switch = ui::switch_box("agent-bypass", "Bypass Permission", bypass).gap(6.).on_change(ui::val(cx, |v: &mut Self, on, _, cx| {
            v.agent.chats.set_bypass(v.open.as_deref(), on);
            cx.notify();
        }));
        let switch = ui::tooltip(div().id("agent-bypass-tip").flex_none().child(switch), "Work without asking you, and block nothing in the browser, in this chat");
        // Two groups, so that a narrow one breaks between them.
        let choices = div().flex().items_center().gap(px(4.)).min_w_0().child(model).children(self.effort_picker(cx));
        let rest = div().flex().items_center().gap(px(8.)).min_w_0().ml_auto().children(usage).child(switch).child(go);
        let bar = div().flex().flex_wrap().items_center().gap_x(px(8.)).gap_y(px(4.)).px(px(6.)).pb(px(6.)).plain_font().child(choices).child(rest);
        let typing = self.input.focus_handle(cx).is_focused(window);
        let chips = chips.map(|chips| div().px(px(8.)).pt(px(8.)).child(chips));
        let whole = div().relative().flex().flex_col().rounded(px(10.)).border_1().border_color(if typing { p.control } else { p.border }).bg(p.content);
        let whole = whole.children(chips).child(div().px(px(4.)).child(input)).child(bar).children(self.skill_list(cx));
        let unready = (self.ready == Some(false)).then(|| {
            let text = "No model can be used yet. In Settings, save an API key or add the models of a server of your own.";
            let open = ui::button("agent-settings", "Open settings").on_click(|_, window, cx| settings(window, cx));
            div().flex().items_center().gap(px(8.)).plain_font().text_color(p.text).child(div().min_w_0().child(ui::text(text))).child(open)
        });
        // What it means has to be in sight for as long as it holds.
        let runs = bypass.then(|| {
            let text = "Bypass Permission: it asks you nothing, and its pages load from and lead to any site. It opens and sends only what is in scope, which it cannot change.";
            div().plain_font().text_color(p.accent).child(ui::text(text))
        });
        let edited = self.editing.is_some().then(|| {
            let text = "You are editing an earlier question. Its answer and all that came after it are replaced once you send it; what is attached to it stays.";
            let cancel = ui::button("agent-edit-cancel", "Cancel").on_click(cx.listener(|v, _, window, cx| v.leave_edit(window, cx)));
            let text = div().flex_1().min_w_0().child(ui::text(text));
            div().flex().items_center().gap(px(8.)).plain_font().text_color(p.text).child(glyphs::pencil(14., p.accent)).child(text).child(cancel)
        });
        div().flex_none().flex().flex_col().gap(px(8.)).p(px(10.)).children(unready).children(runs).children(edited).child(whole)
    }
}

pub(super) fn settings(window: &Window, cx: &mut App) {
    settings_dialog::open(Some(window), Some("AI Agent"), cx);
}
