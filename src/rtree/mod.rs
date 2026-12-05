//! The R-tree family: Guttman linear and quadratic split, the R*-tree, and
//! packed trees built by Sort-Tile-Recursive or Hilbert order.

mod bulk;
mod query;
mod split;

pub use bulk::BulkMethod;
pub(crate) use query::{knn_search, Cand};
pub use query::{NearestIter, Neighbor, TraceEvent, WindowIter};

use crate::geom::{mbr_of, Coord, Rect};

/// How an overflowing node is split.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SplitKind {
    Linear,
    Quadratic,
    RStar,
}

/// Tree parameters. `min <= max / 2` is required.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Params {
    pub max: usize,
    pub min: usize,
    pub split: SplitKind,
    /// Entries removed by an R* forced reinsert (0 disables it).
    pub reinsert: usize,
}

impl Params {
    /// R*-tree with m = 40% of M and p = 30% of M, the values from the paper.
    pub fn rstar(max: usize) -> Self {
        Self::checked(max, (max * 2 / 5).max(2), SplitKind::RStar, (max * 3 / 10).max(1))
    }
    pub fn quadratic(max: usize) -> Self {
        Self::checked(max, (max * 2 / 5).max(2), SplitKind::Quadratic, 0)
    }
    pub fn linear(max: usize) -> Self {
        Self::checked(max, (max * 2 / 5).max(2), SplitKind::Linear, 0)
    }
    fn checked(max: usize, min: usize, split: SplitKind, reinsert: usize) -> Self {
        let p = Params { max, min, split, reinsert };
        p.validate();
        p
    }
    /// Panics unless `max >= 4` and `2 <= min <= max / 2`. The fields are
    /// public, so every tree checks this on construction.
    pub fn validate(&self) {
        assert!(self.max >= 4, "node capacity must be at least 4");
        assert!(self.min >= 2 && self.min <= self.max / 2, "need 2 <= min <= max / 2");
    }
}

/// A node entry: a child pointer in inner nodes, an item id in leaves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Entry<C, const D: usize> {
    pub rect: Rect<C, D>,
    pub ptr: u64,
}

#[derive(Clone, Debug)]
pub struct Node<C, const D: usize> {
    /// 0 for leaves.
    pub level: u32,
    pub entries: Vec<Entry<C, D>>,
}

pub(crate) const NO_PAGE: u32 = u32::MAX;

/// An R-tree over boxes with `u64` ids.
#[derive(Clone, Debug)]
pub struct RTree<C, const D: usize> {
    params: Params,
    pub(crate) nodes: Vec<Node<C, D>>,
    free: Vec<u32>,
    pub(crate) root: u32,
    len: usize,
    // Persistence bookkeeping: which nodes changed since the last save and
    // which page each node lives on.
    pub(crate) dirty: Vec<bool>,
    pub(crate) page_of: Vec<u32>,
    pub(crate) released_pages: Vec<u32>,
    /// Id of the paged file the page numbers refer to (0 = none).
    pub(crate) saved_to: u64,
    /// Generation of that file the page numbers belong to.
    pub(crate) saved_gen: u64,
    last_reinserts: Vec<u32>,
}

/// Per top-level insert state: which levels already had a forced reinsert.
struct InsertCtx {
    reinserted: u64,
    counts: Vec<u32>,
}

impl<C: Coord, const D: usize> RTree<C, D> {
    pub fn new(params: Params) -> Self {
        params.validate();
        let mut t = RTree {
            params,
            nodes: Vec::new(),
            free: Vec::new(),
            root: 0,
            len: 0,
            dirty: Vec::new(),
            page_of: Vec::new(),
            released_pages: Vec::new(),
            saved_to: 0,
            saved_gen: 0,
            last_reinserts: Vec::new(),
        };
        t.root = t.alloc(0);
        t
    }

    /// Rebuilds a tree from nodes read back from disk.
    pub(crate) fn from_parts(
        params: Params,
        nodes: Vec<Node<C, D>>,
        root: u32,
        len: usize,
        page_of: Vec<u32>,
        file: u64,
        generation: u64,
    ) -> Self {
        let n = nodes.len();
        RTree {
            params,
            nodes,
            free: Vec::new(),
            root,
            len,
            dirty: vec![false; n],
            page_of,
            released_pages: Vec::new(),
            saved_to: file,
            saved_gen: generation,
            last_reinserts: Vec::new(),
        }
    }

