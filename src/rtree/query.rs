//! Queries: lazy window iterator, lazy best-first nearest iterator, bounded
//! k-NN branch and bound, and distance join by synchronized traversal.

use super::{Node, RTree};
use crate::geom::{dcmp, Coord, Pred, Rect};
use std::cmp::{Ordering, Reverse};
use std::collections::BinaryHeap;
use std::convert::Infallible;

/// Lazy window query. Nodes are opened only as results are pulled.
///
/// The iterator borrows the tree, so the tree cannot change while a query
/// is in flight; collect first, then modify:
///
/// ```
/// use loamstead::{Params, Pred, RTree, Rect};
/// let mut t = RTree::<f64, 2>::new(Params::rstar(8));
/// t.insert_point([0.0, 0.0], 1);
/// let hits: Vec<_> = t.window(Rect::new([-1.0, -1.0], [1.0, 1.0]), Pred::Intersects).collect();
/// for (r, id) in hits {
///     t.insert(r, id + 1);
/// }
/// assert_eq!(t.len(), 2);
/// ```
///
/// Modifying inside the loop is rejected by the borrow checker:
///
/// ```compile_fail,E0502
/// use loamstead::{Params, Pred, RTree, Rect};
/// let mut t = RTree::<f64, 2>::new(Params::rstar(8));
/// t.insert_point([0.0, 0.0], 1);
/// for (r, id) in t.window(Rect::new([-1.0, -1.0], [1.0, 1.0]), Pred::Intersects) {
///     t.insert(r, id + 1);
/// }
/// ```
pub struct WindowIter<'a, C, const D: usize> {
    tree: &'a RTree<C, D>,
    q: Rect<C, D>,
    pred: Pred,
    stack: Vec<u32>,
    leaf: Option<(u32, usize)>,
    /// Nodes opened so far.
    pub nodes_visited: usize,
    /// Every opened node, in order, when tracing is on.
    pub trace: Option<Vec<u32>>,
}

impl<C: Coord, const D: usize> Iterator for WindowIter<'_, C, D> {
    type Item = (Rect<C, D>, u64);
    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some((leaf, i)) = self.leaf {
                let es = &self.tree.nodes[leaf as usize].entries;
                let mut j = i;
                while j < es.len() {
                    let e = es[j];
                    j += 1;
                    if self.pred.test(&e.rect, &self.q) {
                        self.leaf = Some((leaf, j));
                        return Some((e.rect, e.ptr));
                    }
                }
                self.leaf = None;
            }
            let n = self.stack.pop()?;
            self.nodes_visited += 1;
            if let Some(t) = self.trace.as_mut() {
                t.push(n);
            }
            let node = &self.tree.nodes[n as usize];
            if node.level == 0 {
                self.leaf = Some((n, 0));
            } else {
                for e in node.entries.iter().rev() {
                    if self.pred.may_descend(&e.rect, &self.q) {
                        self.stack.push(e.ptr as u32);
                    }
                }
            }
        }
    }
}

/// One result of a nearest-neighbour search.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Neighbor<C: Coord, const D: usize> {
    pub id: u64,
    pub rect: Rect<C, D>,
    /// Exact squared distance from the query point.
    pub dist2: C::Dist,
}

/// Events of a traced best-first search, for visualisation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TraceEvent {
    /// A node left the queue and was opened.
    Expand { node: u32, dist2: f64 },
    /// An item left the queue and was reported.
    Report { id: u64, dist2: f64 },
}

struct HeapItem<C: Coord, const D: usize> {
    dist2: C::Dist,
    is_item: bool,
    key: u64,
    rect: Rect<C, D>,
}

