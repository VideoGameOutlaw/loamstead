//! Regression tests for bugs found in review.

use loamstead::disk::PagedFile;
use loamstead::{BruteForce, Grid, Params, Pred, RTree, Rect, SpatialIndex, SplitKind, Stats};

#[test]
fn grid_knn_keeps_items_that_share_an_id() {
    // Ids need not be unique: two different points with the same id in one cell.
    let items = vec![
        (Rect::point([0.10, 0.10]), 5),
        (Rect::point([0.11, 0.10]), 5),
        (Rect::point([0.90, 0.90]), 6),
        (Rect::point([0.10, 0.10]), 5), // an exact duplicate pair
    ];
    let g = Grid::build(&items, 8);
    let mut bf = BruteForce::new();
    for (r, id) in &items {
        bf.insert(*r, *id);
    }
    let mut s = Stats::default();
    for k in 1..=4 {
        assert_eq!(g.knn_ids(&[0.1, 0.1], k, &mut s), bf.knn_ids(&[0.1, 0.1], k, &mut s), "k={k}");
    }
}

#[test]
fn i64_distances_at_the_extremes_stay_exact() {
    // Two squared gaps near 2^127 each: their sum overflows u128.
    let a = [i64::MIN, i64::MIN];
    let p = [i64::MAX, i64::MAX];
    let b = [i64::MIN + 1, i64::MIN];
    let mut t = RTree::new(Params::rstar(8));
    t.insert_point(a, 1);
    t.insert_point(b, 2);
    let (res, _) = t.knn(p, 2);
    assert_eq!(res[0].0, 2, "the point one unit closer must come first");
    assert!(res[0].1 < res[1].1, "distances must differ: {:?}", res);
    // One sum just below 2^128, one just above: the carry decides the order.
    let mut t = RTree::new(Params::rstar(8));
    t.insert_point([i64::MIN, 0], 1); // (2^64-1)^2 + (2^63-1)^2 > 2^128
    t.insert_point([i64::MIN, i64::MAX], 2); // (2^64-1)^2 < 2^128
    let (res, _) = t.knn(p, 2);
    assert_eq!(res.iter().map(|x| x.0).collect::<Vec<_>>(), vec![2, 1]);
    assert_eq!(res[0].1.to_u128(), Some((u64::MAX as u128) * (u64::MAX as u128)));
    assert_eq!(res[1].1.to_u128(), None);
}

#[test]
#[should_panic(expected = "need 2 <= min <= max / 2")]
fn invalid_params_built_by_hand_are_rejected() {
    let p = Params { max: 4, min: 3, split: SplitKind::RStar, reinsert: 1 };
    let _ = RTree::<f64, 2>::new(p);
}

#[test]
#[should_panic(expected = "NaN")]
fn nan_coordinates_are_rejected() {
    let mut t = RTree::new(Params::rstar(8));
    t.insert_point([f64::NAN, 0.0], 1);
}

#[test]
fn two_trees_loaded_from_one_file_do_not_corrupt_it() {
    let path = std::env::temp_dir().join(format!("loamstead-{}-twotrees.ls", std::process::id()));
    let items: Vec<(Rect<f64, 2>, u64)> =
        (0..3000u64).map(|i| (Rect::point([(i % 97) as f64, (i / 97) as f64]), i)).collect();
    let mut t = RTree::bulk_load(Params::rstar(16), items, loamstead::BulkMethod::Str);
    let mut pf = PagedFile::create(&path, 8).unwrap();
    t.save(&mut pf).unwrap();
    let mut a: RTree<f64, 2> = pf.load().unwrap();
    let mut b: RTree<f64, 2> = pf.load().unwrap();
    for (r, id) in a.items().into_iter().take(400) {
        assert!(a.remove(&r, id));
    }
    for (r, id) in b.items().into_iter().skip(1000).take(400) {
        assert!(b.remove(&r, id));
    }
    a.save(&mut pf).unwrap();
    b.save(&mut pf).unwrap();
    drop(pf);
    let mut pf = PagedFile::open(&path, 8).unwrap();
    let all = Rect::new([-1.0, -1.0], [1000.0, 1000.0]);
    let mut s = Stats::default();
    let got = pf.window(&all, Pred::Intersects);
    let _ = std::fs::remove_file(&path);
    assert_eq!(got.unwrap().0, b.window_ids(&all, Pred::Intersects, &mut s));
}

