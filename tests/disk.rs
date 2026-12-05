mod common;

use common::*;
use loamstead::data::Rng;
use loamstead::disk::{PagedFile, PAGE};
use loamstead::{BruteForce, BulkMethod, Params, Pred, RTree, Rect, SpatialIndex, Stats};
use std::io::{Seek, SeekFrom, Write};
use std::path::PathBuf;

/// A file path in the temp directory, deleted when dropped.
struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
impl std::ops::Deref for Temp {
    type Target = PathBuf;
    fn deref(&self) -> &PathBuf {
        &self.0
    }
}
fn temp(name: &str) -> Temp {
    Temp(std::env::temp_dir().join(format!("loamstead-{}-{name}", std::process::id())))
}

fn items(seed: u64, n: u64) -> Vec<(Rect<f64, 2>, u64)> {
    let mut rng = Rng::new(seed);
    (0..n).map(|i| (random_rect(&mut rng, 200), i)).collect()
}

fn same_answers(pf: &mut PagedFile, t: &RTree<f64, 2>, rng: &mut Rng) {
    for _ in 0..50 {
        let q = random_query::<f64, 2>(rng, 200);
        let pred = random_pred(rng);
        let mut s = Stats::default();
        assert_eq!(pf.window(&q, pred).unwrap().0, t.window_ids(&q, pred, &mut s));
        let p = random_point::<f64, 2>(rng, 200);
        assert_eq!(pf.knn(&p, 9).unwrap(), t.knn_ids(&p, 9, &mut s));
    }
}

#[test]
fn round_trip_and_queries_from_disk() {
    let path = temp("round.ls");
    let mut t = RTree::bulk_load(Params::rstar(32), items(1, 5000), BulkMethod::Str);
    let mut pf = PagedFile::create(&path, 16).unwrap();
    let written = t.save(&mut pf).unwrap();
    assert_eq!(written, t.node_count() + 1, "every node plus one superblock");
    drop(pf);
    let mut pf = PagedFile::open(&path, 8).unwrap();
    assert_eq!(pf.header().generation, 1);
    assert_eq!(pf.free_pages(), 0);
    let mut rng = Rng::new(2);
    same_answers(&mut pf, &t, &mut rng);
    assert!(pf.stats.cache_hits > 0);
    let loaded: RTree<f64, 2> = pf.load().unwrap();
    loaded.check_invariants().unwrap();
    let mut a = loaded.items();
    let mut b = t.items();
    a.sort_by_key(|x| x.1);
    b.sort_by_key(|x| x.1);
    assert_eq!(a, b);
    assert!(pf.load::<f32, 2>().is_err(), "coordinate type is checked");
    assert!(pf.load::<f64, 3>().is_err(), "dimension is checked");
    // A second save without changes writes only the superblock.
    let mut t2 = loaded;
    assert_eq!(t2.save(&mut pf).unwrap(), 1);
}

#[test]
fn copy_on_write_updates_touch_only_one_path() {
    let path = temp("cow.ls");
    let mut t = RTree::bulk_load(Params::rstar(32), items(3, 20000), BulkMethod::Hilbert);
    let mut pf = PagedFile::create(&path, 16).unwrap();
    t.save(&mut pf).unwrap();
    let old_root = pf.header().root_page;
    let old_pages = pf.page_count();
    // Packed leaves are full, so remove (no underflow) rather than insert.
    let (r0, id0) = t.items()[1234];
    assert!(t.remove(&r0, id0));
    let written = t.save(&mut pf).unwrap();
    // One leaf-to-root path, one free-list page and the superblock.
    assert_eq!(pf.free_list_pages(), 1);
    assert_eq!(written, t.height() + 2);
    assert_ne!(pf.header().root_page, old_root);
    assert_eq!(pf.page_count(), old_pages + t.height() as u32 + 1);
    // The superseded pages become free; the next save reuses them.
    let mut rng = Rng::new(4);
    for i in 0..300 {
        let r = random_rect::<f64, 2>(&mut rng, 200);
        t.insert(r, 1_000_000 + i);
    }
    for (r, id) in t.items().into_iter().take(500) {
        assert!(t.remove(&r, id));
    }
    t.save(&mut pf).unwrap();
    drop(pf);
    let mut pf = PagedFile::open(&path, 32).unwrap();
    let reloaded: RTree<f64, 2> = pf.load().unwrap();
    reloaded.check_invariants().unwrap();
    assert_eq!(reloaded.len(), t.len());
    same_answers(&mut pf, &t, &mut rng);
    // Pages used = live nodes plus the free list's own pages; everything
    // else is on the free list.
    assert_eq!(pf.page_count() as usize - 2 - pf.free_pages() - pf.free_list_pages(), t.node_count());
}