    pub fn params(&self) -> Params {
        self.params
    }
    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    pub fn height(&self) -> usize {
        self.nodes[self.root as usize].level as usize + 1
    }
    pub fn root(&self) -> u32 {
        self.root
    }
    pub fn node(&self, id: u32) -> &Node<C, D> {
        &self.nodes[id as usize]
    }
    /// Number of live nodes.
    pub fn node_count(&self) -> usize {
        self.nodes.len() - self.free.len()
    }
    /// Forced reinserts per level performed by the most recent insert.
    pub fn last_insert_reinserts(&self) -> &[u32] {
        &self.last_reinserts
    }

    pub(crate) fn alloc(&mut self, level: u32) -> u32 {
        let node = Node { level, entries: Vec::with_capacity(self.params.max + 1) };
        if let Some(id) = self.free.pop() {
            self.nodes[id as usize] = node;
            self.dirty[id as usize] = true;
            self.page_of[id as usize] = NO_PAGE;
            id
        } else {
            self.nodes.push(node);
            self.dirty.push(true);
            self.page_of.push(NO_PAGE);
            (self.nodes.len() - 1) as u32
        }
    }

    fn release(&mut self, id: u32) {
        let i = id as usize;
        self.nodes[i].entries = Vec::new();
        if self.page_of[i] != NO_PAGE {
            self.released_pages.push(self.page_of[i]);
            self.page_of[i] = NO_PAGE;
        }
        self.free.push(id);
    }

    fn touch(&mut self, id: u32) {
        self.dirty[id as usize] = true;
    }

    pub(crate) fn node_mbr(&self, id: u32) -> Option<Rect<C, D>> {
        mbr_of(self.nodes[id as usize].entries.iter().map(|e| e.rect))
    }

    /// Bounding box of everything in the tree.
    pub fn bounds(&self) -> Option<Rect<C, D>> {
        self.node_mbr(self.root)
    }

    /// Inserts a box with an id. Ids need not be unique, but `remove` takes
    /// out one matching (box, id) pair at a time. Panics on NaN coordinates.
    pub fn insert(&mut self, rect: Rect<C, D>, id: u64) {
        assert!(!rect.has_nan(), "NaN coordinate in item {id}");
        let mut ctx = InsertCtx { reinserted: 0, counts: vec![0; self.height() + 1] };
        self.insert_entry(Entry { rect, ptr: id }, 0, &mut ctx);
        self.len += 1;
        self.last_reinserts = ctx.counts;
    }

    pub fn insert_point(&mut self, p: [C; D], id: u64) {
        self.insert(Rect::point(p), id);
    }

    fn insert_entry(&mut self, e: Entry<C, D>, level: u32, ctx: &mut InsertCtx) {
        let mut path: Vec<(u32, usize)> = Vec::new();
        let mut n = self.root;
        while self.nodes[n as usize].level > level {
            let i = self.choose_subtree(n, &e.rect);
            path.push((n, i));
            n = self.nodes[n as usize].entries[i].ptr as u32;
        }
        self.nodes[n as usize].entries.push(e);
        self.touch(n);
        self.adjust_upward(n, path, ctx);
    }

    /// Walks from `n` to the root fixing overflow and bounding boxes.
    fn adjust_upward(&mut self, mut n: u32, mut path: Vec<(u32, usize)>, ctx: &mut InsertCtx) {
        loop {
            let level = self.nodes[n as usize].level;
            if self.nodes[n as usize].entries.len() > self.params.max {
                let can_reinsert =
                    self.params.reinsert > 0 && n != self.root && level < 64 && ctx.reinserted & (1 << level) == 0;
                if can_reinsert {
                    ctx.reinserted |= 1 << level;
                    if ctx.counts.len() <= level as usize {
                        ctx.counts.resize(level as usize + 1, 0);
                    }
                    ctx.counts[level as usize] += 1;
                    debug_assert!(ctx.counts[level as usize] <= 1, "forced reinsert twice at one level");
                    self.forced_reinsert(n, path, ctx);
                    return;
                }
                let sibling = self.split_node(n);
                match path.pop() {
                    None => {
                        let new_root = self.alloc(level + 1);
                        let a = self.node_mbr(n).expect("split half is non-empty");
                        let b = self.node_mbr(sibling).expect("split half is non-empty");
                        let entries = &mut self.nodes[new_root as usize].entries;
                        entries.push(Entry { rect: a, ptr: n as u64 });
                        entries.push(Entry { rect: b, ptr: sibling as u64 });
                        self.root = new_root;
                        return;
                    }
                    Some((p, i)) => {
                        let a = self.node_mbr(n).expect("split half is non-empty");
                        let b = self.node_mbr(sibling).expect("split half is non-empty");
                        let pe = &mut self.nodes[p as usize].entries;
                        pe[i].rect = a;
                        pe.push(Entry { rect: b, ptr: sibling as u64 });
                        self.touch(p);
                        n = p;
                    }
                }
            } else {
                match path.pop() {
                    None => return,
                    Some((p, i)) => {
                        let r = self.node_mbr(n).expect("non-empty node");
                        if self.nodes[p as usize].entries[i].rect != r {
                            self.nodes[p as usize].entries[i].rect = r;
                            self.touch(p);
                        }
                        n = p;
                    }
                }
            }
        }
    }

