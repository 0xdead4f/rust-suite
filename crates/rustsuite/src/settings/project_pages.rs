//! Settings > Project: Scope, Resource pools, Automatic backup and Logging.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::input::InputState;
use gpui_kit::component::table::{DataTable, TableState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rustsuite_core::core::{DelayMode, ResourcePool, Settings, SuiteContext, TrafficLog, group_thousands};
use rustsuite_core::ui::{POOL_COLUMNS, absolute, number_value, pool_cells};
use rustsuite_ui::bridge;
use rustsuite_ui::file_chooser::FileChooser;
use rustsuite_ui::options_page::{self, Part};
use rustsuite_ui::scope_editor::ScopeEditor;
use rustsuite_ui::sections;
use rustsuite_ui::settings::settings_page::{self as sp, BoundCheck, Kind, SettingsPage, clear_prefix};
use rustsuite_ui::theme::flat_table::{self, TextRows};
use rustsuite_ui::ui::{self, Growth, OptionDialog};

use super::project_extras;

pub fn scope(ctx: &Arc<SuiteContext>, window: &mut Window, cx: &mut App) -> Entity<SettingsPage> {
    cx.new(|cx| {
        let s = ctx.settings().clone();
        let mut p = SettingsPage::new("settings-scope");
        let target = cx.new(|cx| ScopeEditor::new(ctx, ctx.scope(), window, cx));
        p.block(
            "Target scope",
            Kind::Project,
            Some(
                "Target scope is a key configuration setting. It controls which hosts and URLs the tools treat as in scope: the site map and the \
                 proxy history can both be limited to it.",
            ),
            None,
            vec![Part::element(target)],
        );
        let r = sp::radios(&s, "scope.outOfScope.mode", "suite", &["suite", "custom"], &["Use suite scope [defined above]", "Use custom scope"]);
        let drop = sp::check(&s, "scope.dropOutOfScope", false, "Drop all out-of-scope requests", cx);
        let custom = cx.new(|cx| ScopeEditor::with_key(ctx, ctx.drop_scope(), "scope.outOfScope.advanced", false, window, cx));
        let rs = s.clone();
        let (d1, r1, d2, r2) = (drop.clone(), r.clone(), drop.clone(), r.clone());
        p.block(
            "Out-of-scope request handling",
            Kind::Project,
            Some("Use these settings to prevent the tools from sending any requests to out-of-scope hosts, by dropping them at the proxy."),
            Some(Rc::new(move |_, _| {
                rs.set_bool("scope.dropOutOfScope", false);
                rs.set("scope.outOfScope.mode", "suite");
            })),
            vec![
                Part::toggle(drop),
                Part::Gap(4.0),
                Part::with(move |_, _| {
                    r1.set_enabled(d1.is_selected());
                    options_page::indent(ui::vbox([r1.radio(0).into_any_element(), sections::gap(3.0).into_any_element(), r1.radio(1).into_any_element()]), 12.0)
                }),
                Part::with(move |_, _| div().when(d2.is_selected() && r2.selected() == Some(1), |d| d.pt(px(10.)).pl(px(12.)).child(custom.clone()))),
            ],
        );
        project_extras::history(&mut p, ctx, window, cx);
        p
    })
}

fn pool_rows() -> Vec<Vec<String>> {
    ResourcePool::all().iter().map(|p| pool_cells(p).into()).collect()
}

pub struct PoolsTable {
    table: Entity<TableState<TextRows>>,
}

impl PoolsTable {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        // Without the chooser's "Selected" tick.
        let columns = POOL_COLUMNS[1..].iter().enumerate().map(|(i, c)| flat_table::column(*c, c, i == 0)).collect();
        let columns = flat_table::exact_widths(columns, &[160.0, 113.0, 84.0, 84.0, 95.0, 79.0]);
        let table = cx.new(|cx| TableState::new(TextRows { id: "pool-row", rows: pool_rows(), columns, selected: None }, window, cx));
        flat_table::follow_selection(&table, cx);
        let poster = bridge::connect(cx, |this: &mut PoolsTable, _: Vec<()>, cx| this.reload(cx));
        ResourcePool::add_listener(Arc::new(move || poster.post(())));
        PoolsTable { table }
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.table.update(cx, |t, cx| {
            let d = t.delegate_mut();
            d.rows = pool_rows();
            d.selected = None;
            t.clear_selection(cx);
            t.refresh(cx);
            cx.notify();
        });
    }

    fn selected(&self, cx: &App) -> Option<Arc<ResourcePool>> {
        let i = self.table.read(cx).delegate().selected?;
        ResourcePool::all().get(i).cloned()
    }
}

