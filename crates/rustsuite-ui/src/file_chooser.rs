//! The file picker window. Its rules (start folder, listing, sorting, the answer) are
//! `rustsuite_core::ui`'s `file_chooser`.

use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Instant;

use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::select::SelectEvent;
use gpui_kit::component::table::{Column, DataTable, TableDelegate, TableState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rustsuite_core::ui::{
    AcceptAction, ChooserConfig, ChooserEntry, DialogType, FileFilter, ListSelection, PlaceKind, PressCounter, TypeAhead, accept, column_title, empty_text, last_folder,
    list_folder, list_roots, make_folder, modified_text, place_label, places_of, read_all_lines, set_last_folder, size_of, steps, user_home,
};

use crate::glyphs::{self, Cap, Glyph, Join};
use crate::options_page::Build;
use crate::theme::{flat_table, palette};
use crate::ui::{self, ComboItem, ComboState, DialogKind, OptionDialog, UiFont as _};
use crate::{client_frame, windows};

/// Modal to the window it was opened from, as Java's APPLICATION_MODAL chooser was. macOS keeps a
/// window of its own.
const KIND: WindowKind = if cfg!(target_os = "macos") { WindowKind::Normal } else { WindowKind::Dialog };

/// Told the path chosen, `None` when cancelled.
type Done = Box<dyn FnOnce(Option<PathBuf>, &mut Window, &mut App)>;

#[derive(Clone, Default)]
pub struct FileChooser {
    config: ChooserConfig,
    accessory: Option<Build>,
}

impl Deref for FileChooser {
    type Target = ChooserConfig;
    fn deref(&self) -> &ChooserConfig {
        &self.config
    }
}

impl DerefMut for FileChooser {
    fn deref_mut(&mut self) -> &mut ChooserConfig {
        &mut self.config
    }
}

impl FileChooser {
    /// Opens where the last picker was left.
    pub fn new() -> Self {
        Self::default()
    }

    pub fn starting_in(start_in: &str) -> Self {
        FileChooser { config: ChooserConfig::starting_in(start_in), ..Self::default() }
    }

    pub fn starting_at(start_in: Option<&Path>) -> Self {
        FileChooser { config: ChooserConfig::starting_at(start_in), ..Self::default() }
    }

    /// Something hung beside the list, on the right.
    pub fn set_accessory(&mut self, accessory: Option<Build>) {
        self.accessory = accessory;
    }

    pub fn show_open_dialog(mut self, window: &mut Window, cx: &mut App, done: impl FnOnce(Option<PathBuf>, &mut Window, &mut App) + 'static) {
        self.set_dialog_type(DialogType::Open);
        self.show_dialog(None, window, cx, done);
    }

    pub fn show_save_dialog(mut self, window: &mut Window, cx: &mut App, done: impl FnOnce(Option<PathBuf>, &mut Window, &mut App) + 'static) {
        self.set_dialog_type(DialogType::Save);
        self.show_dialog(None, window, cx, done);
    }

    /// `done` runs in `window`, the picker's owner, once the picker closes.
    pub fn show_dialog(mut self, approve_text: Option<&str>, window: &mut Window, cx: &mut App, done: impl FnOnce(Option<PathBuf>, &mut Window, &mut App) + 'static) {
        if let Some(t) = approve_text {
            self.set_approve_button_text(t);
            self.set_dialog_type(DialogType::Custom);
        }
        let folder = self.start_folder(last_folder().as_deref());
        let owner = window.window_handle();
        let options = WindowOptions { window_min_size: Some(size(px(640.), px(400.))), kind: KIND, ..windows::options(self.title(), size(px(900.), px(580.)), Some(window), cx) };
        let done: Done = Box::new(done);
        let _ = windows::open_window(options, cx, move |window, cx| cx.new(|cx| ChooserWindow::new(self, folder, owner, done, window, cx)));
    }
}

/// Read off the UI thread; `then` runs in the view's window.
pub fn read_lines_then<V: 'static>(
    path: PathBuf,
    window: &Window,
    cx: &Context<V>,
    then: impl FnOnce(&mut V, Result<Vec<String>, String>, &mut Window, &mut Context<V>) + 'static,
) {
    cx.spawn_in(window, async move |this, cx| {
        let read = cx.background_executor().spawn(async move { read_all_lines(&path) }).await;
        let _ = this.update_in(cx, move |v, window, cx| then(v, read, window, cx));
    })
    .detach();
}

