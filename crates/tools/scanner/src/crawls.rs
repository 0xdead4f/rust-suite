//! The crawls of the session, and what the chosen one found.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::base::ResizableState;
use gpui_kit::component::table::TableState;
use gpui_kit::*;
use rustsuite_core::agent::mcp_client::written_out;
use rustsuite_core::core::{HttpMessage, HttpService, SuiteContext};
use rustsuite_core::crawler::{Crawl, CrawlOptions, CrawlState, Crawls, Found, Verdict};
use rustsuite_core::proxy::HistoryModel;
use rustsuite_core::target;
use rustsuite_core::ui::{MessageActions, MessageEditorModel};
use rustsuite_proxy::history_model::{HistorySelected, HistoryTable};
use rustsuite_ui::message_editor::MessageEditor;
use rustsuite_ui::message_pair::MessagePair;
use rustsuite_ui::settings::rows_table::{Cell, Rows, reselect, selected};
use rustsuite_ui::theme::{flat_table, palette};
use rustsuite_ui::ui::{self, UiFont as _};
use rustsuite_ui::{bridge, empty_state, glyphs, shell};

use crate::TOOL;
use crate::start::{self, Start};

const NONE: &str = "Right-click a request anywhere in the suite, or a host in the site map, and choose Crawl from here, or start at an address of your own. \
    The pages are recorded in the site map, where Search finds them too, and the passive scan reads them.";
/// More at once would take all there is of threads and connections.
const MOST: usize = 10;
/// How long changes are gathered before they are shown.
pub const PAUSE: Duration = Duration::from_millis(200);

const COLUMNS: [&str; 6] = ["Start", "State", "Requests", "Found", "Depth", "Started"];
const WIDTHS: [f32; 6] = [420., 80., 90., 70., 60., 150.];
const REST: [&str; 3] = ["Method", "Address", "Why"];
const REST_WIDTHS: [f32; 3] = [60., 520., 400.];

/// What the chosen crawl found.
struct Shown {
    crawl: Arc<Crawl>,
    /// Those it fetched, which are entries of the history.
    model: Arc<HistoryModel>,
    fetched: Entity<HistoryTable>,
    /// Those it did not, and why, with their places in the crawl, in the order of these.
    rest: Rc<RefCell<Vec<(usize, Found)>>>,
    rest_table: Entity<TableState<Rows>>,
    on_rest: bool,
    /// How far the changes of the crawl were read.
    seen: usize,
    /// The places of those that are in `model`.
    listed: HashSet<usize>,
}

pub struct CrawlView {
    ctx: Arc<SuiteContext>,
    crawls: Arc<Crawls>,
    rows: Rc<RefCell<Vec<Arc<Crawl>>>>,
    table: Entity<TableState<Rows>>,
    shown: Option<Shown>,
    pair: Entity<MessagePair>,
    dividers: [Entity<ResizableState>; 2],
    /// Whether what changed is to be shown once [`PAUSE`] is over.
    due: bool,
    /// How many went on when they were last shown.
    running: usize,
}

fn ended(crawl: &Crawl) -> bool {
    matches!(crawl.state(), CrawlState::Finished | CrawlState::Stopped)
}

impl CrawlView {
    pub fn new(ctx: &Arc<SuiteContext>, crawls: &Arc<Crawls>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let rows = Rc::new(RefCell::new(Vec::<Arc<Crawl>>::new()));
        let (count, cells) = (rows.clone(), rows.clone());
        let cell = move |r: usize, c: usize| {
            let rows = cells.borrow();
            let Some(crawl) = rows.get(r) else { return Cell::Text(String::new()) };
            Cell::Text(match c {
                0 => written_out(crawl.url()),
                1 => crawl.state().name().into(),
                2 => format!("{} of {}", crawl.progress().done, crawl.progress().total),
                3 => crawl.found_count().to_string(),
                4 => crawl.options().max_depth.to_string(),
                _ => target::stamp(crawl.started()),
            })
        };
        let table = Rows::new(&COLUMNS, &WIDTHS, move || count.borrow().len(), cell).into_state(window, cx);
        cx.observe_in(&table, window, |v, _, window, cx| v.follow(window, cx)).detach();

        let changed = bridge::connect(cx, |v: &mut Self, _: Vec<()>, cx| v.changed(cx));
        crawls.listen(move || {
            changed.post(());
        });
        let sent = bridge::connect_in(window, cx, |v: &mut Self, starts: Vec<Start>, window, cx| v.ask(starts, window, cx));
        ctx.register_sink(
            MessageActions::CRAWLER,
            Arc::new(move |service: Option<&HttpService>, request: Option<&HttpMessage>, _: Option<&HttpMessage>, _: Option<&str>| {
                if let (Some(service), Some(request)) = (service, request) {
                    sent.post((service.clone(), request.clone()));
                }
            }),
        );
        let mut editor = |kind| cx.new(|cx| MessageEditor::new(Some(ctx.clone()), kind, false, window, cx));
        let (request, response) = (editor(MessageEditorModel::REQUEST), editor(MessageEditorModel::RESPONSE));
        CrawlView {
            ctx: ctx.clone(),
            crawls: crawls.clone(),
            rows,
            table,
            shown: None,
            pair: cx.new(|cx| MessagePair::new(request, response, cx)),
            dividers: std::array::from_fn(|_| ui::divider(cx)),
            due: false,
            running: 0,
        }
    }

