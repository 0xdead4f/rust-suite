//! The active scans of the session: a table of what runs, and the dialog that starts one from the requests the user chose.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::table::TableState;
use gpui_kit::*;
use rustsuite_core::agent::mcp_client::written_out;
use rustsuite_core::core::{HttpMessage, HttpService, LogEntry, SuiteContext};
use rustsuite_core::scanner::active::{self, ActiveScan, ActiveScanOptions, ActiveScanState, ActiveScans};
use rustsuite_core::target;
use rustsuite_core::ui::MessageActions;
use rustsuite_ui::settings::rows_table::{Cell, Rows, reselect, selected};
use rustsuite_ui::theme::{flat_table, palette};
use rustsuite_ui::ui::{self, OptionDialog, UiFont as _};
use rustsuite_ui::{bridge, empty_state, glyphs, shell};

use crate::TOOL;

const NONE: &str = "Right-click one or more requests anywhere in the suite, or a host in the site map, and choose Active scan. The scanner sends crafted \
    requests to those targets and puts what it finds in the Issue tab. Run it only against sites you are allowed to test, as it sends attacks.";
const WARN: &str = "An active scan sends crafted requests that may change data on the target. Run it only where you are allowed to test.";
/// More targets than this would take all there is of threads and connections for a long time.
const MOST: usize = 2_000;
pub const PAUSE: Duration = Duration::from_millis(200);

const COLUMNS: [&str; 6] = ["Start", "State", "Requests", "Found", "Targets", "Started"];
const WIDTHS: [f32; 6] = [360., 90., 90., 70., 70., 150.];

pub struct ActiveScanView {
    ctx: Arc<SuiteContext>,
    scans: Arc<ActiveScans>,
    rows: Rc<RefCell<Vec<Arc<ActiveScan>>>>,
    table: Entity<TableState<Rows>>,
    /// Whether the changes are to be shown once [`PAUSE`] is over.
    due: bool,
    running: usize,
}

fn ended(scan: &ActiveScan) -> bool {
    scan.state() != ActiveScanState::Running
}

impl ActiveScanView {
    pub fn new(ctx: &Arc<SuiteContext>, scans: &Arc<ActiveScans>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let rows = Rc::new(RefCell::new(Vec::<Arc<ActiveScan>>::new()));
        let (count, cells) = (rows.clone(), rows.clone());
        let cell = move |r: usize, c: usize| {
            let rows = cells.borrow();
            let Some(scan) = rows.get(r) else { return Cell::Text(String::new()) };
            Cell::Text(match c {
                0 => written_out(scan.url()),
                1 => scan.state().name().into(),
                2 => format!("{} of {}", scan.progress().done, scan.progress().total),
                3 => scan.found_count().to_string(),
                4 => scan.target_count().to_string(),
                _ => target::stamp(scan.started()),
            })
        };
        let table = Rows::new(&COLUMNS, &WIDTHS, move || count.borrow().len(), cell).into_state(window, cx);

        let changed = bridge::connect(cx, |v: &mut Self, _: Vec<()>, cx| v.changed(cx));
        scans.listen(move || {
            changed.post(());
        });

        // One send of several requests arrives as one batch; the bridge gathers a burst of posts into the Vec.
        let got = bridge::connect_in(window, cx, move |v: &mut Self, targets: Vec<Arc<LogEntry>>, window, cx| v.ask(targets, window, cx));
        ctx.register_sink(
            MessageActions::ACTIVE_SCANNER,
            Arc::new(move |service: Option<&HttpService>, request: Option<&HttpMessage>, response: Option<&HttpMessage>, _: Option<&str>| {
                if let (Some(service), Some(request)) = (service, request) {
                    let entry = LogEntry::new(active::TOOL, service.clone(), request.copy());
                    if let Some(response) = response {
                        entry.set_response(response.copy());
                    }
                    got.post(Arc::new(entry));
                }
            }),
        );

        ActiveScanView { ctx: ctx.clone(), scans: scans.clone(), rows, table, due: false, running: 0 }
    }

