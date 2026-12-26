//! The page: the findings in a table, and under it the chosen one beside the requests that show it.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::base::ResizableState;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::table::TableState;
use gpui_kit::*;
use rustsuite_core::agent::mcp_client::written_out;
use rustsuite_core::agent::scan::Severity;
use rustsuite_core::core::{LogEntry, SuiteContext};
use rustsuite_core::issues::{Issue, Issues, Status};
use rustsuite_core::ui::{MessageActions, MessageEditorModel};
use rustsuite_proxy::history_model::{HistorySelected, HistoryTable};
use rustsuite_ui::file_chooser::FileChooser;
use rustsuite_ui::message_editor::MessageEditor;
use rustsuite_ui::message_pair::MessagePair;
use rustsuite_ui::theme::{flat_table, palette};
use rustsuite_ui::ui::{self, DialogKind, OptionDialog, UiFont as _};
use rustsuite_ui::{bridge, empty_state, glyphs, shell};

use crate::draft::{self, Written};
use crate::form::Form;
use crate::table::IssueRows;
use crate::{Sink, recorded};

const NONE: &str = "Right-click a request anywhere in the suite and choose Add to finding, or write one down here. What the passive scan finds, and what \
    the AI Agent can show to be wrong in a scan or a chat, is listed here too.";

/// The tagged requests of the finding on show.
struct Tagged {
    numbers: Vec<i32>,
    /// Those the history still has.
    entries: Vec<Arc<LogEntry>>,
    list: Entity<HistoryTable>,
}

pub struct IssueView {
    pub(crate) ctx: Arc<SuiteContext>,
    sink: Arc<Sink>,
    pub(crate) table: Entity<TableState<IssueRows>>,
    focus: FocusHandle,
    search: Entity<InputState>,
    pub(crate) form: Form,
    /// Counts the findings shown, so each starts at the top.
    pub(crate) scrolls: usize,
    tagged: Option<Tagged>,
    pub(crate) pair: Entity<MessagePair>,
    /// Under the table, beside the form, and under the requests.
    dividers: [Entity<ResizableState>; 3],
}

impl IssueView {
    pub fn new(ctx: &Arc<SuiteContext>, sink: &Arc<Sink>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let me = cx.entity().downgrade();
        let table = cx.new(|cx| TableState::new(IssueRows::new(me.clone()), window, cx).row_selectable(false));
        cx.observe_in(&table, window, |v, _, window, cx| v.follow(window, cx)).detach();
        let search = cx.new(|cx| ui::search_state(window, cx));
        cx.subscribe(&search, |v, search, e: &InputEvent, cx| {
            if let InputEvent::Change = e {
                let text = search.read(cx).value().to_string();
                v.arrange(cx, |rows| rows.set_search(&text));
            }
        })
        .detach();
        // Told whether something was found, rather than a project opened.
        let changed = bridge::connect_in(window, cx, |v: &mut Self, live: Vec<bool>, window, cx| {
            if live.contains(&false) {
                // Another copy of the project may have the finding on show too, and other requests under the same numbers.
                v.tagged = None;
            }
            v.refresh(live.contains(&true), window, cx);
        });
        let weak = Arc::downgrade(ctx);
        ctx.issues().listen(move || {
            changed.post(weak.upgrade().is_some_and(|ctx| !ctx.restoring()));
        });
        sink.connect(bridge::connect_in(window, cx, |v: &mut Self, _: Vec<()>, window, cx| v.take(window, cx)));
        shell::opens(Issues::TOOL, cx, move |id, window, cx| {
            me.update(cx, |v, cx| v.open(id, window, cx)).ok();
        });
        let mut editor = |kind| cx.new(|cx| MessageEditor::new(Some(ctx.clone()), kind, false, window, cx));
        let (request, response) = (editor(MessageEditorModel::REQUEST), editor(MessageEditorModel::RESPONSE));
        let mut view = IssueView {
            ctx: ctx.clone(),
            sink: sink.clone(),
            table,
            focus: cx.focus_handle(),
            search,
            form: Form::new(window, cx),
            scrolls: 0,
            tagged: None,
            pair: cx.new(|cx| MessagePair::new(request, response, cx)),
            dividers: std::array::from_fn(|_| ui::divider(cx)),
        };
        view.refresh(false, window, cx);
        view
    }

