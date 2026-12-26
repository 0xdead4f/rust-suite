//! The tab, headless.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::base::test_support::texts;
use gpui_kit::component::table::TableDelegate as _;
use gpui_kit::test::TestWindowExt as _;
// Not `gpui_kit::*`: its `test` would shadow `#[test]`.
use gpui_kit::{AnyWindowHandle, App, AppContext as _, Entity, Focusable as _, Modifiers, TestAppContext, Window, px, size};
use rustsuite_core::agent::scan::Severity;
use rustsuite_core::core::{HttpMessage, HttpService, LogEntry, Settings, SuiteContext, ToolModule as _};
use rustsuite_core::issues::{Issue, Issues, Status};
use rustsuite_core::ui::MessageActions;
use rustsuite_ui::{shell, testing};

use crate::view::IssueView;
use crate::{IssueTool, Sink};

/// The suite around the tab, which keeps the name of the tool in front and of the one that has news.
struct Front(AnyWindowHandle, Rc<RefCell<String>>, Rc<RefCell<String>>);

impl shell::Shell for Front {
    fn main_window(&self) -> AnyWindowHandle {
        self.0
    }
    fn select_tool(&self, name: &str, _: &mut App) {
        *self.1.borrow_mut() = name.into();
    }
    fn selected_tool(&self, _: &App) -> String {
        self.1.borrow().clone()
    }
    fn select_tab(&self, _: &str, _: &str, _: &mut App) {}
    fn launch_browser(&self, _: &mut App) {}
    fn badge_tool(&self, name: &str, _: &mut App) {
        *self.2.borrow_mut() = name.into();
    }
}

struct Tab<'a> {
    cx: &'a mut TestAppContext,
    ctx: Arc<SuiteContext>,
    window: AnyWindowHandle,
    view: Entity<IssueView>,
    front: Rc<RefCell<String>>,
    badged: Rc<RefCell<String>>,
}

impl<'a> Tab<'a> {
    fn open(cx: &'a mut TestAppContext) -> Self {
        Settings::in_memory();
        cx.update(|cx| cx.set_reduce_motion(true));
        let ctx = SuiteContext::new();
        let sink = Arc::<Sink>::default();
        IssueTool { ctx: ctx.clone(), sink: sink.clone() }.init(&ctx);
        let (window, view) = testing::open(cx, size(px(1300.), px(900.)), |window, cx| cx.new(|cx| IssueView::new(&ctx, &sink, window, cx)));
        let (front, badged) = <(Rc<_>, Rc<_>)>::default();
        let shown = Rc::new(Front(window, Rc::clone(&front), Rc::clone(&badged)));
        cx.update(|cx| shell::install(shown, cx));
        cx.update_window(window, |_, window, _| window.activate_window()).expect("the window is there");
        cx.run_until_parked();
        Tab { cx, ctx, window, view, front, badged }
    }

    fn act<T>(&mut self, f: impl FnOnce(&mut Window, &mut App) -> T) -> T {
        self.cx.run_until_parked();
        let done = self
            .cx
            .update_window(self.window, |_, window, cx| {
                window.render_frame(cx);
                f(window, cx)
            })
            .expect("the window is there");
        self.cx.run_until_parked();
        done
    }

    fn click(&mut self, id: &'static str) {
        self.act(|window, cx| window.click(id, cx));
    }

    /// Press button `i` of the dialog.
    fn answer(&mut self, i: usize) {
        self.act(|window, cx| window.click(("option", i), cx));
    }

    fn write(&mut self, text: &str) {
        self.act(|window, cx| window.input(text, cx));
    }

    fn texts(&mut self) -> Vec<String> {
        self.act(|window, _| texts(window).iter().map(|t| t.text().to_string()).collect())
    }

    fn says(&mut self, text: &str) -> bool {
        self.texts().iter().any(|t| t.contains(text))
    }

    fn has(&mut self, text: &str) -> bool {
        self.texts().iter().any(|t| t == text)
    }

    /// The titles listed.
    fn listed(&mut self) -> Vec<String> {
        self.cx.run_until_parked();
        self.cx.read(|cx| self.view.read(cx).table.read(cx).delegate().shown().map(|i| i.finding.title.clone()).collect())
    }

    fn select(&mut self, row: usize) {
        self.act(|window, cx| window.click(("issue", row), cx));
    }

    fn only(&self) -> Issue {
        let mut all = self.ctx.issues().all();
        assert_eq!(all.len(), 1);
        all.remove(0)
    }

