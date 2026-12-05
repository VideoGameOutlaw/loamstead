#![allow(dead_code)]

use loamstead::data::Rng;
use loamstead::{BruteForce, Coord, Pred, RTree, Rect, SpatialIndex, Stats};

/// A coordinate on a coarse lattice so duplicate points and equal
/// distances (ties) are common.
pub fn lattice<C: Coord>(rng: &mut Rng, steps: u64) -> C {
    C::from_f64(rng.below(steps) as f64 * 0.5)
}

pub fn random_rect<C: Coord, const D: usize>(rng: &mut Rng, steps: u64) -> Rect<C, D> {
    let mut a = [C::zero(); D];
    let mut b = [C::zero(); D];
    let boxy = rng.below(4) == 0;
    for i in 0..D {
        a[i] = lattice(rng, steps);
        b[i] = if boxy { C::from_f64(a[i].to_f64() + rng.below(6) as f64 * 0.5) } else { a[i] };
    }
    Rect::new(a, b)
}

pub fn random_query<C: Coord, const D: usize>(rng: &mut Rng, steps: u64) -> Rect<C, D> {
    let mut a = [C::zero(); D];
    let mut b = [C::zero(); D];
    let span = 1 + rng.below(steps / 2);
    for i in 0..D {
        a[i] = lattice(rng, steps);
        b[i] = C::from_f64(a[i].to_f64() + rng.below(span) as f64 * 0.5);
    }
    Rect::new(a, b)
}

pub fn random_pred(rng: &mut Rng) -> Pred {
    match rng.below(3) {
        0 => Pred::Intersects,
        1 => Pred::Contains,
        _ => Pred::Within,
    }
}

pub fn random_point<C: Coord, const D: usize>(rng: &mut Rng, steps: u64) -> [C; D] {
    let mut p = [C::zero(); D];
    for v in p.iter_mut() {
        *v = lattice(rng, steps);
    }
    p
}

/// Compares every query form of the tree with brute force.
pub fn check_queries<C: Coord, const D: usize>(t: &RTree<C, D>, bf: &BruteForce<C, D>, rng: &mut Rng, steps: u64) {
    let q = random_query::<C, D>(rng, steps);
    let pred = random_pred(rng);
    let mut s = Stats::default();
    assert_eq!(t.window_ids(&q, pred, &mut s), bf.window_ids(&q, pred, &mut s), "window {pred:?} {q:?}");
    let p = random_point::<C, D>(rng, steps);
    let k = 1 + rng.below(12) as usize;
    let expect = bf.knn_ids(&p, k, &mut s);
    assert_eq!(t.knn_ids(&p, k, &mut s), expect, "knn k={k} at {p:?}");
    let lazy: Vec<(u64, C::Dist)> = t.nearest(p).take(k).map(|n| (n.id, n.dist2)).collect();
    assert_eq!(lazy, expect, "nearest iterator k={k} at {p:?}");
}

/// Interleaved inserts, deletes and queries with invariants after every step.
pub fn workload<C: Coord, const D: usize>(mut t: RTree<C, D>, seed: u64, ops: usize, steps: u64) {
    let mut rng = Rng::new(seed);
    let mut bf = BruteForce::new();
    for (r, id) in t.items() {
        bf.insert(r, id);
    }
    let mut next_id = bf.items.iter().map(|x| x.1 + 1).max().unwrap_or(0);
    for step in 0..ops {
        let roll = rng.below(100);
        // Grow for the first half, shrink afterwards, so condense cascades happen.
        let insert_share = if step < ops / 2 { 60 } else { 30 };
        if roll < insert_share || bf.items.is_empty() {
            let r = random_rect::<C, D>(&mut rng, steps);
            // Reuse an id now and then: ids need not be unique.
            let id = if rng.below(20) == 0 && next_id > 0 { rng.below(next_id) } else { next_id };
            next_id += 1;
            t.insert(r, id);
            bf.insert(r, id);
            assert!(t.last_insert_reinserts().iter().all(|&c| c <= 1), "forced reinsert repeated at one level");
        } else if roll < 85 {
            let (r, id) = bf.items[rng.below(bf.items.len() as u64) as usize];
            assert!(t.remove(&r, id));
            assert!(bf.remove(&r, id));
            let ghost = random_rect::<C, D>(&mut rng, steps);
            assert!(!t.remove(&ghost, u64::MAX));
        } else {
            check_queries(&t, &bf, &mut rng, steps);
        }
        if let Err(e) = t.check_invariants() {
            panic!("step {step}: {e}");
        }
        assert_eq!(t.len(), bf.items.len());
    }
    // Drain to empty.
    while let Some((r, id)) = bf.items.pop() {
        assert!(t.remove(&r, id));
        t.check_invariants().unwrap();
        if bf.items.len() % 7 == 0 {
            check_queries(&t, &bf, &mut rng, steps);
        }
    }
    assert!(t.is_empty());
    assert_eq!(t.height(), 1);
}
