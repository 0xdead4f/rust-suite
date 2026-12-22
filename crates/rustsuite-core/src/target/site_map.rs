//! A deduplicated structural view of observed traffic: one entry per method and URL, where a repeated
//! request updates the entry in place. Nodes live in an arena, and the key of a removed one reads as
//! `None`.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use indexmap::IndexMap;

use crate::core::{HttpService, LogEntry};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeKey(u64);

#[derive(Debug)]
pub struct SiteMapNode {
    /// Segment text (`admin`), `?` + query for a query node, the service URL for a host, `""` for the root.
    pub label: String,
    pub is_host: bool,
    /// `None` only on the root.
    pub service: Option<HttpService>,
    /// `/a/b` for folders and items; a query node copies its parent's; host and root are `""`.
    pub path: String,
    /// The latest entry that ended at this node.
    pub entry: Option<Arc<LogEntry>>,
    /// Key = raw segment, or `?` + method + ` ` + query for a query child.
    pub children: IndexMap<String, NodeKey>,
    /// Key = method + ` ` + path and query: the latest exchange at or below this node.
    entry_map: IndexMap<String, Arc<LogEntry>>,
}

impl SiteMapNode {
    fn new(label: &str, is_host: bool) -> SiteMapNode {
        SiteMapNode { label: label.to_string(), is_host, service: None, path: String::new(), entry: None, children: IndexMap::new(), entry_map: IndexMap::new() }
    }

    /// Returns the exchange it replaces.
    fn put(&mut self, e: &Arc<LogEntry>) -> Option<Arc<LogEntry>> {
        self.entry_map.insert(SiteMap::key(e), e.clone())
    }

    /// The deduplicated entries at or below this node.
    pub fn entries(&self) -> impl Iterator<Item = &Arc<LogEntry>> + '_ {
        self.entry_map.values()
    }
}

impl fmt::Display for SiteMapNode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.label)
    }
}

#[derive(Debug)]
pub struct SiteMap {
    nodes: HashMap<NodeKey, SiteMapNode>,
    root: NodeKey,
    /// Items known only from a link in a response, by the entry's address; the `Arc` held keeps that
    /// address from being reused while it is in the map.
    linked: HashMap<usize, Arc<LogEntry>>,
}

impl Default for SiteMap {
    fn default() -> Self {
        Self::new()
    }
}

fn addr(e: &LogEntry) -> usize {
    std::ptr::from_ref(e) as usize
}

impl SiteMap {
    pub fn new() -> SiteMap {
        let mut nodes = HashMap::new();
        nodes.insert(NodeKey(0), SiteMapNode::new("", false));
        SiteMap { nodes, root: NodeKey(0), linked: HashMap::new() }
    }

    pub fn key(e: &LogEntry) -> String {
        format!("{} {}", e.method(), e.path_and_query())
    }

    pub fn root(&self) -> NodeKey {
        self.root
    }

    pub fn node(&self, k: NodeKey) -> Option<&SiteMapNode> {
        self.nodes.get(&k)
    }