    /// R* forced reinsert: remove the entries farthest from the node centre
    /// and insert them again, nearest first ("close reinsert").
    fn forced_reinsert(&mut self, n: u32, path: Vec<(u32, usize)>, ctx: &mut InsertCtx) {
        let level = self.nodes[n as usize].level;
        let c = self.node_mbr(n).expect("non-empty").center();
        let mut entries = std::mem::take(&mut self.nodes[n as usize].entries);
        let dist = |e: &Entry<C, D>| -> f64 {
            let ec = e.rect.center();
            (0..D).map(|i| (ec[i] - c[i]) * (ec[i] - c[i])).sum()
        };
        entries.sort_by(|a, b| dist(b).total_cmp(&dist(a)).then(a.ptr.cmp(&b.ptr)));
        let p = self.params.reinsert.min(entries.len() - self.params.min);
        let mut removed: Vec<Entry<C, D>> = entries.drain(..p).collect();
        self.nodes[n as usize].entries = entries;
        self.touch(n);
        // Shrink the bounding boxes on the path before reinserting.
        let mut child = n;
        for &(pn, i) in path.iter().rev() {
            let r = self.node_mbr(child).expect("non-empty");
            self.nodes[pn as usize].entries[i].rect = r;
            self.touch(pn);
            child = pn;
        }
        removed.reverse();
        for e in removed {
            self.insert_entry(e, level, ctx);
        }
    }

    fn choose_subtree(&self, n: u32, r: &Rect<C, D>) -> usize {
        let node = &self.nodes[n as usize];
        let es = &node.entries;
        if self.params.split == SplitKind::RStar && node.level == 1 {
            // Children are leaves: least overlap enlargement.
            let mut best = 0;
            let mut best_key = (f64::INFINITY, f64::INFINITY, f64::INFINITY, f64::INFINITY);
            for (i, e) in es.iter().enumerate() {
                let grown = e.rect.union(r);
                let mut delta = 0.0;
                for (j, o) in es.iter().enumerate() {
                    if i != j {
                        delta += grown.overlap(&o.rect) - e.rect.overlap(&o.rect);
                    }
                }
                let key = (delta, grown.area() - e.rect.area(), grown.margin() - e.rect.margin(), e.rect.area());
                if key < best_key {
                    best_key = key;
                    best = i;
                }
            }
            best
        } else {
            let mut best = 0;
            let mut best_key = (f64::INFINITY, f64::INFINITY, f64::INFINITY);
            for (i, e) in es.iter().enumerate() {
                let key = (e.rect.enlargement(r), e.rect.margin_enlargement(r), e.rect.area());
                if key < best_key {
                    best_key = key;
                    best = i;
                }
            }
            best
        }
    }

    fn split_node(&mut self, n: u32) -> u32 {
        let level = self.nodes[n as usize].level;
        let entries = std::mem::take(&mut self.nodes[n as usize].entries);
        let (a, b) = split::split(entries, &self.params);
        self.nodes[n as usize].entries = a;
        self.touch(n);
        let s = self.alloc(level);
        self.nodes[s as usize].entries = b;
        s
    }

    /// Removes one entry equal to (`rect`, `id`). Returns whether it was found.
    pub fn remove(&mut self, rect: &Rect<C, D>, id: u64) -> bool {
        let Some(path) = self.find_leaf(rect, id) else {
            return false;
        };
        let &(leaf, idx) = path.last().expect("path ends at the leaf");
        self.nodes[leaf as usize].entries.remove(idx);
        self.touch(leaf);
        self.len -= 1;
        self.condense(path);
        true
    }

    /// Path of (node, entry index) from the root down to the matching leaf entry.
    fn find_leaf(&self, rect: &Rect<C, D>, id: u64) -> Option<Vec<(u32, usize)>> {
        let mut path = Vec::new();
        if self.find_rec(self.root, rect, id, &mut path) {
            Some(path)
        } else {
            None
        }
    }

