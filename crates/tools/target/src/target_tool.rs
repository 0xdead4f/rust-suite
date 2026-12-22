//! The site map page, its windows and menus, and the Scope tab.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::base::{ResizableState, h_resizable, resizable_panel};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::table::{TableDelegate as _, TableState};
use gpui_kit::*;
use rustsuite_core::core::{LogEntry, ProjectOptions, SettingsWatch, SuiteContext, ToolModule};
use rustsuite_core::target::{NodeKey, TargetAction, TargetEffect, TargetEvent, TargetMenuItem, TargetNodeIcon, TargetTool, TargetTreeRow};
use rustsuite_proxy::filter_dialog::FilterDialog;
use rustsuite_proxy::history_context_menu::{HistoryContextMenu, HistoryTableRows as _};
use rustsuite_ui::bridge;
use rustsuite_ui::glyphs::{self, IconButton};
use rustsuite_ui::message_editor::{MessageEditor, clip, keyed_row, open_request_in_browser, open_response_in_browser};
use rustsuite_ui::message_pair::MessagePair;
use rustsuite_ui::out_of_scope_banner::out_of_scope_banner;
use rustsuite_ui::row_tree::{RowTree, SelectionChanged, TreeNode};
use rustsuite_ui::scope_editor::ScopeEditor;
use rustsuite_ui::theme::{flat_table, palette};
use rustsuite_ui::ui::{self, DialogKind, UiFont as _, val};
use rustsuite_ui::{Tab, ToolUi, sections, site_icons, table_layout_menu, windows};

use crate::export;
use crate::items_table::ItemsRows;

/// How often queued traffic joins the tree.
const SYNC_MS: u64 = 120;

type Run = Rc<dyn Fn(TargetAction, &mut Window, &mut App)>;

fn node_id(k: NodeKey) -> SharedString {
    format!("{k:?}").into()
}

pub struct TargetUi {
    ctx: Arc<SuiteContext>,
    core: Arc<TargetTool>,
    page: Rc<RefCell<Option<Entity<SiteMapView>>>>,
}

impl TargetUi {
    pub fn new(ctx: &Arc<SuiteContext>) -> Self {
        TargetUi { ctx: ctx.clone(), core: TargetTool::new(), page: Rc::default() }
    }

    pub fn core(&self) -> &Arc<TargetTool> {
        &self.core
    }

    pub fn page(&self) -> Rc<RefCell<Option<Entity<SiteMapView>>>> {
        self.page.clone()
    }
}

impl ToolUi for TargetUi {
    fn module(&self) -> Arc<dyn ToolModule> {
        self.core.clone()
    }

    fn tabs(&mut self, window: &mut Window, cx: &mut App) -> Vec<Tab> {
        let (ctx, core) = (self.ctx.clone(), self.core.clone());
        let site_map = cx.new(|cx| SiteMapView::new(&ctx, &core, window, cx));
        *self.page.borrow_mut() = Some(site_map.clone());
        let scope = cx.new(|cx| ScopeTab::new(&ctx, &core, window, cx));
        let [map, scope_title] = TargetTool::TABS;
        vec![Tab::new(map, site_map), Tab::new(scope_title, scope)]
    }

    fn always_tabbed(&self) -> bool {
        TargetTool::ALWAYS_TABBED
    }
}

pub struct SiteMapView {
    ctx: Arc<SuiteContext>,
    core: Arc<TargetTool>,
    tree: Entity<RowTree>,
    /// The tree's row ids and the nodes they stand for.
    keys: HashMap<SharedString, NodeKey>,
    items: Entity<TableState<ItemsRows>>,
    items_focus: FocusHandle,
    search: Entity<InputState>,
    pair: Entity<MessagePair>,
    /// Beside the tree, and under the contents.
    dividers: [Entity<ResizableState>; 2],
    shown: Option<Arc<LogEntry>>,
    filter_label: SharedString,
    crawl: bool,
    syncing: bool,
    _settings_watch: SettingsWatch,
}

