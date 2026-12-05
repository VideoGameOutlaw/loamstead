//! `loamstead bench`: build, update and query timings plus node accesses for
//! every structure on four datasets. Results go to stdout as Markdown;
//! `--runs R` repeats every measurement and reports medians.

use crate::{flag, note, Res};
use loamstead::data::{generate, Dataset, Rng};
use loamstead::{BulkMethod, Grid, KdTree, Params, Pred, RTree, Rect, SpatialIndex, Stats};
use std::fmt::Write as _;
use std::time::Instant;

const FANOUT: usize = 16;

struct Built {
    name: &'static str,
    index: Box<dyn SpatialIndex<f64, 2>>,
    build_ms: f64,
    /// (inserts per second, deletes per second) for dynamic structures.
    updates: Option<(f64, f64)>,
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1e3
}

fn dynamic_tree(
    params: Params,
    items: &[(Rect<f64, 2>, u64)],
    victims: &[(Rect<f64, 2>, u64)],
) -> (RTree<f64, 2>, f64, f64, f64) {
    let t0 = Instant::now();
    let mut t = RTree::new(params);
    for (r, id) in items {
        t.insert(*r, *id);
    }
    let build = ms(t0);
    let ins = items.len() as f64 / (build / 1e3);
    let mut t2 = t.clone();
    let t1 = Instant::now();
    for (r, id) in victims {
        assert!(t2.remove(r, *id));
    }
    let del = victims.len() as f64 / t1.elapsed().as_secs_f64();
    (t, build, ins, del)
}

fn build_all(items: &[(Rect<f64, 2>, u64)], rng: &mut Rng) -> Vec<Built> {
    let mut victims: Vec<(Rect<f64, 2>, u64)> = Vec::new();
    for _ in 0..items.len() / 10 {
        victims.push(items[rng.below(items.len() as u64) as usize]);
    }
    victims.sort_by_key(|v| v.1);
    victims.dedup_by_key(|v| v.1);
    let mut out = Vec::new();
    for (name, params) in [
        ("R*-tree", Params::rstar(FANOUT)),
        ("Quadratic", Params::quadratic(FANOUT)),
        ("Linear", Params::linear(FANOUT)),
    ] {
        let (t, build_ms, ins, del) = dynamic_tree(params, items, &victims);
        out.push(Built { name, index: Box::new(t), build_ms, updates: Some((ins, del)) });
    }
    for (name, m) in [("STR", BulkMethod::Str), ("Hilbert", BulkMethod::Hilbert)] {
        let t0 = Instant::now();
        let t = RTree::bulk_load(Params::rstar(FANOUT), items.to_vec(), m);
        out.push(Built { name, index: Box::new(t), build_ms: ms(t0), updates: None });
    }
    let t0 = Instant::now();
    let mut g = Grid::build(items, 8);
    let build_ms = ms(t0);
    let t1 = Instant::now();
    for (r, id) in &victims {
        assert!(g.remove(r, *id));
    }
    let del = victims.len() as f64 / t1.elapsed().as_secs_f64();
    let g = Grid::build(items, 8);
    out.push(Built {
        name: "Grid",
        index: Box::new(g),
        build_ms,
        updates: Some((items.len() as f64 / (build_ms / 1e3), del)),
    });
    let t0 = Instant::now();
    let kd = KdTree::build(items.to_vec());
    out.push(Built { name: "k-d tree", index: Box::new(kd), build_ms: ms(t0), updates: None });
    out
}

/// Square windows centred on data items covering `sel` of the unit square.
fn windows(items: &[(Rect<f64, 2>, u64)], sel: f64, q: usize, rng: &mut Rng) -> Vec<Rect<f64, 2>> {
    let half = sel.sqrt() / 2.0;
    (0..q)
        .map(|_| {
            let c = items[rng.below(items.len() as u64) as usize].0.center();
            Rect::new([c[0] - half, c[1] - half], [c[0] + half, c[1] + half])
        })
        .collect()
}

