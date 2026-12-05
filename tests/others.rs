mod common;

use common::*;
use loamstead::data::{generate, Dataset, Rng};
use loamstead::{BruteForce, BulkMethod, Grid, KdTree, Params, RTree, Rect, SpatialIndex, Stats};

fn compare<I: SpatialIndex<f64, 2>>(idx: &I, bf: &BruteForce<f64, 2>, rng: &mut Rng, steps: u64) {
    let mut s = Stats::default();
    let q = random_query::<f64, 2>(rng, steps);
    let pred = random_pred(rng);
    assert_eq!(idx.window_ids(&q, pred, &mut s), bf.window_ids(&q, pred, &mut s), "{} window", idx.name());
    // Query points sometimes fall outside the data bounds.
    let mut p = random_point::<f64, 2>(rng, steps + 20);
    p[0] -= 5.0;
    let k = 1 + rng.below(15) as usize;
    assert_eq!(idx.knn_ids(&p, k, &mut s), bf.knn_ids(&p, k, &mut s), "{} knn k={k}", idx.name());
}

#[test]
fn grid_random_workload_matches_brute_force() {
    let mut rng = Rng::new(61);
    let mut g = Grid::<f64, 2>::new(Rect::new([0.0, 0.0], [30.0, 30.0]), 12);
    let mut bf = BruteForce::new();
    for step in 0..4000u64 {
        let roll = rng.below(100);
        if roll < 55 || bf.items.is_empty() {
            // Some boxes stick out of the grid bounds.
            let r = random_rect::<f64, 2>(&mut rng, 70);
            g.insert(r, step);
            bf.insert(r, step);
        } else if roll < 80 {
            let (r, id) = bf.items[rng.below(bf.items.len() as u64) as usize];
            assert!(g.remove(&r, id));
            assert!(bf.remove(&r, id));
        } else {
            compare(&g, &bf, &mut rng, 70);
        }
        assert_eq!(g.len(), bf.items.len());
    }
}

#[test]
fn kdtree_matches_brute_force() {
    for (seed, n) in [(71u64, 0usize), (72, 1), (73, 9), (74, 500), (75, 3000)] {
        let mut rng = Rng::new(seed);
        let items: Vec<(Rect<f64, 2>, u64)> = (0..n).map(|i| (random_rect(&mut rng, 60), i as u64)).collect();
        let kd = KdTree::build(items.clone());
        let bf = BruteForce { items };
        for _ in 0..200 {
            compare(&kd, &bf, &mut rng, 60);
        }
    }
}

#[test]
fn all_structures_agree_on_every_dataset() {
    for (i, ds) in Dataset::ALL.iter().enumerate() {
        let items = generate::<2>(*ds, 3000, 80 + i as u64);
        let bf = BruteForce { items: items.clone() };
        let structures: Vec<Box<dyn SpatialIndex<f64, 2>>> = vec![
            Box::new(RTree::bulk_load(Params::rstar(16), items.clone(), BulkMethod::Str)),
            Box::new(RTree::bulk_load(Params::rstar(16), items.clone(), BulkMethod::Hilbert)),
            Box::new(Grid::build(&items, 8)),
            Box::new(KdTree::build(items.clone())),
        ];
        let mut rng = Rng::new(90);
        for _ in 0..100 {
            let x = rng.f64();
            let y = rng.f64();
            let w = rng.f64() * 0.2;
            let q = Rect::new([x, y], [x + w, y + w]);
            let p = [rng.f64(), rng.f64()];
            let mut s = Stats::default();
            let want_w = bf.window_ids(&q, loamstead::Pred::Intersects, &mut s);
            let want_k = bf.knn_ids(&p, 10, &mut s);
            for st in &structures {
                assert_eq!(
                    st.window_ids(&q, loamstead::Pred::Intersects, &mut s),
                    want_w,
                    "{} on {}",
                    st.name(),
                    ds.name()
                );
                assert_eq!(st.knn_ids(&p, 10, &mut s), want_k, "{} on {}", st.name(), ds.name());
            }
        }
    }
}

#[test]
fn three_d_grid_and_kdtree() {
    let mut rng = Rng::new(95);
    let items: Vec<(Rect<i64, 3>, u64)> = (0..1500).map(|i| (random_rect(&mut rng, 50), i)).collect();
    let bf = BruteForce { items: items.clone() };
    let g = Grid::build(&items, 4);
    let kd = KdTree::build(items);
    for _ in 0..200 {
        let q = random_query::<i64, 3>(&mut rng, 50);
        let p = random_point::<i64, 3>(&mut rng, 50);
        let pred = random_pred(&mut rng);
        let mut s = Stats::default();
        let w = bf.window_ids(&q, pred, &mut s);
        let k = bf.knn_ids(&p, 7, &mut s);
        assert_eq!(g.window_ids(&q, pred, &mut s), w);
        assert_eq!(kd.window_ids(&q, pred, &mut s), w);
        assert_eq!(g.knn_ids(&p, 7, &mut s), k);
        assert_eq!(kd.knn_ids(&p, 7, &mut s), k);
    }
}
