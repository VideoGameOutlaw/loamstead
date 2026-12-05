//! A static k-d tree built in one pass by median splits of box centres.
//! Every node keeps the bounding box of its subtree, so boxes (not only
//! points) are supported and k-NN can use the same branch and bound as the
//! R-tree.

use crate::geom::{dcmp, mbr_of, Coord, Pred, Rect};
use crate::index::{SpatialIndex, Stats};
use crate::rtree::Cand;
use std::cmp::{Ordering, Reverse};
use std::collections::BinaryHeap;

const LEAF: usize = 8;
const NONE: u32 = u32::MAX;

#[derive(Clone, Debug)]
struct KdNode<C, const D: usize> {
    bbox: Rect<C, D>,
    left: u32,
    right: u32,
    start: u32,
    end: u32,
}

#[derive(Clone, Debug)]
pub struct KdTree<C, const D: usize> {
    nodes: Vec<KdNode<C, D>>,
    items: Vec<(Rect<C, D>, u64)>,
}

impl<C: Coord, const D: usize> KdTree<C, D> {
    /// Builds the tree. Panics on NaN coordinates.
    pub fn build(items: Vec<(Rect<C, D>, u64)>) -> Self {
        if let Some((_, id)) = items.iter().find(|(r, _)| r.has_nan()) {
            panic!("NaN coordinate in item {id}");
        }
        let mut t = KdTree { nodes: Vec::new(), items };
        if !t.items.is_empty() {
            let n = t.items.len();
            t.build_rec(0, n);
        }
        t
    }

    fn build_rec(&mut self, lo: usize, hi: usize) -> u32 {
        let bbox = mbr_of(self.items[lo..hi].iter().map(|x| x.0)).expect("non-empty range");
        let id = self.nodes.len() as u32;
        self.nodes.push(KdNode { bbox, left: NONE, right: NONE, start: lo as u32, end: hi as u32 });
        if hi - lo <= LEAF {
            return id;
        }
        // Split on the axis where the centres spread the most.
        let mut axis = 0;
        let mut spread = f64::NEG_INFINITY;
        for a in 0..D {
            let (mut mn, mut mx) = (f64::INFINITY, f64::NEG_INFINITY);
            for (r, _) in &self.items[lo..hi] {
                let c = r.min[a].to_f64() + r.max[a].to_f64();
                mn = mn.min(c);
                mx = mx.max(c);
            }
            if mx - mn > spread {
                spread = mx - mn;
                axis = a;
            }
        }
        let mid = (lo + hi) / 2;
        let key = |x: &(Rect<C, D>, u64)| x.0.min[axis].to_f64() + x.0.max[axis].to_f64();
        self.items[lo..hi].select_nth_unstable_by(mid - lo, |a, b| key(a).total_cmp(&key(b)).then(a.1.cmp(&b.1)));
        let l = self.build_rec(lo, mid);
        let r = self.build_rec(mid, hi);
        self.nodes[id as usize].left = l;
        self.nodes[id as usize].right = r;
        id
    }
}

impl<C: Coord, const D: usize> SpatialIndex<C, D> for KdTree<C, D> {
    fn name(&self) -> &'static str {
        "k-d tree"
    }
    fn len(&self) -> usize {
        self.items.len()
    }
    fn window_ids(&self, q: &Rect<C, D>, pred: Pred, stats: &mut Stats) -> Vec<u64> {
        let mut out = Vec::new();
        if self.nodes.is_empty() {
            return out;
        }
        let mut stack = vec![0u32];
        while let Some(n) = stack.pop() {
            let node = &self.nodes[n as usize];
            if !pred.may_descend(&node.bbox, q) {
                continue;
            }
            stats.nodes += 1;
            if node.left == NONE {
                for (r, id) in &self.items[node.start as usize..node.end as usize] {
                    if pred.test(r, q) {
                        out.push(*id);
                    }
                }
            } else {
                stack.push(node.left);
                stack.push(node.right);
            }
        }
        out.sort_unstable();
        out
    }
    fn knn_ids(&self, p: &[C; D], k: usize, stats: &mut Stats) -> Vec<(u64, C::Dist)> {
        if k == 0 || self.nodes.is_empty() {
            return Vec::new();
        }
        let mut best: BinaryHeap<Cand<C::Dist>> = BinaryHeap::new();
        let mut queue = BinaryHeap::new();
        queue.push(Reverse(Cand(self.nodes[0].bbox.min_dist2(p), 0)));
        while let Some(Reverse(Cand(md, n))) = queue.pop() {
            if best.len() == k && dcmp(&md, &best.peek().expect("k > 0").0) == Ordering::Greater {
                break;
            }
            stats.nodes += 1;
            let node = &self.nodes[n as usize];
            if node.left == NONE {
                for (r, id) in &self.items[node.start as usize..node.end as usize] {
                    let c = Cand(r.min_dist2(p), *id);
                    if best.len() < k {
                        best.push(c);
                    } else if c < *best.peek().expect("k > 0") {
                        best.pop();
                        best.push(c);
                    }
                }
            } else {
                for child in [node.left, node.right] {
                    let d = self.nodes[child as usize].bbox.min_dist2(p);
                    if best.len() < k || dcmp(&d, &best.peek().expect("k > 0").0) != Ordering::Greater {
                        queue.push(Reverse(Cand(d, child as u64)));
                    }
                }
            }
        }
        let mut v = best.into_vec();
        v.sort();
        v.into_iter().map(|c| (c.1, c.0)).collect()
    }
}