    pub fn entries(&self, k: NodeKey) -> impl Iterator<Item = &Arc<LogEntry>> + '_ {
        self.node(k).into_iter().flat_map(SiteMapNode::entries)
    }

    pub fn is_linked(&self, e: &LogEntry) -> bool {
        self.linked.contains_key(&addr(e))
    }

    /// Never displaces a real exchange: does nothing when the URL is already under its host. Returns
    /// whether it was added.
    pub fn add_linked(&mut self, e: &Arc<LogEntry>) -> bool {
        if !e.has_request() {
            return false;
        }
        let host = self.nodes[&self.root].children.get(&e.service().url()).copied();
        if let Some(h) = host
            && self.nodes[&h].entry_map.contains_key(&Self::key(e))
        {
            return false;
        }
        self.linked.insert(addr(e), e.clone());
        self.add(e);
        true
    }

    /// Takes a node out of the map with everything under it; the folders above stay, without the items
    /// that went.
    pub fn remove(&mut self, target: NodeKey) -> bool {
        let mut above = Vec::new();
        if target == self.root || !self.path(self.root, target, &mut above) {
            return false;
        }
        let gone: HashSet<usize> = self.entries(target).chain(&self.nodes[&target].entry).map(|e| addr(e)).collect();
        let parent = above[above.len() - 1];
        let p = self.nodes.get_mut(&parent).expect("parent on the path");
        if let Some(i) = p.children.values().position(|&c| c == target) {
            p.children.shift_remove_index(i);
        }
        for a in &above {
            let a = self.nodes.get_mut(a).expect("node on the path");
            a.entry_map.retain(|_, e| !gone.contains(&addr(e)));
            a.entry.take_if(|e| gone.contains(&addr(e)));
        }
        self.linked.retain(|e, _| !gone.contains(e));
        self.drop_subtree(target);
        true
    }

    /// Fill `above` with the nodes from `from` down to the parent of `target`.
    fn path(&self, from: NodeKey, target: NodeKey, above: &mut Vec<NodeKey>) -> bool {
        above.push(from);
        for &c in self.nodes[&from].children.values() {
            if c == target || self.path(c, target, above) {
                return true;
            }
        }
        above.pop();
        false
    }

    fn drop_subtree(&mut self, k: NodeKey) {
        if let Some(n) = self.nodes.remove(&k) {
            for c in n.children.into_values() {
                self.drop_subtree(c);
            }
        }
    }

    fn child(&mut self, parent: NodeKey, key: &str, make: impl FnOnce() -> SiteMapNode) -> NodeKey {
        if let Some(&k) = self.nodes[&parent].children.get(key) {
            return k;
        }
        // Never the same in two maps: a view may still hold keys of the map this one replaced.
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let k = NodeKey(NEXT.fetch_add(1, Ordering::Relaxed));
        self.nodes.insert(k, make());
        self.nodes.get_mut(&parent).expect("parent").children.insert(key.to_string(), k);
        k
    }

    /// Records an exchange under its host, folders and item, and under a query variant when it has one.
    pub fn add(&mut self, e: &Arc<LogEntry>) {
        if !e.has_request() {
            return;
        }
        if e.off_site_map() {
            // deleted by the user; the same address requested again is a new item and returns
            return;
        }
        let svc = e.service().clone();
        let host_key = svc.url();
        let host = self.child(self.root, &host_key, || {
            let mut n = SiteMapNode::new(&svc.url(), true);
            n.service = Some(svc.clone());
            n
        });
        let before = self.nodes.get_mut(&host).expect("host").put(e);
        if let Some(b) = before
            && !Arc::ptr_eq(&b, e)
        {
            // a linked item that has now been requested
            self.linked.remove(&addr(&b));
        }

        let path = e.request_path();
        let mut cur = host;
        let mut acc = String::new();
        for p in path.split('/') {
            if p.is_empty() {
                continue;
            }
            acc.push('/');
            acc.push_str(p);
            let child = self.child(cur, p, || {
                let mut n = SiteMapNode::new(p, false);
                n.service = Some(svc.clone());
                n.path = acc.clone();
                n
            });
            self.nodes.get_mut(&child).expect("child").put(e);
            cur = child;
        }
        self.nodes.get_mut(&cur).expect("leaf").entry = Some(e.clone());

        // Each query is a node of its own, so /x?a=1 and /x?a=2 are distinct children of x.
        let query = e.request_query();
        if !query.is_empty() {
            let leaf_path = self.nodes[&cur].path.clone();
            let ckey = format!("?{} {query}", e.method());
            let pchild = self.child(cur, &ckey, || {
                let mut n = SiteMapNode::new(&format!("?{query}"), false);
                n.service = Some(svc.clone());
                n.path = leaf_path;
                n
            });
            let n = self.nodes.get_mut(&pchild).expect("query node");
            n.put(e);
            n.entry = Some(e.clone());
        }
    }

    pub fn clear(&mut self) {
        let hosts: Vec<NodeKey> = self.nodes.get_mut(&self.root).expect("root").children.drain(..).map(|(_, k)| k).collect();
        for h in hosts {
            self.drop_subtree(h);
        }
        self.linked.clear();
    }
}