    /// Ask how to crawl from `starts`, one for each site, and do it.
    fn ask(&mut self, starts: Vec<Start>, window: &mut Window, cx: &mut Context<Self>) {
        let mut sites: Vec<Start> = Vec::new();
        for start in starts {
            if !sites.iter().any(|(service, _)| *service == start.0) {
                sites.push(start);
            }
        }
        if sites.len() > MOST {
            self.ctx.alert(TOOL, &format!("Only the first {MOST} of {} sites are crawled", sites.len()));
            sites.truncate(MOST);
        }
        // The request may have come from another window.
        window.activate_window();
        let me = cx.entity().downgrade();
        start::ask(self.ctx.settings(), sites, window, cx, move |starts, options, _, cx| me.update(cx, |v, cx| v.start(starts, options, cx)).unwrap_or_default());
    }

    /// Gives those that could not be started, and why.
    fn start(&mut self, starts: Vec<Start>, options: CrawlOptions, cx: &mut Context<Self>) -> Vec<(Start, String)> {
        let (mut wrong, mut last) = (Vec::new(), None);
        for start in starts {
            match self.crawls.start(start.0.clone(), &start.1, options.clone()) {
                Ok(crawl) => last = Some(crawl),
                Err(why) => wrong.push((start, why)),
            }
        }
        self.refresh(cx);
        if let Some(crawl) = last {
            start::keep(self.ctx.settings(), &options);
            // The user stays where the requests are, and finds it on show here.
            shell::badge_tool(TOOL, cx);
            let row = self.rows.borrow().iter().position(|c| c.id() == crawl.id());
            reselect(&self.table, row, cx);
        }
        wrong
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.due, true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            this.update(cx, |v, cx| {
                v.due = false;
                v.refresh(cx);
            })
            .ok();
        })
        .detach();
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        *self.rows.borrow_mut() = self.crawls.all();
        let running = self.rows.borrow().iter().filter(|c| !ended(c)).count();
        // Those that went with their project are no news.
        if running < std::mem::replace(&mut self.running, running) && !self.rows.borrow().is_empty() {
            shell::badge_tool(TOOL, cx);
        }
        if let Some(shown) = &mut self.shown {
            shown.refresh(cx);
        }
        self.table.update(cx, |_, cx| cx.notify());
        cx.notify();
    }

    /// Show the crawl that is selected.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let on = selected(&self.table, cx).and_then(|r| self.rows.borrow().get(r).cloned());
        if on.as_ref().map(|c| c.id()) == self.shown.as_ref().map(|s| s.crawl.id()) {
            return;
        }
        self.pair.update(cx, |pair, cx| pair.show(None, cx));
        self.shown = on.map(|crawl| self.show(crawl, window, cx));
        cx.notify();
    }

    fn show(&self, crawl: Arc<Crawl>, window: &mut Window, cx: &mut Context<Self>) -> Shown {
        let model = Arc::new(HistoryModel::new(None));
        let fetched = cx.new(|cx| HistoryTable::live(&self.ctx, &model, window, cx));
        cx.subscribe(&fetched, |v, _, e: &HistorySelected, cx| v.pair.update(cx, |pair, cx| pair.show(e.0.as_ref(), cx))).detach();
        let rest = Rc::new(RefCell::new(Vec::<(usize, Found)>::new()));
        let (count, cells) = (rest.clone(), rest.clone());
        let cell = move |r: usize, c: usize| {
            let rest = cells.borrow();
            let Some((_, found)) = rest.get(r) else { return Cell::Text(String::new()) };
            Cell::Text(match c {
                0 => written_out(&found.method),
                1 => written_out(&found.url),
                _ => match found.verdict {
                    Verdict::Seed | Verdict::Fetch if found.note.is_empty() => "Not requested".into(),
                    Verdict::Seed | Verdict::Fetch => written_out(&found.note),
                    other => other.name().into(),
                },
            })
        };
        let rest_table = Rows::new(&REST, &REST_WIDTHS, move || count.borrow().len(), cell).into_state(window, cx);
        let mut shown = Shown { crawl, model, fetched, rest, rest_table, on_rest: false, seen: 0, listed: HashSet::new() };
        shown.refresh(cx);
        shown
    }

    fn delete(&mut self, cx: &mut Context<Self>) {
        if let Some(shown) = self.shown.take() {
            self.crawls.remove(shown.crawl.id());
            self.pair.update(cx, |pair, cx| pair.show(None, cx));
            reselect(&self.table, None, cx);
            self.refresh(cx);
        }
    }

    fn bar(&self, cx: &mut Context<Self>) -> Div {
        let on = self.shown.as_ref().map(|s| s.crawl.clone());
        let (goes, paused) = (on.as_ref().is_some_and(|c| !ended(c)), on.as_ref().is_some_and(|c| c.state() == CrawlState::Paused));
        let act = |id: &'static str, text: &'static str, tip: &'static str, enabled: bool, act: fn(&Crawl)| {
            ui::button_tip(id, text, tip).disabled(!enabled).on_click(cx.listener(move |v, _, _, cx| {
                if let Some(shown) = &v.shown {
                    act(&shown.crawl);
                }
                v.refresh(cx);
            }))
        };
        let pause = if paused {
            act("crawl-resume", "Resume", "Go on with the selected crawl", goes, Crawl::resume)
        } else {
            act("crawl-pause", "Pause", "Send nothing more until it is resumed", goes, Crawl::pause)
        };
        let stop = act("crawl-stop", "Stop", "End the selected crawl", goes, Crawl::stop);
        let delete = ui::button_tip("crawl-delete", "Delete", "Take the selected crawl off the list. Its pages stay in the site map.").disabled(on.is_none());
        let delete = delete.on_click(cx.listener(|v, _, _, cx| v.delete(cx)));
        div().flex().flex_none().flex_wrap().items_center().gap(px(8.)).p(px(8.)).child(pause).child(stop).child(delete).child(div().flex_1()).child(self.new_button(cx))
    }

    fn new_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        ui::primary_button("crawl-new", "New crawl...", Some("Crawl a site from an address on")).on_click(cx.listener(|v, _, window, cx| v.ask(Vec::new(), window, cx)))
    }
}

