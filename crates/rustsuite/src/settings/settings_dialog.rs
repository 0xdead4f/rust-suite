//! The Settings window: the tree of pages on the left, the chosen page on the right. Pages are
//! built the first time they are shown and kept while the window is open.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::base::{h_resizable, resizable_panel};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::menu::DropdownMenu as _;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rustsuite_core::core::{Debug, SuiteContext};
use rustsuite_core::ui::{Kind, SettingsDialog as Logic, SettingsDialogPage};
use rustsuite_ui::file_chooser::FileChooser;
use rustsuite_ui::glyphs::{Cap, Glyph, IconButton, Join};
use rustsuite_ui::row_tree::{RowTree, SelectionChanged, TreeNode};
use rustsuite_ui::settings::settings_page::SettingsPage;
use rustsuite_ui::settings_dialog::{self as registry, SettingsWindow};
use rustsuite_ui::theme::palette;
use rustsuite_ui::ui::{self, DialogKind, UiFont as _};
use rustsuite_ui::{shell, windows};

use super::{hotkeys_page, interface_pages, network_pages, project_pages, suite_pages, tool_pages};

pub struct Built {
    pub path: String,
    pub view: AnyView,
    /// `None` for a pane that is not a settings page: there is nothing to restore or classify.
    pub page: Option<Entity<SettingsPage>>,
}

/// The pages of one window in the order built, shared with the menus that restore them.
pub type BuiltList = Rc<RefCell<Vec<Built>>>;

pub struct SettingsDialog {
    ctx: Arc<SuiteContext>,
    focus: FocusHandle,
    search: Entity<InputState>,
    /// The pill on: `None` for All.
    want: Option<Kind>,
    tree: Entity<RowTree>,
    shown: Option<String>,
    built: BuiltList,
    left_scroll: ScrollHandle,
    _subscriptions: Vec<Subscription>,
}

fn tree_left() -> f32 {
    25.0 - (1.5 * ui::font_growth() as f32).round()
}

fn left_width() -> f32 {
    Logic::left_width(ui::font_growth()) as f32
}

impl SettingsDialog {
    /// `category` is a legacy category or a page path; `None` is Tools > Proxy. `built` receives
    /// the pages as they are built.
    pub fn new(ctx: &Arc<SuiteContext>, built: BuiltList, category: Option<&str>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let p = palette();
        let g = ui::font_growth() as f32;
        let search = cx.new(|cx| ui::search_state(window, cx));
        let tree = cx.new(|cx| {
            RowTree::new(cx)
                .row_height(ui::tall(26.0))
                .insets(11.0, tree_left(), 11.0, 0.0)
                .indents(1.0, 11.0 + (1.5 * g).round())
                .band(11.0, 10.0)
                .background(p.content)
                .single_selection()
        });
        let subscriptions = vec![
            cx.subscribe_in(&search, window, |this, _, e: &InputEvent, _, cx| {
                if let InputEvent::Change = e {
                    this.rebuild(cx);
                }
            }),
            cx.subscribe_in(&tree, window, |this, _, _: &SelectionChanged, window, cx| this.selection_changed(window, cx)),
        ];
        let mut this = SettingsDialog {
            ctx: ctx.clone(),
            focus: cx.focus_handle(),
            search,
            want: None,
            tree,
            shown: None,
            built,
            left_scroll: ScrollHandle::new(),
            _subscriptions: subscriptions,
        };
        this.rebuild(cx);
        this.go(category, window, cx);
        // Only the group of the page in front opens unfolded.
        this.tree.update(cx, |t, cx| {
            let chosen = t.selected().cloned();
            let folded: Vec<SharedString> =
                t.roots().iter().filter(|n| !n.children.is_empty() && !chosen.as_ref().is_some_and(|c| n.children.iter().any(|k| k.id == *c))).map(|n| n.id.clone()).collect();
            for id in folded.iter().rev() {
                t.collapse(id, cx);
            }
            if let Some(c) = chosen {
                t.set_selection(vec![c], cx);
            }
        });
        this.scroll_to_selection(window, cx);
        this.focus.focus(window, cx);
        this
    }

