//! A tree whose selection is a band across the whole pane. The root is not shown: the roots given
//! are the top-level rows.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;
use std::time::Instant;

use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::*;
use rustsuite_core::ui::TypeAhead;

use crate::glyphs::{Cap, Glyph, Join};
use crate::theme::{Palette, palette, recolour};
use crate::ui::{self, UiFont as _};

/// `id` is unique in the tree.
#[derive(Clone)]
pub struct TreeNode {
    pub id: SharedString,
    pub text: SharedString,
    pub icon: Option<Glyph>,
    pub color: Option<Hsla>,
    pub children: Vec<TreeNode>,
    /// The palette on show when `color` was given.
    made: &'static Palette,
}

impl TreeNode {
    pub fn new(id: impl Into<SharedString>, text: impl Into<SharedString>) -> Self {
        TreeNode { id: id.into(), text: text.into(), icon: None, color: None, children: Vec::new(), made: palette() }
    }

    /// In the theme on show, whichever theme the colour was given in.
    pub fn text_color(&self) -> Hsla {
        self.color.map_or(palette().text, |c| recolour(c, self.made))
    }

    pub fn icon(mut self, icon: Glyph) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn color(mut self, color: Hsla) -> Self {
        self.color = Some(color);
        self.made = palette();
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = TreeNode>) -> Self {
        self.children.extend(children);
        self
    }
}

pub struct SelectionChanged;