impl SiteMapView {
    /// `core` must be initialised already. The page reads what it holds now; later changes arrive as events.
    pub fn new(ctx: &Arc<SuiteContext>, core: &Arc<TargetTool>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let me = cx.entity().downgrade();
        let (menu_me, menu_core) = (me.clone(), core.clone());
        let tree = cx.new(|cx| {
            let tree: WeakEntity<RowTree> = cx.entity().downgrade();
            RowTree::new(cx).connectors(true).context_menu(move |id, menu, window, cx| {
                let (Some(view), Some(tree)) = (menu_me.upgrade(), tree.upgrade()) else { return menu };
                let v = view.read(cx);
                let Some(&clicked) = v.keys.get(id) else { return menu };
                let chosen: Vec<NodeKey> = tree.read(cx).selection().iter().filter_map(|s| v.keys.get(s).copied()).collect();
                let entries = menu_core.tree_menu(clicked, &chosen);
                fill(menu.max_h(window.viewport_size().height), &entries, &runner(menu_me.clone()), window, cx)
            })
        });
        cx.subscribe(&tree, |this, tree, _: &SelectionChanged, cx| {
            let keys: Vec<NodeKey> = tree.read(cx).selection().iter().filter_map(|id| this.keys.get(id).copied()).collect();
            this.core.show_tree_selection(&keys);
        })
        .detach();
        let items = cx.new(|cx| TableState::new(ItemsRows::new(me.clone()), window, cx).row_selectable(false));
        cx.observe(&items, |this, _, cx| this.follow_item(cx)).detach();
        let search = cx.new(|cx| ui::search_state(window, cx));
        cx.subscribe(&search, |this, search, e: &InputEvent, cx| {
            if let InputEvent::Change = e {
                let text = search.read(cx).value().to_string();
                this.items.update(cx, |t, cx| {
                    t.delegate_mut().set_search(&text);
                    cx.notify();
                });
            }
        })
        .detach();
        let req = cx.new(|cx| MessageEditor::new(Some(ctx.clone()), rustsuite_core::ui::MessageEditorModel::REQUEST, false, window, cx));
        let resp = cx.new(|cx| MessageEditor::new(Some(ctx.clone()), rustsuite_core::ui::MessageEditorModel::RESPONSE, false, window, cx));
        let pair = cx.new(|cx| MessagePair::new(req, resp, cx));
        let poster = bridge::connect(cx, |this: &mut SiteMapView, events: Vec<TargetEvent>, cx| this.on_events(&events, cx));
        core.set_listener(Some(Arc::new(move |e| {
            poster.post(e);
        })));
        let notify = bridge::connect(cx, |_: &mut SiteMapView, _: Vec<()>, cx| cx.notify());
        let settings_watch = ctx.settings().watch(move |key| {
            if key == ProjectOptions::LOG_OUT_OF_SCOPE {
                notify.post(());
            }
        });
        if !core.secondary() {
            core.build_site_map();
        }
        let mut view = SiteMapView {
            ctx: ctx.clone(),
            core: core.clone(),
            tree,
            keys: HashMap::new(),
            items,
            items_focus: cx.focus_handle(),
            search,
            pair,
            dividers: [ui::divider(cx), ui::divider(cx)],
            shown: None,
            filter_label: core.filter_label().into(),
            crawl: core.crawl_paths_view(),
            syncing: false,
            _settings_watch: settings_watch,
        };
        view.refresh(cx);
        view
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.show_tree(cx);
        self.show_items(true, cx);
        self.filter_label = self.core.filter_label().into();
        cx.notify();
    }

    pub fn tree(&self) -> &Entity<RowTree> {
        &self.tree
    }

    pub fn items(&self) -> &Entity<TableState<ItemsRows>> {
        &self.items
    }

    pub fn search(&self) -> &Entity<InputState> {
        &self.search
    }

    pub fn pair(&self) -> &Entity<MessagePair> {
        &self.pair
    }

    pub fn filter_label(&self) -> &SharedString {
        &self.filter_label
    }

    /// The tree and the Contents are drawn at most once a batch.
    fn on_events(&mut self, events: &[TargetEvent], cx: &mut Context<Self>) {
        let (mut tree, mut items) = (false, None);
        for e in events {
            match *e {
                TargetEvent::SyncPending => self.start_sync(cx),
                TargetEvent::Tree => tree = true,
                TargetEvent::Items { first } => items = Some(first || items == Some(true)),
                TargetEvent::Filter => self.filter_label = self.core.filter_label().into(),
            }
        }
        if tree {
            self.show_tree(cx);
        }
        if let Some(first) = items {
            self.show_items(first, cx);
        }
        cx.notify();
    }

