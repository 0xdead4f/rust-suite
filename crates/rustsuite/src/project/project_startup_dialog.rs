//! The window shown at launch, where the project is chosen.

use std::path::{Path, PathBuf};

use chrono::{Local, TimeZone as _};
use gpui_kit::base::{TestSupportExt as _, TestTextExt as _};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::table::{Column, DataTable, TableDelegate, TableEvent, TableState};
use gpui_kit::*;
use rustsuite_core::core::os;
use rustsuite_core::ui::{NumberSorter, RecentProjectsEntry, StateIO, absolute, file_name, user_home};
use rustsuite_ui::file_chooser::FileChooser;
use rustsuite_ui::glyphs::{Cap, Glyph, Join};
use rustsuite_ui::theme::check_icon::{self, check_icon};
use rustsuite_ui::theme::flat_button::FlatButton;
use rustsuite_ui::theme::{flat_table, palette};
use rustsuite_ui::ui::{self, DialogKind, UiFont as _};
use rustsuite_ui::windows;

use super::state_io::confirm;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Temporary,
    New,
    Open,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartupChoice {
    pub mode: Mode,
    /// As typed, `None` for a temporary project.
    pub file: Option<PathBuf>,
    pub project_name: String,
    pub trust_file: bool,
}

pub const LABEL_W: f32 = 56.;

pub const WELCOME: &str = "Welcome to RustSuite. Use the options below to create or open a project.";

const MODES: [(Mode, &str); 3] = [(Mode::Temporary, "Temporary project in memory"), (Mode::New, "New project on disk"), (Mode::Open, "Open existing project")];

const COLUMNS: [&str; 3] = ["Name", "File", "Last Accessed"];
const WIDTHS: [f32; 3] = [130., 330., 130.];
const TABLE_W: f32 = 590.;
const TABLE_H: f32 = 210.;
const MIN_COL_W: f32 = 15.;

type Done = Box<dyn FnOnce(Option<StartupChoice>, &mut App)>;

/// `done` is told the choice after the window has gone, or `None` when Cancel or the close box
/// ended it.
pub fn show(
    title: &str,
    recents: Vec<RecentProjectsEntry>,
    always_trust: bool,
    cx: &mut App,
    done: impl FnOnce(Option<StartupChoice>, &mut App) + 'static,
) -> Result<(AnyWindowHandle, Entity<ProjectStartupDialog>)> {
    let col0 = mode_column_width(cx);
    let size = natural_size(col0, cx);
    let title = SharedString::from(title.to_string());
    windows::open(title, size, None, cx, move |window, cx| {
        let view = cx.new(|cx| ProjectStartupDialog::new(recents, col0, Box::new(done), window, cx));
        view.update(cx, |v, cx| v.apply_defaults(always_trust, cx));
        let closing = view.downgrade();
        windows::on_close(window, cx, move |_, cx| {
            if let Ok(Some(done)) = closing.update(cx, |v, _| v.done.take()) {
                cx.defer(move |cx| done(None, cx));
            }
            true
        });
        view
    })
}

fn mode_column_width(cx: &App) -> f32 {
    let widest = MODES.iter().map(|(_, t)| ui::text_width(t, ui::font_size(), true, cx).ceil()).fold(0., f32::max);
    check_icon::size() + 4. + widest + 20.
}

/// The form's size at the interface font: a radio, a tick box and a button are a line and 3px above
/// and below, a field `tall(22)`.
fn natural_size(col0: f32, cx: &App) -> Size<Pixels> {
    let line = ui::font_height();
    let radio = line + 6.;
    let field = ui::tall(22.);
    let button = line + 6.;
    let wordmark = 4. + 52f32.max(wordmark_line()) + 10.;
    let header = 24f32.max(wordmark).max(line);
    let row = |fields: f32| 8. + radio.max(fields) + 8.;
    let separator = 8. + 2. + 8.;
    let new_fields = field + 6. + field;
    let open_fields = TABLE_H + 8. + field + 6. + radio;
    let body = 14. + header + 14. + row(0.) + separator + row(new_fields) + separator + row(open_fields) + 10.;
    let bar = 8. + button + 8. + 4.;
    let fields_w = (LABEL_W + 8. + TABLE_W).max(LABEL_W + 8. + 40. + 8. + ui::button("x", "Choose file...").natural_width(cx));
    let width = (20. + col0 + fields_w + 20.).max(900.);
    size(px(width.ceil()), px((body + bar).ceil()))
}