pub fn run(args: &[String], out: &mut impl std::io::Write) -> Res {
    let n: usize = flag(args, "--n").unwrap_or("100000").parse().map_err(|_| "bad --n")?;
    let q: usize = flag(args, "--queries").unwrap_or("2000").parse().map_err(|_| "bad --queries")?;
    let runs: usize = flag(args, "--runs").unwrap_or("1").parse().map_err(|_| "bad --runs")?;
    if n < 100 || q == 0 || runs == 0 {
        return Err("need --n >= 100, --queries >= 1 and --runs >= 1".into());
    }
    let mut md = String::new();
    let _ = writeln!(md, "# Benchmarks\n");
    let _ = writeln!(
        md,
        "{n} items per dataset, {q} queries per row, fanout {FANOUT} (R-trees), 8 items per cell (grid), 8 per bucket (k-d tree). \
         Times are wall clock on one thread; node accesses count nodes, cells or buckets opened. \
         Window queries are squares centred on data items; selectivity is the window's share of the unit square. \
         Every time and rate is the median of {runs} run(s).\n"
    );
    for ds in Dataset::ALL {
        let items = generate::<2>(ds, n, 7);
        let mut med = Medians::default();
        let mut section = String::new();
        // Each run rewrites the section with the medians so far, so the
        // last run leaves the median of all runs.
        for _ in 0..runs {
            med.slot = 0;
            section.clear();
            let md = &mut section;
            let mut rng = Rng::new(99);
            let built = build_all(&items, &mut rng);
            let _ = writeln!(md, "## {} ({})\n", ds.name(), describe(ds));
            let _ = writeln!(md, "| structure | build ms | inserts/s | deletes/s |\n|---|---:|---:|---:|");
            for b in &built {
                let build_ms = med.put(b.build_ms);
                let (i, d) = match b.updates {
                    Some((i, d)) => (format!("{:.0}", med.put(i)), format!("{:.0}", med.put(d))),
                    None => ("static".into(), "static".into()),
                };
                let _ = writeln!(md, "| {} | {:.1} | {i} | {d} |", b.name, build_ms);
            }
            let mut header = String::from("\n| query |");
            let mut rule = String::from("|---|");
            for b in &built {
                let _ = write!(header, " {} |", b.name);
                rule.push_str("---:|");
            }
            let _ = writeln!(md, "{header}\n{rule}");
            for sel in [0.0001, 0.001, 0.01] {
                let ws = windows(&items, sel, q, &mut rng);
                let mut row = format!("| window {}% |", sel * 100.0);
                let mut counts = None;
                for b in &built {
                    let mut s = Stats::default();
                    let mut total = 0usize;
                    let t0 = Instant::now();
                    for w in &ws {
                        total += b.index.window_ids(w, Pred::Intersects, &mut s).len();
                    }
                    let us = med.put(t0.elapsed().as_secs_f64() * 1e6 / q as f64);
                    if *counts.get_or_insert(total) != total {
                        return Err(format!("{} disagrees on window results", b.name).into());
                    }
                    let _ = write!(row, " {us:.1} µs / {:.1} |", s.nodes as f64 / q as f64);
                }
                let _ = writeln!(md, "{row}");
            }
            for k in [1usize, 10, 100] {
                let pts: Vec<[f64; 2]> = (0..q).map(|_| [rng.f64(), rng.f64()]).collect();
                let mut row = format!("| {k}-NN |");
                let mut check = None;
                for b in &built {
                    let mut s = Stats::default();
                    let mut sum = 0u64;
                    let t0 = Instant::now();
                    for p in &pts {
                        sum = sum.wrapping_add(b.index.knn_ids(p, k, &mut s).iter().map(|x| x.0).sum::<u64>());
                    }
                    let us = med.put(t0.elapsed().as_secs_f64() * 1e6 / q as f64);
                    if *check.get_or_insert(sum) != sum {
                        return Err(format!("{} disagrees on k-NN results", b.name).into());
                    }
                    let _ = write!(row, " {us:.1} µs / {:.1} |", s.nodes as f64 / q as f64);
                }
                let _ = writeln!(md, "{row}");
            }
            let _ = writeln!(md, "\nEach cell: mean latency / mean node accesses per query.\n");
        }
        md.push_str(&section);
        note(format_args!("done: {}", ds.name()));
    }
    match flag(args, "--out") {
        Some(path) => std::fs::write(path, &md).map_err(|e| format!("{path}: {e}"))?,
        None => out.write_all(md.as_bytes())?,
    }
    Ok(())
}

/// Collects one sample per timing slot per run and reports running medians.
#[derive(Default)]
struct Medians {
    samples: Vec<Vec<f64>>,
    slot: usize,
}

impl Medians {
    fn put(&mut self, v: f64) -> f64 {
        if self.slot == self.samples.len() {
            self.samples.push(Vec::new());
        }
        let s = &mut self.samples[self.slot];
        self.slot += 1;
        s.push(v);
        let mut t = s.clone();
        t.sort_by(f64::total_cmp);
        let m = t.len();
        if m % 2 == 1 {
            t[m / 2]
        } else {
            (t[m / 2 - 1] + t[m / 2]) / 2.0
        }
    }
}

fn describe(ds: Dataset) -> &'static str {
    match ds {
        Dataset::Uniform => "points uniform in the unit square",
        Dataset::Clustered => "points in 24 Gaussian blobs",
        Dataset::Skewed => "points with x = u^3, y = v^3",
        Dataset::Roads => "line-segment boxes of a synthetic road network",
    }
}