    pub fn built(&self) -> &BuiltList {
        &self.built
    }

    pub fn shown(&self) -> Option<&str> {
        self.shown.as_deref()
    }

    pub fn tree(&self) -> &Entity<RowTree> {
        &self.tree
    }

    fn kinds_of(&self, page: &SettingsDialogPage, cx: &App) -> Option<Vec<Kind>> {
        let path = page.path();
        let built = self.built.borrow();
        let p = built.iter().find(|b| b.path == path)?.page.as_ref()?;
        Some(p.read(cx).kinds().iter().copied().collect())
    }

    /// The page on the right stays.
    fn rebuild(&mut self, cx: &mut Context<Self>) {
        let q = self.search.read(cx).value().to_string();
        let nodes = Logic::tree(&q, self.want, |p| self.kinds_of(p, cx));
        let page = |p: &SettingsDialogPage| TreeNode::new(format!("p:{}", p.path()), p.name);
        let roots: Vec<TreeNode> = nodes.iter().map(|(s, pages)| TreeNode::new(format!("s:{s}"), *s).children(pages.iter().map(page))).collect();
        self.tree.update(cx, |t, cx| {
            t.set_roots(roots, cx);
            t.clear_selection(cx);
            t.expand_all(cx);
        });
        cx.notify();
    }

