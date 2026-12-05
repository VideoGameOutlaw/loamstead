//! The trait shared by every structure, and a brute-force reference.

use crate::geom::dcmp;
use crate::geom::{Coord, Pred, Rect};
use crate::rtree::{Neighbor, RTree};

/// Counters reported by a query.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// Nodes, cells or buckets opened.
    pub nodes: usize,
}

/// A static or dynamic spatial index over boxes with `u64` ids.
pub trait SpatialIndex<C: Coord, const D: usize> {
    fn name(&self) -> &'static str;
    fn len(&self) -> usize;
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// Ids matching the predicate, sorted ascending.
    fn window_ids(&self, q: &Rect<C, D>, pred: Pred, stats: &mut Stats) -> Vec<u64>;
    /// k nearest (id, squared distance), sorted by distance then id.
    fn knn_ids(&self, p: &[C; D], k: usize, stats: &mut Stats) -> Vec<(u64, C::Dist)>;
}

impl<C: Coord, const D: usize> SpatialIndex<C, D> for RTree<C, D> {
    fn name(&self) -> &'static str {
        match self.params().split {
            crate::rtree::SplitKind::Linear => "R-tree (linear)",
            crate::rtree::SplitKind::Quadratic => "R-tree (quadratic)",
            crate::rtree::SplitKind::RStar => "R*-tree",
        }
    }
    fn len(&self) -> usize {
        RTree::len(self)
    }
    fn window_ids(&self, q: &Rect<C, D>, pred: Pred, stats: &mut Stats) -> Vec<u64> {
        let mut it = self.window(*q, pred);
        let mut v: Vec<u64> = it.by_ref().map(|(_, id)| id).collect();
        stats.nodes += it.nodes_visited;
        v.sort_unstable();
        v
    }
    fn knn_ids(&self, p: &[C; D], k: usize, stats: &mut Stats) -> Vec<(u64, C::Dist)> {
        let (v, n) = self.knn(*p, k);
        stats.nodes += n;
        v
    }
}

/// Linear scan over a list: the reference every structure is tested against.
#[derive(Clone, Debug, Default)]
pub struct BruteForce<C, const D: usize> {
    pub items: Vec<(Rect<C, D>, u64)>,
}

impl<C: Coord, const D: usize> BruteForce<C, D> {
    pub fn new() -> Self {
        BruteForce { items: Vec::new() }
    }
    pub fn insert(&mut self, r: Rect<C, D>, id: u64) {
        self.items.push((r, id));
    }
    pub fn remove(&mut self, r: &Rect<C, D>, id: u64) -> bool {
        match self.items.iter().position(|(x, i)| x == r && *i == id) {
            Some(pos) => {
                self.items.swap_remove(pos);
                true
            }
            None => false,
        }
    }
    /// Every item ordered by distance then id.
    pub fn all_by_distance(&self, p: &[C; D]) -> Vec<Neighbor<C, D>> {
        let mut v: Vec<Neighbor<C, D>> =
            self.items.iter().map(|(r, id)| Neighbor { id: *id, rect: *r, dist2: r.min_dist2(p) }).collect();
        sort_neighbors(&mut v);
        v
    }
    pub fn distance_join(&self, other: &BruteForce<C, D>, dist2: C::Dist) -> Vec<(u64, u64)> {
        let mut out = Vec::new();
        for (a, ia) in &self.items {
            for (b, ib) in &other.items {
                if a.rect_dist2(b) <= dist2 {
                    out.push((*ia, *ib));
                }
            }
        }
        out.sort_unstable();
        out
    }
}

impl<C: Coord, const D: usize> SpatialIndex<C, D> for BruteForce<C, D> {
    fn name(&self) -> &'static str {
        "brute force"
    }
    fn len(&self) -> usize {
        self.items.len()
    }
    fn window_ids(&self, q: &Rect<C, D>, pred: Pred, stats: &mut Stats) -> Vec<u64> {
        stats.nodes += 1;
        let mut v: Vec<u64> = self.items.iter().filter(|(r, _)| pred.test(r, q)).map(|(_, id)| *id).collect();
        v.sort_unstable();
        v
    }
    fn knn_ids(&self, p: &[C; D], k: usize, stats: &mut Stats) -> Vec<(u64, C::Dist)> {
        stats.nodes += 1;
        self.all_by_distance(p).into_iter().take(k).map(|n| (n.id, n.dist2)).collect()
    }
}

/// Sorts neighbours by exact distance, ties by ascending id.
pub fn sort_neighbors<C: Coord, const D: usize>(v: &mut [Neighbor<C, D>]) {
    v.sort_by(|a, b| dcmp(&a.dist2, &b.dist2).then(a.id.cmp(&b.id)));
}