    fn rows<'a>(&self, cx: &'a App) -> &'a IssueRows {
        self.table.read(cx).delegate()
    }

    fn arrange<T>(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut IssueRows) -> T) -> T {
        self.table.update(cx, |t, cx| {
            let done = f(t.delegate_mut());
            cx.notify();
            done
        })
    }

    /// Read the findings again. `live` when they changed while the project was open.
    fn refresh(&mut self, live: bool, window: &mut Window, cx: &mut Context<Self>) {
        let all = self.ctx.issues().all();
        if live && all.len() > self.rows(cx).issues().len() {
            shell::badge_tool(Issues::TOOL, cx);
        }
        let shown = self.form.issue.as_ref().and_then(|on| all.iter().find(|i| i.finding.id == on.finding.id)).cloned();
        self.arrange(cx, |rows| rows.set_issues(all));
        self.show(shown, window, cx);
    }

    /// Show the first of the findings selected, unless one of them is on show: an edit may have moved it below another.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.rows(cx).selected();
        let on = self.form.issue.as_ref().map(|i| &i.finding.id);
        if selected.iter().any(|i| Some(&i.finding.id) == on) || (selected.is_empty() && on.is_none()) {
            return;
        }
        let now = selected.first().map(|i| (*i).clone());
        self.scrolls += 1;
        self.show(now, window, cx);
    }

    fn show(&mut self, issue: Option<Issue>, window: &mut Window, cx: &mut Context<Self>) {
        let numbers = issue.as_ref().map(|i| i.finding.requests.clone());
        let same = issue.as_ref().map(|i| &i.finding.id) == self.form.issue.as_ref().map(|i| &i.finding.id);
        if !same || self.tagged.as_ref().map(|t| &t.numbers) != numbers.as_ref() {
            let on = self.tagged.as_ref().filter(|t| same && !t.entries.is_empty());
            let more = on.and_then(|t| numbers.as_ref()?.strip_prefix(t.numbers.as_slice())).map(|more| self.entries(more));
            match (&mut self.tagged, numbers, more) {
                // The scanner may have added to them while the user reads one.
                (Some(tagged), Some(numbers), Some(more)) => {
                    tagged.list.read(cx).add(&more, cx);
                    tagged.entries.extend(more);
                    tagged.numbers = numbers;
                }
                (_, numbers, _) => self.tagged = numbers.map(|numbers| self.tag(numbers, window, cx)),
            }
        }
        self.form.fill(issue, window, cx);
        cx.notify();
    }

    /// Those of `numbers` that the history has.
    fn entries(&self, numbers: &[i32]) -> Vec<Arc<LogEntry>> {
        self.ctx.store().all().into_iter().filter(|e| numbers.contains(&e.number())).collect()
    }

    fn tag(&self, numbers: Vec<i32>, window: &mut Window, cx: &mut Context<Self>) -> Tagged {
        let entries = self.entries(&numbers);
        let list = cx.new(|cx| HistoryTable::listing(&self.ctx, &entries, window, cx));
        cx.subscribe(&list, |v, _, e: &HistorySelected, cx| v.pair.update(cx, |pair, cx| pair.show(e.0.as_ref(), cx))).detach();
        if entries.is_empty() {
            self.pair.update(cx, |pair, cx| pair.show(None, cx));
        }
        Tagged { numbers, entries, list }
    }

    /// Change the finding on show.
    pub(crate) fn edit(&mut self, change: impl FnOnce(&mut Issue)) {
        let Some(on) = &self.form.issue else { return };
        let (issues, id) = (self.ctx.issues(), on.finding.id.clone());
        issues.edit(&id, change);
        // The requests are read anew when they are told to have changed.
        self.form.issue = issues.get(&id);
    }

    /// Put the finding with this `id` on show, if there still is one.
    fn open(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        // It may have been added just now.
        self.refresh(false, window, cx);
        if self.ctx.issues().get(id).is_some() {
            let row = self.arrange(cx, |rows| rows.select(id));
            if let Some(row) = row {
                self.table.update(cx, |t, cx| t.scroll_to_row(row, cx));
            }
        }
    }

    pub(crate) fn press_row(&mut self, row: Option<usize>, toggle: bool, extend: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        self.arrange(cx, |rows| rows.press(row, toggle, extend));
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = &e.keystroke.modifiers;
        let (key, secondary, shift) = (e.keystroke.key.clone(), m.secondary(cx), m.shift);
        if matches!(key.as_str(), "delete" | "backspace") {
            let ids = self.rows(cx).selected().iter().map(|i| i.finding.id.clone()).collect();
            return self.delete(ids, window, cx);
        }
        if let Some(row) = self.arrange(cx, |rows| rows.key(&key, secondary, shift)) {
            self.table.update(cx, |t, cx| t.scroll_to_row(row, cx));
        }
    }

    /// "Add to finding" was chosen, maybe in another window.
    fn take(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let sent = self.sink.take();
        if sent.is_empty() {
            return;
        }
        window.activate_window();
        let (ctx, me) = (self.ctx.clone(), cx.entity().downgrade());
        let sent = Rc::new(sent);
        let tagged = sent.clone();
        draft::ask(&self.ctx, MessageActions::ADD_TO_FINDING, &tagged, window, cx, move |written, _, window, cx| {
            let entries = recorded(&ctx, &sent);
            let id = match written {
                Written::New(mut issue) => {
                    issue.tag(&entries);
                    ctx.issues().add(*issue)
                }
                Written::Known(id) => {
                    ctx.issues().edit(&id, |issue| issue.tag(&entries));
                    id
                }
            };
            // The user stays where the requests are, and finds it on show here.
            shell::badge_tool(Issues::TOOL, cx);
            me.update(cx, |v, cx| v.open(&id, window, cx)).ok();
        });
    }

    fn write_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (ctx, me) = (self.ctx.clone(), cx.entity().downgrade());
        draft::ask(&self.ctx, "New finding", &[], window, cx, move |written, entries, window, cx| {
            if let Written::New(mut issue) = written {
                issue.tag(&entries);
                let id = ctx.issues().add(*issue);
                me.update(cx, |v, cx| v.open(&id, window, cx)).ok();
            }
        });
    }

    fn add_requests(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.form.issue.as_ref().map(|i| i.finding.id.clone()) else { return };
        let ctx = self.ctx.clone();
        draft::ask_requests(&self.ctx, window, cx, move |entries, _, _| ctx.issues().edit(&id, |issue| issue.tag(&entries)));
    }

    /// Take the requests chosen among the tagged ones off the finding. They stay in the history.
    fn untag(&mut self, cx: &mut Context<Self>) {
        let Some(tagged) = &self.tagged else { return };
        let off: Vec<i32> = tagged.list.read(cx).selected(cx).iter().map(|e| e.number()).collect();
        if let Some(on) = &self.form.issue {
            self.ctx.issues().edit(&on.finding.id, |issue| issue.finding.requests.retain(|n| !off.contains(n)));
        }
    }

    pub(crate) fn delete(&mut self, ids: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let question = match ids.as_slice() {
            [] => return,
            [id] => match self.ctx.issues().get(id) {
                Some(issue) => format!("Delete \"{}\"? It cannot be brought back.", written_out(&issue.finding.title)),
                None => return,
            },
            more => format!("Delete {} findings? They cannot be brought back.", more.len()),
        };
        let ctx = self.ctx.clone();
        OptionDialog::new("Delete finding").kind(DialogKind::Question).buttons(&["Cancel", "Delete"]).primary(1).show(
            window,
            cx,
            move |_, _| ui::text(question.clone()).into_any_element(),
            move |answer, _, _| {
                if answer == Some(1) {
                    ctx.issues().remove(&ids);
                }
            },
        );
    }

    /// Those listed as one Markdown text.
    fn report(&self, cx: &App) -> String {
        format!("# Findings\n\n{}", self.rows(cx).shown().map(Issue::markdown).collect::<Vec<_>>().join("\n"))
    }

    fn save_report(&self, window: &mut Window, cx: &mut App) {
        let report = self.report(cx);
        let mut chooser = FileChooser::new();
        chooser.set_selected_file(Some(PathBuf::from("findings.md")));
        chooser.show_save_dialog(window, cx, move |file, window, cx| {
            if let Some(file) = file
                && let Err(e) = std::fs::write(&file, &report)
            {
                ui::message_dialog(window, cx, DialogKind::Error, "Save findings", format!("{} could not be written: {e}", file.display()));
            }
        });
    }

    fn bar(&self, cx: &mut Context<Self>) -> Div {
        let rows = self.rows(cx);
        let count = |status: Option<Status>| rows.issues().iter().filter(|i| status.is_none_or(|s| s == i.status)).count();
        let kinds: Vec<Option<Status>> = std::iter::once(None).chain(Status::ALL.map(Some)).collect();
        let labels: Vec<String> = kinds.iter().map(|&k| format!("{} ({})", k.map_or("All", Status::name), count(k))).collect();
        let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
        let at = kinds.iter().position(|&k| k == rows.status()).unwrap_or(0);
        let some = rows.shown().next().is_some();
        let filter = ui::segmented("issue-filter", &labels, at, ui::val(cx, move |v, i: usize, _, cx| v.arrange(cx, |rows| rows.set_status(kinds[i]))));
        let new = ui::primary_button("issue-new", "New finding...", Some("Write a finding down and choose the requests that show it"))
            .on_click(cx.listener(|v, _, window, cx| v.write_new(window, cx)));
        let copy = ui::button_tip("issue-copy-all", "Copy all", "The findings listed, as Markdown").disabled(!some);
        let copy = copy.on_click(cx.listener(|v, _, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(v.report(cx)))));
        let save = ui::button_tip("issue-save", "Save as Markdown...", "The findings listed").disabled(!some).on_click(cx.listener(|v, _, window, cx| v.save_report(window, cx)));
        div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .p(px(8.))
            .child(filter)
            .child(div().flex_1().min_w(px(ui::em(140.))).max_w(px(ui::em(300.))).child(ui::search_field(&self.search)))
            .child(div().flex_1())
            .child(copy)
            .child(save)
            .child(new)
    }

    fn list(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (table, me) = (self.table.clone(), cx.entity());
        div()
            .id("issue-table")
            .key_context("SuiteRows")
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|v, e: &KeyDownEvent, window, cx| v.key(e, window, cx)))
            .border_t_1()
            .border_color(palette().border)
            .bg(palette().content)
            .child(flat_table::wide(&self.table, cx))
            .context_menu(move |menu, window, cx| {
                let selected = table.update(cx, |t, cx| {
                    if let Some(row) = t.right_clicked_row() {
                        // The selection shows the row, so gpui-component's right-click outline is cleared.
                        t.set_right_clicked_row(None, cx);
                        t.delegate_mut().press_for_menu(row);
                        cx.notify();
                    }
                    t.delegate().selected().into_iter().cloned().collect()
                });
                menu_of(selected, &me, menu, window, cx)
            })
    }

    fn requests(&self, cx: &mut Context<Self>) -> Option<Div> {
        let (p, tagged) = (palette(), self.tagged.as_ref()?);
        let gone = tagged.numbers.len() - tagged.entries.len();
        let told = match (tagged.numbers.len(), gone) {
            (0, _) => "No requests are tagged".to_string(),
            (n, 0) => format!("Shown by {n} request{}", if n == 1 { "" } else { "s" }),
            (n, gone) => format!("Shown by {n} request{}, {gone} of which the history no longer has", if n == 1 { "" } else { "s" }),
        };
        let add = ui::button_tip("issue-tag", "Add requests...", "Choose requests from the history").on_click(cx.listener(|v, _, window, cx| v.add_requests(window, cx)));
        let remove = ui::button_tip("issue-untag", "Remove", "Take the selected requests off this finding. They stay in the history.");
        let remove = remove.disabled(tagged.entries.is_empty()).on_click(cx.listener(|v, _, _, cx| v.untag(cx)));
        let bar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .p(px(8.))
            .plain_font()
            .text_color(p.text)
            .child(div().flex_1().min_w_0().truncate().child(ui::text(told)))
            .child(remove)
            .child(add);
        let shown = (!tagged.entries.is_empty()).then(|| div().flex_1().min_h_0().child(ui::split(&self.dividers[2], Axis::Vertical, 0.3, tagged.list.clone(), self.pair.clone())));
        Some(div().size_full().flex().flex_col().bg(p.bg).child(bar).children(shown))
    }
}