impl Render for PoolsTable {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let w = ui::sized_alike(79.0, &["New...", "Edit", "Delete"], true, cx);
        let button = |id: &'static str, text: &str| ui::button(id, text).w(px(w)).h(px(ui::tall(22.)));
        let buttons = ui::button_column(vec![
            button("pools-new", "New...").on_click(|_, window, cx| {
                pool_dialog(None, window, cx, |x, _| ResourcePool::add(x));
            }),
            button("pools-edit", "Edit").on_click(cx.listener(|this, _, window, cx| {
                if let Some(x) = this.selected(cx) {
                    pool_dialog(Some(x), window, cx, |_, _| ResourcePool::changed());
                }
            })),
            button("pools-delete", "Delete").on_click(cx.listener(|this, _, _, cx| {
                if let Some(x) = this.selected(cx) {
                    ResourcePool::remove(&x);
                }
            })),
        ]);
        let table = sections::with_arrow("pools-table", ui::table_box(flat_table::style(DataTable::new(&self.table))), 660.0, 150.0);
        div().flex().flex_none().items_start().gap(px(5.)).child(buttons).child(table)
    }
}

/// The number in `text` when it is within `[min, max]`, else `old`.
pub(crate) fn spun(text: &str, old: i32, min: i32, max: i32) -> i32 {
    number_value(&text.replace(',', "")).filter(|n| (min..=max).contains(n)).unwrap_or(old)
}

/// A new pool, or `editing`; `done` gets the pool once OK has stored the form in it.
fn pool_dialog(editing: Option<Arc<ResourcePool>>, window: &mut Window, cx: &mut App, done: impl Fn(Arc<ResourcePool>, &mut App) + 'static) {
    let new = editing.is_none();
    let x = editing.unwrap_or_else(|| Arc::new(ResourcePool::new("")));
    let field = |text: String, window: &mut Window, cx: &mut App| cx.new(|cx| ui::field_state(&text, window, cx));
    let name = field(x.name(), window, cx);
    let conc = field(group_thousands(x.concurrent() as i64), window, cx);
    let delay = field(group_thousands(x.delay_ms() as i64), window, cx);
    let inc_ms = field(group_thousands(x.increment_ms() as i64), window, cx);
    let other = field(x.throttle_other(), window, cx);
    let flag = |on: bool| Rc::new(Cell::new(on));
    let (limit, delay_on, throttle, t429, t503) = (flag(x.limit_concurrent()), flag(x.delay_on()), flag(x.throttle_on()), flag(x.throttle_429()), flag(x.throttle_503()));
    let mode = Rc::new(Cell::new(x.delay_mode()));
    let body = {
        let (name, conc, delay, inc_ms, other) = (name.clone(), conc.clone(), delay.clone(), inc_ms.clone(), other.clone());
        let (limit, delay_on, throttle, t429, t503, mode) = (limit.clone(), delay_on.clone(), throttle.clone(), t429.clone(), t503.clone(), mode.clone());
        move |_: &mut Window, cx: &mut App| {
            let check = |id: &'static str, text: &str, f: &Rc<Cell<bool>>| {
                let f2 = f.clone();
                ui::check(id, text, f.get())
                    .on_change(move |on, window, _| {
                        f2.set(on);
                        window.refresh();
                    })
                    .into_any_element()
            };
            let radio = |id: &'static str, text: &str, m: DelayMode| {
                let mode2 = mode.clone();
                ui::radio(id, text, mode.get() == m)
                    .on_change(move |_, window, _| {
                        mode2.set(m);
                        window.refresh();
                    })
                    .into_any_element()
            };
            let spinner = |f: &Entity<InputState>, cols: usize| ui::field(f).w(px(ui::columns_width(cols, cx))).into_any_element();
            let ms = || ui::text("ms").into_any_element();
            ui::vbox([
                ui::row([ui::label("Name:").into_any_element(), ui::field(&name).w(px(ui::columns_width(ui::FIELD_COLUMNS, cx))).into_any_element()]).into_any_element(),
                ui::row([check("pool-limit", "Maximum concurrent requests:", &limit), spinner(&conc, 3)]).into_any_element(),
                ui::row([check("pool-delay", "Delay between requests:", &delay_on), spinner(&delay, 6), ms()]).into_any_element(),
                options_page::indent(
                    ui::vbox([
                        radio("pool-fixed", "Fixed", DelayMode::Fixed),
                        radio("pool-random", "With random variations", DelayMode::Random),
                        ui::row([radio("pool-increment", "Increase delay in increments of:", DelayMode::Increment), spinner(&inc_ms, 6), ms()]).into_any_element(),
                    ]),
                    24.0,
                )
                .into_any_element(),
                check("pool-throttle", "Automatic throttling", &throttle),
                options_page::indent(
                    ui::row([
                        check("pool-429", "429", &t429),
                        check("pool-503", "503", &t503),
                        ui::label("Other:").into_any_element(),
                        ui::field(&other).w(px(ui::columns_width(ui::FIELD_COLUMNS, cx))).into_any_element(),
                    ]),
                    24.0,
                )
                .into_any_element(),
            ])
            .p(px(10.))
            .into_any_element()
        }
    };
    let title = if new { "New resource pool" } else { "Edit resource pool" };
    OptionDialog::new(title).buttons(&["OK", "Cancel"]).width(ui::em(560.0)).show(window, cx, body, move |answer, _, cx| {
        if answer != Some(0) {
            return;
        }
        let text = |f: &Entity<InputState>| f.read(cx).value().to_string();
        if new || x.name() != ResourcePool::DEFAULT_NAME {
            let n = text(&name).trim().to_string();
            x.set_name(if n.is_empty() { "Resource pool" } else { &n });
        }
        x.set_limit_concurrent(limit.get());
        x.set_concurrent(spun(&text(&conc), x.concurrent(), 1, 100));
        x.set_delay_on(delay_on.get());
        x.set_delay_ms(spun(&text(&delay), x.delay_ms(), 0, 60000));
        x.set_delay_mode(mode.get());
        x.set_increment_ms(spun(&text(&inc_ms), x.increment_ms(), 0, 60000));
        x.set_throttle_on(throttle.get());
        x.set_throttle_429(t429.get());
        x.set_throttle_503(t503.get());
        x.set_throttle_other(Some(text(&other).trim()));
        done(x.clone(), cx);
    });
}