/// Milliseconds since the first call, for counting pairs of presses.
fn now_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

pub struct Listing {
    rows: Vec<ChooserEntry>,
    sort_column: usize,
    ascending: bool,
    selection: ListSelection,
    columns: Vec<Column>,
    view: WeakEntity<ChooserWindow>,
}

impl TableDelegate for Listing {
    fn columns_count(&self, _: &App) -> usize {
        self.columns.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        self.columns[col_ix].clone()
    }

    fn render_th(&mut self, col_ix: usize, _: &mut Window, _: &mut Context<TableState<Self>>) -> impl IntoElement {
        let view = self.view.clone();
        flat_table::th(("th", col_ix), column_title(col_ix, self.sort_column, self.ascending), None).on_click(move |_, _, cx| {
            let _ = view.update(cx, |v, cx| v.sort_by(col_ix, cx));
        })
    }

    fn render_tr(&mut self, row_ix: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> Stateful<Div> {
        let view = self.view.clone();
        let on = row_ix < self.rows.len() && self.selection.contains(row_ix);
        flat_table::tr(("file", row_ix), row_ix, on.then(ui::selection), cx).on_mouse_down(MouseButton::Left, move |_, window, cx| {
            cx.stop_propagation();
            let _ = view.update(cx, |v, cx| v.press_row(Some(row_ix), window, cx));
        })
    }

    fn render_td(&mut self, row_ix: usize, col_ix: usize, _: &mut Window, _: &mut Context<TableState<Self>>) -> impl IntoElement {
        let p = palette();
        let Some(f) = self.rows.get(row_ix) else { return div().into_any_element() };
        match col_ix {
            0 => div()
                .flex()
                .items_center()
                .gap(px(8.))
                .plain_font()
                .whitespace_nowrap()
                .text_color(p.text)
                .child(mark(if f.is_dir { Mark::Folder } else { Mark::File }))
                .child(crate::ui::text(f.name.clone()))
                .into_any_element(),
            1 => quiet(if f.is_dir { String::new() } else { size_of(f.len) }),
            _ => quiet(modified_text(f.modified)),
        }
    }
}

fn quiet(text: String) -> AnyElement {
    div().plain_font().whitespace_nowrap().text_color(palette().muted).child(crate::ui::text(text)).into_any_element()
}

#[derive(Clone, Copy, PartialEq)]
enum Mark {
    Folder,
    File,
    Home,
    Disk,
    Up,
    New,
}

fn mark(kind: Mark) -> Glyph {
    let p = palette();
    let folder = [(1.5, 4.0), (6.0, 4.0), (7.5, 5.8), (14.5, 5.8), (14.5, 13.0), (1.5, 13.0)];
    let pen = |g: &mut glyphs::Pen| {
        g.stroke(1.4, Cap::Round, Join::Round);
    };
    match kind {
        Mark::Folder => Glyph::new("chooser-folder", 16.0, 16.0, p.accent.opacity(200.0 / 255.0), |g| {
            pen(g);
            g.poly(&folder, true, true);
        }),
        Mark::New => Glyph::new("chooser-new-folder", 16.0, 16.0, p.icon, |g| {
            pen(g);
            g.poly(&folder, true, false).line(8.0, 8.0, 8.0, 11.0).line(6.0, 9.0, 10.0, 9.0);
        }),
        Mark::File => {
            let page = [(3.5, 1.5), (9.5, 1.5), (12.5, 4.5), (12.5, 14.5), (3.5, 14.5)];
            Glyph::new("chooser-file-sheet", 16.0, 16.0, p.content, |g| {
                pen(g);
                g.poly(&page, true, true);
            })
            .layer("chooser-file-line", p.muted, |g| {
                pen(g);
                g.poly(&page, true, false).line(9.0, 2.0, 9.0, 5.0).line(9.0, 5.0, 12.0, 5.0);
            })
        }
        Mark::Home => Glyph::new("chooser-home", 16.0, 16.0, p.icon, |g| {
            pen(g);
            g.poly(&[(2.0, 8.0), (8.0, 2.5), (14.0, 8.0)], false, false).poly(&[(4.0, 7.5), (4.0, 13.5), (12.0, 13.5), (12.0, 7.5)], false, false);
        }),
        Mark::Disk => Glyph::new("chooser-disk", 16.0, 16.0, p.icon, |g| {
            pen(g);
            g.round_rect(2.0, 4.0, 12.0, 8.0, 3.0, false).ellipse(10.0, 7.0, 2.0, 2.0, true);
        }),
        Mark::Up => Glyph::new("chooser-up", 16.0, 16.0, p.icon, |g| {
            pen(g);
            g.line(8.0, 13.0, 8.0, 3.0).line(4.0, 7.0, 8.0, 3.0).line(12.0, 7.0, 8.0, 3.0);
        }),
    }
}

pub struct ChooserWindow {
    chooser: FileChooser,
    folder: PathBuf,
    show_hidden: bool,
    unreadable: bool,
    generation: u64,
    /// The empty card says nothing until the listing comes.
    pending: bool,
    table: Entity<TableState<Listing>>,
    table_focus: FocusHandle,
    presses: PressCounter,
    typed: TypeAhead,
    name_field: Entity<InputState>,
    narrow: Entity<InputState>,
    filters: Vec<FileFilter>,
    types: Entity<ComboState>,
    places: Vec<PathBuf>,
    place: Option<usize>,
    crumbs: ScrollHandle,
    owner: AnyWindowHandle,
    done: Option<Done>,
}

impl ChooserWindow {
    fn new(chooser: FileChooser, folder: PathBuf, owner: AnyWindowHandle, done: Done, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let this = cx.entity().downgrade();
        let save = chooser.is_save();
        let suggested = chooser.selected_file().and_then(|f| f.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let name_field = cx.new(|cx| ui::field_state(&suggested, window, cx));
        cx.subscribe_in(&name_field, window, |this, _, e: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = e {
                this.accept(window, cx);
            }
        })
        .detach();
        let narrow = cx.new(|cx| InputState::new(window, cx).placeholder("Filter"));
        cx.subscribe(&narrow, |this, _, e: &InputEvent, cx| {
            if let InputEvent::Change = e {
                this.relist(None, cx);
            }
        })
        .detach();
        let (filters, at) = chooser.listed_filters();
        let types = cx.new(|cx| ui::combo_state(filters.iter().map(|f| f.description()), at, window, cx));
        cx.subscribe(&types, |this, types, _: &SelectEvent<Vec<ComboItem>>, cx| {
            if let Some(i) = types.read(cx).selected_index(cx).map(|ix| ix.row)
                && let Some(f) = this.filters.get(i).cloned()
            {
                this.chooser.set_file_filter(Some(f));
                this.relist(None, cx);
            }
        })
        .detach();
        let columns = vec![
            flat_table::column("name", "Name", true).width(px(430.)).paddings(Edges { top: px(0.), right: px(6.), bottom: px(0.), left: px(8.) }),
            flat_table::column("size", "Size", false).width(px(90.)).paddings(Edges { top: px(0.), right: px(6.), bottom: px(0.), left: px(6.) }),
            flat_table::column("modified", "Modified", false).width(px(150.)).paddings(Edges { top: px(0.), right: px(6.), bottom: px(0.), left: px(6.) }),
        ];
        let listing = Listing { rows: Vec::new(), sort_column: 0, ascending: true, selection: ListSelection::default(), columns, view: this.clone() };
        let table = cx.new(|cx| TableState::new(listing, window, cx).row_selectable(false));
        let table_focus = cx.focus_handle();
        let places = places_of(&user_home(), last_folder().as_deref(), &list_roots());
        client_frame::on_close(window, cx, move |window, cx| {
            let _ = this.update(cx, |v, cx| v.finish(None, false, window, cx));
            true
        });
        let mut w = ChooserWindow {
            chooser,
            folder: folder.clone(),
            show_hidden: false,
            unreadable: false,
            generation: 0,
            pending: true,
            table,
            table_focus,
            presses: PressCounter::default(),
            typed: TypeAhead::default(),
            name_field,
            narrow,
            filters,
            types,
            places,
            place: None,
            crumbs: ScrollHandle::new(),
            owner,
            done: Some(done),
        };
        w.show(folder, window, cx);
        if save {
            w.name_field.update(cx, |s, cx| s.focus(window, cx));
        } else {
            w.table_focus.focus(window, cx);
        }
        w
    }