fn wordmark_line() -> f32 {
    (34f32 * 1.25).round()
}

/// What the radios' column, the table's indent, the padding and the box's outline leave of the
/// window.
fn table_width(window_w: f32, col0: f32) -> f32 {
    window_w - 20. - col0 - (LABEL_W + 8.) - 20. - 2.
}

/// None for a bare name.
fn parent_of(path: &Path) -> Option<&Path> {
    path.parent().filter(|p| !p.as_os_str().is_empty())
}

pub fn short_date(millis: i64) -> String {
    Local.timestamp_millis_opt(millis).single().map(|d| d.format("%-d/%-m/%Y").to_string()).unwrap_or_default()
}

#[derive(Clone)]
struct Recent {
    name: String,
    file: String,
    last_accessed: i64,
    date: String,
}

struct Recents {
    rows: Vec<Recent>,
    columns: Vec<Column>,
    sort: flat_table::SortState,
    selected: Option<usize>,
}

impl Recents {
    fn new(recents: Vec<RecentProjectsEntry>) -> Self {
        let rows = recents
            .into_iter()
            .map(|e| Recent { name: e.name, file: absolute(&e.file).to_string_lossy().into_owned(), last_accessed: e.last_accessed, date: short_date(e.last_accessed) })
            .collect();
        let columns = COLUMNS.iter().zip(WIDTHS).enumerate().map(|(i, (name, w))| flat_table::column(*name, name, i == 0).min_width(px(MIN_COL_W)).width(px(w))).collect();
        let mut r = Recents { rows, columns, sort: flat_table::SortState::descending(2), selected: None };
        r.sort_rows();
        r
    }

    fn fit(&mut self, width: f32) {
        let widths = flat_table::fit_widths(&WIDTHS.map(|w| (MIN_COL_W, w, flat_table::UNBOUNDED)), width);
        for (c, w) in self.columns.iter_mut().zip(widths) {
            c.width = px(w);
        }
    }

    /// Keeps the selected row selected; returns where it went.
    fn sort_rows(&mut self) -> Option<usize> {
        let picked = self.selected.and_then(|i| self.rows.get(i)).map(|r| r.file.clone());
        let Some(col) = self.sort.col else { return self.selected };
        let ascending = self.sort.ascending;
        self.rows.sort_by(|a, b| {
            let o = match col {
                0 => NumberSorter::natural(&a.name, &b.name),
                1 => NumberSorter::natural(&a.file, &b.file),
                _ => a.last_accessed.cmp(&b.last_accessed),
            };
            if ascending { o } else { o.reverse() }
        });
        self.selected = picked.and_then(|f| self.rows.iter().position(|r| r.file == f));
        self.selected
    }
}

impl flat_table::Selects for Recents {
    fn set_selected(&mut self, row: Option<usize>) {
        self.selected = row;
    }
}

impl TableDelegate for Recents {
    fn columns_count(&self, _: &App) -> usize {
        self.columns.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        self.columns[col_ix].clone()
    }

    fn render_th(&mut self, col_ix: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        let title = self.columns[col_ix].name.clone();
        flat_table::th(("recent-th", col_ix), title.clone(), self.sort.mark(col_ix))
            .on_click(cx.listener(move |t: &mut TableState<Self>, _: &ClickEvent, _, cx| {
                let d = t.delegate_mut();
                d.sort.toggle(col_ix);
                if let Some(ix) = d.sort_rows() {
                    t.set_selected_row(ix, cx);
                }
                cx.notify();
            }))
            .test_support()
            .test_text(title)
    }