    fn selection_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.tree.read(cx).selected().cloned() else { return };
        if let Some(path) = id.strip_prefix("p:") {
            self.show(path, window, cx);
        }
        cx.notify();
    }

    pub fn go(&mut self, category: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = Logic::go_path(category) else { return };
        let id = format!("p:{path}");
        let row = self.tree.read(cx).visible().position(|v| *v == id);
        if let Some(row) = row {
            self.tree.update(cx, |t, cx| t.select_row(row, cx));
            self.scroll_to_selection(window, cx);
        }
        self.show(&path, window, cx);
    }

    /// The top of the tree when the chosen row's foot fits, so the group heading stays in view;
    /// otherwise just enough to show the row.
    fn scroll_to_selection(&mut self, window: &Window, cx: &App) {
        let t = self.tree.read(cx);
        let Some(row) = t.selected().and_then(|s| t.visible().position(|v| v == s)) else { return };
        let h = ui::tall(26.0);
        let foot = 11.0 + (row + 1) as f32 * h;
        let room = window.viewport_size().height.as_f32() - 2.0 * ui::tall(43.0);
        let down = if foot <= room { 0.0 } else { foot - room };
        self.left_scroll.set_offset(point(px(0.), px(-down)));
    }

    pub fn show(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        let have = self.built.borrow().iter().any(|b| b.path == path);
        if !have {
            let built = self.build(path, window, cx);
            self.built.borrow_mut().push(built);
        }
        if self.shown.as_deref() != Some(path) {
            if let Some(p) = self.built.borrow().iter().find(|b| b.path == path).and_then(|b| b.page.as_ref()) {
                p.read(cx).scroll_to_top();
            }
            self.shown = Some(path.to_string());
        }
        cx.notify();
    }

    /// So its controls show the settings as they now are.
    fn rebuild_page(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        let new = self.build(path, window, cx);
        if let Some(b) = self.built.borrow_mut().iter_mut().find(|b| b.path == path) {
            if let (Some(new), Some(old)) = (&new.page, &b.page) {
                new.read(cx).scroll_as(old.read(cx));
            }
            *b = new;
        }
        cx.notify();
    }

    fn build(&self, path: &str, window: &mut Window, cx: &mut Context<Self>) -> Built {
        let view = match Logic::PAGES.iter().find(|p| p.path() == path) {
            Some(page) => build_page(&self.ctx, page, window, cx),
            None => cx.new(|_| NotePane(None)).into(),
        };
        let page = view.clone().downcast::<SettingsPage>().ok();
        if let Some(sp) = &page {
            let (this, settings_window, at) = (cx.weak_entity(), window.window_handle(), path.to_string());
            sp.read(cx).on_restored(Rc::new(move |_, cx| {
                let (this, at) = (this.clone(), at.clone());
                // Deferred: the restorer runs from a handler inside the page being replaced.
                cx.defer(move |cx| {
                    let _ = settings_window.update(cx, |_, window, cx| this.update(cx, |d, cx| d.rebuild_page(&at, window, cx)));
                });
            }));
            sp.update(cx, |sp, _| sp.set_page_insets(10.0, 10.0, 10.0));
        }
        Built { path: path.to_string(), view, page }
    }

    fn pill(&self, i: usize, text: &'static str, x: f32, w: f32, want: Option<Kind>, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette();
        let on = self.want == want;
        ui::button_stop(div().id(("settings-pill", i)), true, false)
            .absolute()
            .left(px(x))
            .top(px(10.))
            .w(px(w))
            .h(px(ui::tall(22.)))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .bold_font()
            .map(|d| if on { d.bg(p.control).text_color(white()) } else { d.bg(p.surface).border_1().border_color(p.border).text_color(p.text) })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.want = want;
                this.rebuild(cx);
            }))
            .child(ui::text(text))
    }

    fn left(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette();
        let w = left_width();
        let search_row = div()
            .flex_none()
            .w_full()
            .h(px(ui::tall(43.)))
            .border_b_1()
            .border_color(p.border)
            .pt(px(10.))
            .pl(px(20.))
            .child(ui::search_field(&self.search).id("settings-search").w(px(w - 40.0)));
        let tree = self.tree.clone();
        let fold = |id: &'static str, expand: bool, tip: &'static str, x: f32| {
            let tree = tree.clone();
            IconButton::new(id, fold_icon(expand))
                .tip(tip)
                .pt(px(0.))
                .pb(px(0.))
                .pl(px(0.))
                .pr(px(0.))
                .absolute()
                .left(px(x))
                .top(px(14.))
                .w(px(13.))
                .h(px(15.))
                .overflow_hidden()
                .on_click(move |_, _, cx| {
                    tree.update(cx, |t, cx| {
                        if expand {
                            t.expand_all(cx);
                        } else {
                            let sections: Vec<SharedString> = t.roots().iter().filter(|n| !n.children.is_empty()).map(|n| n.id.clone()).collect();
                            for id in sections.iter().rev() {
                                t.collapse(id, cx);
                            }
                        }
                    })
                })
        };
        let pill_row = div()
            .flex_none()
            .relative()
            .w_full()
            .h(px(ui::tall(43.)))
            .border_b_1()
            .border_color(p.border)
            .child(self.pill(0, "All", 20.0, 72.0, None, cx))
            .child(self.pill(1, "User", 98.0, 72.0, Some(Kind::User), cx))
            .child(self.pill(2, "Project", 176.0, 82.0, Some(Kind::Project), cx))
            .child(fold("settings-expand-all", true, "Expand all", 280.0))
            .child(fold("settings-collapse-all", false, "Collapse all", 307.0));
        let rows = self.tree.read(cx).row_count() as f32;
        let h = ui::tall(26.);
        let column = div().w_full().flex().flex_col().child(div().flex_none().w_full().h(px(11.0 + rows * h + 11.0)).child(self.tree.clone()));
        let scroller = div().id("settings-tree-scroll").size_full().track_scroll(&self.left_scroll).overflow_y_scroll().child(column);
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(p.content)
            .child(search_row)
            .child(pill_row)
            .child(div().relative().flex_1().min_h_0().child(scroller).vertical_scrollbar(&self.left_scroll))
    }

    fn right(&self, _: &mut Context<Self>) -> impl IntoElement {
        let p = palette();
        let path = self.shown.clone().unwrap_or_default();
        let mut crumb = div().flex().flex_none().items_center();
        for (k, part) in path.split(" > ").enumerate() {
            if k > 0 {
                crumb = crumb.child(div().flex_none().pt(px(1.)).pl(px(14.)).pr(px(14.)).child(crumb_chevron()));
            }
            crumb = crumb.child(div().flex_none().h(px(ui::tall(22.))).flex().items_center().whitespace_nowrap().plain_font().text_color(p.text).child(ui::text(part.to_string())));
        }
        let k = 1.0 + ui::font_growth() as f32 / 16.0;
        let kebab = IconButton::new("settings-manage", kebab_icon().scale(1.0 / k))
            .tip(Logic::MANAGE)
            .pt(px(0.))
            .pb(px(0.))
            .pl(px(0.))
            .pr(px(0.))
            .w(px(11.))
            .h(px(ui::tall(22.)))
            .dropdown_menu(|m, window, cx| {
                let m = registry::user_settings_menu(m, window, cx);
                registry::project_settings_menu(m, window, cx)
            });
        let manage = div()
            .flex()
            .flex_none()
            .items_center()
            .child(div().flex_none().plain_font().text_color(p.text).whitespace_nowrap().child(ui::text(Logic::MANAGE)))
            .child(div().flex_none().w(px(13.)))
            .child(kebab);
        let head = div()
            .flex_none()
            .w_full()
            .h(px(ui::tall(43.)))
            .bg(p.content)
            .border_b_1()
            .border_color(p.border)
            .pt(px(10.))
            .pl(px(20.))
            .pb(px(10.))
            .pr(px(18.))
            .flex()
            .items_start()
            .justify_between()
            .child(crumb)
            .child(manage);
        let page = self.built.borrow().iter().find(|b| b.path == path).map(|b| {
            if b.page.is_none() {
                div().size_full().bg(p.bg).pt(px(18.)).pl(px(20.)).pb(px(8.)).pr(px(10.)).child(b.view.clone()).into_any_element()
            } else {
                b.view.clone().into_any_element()
            }
        });
        div().size_full().flex().flex_col().bg(p.bg).child(head).child(div().flex_1().min_h_0().children(page))
    }
}