    fn show(&mut self, dir: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if !dir.is_dir() {
            let title = self.chooser.title();
            ui::message_dialog(window, cx, DialogKind::Warning, title, format!("That folder could not be opened:\n{}", dir.display()));
            return;
        }
        self.folder = std::path::absolute(&dir).unwrap_or(dir);
        self.typed = TypeAhead::default();
        if !self.narrow.read(cx).value().is_empty() {
            self.narrow.update(cx, |s, cx| s.set_value("", window, cx));
        }
        // Keep the end of the path, the folder being shown, in view.
        let n = steps(&self.folder).len();
        self.crumbs.scroll_to_item((2 * n).saturating_sub(2));
        self.relist(None, cx);
        self.place = self.places.iter().position(|p| *p == self.folder);
        cx.notify();
    }

    /// Read the folder again off the UI thread, then select `select` when it is listed.
    fn relist(&mut self, select: Option<PathBuf>, cx: &mut Context<Self>) {
        self.generation += 1;
        self.pending = true;
        let generation = self.generation;
        let folder = self.folder.clone();
        let (show_hidden, folders_only) = (self.show_hidden, self.chooser.folders_only());
        let filter = self.chooser.file_filter().cloned();
        let want = self.narrow.read(cx).value().trim().to_lowercase();
        let (column, ascending) = {
            let d = self.table.read(cx).delegate();
            (d.sort_column, d.ascending)
        };
        cx.spawn(async move |this, cx| {
            let listed = cx.background_executor().spawn(async move { list_folder(&folder, show_hidden, folders_only, filter.as_ref(), &want, column, ascending) }).await;
            let _ = this.update(cx, |v, cx| v.listed(generation, listed, select, cx));
        })
        .detach();
    }