    fn render_tr(&mut self, row_ix: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> Stateful<Div> {
        flat_table::tr(("recent", row_ix), row_ix, (self.selected == Some(row_ix)).then(ui::selection), cx)
    }

    fn render_td(&mut self, row_ix: usize, col_ix: usize, _: &mut Window, _: &mut Context<TableState<Self>>) -> impl IntoElement {
        let text = self.rows.get(row_ix).map(|r| match col_ix {
            0 => r.name.clone(),
            1 => r.file.clone(),
            _ => r.date.clone(),
        });
        div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().plain_font().text_color(palette().text).child(ui::text(text.unwrap_or_default()))
    }

    fn render_empty(&mut self, _: &mut Window, _: &mut Context<TableState<Self>>) -> impl IntoElement {
        div().size_full()
    }
}

pub struct ProjectStartupDialog {
    mode: Mode,
    hovered: Option<Mode>,
    new_name: Entity<InputState>,
    new_file: Entity<InputState>,
    open_file: Entity<InputState>,
    trust: bool,
    trust_editable: bool,
    recents: Entity<TableState<Recents>>,
    /// The width the table's columns were last laid out across.
    fitted: f32,
    col0: f32,
    done: Option<Done>,
}

impl ProjectStartupDialog {
    fn new(recents: Vec<RecentProjectsEntry>, col0: f32, done: Done, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let new_name = cx.new(|cx| ui::field_state("", window, cx));
        let new_file = cx.new(|cx| ui::field_state("", window, cx));
        let open_file = cx.new(|cx| ui::field_state("", window, cx));
        // The Name and the file name are one thing: edit either and the other follows, so a project
        // is never shown under a name its file does not carry.
        cx.subscribe_in(&new_name, window, |this: &mut Self, _, e: &InputEvent, window, cx| {
            if let InputEvent::Change = e {
                this.mode = Mode::New;
                this.default_file(window, cx);
                this.sync_file_to_name(window, cx);
                cx.notify();
            }
        })
        .detach();
        cx.subscribe_in(&new_file, window, |this: &mut Self, _, e: &InputEvent, window, cx| {
            if let InputEvent::Change = e {
                this.mode = Mode::New;
                this.sync_name_to_file(window, cx);
                cx.notify();
            }
        })
        .detach();
        cx.subscribe_in(&open_file, window, |this: &mut Self, _, e: &InputEvent, _, cx| {
            if let InputEvent::Change = e {
                this.mode = Mode::Open;
                cx.notify();
            }
        })
        .detach();
        let recents = cx.new(|cx| TableState::new(Recents::new(recents), window, cx));
        flat_table::follow_selection(&recents, cx);
        cx.subscribe_in(&recents, window, |this: &mut Self, table, e: &TableEvent, window, cx| {
            if let TableEvent::SelectRow(ix) = e {
                let file = table.read(cx).delegate().rows.get(*ix).map(|r| r.file.clone());
                if let Some(file) = file {
                    this.open_file.update(cx, |s, cx| s.set_value(file, window, cx));
                    this.select(Mode::Open, window, cx);
                }
            }
        })
        .detach();
        ProjectStartupDialog {
            mode: Mode::Temporary,
            hovered: None,
            new_name,
            new_file,
            open_file,
            trust: true,
            trust_editable: false,
            recents,
            fitted: 0.,
            col0,
            done: Some(done),
        }
    }

