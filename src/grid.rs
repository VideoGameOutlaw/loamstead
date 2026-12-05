//! A uniform grid: every item is listed in each cell its box overlaps.
//! Items live in a slot array and cells hold slot numbers, so a box spanning
//! several cells is still one item (ids need not be unique).

use crate::geom::{Coord, Pred, Rect};
use crate::index::{SpatialIndex, Stats};
use crate::rtree::Neighbor;
use std::collections::HashSet;

#[derive(Clone, Debug)]
pub struct Grid<C, const D: usize> {
    lo: [f64; D],
    size: [f64; D],
    n: usize,
    cells: Vec<Vec<u32>>,
    slots: Vec<Option<(Rect<C, D>, u64)>>,
    free_slots: Vec<u32>,
    len: usize,
}

impl<C: Coord, const D: usize> Grid<C, D> {
    /// A grid of `per_axis^D` cells over `bounds`. Items outside the bounds
    /// are stored in the border cells, so queries stay exact.
    pub fn new(bounds: Rect<C, D>, per_axis: usize) -> Self {
        let n = per_axis.max(1);
        let mut lo = [0.0; D];
        let mut size = [0.0; D];
        for i in 0..D {
            lo[i] = bounds.min[i].to_f64();
            let w = bounds.max[i].to_f64() - lo[i];
            size[i] = if w > 0.0 { w / n as f64 } else { 1.0 };
        }
        Grid {
            lo,
            size,
            n,
            cells: vec![Vec::new(); n.pow(D as u32)],
            slots: Vec::new(),
            free_slots: Vec::new(),
            len: 0,
        }
    }

    /// Picks about `per_cell` items per cell for the given items and builds.
    pub fn build(items: &[(Rect<C, D>, u64)], per_cell: usize) -> Self {
        let bounds = crate::geom::mbr_of(items.iter().map(|x| x.0)).unwrap_or(Rect::point([C::zero(); D]));
        let cells = (items.len() / per_cell.max(1)).max(1) as f64;
        let mut per_axis = 1usize;
        while ((per_axis + 1) as f64).powi(D as i32) <= cells {
            per_axis += 1;
        }
        let mut g = Grid::new(bounds, per_axis);
        for (r, id) in items {
            g.insert(*r, *id);
        }
        g
    }

    fn coord(&self, axis: usize, v: C) -> usize {
        let t = ((v.to_f64() - self.lo[axis]) / self.size[axis]).floor();
        if t <= 0.0 {
            0
        } else {
            (t as usize).min(self.n - 1)
        }
    }

    fn range(&self, r: &Rect<C, D>) -> ([usize; D], [usize; D]) {
        let mut a = [0; D];
        let mut b = [0; D];
        for i in 0..D {
            a[i] = self.coord(i, r.min[i]);
            b[i] = self.coord(i, r.max[i]);
        }
        (a, b)
    }

    fn flat(&self, c: &[usize; D]) -> usize {
        c.iter().rev().fold(0, |acc, &v| acc * self.n + v)
    }

    /// Calls `f` with every cell index in the inclusive box [a, b].
    fn for_cells(&self, a: [usize; D], b: [usize; D], mut f: impl FnMut(usize, &[usize; D])) {
        let mut c = a;
        loop {
            f(self.flat(&c), &c);
            let mut i = 0;
            loop {
                if i == D {
                    return;
                }
                if c[i] < b[i] {
                    c[i] += 1;
                    break;
                }
                c[i] = a[i];
                i += 1;
            }
        }
    }

    /// Inserts a box. Panics on NaN coordinates.
    pub fn insert(&mut self, r: Rect<C, D>, id: u64) {
        assert!(!r.has_nan(), "NaN coordinate in item {id}");
        let slot = match self.free_slots.pop() {
            Some(s) => {
                self.slots[s as usize] = Some((r, id));
                s
            }
            None => {
                self.slots.push(Some((r, id)));
                (self.slots.len() - 1) as u32
            }
        };
        let (a, b) = self.range(&r);
        let mut idx = Vec::new();
        self.for_cells(a, b, |f, _| idx.push(f));
        for f in idx {
            self.cells[f].push(slot);
        }
        self.len += 1;
    }