    /// Queued traffic joins the tree on a timer, until none is left.
    fn start_sync(&mut self, cx: &mut Context<Self>) {
        if self.syncing {
            return;
        }
        self.syncing = true;
        let core = self.core.clone();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(SYNC_MS)).await;
                let tick = core.clone();
                cx.background_spawn(async move { tick.sync_tick() }).await;
                // Asked here, on the UI thread: what is queued later announces itself after this.
                let more = this.update(cx, |v, _| {
                    v.syncing = v.core.sync_pending();
                    v.syncing
                });
                if !matches!(more, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    fn show_tree(&mut self, cx: &mut Context<Self>) {
        fn node(r: &TargetTreeRow, keys: &mut HashMap<SharedString, NodeKey>) -> TreeNode {
            let id = node_id(r.key);
            keys.insert(id.clone(), r.key);
            let icon = match r.icon {
                TargetNodeIcon::Host { secure } => site_icons::host(secure, r.muted),
                TargetNodeIcon::Folder => site_icons::folder(r.muted),
                TargetNodeIcon::Parameters => site_icons::parameters(r.muted),
                TargetNodeIcon::Page => site_icons::page(r.muted),
            };
            let n = TreeNode::new(id, r.text.clone()).icon(icon).children(r.children.iter().map(|c| node(c, keys)));
            if r.muted || r.unrequested { n.color(palette().muted) } else { n }
        }
        self.keys.clear();
        let roots: Vec<TreeNode> = self.core.tree().iter().map(|r| node(r, &mut self.keys)).collect();
        let selection: Vec<SharedString> = self.core.selection().into_iter().map(node_id).collect();
        self.tree.update(cx, |t, cx| {
            t.set_roots(roots, cx);
            if t.selection() != selection.as_slice() {
                t.set_selection(selection, cx);
            }
        });
        self.crawl = self.core.crawl_paths_view();
    }

    /// With `first` (a new tree selection) the request and response are shown again even for the same
    /// item; otherwise only for another entry, so the caret and scroll stay.
    fn show_items(&mut self, first: bool, cx: &mut Context<Self>) {
        let rows = self.core.items();
        self.items.update(cx, |t, cx| {
            t.delegate_mut().set_items(rows, first);
            t.refresh(cx);
            cx.notify();
        });
        if !first {
            self.follow_item(cx);
            return;
        }
        self.shown = self.selected_entry(cx);
        let shown = self.shown.clone();
        self.pair.update(cx, |p, cx| p.show(shown.as_ref(), cx));
    }

    fn selected_entry(&self, cx: &App) -> Option<Arc<LogEntry>> {
        let d = self.items.read(cx).delegate();
        d.selected_row().and_then(|r| d.entry_at(r))
    }

    fn follow_item(&mut self, cx: &mut Context<Self>) {
        let now = self.selected_entry(cx);
        let same = match (&now, &self.shown) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        self.shown = now.clone();
        self.pair.update(cx, |p, cx| p.show(now.as_ref(), cx));
    }

    pub(crate) fn sort_items(&mut self, column: usize, cx: &mut Context<Self>) {
        self.items.update(cx, |t, cx| {
            t.delegate_mut().sort_by(column);
            cx.notify();
        });
    }

    pub(crate) fn press_item(&mut self, row: Option<usize>, toggle: bool, extend: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.items_focus.focus(window, cx);
        self.items.update(cx, |t, cx| {
            t.delegate_mut().press(row, toggle, extend);
            cx.notify();
        });
    }

    fn key_items(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) {
        let m = &e.keystroke.modifiers;
        let (secondary, shift) = (m.secondary(cx), m.shift);
        let key = e.keystroke.key.clone();
        self.items.update(cx, |t, cx| {
            if let Some(to) = t.delegate_mut().key(&key, secondary, shift) {
                t.scroll_to_row(to, cx);
            }
            cx.notify();
        });
    }

    pub fn open_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let core = self.core.clone();
        FilterDialog::open(TargetTool::FILTER_DIALOG, &self.core.filter(), true, move |f, _, _| core.apply_filter(&f), window, cx);
    }

    fn expand(&mut self, keys: &[NodeKey], cx: &mut Context<Self>) {
        self.tree.update(cx, |t, cx| {
            for &k in keys {
                t.expand(&node_id(k), cx);
            }
        });
    }