impl<C: Coord, const D: usize> HeapItem<C, D> {
    // Order: distance, then nodes before items (a node at the same distance
    // may hold an item with a smaller id), then key.
    fn order(&self, o: &Self) -> Ordering {
        dcmp(&self.dist2, &o.dist2).then(self.is_item.cmp(&o.is_item)).then(self.key.cmp(&o.key))
    }
}
impl<C: Coord, const D: usize> PartialEq for HeapItem<C, D> {
    fn eq(&self, o: &Self) -> bool {
        self.order(o) == Ordering::Equal
    }
}
impl<C: Coord, const D: usize> Eq for HeapItem<C, D> {}
impl<C: Coord, const D: usize> PartialOrd for HeapItem<C, D> {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl<C: Coord, const D: usize> Ord for HeapItem<C, D> {
    fn cmp(&self, o: &Self) -> Ordering {
        o.order(self) // reversed: BinaryHeap is a max-heap
    }
}

/// Lazy best-first nearest-neighbour iterator (Hjaltason and Samet).
/// Items come out in order of exact distance, ties by ascending id.
pub struct NearestIter<'a, C: Coord, const D: usize> {
    tree: &'a RTree<C, D>,
    p: [C; D],
    heap: BinaryHeap<HeapItem<C, D>>,
    pub nodes_visited: usize,
    pub trace: Option<Vec<TraceEvent>>,
}

impl<C: Coord, const D: usize> Iterator for NearestIter<'_, C, D> {
    type Item = Neighbor<C, D>;
    fn next(&mut self) -> Option<Self::Item> {
        while let Some(top) = self.heap.pop() {
            if top.is_item {
                if let Some(t) = self.trace.as_mut() {
                    t.push(TraceEvent::Report { id: top.key, dist2: C::dist_to_f64(top.dist2) });
                }
                return Some(Neighbor { id: top.key, rect: top.rect, dist2: top.dist2 });
            }
            self.nodes_visited += 1;
            if let Some(t) = self.trace.as_mut() {
                t.push(TraceEvent::Expand { node: top.key as u32, dist2: C::dist_to_f64(top.dist2) });
            }
            let node = &self.tree.nodes[top.key as usize];
            let is_item = node.level == 0;
            for e in &node.entries {
                self.heap.push(HeapItem { dist2: e.rect.min_dist2(&self.p), is_item, key: e.ptr, rect: e.rect });
            }
        }
        None
    }
}

impl<C: Coord, const D: usize> RTree<C, D> {
    /// Lazy window query.
    pub fn window(&self, q: Rect<C, D>, pred: Pred) -> WindowIter<'_, C, D> {
        let stack = if self.is_empty() { Vec::new() } else { vec![self.root] };
        WindowIter { tree: self, q, pred, stack, leaf: None, nodes_visited: 0, trace: None }
    }

    /// Window query that records every opened node.
    pub fn window_traced(&self, q: Rect<C, D>, pred: Pred) -> WindowIter<'_, C, D> {
        let mut it = self.window(q, pred);
        it.trace = Some(Vec::new());
        it
    }

    /// Lazy nearest-neighbour iterator over all items.
    pub fn nearest(&self, p: [C; D]) -> NearestIter<'_, C, D> {
        let mut heap = BinaryHeap::new();
        if !self.is_empty() {
            let r = self.bounds().expect("non-empty tree");
            heap.push(HeapItem { dist2: r.min_dist2(&p), is_item: false, key: self.root as u64, rect: r });
        }
        NearestIter { tree: self, p, heap, nodes_visited: 0, trace: None }
    }

    pub fn nearest_traced(&self, p: [C; D]) -> NearestIter<'_, C, D> {
        let mut it = self.nearest(p);
        it.trace = Some(Vec::new());
        it
    }

    /// k nearest items by branch and bound with a bounded result set.
    /// Returns (id, squared distance) sorted by distance then id, and the
    /// number of nodes opened.
    pub fn knn(&self, p: [C; D], k: usize) -> (Vec<(u64, C::Dist)>, usize) {
        let Some(r) = self.bounds() else {
            return (Vec::new(), 0);
        };
        let open = |id: u64, f: &mut dyn FnMut(&Node<C, D>)| -> Result<(), Infallible> {
            f(&self.nodes[id as usize]);
            Ok(())
        };
        match knn_search(self.root as u64, r.min_dist2(&p), &p, k, open) {
            Ok(v) => v,
        }
    }

    /// All pairs (a, b) with a from `self`, b from `other`, whose boxes are
    /// within `dist2` (squared) of each other. Both trees are walked
    /// together, pruning node pairs that are already too far apart.
    /// Pairs come back sorted.
    pub fn distance_join(&self, other: &RTree<C, D>, dist2: C::Dist) -> (Vec<(u64, u64)>, usize) {
        let mut out = Vec::new();
        let mut visited = 0;
        let (Some(ra), Some(rb)) = (self.bounds(), other.bounds()) else {
            return (out, 0);
        };
        let mut stack = vec![(self.root, ra, other.root, rb)];
        let close = |a: &Rect<C, D>, b: &Rect<C, D>| dcmp(&a.rect_dist2(b), &dist2) != Ordering::Greater;
        while let Some((a, ra, b, rb)) = stack.pop() {
            if !close(&ra, &rb) {
                continue;
            }
            visited += 1;
            let na = &self.nodes[a as usize];
            let nb = &other.nodes[b as usize];
            if na.level == 0 && nb.level == 0 {
                for ea in &na.entries {
                    if !close(&ea.rect, &rb) {
                        continue;
                    }
                    for eb in &nb.entries {
                        if close(&ea.rect, &eb.rect) {
                            out.push((ea.ptr, eb.ptr));
                        }
                    }
                }
            } else if na.level >= nb.level {
                for ea in &na.entries {
                    stack.push((ea.ptr as u32, ea.rect, b, rb));
                }
            } else {
                for eb in &nb.entries {
                    stack.push((a, ra, eb.ptr as u32, eb.rect));
                }
            }
        }
        out.sort_unstable();
        (out, visited)
    }
}