    /// Ask whether to scan the gathered targets, then start.
    fn ask(&mut self, mut targets: Vec<Arc<LogEntry>>, window: &mut Window, cx: &mut Context<Self>) {
        if targets.is_empty() {
            return;
        }
        if targets.len() > MOST {
            self.ctx.alert(TOOL, &format!("Only the first {MOST} of {} requests are scanned", targets.len()));
            targets.truncate(MOST);
        }
        window.activate_window();
        let count = targets.len();
        let sites: Vec<String> = {
            let mut hosts: Vec<String> = targets.iter().map(|e| e.service().url()).collect();
            hosts.sort();
            hosts.dedup();
            hosts
        };
        let summary = format!("Scan {count} request{} on {}?", if count == 1 { "" } else { "s" }, sites.join(", "));
        let targets = RefCell::new(Some(targets));
        let me = cx.entity().downgrade();
        OptionDialog::new("Active scan").width(ui::em(460.)).buttons(&["Cancel", "Start scan"]).primary(1).show(
            window,
            cx,
            move |_, _| {
                let text = div().flex().flex_col().gap(px(8.)).child(div().bold_font().child(ui::text(summary.clone()))).child(div().child(ui::text(WARN)));
                div().id("active-scan-about").child(text).into_any_element()
            },
            move |answer, _, cx| {
                if let (Some(1), Some(targets)) = (answer, targets.take()) {
                    me.update(cx, |v, cx| v.start(targets, cx)).ok();
                }
            },
        );
    }

    fn start(&mut self, targets: Vec<Arc<LogEntry>>, cx: &mut Context<Self>) {
        match self.scans.start(targets, ActiveScanOptions::default()) {
            Ok(scan) => {
                shell::badge_tool(TOOL, cx);
                self.refresh(cx);
                let row = self.rows.borrow().iter().position(|s| s.id() == scan.id());
                reselect(&self.table, row, cx);
            }
            Err(why) => self.ctx.alert(TOOL, &why),
        }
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
        *self.rows.borrow_mut() = self.scans.all();
        let running = self.rows.borrow().iter().filter(|s| !ended(s)).count();
        if running < std::mem::replace(&mut self.running, running) && !self.rows.borrow().is_empty() {
            shell::badge_tool(TOOL, cx);
        }
        self.table.update(cx, |_, cx| cx.notify());
        cx.notify();
    }

    fn selected_scan(&self, cx: &App) -> Option<Arc<ActiveScan>> {
        selected(&self.table, cx).and_then(|r| self.rows.borrow().get(r).cloned())
    }

    fn bar(&self, cx: &mut Context<Self>) -> Div {
        let on = self.selected_scan(cx);
        let goes = on.as_ref().is_some_and(|s| !ended(s));
        let stop = ui::button_tip("ascan-stop", "Stop", "End the selected scan").disabled(!goes).on_click(cx.listener(|v, _, _, cx| {
            if let Some(scan) = v.selected_scan(cx) {
                scan.stop();
            }
            v.refresh(cx);
        }));
        let delete = ui::button_tip("ascan-delete", "Delete", "Take the selected scan off the list").disabled(on.is_none()).on_click(cx.listener(|v, _, _, cx| {
            if let Some(scan) = v.selected_scan(cx) {
                v.scans.remove(scan.id());
                reselect(&v.table, None, cx);
            }
            v.refresh(cx);
        }));
        let note = self.selected_scan(cx).map(|s| s.notes().join("  ")).unwrap_or_default();
        let p = palette();
        div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .p(px(8.))
            .child(stop)
            .child(delete)
            .child(div().min_w_0().truncate().plain_font().text_color(p.muted).child(ui::text(note)))
    }
}

impl Render for ActiveScanView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette();
        let page = div().size_full().flex().flex_col().bg(p.bg);
        if self.rows.borrow().is_empty() {
            return page.child(empty_state::general(Some(glyphs::search(40., p.muted)), 20., "No active scans yet", NONE, 460., p.content, vec![]));
        }
        let list = div().size_full().border_t_1().border_color(p.border).bg(p.content).child(flat_table::wide(&self.table, cx));
        page.child(self.bar(cx)).child(div().flex_1().min_h_0().child(list))
    }
}
