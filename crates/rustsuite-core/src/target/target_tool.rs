//! The site map page's logic: the tree, its Contents table, the context menus and the link discovery
//! that adds the links in responses to the map.
//!
//! New traffic, from any thread, is queued and drained by [`TargetTool::sync_tick`]. Everything else
//! runs at once under the tool's own lock; events go out once that lock is released.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Weak};

use indexmap::{IndexMap, IndexSet};
use parking_lot::{Mutex, RwLock};
use serde_json::Value;

use super::{LinkFinder, NodeKey, SiteMap};
use crate::core::{Bytes, HttpMessage, HttpService, LogEntry, ScopeListener, SiteMapListener, SuiteContext, ToolModule, split_rows};
use crate::proxy::HistoryFilter;
use crate::ui::{MessageActions, Unbuilt, sentence, truncate};

/// What changed, for the view; heard on the thread that made the change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetEvent {
    /// Traffic is queued: unless it is already running, start a 120 ms timer that calls
    /// [`TargetTool::sync_tick`] until it returns false.
    SyncPending,
    /// The tree's rows, their looks or the selection changed.
    Tree,
    /// `first`: select row 0 (a new tree selection); otherwise keep the selected row when it is still
    /// in range.
    Items {
        first: bool,
    },
    Filter,
}

pub type TargetListener = Arc<dyn Fn(TargetEvent) + Send + Sync>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetNodeIcon {
    /// A padlock: closed for https, open for http.
    Host {
        secure: bool,
    },
    Folder,
    /// A cog: a request that takes parameters.
    Parameters,
    Page,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TargetTreeRow {
    pub key: NodeKey,
    pub text: String,
    pub icon: TargetNodeIcon,
    /// Outside a scope that is set.
    pub muted: bool,
    /// Only seen as a link, never requested.
    pub unrequested: bool,
    pub children: Vec<TargetTreeRow>,
}

#[derive(Clone, Debug)]
pub struct TargetItem {
    pub entry: Arc<LogEntry>,
    /// Known only from a link.
    pub linked: bool,
}

/// A host, folder or item as a menu action needs it after the menu is gone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TargetPlace {
    pub service: HttpService,
    pub path: String,
    pub is_host: bool,
}

#[derive(Clone, Debug)]
pub enum TargetAction {
    AddToScope(Vec<TargetPlace>),
    RemoveFromScope(Vec<TargetPlace>),
    ExpandBranch,
    ExpandRequested(NodeKey),
    SendTo(String, Vec<Arc<LogEntry>>),
    ShowResponseInBrowser(Arc<LogEntry>),
    RequestInBrowser(Arc<LogEntry>),
    DeleteNode(NodeKey),
    DeleteNodes(Vec<NodeKey>),
    CopyUrl(Arc<LogEntry>),
    CopyCurl(Arc<LogEntry>),
    CopyLinks(Arc<LogEntry>),
    CopyUrls(Vec<Arc<LogEntry>>),
    CopyLinksIn(Vec<Arc<LogEntry>>),
    SaveItems(Vec<Arc<LogEntry>>),
    /// 0 left/right, 1 top/bottom, 2 tabs.
    View(usize),
    NewWindow,
    Documentation,
}

/// What is left for the UI once [`TargetTool::perform`] has done the core's part.
#[derive(Clone, Debug)]
pub enum TargetEffect {
    Clip(String),
    SaveItemsDialog(Vec<Arc<LogEntry>>),
    Expand(Vec<NodeKey>),
    /// Every row under the lead selection.
    ExpandBranch,
    ShowResponseInBrowser(Arc<LogEntry>),
    RequestInBrowser(Arc<LogEntry>),
    ViewMode(usize),
    NewWindow,
    OpenUrl(String),
}

#[derive(Clone, Debug)]
pub enum TargetMenuItem {
    /// The address, behind the host's padlock when `secure` is set.
    Heading {
        text: String,
        secure: Option<bool>,
    },
    /// A disabled item (`3 items selected`).
    Label(String),
    Separator,
    Item {
        label: String,
        enabled: bool,
        action: TargetAction,
    },
    Submenu {
        label: String,
        items: Vec<TargetMenuItem>,
    },
}

struct TargetModel {
    site_map: SiteMap,
    filter: HistoryFilter,
    crawl_paths_view: bool,
    built: bool,
    filtered: bool,
    /// Each node on show, with its children on show.
    shown: HashMap<NodeKey, Vec<NodeKey>>,
    selected: Vec<NodeKey>,
    items_all: Vec<Arc<LogEntry>>,
    items: Vec<Arc<LogEntry>>,
}

/// What a locked step leaves to do once the lock is released.
#[derive(Default)]
struct Out {
    events: Vec<TargetEvent>,
}

impl Out {
    fn push(&mut self, e: TargetEvent) {
        self.events.push(e);
    }
}

struct Hooks {
    site_map: Arc<dyn SiteMapListener>,
    scope: Arc<dyn ScopeListener>,
}

pub struct TargetTool {
    me: Weak<TargetTool>,
    /// A site map in its own window, which mirrors the first.
    secondary: bool,
    ctx: RwLock<Weak<SuiteContext>>,
    /// Recorded since the last tick.
    pending: Mutex<Vec<Arc<LogEntry>>>,
    /// Held while responses are searched for links, so a tick cannot add what it took from the
    /// queue to the map a reload has put in place since.
    crawling: Mutex<()>,
    model: Mutex<TargetModel>,
    listener: RwLock<Option<TargetListener>>,
    hooks: Mutex<Option<Hooks>>,
}

