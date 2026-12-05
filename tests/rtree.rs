mod common;

use common::*;
use loamstead::data::Rng;
use loamstead::{BruteForce, BulkMethod, Params, Pred, RTree, Rect, SpatialIndex, Stats};

#[test]
fn rstar_2d_f64_random_workload() {
    workload(RTree::<f64, 2>::new(Params::rstar(8)), 1, 3000, 60);
}

#[test]
fn quadratic_2d_f64_random_workload() {
    workload(RTree::<f64, 2>::new(Params::quadratic(6)), 2, 3000, 60);
}

#[test]
fn linear_2d_f64_random_workload() {
    workload(RTree::<f64, 2>::new(Params::linear(6)), 3, 3000, 60);
}

#[test]
fn rstar_3d_f32_random_workload() {
    workload(RTree::<f32, 3>::new(Params::rstar(10)), 4, 2500, 20);
}

#[test]
fn quadratic_3d_i64_random_workload() {
    workload(RTree::<i64, 3>::new(Params::quadratic(8)), 5, 2500, 40);
}

#[test]
fn linear_3d_f64_random_workload() {
    workload(RTree::<f64, 3>::new(Params::linear(7)), 6, 2500, 20);
}

#[test]
fn rstar_2d_i64_large_fanout() {
    workload(RTree::<i64, 2>::new(Params::rstar(32)), 7, 4000, 200);
}

#[test]
fn bulk_loaded_trees_are_valid_and_exact() {
    for method in [BulkMethod::Str, BulkMethod::Hilbert] {
        for &n in &[0usize, 1, 5, 16, 17, 100, 257, 1000, 2345] {
            let mut rng = Rng::new(n as u64 + 11);
            let items: Vec<(Rect<f64, 2>, u64)> = (0..n).map(|i| (random_rect(&mut rng, 80), i as u64)).collect();
            let t = RTree::bulk_load(Params::rstar(16), items.clone(), method);
            t.check_invariants().unwrap_or_else(|e| panic!("{method:?} n={n}: {e}"));
            let bf = BruteForce { items };
            for _ in 0..40 {
                check_queries(&t, &bf, &mut rng, 80);
            }
            let items3: Vec<(Rect<f32, 3>, u64)> = (0..n).map(|i| (random_rect(&mut rng, 30), i as u64)).collect();
            let t3 = RTree::bulk_load(Params::quadratic(9), items3.clone(), method);
            t3.check_invariants().unwrap_or_else(|e| panic!("3D {method:?} n={n}: {e}"));
            let bf3 = BruteForce { items: items3 };
            for _ in 0..40 {
                check_queries(&t3, &bf3, &mut rng, 30);
            }
        }
    }
}

#[test]
fn bulk_loaded_tree_accepts_updates() {
    for (seed, method) in [(21, BulkMethod::Str), (22, BulkMethod::Hilbert)] {
        let mut rng = Rng::new(seed);
        let items: Vec<(Rect<f64, 2>, u64)> = (0..600).map(|i| (random_rect(&mut rng, 60), i)).collect();
        workload(RTree::bulk_load(Params::rstar(8), items, method), seed, 1500, 60);
    }
}

#[test]
fn bulk_leaves_are_packed_full() {
    let mut rng = Rng::new(9);
    let items: Vec<(Rect<f64, 2>, u64)> = (0..4096).map(|i| (Rect::point([rng.f64(), rng.f64()]), i)).collect();
    for method in [BulkMethod::Str, BulkMethod::Hilbert] {
        let t = RTree::bulk_load(Params::rstar(16), items.clone(), method);
        // 4096 = 16^3: a perfect tree of 256 leaves, 16 inner nodes and a root.
        assert_eq!(t.height(), 3);
        assert_eq!(t.node_count(), 256 + 16 + 1);
    }
}

#[test]
fn distance_join_matches_brute_force() {
    let mut rng = Rng::new(31);
    let a: Vec<(Rect<f64, 2>, u64)> = (0..700).map(|i| (random_rect(&mut rng, 100), i)).collect();
    let b: Vec<(Rect<f64, 2>, u64)> = (0..500).map(|i| (random_rect(&mut rng, 100), 10_000 + i)).collect();
    let ta = RTree::bulk_load(Params::rstar(10), a.clone(), BulkMethod::Str);
    let mut tb = RTree::new(Params::quadratic(6));
    for (r, id) in &b {
        tb.insert(*r, *id);
    }
    let (ba, bb) = (BruteForce { items: a }, BruteForce { items: b });
    for d in [0.0, 0.5, 1.5, 4.0] {
        let d2 = d * d;
        let (got, visited) = ta.distance_join(&tb, d2);
        assert_eq!(got, ba.distance_join(&bb, d2), "d = {d}");
        assert!(visited > 0);
        let (selfj, _) = ta.distance_join(&ta, d2);
        assert_eq!(selfj, ba.distance_join(&ba, d2), "self join d = {d}");
    }
}