    fn listed(&mut self, generation: u64, listed: Option<Vec<ChooserEntry>>, select: Option<PathBuf>, cx: &mut Context<Self>) {
        if generation != self.generation {
            return;
        }
        self.pending = false;
        self.unreadable = listed.is_none();
        let rows = listed.unwrap_or_default();
        let at = select.and_then(|s| rows.iter().position(|r| r.path == s));
        self.table.update(cx, |t, cx| {
            let d = t.delegate_mut();
            d.rows = rows;
            d.selection.clear();
            if let Some(i) = at {
                d.selection.select(i);
            }
            t.refresh(cx);
            if let Some(i) = at {
                t.scroll_to_row(i, cx);
            }
            cx.notify();
        });
        cx.notify();
    }

    fn sort_by(&mut self, column: usize, cx: &mut Context<Self>) {
        self.table.update(cx, |t, _| {
            let d = t.delegate_mut();
            if d.sort_column == column {
                d.ascending = !d.ascending;
            } else {
                d.sort_column = column;
                d.ascending = true;
            }
        });
        self.relist(None, cx);
    }

    /// Two presses on the same row within the double-click time open it. They are counted here
    /// since no click is sent when the pointer moves between press and release.
    fn press_row(&mut self, row: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        self.table_focus.focus(window, cx);
        self.typed = TypeAhead::default();
        let count = self.table.read(cx).delegate().rows.len();
        let row = row.filter(|&r| r < count);
        let second = self.presses.press(row, now_ms());
        self.table.update(cx, |t, cx| {
            let s = &mut t.delegate_mut().selection;
            match row {
                Some(r) => s.select(r),
                None => s.clear(),
            }
            cx.notify();
        });
        self.selection_changed(window, cx);
        if second {
            let this = cx.entity().downgrade();
            window.defer(cx, move |window, cx| {
                let _ = this.update(cx, |v, cx| v.open_row(window, cx));
            });
        }
    }