type Menu = Rc<dyn Fn(&SharedString, PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu>;

struct Row {
    id: SharedString,
    path: Vec<usize>,
    /// 1 for a top-level row.
    depth: usize,
    leaf: bool,
    open: bool,
    parent: Option<usize>,
    /// The row before this one under the same parent.
    prev: Option<usize>,
    /// The connector lines crossing this row: x, top and height within it.
    pieces: Vec<(f32, f32, f32)>,
}

pub struct RowTree {
    roots: Vec<TreeNode>,
    paths: HashMap<SharedString, Vec<usize>>,
    rows: Vec<Row>,
    expanded: HashSet<SharedString>,
    selection: Vec<SharedString>,
    anchor: Option<SharedString>,
    lead: Option<SharedString>,
    single: bool,
    connectors: bool,
    row_height: f32,
    indents: (f32, f32),
    band: (f32, f32),
    insets: (f32, f32, f32, f32),
    background: Option<(Hsla, &'static Palette)>,
    menu: Option<Menu>,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
    typed: TypeAhead,
}

impl EventEmitter<SelectionChanged> for RowTree {}

impl Focusable for RowTree {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn handle(open: bool) -> Glyph {
    Glyph::new(if open { "rowtree-open" } else { "rowtree-closed" }, 8.0, 8.0, palette().text, move |g| {
        g.stroke(1.2, Cap::Round, Join::Round);
        if open {
            g.poly(&[(0.6, 2.6), (4.0, 5.3), (7.4, 2.6)], false, false);
        } else {
            g.poly(&[(2.6, 0.6), (5.3, 4.0), (2.6, 7.4)], false, false);
        }
    })
}

impl RowTree {
    pub fn new(cx: &mut App) -> Self {
        RowTree {
            roots: Vec::new(),
            paths: HashMap::new(),
            rows: Vec::new(),
            expanded: HashSet::new(),
            selection: Vec::new(),
            anchor: None,
            lead: None,
            single: false,
            connectors: false,
            row_height: 24.0,
            indents: (11.0, 11.0),
            band: (5.0, 5.0),
            insets: (5.0, 15.0, 5.0, 5.0),
            background: None,
            menu: None,
            focus: cx.focus_handle().tab_stop(true),
            scroll: UniformListScrollHandle::new(),
            typed: TypeAhead::default(),
        }
    }

    /// Join each row to its parent with thin lines, in 27px rows; a leaf gets a ring in place of
    /// the handle.
    pub fn connectors(mut self, on: bool) -> Self {
        self.connectors = on;
        self.row_height = if on { 27.0 } else { 24.0 };
        self.indents = if on { (13.0, 14.0) } else { (11.0, 11.0) };
        self.rebuild();
        self
    }

    pub fn row_height(mut self, height: f32) -> Self {
        self.row_height = height;
        self.rebuild();
        self
    }

    /// From a level to its handle, and from the handle to the label.
    pub fn indents(mut self, left: f32, right: f32) -> Self {
        self.indents = (left, right);
        self.rebuild();
        self
    }

    /// How far the selection band stops short of each side.
    pub fn band(mut self, left: f32, right: f32) -> Self {
        self.band = (left, right);
        self
    }

    pub fn insets(mut self, top: f32, left: f32, bottom: f32, right: f32) -> Self {
        self.insets = (top, left, bottom, right);
        self.rebuild();
        self
    }

    pub fn background(mut self, color: Hsla) -> Self {
        self.background = Some((color, palette()));
        self
    }

    /// The colour behind the rows, in the theme on show.
    pub fn fill(&self) -> Hsla {
        self.background.map_or(palette().bg, |(c, made)| recolour(c, made))
    }

    pub fn single_selection(mut self) -> Self {
        self.single = true;
        self
    }

    /// Built for the row clicked. A right-click outside the selection selects that row first; one
    /// inside it keeps the selection.
    pub fn context_menu(mut self, menu: impl Fn(&SharedString, PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static) -> Self {
        self.menu = Some(Rc::new(menu));
        self
    }

    /// Rows that are still there stay selected; those open stay open, even through a set without them.
    pub fn set_roots(&mut self, roots: Vec<TreeNode>, cx: &mut Context<Self>) {
        fn index(nodes: &[TreeNode], path: &mut Vec<usize>, out: &mut HashMap<SharedString, Vec<usize>>) {
            for (i, n) in nodes.iter().enumerate() {
                path.push(i);
                out.insert(n.id.clone(), path.clone());
                index(&n.children, path, out);
                path.pop();
            }
        }
        self.roots = roots;
        self.paths.clear();
        index(&self.roots, &mut Vec::new(), &mut self.paths);
        let paths = &self.paths;
        let kept: Vec<SharedString> = self.selection.iter().filter(|id| paths.contains_key(*id)).cloned().collect();
        for end in [&mut self.anchor, &mut self.lead] {
            if end.as_ref().is_some_and(|id| !paths.contains_key(id)) {
                *end = None;
            }
        }
        self.rebuild();
        self.change_selection(kept, cx);
    }

    pub fn roots(&self) -> &[TreeNode] {
        &self.roots
    }

    pub fn node(&self, id: &str) -> Option<&TreeNode> {
        self.paths.get(id).map(|p| self.node_at(p))
    }

    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    pub fn visible(&self) -> impl Iterator<Item = &SharedString> {
        self.rows.iter().map(|r| &r.id)
    }

    /// Opens the nodes above it too.
    pub fn expand(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(path) = self.paths.get(id).cloned() else { return };
        for n in 1..=path.len() {
            let node = self.node_at(&path[..n]);
            if !node.children.is_empty() {
                self.expanded.insert(node.id.clone());
            }
        }
        self.rebuild();
        cx.notify();
    }

    /// A selected row it hides gives its selection to the row closed.
    pub fn collapse(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(path) = self.paths.get(id).cloned() else { return };
        if !self.expanded.remove(id) {
            return;
        }
        let paths = &self.paths;
        let under = |s: &SharedString| paths.get(s).is_some_and(|p| p.len() > path.len() && p.starts_with(&path));
        if self.selection.iter().any(under) {
            let mut sel: Vec<SharedString> = self.selection.iter().filter(|s| !under(s)).cloned().collect();
            let id = SharedString::from(id.to_string());
            if !sel.contains(&id) {
                sel.push(id.clone());
            }
            self.anchor = Some(id.clone());
            self.lead = Some(id);
            self.rebuild();
            self.change_selection(sel, cx);
        } else {
            self.rebuild();
            cx.notify();
        }
    }

    pub fn expand_all(&mut self, cx: &mut Context<Self>) {
        fn walk(nodes: &[TreeNode], out: &mut HashSet<SharedString>) {
            for n in nodes.iter().filter(|n| !n.children.is_empty()) {
                out.insert(n.id.clone());
                walk(&n.children, out);
            }
        }
        walk(&self.roots, &mut self.expanded);
        self.rebuild();
        cx.notify();
    }

    /// In the order they were selected.
    pub fn selection(&self) -> &[SharedString] {
        &self.selection
    }

    /// The row most recently selected.
    pub fn selected(&self) -> Option<&SharedString> {
        self.lead.as_ref().filter(|l| self.selection.contains(l)).or(self.selection.last())
    }

    pub fn is_selected(&self, id: &str) -> bool {
        self.selection.iter().any(|s| s == id)
    }

    /// Opens what is above them.
    pub fn set_selection(&mut self, ids: Vec<SharedString>, cx: &mut Context<Self>) {
        let ids: Vec<SharedString> = ids.into_iter().filter(|id| self.paths.contains_key(id)).collect();
        for id in &ids {
            if let Some(path) = self.paths.get(id).cloned() {
                for n in 1..path.len() {
                    let parent = self.node_at(&path[..n]).id.clone();
                    self.expanded.insert(parent);
                }
            }
        }
        self.rebuild();
        self.anchor = ids.last().cloned();
        self.lead = ids.last().cloned();
        self.change_selection(ids, cx);
    }

    pub fn select_row(&mut self, row: usize, cx: &mut Context<Self>) {
        if let Some(id) = self.rows.get(row).map(|r| r.id.clone()) {
            self.select_only(id, cx);
        }
    }

    pub fn clear_selection(&mut self, cx: &mut Context<Self>) {
        self.change_selection(Vec::new(), cx);
    }

    fn node_at(&self, path: &[usize]) -> &TreeNode {
        let mut node = &self.roots[path[0]];
        for &i in &path[1..] {
            node = &node.children[i];
        }
        node
    }

    fn row_of(&self, id: &str) -> Option<usize> {
        self.rows.iter().position(|r| r.id == id)
    }

    fn rebuild(&mut self) {
        fn walk(nodes: &[TreeNode], path: &mut Vec<usize>, depth: usize, parent: Option<usize>, expanded: &HashSet<SharedString>, rows: &mut Vec<Row>) {
            let mut prev = None;
            for (i, n) in nodes.iter().enumerate() {
                path.push(i);
                let leaf = n.children.is_empty();
                let open = !leaf && expanded.contains(&n.id);
                let ix = rows.len();
                rows.push(Row { id: n.id.clone(), path: path.clone(), depth, leaf, open, parent, prev, pieces: Vec::new() });
                if open {
                    walk(&n.children, path, depth + 1, Some(ix), expanded, rows);
                }
                prev = Some(ix);
                path.pop();
            }
        }
        let mut rows = Vec::new();
        walk(&self.roots, &mut Vec::new(), 1, None, &self.expanded, &mut rows);
        self.rows = rows;
        if !self.connectors {
            return;
        }
        // Each child draws the piece of its parent's line from the row above it at its level (or
        // from just under the parent) down to its own middle; the pieces are cut at the rows they
        // cross so that a row drawn alone still shows the lines through it.
        let h = self.row_height;
        let mid = |row: usize| row as f32 * h + h / 2.0;
        let mut segments = Vec::new();
        for (i, r) in self.rows.iter().enumerate() {
            let Some(p) = r.parent else { continue };
            let trunk = self.handle_x(r.depth - 1) - 12.0;
            let from = mid(p) + 4.0;
            let prev = r.prev.map_or(from, |s| mid(s) + if self.rows[s].leaf { 3.0 } else { 0.0 });
            segments.push((trunk, from.max(prev) - 0.5, mid(i) + 0.5));
        }
        for (x, y0, y1) in segments {
            let first = (y0 / h).floor().max(0.0) as usize;
            let last = ((y1 / h).ceil() as usize).min(self.rows.len());
            for (k, row) in self.rows.iter_mut().enumerate().take(last).skip(first) {
                let (top, bottom) = (y0.max(k as f32 * h), y1.min((k + 1) as f32 * h));
                if bottom > top {
                    row.pieces.push((x, top - k as f32 * h, bottom - top));
                }
            }
        }
    }

    /// Where the arrow is, or where one would be.
    fn handle_x(&self, depth: usize) -> f32 {
        self.label_x(depth) - self.indents.1 + 1.0
    }

    fn label_x(&self, depth: usize) -> f32 {
        self.insets.1 + (self.indents.0 + self.indents.1) * depth as f32
    }

    fn change_selection(&mut self, mut sel: Vec<SharedString>, cx: &mut Context<Self>) {
        if self.single && sel.len() > 1 {
            sel.drain(..sel.len() - 1);
        }
        if sel != self.selection {
            self.selection = sel;
            cx.emit(SelectionChanged);
        }
        cx.notify();
    }

    fn select_only(&mut self, id: SharedString, cx: &mut Context<Self>) {
        self.anchor = Some(id.clone());
        self.lead = Some(id.clone());
        self.change_selection(vec![id], cx);
    }

    fn add(&mut self, id: SharedString, cx: &mut Context<Self>) {
        let mut sel = self.selection.clone();
        if !sel.contains(&id) {
            sel.push(id.clone());
        }
        self.anchor = Some(id.clone());
        self.lead = Some(id);
        self.change_selection(sel, cx);
    }

    /// Selects from the anchor to `row`; `keep` adds to the selection.
    fn extend_to(&mut self, row: usize, keep: bool, cx: &mut Context<Self>) {
        let Some(anchor) = self.anchor.clone().and_then(|a| self.row_of(&a)).filter(|_| !self.single) else {
            let id = self.rows[row].id.clone();
            return self.select_only(id, cx);
        };
        let span: Vec<SharedString> = (anchor.min(row)..=anchor.max(row)).map(|i| self.rows[i].id.clone()).collect();
        let sel = if !keep {
            span
        } else if self.is_selected(&self.rows[anchor].id) {
            let mut sel = self.selection.clone();
            sel.extend(span.into_iter().filter(|id| !self.selection.contains(id)));
            sel
        } else {
            let mut sel: Vec<SharedString> = self.selection.iter().filter(|id| !span.contains(id)).cloned().collect();
            sel.push(self.rows[row].id.clone());
            sel
        };
        self.lead = Some(self.rows[row].id.clone());
        self.change_selection(sel, cx);
    }

    fn toggle(&mut self, row: usize, cx: &mut Context<Self>) {
        let r = &self.rows[row];
        if r.leaf {
            return;
        }
        let id = r.id.clone();
        if r.open { self.collapse(&id, cx) } else { self.expand(&id, cx) }
    }

    fn press_label(&mut self, row: usize, e: &MouseDownEvent, cx: &mut Context<Self>) {
        let id = self.rows[row].id.clone();
        let toggle = e.modifiers.secondary(cx);
        if e.modifiers.shift {
            self.extend_to(row, toggle, cx);
        } else if toggle {
            if self.is_selected(&id) {
                let sel = self.selection.iter().filter(|s| **s != id).cloned().collect();
                self.anchor = Some(id.clone());
                self.lead = Some(id);
                self.change_selection(sel, cx);
            } else {
                self.add(id, cx);
            }
        } else {
            self.select_only(id, cx);
            if e.click_count.is_multiple_of(2) {
                self.toggle(row, cx);
            }
        }
    }

    /// A press on a row beyond its label.
    fn press_row(&mut self, row: usize, e: &MouseDownEvent, cx: &mut Context<Self>) {
        let id = self.rows[row].id.clone();
        if e.modifiers.control || (cfg!(target_os = "macos") && e.modifiers.platform) { self.add(id, cx) } else { self.select_only(id, cx) }
    }

    fn on_key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let n = self.rows.len();
        if n == 0 {
            return;
        }
        let m = e.keystroke.modifiers;
        let lead = self.lead.clone().and_then(|l| self.row_of(&l));
        let page = {
            let height = f32::from(self.scroll.0.borrow().base_handle.bounds().size.height);
            ((height / self.row_height).floor() as usize).max(1)
        };
        let target = match e.keystroke.key.as_str() {
            "up" => lead.map_or(n - 1, |l| l.saturating_sub(1)),
            "down" => lead.map_or(0, |l| (l + 1).min(n - 1)),
            "home" => 0,
            "end" => n - 1,
            "pageup" => lead.map_or(0, |l| l.saturating_sub(page)),
            "pagedown" => lead.map_or(0, |l| (l + page).min(n - 1)),
            "left" | "right" => {
                if let Some(l) = lead {
                    self.traverse(l, e.keystroke.key == "right", cx);
                }
                cx.stop_propagation();
                return;
            }
            "a" if m.secondary(cx) => {
                if !self.single {
                    let all = self.rows.iter().map(|r| r.id.clone()).collect();
                    self.change_selection(all, cx);
                }
                cx.stop_propagation();
                return;
            }
            _ => {
                if let Some(c) = e.keystroke.key_char.clone()
                    && !m.control
                    && !m.platform
                    && !m.alt
                    && !c.chars().any(char::is_control)
                {
                    self.type_ahead(&c, lead, cx);
                }
                return;
            }
        };
        if m.shift {
            self.extend_to(target, false, cx);
        } else {
            let id = self.rows[target].id.clone();
            self.select_only(id, cx);
        }
        self.scroll.scroll_to_item(target, ScrollStrategy::Nearest);
        cx.stop_propagation();
    }

    /// Left closes an open branch, else goes to the parent; right opens a closed branch, else goes
    /// to its first child.
    fn traverse(&mut self, lead: usize, right: bool, cx: &mut Context<Self>) {
        let r = &self.rows[lead];
        let target = if right {
            if r.leaf {
                None
            } else if !r.open {
                self.toggle(lead, cx);
                None
            } else {
                Some((lead + 1).min(self.rows.len() - 1))
            }
        } else if !r.leaf && r.open {
            self.toggle(lead, cx);
            None
        } else {
            r.parent
        };
        if let Some(t) = target {
            let id = self.rows[t].id.clone();
            self.select_only(id, cx);
            self.scroll.scroll_to_item(t, ScrollStrategy::Nearest);
        }
    }

    fn type_ahead(&mut self, c: &str, lead: Option<usize>, cx: &mut Context<Self>) {
        let names: Vec<SharedString> = self.rows.iter().map(|r| self.node_at(&r.path).text.clone()).collect();
        let names: Vec<&str> = names.iter().map(|n| n.as_str()).collect();
        if let Some(row) = self.typed.next(c, Instant::now(), lead, &names) {
            let id = self.rows[row].id.clone();
            self.select_only(id, cx);
            self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        }
    }

    fn render_row(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let p = palette();
        let h = self.row_height;
        let r = &self.rows[ix];
        let node = self.node_at(&r.path);
        let selected = self.is_selected(&r.id);
        let x = self.label_x(r.depth);
        let hx = self.handle_x(r.depth);
        let cy = h / 2.0;
        let line = |x: f32, y: f32, w: f32, hh: f32| div().absolute().left(px(x)).top(px(y)).w(px(w)).h(px(hh)).bg(p.surface_3);
        let ring = |x: f32, y: f32, c: Hsla| div().absolute().left(px(x)).top(px(y)).size(px(7.)).rounded_full().border_1().border_color(c);

        let mut el = div().id(ix).relative().w_full().h(px(h));
        if selected {
            el = el.child(div().absolute().left(px(self.band.0)).right(px(self.band.1)).top_0().h(px(h)).rounded(px(5.)).bg(p.accent_light));
        }
        if self.connectors {
            el = el.children(r.pieces.iter().map(|&(px_, top, hh)| line(px_, top, 1.0, hh)));
            if r.parent.is_some() {
                let trunk = self.handle_x(r.depth - 1) - 12.0;
                let end = hx - if r.leaf { 4.0 } else { 7.0 };
                el = el.child(line(trunk, cy - 0.5, end + 0.5 - trunk, 1.0));
                if r.leaf {
                    el = el.child(ring(hx - 3.5, cy - 3.5, p.muted));
                }
            } else {
                let trunk = hx - 12.0;
                el = el.child(if selected {
                    div().absolute().left(px(trunk - 2.5)).top(px(cy - 3.0)).size(px(6.)).rounded_full().bg(p.control)
                } else {
                    ring(trunk - 3.0, cy - 3.5, p.muted)
                });
            }
        }

        // The label is 3px wider than its content.
        let text_w = ui::text_width(&node.text, ui::font_size(), false, cx);
        let icon_w = node.icon.as_ref().map_or(0.0, |g| g.width() + 2.0);
        let label_w = icon_w + text_w + 3.0;
        let color = if selected { p.text } else { node.text_color() };
        let label = div()
            .absolute()
            .left(px(x))
            .top_0()
            .w(px(label_w))
            .h(px(h))
            .flex()
            .items_center()
            .whitespace_nowrap()
            .plain_font()
            .text_color(color)
            .children(node.icon.clone().map(|g| div().flex_none().mr(px(2.)).child(g)))
            .child(crate::ui::text(node.text.clone()))
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &MouseDownEvent, _, cx| this.press_label(ix, e, cx)));
        let beyond = div()
            .absolute()
            .left(px(x + label_w))
            .right_0()
            .top_0()
            .h(px(h))
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &MouseDownEvent, _, cx| this.press_row(ix, e, cx)));
        el = el.child(label).child(beyond);
        if !r.leaf {
            el = el
                .child(div().absolute().left(px(hx - 4.0)).top(px((h / 2.0).floor() - 4.0)).child(handle(r.open)))
                .child(div().absolute().left(px(hx - 4.0)).w(px(8.)).top_0().h(px(h)).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| this.toggle(ix, cx))));
        }
        match self.menu.clone() {
            Some(menu) => {
                let (tree, id) = (cx.entity().downgrade(), r.id.clone());
                el.context_menu(move |m, window, cx| {
                    if let Some(tree) = tree.upgrade() {
                        tree.update(cx, |t, cx| {
                            if !t.is_selected(&id) {
                                t.select_only(id.clone(), cx);
                            }
                        });
                    }
                    menu(&id, m, window, cx)
                })
                .into_any_element()
            }
            None => el.into_any_element(),
        }
    }
}

impl Render for RowTree {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (top, _, bottom, _) = self.insets;
        let list = uniform_list("row-tree-rows", self.rows.len(), cx.processor(|this, range: Range<usize>, _, cx| range.map(|ix| this.render_row(ix, cx)).collect::<Vec<_>>()))
            .track_scroll(&self.scroll)
            .size_full()
            .pt(px(top))
            .pb(px(bottom));
        div()
            .id("row-tree")
            .track_focus(&self.focus)
            .focus_visible(|s| ui::focus_ring(s, true))
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.focus.focus(window, cx)))
            .relative()
            .size_full()
            .bg(self.fill())
            .child(list)
            .vertical_scrollbar(&self.scroll)
    }
}