    fn sent(&self, path: &str) -> Arc<LogEntry> {
        let service = HttpService::new("shop.example", 443, true);
        self.ctx.record("proxy", service, HttpMessage::new(format!("GET {path} HTTP/1.1\r\nHost: shop.example\r\n\r\n").into_bytes()))
    }
}

fn issue(title: &str, severity: Severity) -> Issue {
    Issue::new(title, severity)
}

#[gpui_kit::test]
fn a_request_sent_here_becomes_a_finding_or_goes_to_one(cx: &mut TestAppContext) {
    let mut tab = Tab::open(cx);
    let (a, b) = (tab.sent("/a?id=1"), tab.sent("/b"));
    MessageActions::send_entries(&tab.ctx.clone(), MessageActions::FINDINGS, &[a.clone(), b.clone()]);
    assert!(tab.says("GET https://shop.example/a?id=1") && tab.says("GET https://shop.example/b") && !tab.has("Add to"), "{:?}", tab.texts());
    assert!(tab.ctx.issues().is_empty(), "nothing happens before the user says so");
    tab.write("IDOR in id");
    tab.answer(1);
    let made = tab.only();
    assert_eq!((made.finding.title.as_str(), made.finding.url.as_str(), made.finding.severity), ("IDOR in id", "https://shop.example/a?id=1", Severity::Medium));
    assert_eq!((made.finding.requests.as_slice(), made.chat, made.status), (&[a.number(), b.number()][..], None, Status::Unconfirmed));
    assert_eq!((tab.badged.borrow().as_str(), tab.front.borrow().as_str()), (Issues::TOOL, ""), "the user stays where the requests are");

    // What no history has is recorded, and only once it is wanted.
    let recorded = tab.ctx.store().size();
    let service = HttpService::new("other.example", 80, false);
    let request = HttpMessage::new(b"GET /c HTTP/1.1\r\nHost: other.example\r\n\r\n".to_vec());
    for (answer, more) in [(0, 0), (1, 1)] {
        tab.ctx.send_to(MessageActions::FINDINGS, Some(&service), Some(&request), None, None);
        assert!(tab.has("Add to"), "{:?}", tab.texts());
        // The finding there is, below "New finding".
        tab.act(|window, cx| window.click("issue-into", cx));
        tab.act(|window, cx| window.press("down", cx));
        tab.act(|window, cx| window.press("enter", cx));
        tab.answer(answer);
        assert_eq!(tab.ctx.store().size(), recorded + more);
    }
    let made = tab.only();
    assert_eq!((made.finding.title.as_str(), made.finding.requests.len()), ("IDOR in id", 3));

    // Another of the same name can be chosen as well.
    let twin = tab.ctx.issues().add(issue("IDOR in id", Severity::Medium));
    MessageActions::send_entries(&tab.ctx.clone(), MessageActions::FINDINGS, std::slice::from_ref(&b));
    tab.act(|window, cx| window.click("issue-into", cx));
    for key in ["down", "down", "enter"] {
        tab.act(|window, cx| window.press(key, cx));
    }
    tab.answer(1);
    assert_eq!(tab.ctx.issues().get(&twin).unwrap().finding.requests, [b.number()]);
}