    fn selection_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let d = self.table.read(cx).delegate();
        let Some(f) = d.selection.first().and_then(|i| d.rows.get(i)).cloned() else { return };
        if !f.is_dir || self.chooser.folders_only() {
            self.name_field.update(cx, |s, cx| s.set_value(f.name.clone(), window, cx));
        }
    }

    fn select(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.table.update(cx, |t, cx| {
            t.delegate_mut().selection.select(row);
            t.scroll_to_row(row, cx);
            cx.notify();
        });
        self.selection_changed(window, cx);
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let (rows, lead) = {
            let d = self.table.read(cx).delegate();
            (d.rows.clone(), d.selection.lead())
        };
        match e.keystroke.key.as_str() {
            "enter" => self.open_row(window, cx),
            "backspace" => {
                if let Some(p) = self.folder.parent().map(Path::to_path_buf) {
                    self.show(p, window, cx);
                }
            }
            "up" if !rows.is_empty() => self.select(lead.map_or(0, |l| l.saturating_sub(1)), window, cx),
            "down" if !rows.is_empty() => self.select(lead.map_or(0, |l| (l + 1).min(rows.len() - 1)), window, cx),
            _ => {
                if e.keystroke.modifiers.secondary(cx) || e.keystroke.modifiers.control {
                    return;
                }
                let names: Vec<&str> = rows.iter().map(|r| r.name.as_str()).collect();
                if let Some(c) = e.keystroke.key_char.as_deref()
                    && !c.contains(char::is_control)
                    && let Some(i) = self.typed.next(c, Instant::now(), lead, &names)
                {
                    self.select(i, window, cx);
                }
                return;
            }
        }
        cx.stop_propagation();
    }

