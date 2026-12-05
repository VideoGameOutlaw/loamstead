//! Bulk loading by Sort-Tile-Recursive and by Hilbert order.
//!
//! Both packers split a run of `k` entries into `ceil(k / M)` groups whose
//! sizes differ by at most one, so every node has at least `floor(M / 2)`
//! entries and the minimum fill invariant holds for any `min <= M / 2`.

use super::{Entry, Params, RTree};
use crate::geom::{mbr_of, Coord, Rect};
use crate::hilbert;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BulkMethod {
    /// Sort-Tile-Recursive (Leutenegger, Lopez, Edgington 1997).
    Str,
    /// Sort by the Hilbert index of the box centre (Kamel, Faloutsos 1993).
    Hilbert,
}

fn split_even<T>(v: Vec<T>, groups: usize) -> Vec<Vec<T>> {
    let k = v.len();
    let mut out = Vec::with_capacity(groups);
    let mut it = v.into_iter();
    let mut prev = 0;
    for j in 1..=groups {
        let b = k * j / groups;
        out.push(it.by_ref().take(b - prev).collect());
        prev = b;
    }
    out
}

fn cmp_center<C: Coord, const D: usize>(a: &Entry<C, D>, b: &Entry<C, D>, axis: usize) -> std::cmp::Ordering {
    let ca = a.rect.min[axis].to_f64() + a.rect.max[axis].to_f64();
    let cb = b.rect.min[axis].to_f64() + b.rect.max[axis].to_f64();
    ca.total_cmp(&cb).then(a.ptr.cmp(&b.ptr))
}

/// Smallest s with s^d >= g.
fn int_root(g: usize, d: usize) -> usize {
    let mut s = 1usize;
    while s.pow(d as u32) < g {
        s += 1;
    }
    s
}

fn str_groups<C: Coord, const D: usize>(
    mut v: Vec<Entry<C, D>>,
    groups: usize,
    axis: usize,
    out: &mut Vec<Vec<Entry<C, D>>>,
) {
    v.sort_by(|a, b| cmp_center(a, b, axis));
    if axis + 1 == D || groups == 1 {
        out.extend(split_even(v, groups));
        return;
    }
    let slabs = int_root(groups, D - axis).min(groups);
    // Slab boundaries fall on the boundaries of the even global split, so
    // each slab's average group size stays within the global floor/ceil.
    let k = v.len();
    let mut it = v.into_iter();
    let mut prev_g = 0;
    let mut prev_b = 0;
    for s in 1..=slabs {
        let g = groups * s / slabs;
        let b = k * g / groups;
        let part: Vec<_> = it.by_ref().take(b - prev_b).collect();
        if g > prev_g {
            str_groups(part, g - prev_g, axis + 1, out);
        }
        prev_g = g;
        prev_b = b;
    }
}

fn hilbert_sort<C: Coord, const D: usize>(v: &mut [Entry<C, D>]) {
    let Some(b) = mbr_of(v.iter().map(|e| e.rect)) else { return };
    let bits = hilbert::default_bits(D);
    let cells = (1u64 << bits) as f64;
    let mut keyed: Vec<(u64, Entry<C, D>)> = v
        .iter()
        .map(|e| {
            let c = e.rect.center();
            let mut cell = [0u32; D];
            for i in 0..D {
                let lo = b.min[i].to_f64();
                let w = b.max[i].to_f64() - lo;
                let t = if w > 0.0 { (c[i] - lo) / w } else { 0.0 };
                cell[i] = ((t * cells) as u64).min((1u64 << bits) - 1) as u32;
            }
            (hilbert::index(cell, bits), *e)
        })
        .collect();
    keyed.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.ptr.cmp(&b.1.ptr)));
    for (slot, (_, e)) in v.iter_mut().zip(keyed) {
        *slot = e;
    }
}

impl<C: Coord, const D: usize> RTree<C, D> {
    /// Builds a packed tree from all items at once.
    /// Panics on NaN coordinates.
    pub fn bulk_load(params: Params, items: Vec<(Rect<C, D>, u64)>, method: BulkMethod) -> Self {
        if let Some((_, id)) = items.iter().find(|(r, _)| r.has_nan()) {
            panic!("NaN coordinate in item {id}");
        }
        let mut t = RTree::new(params);
        t.len = items.len();
        let mut level_entries: Vec<Entry<C, D>> = items.into_iter().map(|(rect, ptr)| Entry { rect, ptr }).collect();
        if method == BulkMethod::Hilbert {
            hilbert_sort(&mut level_entries);
        }
        let mut level = 0u32;
        loop {
            if level_entries.len() <= params.max {
                let root = t.root;
                t.nodes[root as usize].level = level;
                t.nodes[root as usize].entries = level_entries;
                return t;
            }
            let groups = level_entries.len().div_ceil(params.max);
            let packed = match method {
                BulkMethod::Str => {
                    let mut out = Vec::with_capacity(groups);
                    str_groups(level_entries, groups, 0, &mut out);
                    out
                }
                // Upper levels keep the leaf order, which is already along the curve.
                BulkMethod::Hilbert => split_even(level_entries, groups),
            };
            let mut next = Vec::with_capacity(packed.len());
            for g in packed {
                let id = t.alloc(level);
                let rect = mbr_of(g.iter().map(|e| e.rect)).expect("group is non-empty");
                t.nodes[id as usize].entries = g;
                next.push(Entry { rect, ptr: id as u64 });
            }
            level_entries = next;
            level += 1;
        }
    }
}