#[gpui_kit::test]
fn a_finding_is_corrected_where_it_is_shown(cx: &mut TestAppContext) {
    let mut tab = Tab::open(cx);
    let e = tab.sent("/a");
    let mut one = issue("Weak cookie", Severity::Low);
    one.finding.detail = "It is **readable**.".into();
    one.tag(std::slice::from_ref(&e));
    one.finding.requests.push(9999);
    tab.ctx.issues().add(one);
    tab.ctx.issues().add(issue("Open redirect", Severity::High));
    assert_eq!(tab.listed(), ["Open redirect", "Weak cookie"], "the worst first");
    tab.select(1);
    assert!(tab.says("It is readable") && tab.says("Shown by 2 requests, 1 of which the history no longer has"), "{:?}", tab.texts());
    let shown = |tab: &Tab| tab.cx.read(|cx| String::from_utf8_lossy(tab.view.read(cx).pair.read(cx).request().read(cx).bytes()).into_owned());
    assert!(shown(&tab).starts_with("GET /a "));

    // Typing keeps the field and the row, whatever the table does with it.
    let id = tab.ctx.issues().all()[0].finding.id.clone();
    let title = tab.cx.read(|cx| tab.view.read(cx).form.title.clone());
    tab.act(|window, cx| title.update(cx, |t, cx| t.focus(window, cx)));
    tab.act(|window, cx| window.press("end", cx));
    for c in [" ", "f", "l", "a", "g"] {
        tab.write(c);
    }
    assert_eq!(tab.ctx.issues().get(&id).unwrap().finding.title, "Weak cookie flag");
    assert_eq!(tab.listed(), ["Open redirect", "Weak cookie flag"]);
    tab.click("issue-write");
    let detail = tab.cx.read(|cx| tab.view.read(cx).form.detail.clone());
    tab.act(|window, cx| detail.update(cx, |t, cx| t.focus(window, cx)));
    tab.write("Now: ");
    tab.click("issue-write");
    assert!(tab.says("Now: It is readable"), "{:?}", tab.texts());
    let notes = tab.cx.read(|cx| tab.view.read(cx).form.notes.clone());
    tab.act(|window, cx| notes.update(cx, |t, cx| t.focus(window, cx)));
    tab.write("Told the team");

    tab.act(|window, cx| window.click(("issue-status".into(), "1"), cx));
    let now = tab.ctx.issues().get(&id).unwrap();
    assert_eq!((now.status, now.notes.as_str(), now.finding.detail.as_str()), (Status::Confirmed, "Told the team", "Now: It is **readable**."));

    // A request is taken off the finding, and not out of the history.
    tab.click("issue-untag");
    assert_eq!(tab.ctx.issues().get(&id).unwrap().finding.requests, [9999]);
    assert!(tab.ctx.store().size() == 1 && tab.says("Shown by 1 request, 1 of which"), "{:?}", tab.texts());

    // The other one shows its own.
    tab.select(0);
    assert!(tab.says("No requests are tagged"));
    assert_eq!(tab.cx.read(|cx| tab.view.read(cx).form.title.read(cx).value().to_string()), "Open redirect");
    assert!(tab.cx.read(|cx| tab.view.read(cx).form.writing), "there is nothing to read yet");
    tab.click("issue-delete");
    assert_eq!(tab.ctx.issues().all().len(), 2);
    tab.answer(1);
    assert_eq!((tab.listed(), tab.only().finding.id), (vec!["Weak cookie flag".to_string()], id));
}

#[gpui_kit::test]
fn what_is_marked_stays_in_sight_until_another_is_selected(cx: &mut TestAppContext) {
    let mut tab = Tab::open(cx);
    for (title, severity) in [("A", Severity::Critical), ("B", Severity::High), ("C", Severity::Low)] {
        tab.ctx.issues().add(issue(title, severity));
    }
    tab.act(|window, cx| window.click(("issue-filter".into(), "1"), cx));
    assert_eq!(tab.listed(), ["A", "B", "C"]);
    tab.select(0);
    tab.act(|window, cx| window.click(("issue-status".into(), "2"), cx));
    assert_eq!(tab.listed(), ["A", "B", "C"]);
    tab.select(1);
    assert_eq!(tab.cx.read(|cx| tab.view.read(cx).form.issue.as_ref().unwrap().finding.title.clone()), "B");
    tab.act(|window, cx| window.click(("issue-status".into(), "1"), cx));
    assert_eq!(tab.listed(), ["B", "C"]);
    tab.act(|window, cx| window.click(("issue-filter".into(), "3"), cx));
    assert_eq!(tab.listed(), ["A"]);
    assert!(tab.says("All (3)") && tab.says("Unconfirmed (1)") && tab.says("Confirmed (1)") && tab.says("False positive (1)"), "{:?}", tab.texts());

    // Another tool leads to one that is not listed.
    let id = tab.ctx.issues().all()[2].finding.id.clone();
    tab.act(|_, cx| shell::open(Issues::TOOL, &id, cx));
    assert_eq!((tab.front.borrow().as_str(), tab.cx.read(|cx| tab.view.read(cx).form.issue.as_ref().map(|i| i.finding.title.clone()))), (Issues::TOOL, Some("C".into())));
    assert_eq!(tab.listed(), ["A", "C"]);

    // One that an edit moves below another selected one stays on show.
    tab.act(|window, cx| window.click(("issue-filter".into(), "0"), cx));
    tab.select(0);
    let shown = |tab: &Tab| tab.cx.read(|cx| tab.view.read(cx).form.issue.as_ref().map(|i| i.finding.title.clone()).unwrap());
    assert_eq!((tab.listed(), shown(&tab).as_str()), (vec!["A".into(), "B".into(), "C".into()], "A"));
    tab.act(|window, cx| window.press("shift-down", cx));
    let a = tab.ctx.issues().all()[0].finding.id.clone();
    tab.ctx.issues().edit(&a, |i| i.finding.severity = Severity::Info);
    assert_eq!((tab.listed(), shown(&tab).as_str()), (vec!["B".into(), "C".into(), "A".into()], "A"));

    // The keyboard reaches the rows too.
    tab.select(0);
    let table = tab.view.read_with(tab.cx, |v, _| v.table.clone());
    tab.act(|window, cx| table.read(cx).focus_handle(cx).focus(window, cx));
    for (key, title) in [("down", "C"), ("down", "A"), ("up", "C")] {
        tab.act(|window, cx| window.press(key, cx));
        assert_eq!(shown(&tab), title, "{key}");
    }

    // Another project has none of them.
    tab.ctx.issues().clear();
    assert!(tab.listed().is_empty() && tab.cx.read(|cx| tab.view.read(cx).form.issue.is_none()));
}