/// The menu of the findings `selected`.
fn menu_of(selected: Vec<Issue>, me: &Entity<IssueView>, menu: PopupMenu, window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
    if selected.is_empty() {
        return menu;
    }
    let ids: Rc<Vec<String>> = Rc::new(selected.iter().map(|i| i.finding.id.clone()).collect());
    let issues = me.read(cx).ctx.issues().clone();
    // An item that has all of them changed.
    let item = {
        let ids = ids.clone();
        move |name: &str, on: bool, change: Rc<dyn Fn(&mut Issue)>| {
            let (issues, ids) = (issues.clone(), ids.clone());
            PopupMenuItem::new(name.to_string()).checked(on).on_click(move |_, _, _| ids.iter().for_each(|id| issues.edit(id, |issue| change(issue))))
        }
    };
    let menu = Status::ALL.into_iter().fold(menu, |menu, status| {
        let on = selected.iter().all(|i| i.status == status);
        menu.item(item(status.name(), on, Rc::new(move |issue| issue.status = status)))
    });
    let severities = Severity::ALL.map(|severity| (severity, selected.iter().all(|i| i.finding.severity == severity)));
    let copied = selected.iter().map(Issue::markdown).collect::<Vec<_>>().join("\n");
    let me = me.downgrade();
    menu.separator()
        .submenu("Severity", window, cx, move |menu, _, _| {
            severities.into_iter().fold(menu, |menu, (severity, on)| menu.item(item(severity.name(), on, Rc::new(move |issue| issue.finding.severity = severity))))
        })
        .item(PopupMenuItem::new("Copy as Markdown").on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()))))
        .separator()
        .item(PopupMenuItem::new("Delete").on_click(move |_, window, cx| {
            me.update(cx, |v, cx| v.delete(ids.to_vec(), window, cx)).ok();
        }))
}

impl Render for IssueView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette();
        let page = div().size_full().flex().flex_col().bg(p.bg);
        if self.rows(cx).issues().is_empty() {
            let new = ui::primary_button("issue-new", "New finding...", None).on_click(cx.listener(|v, _, window, cx| v.write_new(window, cx)));
            return page.child(empty_state::general(Some(glyphs::search(40., p.muted)), 20., "No findings yet", NONE, 440., p.content, vec![new.into_any_element()]));
        }
        let below = match (self.form(cx), self.requests(cx)) {
            (Some(form), Some(requests)) => ui::split(&self.dividers[1], Axis::Horizontal, 0.42, form, requests).into_any_element(),
            _ => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .plain_font()
                .text_color(p.muted)
                .child(ui::text("Select a finding to read and change it"))
                .into_any_element(),
        };
        let list = self.list(cx);
        page.child(self.bar(cx)).child(div().flex_1().min_h_0().child(ui::split(&self.dividers[0], Axis::Vertical, 0.35, list, below)))
    }
}