impl Focusable for SettingsDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for SettingsDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let w = left_width();
        div()
            .id("settings-dialog")
            .test_support()
            .track_focus(&self.focus)
            .size_full()
            .bg(palette().bg)
            .on_key_down(cx.listener(|_, e: &KeyDownEvent, window, _| {
                if e.keystroke.key == "escape" && !e.keystroke.modifiers.modified() {
                    window.remove_window();
                }
            }))
            .child(
                h_resizable("settings-split")
                    .child(resizable_panel().size(px(w)).size_range(px(w)..Pixels::MAX).fixed().child(self.left(cx)))
                    .child(resizable_panel().child(self.right(cx))),
            )
    }
}

struct NotePane(Option<SharedString>);

impl Render for NotePane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().children(self.0.as_ref().map(|t| ui::note(t, cx)))
    }
}

pub fn build_page(ctx: &Arc<SuiteContext>, page: &SettingsDialogPage, window: &mut Window, cx: &mut App) -> AnyView {
    if let Some(category) = page.registered {
        return match registry::registered(category, cx) {
            Some(pane) => pane(window, cx),
            None => cx.new(|_| NotePane(Some(Logic::not_registered(category).into()))).into(),
        };
    }
    match (page.section, page.name) {
        ("Tools", "Browser") => {
            let existing = registry::registered("Browser", cx).map(|pane| pane(window, cx));
            tool_pages::browser(ctx, existing, window, cx).into()
        }
        ("Project", "Scope") => project_pages::scope(ctx, window, cx).into(),
        ("Project", "Resource pools") => project_pages::resource_pools(window, cx).into(),
        ("Project", "Automatic backup") => project_pages::backup(ctx, window, cx).into(),
        ("Project", "Logging") => project_pages::logging(ctx, window, cx).into(),
        ("Network", "Connections") => network_pages::connections(ctx, window, cx).into(),
        ("Network", "DNS") => network_pages::dns(ctx, window, cx).into(),
        ("Network", "TLS") => network_pages::tls(ctx, window, cx).into(),
        ("Network", "HTTP") => network_pages::http(ctx, window, cx).into(),
        ("User interface", "Side panel") => interface_pages::side_panel(ctx, window, cx).into(),
        ("User interface", "Message editor") => interface_pages::message_editor(ctx, window, cx).into(),
        ("User interface", "Hotkeys") => hotkeys_page::hotkeys(ctx, window, cx).into(),
        ("User interface", "Display") => interface_pages::display(ctx, window, cx).into(),
        ("Suite", "Temporary files location") => suite_pages::temp_files(ctx, window, cx).into(),
        ("Suite", "Startup behavior") => suite_pages::startup(ctx, cx).into(),
        ("Suite", "Shutdown behavior") => suite_pages::shutdown(ctx, cx).into(),
        _ => cx.new(|_| NotePane(None)).into(),
    }
}