#[gpui_kit::test]
fn a_request_that_is_added_leaves_the_one_being_read(cx: &mut TestAppContext) {
    let mut tab = Tab::open(cx);
    let entries = ["/a", "/b", "/c"].map(|path| tab.sent(path));
    let mut of_two = issue("A", Severity::High);
    of_two.tag(&entries[..2]);
    let id = tab.ctx.issues().add(of_two);
    tab.select(0);
    // The newest is the first row and selected.
    tab.act(|window, cx| window.within("history-table").click(("history", 1usize), cx));
    tab.ctx.issues().edit(&id, |issue| issue.tag(&entries[2..]));
    assert!(tab.says("Shown by 3 requests"), "{:?}", tab.texts());
    tab.click("issue-untag");
    assert_eq!(tab.only().finding.requests, [entries[1].number(), entries[2].number()], "/a was still the one selected");
}

#[gpui_kit::test]
fn another_copy_of_the_project_shows_its_own_requests(cx: &mut TestAppContext) {
    let mut tab = Tab::open(cx);
    let entries = ["/a", "/b"].map(|path| tab.sent(path));
    let mut one = issue("A", Severity::High);
    one.tag(&entries[..1]);
    tab.ctx.issues().add(one);
    tab.select(0);
    // It has the same finding, with one more request, and its history lacks the first.
    let mut copy = tab.only();
    copy.finding.requests.push(entries[1].number());
    tab.ctx.set_restoring(true);
    tab.ctx.issues().clear();
    tab.ctx.store().replace_all(&entries[1..]);
    tab.ctx.issues().restore(serde_json::json!({"v": 1, "issues": [copy]}));
    tab.ctx.set_restoring(false);
    assert!(tab.says("1 of which the history no longer has"), "{:?}", tab.texts());
}

#[gpui_kit::test]
fn a_new_finding_is_shown_by_requests_chosen_from_the_history(cx: &mut TestAppContext) {
    let mut tab = Tab::open(cx);
    let (a, b, _) = (tab.sent("/a"), tab.sent("/b"), tab.sent("/c"));
    tab.click("issue-new");
    tab.write("Found by hand");
    // The newest first.
    tab.act(|window, cx| window.within("history-table").click(("history", 1usize), cx));
    assert!(tab.says("1 request is chosen"), "{:?}", tab.texts());
    // Those chosen stay while others are searched for, and Enter there is not the button's.
    tab.act(|window, cx| window.press("shift-tab", cx));
    tab.write("example/a");
    tab.act(|window, cx| window.press("enter", cx));
    assert!(tab.ctx.issues().is_empty() && tab.says("1 request is chosen"), "{:?}", tab.texts());
    assert!(tab.act(|window, _| window.within("history-table").try_find(("history", 2usize)).is_none()), "/c is not listed");
    tab.act(|window, cx| {
        let toggle = Modifiers::secondary_key(cx);
        window.within("history-table").click_with_modifiers(("history", 1usize), toggle, cx)
    });
    tab.answer(1);
    let made = tab.only();
    assert_eq!((made.finding.title.as_str(), made.finding.requests.as_slice()), ("Found by hand", &[b.number(), a.number()][..]));
    assert_eq!(tab.cx.read(|cx| tab.view.read(cx).form.issue.as_ref().map(|i| i.finding.id.clone())), Some(made.finding.id), "it is on show");
    let rows = tab.cx.read(|cx| tab.view.read(cx).table.read(cx).delegate().rows_count(cx));
    assert_eq!(rows, 1);

    // By the keyboard too: Tab goes from the search to the list.
    tab.click("issue-tag");
    for key in ["tab", "down"] {
        tab.act(|window, cx| window.press(key, cx));
    }
    assert!(tab.says("1 request is chosen"), "{:?}", tab.texts());
    tab.answer(1);
    assert_eq!(tab.only().finding.requests.len(), 3);
}
