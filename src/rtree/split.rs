//! Node split algorithms: Guttman linear and quadratic, and the R* split.

use super::{Entry, Params, SplitKind};
use crate::geom::{mbr_of, Coord, Rect};

type Groups<C, const D: usize> = (Vec<Entry<C, D>>, Vec<Entry<C, D>>);

pub(super) fn split<C: Coord, const D: usize>(entries: Vec<Entry<C, D>>, p: &Params) -> Groups<C, D> {
    let (a, b) = match p.split {
        SplitKind::Linear => {
            let (s1, s2) = linear_seeds(&entries);
            distribute(entries, s1, s2, p.min, false)
        }
        SplitKind::Quadratic => {
            let (s1, s2) = quadratic_seeds(&entries);
            distribute(entries, s1, s2, p.min, true)
        }
        SplitKind::RStar => rstar_split(entries, p.min),
    };
    debug_assert!(a.len() >= p.min && b.len() >= p.min);
    (a, b)
}

/// Quadratic PickSeeds: the pair that would waste the most area together.
fn quadratic_seeds<C: Coord, const D: usize>(es: &[Entry<C, D>]) -> (usize, usize) {
    let mut best = (0, 1);
    let mut worst = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    for i in 0..es.len() {
        for j in i + 1..es.len() {
            let (a, b) = (&es[i].rect, &es[j].rect);
            let u = a.union(b);
            // Wasted margin breaks ties when every area is zero.
            let d = (u.area() - a.area() - b.area(), u.margin() - a.margin() - b.margin());
            if d > worst {
                worst = d;
                best = (i, j);
            }
        }
    }
    best
}