    /// Unless project files are always trusted, the trust box is the owner's to tick.
    pub fn apply_defaults(&mut self, always_trust: bool, cx: &mut Context<Self>) {
        self.trust_editable = !always_trust;
        self.trust = always_trust;
        cx.notify();
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    fn text(state: &Entity<InputState>, cx: &App) -> String {
        state.read(cx).value().to_string()
    }

    /// The Name already shows the extension, so it is only made safe for a file system.
    fn project_file_name(&self, cx: &App) -> String {
        let name = Self::text(&self.new_name, cx);
        let n = match name.trim() {
            "" => StateIO::default_project_file_name(),
            n => n.to_string(),
        };
        os::guard_file_name(&n.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') { c } else { '_' }).collect::<String>())
    }

    fn sync_file_to_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = Self::text(&self.new_file, cx);
        let path = text.trim();
        if path.is_empty() {
            return;
        }
        let Some(parent) = parent_of(Path::new(path)) else { return };
        let want = absolute(&parent.join(self.project_file_name(cx))).to_string_lossy().into_owned();
        if want == path {
            return;
        }
        self.new_file.update(cx, |s, cx| s.set_value(want, window, cx));
    }

    fn sync_name_to_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = Self::text(&self.new_file, cx);
        let path = text.trim();
        if path.is_empty() {
            return;
        }
        let want = file_name(Path::new(path));
        let name = Self::text(&self.new_name, cx);
        if want.is_empty() || want == name.trim() {
            return;
        }
        self.new_name.update(cx, |s, cx| s.set_value(want, window, cx));
    }

    fn set_name(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.new_name.update(cx, |s, cx| s.set_value(text, window, cx));
        self.sync_file_to_name(window, cx);
    }

    fn set_new_file(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.new_file.update(cx, |s, cx| s.set_value(text, window, cx));
        self.sync_name_to_file(window, cx);
    }

    /// "New project on disk" fills in a default name and a file in the home folder where they are
    /// empty.
    pub fn select(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        if mode == Mode::New {
            if Self::text(&self.new_name, cx).trim().is_empty() {
                self.set_name(StateIO::default_project_file_name(), window, cx);
            }
            self.default_file(window, cx);
        }
        cx.notify();
    }

    fn default_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if Self::text(&self.new_file, cx).trim().is_empty() {
            let file = absolute(&user_home().join(self.project_file_name(cx))).to_string_lossy().into_owned();
            self.set_new_file(file, window, cx);
        }
    }