    fn open_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let f = {
            let d = self.table.read(cx).delegate();
            d.selection.first().and_then(|i| d.rows.get(i)).cloned()
        };
        match f {
            Some(f) if f.is_dir => self.show(f.path, window, cx),
            Some(_) => self.accept(window, cx),
            None => {}
        }
    }

    fn new_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.entity().downgrade();
        ui::input_dialog(window, cx, "New folder", "Name of the new folder:", move |name, window, cx| {
            if name.trim().is_empty() {
                return;
            }
            let _ = this.update(cx, |v, cx| match make_folder(&v.folder, &name) {
                None => ui::message_dialog(window, cx, DialogKind::Warning, "New folder", "The folder could not be made here."),
                Some(made) => v.relist(Some(made), cx),
            });
        });
    }

    fn accept(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (rows, picked) = {
            let d = self.table.read(cx).delegate();
            (d.rows.clone(), d.selection.rows())
        };
        let typed = self.name_field.read(cx).value().to_string();
        match accept(&self.chooser, &rows, &picked, &typed, &self.folder, &user_home()) {
            AcceptAction::Answer(f) => self.answer(f, window, cx),
            AcceptAction::Replace(f) => {
                let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let this = cx.entity().downgrade();
                OptionDialog::new(self.chooser.title()).kind(DialogKind::Warning).buttons(&["Cancel", "Replace"]).show(
                    window,
                    cx,
                    move |_, _| div().child(ui::text(format!("{name} already exists. Replace it?"))).into_any_element(),
                    move |answer, window, cx| {
                        if answer == Some(1) {
                            let _ = this.update(cx, |v, cx| v.answer(f.clone(), window, cx));
                        }
                    },
                );
            }
            AcceptAction::Show(d) => self.show(d, window, cx),
            AcceptAction::ClearAndShow(d) => {
                self.name_field.update(cx, |s, cx| s.set_value("", window, cx));
                self.show(d, window, cx);
            }
            AcceptAction::Warn(msg) => {
                let title = self.chooser.title();
                ui::message_dialog(window, cx, DialogKind::Warning, title, msg);
            }
            AcceptAction::Nothing => {}
        }
    }

    fn answer(&mut self, f: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(d) = self.chooser.set_selected_file(Some(f.clone())) {
            self.folder = d;
        }
        self.finish(Some(f), true, window, cx);
    }

    /// An approved picker leaves its folder for the next one.
    fn finish(&mut self, chosen: Option<PathBuf>, close: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(done) = self.done.take() else { return };
        if chosen.is_some() {
            set_last_folder(Some(self.folder.clone()));
        }
        let owner = self.owner;
        if close {
            window.remove_window();
        }
        cx.defer(move |cx| {
            let _ = owner.update(cx, |_, window, cx| done(chosen, window, cx));
        });
    }

    fn top(&self, cx: &mut Context<Self>) -> Div {
        let p = palette();
        let tool = |id: &'static str, kind: Mark, tip: &str| ui::button_tip(id, "", tip).icon(mark(kind)).w(px(32.)).h(px(28.));
        let up = tool("chooser-up", Mark::Up, "Up one folder").on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            if let Some(p) = this.folder.parent().map(Path::to_path_buf) {
                this.show(p, window, cx);
            }
        }));
        let home = tool("chooser-home", Mark::Home, "Home folder").on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.show(user_home(), window, cx)));
        let make = tool("chooser-new", Mark::New, "New folder").on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.new_folder(window, cx)));
        let brand = div().flex().flex_none().items_center().gap(px(7.)).w(px(158.)).h(px(28.)).child(
            div()
                .flex()
                .whitespace_nowrap()
                .text_size(px(ui::font_size() + 3.0))
                .font_weight(FontWeight::BOLD)
                .child(div().text_color(p.text).child("Rust"))
                .child(div().text_color(p.accent).child("Suite")),
        );
        let tools = div().flex().flex_none().items_center().pl(px(4.)).gap(px(4.)).pr(px(4.)).child(up).child(home).child(make);
        let trail = steps(&self.folder);
        let n = trail.len();
        let mut crumbs = div().id("crumbs").flex().items_center().overflow_x_scroll().track_scroll(&self.crumbs).flex_1().min_w_0();
        for (i, (path, text)) in trail.into_iter().enumerate() {
            let last = i + 1 == n;
            let tip = path.display().to_string();
            crumbs = crumbs.child(
                ui::button_stop(div().id(("crumb", i)), true, true)
                    .flex_none()
                    .pt(px(4.))
                    .pb(px(4.))
                    .pl(px(6.))
                    .pr(px(6.))
                    .cursor_pointer()
                    .whitespace_nowrap()
                    .map(|d| if last { d.bold_font().text_color(p.text) } else { d.plain_font().text_color(p.muted) })
                    .map(|d| ui::tooltip(d, tip))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.show(path.clone(), window, cx)))
                    .child(crate::ui::text(text)),
            );
            if !last {
                crumbs = crumbs.child(div().flex_none().child(glyphs::chevron(10.0, p.muted, 0, 0.0)));
            }
        }
        let filter = div().flex().flex_none().items_center().gap(px(6.)).pl(px(6.)).pr(px(6.)).child(glyphs::search(14.0, p.muted)).child(
            div().id("chooser-filter").w(px(ui::columns_width(14, cx))).map(|d| ui::tooltip(d, "Show only the names that contain this text")).child(ui::field(&self.narrow)),
        );
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .pt(px(10.))
            .pl(px(12.))
            .pb(px(10.))
            .pr(px(12.))
            .child(div().flex().flex_none().items_center().child(brand).child(tools))
            .child(crumbs)
            .child(filter)
    }

    fn middle(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = palette();
        let home = user_home();
        let places = self.places.iter().enumerate().map(|(i, place)| {
            let (text, kind) = place_label(place, &home);
            let on = self.place == Some(i);
            let target = place.clone();
            ui::button_stop(div().id(("place", i)), true, true)
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .h(px(30.))
                .pl(px(12.))
                .pr(px(8.))
                .bg(if on { p.accent_light } else { p.surface })
                .plain_font()
                .whitespace_nowrap()
                .text_color(p.text)
                .map(|d| ui::tooltip(d, place.display().to_string()))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    if this.place != Some(i) {
                        this.place = Some(i);
                        if target != this.folder {
                            this.show(target.clone(), window, cx);
                        }
                    }
                }))
                .child(mark(match kind {
                    PlaceKind::Home => Mark::Home,
                    PlaceKind::Disk => Mark::Disk,
                    PlaceKind::Folder => Mark::Folder,
                }))
                .child(crate::ui::text(text))
        });
        let place_list = div()
            .flex_none()
            .w(px(170.))
            .h_full()
            .bg(p.surface)
            .border_t_1()
            .border_b_1()
            .border_r_1()
            .border_color(p.border)
            .child(ui::scroll_column("chooser-places", div().flex().flex_col().children(places)));
        let empty = self.table.read(cx).delegate().rows.is_empty();
        let centre = if empty {
            let text = if self.pending { String::new() } else { empty_text(self.unreadable, &self.narrow.read(cx).value(), self.chooser.folders_only()) };
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(p.content)
                .border_t_1()
                .border_b_1()
                .border_color(p.border)
                .plain_font()
                .text_color(p.muted)
                .child(crate::ui::text(text))
                .into_any_element()
        } else {
            div()
                .id("chooser-files")
                .flex_1()
                .min_w_0()
                .h_full()
                .bg(p.content)
                .border_t_1()
                .border_b_1()
                .border_color(p.border)
                .track_focus(&self.table_focus)
                .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| this.key(e, window, cx)))
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, window, cx| this.press_row(None, window, cx)))
                .child(flat_table::style(DataTable::new(&self.table)).with_size(gpui_kit::component::Size::Size(px(flat_table::row_height().max(26.)))))
                .into_any_element()
        };
        div().flex().flex_1().min_h_0().child(place_list).child(centre).when_some(self.chooser.accessory.clone(), |d, acc| {
            d.child(div().flex_none().border_t_1().border_b_1().border_l_1().border_color(p.border).p(px(10.)).child(acc(window, cx)))
        })
    }

    fn bottom(&self, cx: &mut Context<Self>) -> Div {
        let p = palette();
        let folders_only = self.chooser.folders_only();
        let word = self.chooser.approve_word();
        let tw = ui::text_width(&word, ui::font_size(), true, cx);
        let natural = 96f32.max(tw + 36.0);
        let width = ui::sized_alike(96f32.max(natural + 8.0), &["Cancel", &word], true, cx);
        let cancel =
            ui::button("chooser-cancel", "Cancel").w(px(width)).h(px(ui::tall(22.))).on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.finish(None, true, window, cx)));
        let approve = ui::button_stop(div().id("chooser-approve"), true, false)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .w(px(width))
            .h(px(ui::tall(22.)))
            .rounded(px(3.))
            .bg(p.accent)
            .hover(|d| d.bg(p.accent_dark))
            .active(|d| d.bg(p.accent_dark))
            .cursor_pointer()
            .bold_font()
            .text_color(white())
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.accept(window, cx)))
            .child(crate::ui::text(word));
        let name_row = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(ui::label(if folders_only { "Folder:" } else { "File name:" }).flex_none())
            .child(div().flex_1().min_w_0().child(ui::field(&self.name_field)))
            .when(self.filters.len() > 1 && !folders_only, |d| d.child(div().flex_none().w(px(220.)).child(ui::combo(&self.types))));
        let hidden = ui::check("chooser-hidden", "Show hidden files", self.show_hidden).on_change({
            let this = cx.entity().downgrade();
            move |on, _, cx| {
                let _ = this.update(cx, |v, cx| {
                    v.show_hidden = on;
                    v.relist(None, cx);
                });
            }
        });
        let last_row = div().flex().items_center().justify_between().child(hidden).child(div().flex().items_center().gap(px(8.)).pr(px(8.)).child(cancel).child(approve));
        div().flex().flex_col().p(px(12.)).child(name_row).child(div().h(px(12.))).child(last_row)
    }
}

impl Render for ChooserWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette();
        let top = self.top(cx);
        let middle = self.middle(window, cx);
        let bottom = self.bottom(cx);
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(p.bg)
            .text_color(p.text)
            .plain_font()
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                if e.keystroke.key == "escape" {
                    this.finish(None, true, window, cx);
                } else if e.keystroke.key == "enter" && !this.table_focus.is_focused(window) && !this.name_field.read(cx).focus_handle(cx).is_focused(window) {
                    this.accept(window, cx);
                }
            }))
            .child(top)
            .child(middle)
            .child(bottom)
    }
}