    fn find_rec(&self, n: u32, rect: &Rect<C, D>, id: u64, path: &mut Vec<(u32, usize)>) -> bool {
        let node = &self.nodes[n as usize];
        for (i, e) in node.entries.iter().enumerate() {
            if node.level == 0 {
                if e.ptr == id && e.rect == *rect {
                    path.push((n, i));
                    return true;
                }
            } else if e.rect.contains(rect) {
                path.push((n, i));
                if self.find_rec(e.ptr as u32, rect, id, path) {
                    return true;
                }
                path.pop();
            }
        }
        false
    }

    /// Guttman's CondenseTree: dissolve underfull nodes on the path, then
    /// reinsert their entries at the level they came from.
    fn condense(&mut self, path: Vec<(u32, usize)>) {
        let mut orphans: Vec<(u32, Vec<Entry<C, D>>)> = Vec::new();
        // path[k] = (node, index of the next node in it); the leaf is last.
        for k in (1..path.len()).rev() {
            let n = path[k].0;
            let (p, i) = path[k - 1];
            if self.nodes[n as usize].entries.len() < self.params.min {
                let level = self.nodes[n as usize].level;
                let entries = std::mem::take(&mut self.nodes[n as usize].entries);
                orphans.push((level, entries));
                self.nodes[p as usize].entries.remove(i);
                self.release(n);
            } else {
                let r = self.node_mbr(n).expect("non-empty");
                self.nodes[p as usize].entries[i].rect = r;
            }
            self.touch(p);
        }
        // Higher levels first so the tree is tall enough for them.
        orphans.sort_by(|a, b| b.0.cmp(&a.0));
        for (level, entries) in orphans {
            for e in entries {
                let mut ctx = InsertCtx { reinserted: 0, counts: Vec::new() };
                self.insert_entry(e, level, &mut ctx);
            }
        }
        // Shorten the tree while the root has a single child.
        loop {
            let r = &self.nodes[self.root as usize];
            if r.level > 0 && r.entries.len() == 1 {
                let child = r.entries[0].ptr as u32;
                let old = self.root;
                self.root = child;
                self.release(old);
            } else {
                break;
            }
        }
    }

    /// All items as (box, id) pairs in tree order.
    pub fn items(&self) -> Vec<(Rect<C, D>, u64)> {
        let mut out = Vec::with_capacity(self.len);
        let mut stack = vec![self.root];
        while let Some(n) = stack.pop() {
            let node = &self.nodes[n as usize];
            for e in &node.entries {
                if node.level == 0 {
                    out.push((e.rect, e.ptr));
                } else {
                    stack.push(e.ptr as u32);
                }
            }
        }
        out
    }

    /// Checks every structural invariant: tight bounding boxes, fill factors,
    /// consistent levels (so a balanced height), item count, and that every
    /// live node is reachable exactly once.
    pub fn check_invariants(&self) -> Result<(), String> {
        let mut seen = vec![false; self.nodes.len()];
        let mut items = 0usize;
        let mut stack = vec![(self.root, None::<Rect<C, D>>)];
        while let Some((n, parent_rect)) = stack.pop() {
            if seen[n as usize] {
                return Err(format!("node {n} reachable twice"));
            }
            seen[n as usize] = true;
            let node = &self.nodes[n as usize];
            let cnt = node.entries.len();
            if cnt > self.params.max {
                return Err(format!("node {n} has {cnt} > max entries"));
            }
            if n != self.root && cnt < self.params.min {
                return Err(format!("node {n} has {cnt} < min entries"));
            }
            if n == self.root && node.level > 0 && cnt < 2 {
                return Err("inner root with fewer than 2 children".into());
            }
            if let Some(pr) = parent_rect {
                let m = self.node_mbr(n).ok_or("empty non-root node")?;
                if m != pr {
                    return Err(format!("node {n}: parent box {pr:?} differs from its MBR {m:?}"));
                }
            }
            for e in &node.entries {
                if node.level == 0 {
                    items += 1;
                } else {
                    let c = e.ptr as usize;
                    if c >= self.nodes.len() {
                        return Err("dangling child".into());
                    }
                    if self.nodes[c].level + 1 != node.level {
                        return Err(format!("child {c} level mismatch under {n}"));
                    }
                    stack.push((c as u32, Some(e.rect)));
                }
            }
        }
        if items != self.len {
            return Err(format!("{items} items reachable, len is {}", self.len));
        }
        let live = seen.iter().filter(|&&s| s).count();
        if live != self.node_count() {
            return Err(format!("{live} nodes reachable, {} live", self.node_count()));
        }
        Ok(())
    }
}