pub fn build_every_page(ctx: &Arc<SuiteContext>, window: &mut Window, cx: &mut App) -> Vec<String> {
    Logic::build_every_page(|p| {
        build_page(ctx, p, window, cx);
        Ok(true)
    })
}

fn kebab_icon() -> Glyph {
    Glyph::new("settings-kebab", 3.0, 13.0, palette().text, |g| {
        for k in 0..3 {
            g.ellipse(0.0, k as f32 * 5.0, 3.0, 3.0, true);
        }
    })
}

fn crumb_chevron() -> Glyph {
    Glyph::new("settings-crumb", 6.0, 10.0, palette().text, |g| {
        g.stroke(1.3, Cap::Round, Join::Round);
        g.poly(&[(0.8, 0.8), (5.2, 5.0), (0.8, 9.2)], false, false);
    })
}

fn fold_icon(expand: bool) -> Glyph {
    Glyph::new(if expand { "settings-expand-all" } else { "settings-collapse-all" }, 13.0, 15.0, palette().text, move |g| {
        let mut head = |tip: f32, base: f32| {
            g.poly(&[(6.5, tip), (3.5, base), (9.5, base)], true, true);
        };
        if expand {
            head(3.0, 6.5);
            head(12.0, 8.5);
            g.rect(0.0, 0.0, 13.0, 1.5, true);
            g.rect(0.0, 13.5, 13.0, 1.5, true);
        } else {
            head(4.0, 0.5);
            head(11.0, 14.5);
            g.rect(0.0, 6.75, 13.0, 1.5, true);
        }
    })
}

pub fn restore_defaults(built: &BuiltList, prefixes: &[&str], window: &mut Window, cx: &mut App) {
    // Taken out first: a restorer may look at the pages itself.
    let pages: Vec<Entity<SettingsPage>> = built.borrow().iter().filter(|b| prefixes.iter().any(|p| b.path.starts_with(p))).filter_map(|b| b.page.clone()).collect();
    for page in &pages {
        page.update(cx, |p, cx| p.restore_all(window, cx));
    }
    let kept: Vec<String> = pages.iter().flat_map(|p| p.read(cx).kept().to_vec()).collect();
    let text = Logic::restored(pages.len(), &kept);
    if shell::main_window(cx).is_some() {
        shell::with_main_window(cx, move |window, cx| ui::message_dialog(window, cx, DialogKind::Info, "Restore defaults", text));
    } else {
        ui::message_dialog(window, cx, DialogKind::Info, "Restore defaults", text);
    }
}

pub fn save(ctx: &Arc<SuiteContext>, kind: &str, window: &mut Window, cx: &mut App) {
    let mut fc = FileChooser::new();
    fc.set_selected_file(Some(PathBuf::from(Logic::suggested_file(kind))));
    let (ctx, kind) = (ctx.clone(), kind.to_string());
    fc.show_save_dialog(window, cx, move |file, window, cx| {
        let Some(file) = file else { return };
        window
            .spawn(cx, async move |cx| {
                let saved = cx.background_executor().spawn(async move { Logic::save(&ctx, &file, &kind) }).await;
                if let Err(e) = saved {
                    let _ = cx.update(|window, cx| ui::message_dialog(window, cx, DialogKind::Error, "Save settings", e));
                }
            })
            .detach();
    });
}