    fn choose_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut fc = FileChooser::new();
        fc.set_dialog_title("Choose a file for the new project");
        fc.set_ask_to_replace(false); // next() asks, also for the name with .rsuite added
        let cur = Self::text(&self.new_file, cx).trim().to_string();
        let start = if cur.is_empty() { user_home().join(StateIO::default_project_file_name()) } else { PathBuf::from(cur) };
        if let Some(parent) = parent_of(&start).filter(|p| p.is_dir()) {
            fc.set_current_directory(Some(parent));
            fc.set_selected_file(Some(start.clone()));
        }
        let this = cx.weak_entity();
        fc.show_save_dialog(window, cx, move |f, window, cx| {
            let Some(mut f) = f else { return };
            let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if !name.contains('.') {
                f = f.with_file_name(format!("{name}.rsuite"));
            }
            let _ = this.update(cx, |v, cx| {
                v.select(Mode::New, window, cx);
                v.set_new_file(absolute(&f).to_string_lossy().into_owned(), window, cx);
            });
        });
    }

    fn choose_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        FileChooser::new().show_dialog(Some("Select"), window, cx, move |f, window, cx| {
            let Some(f) = f.map(|f| absolute(&f).to_string_lossy().into_owned()) else { return };
            let _ = this.update(cx, |v, cx| {
                v.open_file.update(cx, |s, cx| s.set_value(f, window, cx));
                v.select(Mode::Open, window, cx);
            });
        });
    }

    pub fn choice(&self, cx: &App) -> StartupChoice {
        let text = match self.mode {
            Mode::New => Self::text(&self.new_file, cx),
            Mode::Open => Self::text(&self.open_file, cx),
            Mode::Temporary => String::new(),
        };
        let file = Some(text.trim()).filter(|t| !t.is_empty()).map(PathBuf::from);
        let project_name = match file.as_deref().map(file_name) {
            Some(n) if !n.trim().is_empty() => n,
            _ => Self::text(&self.new_name, cx).trim().to_string(),
        };
        StartupChoice { mode: self.mode, file, project_name, trust_file: self.trust }
    }

    fn next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode == Mode::New && Self::text(&self.new_file, cx).trim().is_empty() {
            ui::message_dialog(window, cx, DialogKind::Warning, "New project", "Choose a file for the new project.");
            return;
        }
        if self.mode == Mode::Open && Self::text(&self.open_file, cx).trim().is_empty() {
            ui::message_dialog(window, cx, DialogKind::Warning, "Open project", "Choose a project file to open.");
            return;
        }
        let choice = self.choice(cx);
        if self.mode == Mode::New && choice.file.as_ref().is_some_and(|f| f.exists()) {
            let this = cx.weak_entity();
            confirm(window, cx, DialogKind::Question, "New project", StateIO::OVERWRITE_QUESTION, move |window, cx| {
                let _ = this.update(cx, |v, cx| v.finish(Some(choice), window, cx));
            });
            return;
        }
        self.finish(Some(choice), window, cx);
    }

    fn finish(&mut self, choice: Option<StartupChoice>, window: &mut Window, cx: &mut Context<Self>) {
        let done = self.done.take();
        window.remove_window();
        if let Some(done) = done {
            cx.defer(move |cx| done(choice, cx));
        }
    }

    fn radio(&self, mode: Mode, text: &'static str, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette();
        let id = match mode {
            Mode::Temporary => "startup-temporary",
            Mode::New => "startup-new",
            Mode::Open => "startup-open",
        };
        let radio = ui::tab_stop(div().id(id), true, false)
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .pt(px(3.))
            .pb(px(3.))
            .bold_font()
            .line_height(px(ui::font_height()))
            .text_color(p.text)
            .cursor_pointer()
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                this.hovered = if *hovered { Some(mode) } else { this.hovered.filter(|m| *m != mode) };
                cx.notify();
            }))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.select(mode, window, cx)))
            .child(check_icon(true, self.mode == mode, true, self.hovered == Some(mode)))
            .child(ui::text(text));
        ui::observed(radio, None, true, window, cx)
    }

    fn row(&self, radio: impl IntoElement, fields: Option<AnyElement>) -> Div {
        div()
            .flex()
            .items_start()
            .child(div().flex_none().w(px(self.col0)).pt(px(8.)).pb(px(8.)).pr(px(20.)).child(radio))
            .child(div().flex_1().min_w_0().pt(px(8.)).pb(px(8.)).children(fields))
    }
}

fn separator() -> Div {
    div().pt(px(8.)).pb(px(8.)).child(div().h(px(2.)).border_t_1().border_color(ui::grid()))
}

fn form_row(label: &'static str, field: impl IntoElement) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .child(div().flex_none().w(px(LABEL_W)).flex().justify_end().overflow_hidden().whitespace_nowrap().plain_font().child(ui::text(label)))
        .child(div().flex_1().min_w_0().child(field))
}

fn file_row(field: impl IntoElement, choose: FlatButton) -> Div {
    div().flex().items_center().gap(px(8.)).child(div().flex_1().min_w_0().child(field)).child(choose.h(px(ui::tall(22.))))
}

fn help_glyph(cx: &App) -> Div {
    let p = palette();
    let size = ui::font_size();
    let sw = ui::text_width("?", size, true, cx);
    let (ascent, _) = ui::font_metrics(size, true, cx);
    div()
        .relative()
        .flex_none()
        .size(px(24.))
        .child(Glyph::new("startup-help-ring", 24., 24., p.muted, |g| {
            g.stroke(1.4, Cap::Square, Join::Miter);
            g.ellipse(2., 2., 19., 19., false);
        }))
        .child(ui::text_at("?", (24. - sw) / 2., 2. + (19. + ascent) / 2. - 1., size, true, p.muted, cx))
}