/// A k-NN candidate ordered by (distance, id).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Cand<T>(pub T, pub u64);
impl<T: PartialOrd> PartialEq for Cand<T> {
    fn eq(&self, o: &Self) -> bool {
        self.cmp(o) == Ordering::Equal
    }
}
impl<T: PartialOrd> Eq for Cand<T> {}
impl<T: PartialOrd> PartialOrd for Cand<T> {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl<T: PartialOrd> Ord for Cand<T> {
    fn cmp(&self, o: &Self) -> Ordering {
        dcmp(&self.0, &o.0).then(self.1.cmp(&o.1))
    }
}

/// k-NN answer: (id, squared distance) pairs and the number of nodes opened.
pub(crate) type KnnResult<T> = (Vec<(u64, T)>, usize);

/// Best-first k-NN branch and bound, shared by the in-memory tree and the
/// paged file. `open(id, f)` must call `f` with the node `id` points to.
/// Returns (id, squared distance) sorted by distance then id, and the
/// number of nodes opened.
pub(crate) fn knn_search<C: Coord, const D: usize, E>(
    root: u64,
    root_dist: C::Dist,
    p: &[C; D],
    k: usize,
    mut open: impl FnMut(u64, &mut dyn FnMut(&Node<C, D>)) -> Result<(), E>,
) -> Result<KnnResult<C::Dist>, E> {
    let mut visited = 0;
    if k == 0 {
        return Ok((Vec::new(), 0));
    }
    // Max-heap of the best k so far, ordered by (distance, id).
    let mut best: BinaryHeap<Cand<C::Dist>> = BinaryHeap::new();
    let mut queue: BinaryHeap<Reverse<Cand<C::Dist>>> = BinaryHeap::new();
    queue.push(Reverse(Cand(root_dist, root)));
    while let Some(Reverse(Cand(dist, id))) = queue.pop() {
        // A node exactly as far as the k-th best may still hold a smaller id.
        if best.len() == k && dcmp(&dist, &best.peek().expect("k > 0").0) == Ordering::Greater {
            break;
        }
        visited += 1;
        open(id, &mut |node: &Node<C, D>| {
            for e in &node.entries {
                let md = e.rect.min_dist2(p);
                if node.level == 0 {
                    let c = Cand(md, e.ptr);
                    if best.len() < k {
                        best.push(c);
                    } else if c < *best.peek().expect("k > 0") {
                        best.pop();
                        best.push(c);
                    }
                } else if best.len() < k || dcmp(&md, &best.peek().expect("k > 0").0) != Ordering::Greater {
                    queue.push(Reverse(Cand(md, e.ptr)));
                }
            }
        })?;
    }
    let mut v: Vec<Cand<C::Dist>> = best.into_vec();
    v.sort();
    Ok((v.into_iter().map(|c| (c.1, c.0)).collect(), visited))
}