fn temp_path(name: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("loamstead-{}-review-{name}", std::process::id()))
}

fn grid_items(n: u64, offset: u64) -> Vec<(Rect<f64, 2>, u64)> {
    (0..n).map(|i| (Rect::point([(i % 211) as f64 * 0.5, (i / 211) as f64 * 0.5]), offset + i)).collect()
}

fn ids_on_disk(pf: &mut PagedFile) -> Vec<u64> {
    let all = Rect::new([-1e9, -1e9], [1e9, 1e9]);
    pf.window(&all, Pred::Intersects).unwrap().0
}

fn sorted_ids(t: &RTree<f64, 2>) -> Vec<u64> {
    let mut v: Vec<u64> = t.items().into_iter().map(|x| x.1).collect();
    v.sort_unstable();
    v
}

#[test]
fn opening_a_file_does_not_walk_the_tree() {
    let path = temp_path("open.ls");
    let mut t = RTree::bulk_load(Params::rstar(16), grid_items(30_000, 0), loamstead::BulkMethod::Str);
    let mut pf = PagedFile::create(&path, 8).unwrap();
    t.save(&mut pf).unwrap();
    for (r, id) in t.items().into_iter().step_by(3).take(5000) {
        assert!(t.remove(&r, id));
    }
    t.save(&mut pf).unwrap();
    let fl = pf.free_list_pages() as u64;
    assert!(t.node_count() > 1000);
    drop(pf);
    let pf = PagedFile::open(&path, 8).unwrap();
    // Two superblocks, the free-list chain and the root.
    assert_eq!(pf.stats.page_reads, 2 + fl + 1);
    assert_eq!(pf.page_count() as usize - 2 - pf.free_pages() - pf.free_list_pages(), t.node_count());
    let _ = std::fs::remove_file(&path);
}

#[test]
fn torn_superblock_write_falls_back_and_the_file_stays_usable() {
    let path = temp_path("torn.ls");
    let mut t = RTree::new(Params::quadratic(12));
    for (r, id) in grid_items(4000, 0) {
        t.insert(r, id);
    }
    let mut pf = PagedFile::create(&path, 8).unwrap();
    t.save(&mut pf).unwrap(); // generation 1, slot 1
    for (r, id) in t.items().into_iter().take(1500) {
        assert!(t.remove(&r, id));
    }
    t.save(&mut pf).unwrap(); // generation 2, slot 0
    let gen2 = t.clone();
    for (r, id) in grid_items(3000, 100_000) {
        t.insert(r, id);
    }
    t.save(&mut pf).unwrap(); // generation 3, slot 1
    drop(pf);
    // Tear the generation 3 superblock: only its first half reached the disk.
    use std::io::{Seek, SeekFrom, Write};
    let mut f = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
    f.seek(SeekFrom::Start(loamstead::disk::PAGE as u64 + 2048)).unwrap();
    f.write_all(&[0u8; 2048]).unwrap();
    drop(f);
    let mut pf = PagedFile::open(&path, 8).unwrap();
    assert_eq!(pf.header().generation, 2);
    assert_eq!(ids_on_disk(&mut pf), sorted_ids(&gen2));
    // Generation 2's free list must not hand out its own live pages.
    let mut back: RTree<f64, 2> = pf.load().unwrap();
    for (r, id) in grid_items(5000, 200_000) {
        back.insert(r, id);
    }
    back.save(&mut pf).unwrap();
    drop(pf);
    let mut pf = PagedFile::open(&path, 8).unwrap();
    assert_eq!(pf.header().generation, 3);
    assert_eq!(ids_on_disk(&mut pf), sorted_ids(&back));
    let again: RTree<f64, 2> = pf.load().unwrap();
    again.check_invariants().unwrap();
    assert_eq!(pf.page_count() as usize - 2 - pf.free_pages() - pf.free_list_pages(), back.node_count());
    let _ = std::fs::remove_file(&path);
}

