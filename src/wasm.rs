//! WebAssembly exports for the demo page. Plain `extern "C"` functions and a
//! shared f64 output buffer; the JavaScript glue reads it through the memory.

use crate::data::{generate, Dataset, Rng};
use crate::rtree::TraceEvent;
use crate::{BulkMethod, Params, Pred, RTree, Rect};
use std::cell::RefCell;

struct State {
    points: Vec<[f64; 2]>,
    trees: Vec<RTree<f64, 2>>,
    fanout: usize,
    out: Vec<f64>,
    results: u32,
}

thread_local! {
    static STATE: RefCell<State> = const {
        RefCell::new(State { points: Vec::new(), trees: Vec::new(), fanout: 8, out: Vec::new(), results: 0 })
    };
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

fn items(s: &State) -> Vec<(Rect<f64, 2>, u64)> {
    s.points.iter().enumerate().map(|(i, p)| (Rect::point(*p), i as u64)).collect()
}

fn rebuild(s: &mut State) {
    let items = items(s);
    let mut rstar = RTree::new(Params::rstar(s.fanout));
    for (r, id) in &items {
        rstar.insert(*r, *id);
    }
    let str_tree = RTree::bulk_load(Params::rstar(s.fanout), items.clone(), BulkMethod::Str);
    let hil = RTree::bulk_load(Params::rstar(s.fanout), items, BulkMethod::Hilbert);
    s.trees = vec![rstar, str_tree, hil];
}

fn tree(s: &State, which: u32) -> &RTree<f64, 2> {
    &s.trees[(which as usize).min(s.trees.len() - 1)]
}

/// Replaces the point set with a generated dataset (0 uniform, 1 clustered,
/// 2 skewed, 3 road segment centres) and rebuilds.
#[no_mangle]
pub extern "C" fn ls_generate(kind: u32, n: u32, seed: u32) {
    with(|s| {
        let ds = match kind {
            1 => Dataset::Clustered,
            2 => Dataset::Skewed,
            3 => Dataset::Roads,
            _ => Dataset::Uniform,
        };
        s.points = generate::<2>(ds, n.min(20000) as usize, seed as u64).iter().map(|(r, _)| r.center()).collect();
        rebuild(s);
    })
}

#[no_mangle]
pub extern "C" fn ls_set_fanout(m: u32) {
    with(|s| {
        s.fanout = (m as usize).clamp(4, 64);
        rebuild(s);
    })
}

/// Adds a point: inserted into the R*-tree; the packed trees are rebuilt.
#[no_mangle]
pub extern "C" fn ls_add_point(x: f64, y: f64) {
    with(|s| {
        if !x.is_finite() || !y.is_finite() || s.points.len() >= 20000 {
            return;
        }
        let id = s.points.len() as u64;
        s.points.push([x, y]);
        if s.trees.is_empty() {
            rebuild(s);
            return;
        }
        s.trees[0].insert_point([x, y], id);
        let items = items(s);
        s.trees[1] = RTree::bulk_load(Params::rstar(s.fanout), items.clone(), BulkMethod::Str);
        s.trees[2] = RTree::bulk_load(Params::rstar(s.fanout), items, BulkMethod::Hilbert);
    })
}

#[no_mangle]
pub extern "C" fn ls_out_ptr() -> *const f64 {
    with(|s| s.out.as_ptr())
}

/// Copies the points (x, y pairs) to the output buffer; returns the count.
#[no_mangle]
pub extern "C" fn ls_points() -> u32 {
    with(|s| {
        s.out = s.points.iter().flat_map(|p| [p[0], p[1]]).collect();
        s.points.len() as u32
    })
}

#[no_mangle]
pub extern "C" fn ls_height(which: u32) -> u32 {
    with(|s| if s.trees.is_empty() { 0 } else { tree(s, which).height() as u32 })
}

#[no_mangle]
pub extern "C" fn ls_node_count(which: u32) -> u32 {
    with(|s| if s.trees.is_empty() { 0 } else { tree(s, which).node_count() as u32 })
}

/// Writes every node as (level, x0, y0, x1, y1, node id); returns the count.
#[no_mangle]
pub extern "C" fn ls_nodes(which: u32) -> u32 {
    with(|s| {
        let mut out = Vec::new();
        if !s.trees.is_empty() {
            let t = tree(s, which);
            if let Some(b) = t.bounds() {
                let mut stack = vec![(t.root(), b)];
                while let Some((n, r)) = stack.pop() {
                    let node = t.node(n);
                    out.extend_from_slice(&[node.level as f64, r.min[0], r.min[1], r.max[0], r.max[1], n as f64]);
                    if node.level > 0 {
                        for e in &node.entries {
                            stack.push((e.ptr as u32, e.rect));
                        }
                    }
                }
            }
        }
        s.out = out;
        (s.out.len() / 6) as u32
    })
}

/// Window query: writes visited node ids then result item ids; returns the
/// number of visited nodes. `ls_result_count` gives the number of results.
#[no_mangle]
pub extern "C" fn ls_window(which: u32, x0: f64, y0: f64, x1: f64, y1: f64) -> u32 {
    with(|s| {
        s.out.clear();
        s.results = 0;
        if s.trees.is_empty() {
            return 0;
        }
        let mut it = tree(s, which).window_traced(Rect::new([x0, y0], [x1, y1]), Pred::Intersects);
        let ids: Vec<f64> = it.by_ref().map(|(_, id)| id as f64).collect();
        let mut out: Vec<f64> = it.trace.take().unwrap_or_default().into_iter().map(|n| n as f64).collect();
        let nv = out.len() as u32;
        s.results = ids.len() as u32;
        out.extend(ids);
        s.out = out;
        nv
    })
}

#[no_mangle]
pub extern "C" fn ls_result_count() -> u32 {
    with(|s| s.results)
}

/// Best-first k-NN trace: writes (kind, id, distance) triples, kind 0 for a
/// node expansion and 1 for a reported item; returns the triple count.
#[no_mangle]
pub extern "C" fn ls_knn_trace(which: u32, x: f64, y: f64, k: u32) -> u32 {
    with(|s| {
        s.out.clear();
        if s.trees.is_empty() {
            return 0;
        }
        let mut it = tree(s, which).nearest_traced([x, y]);
        let _ = it.by_ref().take(k as usize).count();
        let mut out = Vec::new();
        for ev in it.trace.take().unwrap_or_default() {
            match ev {
                TraceEvent::Expand { node, dist2 } => out.extend_from_slice(&[0.0, node as f64, dist2.sqrt()]),
                TraceEvent::Report { id, dist2 } => out.extend_from_slice(&[1.0, id as f64, dist2.sqrt()]),
            }
        }
        s.out = out;
        (s.out.len() / 3) as u32
    })
}

/// Mean node accesses of the three trees for `count` random square windows
/// of side `size` and for 10-NN at random points. Writes six numbers:
/// window (R*, STR, Hilbert) then 10-NN (R*, STR, Hilbert).
#[no_mangle]
pub extern "C" fn ls_compare(size: f64, count: u32, seed: u32) -> u32 {
    with(|s| {
        let mut out = vec![0.0; 6];
        if !s.trees.is_empty() && count > 0 {
            let mut rng = Rng::new(seed as u64);
            for _ in 0..count {
                let x = rng.f64() * (1.0 - size);
                let y = rng.f64() * (1.0 - size);
                let px = rng.f64();
                let py = rng.f64();
                for (i, t) in s.trees.iter().enumerate() {
                    let mut it = t.window(Rect::new([x, y], [x + size, y + size]), Pred::Intersects);
                    let _ = it.by_ref().count();
                    out[i] += it.nodes_visited as f64;
                    out[3 + i] += t.knn([px, py], 10).1 as f64;
                }
            }
            for v in out.iter_mut() {
                *v /= count as f64;
            }
        }
        s.out = out;
        6
    })
}