#[test]
fn crash_before_commit_keeps_the_last_version() {
    let path = temp("crash.ls");
    let mut t = RTree::new(Params::quadratic(16));
    let base = items(5, 3000);
    for (r, id) in &base {
        t.insert(*r, *id);
    }
    let mut pf = PagedFile::create(&path, 16).unwrap();
    t.save(&mut pf).unwrap();
    let committed = t.clone();
    for (r, id) in items(6, 2000) {
        t.insert(r, id + 10_000);
    }
    t.save_without_commit(&mut pf).unwrap();
    drop(pf);
    let mut pf = PagedFile::open(&path, 16).unwrap();
    assert_eq!(pf.header().generation, 1);
    assert_eq!(pf.header().len, 3000);
    let mut rng = Rng::new(7);
    same_answers(&mut pf, &committed, &mut rng);
    // The torn pages are reclaimed.
    assert!(pf.free_pages() > 0);
}

#[test]
fn checksums_catch_corruption() {
    let path = temp("corrupt.ls");
    let mut t = RTree::bulk_load(Params::rstar(16), items(8, 2000), BulkMethod::Str);
    let mut pf = PagedFile::create(&path, 4).unwrap();
    t.save(&mut pf).unwrap();
    let root = pf.header().root_page;
    drop(pf);
    // Flip one bit inside the root page.
    let mut f = std::fs::OpenOptions::new().write(true).read(true).open(path.as_path()).unwrap();
    let off = root as u64 * PAGE as u64 + 100;
    f.seek(SeekFrom::Start(off)).unwrap();
    let mut b = [0u8; 1];
    std::io::Read::read_exact(&mut f, &mut b).unwrap();
    f.seek(SeekFrom::Start(off)).unwrap();
    f.write_all(&[b[0] ^ 0x10]).unwrap();
    drop(f);
    let err = PagedFile::open(&path, 4).err().expect("corruption must be reported");
    assert!(err.to_string().contains("checksum"), "{err}");
}

#[test]
fn superblock_damage_falls_back_to_the_older_slot() {
    let path = temp("super.ls");
    let mut t = RTree::new(Params::rstar(16));
    for (r, id) in items(9, 500) {
        t.insert(r, id);
    }
    let mut pf = PagedFile::create(&path, 4).unwrap();
    t.save(&mut pf).unwrap(); // generation 1 -> slot 1
    let snapshot = t.clone();
    let mut bf = BruteForce::new();
    for (r, id) in snapshot.items() {
        bf.insert(r, id);
    }
    t.insert(Rect::point([0.0, 0.0]), 77_777);
    t.save(&mut pf).unwrap(); // generation 2 -> slot 0
    drop(pf);
    let mut f = std::fs::OpenOptions::new().write(true).open(path.as_path()).unwrap();
    f.seek(SeekFrom::Start(10)).unwrap();
    f.write_all(&[0xFF, 0xFF]).unwrap();
    drop(f);
    let mut pf = PagedFile::open(&path, 4).unwrap();
    // Generation 1 is still intact because generation 2 wrote new pages.
    assert_eq!(pf.header().generation, 1);
    let mut s = Stats::default();
    let all = Rect::new([-1.0, -1.0], [1000.0, 1000.0]);
    assert_eq!(pf.window(&all, Pred::Intersects).unwrap().0, bf.window_ids(&all, Pred::Intersects, &mut s));
}

#[test]
fn three_d_i64_on_disk() {
    let path = temp("i64.ls");
    let mut rng = Rng::new(10);
    let its: Vec<(Rect<i64, 3>, u64)> = (0..3000).map(|i| (random_rect(&mut rng, 400), i)).collect();
    let mut t = RTree::bulk_load(Params::rstar(24), its, BulkMethod::Hilbert);
    let mut pf = PagedFile::create(&path, 8).unwrap();
    t.save(&mut pf).unwrap();
    for _ in 0..50 {
        let p = random_point::<i64, 3>(&mut rng, 400);
        let mut s = Stats::default();
        assert_eq!(pf.knn(&p, 5).unwrap(), t.knn_ids(&p, 5, &mut s));
    }
}

#[test]
fn saves_after_inserts_that_do_not_grow_any_box() {
    // Duplicates of existing points change a leaf but no bounding box, so
    // only the leaf is dirty; its ancestors must still be rewritten because
    // the leaf moved to a new page.
    let path = temp("dup.ls");
    let mut t = RTree::new(Params::rstar(12));
    for (r, id) in items(11, 2000) {
        t.insert(r, id);
    }
    let mut pf = PagedFile::create(&path, 8).unwrap();
    t.save(&mut pf).unwrap();
    let existing = t.items();
    for (i, (r, _)) in existing.iter().step_by(37).take(40).enumerate() {
        t.insert(*r, 50_000 + i as u64);
        t.save(&mut pf).unwrap();
        let mut back = PagedFile::open(&path, 8).unwrap();
        let loaded: RTree<f64, 2> = back.load().unwrap();
        loaded.check_invariants().unwrap();
        let mut s = Stats::default();
        assert_eq!(back.window(r, Pred::Intersects).unwrap().0, t.window_ids(r, Pred::Intersects, &mut s));
    }
}