#[test]
fn torn_node_page_write_leaves_the_previous_root_intact() {
    let path = temp_path("tornnode.ls");
    let mut t = RTree::bulk_load(Params::rstar(16), grid_items(5000, 0), loamstead::BulkMethod::Hilbert);
    let mut pf = PagedFile::create(&path, 8).unwrap();
    t.save(&mut pf).unwrap();
    let committed = sorted_ids(&t);
    let pages_before = pf.page_count();
    for (r, id) in grid_items(500, 50_000) {
        t.insert(r, id);
    }
    t.save_without_commit(&mut pf).unwrap();
    let pages_after = pf.page_count();
    drop(pf);
    // Tear every page the interrupted save wrote.
    use std::io::{Seek, SeekFrom, Write};
    let mut f = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
    for p in pages_before..pages_after {
        f.seek(SeekFrom::Start(p as u64 * loamstead::disk::PAGE as u64 + 1000)).unwrap();
        f.write_all(&[0xAB; 3000]).unwrap();
    }
    drop(f);
    let mut pf = PagedFile::open(&path, 8).unwrap();
    assert_eq!(pf.header().generation, 1);
    assert_eq!(ids_on_disk(&mut pf), committed);
    // The torn pages are free again.
    assert_eq!(pf.free_pages(), (pages_after - pages_before) as usize);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn saving_a_different_tree_into_a_file_frees_the_old_tree() {
    let path = temp_path("replace.ls");
    let mut a = RTree::bulk_load(Params::rstar(16), grid_items(6000, 0), loamstead::BulkMethod::Str);
    let mut pf = PagedFile::create(&path, 8).unwrap();
    a.save(&mut pf).unwrap();
    let mut b = RTree::bulk_load(Params::rstar(16), grid_items(1000, 9_000), loamstead::BulkMethod::Str);
    b.save(&mut pf).unwrap();
    assert_eq!(pf.page_count() as usize - 2 - pf.free_pages() - pf.free_list_pages(), b.node_count());
    assert_eq!(ids_on_disk(&mut pf), sorted_ids(&b));
    let _ = std::fs::remove_file(&path);
}

#[test]
fn many_saves_with_interrupted_ones_keep_the_page_accounting() {
    let path = temp_path("churn.ls");
    let mut rng = loamstead::data::Rng::new(42);
    let mut t = RTree::new(Params::rstar(10));
    let mut pf = PagedFile::create(&path, 4).unwrap();
    let mut next = 0u64;
    let mut committed = Vec::new();
    for round in 0..40 {
        for _ in 0..rng.below(300) {
            let x = rng.below(400) as f64 * 0.25;
            let y = rng.below(400) as f64 * 0.25;
            t.insert_point([x, y], next);
            next += 1;
        }
        let items = t.items();
        for (r, id) in items.into_iter().filter(|_| rng.below(4) == 0) {
            assert!(t.remove(&r, id));
        }
        if round % 7 == 6 {
            // Crash mid-save, reopen, continue from the committed version.
            t.save_without_commit(&mut pf).unwrap();
            drop(pf);
            pf = PagedFile::open(&path, 4).unwrap();
            assert_eq!(ids_on_disk(&mut pf), committed);
            t = pf.load().unwrap();
        } else {
            t.save(&mut pf).unwrap();
            committed = sorted_ids(&t);
        }
        if round % 5 == 0 {
            drop(pf);
            pf = PagedFile::open(&path, 4).unwrap();
        }
        assert_eq!(ids_on_disk(&mut pf), committed, "round {round}");
        let live = pf.load::<f64, 2>().map(|x| x.node_count()).unwrap_or(0);
        assert_eq!(pf.page_count() as usize - 2 - pf.free_pages() - pf.free_list_pages(), live, "round {round}");
    }
    let _ = std::fs::remove_file(&path);
}

#[test]
fn identical_points_at_the_smallest_fanout_survive_delete_all_and_reinsert() {
    for params in [Params::linear(4), Params::quadratic(4), Params::rstar(4), Params::rstar(5)] {
        let mut t = RTree::<f32, 3>::new(params);
        for round in 0..2 {
            for id in 0..600u64 {
                t.insert_point([1.5, -2.0, 0.0], id);
            }
            // A zero-area line of points next to the pile.
            for id in 600..700u64 {
                t.insert_point([id as f32, -2.0, 0.0], id);
            }
            t.check_invariants().unwrap();
            assert!(!t.remove(&Rect::point([1.5, -2.0, 0.0]), 9999), "round {round}");
            let (near, _) = t.knn([1.5, -2.0, 0.0], 5);
            assert_eq!(near.iter().map(|x| x.0).collect::<Vec<_>>(), vec![0, 1, 2, 3, 4]);
            for id in (0..700u64).rev() {
                let p = if id < 600 { [1.5, -2.0, 0.0] } else { [id as f32, -2.0, 0.0] };
                assert!(t.remove(&Rect::point(p), id));
                t.check_invariants().unwrap();
            }
            assert!(t.is_empty() && t.height() == 1 && t.bounds().is_none());
            assert!(t.knn([0.0, 0.0, 0.0], 3).0.is_empty());
        }
    }
}

#[test]
fn bulk_load_with_negative_and_extreme_coordinates_matches_brute_force() {
    let mut items = Vec::new();
    let mut rng = loamstead::data::Rng::new(5);
    for id in 0..3000u64 {
        let x = (rng.below(2001) as i64 - 1000) * 1_000_000_000_000_000 / 1000;
        let y = (rng.below(2001) as i64 - 1000) * 7;
        items.push((Rect::point([x, y]), id));
    }
    items.push((Rect::point([i64::MIN, i64::MAX]), 5000));
    items.push((Rect::point([i64::MAX, i64::MIN]), 5001));
    let mut bf = BruteForce::new();
    for (r, id) in &items {
        bf.insert(*r, *id);
    }
    for m in [loamstead::BulkMethod::Hilbert, loamstead::BulkMethod::Str] {
        let t = RTree::bulk_load(Params::rstar(8), items.clone(), m);
        t.check_invariants().unwrap();
        let mut s = Stats::default();
        for p in [[0, 0], [i64::MIN, i64::MIN], [i64::MAX, i64::MAX], [-999_000_000_000_000_000, 7000]] {
            assert_eq!(t.knn_ids(&p, 9, &mut s), bf.knn_ids(&p, 9, &mut s), "{m:?} at {p:?}");
        }
        let q = Rect::new([i64::MIN, -100], [0, i64::MAX]);
        assert_eq!(t.window_ids(&q, Pred::Intersects, &mut s), bf.window_ids(&q, Pred::Intersects, &mut s));
    }
}

#[test]
fn distance_join_is_symmetric_and_has_no_duplicate_pairs() {
    let mut rng = loamstead::data::Rng::new(77);
    let mk = |rng: &mut loamstead::data::Rng, n: u64| {
        let mut t = RTree::new(Params::quadratic(6));
        for id in 0..n {
            let x = rng.below(60) as f64;
            let y = rng.below(60) as f64;
            t.insert(Rect::new([x, y], [x + rng.below(3) as f64, y]), id);
        }
        t
    };
    let a = mk(&mut rng, 700);
    let b = mk(&mut rng, 500);
    for d in [0.0f64, 1.0, 2.5] {
        let (ab, _) = a.distance_join(&b, d * d);
        let (ba, _) = b.distance_join(&a, d * d);
        let mut flipped: Vec<(u64, u64)> = ba.into_iter().map(|(x, y)| (y, x)).collect();
        flipped.sort_unstable();
        assert_eq!(ab, flipped, "d={d}");
        let mut dedup = ab.clone();
        dedup.dedup();
        assert_eq!(dedup.len(), ab.len(), "duplicate pairs at d={d}");
    }
}

#[test]
fn points_on_a_line_still_get_a_useful_tree() {
    // Every box has zero area, so area enlargement ties everywhere; without
    // a margin tie-break each insert went down the first child and a tiny
    // window opened most of the tree.
    for p in [Params::linear(16), Params::quadratic(16), Params::rstar(16)] {
        let mut t = RTree::<f64, 2>::new(p);
        let mut rng = loamstead::data::Rng::new(3);
        for id in 0..20_000u64 {
            t.insert_point([rng.f64(), 0.25], id);
        }
        t.check_invariants().unwrap();
        let mut opened = 0;
        for i in 0..200 {
            let x = i as f64 / 200.0;
            let mut it = t.window(Rect::new([x, 0.0], [x + 0.001, 1.0]), Pred::Intersects);
            let _ = it.by_ref().count();
            opened += it.nodes_visited;
        }
        let per_query = opened / 200;
        assert!(
            per_query * 20 < t.node_count(),
            "{:?}: {per_query} of {} nodes per tiny window",
            p.split,
            t.node_count()
        );
    }
}