pub fn resource_pools(window: &mut Window, cx: &mut App) -> Entity<SettingsPage> {
    cx.new(|cx| {
        let mut p = SettingsPage::new("settings-resource-pools");
        let pools = cx.new(|cx| PoolsTable::new(window, cx));
        p.block(
            "Resource pools",
            Kind::Project,
            Some(
                "A resource pool is a grouping of tasks that share a quota of network resources. Each resource pool can have its own throttling settings, \
                 controlling the number of concurrent requests that can be made, the rate at which those requests can be made, or both.",
            ),
            None,
            vec![Part::element(pools)],
        );
        p
    })
}

pub fn backup(ctx: &Arc<SuiteContext>, window: &mut Window, cx: &mut App) -> Entity<SettingsPage> {
    cx.new(|cx| {
        let s = ctx.settings().clone();
        let mut p = SettingsPage::new("settings-backup");
        let disk = ctx.project_file().is_some();
        let auto = sp::check(&s, "backup.auto", false, "Automatically back up the project every", cx);
        let mins = sp::number(&s, "backup.minutes", 30, 5, window, cx).sized(54.0);
        let in_scope = sp::check(&s, "backup.inScopeOnly", false, "Include in-scope items only", cx);
        let progress = sp::check(&s, "backup.progress", false, "Show progress dialog during backups", cx);
        let delete = sp::check(&s, "backup.deleteOnExit", false, "Delete backup file on clean shutdown of RustSuite", cx);
        for c in [&auto, &in_scope, &progress, &delete] {
            c.set_enabled(disk);
        }
        let rs = s.clone();
        let block = p.block(
            "Automatic backup [disk projects only]",
            Kind::User,
            Some(
                "Automatic project backup saves a copy of the RustSuite project file periodically in the background. Use these settings to configure \
                 automatic project backups in RustSuite.",
            ),
            Some(Rc::new(move |_, _| clear_prefix(&rs, "backup."))),
            vec![Part::with(move |_, cx| {
                let g = ui::font_growth() as f32;
                let tip = |id: &'static str, e: AnyElement| backup_tip(id, disk, e);
                let check = |c: &BoundCheck, id: &'static str| tip(id, div().h(px(20.)).flex().items_center().child(c.element()).into_any_element());
                let field = if disk { mins.element(cx) } else { ui::sized(ui::disabled_field(mins.state()), 54.0, Growth::Field, cx) };
                ui::vbox([
                    sp::line(
                        22.0,
                        vec![
                            tip("backup-auto-tip", div().pl(px(2.)).child(auto.element()).into_any_element()),
                            sp::strut(7.0),
                            tip("backup-minutes-tip", field.into_any_element()),
                            sp::strut(5.0),
                            sections::caption("minutes").into_any_element(),
                        ],
                    )
                    .into_any_element(),
                    sections::gap(5.0 + g).into_any_element(),
                    options_page::indent(check(&in_scope, "backup-scope-tip"), 19.0).into_any_element(),
                    sections::gap(5.0 + g).into_any_element(),
                    options_page::indent(check(&progress, "backup-progress-tip"), 19.0).into_any_element(),
                    sections::gap(5.0 + g).into_any_element(),
                    options_page::indent(check(&delete, "backup-delete-tip"), 19.0).into_any_element(),
                ])
            })],
        );
        p.set_extra_top(block, 4.0);
        p
    })
}