    pub fn perform(&mut self, a: TargetAction, window: &mut Window, cx: &mut Context<Self>) {
        let Some(effect) = self.core.perform(a) else { return };
        match effect {
            TargetEffect::Clip(text) => clip(&text, cx),
            TargetEffect::SaveItemsDialog(entries) => export::save_items_dialog(entries, window, cx),
            TargetEffect::Expand(keys) => self.expand(&keys, cx),
            TargetEffect::ExpandBranch => {
                if let Some(lead) = self.tree.read(cx).selected().and_then(|id| self.keys.get(id).copied()) {
                    let keys = self.core.tree_branch(lead);
                    self.expand(&keys, cx);
                }
            }
            TargetEffect::ShowResponseInBrowser(e) => open_response_in_browser(Some(e.service()), e.request().as_deref(), e.response().as_deref(), window, cx),
            TargetEffect::RequestInBrowser(e) => open_request_in_browser(Some(e.service()), e.request().as_deref(), window, cx),
            TargetEffect::ViewMode(mode) => self.pair.update(cx, |p, cx| p.set_mode(mode, cx)),
            TargetEffect::NewWindow => new_window(&self.ctx, window, cx),
            TargetEffect::OpenUrl(url) => cx.open_url(&url),
        }
    }

    /// A right click on an item that a tree node stands for opens that node's menu, on any other item the
    /// history menu.
    fn contents(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette();
        let (items, core, me) = (self.items.clone(), self.core.clone(), cx.entity().downgrade());
        let node_menu = div().id("contents-node-menu").size_full().child(flat_table::wide(&self.items, cx)).context_menu(move |menu, window, cx| {
            let Some(row) = items.read(cx).right_clicked_row() else { return menu };
            let changed = items.update(cx, |t, cx| {
                let d = t.delegate_mut();
                let pick = row < d.rows_count(cx) && !d.selected_rows().contains(&row);
                if pick {
                    d.select_row(row);
                    cx.notify();
                }
                pick
            });
            let d = items.read(cx).delegate();
            let Some(le) = d.entry_at(row) else { return menu };
            let selected: Vec<_> = d.selected_rows().into_iter().filter_map(|row| d.entry_at(row)).collect();
            let Some(entries) = core.contents_menu(&le, &selected) else { return menu };
            items.update(cx, |t, cx| t.set_right_clicked_row(None, cx));
            if changed {
                let _ = me.update(cx, |v, cx| v.follow_item(cx));
            }
            fill(menu.max_h(window.viewport_size().height), &entries, &runner(me.clone()), window, cx)
        });
        let root = div()
            .id("contents-table")
            .size_full()
            .track_focus(&self.items_focus)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| this.key_items(e, cx)))
            .border_t_1()
            .border_color(p.border)
            .bg(p.content)
            .child(node_menu);
        let history = HistoryContextMenu::with_resolver(&self.ctx);
        history.install(root, &self.items, |d, row| d.entry_at(row)).into_any_element()
    }
}

impl Drop for SiteMapView {
    /// A secondary window's core takes its listeners off the context.
    fn drop(&mut self) {
        self.core.set_listener(None);
        if self.core.secondary() {
            self.core.close();
        }
    }
}

impl Render for SiteMapView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette();
        let banner = out_of_scope_banner("target-banner", &self.ctx, window, cx);
        let views = div().flex_none().flex().pt(px(4.)).pl(px(4.)).pr(px(4.)).child(ui::segmented(
            "target-views",
            &TargetTool::VIEWS,
            usize::from(self.crawl),
            val(cx, |v: &mut SiteMapView, i: usize, _, _| {
                v.crawl = i == 1;
                v.core.set_crawl_paths_view(i == 1);
            }),
        ));
        let filter =
            ui::filter_button("target-filter", self.filter_label.clone()).flex_1().h(px(ui::tall(22.))).on_click(cx.listener(|this, _, window, cx| this.open_filter(window, cx)));
        let filter = ui::observed(filter, None, true, window, cx);
        let help = glyphs::button("target-help", glyphs::help(21., p.text), TargetTool::HELP_TITLE, |window, cx| {
            ui::message_dialog(window, cx, DialogKind::Info, TargetTool::HELP_TITLE, TargetTool::HELP)
        });
        let bar = div().flex_none().flex().items_start().gap(px(10.)).pt(px(5.)).pl(px(10.)).pb(px(10.)).pr(px(12.)).border_b_1().border_color(p.border).child(filter).child(help);

        let table = self.items.clone();
        let kebab = glyphs::menu_button("contents-layout", TargetTool::TABLE_LAYOUT, move |m, window, cx| table_layout_menu::build(m, &table, window, cx));
        let tools = div().flex().items_center().gap(px(6.)).child(div().w(px(ui::columns_width(22, cx))).child(ui::search_field(&self.search))).child(kebab);
        let head = div().flex_none().flex().items_center().justify_between().pt(px(5.)).pl(px(10.)).pb(px(5.)).pr(px(6.)).child(ui::bold(TargetTool::CONTENTS)).child(tools);
        let contents = div().size_full().flex().flex_col().child(head).child(div().flex_1().min_h_0().child(self.contents(cx)));
        let center = ui::split(&self.dividers[1], Axis::Vertical, 0.273, contents, self.pair.clone());
        let tree = div().size_full().bg(p.bg).child(self.tree.clone());
        let split = h_resizable("site-map-split")
            .with_state(&self.dividers[0])
            .child(resizable_panel().size(px(291. + 23. * ui::font_growth() as f32)).child(tree))
            .child(resizable_panel().child(center));
        div().id("site-map").size_full().flex().flex_col().bg(p.bg).children(banner).child(views).child(bar).child(div().flex_1().min_h_0().child(split))
    }
}