    /// Removes one item equal to (`r`, `id`).
    pub fn remove(&mut self, r: &Rect<C, D>, id: u64) -> bool {
        let (a, b) = self.range(r);
        let home = self.flat(&a);
        let slots = &self.slots;
        let Some(slot) = self.cells[home].iter().copied().find(|&s| slots[s as usize] == Some((*r, id))) else {
            return false;
        };
        let mut idx = Vec::new();
        self.for_cells(a, b, |f, _| idx.push(f));
        for f in idx {
            let pos = self.cells[f].iter().position(|&s| s == slot).expect("item listed in every cell it overlaps");
            self.cells[f].swap_remove(pos);
        }
        self.slots[slot as usize] = None;
        self.free_slots.push(slot);
        self.len -= 1;
        true
    }

    fn item(&self, slot: u32) -> &(Rect<C, D>, u64) {
        self.slots[slot as usize].as_ref().expect("cells list live slots only")
    }

    /// Lower bound on the distance from `p` to anything outside the block
    /// [c - r, c + r]; `None` once the block covers the grid.
    fn ring_bound(&self, p: &[C; D], c: &[usize; D], r: usize) -> Option<f64> {
        let mut bound = f64::INFINITY;
        for i in 0..D {
            let pv = p[i].to_f64();
            if c[i] > r {
                bound = bound.min(pv - (self.lo[i] + (c[i] - r) as f64 * self.size[i]));
            }
            if c[i] + r < self.n - 1 {
                bound = bound.min(self.lo[i] + (c[i] + r + 1) as f64 * self.size[i] - pv);
            }
        }
        if bound == f64::INFINITY {
            None
        } else {
            Some(bound.max(0.0))
        }
    }
}

impl<C: Coord, const D: usize> SpatialIndex<C, D> for Grid<C, D> {
    fn name(&self) -> &'static str {
        "uniform grid"
    }
    fn len(&self) -> usize {
        self.len
    }
    fn window_ids(&self, q: &Rect<C, D>, pred: Pred, stats: &mut Stats) -> Vec<u64> {
        let (a, b) = self.range(q);
        let mut out = Vec::new();
        self.for_cells(a, b, |f, c| {
            stats.nodes += 1;
            for &slot in &self.cells[f] {
                let (r, id) = self.item(slot);
                if !pred.test(r, q) {
                    continue;
                }
                // Report from the cell holding the low corner of r ∩ q only.
                let own = (0..D).all(|i| self.coord(i, r.min[i].max_c(q.min[i])) == c[i]);
                if own {
                    out.push(*id);
                }
            }
        });
        out.sort_unstable();
        out
    }
    fn knn_ids(&self, p: &[C; D], k: usize, stats: &mut Stats) -> Vec<(u64, C::Dist)> {
        if k == 0 || self.len == 0 {
            return Vec::new();
        }
        let mut center = [0; D];
        for (i, c) in center.iter_mut().enumerate() {
            *c = self.coord(i, p[i]);
        }
        let mut seen: HashSet<u32> = HashSet::new();
        let mut cand: Vec<Neighbor<C, D>> = Vec::new();
        let mut r = 0usize;
        loop {
            let mut a = [0; D];
            let mut b = [0; D];
            for i in 0..D {
                a[i] = center[i].saturating_sub(r);
                b[i] = (center[i] + r).min(self.n - 1);
            }
            self.for_cells(a, b, |f, c| {
                let on_ring = (0..D).any(|i| c[i] + r == center[i] || c[i] == center[i] + r);
                if r > 0 && !on_ring {
                    return;
                }
                stats.nodes += 1;
                for &slot in &self.cells[f] {
                    let (rect, id) = self.item(slot);
                    if seen.insert(slot) {
                        cand.push(Neighbor { id: *id, rect: *rect, dist2: rect.min_dist2(p) });
                    }
                }
            });
            let bound = self.ring_bound(p, &center, r);
            if cand.len() >= k {
                crate::index::sort_neighbors(&mut cand);
                cand.truncate(k);
                let kth = C::dist_to_f64(cand[k - 1].dist2);
                match bound {
                    None => break,
                    Some(bd) if kth < bd * bd * (1.0 - 1e-9) => break,
                    _ => {}
                }
            } else if bound.is_none() {
                break;
            }
            r += 1;
        }
        crate::index::sort_neighbors(&mut cand);
        cand.into_iter().take(k).map(|n| (n.id, n.dist2)).collect()
    }
}