pub fn load(ctx: &Arc<SuiteContext>, window: &mut Window, cx: &mut App) {
    let ctx = ctx.clone();
    FileChooser::new().show_open_dialog(window, cx, move |file, window, cx| {
        let Some(file) = file else { return };
        window
            .spawn(cx, async move |cx| {
                let loaded = cx.background_executor().spawn(async move { Logic::load(&ctx, &file) }).await;
                let (kind, text) = match loaded {
                    Ok(t) => (DialogKind::Info, t),
                    Err(e) => (DialogKind::Error, e),
                };
                let _ = cx.update(|window, cx| ui::message_dialog(window, cx, kind, "Load settings", text));
            })
            .detach();
    });
}

struct OpenWindow {
    handle: AnyWindowHandle,
    dialog: WeakEntity<SettingsDialog>,
}

impl Global for OpenWindow {}

struct Installed {
    ctx: Arc<SuiteContext>,
    /// The pages of the window open now, or open last.
    last_built: RefCell<BuiltList>,
}

impl Installed {
    fn options(near: Option<AnyWindowHandle>, cx: &mut App) -> WindowOptions {
        let g = ui::font_growth();
        let sized = move |screen: Option<Bounds<Pixels>>| {
            let (w, h) = screen.map_or((i32::MAX, i32::MAX), |b| (b.size.width.as_f32() as i32, b.size.height.as_f32() as i32));
            let (w, h) = Logic::window_size(w, h, g);
            size(px(w as f32), px(h as f32))
        };
        let near = near.or_else(|| shell::main_window(cx));
        let placed = near.and_then(|h| {
            h.update(cx, |_, w, cx| {
                let screen = w.display(cx).map(|d| d.visible_bounds());
                windows::options(Logic::TITLE, sized(screen), Some(w), cx)
            })
            .ok()
        });
        let mut options = placed.unwrap_or_else(|| {
            let screen = cx.primary_display().map(|d| d.visible_bounds());
            windows::options(Logic::TITLE, sized(screen), None, cx)
        });
        options.window_min_size = Some(size(px(900.), px(600.)));
        options
    }
}

impl SettingsWindow for Installed {
    fn open(&self, near: Option<AnyWindowHandle>, category: Option<&str>, cx: &mut App) {
        if let Some(open) = cx.try_global::<OpenWindow>() {
            let (handle, dialog) = (open.handle, open.dialog.clone());
            let category = category.map(str::to_string);
            let raised = handle.update(cx, |_, window, cx| {
                if let Some(d) = dialog.upgrade() {
                    if category.is_some() {
                        d.update(cx, |d, cx| d.go(category.as_deref(), window, cx));
                    }
                    window.activate_window();
                    true
                } else {
                    false
                }
            });
            if matches!(raised, Ok(true)) {
                return;
            }
        }
        let built: BuiltList = Rc::default();
        *self.last_built.borrow_mut() = built.clone();
        let mut options = Self::options(near, cx);
        windows::merge_title_bar(&mut options, self.ctx.settings());
        let (ctx, category) = (self.ctx.clone(), category.map(str::to_string));
        match windows::open_window(options, cx, move |window, cx| cx.new(|cx| SettingsDialog::new(&ctx, built, category.as_deref(), window, cx))) {
            Ok((handle, dialog)) => cx.set_global(OpenWindow { handle, dialog: dialog.downgrade() }),
            Err(e) => Debug::error(&format!("could not open the Settings window: {e}"), None),
        }
    }

    fn restore_defaults(&self, prefixes: &[&str], window: &mut Window, cx: &mut App) {
        let built = self.last_built.borrow().clone();
        restore_defaults(&built, prefixes, window, cx);
    }

    fn load(&self, window: &mut Window, cx: &mut App) {
        load(&self.ctx, window, cx);
    }

    fn save(&self, kind: &str, window: &mut Window, cx: &mut App) {
        save(&self.ctx, kind, window, cx);
    }
}

pub fn install(ctx: &Arc<SuiteContext>, cx: &mut App) {
    registry::install(Rc::new(Installed { ctx: ctx.clone(), last_built: RefCell::default() }), cx);
}

pub fn current(cx: &App) -> Option<(AnyWindowHandle, Entity<SettingsDialog>)> {
    let open = cx.try_global::<OpenWindow>()?;
    Some((open.handle, open.dialog.upgrade()?))
}