fn runner(me: WeakEntity<SiteMapView>) -> Run {
    Rc::new(move |a, window, cx| {
        let _ = me.update(cx, |v, cx| v.perform(a, window, cx));
    })
}

fn fill(mut menu: PopupMenu, entries: &[TargetMenuItem], run: &Run, window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
    for entry in entries {
        menu = match entry {
            TargetMenuItem::Heading { text, secure } => {
                let (text, secure) = (SharedString::from(text.clone()), *secure);
                menu.item(PopupMenuItem::element(move |_, _| heading(text.clone(), secure)).disabled(true))
            }
            TargetMenuItem::Label(text) => menu.item(PopupMenuItem::new(text.clone()).disabled(true)),
            TargetMenuItem::Separator => menu.separator(),
            TargetMenuItem::Item { label, enabled, action } => {
                let (run, action) = (run.clone(), action.clone());
                menu.item(keyed_row(label.clone(), None).disabled(!enabled).on_click(move |_, window, cx| run(action.clone(), window, cx)))
            }
            TargetMenuItem::Submenu { label, items } => {
                let (items, run) = (items.clone(), run.clone());
                menu.submenu(label.clone(), window, cx, move |m, window, cx| fill(m, &items, &run, window, cx))
            }
        };
    }
    menu
}

fn heading(text: SharedString, secure: Option<bool>) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(ui::em(8.)))
        .py(px(5.))
        .bold_font()
        .text_color(palette().tab_text_on)
        .children(secure.map(|s| site_icons::host(s, false)))
        .child(ui::text(text))
}

fn new_window(ctx: &Arc<SuiteContext>, window: &mut Window, cx: &mut App) {
    let ctx = ctx.clone();
    let (w, h) = TargetTool::WINDOW_SIZE;
    let _ = windows::open(TargetTool::WINDOW_TITLE, size(px(w as f32), px(h as f32)), Some(window), cx, move |window, cx| {
        let core = TargetTool::new_window(&ctx);
        cx.new(|cx| SiteMapView::new(&ctx, &core, window, cx))
    });
}

pub struct ScopeTab {
    core: Arc<TargetTool>,
    editor: Entity<ScopeEditor>,
}

impl ScopeTab {
    pub fn new(ctx: &Arc<SuiteContext>, core: &Arc<TargetTool>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let editor = cx.new(|cx| ScopeEditor::new(ctx, ctx.scope(), window, cx));
        ScopeTab { core: core.clone(), editor }
    }
}

impl Render for ScopeTab {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let core = self.core.clone();
        let gear = IconButton::new("scope-gear-button", glyphs::gear(21., palette().text)).tip(TargetTool::SCOPE_SETTINGS).dropdown_menu(move |m, _, _| {
            let core = core.clone();
            m.item(PopupMenuItem::new(TargetTool::RESTORE_DEFAULTS).on_click(move |_, _, _| core.restore_scope_defaults()))
        });
        let section = sections::section(TargetTool::SCOPE_TITLE, Some(TargetTool::SCOPE_TEXT))
            .second(div().id("scope-gear").child(gear).test_support())
            .padding(28., 20., 20., 20.)
            .child(self.editor.clone());
        sections::page("target-scope", vec![section.into_any_element()])
    }
}