impl TargetTool {
    pub const NAME: &'static str = "target";
    /// Shown as a tab even when the suite collapses tools.
    pub const ALWAYS_TABBED: bool = true;
    pub const TABS: [&'static str; 2] = ["Site map", "Scope"];
    pub const VIEWS: [&'static str; 2] = ["URL view", "Crawl paths view"];
    pub const FILTER_PREFIX: &'static str = "Site map filter: ";
    pub const FILTER_DIALOG: &'static str = "Site map filter";
    pub const HELP_TITLE: &'static str = "Site map";
    pub const HELP: &'static str =
        "The site map records every host, folder and request observed by the suite.\nThe filter above determines which items are shown in the tree and the contents table.";
    pub const CONTENTS: &'static str = "Contents";
    pub const TABLE_LAYOUT: &'static str = "Table layout";
    pub const ITEM_COLUMNS: [&'static str; 10] = ["Host", "Method", "URL", "Params", "Status code", "Length", "MIME type", "Title", "Notes", "Time requested"];
    /// Weights.
    pub const ITEM_WIDTHS: [u32; 10] = [186, 73, 186, 73, 121, 73, 111, 186, 186, 113];
    pub const SCOPE_TITLE: &'static str = "Target scope";
    pub const SCOPE_TEXT: &'static str = "Use these settings to define exactly what hosts and URLs constitute the target for your current work. This configuration affects the behaviour of tools throughout the suite.";
    pub const SCOPE_SETTINGS: &'static str = "Scope settings";
    pub const RESTORE_DEFAULTS: &'static str = "Restore defaults";
    pub const WINDOW_TITLE: &'static str = "Site map";
    pub const WINDOW_SIZE: (u32, u32) = (1100, 700);
    pub const VIEW_MODES: [&'static str; 3] = ["Left/right split", "Top/bottom split", "Tabs"];

    pub fn new() -> Arc<TargetTool> {
        Self::make(false)
    }

    fn make(secondary: bool) -> Arc<TargetTool> {
        Arc::new_cyclic(|me| TargetTool {
            me: me.clone(),
            secondary,
            ctx: RwLock::new(Weak::new()),
            pending: Mutex::new(Vec::new()),
            crawling: Mutex::new(()),
            model: Mutex::new(TargetModel {
                site_map: SiteMap::new(),
                filter: HistoryFilter::site_map_defaults(),
                crawl_paths_view: false,
                built: false,
                filtered: false,
                shown: HashMap::new(),
                selected: Vec::new(),
                items_all: Vec::new(),
                items: Vec::new(),
            }),
            listener: RwLock::new(None),
            hooks: Mutex::new(None),
        })
    }

    /// A second site map, filtered on its own. Call [`Self::close`] when its window goes.
    pub fn new_window(ctx: &Arc<SuiteContext>) -> Arc<TargetTool> {
        let other = Self::make(true);
        other.init(ctx);
        other.build_site_map();
        other.reload_site_map(&ctx.store().all());
        other
    }

    pub fn secondary(&self) -> bool {
        self.secondary
    }

    pub fn set_listener(&self, l: Option<TargetListener>) {
        *self.listener.write() = l;
    }

    /// Takes the listeners `init` registered off the context.
    pub fn close(&self) {
        let (Some(h), Some(ctx)) = (self.hooks.lock().take(), self.ctx()) else { return };
        ctx.remove_site_map_listener(&h.site_map);
        ctx.remove_scope_listener(&h.scope);
    }

    fn ctx(&self) -> Option<Arc<SuiteContext>> {
        self.ctx.read().upgrade()
    }

    /// Run `f` under the lock, then report what it left to do.
    fn locked<R>(&self, f: impl FnOnce(&Self, &mut TargetModel, &mut Out) -> R) -> R {
        let mut out = Out::default();
        let r = {
            let mut m = self.model.lock();
            f(self, &mut m, &mut out)
        };
        self.flush(out);
        r
    }

    fn flush(&self, mut out: Out) {
        out.events.dedup();
        let l = self.listener.read().clone();
        if let Some(l) = l {
            for e in out.events {
                l(e);
            }
        }
    }

    fn emit(&self, e: TargetEvent) {
        self.flush(Out { events: vec![e] });
    }

    /// Entries queued before the page existed join the map on the next tick.
    pub fn build_site_map(&self) {
        self.locked(|t, m, out| {
            if t.sync_pending() {
                out.push(TargetEvent::SyncPending);
            }
            m.built = true;
            if let Some(ctx) = t.ctx() {
                m.filter.scope = Some(ctx.scope().clone());
            }
            t.apply_items_filter(m, out);
        });
    }

    pub fn filter_label(&self) -> String {
        format!("{}{}", Self::FILTER_PREFIX, self.model.lock().filter.summary())
    }

    pub fn filter(&self) -> HistoryFilter {
        self.model.lock().filter.clone()
    }

    pub fn apply_filter(&self, f: &HistoryFilter) {
        self.locked(|t, m, out| {
            m.filter = f.clone();
            t.apply_items_filter(m, out);
        });
    }

    pub fn crawl_paths_view(&self) -> bool {
        self.model.lock().crawl_paths_view
    }

    /// The crawl paths view lists every requested item directly under its host.
    pub fn set_crawl_paths_view(&self, on: bool) {
        self.locked(|t, m, out| {
            m.crawl_paths_view = on;
            t.rebuild_tree(m, out);
        });
    }

    pub fn restore_scope_defaults(&self) {
        let Some(ctx) = self.ctx() else { return };
        ctx.scope().include_mut().clear();
        ctx.scope().exclude_mut().clear();
        ctx.scope_changed();
    }

    fn site_map_changed(&self, e: &Arc<LogEntry>) {
        // A burst of traffic costs one tree sync, not one each.
        self.pending.lock().push(e.clone());
        self.emit(TargetEvent::SyncPending);
    }

    fn scope_changed(&self) {
        // "Show only in-scope items" depends on the scope; otherwise only the muted icons change.
        self.locked(|t, m, out| {
            if m.filter.in_scope_only {
                t.apply_items_filter(m, out);
            } else if m.built {
                out.push(TargetEvent::Tree);
            }
        });
    }

    /// Adds every queued entry, then syncs the tree once. Returns whether more are queued. Not for
    /// the UI thread: it reads and searches the responses, for which the model stays unlocked.
    pub fn sync_tick(&self) -> bool {
        let _crawling = self.crawling.lock();
        let queued = std::mem::take(&mut *self.pending.lock());
        for e in &queued {
            let links = Self::links(e);
            let map = &mut self.model.lock().site_map;
            map.add(e);
            for l in &links {
                map.add_linked(l);
            }
        }
        if !queued.is_empty() {
            self.locked(|t, m, out| t.sync_tree(m, out));
        }
        self.sync_pending()
    }

    pub fn sync_pending(&self) -> bool {
        !self.pending.lock().is_empty()
    }

    /// Rebuild the site map and its tree from a restored history.
    pub fn reload_site_map(&self, all: &[Arc<LogEntry>]) {
        let _crawling = self.crawling.lock();
        let mut map = SiteMap::new();
        for e in all {
            map.add(e);
        }
        for e in all {
            for l in Self::links(e) {
                map.add_linked(&l);
            }
        }
        self.locked(|t, m, out| {
            m.site_map = map;
            if !m.built {
                return;
            }
            t.rebuild_shape(m);
            m.selected.clear();
            let first: Vec<NodeKey> = t.first_row(m).into_iter().collect();
            t.apply_tree_selection(m, first, out);
        });
    }

    /// A leaf shows when its own exchange passes; a folder when anything beneath it passes, or, with
    /// "hide empty folders" off, when the scope does not hide its own URL.
    fn node_visible(&self, m: &TargetModel, k: NodeKey) -> bool {
        let f = &m.filter;
        if f.is_everything() && !f.hide_empty_folders {
            return true;
        }
        let Some(n) = m.site_map.node(k) else { return false };
        if n.entry.as_ref().is_some_and(|e| f.test(e)) {
            return true;
        }
        if n.entries().any(|e| f.test(e)) {
            return true;
        }
        if n.entry.is_some() {
            return false;
        }
        if f.hide_empty_folders {
            return false;
        }
        let (true, Some(svc), Some(ctx)) = (f.in_scope_only, &n.service, self.ctx()) else { return true };
        ctx.scope().is_in_scope(svc, Some(if n.is_host { "/" } else { n.path.as_str() }))
    }

    /// The node has entries and every one is linked.
    fn only_seen(m: &TargetModel, k: NodeKey) -> bool {
        let mut all = m.site_map.entries(k).peekable();
        all.peek().is_some() && all.all(|e| m.site_map.is_linked(e))
    }

    /// Every requested node below `k`, a node before its children.
    fn collect_requested(m: &TargetModel, k: NodeKey, out: &mut Vec<NodeKey>) {
        let Some(n) = m.site_map.node(k) else { return };
        for &c in n.children.values() {
            let cn = m.site_map.node(c).expect("child in the map");
            if cn.entry.as_ref().is_some_and(|e| !m.site_map.is_linked(e)) {
                out.push(c);
            }
            Self::collect_requested(m, c, out);
        }
    }

    fn build_tree(&self, m: &mut TargetModel, k: NodeKey) {
        let Some(n) = m.site_map.node(k) else { return };
        if m.crawl_paths_view && n.is_host {
            let mut leaves = Vec::new();
            Self::collect_requested(m, k, &mut leaves);
            for leaf in leaves {
                if !self.node_visible(m, leaf) {
                    continue;
                }
                m.shown.insert(leaf, Vec::new());
                m.shown.get_mut(&k).expect("parent on show").push(leaf);
            }
            return;
        }
        let children: Vec<NodeKey> = n.children.values().copied().collect();
        for c in children {
            if !self.node_visible(m, c) {
                continue;
            }
            m.shown.insert(c, Vec::new());
            m.shown.get_mut(&k).expect("parent on show").push(c);
            self.build_tree(m, c);
        }
    }

    fn rebuild_shape(&self, m: &mut TargetModel) {
        m.shown.clear();
        let root = m.site_map.root();
        m.shown.insert(root, Vec::new());
        self.build_tree(m, root);
    }

    fn first_row(&self, m: &TargetModel) -> Option<NodeKey> {
        m.shown.get(&m.site_map.root()).and_then(|v| v.first().copied())
    }

    /// Keeps what was selected, else selects row 0.
    fn rebuild_tree(&self, m: &mut TargetModel, out: &mut Out) {
        if !m.built {
            return;
        }
        let was = m.selected.clone();
        self.rebuild_shape(m);
        let mut sel: Vec<NodeKey> = was.into_iter().filter(|k| m.shown.contains_key(k)).collect();
        if sel.is_empty() {
            sel.extend(self.first_row(m));
        }
        self.apply_tree_selection(m, sel, out);
    }

    /// Inserts only newly visible nodes, keeping the selection; the crawl paths view is rebuilt.
    fn sync_tree(&self, m: &mut TargetModel, out: &mut Out) {
        if !m.built {
            return;
        }
        if m.crawl_paths_view {
            self.rebuild_shape(m);
        } else {
            self.sync(m, m.site_map.root());
        }
        // A node that went out of view leaves the selection.
        let still: Vec<NodeKey> = m.selected.iter().copied().filter(|k| m.shown.contains_key(k)).collect();
        if still.len() != m.selected.len() {
            self.apply_tree_selection(m, still, out);
        }
        // So the panes populate when the tab is first viewed.
        if m.selected.is_empty()
            && let Some(first) = self.first_row(m)
        {
            self.apply_tree_selection(m, vec![first], out);
        }
        self.refresh_selected_items(m, out);
        out.push(TargetEvent::Tree);
    }

    /// A newly visible node goes at the end of its parent's rows.
    fn sync(&self, m: &mut TargetModel, k: NodeKey) {
        if !m.shown.contains_key(&k) {
            return;
        }
        let children: Vec<NodeKey> = m.site_map.node(k).map(|n| n.children.values().copied().collect()).unwrap_or_default();
        for c in children {
            let visible = self.node_visible(m, c);
            let on_show = m.shown.contains_key(&c);
            if !on_show {
                if !visible {
                    continue;
                }
                m.shown.insert(c, Vec::new());
                m.shown.get_mut(&k).expect("parent on show").push(c);
            } else if !visible {
                // A new exchange can take a node out of view (a folder that is now all not-found items, say);
                // a later one can bring it back.
                m.shown.get_mut(&k).expect("parent on show").retain(|x| *x != c);
                Self::remove_tree_nodes(m, c);
                continue;
            }
            self.sync(m, c);
        }
    }

    fn remove_tree_nodes(m: &mut TargetModel, k: NodeKey) {
        m.shown.remove(&k);
        let children: Vec<NodeKey> = m.site_map.node(k).map(|n| n.children.values().copied().collect()).unwrap_or_default();
        for c in children {
            Self::remove_tree_nodes(m, c);
        }
    }

    pub fn tree(&self) -> Vec<TargetTreeRow> {
        let m = self.model.lock();
        let scope = self.ctx().map(|c| c.scope().clone());
        let root = m.site_map.root();
        m.shown.get(&root).map(|kids| kids.iter().map(|&k| self.row(&m, scope.as_deref(), k)).collect()).unwrap_or_default()
    }

    fn row(&self, m: &TargetModel, scope: Option<&crate::core::Scope>, k: NodeKey) -> TargetTreeRow {
        let n = m.site_map.node(k).expect("a row stands for a node in the map");
        let muted = match (scope, &n.service) {
            (Some(s), Some(svc)) => !s.is_empty() && !s.is_in_scope(svc, Some(if n.is_host { "/" } else { n.path.as_str() })),
            _ => false,
        };
        let (text, icon) = match &n.service {
            Some(svc) if n.is_host => (host_port(svc), TargetNodeIcon::Host { secure: svc.secure() }),
            _ => {
                let text = if !m.crawl_paths_view {
                    n.label.clone()
                } else if n.label.starts_with('?') {
                    format!("{}{}", n.path, n.label)
                } else {
                    n.path.clone()
                };
                let mut takes = false;
                let mut under = false;
                for &c in n.children.values() {
                    if m.site_map.node(c).is_some_and(|c| c.label.starts_with('?')) {
                        takes = true;
                    } else {
                        under = true;
                    }
                }
                if n.entry.as_ref().is_some_and(|e| e.has_parameters()) {
                    takes = true;
                }
                let icon = if m.crawl_paths_view {
                    TargetNodeIcon::Page
                } else if under {
                    TargetNodeIcon::Folder
                } else if takes {
                    TargetNodeIcon::Parameters
                } else {
                    TargetNodeIcon::Page
                };
                (text, icon)
            }
        };
        let unrequested = match &n.entry {
            Some(e) => m.site_map.is_linked(e),
            None => Self::only_seen(m, k),
        };
        let children = m.shown.get(&k).map(|kids| kids.iter().map(|&c| self.row(m, scope, c)).collect()).unwrap_or_default();
        TargetTreeRow { key: k, text, icon, muted, unrequested, children }
    }

    pub fn selection(&self) -> Vec<NodeKey> {
        self.model.lock().selected.clone()
    }

    /// The Contents rows become the union of the nodes' entries. Nothing happens when the selection
    /// did not change.
    pub fn show_tree_selection(&self, keys: &[NodeKey]) {
        self.locked(|t, m, out| {
            let keys: Vec<NodeKey> = keys.iter().copied().filter(|k| m.shown.contains_key(k)).collect();
            if keys != m.selected {
                t.apply_tree_selection(m, keys, out);
            }
        });
    }

    fn apply_tree_selection(&self, m: &mut TargetModel, keys: Vec<NodeKey>, out: &mut Out) {
        m.selected = keys;
        m.items_all = self.union_entries(m, &m.selected);
        Self::reapply(m);
        out.push(TargetEvent::Tree);
        out.push(TargetEvent::Items { first: true });
    }

    /// The first of each URL and method is kept; linked items included.
    fn union_entries(&self, m: &TargetModel, keys: &[NodeKey]) -> Vec<Arc<LogEntry>> {
        // One node's entries already are that union.
        if let [k] = keys {
            return m.site_map.entries(*k).filter(|e| e.has_request()).cloned().collect();
        }
        let mut union: IndexMap<String, Arc<LogEntry>> = IndexMap::new();
        for &k in keys {
            for e in m.site_map.entries(k) {
                if !e.has_request() {
                    continue;
                }
                let key = format!("{}|{} {}", e.service().url(), e.method(), e.path_and_query());
                union.entry(key).or_insert_with(|| e.clone());
            }
        }
        union.into_values().collect()
    }

    /// The filter runs again (notes or highlights may have changed), but the table only hears of it
    /// when the rows are not the same entries, so its caret and selection survive unrelated traffic.
    fn refresh_selected_items(&self, m: &mut TargetModel, out: &mut Out) {
        if !m.built || m.selected.is_empty() {
            return;
        }
        let same = |a: &[Arc<LogEntry>], b: &[Arc<LogEntry>]| a.len() == b.len() && a.iter().zip(b).all(|(x, y)| Arc::ptr_eq(x, y));
        let all = self.union_entries(m, &m.selected);
        if !same(&all, &m.items_all) {
            m.items_all = all;
        }
        let was = std::mem::take(&mut m.items);
        Self::reapply(m);
        if !same(&was, &m.items) {
            out.push(TargetEvent::Items { first: false });
        }
    }

    fn reapply(m: &mut TargetModel) {
        m.items = if m.filtered { m.items_all.iter().filter(|e| m.filter.test(e)).cloned().collect() } else { m.items_all.clone() };
    }

    fn apply_items_filter(&self, m: &mut TargetModel, out: &mut Out) {
        if !m.built {
            return;
        }
        m.filtered = true;
        Self::reapply(m);
        out.push(TargetEvent::Filter);
        self.rebuild_tree(m, out);
    }

    /// The rows on show under `key`, `key` first.
    pub fn tree_branch(&self, key: NodeKey) -> Vec<NodeKey> {
        let m = self.model.lock();
        let mut out = Vec::new();
        let mut stack = vec![key];
        while let Some(k) = stack.pop() {
            let Some(kids) = m.shown.get(&k) else { continue };
            out.push(k);
            stack.extend(kids.iter().rev());
        }
        out
    }

    /// The rows to expand so that every requested item under the node shows, and no more.
    fn expand_requested(&self, key: NodeKey) -> Vec<NodeKey> {
        fn walk(m: &TargetModel, k: NodeKey, out: &mut Vec<NodeKey>) -> bool {
            let n = m.site_map.node(k);
            let any = n.and_then(|n| n.entry.as_ref()).is_some_and(|e| !m.site_map.is_linked(e));
            let mut under = false;
            for &c in m.shown.get(&k).map(Vec::as_slice).unwrap_or_default() {
                under |= walk(m, c, out);
            }
            if under {
                out.push(k);
            }
            any || under
        }
        let m = self.model.lock();
        let mut out = Vec::new();
        if m.shown.contains_key(&key) {
            walk(&m, key, &mut out);
        }
        out
    }

    /// The deepest node whose entry is exactly this item.
    pub fn node_of(&self, le: &Arc<LogEntry>) -> Option<NodeKey> {
        fn find(m: &SiteMap, k: NodeKey, le: &Arc<LogEntry>) -> Option<NodeKey> {
            for &c in m.node(k)?.children.values() {
                if let Some(d) = find(m, c, le) {
                    return Some(d);
                }
                if m.node(c)?.entry.as_ref().is_some_and(|e| Arc::ptr_eq(e, le)) {
                    return Some(c);
                }
            }
            None
        }
        let m = self.model.lock();
        find(&m.site_map, m.site_map.root(), le)
    }

    /// Filtered, unsorted.
    pub fn items(&self) -> Vec<TargetItem> {
        let m = self.model.lock();
        m.items.iter().map(|e| TargetItem { entry: e.clone(), linked: m.site_map.is_linked(e) }).collect()
    }

    /// Params is `true` or `false`, which is also what the Contents search matches it by.
    pub fn value_at(e: &LogEntry, c: usize) -> String {
        let link = e.tool() == "link";
        match c {
            0 => e.service().url(),
            1 => {
                if link || !e.has_request() {
                    String::new()
                } else {
                    e.method()
                }
            }
            2 => e.path_and_query(),
            3 => (e.has_request() && e.has_parameters()).to_string(),
            4 => e.status_text(),
            5 => {
                if e.response_len() == 0 {
                    String::new()
                } else {
                    e.response_len().to_string()
                }
            }
            6 => e.mime_type(),
            7 => e.title(),
            8 => e.notes(),
            _ => {
                if link {
                    String::new()
                } else {
                    stamp(e.time())
                }
            }
        }
    }

    /// The links in an HTML response, as items that were not requested. Nothing is sent.
    fn links(e: &LogEntry) -> Vec<Arc<LogEntry>> {
        // The snapshot's label first: only an HTML response is worth loading back from disk.
        if e.off_site_map() || !e.mime_type().eq_ignore_ascii_case("HTML") {
            return Vec::new();
        }
        let Some(resp) = e.response() else { return Vec::new() };
        let body = resp.body();
        if body.is_empty() || body.len() > LinkFinder::MAX_CHARS {
            return Vec::new();
        }
        let html = Bytes::str(body);
        let svc = e.service();
        let origin = svc.url();
        let url = e.url();
        LinkFinder::links(Some(url.as_str()), Some(html.as_str()))
            .iter()
            .filter_map(|link| match LinkFinder::path_on(&origin, link) {
                Some(path) => Some(Arc::new(LogEntry::link(svc.clone(), link_request(svc, &path)))),
                None => Self::link_elsewhere(link),
            })
            .collect()
    }

    /// Listed under its own site.
    fn link_elsewhere(link: &str) -> Option<Arc<LogEntry>> {
        let other = HttpService::parse(link)?;
        let mut path = LinkFinder::path_on(&other.url(), link).unwrap_or_else(|| "/".into());
        if let Some(hash) = path.find('#') {
            path.truncate(hash);
        }
        if path.is_empty() {
            path = "/".into();
        }
        let req = link_request(&other, &path);
        Some(Arc::new(LogEntry::link(other, req)))
    }

    pub fn tree_menu(&self, clicked: NodeKey, selection: &[NodeKey]) -> Vec<TargetMenuItem> {
        let chosen: Vec<NodeKey> = {
            let m = self.model.lock();
            selection.iter().copied().filter(|&k| m.site_map.node(k).is_some_and(|n| n.service.is_some())).collect()
        };
        if chosen.len() > 1 { self.many_menu(&chosen) } else { self.node_menu(clicked) }
    }

    /// The menu of the row `le`, with these `selected`. `None` asks for the proxy history's menu.
    pub fn contents_menu(&self, le: &Arc<LogEntry>, selected: &[Arc<LogEntry>]) -> Option<Vec<TargetMenuItem>> {
        let mut menu = self.node_menu(self.node_of(le)?);
        let m = self.model.lock();
        // The menu is about all there is at that place, but a finding is shown by the rows chosen alone.
        for one in &mut menu {
            if let TargetMenuItem::Item { enabled, action: TargetAction::SendTo(tool, about), .. } = one
                && tool == MessageActions::FINDINGS
            {
                *about = selected.iter().filter(|e| !m.site_map.is_linked(e) && e.has_request()).cloned().collect();
                *enabled = !about.is_empty();
            }
        }
        drop(m);
        Some(menu)
    }

    pub fn many_menu(&self, keys: &[NodeKey]) -> Vec<TargetMenuItem> {
        let Some(ctx) = self.ctx() else { return Vec::new() };
        let m = self.model.lock();
        let places: Vec<TargetPlace> = keys.iter().filter_map(|&k| place(&m.site_map, k)).collect();
        let mut v = vec![TargetMenuItem::Label(format!("{} items selected", keys.len())), TargetMenuItem::Separator];
        let mut seen = HashSet::new();
        let ents: Vec<Arc<LogEntry>> = keys.iter().flat_map(|&k| m.site_map.entries(k)).filter(|e| seen.insert(Arc::as_ptr(e))).cloned().collect();
        let requested: Vec<Arc<LogEntry>> = ents.iter().filter(|e| !m.site_map.is_linked(e) && e.has_request()).cloned().collect();
        let some = !requested.is_empty();
        v.extend(exchange_rows(&ctx, &requested, &requested));
        v.push(item("Add to scope", true, TargetAction::AddToScope(places.clone())));
        v.push(item("Remove from scope", true, TargetAction::RemoveFromScope(places)));
        v.push(TargetMenuItem::Separator);
        v.push(item("Delete selected items", true, TargetAction::DeleteNodes(keys.to_vec())));
        v.push(item("Copy URLs in selected items", true, TargetAction::CopyUrls(ents)));
        v.push(item("Save selected items", some, TargetAction::SaveItems(requested)));
        v
    }

    pub fn node_menu(&self, key: NodeKey) -> Vec<TargetMenuItem> {
        let Some(ctx) = self.ctx() else { return Vec::new() };
        let m = self.model.lock();
        let Some(node) = m.site_map.node(key) else { return Vec::new() };
        let svc = node.service.clone();
        let address = if node.is_host {
            format!("{}/", svc.as_ref().map(HttpService::url).unwrap_or_default())
        } else {
            match &node.entry {
                Some(e) if node.children.is_empty() => e.url(),
                _ => node.path.clone(),
            }
        };
        let mut v = vec![TargetMenuItem::Heading { text: truncate(&address, 60), secure: svc.as_ref().map(HttpService::secure) }, TargetMenuItem::Separator];
        let ents: Vec<Arc<LogEntry>> = node.entries().cloned().collect();
        let requested: Vec<Arc<LogEntry>> = ents.iter().filter(|e| !m.site_map.is_linked(e) && e.has_request()).cloned().collect();
        let le = node.entry.clone();
        let single = le.is_some() && node.children.is_empty();
        v.extend(exchange_rows(&ctx, if single { le.as_slice() } else { &requested }, &requested));
        // One item that reads as the opposite of the node's state.
        let here: Vec<TargetPlace> = place(&m.site_map, key).into_iter().collect();
        let in_scope = svc.as_ref().is_some_and(|s| ctx.scope().is_in_scope(s, Some(if node.is_host { "/" } else { node.path.as_str() })));
        v.push(if in_scope { item("Remove from scope", true, TargetAction::RemoveFromScope(here)) } else { item("Add to scope", true, TargetAction::AddToScope(here)) });
        v.push(TargetMenuItem::Separator);
        let word = if node.is_host { "host" } else { "branch" };
        v.push(item("Expand branch", true, TargetAction::ExpandBranch));
        v.push(item("Expand requested items", true, TargetAction::ExpandRequested(key)));
        v.push(TargetMenuItem::Separator);
        let sinks = ctx.sink_names();
        if let (true, Some(le)) = (single, &le) {
            for tool in sinks.iter().filter(|t| !MessageActions::EXCHANGE.contains(&t.as_str())) {
                v.push(item(&MessageActions::send_label(tool), true, TargetAction::SendTo(tool.clone(), vec![le.clone()])));
            }
            if le.response().is_some() {
                v.push(item("Show response in browser", true, TargetAction::ShowResponseInBrowser(le.clone())));
            }
            if le.request().is_some() {
                v.push(item("Request in browser", true, TargetAction::RequestInBrowser(le.clone())));
            }
            v.push(TargetMenuItem::Separator);
        } else if let Some(svc) = svc.as_ref().filter(|_| sinks.iter().any(|t| t == MessageActions::CRAWLER)) {
            let start = le.clone().unwrap_or_else(|| Arc::new(LogEntry::link(svc.clone(), link_request(svc, if node.is_host { "/" } else { &node.path }))));
            v.push(item(MessageActions::CRAWL, true, TargetAction::SendTo(MessageActions::CRAWLER.into(), vec![start])));
            v.push(TargetMenuItem::Separator);
        }
        v.push(item(&format!("Delete {}", if single { "item" } else { word }), true, TargetAction::DeleteNode(key)));
        match (single, &le) {
            (true, Some(le)) => {
                v.push(item("Copy URL", true, TargetAction::CopyUrl(le.clone())));
                if le.request().is_some() {
                    v.push(item("Copy as curl command (bash)", true, TargetAction::CopyCurl(le.clone())));
                }
                v.push(item("Copy links", le.response().is_some(), TargetAction::CopyLinks(le.clone())));
                v.push(item("Save item", true, TargetAction::SaveItems(vec![le.clone()])));
            }
            _ => {
                let some = !requested.is_empty();
                v.push(item(&format!("Copy URLs in this {word}"), !ents.is_empty(), TargetAction::CopyUrls(ents.clone())));
                v.push(item(&format!("Copy links in this {word}"), some, TargetAction::CopyLinksIn(ents.clone())));
                v.push(item("Save items", some, TargetAction::SaveItems(requested)));
            }
        }
        v.push(TargetMenuItem::Separator);
        let modes = Self::VIEW_MODES.iter().enumerate();
        let view = modes.map(|(i, l)| TargetMenuItem::Item { label: (*l).to_string(), enabled: true, action: TargetAction::View(i) }).collect();
        v.push(TargetMenuItem::Submenu { label: "View".into(), items: view });
        v.push(item("Show new site map window", true, TargetAction::NewWindow));
        v.push(TargetMenuItem::Separator);
        v.push(item("Site map documentation", true, TargetAction::Documentation));
        v
    }

    /// Returns what is left for the UI.
    pub fn perform(&self, a: TargetAction) -> Option<TargetEffect> {
        let ctx = self.ctx()?;
        match a {
            TargetAction::AddToScope(places) => {
                for p in &places {
                    ctx.scope().include_url(&p.service, Some(p.path.as_str()), p.is_host);
                }
                ctx.scope_changed();
                None
            }
            TargetAction::RemoveFromScope(places) => {
                for p in &places {
                    ctx.scope().remove_url(&p.service, Some(p.path.as_str()), p.is_host);
                }
                ctx.scope_changed();
                None
            }
            TargetAction::ExpandBranch => Some(TargetEffect::ExpandBranch),
            TargetAction::ExpandRequested(k) => Some(TargetEffect::Expand(self.expand_requested(k))),
            TargetAction::SendTo(tool, es) => {
                MessageActions::send_entries(&ctx, &tool, &es);
                None
            }
            TargetAction::ShowResponseInBrowser(e) => Some(TargetEffect::ShowResponseInBrowser(e)),
            TargetAction::RequestInBrowser(e) => Some(TargetEffect::RequestInBrowser(e)),
            TargetAction::DeleteNode(k) => {
                self.delete_nodes(&[k], &ctx);
                None
            }
            TargetAction::DeleteNodes(keys) => {
                self.delete_nodes(&keys, &ctx);
                None
            }
            TargetAction::CopyUrl(e) => Some(TargetEffect::Clip(e.url())),
            TargetAction::CopyCurl(e) => Some(TargetEffect::Clip(e.request().map(|r| MessageActions::curl(Some(e.service()), &r)).unwrap_or_default())),
            TargetAction::CopyLinks(e) => Some(TargetEffect::Clip(e.response().map(|r| MessageActions::links_in(&r, &e.url())).unwrap_or_default())),
            TargetAction::CopyUrls(ents) => {
                let all: String = ents.iter().map(|e| format!("{}\n", e.url())).collect();
                Some(TargetEffect::Clip(Bytes::trim(&all).to_string()))
            }
            TargetAction::CopyLinksIn(ents) => {
                let mut found: IndexSet<String> = IndexSet::new();
                for e in &ents {
                    let Some(r) = e.response() else { continue };
                    let t = MessageActions::links_in(&r, &e.url());
                    if !t.is_empty() {
                        found.extend(split_rows(&t, "\n").into_iter().map(String::from));
                    }
                }
                Some(TargetEffect::Clip(found.into_iter().collect::<Vec<_>>().join("\n")))
            }
            TargetAction::SaveItems(es) => Some(TargetEffect::SaveItemsDialog(es)),
            TargetAction::View(mode) => Some(TargetEffect::ViewMode(mode)),
            TargetAction::NewWindow => Some(TargetEffect::NewWindow),
            TargetAction::Documentation => Some(TargetEffect::OpenUrl(format!("{}#readme", Unbuilt::PROJECT_URL))),
        }
    }

    /// Each node leaves the map with what is under it; its items are marked so they stay out when the
    /// project is opened again.
    fn delete_nodes(&self, keys: &[NodeKey], ctx: &SuiteContext) {
        let (any, gone) = {
            let mut m = self.model.lock();
            let mut any = false;
            let mut gone = Vec::new();
            for &k in keys {
                let mut these: Vec<Arc<LogEntry>> = m.site_map.entries(k).cloned().collect();
                these.extend(m.site_map.node(k).and_then(|n| n.entry.clone()));
                if m.site_map.remove(k) {
                    any = true;
                    gone.extend(these);
                }
            }
            (any, gone)
        };
        if !any {
            return;
        }
        // The map holds only the latest request of each URL; every earlier one in the history is marked
        // too, or a reopen would bring it back. The history keeps its records, with the flag persisted.
        let urls: HashSet<(String, String)> = gone.iter().map(|e| (e.service().url(), SiteMap::key(e))).collect();
        for e in ctx.store().all() {
            if e.off_site_map() || !e.has_request() || !urls.contains(&(e.service().url(), SiteMap::key(&e))) {
                continue;
            }
            e.set_off_site_map(true);
            ctx.store().updated(&e);
        }
        self.locked(|t, m, out| t.rebuild_tree(m, out));
    }
}

impl ToolModule for TargetTool {
    fn name(&self) -> String {
        Self::NAME.into()
    }

    fn init(&self, ctx: &Arc<SuiteContext>) {
        *self.ctx.write() = Arc::downgrade(ctx);
        let hook = Arc::new(Hook(self.me.clone()));
        let hooks = Hooks { site_map: hook.clone(), scope: hook };
        ctx.add_site_map_listener(hooks.site_map.clone());
        ctx.add_scope_listener(hooks.scope.clone());
        *self.hooks.lock() = Some(hooks);
    }

    fn shutdown(&self) {
        self.close();
    }

    /// The filter travels with the project.
    fn save_state(&self) -> Option<Value> {
        serde_json::to_value(self.model.lock().filter.clone()).ok()
    }

    /// Anything but a saved filter is ignored.
    fn restore_state(&self, state: Value) {
        let Ok(mut f) = serde_json::from_value::<HistoryFilter>(state) else { return };
        f.scope = self.ctx().map(|c| c.scope().clone());
        self.locked(|t, m, out| {
            m.filter = f;
            out.push(TargetEvent::Filter);
            t.apply_items_filter(m, out);
        });
    }
}

/// Holds the tool weakly: the context outlives a secondary window.
struct Hook(Weak<TargetTool>);

impl SiteMapListener for Hook {
    fn site_map_changed(&self, e: &Arc<LogEntry>) {
        if let Some(t) = self.0.upgrade() {
            t.site_map_changed(e);
        }
    }

    fn site_map_reloaded(&self, all: &[Arc<LogEntry>]) {
        if let Some(t) = self.0.upgrade() {
            t.pending.lock().clear();
            t.reload_site_map(all);
        }
    }
}

impl ScopeListener for Hook {
    fn scope_changed(&self) {
        if let Some(t) = self.0.upgrade() {
            t.scope_changed();
        }
    }
}

/// `HH:mm:ss d MMM yyyy` in local time.
pub fn stamp(ms: i64) -> String {
    use chrono::TimeZone;
    match chrono::Local.timestamp_millis_opt(ms) {
        chrono::LocalResult::Single(t) | chrono::LocalResult::Ambiguous(t, _) => t.format("%H:%M:%S %-d %b %Y").to_string(),
        chrono::LocalResult::None => String::new(),
    }
}

fn host_port(svc: &HttpService) -> String {
    if svc.default_port() { svc.host().to_string() } else { format!("{}:{}", svc.host(), svc.port()) }
}

fn link_request(svc: &HttpService, path: &str) -> HttpMessage {
    HttpMessage::new(Bytes::bytes(&format!("GET {path} HTTP/1.1\r\nHost: {}\r\n\r\n", host_port(svc))))
}

fn item(label: &str, enabled: bool, action: TargetAction) -> TargetMenuItem {
    TargetMenuItem::Item { label: sentence(label), enabled, action }
}

/// The first rows of a menu, for the tools that take whole exchanges: about `entries` for the agent, for a finding about those of
/// them that were `requested`, and else about all that was.
fn exchange_rows(ctx: &SuiteContext, entries: &[Arc<LogEntry>], requested: &[Arc<LogEntry>]) -> Vec<TargetMenuItem> {
    let sinks = ctx.sink_names();
    let row = |t: &str| {
        let about = match t {
            MessageActions::AGENT => entries.to_vec(),
            MessageActions::FINDINGS => entries.iter().filter(|e| requested.iter().any(|r| Arc::ptr_eq(e, r))).cloned().collect(),
            _ => requested.to_vec(),
        };
        item(&MessageActions::send_label(t), !about.is_empty(), TargetAction::SendTo(t.into(), about))
    };
    let mut rows: Vec<_> = MessageActions::EXCHANGE.into_iter().filter(|t| sinks.iter().any(|s| s == t)).map(row).collect();
    if !rows.is_empty() {
        rows.push(TargetMenuItem::Separator);
    }
    rows
}

fn place(map: &SiteMap, k: NodeKey) -> Option<TargetPlace> {
    let n = map.node(k)?;
    Some(TargetPlace { service: n.service.clone()?, path: n.path.clone(), is_host: n.is_host })
}