/// A backup control, with why it is greyed when the project is never written to disk.
fn backup_tip(id: &'static str, disk: bool, e: AnyElement) -> AnyElement {
    if disk {
        return e;
    }
    div()
        .id(id)
        .map(|d| ui::tooltip(d, "This is a temporary project, which is never written to disk. Open or create a disk project to enable backups."))
        .child(e)
        .into_any_element()
}

/// Ticking it asks which file to log to; backing out of the question leaves it unticked.
#[derive(Clone)]
struct LogBox {
    settings: Arc<Settings>,
    key: String,
    file_key: String,
    response: bool,
    on: Rc<Cell<bool>>,
}

impl LogBox {
    fn new(s: &Arc<Settings>, tool: &str, response: bool) -> Self {
        let key = TrafficLog::key(tool, response);
        let on = Rc::new(Cell::new(s.get(&key, "false") == "true"));
        LogBox { settings: s.clone(), key, file_key: TrafficLog::file_key(tool, response), response, on }
    }

    fn element(&self, width: Option<f32>, height: f32) -> AnyElement {
        let this = self.clone();
        let id = ElementId::Name(format!("{}-box", self.key).into());
        let check = ui::check(id.clone(), if self.response { "Responses" } else { "Requests" }, self.on.get()).on_change(move |on, window, cx| this.pressed(on, window, cx));
        let tip = self.on.get().then(|| format!("Logging to {}", self.settings.get(&self.file_key, "")));
        div().id((id, "tip")).flex_none().h(px(height)).flex().items_center().when_some(width, |d, w| d.w(px(w))).when_some(tip, ui::tooltip).child(check).into_any_element()
    }

    fn pressed(&self, on: bool, window: &mut Window, cx: &mut App) {
        self.on.set(on);
        window.refresh();
        if !on {
            self.settings.set(&self.key, "false");
            return;
        }
        let mut fc = FileChooser::new();
        fc.set_dialog_title("Select a log file");
        fc.set_ask_to_replace(false);
        let before = self.settings.get(&self.file_key, "");
        if !before.trim().is_empty() {
            fc.set_selected_file(Some(PathBuf::from(before)));
        }
        let this = self.clone();
        fc.show_save_dialog(window, cx, move |chosen, window, _| {
            match chosen {
                Some(f) => {
                    this.settings.set(&this.file_key, &absolute(&f).to_string_lossy());
                    this.settings.set(&this.key, "true");
                }
                None => this.on.set(false),
            }
            window.refresh();
        });
    }
}

pub fn logging(ctx: &Arc<SuiteContext>, window: &mut Window, cx: &mut App) -> Entity<SettingsPage> {
    cx.new(|cx| {
        let s = ctx.settings().clone();
        let mut p = SettingsPage::new("settings-logging");
        const NAMES: [&str; 4] = ["All tools:", "Proxy:", "Intruder:", "Repeater:"];
        let mut rows = Vec::new();
        for (i, tool) in TrafficLog::TOOLS.iter().enumerate() {
            let (req, resp) = (LogBox::new(&s, tool, false), LogBox::new(&s, tool, true));
            let name = NAMES[i];
            rows.push(Part::with(move |_, _| {
                // Measured at 13px: the name column is 82 wide, the first tick column 84, 87 and
                // 94.
                let g = ui::font_growth() as f32;
                let (name_w, req_w, row_h) = (82.0 + (2.5 * g).round(), 84.0 + 5.0 * g, ui::tall(18.0));
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .pt(px(1.))
                    .h(px(row_h + 2.0))
                    .child(sections::caption(name).w(px(name_w)).h(px(row_h)).flex().items_center())
                    .child(req.element(Some(req_w), row_h))
                    .child(resp.element(None, row_h))
            }));
            if i == 0 {
                rows.push(Part::Gap(0.0));
            }
        }
        let rs = s.clone();
        p.block(
            "Logging",
            Kind::Project,
            Some("Use these settings to control logging of HTTP requests and responses to log files."),
            Some(Rc::new(move |_, _| clear_prefix(&rs, "logging."))),
            rows,
        );
        project_extras::file(&mut p, ctx, window, cx);
        project_extras::memory(&mut p, ctx, window, cx);
        p
    })
}

#[cfg(test)]
mod tests {
    use super::spun;

    #[test]
    fn a_spinner_keeps_its_value_for_text_out_of_range_or_not_a_number() {
        assert_eq!(spun("1,500", 0, 0, 60000), 1500);
        assert_eq!(spun(" 42 ", 7, 1, 100), 42);
        assert_eq!(spun("101", 7, 1, 100), 7);
        assert_eq!(spun("ten", 7, 1, 100), 7);
    }
}