#[test]
fn iterators_are_lazy() {
    let mut rng = Rng::new(41);
    let items: Vec<(Rect<f64, 2>, u64)> = (0..5000).map(|i| (Rect::point([rng.f64(), rng.f64()]), i)).collect();
    let t = RTree::bulk_load(Params::rstar(16), items, BulkMethod::Hilbert);
    let all = Rect::new([0.0, 0.0], [1.0, 1.0]);
    let mut it = t.window(all, Pred::Intersects);
    assert!(it.next().is_some());
    // One path from the root to a leaf.
    assert_eq!(it.nodes_visited, t.height());
    let mut nn = t.nearest([0.5, 0.5]);
    let first = nn.next().unwrap();
    assert!(nn.nodes_visited < 20, "{} nodes for the first neighbour", nn.nodes_visited);
    let (k1, _) = t.knn([0.5, 0.5], 1);
    assert_eq!(k1[0].0, first.id);
}

#[test]
fn knn_ties_are_broken_by_id() {
    let mut t = RTree::<i64, 2>::new(Params::rstar(4));
    // Eight points at squared distance 25 from the origin, inserted in a scrambled id order.
    let pts = [[3, 4], [4, 3], [-3, 4], [-4, 3], [3, -4], [4, -3], [-3, -4], [-4, -3]];
    for (i, p) in pts.iter().enumerate() {
        t.insert_point(*p, (i as u64 * 5) % 8);
    }
    t.insert_point([5, 5], 100);
    let (res, _) = t.knn([0, 0], 3);
    let res: Vec<(u64, Option<u128>)> = res.into_iter().map(|(id, d)| (id, d.to_u128())).collect();
    assert_eq!(res, vec![(0, Some(25)), (1, Some(25)), (2, Some(25))]);
    let order: Vec<u64> = t.nearest([0, 0]).map(|n| n.id).collect();
    assert_eq!(order, vec![0, 1, 2, 3, 4, 5, 6, 7, 100]);
}

#[test]
fn window_predicates_have_known_answers() {
    let mut t = RTree::<f64, 2>::new(Params::quadratic(4));
    t.insert(Rect::new([0.0, 0.0], [10.0, 10.0]), 1); // big
    t.insert(Rect::new([2.0, 2.0], [3.0, 3.0]), 2); // small inside the query
    t.insert(Rect::new([4.0, 4.0], [12.0, 5.0]), 3); // crosses the query edge
    t.insert(Rect::new([20.0, 20.0], [21.0, 21.0]), 4); // far away
    let q = Rect::new([1.0, 1.0], [6.0, 6.0]);
    let mut s = Stats::default();
    assert_eq!(t.window_ids(&q, Pred::Intersects, &mut s), vec![1, 2, 3]);
    assert_eq!(t.window_ids(&q, Pred::Within, &mut s), vec![2]);
    assert_eq!(t.window_ids(&q, Pred::Contains, &mut s), vec![1]);
}

#[test]
fn rstar_beats_linear_on_node_accesses() {
    let mut rng = Rng::new(51);
    let pts: Vec<[f64; 2]> = (0..8000).map(|_| [rng.f64(), rng.f64()]).collect();
    let mut lin = RTree::new(Params::linear(16));
    let mut rs = RTree::new(Params::rstar(16));
    for (i, p) in pts.iter().enumerate() {
        lin.insert_point(*p, i as u64);
        rs.insert_point(*p, i as u64);
    }
    let (mut a, mut b) = (Stats::default(), Stats::default());
    for _ in 0..300 {
        let x = rng.f64() * 0.95;
        let y = rng.f64() * 0.95;
        let q = Rect::new([x, y], [x + 0.05, y + 0.05]);
        assert_eq!(lin.window_ids(&q, Pred::Intersects, &mut a), rs.window_ids(&q, Pred::Intersects, &mut b));
    }
    assert!(b.nodes < a.nodes, "R* {} vs linear {}", b.nodes, a.nodes);
}