impl Shown {
    /// Take in what changed since the last time.
    fn refresh(&mut self, cx: &mut App) {
        let (seen, changes) = self.crawl.changes(self.seen);
        self.seen = seen;
        let (fetched, others): (Vec<_>, Vec<_>) = changes.into_iter().partition(|(_, found)| found.entry.is_some());
        let chosen = selected(&self.rest_table, cx).and_then(|row| Some(self.rest.borrow().get(row)?.0));
        let mut rest = self.rest.borrow_mut();
        for (place, found) in &fetched {
            if let Some(entry) = found.entry.as_ref().filter(|_| self.listed.insert(*place)) {
                self.model.add(entry);
            }
        }
        if !fetched.is_empty() {
            rest.retain(|(place, _)| !self.listed.contains(place));
        }
        for (place, found) in others {
            match rest.binary_search_by_key(&place, |(place, _)| *place) {
                Ok(at) => rest[at].1 = found,
                Err(at) => rest.insert(at, (place, found)),
            }
        }
        let row = chosen.map(|chosen| rest.binary_search_by_key(&chosen, |(place, _)| *place).ok());
        drop(rest);
        self.rest_table.update(cx, |t, cx| {
            // Not `reselect`, which would scroll there.
            match row {
                Some(Some(row)) if t.selected_row() != Some(row) => t.set_selected_row(row, cx),
                Some(None) => t.clear_selection(cx),
                _ => {}
            }
            cx.notify();
        });
    }

    fn view(&self, pair: &Entity<MessagePair>, divider: &Entity<ResizableState>, cx: &mut Context<CrawlView>) -> Div {
        let p = palette();
        let labels = [format!("Fetched ({})", self.model.row_count()), format!("Not fetched ({})", self.rest.borrow().len())];
        let choose = ui::segmented(
            "crawl-found",
            &labels.each_ref().map(String::as_str),
            usize::from(self.on_rest),
            ui::val(cx, |v: &mut CrawlView, i: usize, _, cx| {
                if let Some(shown) = &mut v.shown {
                    shown.on_rest = i == 1;
                }
                cx.notify();
            }),
        );
        let page = if self.on_rest {
            div().size_full().px(px(8.)).pb(px(8.)).child(flat_table::wide(&self.rest_table, cx)).into_any_element()
        } else {
            ui::split(divider, Axis::Vertical, 0.45, self.fetched.clone(), pair.clone()).into_any_element()
        };
        let note = div().min_w_0().truncate().plain_font().text_color(p.muted).child(ui::text(self.crawl.note()));
        let top = div().flex().flex_none().items_center().gap(px(12.)).p(px(8.)).child(choose).child(note);
        div().size_full().flex().flex_col().bg(p.bg).child(top).child(div().flex_1().min_h_0().child(page))
    }
}

impl Render for CrawlView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette();
        let page = div().size_full().flex().flex_col().bg(p.bg);
        if self.rows.borrow().is_empty() {
            let new = self.new_button(cx).into_any_element();
            return page.child(empty_state::general(Some(glyphs::search(40., p.muted)), 20., "No crawls yet", NONE, 440., p.content, vec![new]));
        }
        let below = match &self.shown {
            Some(shown) => shown.view(&self.pair, &self.dividers[1], cx).into_any_element(),
            None => {
                let told = div().size_full().flex().items_center().justify_center().plain_font().text_color(p.muted);
                told.child(ui::text("Select a crawl to see what it found")).into_any_element()
            }
        };
        let list = div().size_full().border_t_1().border_color(p.border).bg(p.content).child(flat_table::wide(&self.table, cx));
        page.child(self.bar(cx)).child(div().flex_1().min_h_0().child(ui::split(&self.dividers[0], Axis::Vertical, 0.25, list, below)))
    }
}