fn wordmark() -> Div {
    let p = palette();
    let highlight = |color| HighlightStyle { color: Some(color), ..Default::default() };
    div().flex().flex_none().items_center().gap(px(10.)).pt(px(4.)).pb(px(10.)).child(
        div()
            .text_size(px(34.))
            .font_weight(FontWeight::BOLD)
            .line_height(px(wordmark_line()))
            .whitespace_nowrap()
            .child(StyledText::new("RustSuite").with_highlights([(0..4, highlight(p.text)), (4..9, highlight(p.accent))])),
    )
}

impl Render for ProjectStartupDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette();
        let table_w = table_width(window.viewport_size().width.as_f32(), self.col0);
        if table_w != self.fitted {
            self.fitted = table_w;
            self.recents.update(cx, |t, cx| {
                t.delegate_mut().fit(table_w);
                t.refresh(cx);
            });
        }
        let header = div()
            .flex()
            .items_start()
            .justify_between()
            .child(div().flex().flex_none().items_center().gap(px(8.)).pl(px(8.)).h(px(24.)).child(help_glyph(cx)).child(div().whitespace_nowrap().child(ui::text(WELCOME))))
            .child(wordmark());
        let new_fields = div().flex().flex_col().child(form_row("Name:", ui::field(&self.new_name).id("startup-name"))).child(div().h(px(6.))).child(form_row(
            "File:",
            file_row(
                ui::field(&self.new_file).id("startup-new-file"),
                ui::button("startup-choose-new", "Choose file...").on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.choose_new(window, cx))),
            ),
        ));
        let open = self.mode == Mode::Open;
        let open_fields = div()
            .flex()
            .flex_col()
            .child(
                div()
                    .pl(px(LABEL_W + 8.))
                    .h(px(TABLE_H))
                    .child(div().id("startup-recents").test_support().size_full().child(ui::table_box(flat_table::style(DataTable::new(&self.recents))))),
            )
            .child(div().h(px(8.)))
            .child(form_row(
                "File:",
                file_row(
                    ui::field(&self.open_file).id("startup-open-file"),
                    ui::button("startup-choose-open", "Choose file...").on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.choose_open(window, cx))),
                ),
            ))
            .child(
                // Under the field, not the label.
                div().flex().flex_col().items_start().pt(px(6.)).pl(px(LABEL_W + 8.)).child(div().id("startup-trust").test_support().child(
                    ui::check("startup-trust-box", "Trust this project file", self.trust).disabled(!(open && self.trust_editable)).on_change({
                        let this = cx.weak_entity();
                        move |on, _, cx| {
                            let _ = this.update(cx, |v, cx| {
                                v.trust = on;
                                cx.notify();
                            });
                        }
                    }),
                )),
            );
        let body = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .pt(px(14.))
            .pl(px(20.))
            .pb(px(10.))
            .pr(px(20.))
            .child(div().pb(px(14.)).child(header))
            .child(self.row(self.radio(Mode::Temporary, MODES[0].1, window, cx), None))
            .child(separator())
            .child(self.row(self.radio(Mode::New, MODES[1].1, window, cx), Some(new_fields.into_any_element())))
            .child(separator())
            .child(self.row(self.radio(Mode::Open, MODES[2].1, window, cx), Some(open_fields.into_any_element())));
        let mut buttons = ui::same_size(
            vec![
                ui::button("startup-cancel-button", "Cancel").on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.finish(None, window, cx))),
                ui::primary_button("startup-next-button", "Next", Some("open the project")).on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.next(window, cx))),
            ],
            cx,
        )
        .into_iter();
        let (cancel, next) = (buttons.next().expect("two buttons"), buttons.next().expect("two buttons"));
        let bar = div()
            .flex()
            .flex_none()
            .justify_end()
            .gap(px(6.))
            .pt(px(8.))
            .pb(px(8. + 4.))
            .pr(px(6. + 14.))
            .child(div().id("startup-cancel").test_support().child(cancel))
            .child(div().id("startup-next").test_support().child(next));
        div()
            .id("project-startup-dialog")
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(p.bg)
            .text_color(p.text)
            .plain_font()
            .line_height(px(ui::font_height()))
            .child(body)
            .child(bar)
    }
}