/// Linear PickSeeds: per axis, the entry with the highest low side and the
/// one with the lowest high side; pick the axis with the widest normalised
/// separation.
fn linear_seeds<C: Coord, const D: usize>(es: &[Entry<C, D>]) -> (usize, usize) {
    let mut best = (0, 1);
    let mut best_sep = f64::NEG_INFINITY;
    for axis in 0..D {
        let lo = |i: usize| es[i].rect.min[axis].to_f64();
        let hi = |i: usize| es[i].rect.max[axis].to_f64();
        let (mut hl, mut lh) = (0, 0);
        let (mut min_lo, mut max_hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for i in 0..es.len() {
            if lo(i) > lo(hl) {
                hl = i;
            }
            if hi(i) < hi(lh) {
                lh = i;
            }
            min_lo = min_lo.min(lo(i));
            max_hi = max_hi.max(hi(i));
        }
        if hl == lh {
            // Same entry on both sides: take the next best high side.
            lh = if hl == 0 { 1 } else { 0 };
            for i in 0..es.len() {
                if i != hl && hi(i) < hi(lh) {
                    lh = i;
                }
            }
        }
        let width = (max_hi - min_lo).max(f64::MIN_POSITIVE);
        let sep = (lo(hl) - hi(lh)) / width;
        if sep > best_sep {
            best_sep = sep;
            best = (lh.min(hl), lh.max(hl));
        }
    }
    best
}

/// Assigns the remaining entries to the two seed groups. The quadratic
/// variant picks the entry with the strongest preference next; the linear
/// variant takes them in order.
fn distribute<C: Coord, const D: usize>(
    mut es: Vec<Entry<C, D>>,
    s1: usize,
    s2: usize,
    min: usize,
    quadratic: bool,
) -> Groups<C, D> {
    let e2 = es.remove(s2);
    let e1 = es.remove(s1);
    let (mut r1, mut r2) = (e1.rect, e2.rect);
    let (mut g1, mut g2) = (vec![e1], vec![e2]);
    while !es.is_empty() {
        if g1.len() + es.len() == min {
            g1.append(&mut es);
            break;
        }
        if g2.len() + es.len() == min {
            g2.append(&mut es);
            break;
        }
        let pick = if quadratic {
            let mut best = 0;
            let mut best_diff = (f64::NEG_INFINITY, f64::NEG_INFINITY);
            for (i, e) in es.iter().enumerate() {
                let diff = (
                    (r1.enlargement(&e.rect) - r2.enlargement(&e.rect)).abs(),
                    (r1.margin_enlargement(&e.rect) - r2.margin_enlargement(&e.rect)).abs(),
                );
                if diff > best_diff {
                    best_diff = diff;
                    best = i;
                }
            }
            best
        } else {
            es.len() - 1
        };
        let e = es.swap_remove(pick);
        let d1 = (r1.enlargement(&e.rect), r1.margin_enlargement(&e.rect));
        let d2 = (r2.enlargement(&e.rect), r2.margin_enlargement(&e.rect));
        let to_first = (d1, r1.area(), g1.len()) <= (d2, r2.area(), g2.len());
        if to_first {
            r1.expand(&e.rect);
            g1.push(e);
        } else {
            r2.expand(&e.rect);
            g2.push(e);
        }
    }
    (g1, g2)
}

/// Prefix and suffix bounding boxes of a sorted run.
fn prefix_suffix<C: Coord, const D: usize>(es: &[Entry<C, D>]) -> (Vec<Rect<C, D>>, Vec<Rect<C, D>>) {
    let n = es.len();
    let mut pre = Vec::with_capacity(n);
    let mut acc = es[0].rect;
    for e in es {
        acc.expand(&e.rect);
        pre.push(acc);
    }
    let mut suf = vec![es[n - 1].rect; n];
    let mut acc = es[n - 1].rect;
    for i in (0..n).rev() {
        acc.expand(&es[i].rect);
        suf[i] = acc;
    }
    (pre, suf)
}

fn sorted<C: Coord, const D: usize>(es: &[Entry<C, D>], axis: usize, by_max: bool) -> Vec<Entry<C, D>> {
    let mut v = es.to_vec();
    let key = |e: &Entry<C, D>| {
        if by_max {
            (e.rect.max[axis].to_f64(), e.rect.min[axis].to_f64())
        } else {
            (e.rect.min[axis].to_f64(), e.rect.max[axis].to_f64())
        }
    };
    v.sort_by(|a, b| key(a).partial_cmp(&key(b)).unwrap_or(std::cmp::Ordering::Equal).then(a.ptr.cmp(&b.ptr)));
    v
}

/// The R* split: choose the axis with the smallest sum of margins over all
/// legal distributions, then on that axis the distribution with the least
/// overlap, ties broken by the least total area.
fn rstar_split<C: Coord, const D: usize>(es: Vec<Entry<C, D>>, min: usize) -> Groups<C, D> {
    let n = es.len();
    let mut best_axis = 0;
    let mut best_margin = f64::INFINITY;
    for axis in 0..D {
        let mut margin = 0.0;
        for by_max in [false, true] {
            let v = sorted(&es, axis, by_max);
            let (pre, suf) = prefix_suffix(&v);
            for k in min..=n - min {
                margin += pre[k - 1].margin() + suf[k].margin();
            }
        }
        if margin < best_margin {
            best_margin = margin;
            best_axis = axis;
        }
    }
    // (overlap, (area, margin), sorted entries, split position)
    type Choice<C, const D: usize> = (f64, (f64, f64), Vec<Entry<C, D>>, usize);
    let mut best: Option<Choice<C, D>> = None;
    for by_max in [false, true] {
        let v = sorted(&es, best_axis, by_max);
        let (pre, suf) = prefix_suffix(&v);
        let mut pick: Option<(f64, (f64, f64), usize)> = None;
        for k in min..=n - min {
            let ov = pre[k - 1].overlap(&suf[k]);
            // Total margin breaks ties when every area is zero.
            let ar = (pre[k - 1].area() + suf[k].area(), pre[k - 1].margin() + suf[k].margin());
            if pick.is_none_or(|(o, a, _)| (ov, ar) < (o, a)) {
                pick = Some((ov, ar, k));
            }
        }
        let (ov, ar, k) = pick.expect("at least one distribution");
        if best.as_ref().is_none_or(|(o, a, _, _)| (ov, ar) < (*o, *a)) {
            best = Some((ov, ar, v, k));
        }
    }
    let (_, _, mut v, k) = best.expect("two sort orders tried");
    let b = v.split_off(k);
    debug_assert!(mbr_of(v.iter().map(|e| e.rect)).is_some());
    (v, b)
}
