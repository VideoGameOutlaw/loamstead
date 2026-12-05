# Loamstead

[Open the live demo](https://videogameoutlaw.github.io/loamstead/)

Loamstead is a spatial indexing library in dependency-free Rust: the R-tree family (Guttman, R*, STR and Hilbert packing), a uniform grid and a k-d tree, with exact nearest-neighbour search and a checksummed copy-on-write file format.

![The R*-tree of 600 clustered points during a best-first 8-NN search; opened nodes are shaded](docs/hero.png)

> Built by Claude Opus 5.5, published as an experiment.

## Features

- **R-tree family.** Guttman's linear and quadratic split, and the R*-tree: overlap-enlargement choose-subtree at the level above the leaves, forced reinsert (once per level per insertion), and the R* split that picks the axis by margin sum and the distribution by overlap, then area.
- **Deletion** with Guttman's condense-tree: underfull nodes on the path are dissolved and their entries reinserted at their own level; the root shrinks when it has one child.
- **Bulk loading** by Sort-Tile-Recursive and by Hilbert order, with exact Hilbert indices in 2D and 3D (and any `D` with `D * bits <= 64`).
- **Queries.** Window queries with three predicates (intersects, contains, within) as a lazy iterator; a lazy best-first nearest iterator (Hjaltason and Samet); a bounded k-NN branch and bound; and a distance join (all pairs within `d`) by synchronized traversal of two trees.
- **Deterministic k-NN.** Every structure computes squared distances with the same function and breaks ties by id, so all of them return identical k-NN lists. For `i64` the distance is exact (a 192-bit sum that cannot overflow); for `f32` it is computed in `f64`, for `f64` in `f64`, so float distances are correctly rounded per step but not exact.
- **Generic** over the dimension (`const D: usize`) and the coordinate type (`f32`, `f64`, `i64`).
- **Comparison structures.** A uniform grid (dynamic) and a median-split k-d tree (bulk built), all behind one `SpatialIndex` trait together with a brute-force reference.
- **Persistence.** 4 KiB pages, CRC-32 per page, copy-on-write saves that rewrite only changed nodes and their ancestors, two superblock slots, a free list stored on disk so opening a file reads a handful of pages whatever the tree size, and reads through `read`/`seek` with a small write-through LRU page cache (no mmap).
- **CLI** for building a file from CSV, querying it, generating datasets and running the benchmarks.
- **Browser page** (WebAssembly, hand-written JavaScript glue, Canvas 2D): the tree's boxes per level, click to add points, drag a window to see the nodes it opens, an animated k-NN frontier, and node-access counts for R*, STR and Hilbert on the same points. It works at 375 px (`docs/mobile.png`).

## How it works

**Insertion.** A new entry descends from the root. In Guttman's trees each step picks the child whose box grows least (ties: least margin growth, then smaller area). In the R*-tree, when the children are leaves, it picks the child whose enlargement adds the least overlap with its siblings. The margin tie-break matters when every box has zero area, for points on a line or a plane: area growth is then zero for every child, and without it every insert went down the first child, so a tiny window opened most of the tree. After the entry lands, the path is walked back up. An overflowing node in the R*-tree first tries a forced reinsert: the 30% of entries farthest from the node's centre are removed, the boxes on the path shrink, and those entries are inserted again, nearest first. This happens at most once per level per insertion; a second overflow on that level splits. Every box on the path is recomputed, so parent boxes stay tight.

**Splits.** Quadratic split seeds with the pair that wastes the most area together, then repeatedly assigns the entry with the strongest preference. Linear split seeds with the pair of greatest normalised separation along any axis and assigns the rest in order. The R* split sorts the entries by lower and by upper edge on each axis, sums the margins of all legal two-way distributions, picks the axis with the smallest sum, and on that axis takes the distribution with the least overlap (ties: least total area). All three respect the minimum fill (40% of the fanout by default), and all three fall back to margin where every area ties at zero.

**Deletion.** The leaf holding the exact (box, id) pair is found by descending only into boxes that contain it. After removal, every node on the path that fell below the minimum is cut out and its entries are kept as orphans tagged with their level; surviving ancestors get recomputed boxes. Orphans are reinserted at their level, highest level first, and a root with a single child is replaced by that child.

**Bulk loading.** Both packers split a run of `k` entries into `ceil(k/M)` groups whose sizes differ by at most one, so every node holds at least `floor(M/2)` entries. STR sorts by the first axis, cuts into `ceil(P^(1/D))` slabs whose boundaries fall on group boundaries, and recurses on the next axis inside each slab. The Hilbert packer quantises box centres to a 2^16 grid per axis, sorts by Hilbert index and cuts the sorted run; upper levels keep that order. The Hilbert index follows Skilling's transpose method (inverse undo of the reflections and exchanges, then Gray coding), with its exact inverse.

**Nearest neighbours.** The lazy iterator keeps one priority queue of nodes and items keyed by exact squared distance (minimum distance for nodes). At equal distance nodes come before items, and items come in id order, so when an item leaves the queue no unopened node can hold a closer item or an equally close item with a smaller id. The bounded k-NN keeps the best `k` so far and discards nodes whose minimum distance exceeds the current `k`-th distance.

**Distance join.** Pairs of nodes from the two trees sit on a stack; a pair is dropped when the minimum distance between its boxes exceeds `d`. Otherwise the taller side is expanded, and two leaves are compared entry by entry.

**Grid and k-d tree.** The grid keeps items in a slot array and lists each item's slot in every cell its box overlaps; a window query reports an item only from the cell holding the low corner of item ∩ window, so there are no duplicates. Its k-NN visits rings of cells, skips slots it has already seen, and stops when the `k`-th distance is below the distance to the unvisited cells. The k-d tree splits at the median of box centres along the widest axis, stores each subtree's bounding box, and reuses the R-tree branch and bound.

**File format.** Pages 0 and 1 are superblock slots; the valid one with the highest generation wins. A save writes, in post order, every node that changed or whose child moved to a new page, each to a free page. It then writes the new free list (unused pages, pages this version stops using, and the pages of the previous free list) as a chain of pages taken from pages the committed version does not use, syncs, writes the next superblock naming the root and the free-list head, and syncs again. Pages of the previous version become reusable only after that commit, so a crash mid-save leaves the last commit readable. Opening reads the two superblocks, the free-list chain and the root page; pages past the committed end (from a save that never committed) are added to the free list. Each page's CRC covers its page number too, so a page written to the wrong place is caught. A tree that was saved to another file, or to an older generation of this one, is written out in full and the committed tree's pages are retired, so two trees loaded from one file cannot overwrite each other's pages.

## Correctness

Every structure is compared with a brute-force scan:

- Random workloads of 2,500 to 4,000 interleaved inserts, deletes and queries for linear, quadratic and R* trees in 2D and 3D with `f32`, `f64` and `i64`, followed by deleting everything. Coordinates sit on a coarse lattice so duplicate points and equal distances are common. Window results (all three predicates), bounded k-NN and the lazy nearest iterator must match exactly, distances included.
- After every operation `check_invariants` verifies that each parent box equals its child's bounding box, fill factors are within min and max, child levels step down by one (so all leaves are at the same depth), the item count matches, and every live node is reachable exactly once. A test also checks that no insertion reinserts twice on a level.
- Bulk-loaded trees of 0 to 2,345 items in 2D and 3D, then further updates on them; a 4,096-point load must give exactly 256 + 16 + 1 nodes.
- Distance joins and self-joins against the nested-loop answer; grid and k-d tree in 2D and 3D, with query points outside the data.
- Hilbert curves on every grid up to 2^6 per axis in 2D and 2^4 in 3D (and 4D at 2^2): bijective, `point(index(p)) == p`, each step moves to an adjacent cell, starts at the origin, and the 2D curve equals the textbook rotate-and-flip curve up to axis order.
- Disk: round trips, queries straight from the file, a save after one deletion writes exactly one root-to-leaf path plus a free-list page and the superblock, a flipped bit and a damaged superblock. Crash tests tear the newest superblock in half and tear every page of an interrupted save; the previous root must open and answer exactly, and the file must stay usable. Opening a 30,000-item file must read exactly 2 superblocks, the free-list chain and the root. A 40-round churn test with interrupted saves and reopens checks after every round that live pages, free pages and free-list pages add up to the file size.
- The CLI as a subprocess: window and k-NN answers against a linear scan for all three build methods, and writing into a closed pipe (`| head`) must exit 0 without a panic.
- Edge cases: NaN coordinates and invalid hand-built `Params` are rejected; `i64` points at the ends of the range give exact, correctly ordered distances; 600 identical points plus a zero-area line at fanout 4 and 5, deleted to empty and reinserted; distance joins are symmetric without duplicate pairs; a doctest shows that changing a tree while a lazy query borrows it does not compile.

`scripts/planted-bugs.sh` first checks that an unmodified copy passes, then plants 14 realistic bugs one at a time and checks that the tests fail for each: k-NN pruning with the maximum instead of the minimum distance, condense-tree keeping only the last dissolved node's orphans, forced reinsert repeated at the same level, a Hilbert exchange step that updates only one axis, parent boxes not enlarged above the first level after an insert, a grid window filter that reports items from the wrong cell, a copy-on-write save that skips ancestors of moved pages, a save that trusts page numbers from an older generation, replacing a tree without freeing the old one, a free list that forgets its own previous pages, a closed pipe reported as an error, a dropped carry in `i64` distances, choose-subtree without the margin tie-break, and grid k-NN deduplicating by id.

## Benchmarks

`loamstead bench` builds every structure on four datasets of 100,000 items and runs 2,000 queries per row. The full output is in [`docs/bench.md`](docs/bench.md). Times there are the median of three runs (`--runs 3`) on a shared, busy x86-64 macOS machine, so they are still noisy; node accesses are exact and do not vary between runs.

Mean node accesses per query (window at 0.1% selectivity / 10-NN):

| dataset | R*-tree | Quadratic | Linear | STR | Hilbert | Grid | k-d tree |
|---|---:|---:|---:|---:|---:|---:|---:|
| uniform | 21.5 / 8.4 | 43.4 / 18.8 | 77.7 / 49.3 | 18.0 / 8.4 | 19.7 / 9.4 | 19.9 / 8.9 | 70.3 / 25.9 |
| clustered | 140.5 / 10.4 | 178.8 / 16.3 | 211.7 / 30.7 | 108.3 / 14.2 | 106.5 / 10.7 | 24.2 / 209.9 | 475.7 / 35.7 |
| skewed | 125.3 / 8.7 | 199.2 / 16.4 | 256.0 / 41.7 | 96.9 / 8.5 | 90.4 / 9.0 | 15.9 / 15.3 | 415.0 / 25.8 |
| roads | 45.0 / 9.0 | 59.7 / 16.0 | 75.9 / 24.2 | 36.1 / 9.8 | 36.3 / 9.9 | 21.7 / 29.4 | 150.6 / 28.0 |

What the run shows:

- Building 100,000 items takes about 30 ms with STR or Hilbert packing, 85 to 100 ms by repeated quadratic or linear insertion, and 410 to 470 ms by R* insertion (210,000 to 245,000 inserts per second; the forced reinserts and the overlap test cost the difference).
- For windows at 0.1% and 1% selectivity the packed trees open 8 to 30% fewer nodes than the R*-tree; at 0.01% they are about even. The R*-tree opens fewer nodes than the quadratic and linear trees everywhere: 1.1 to 6 times fewer, with the largest gaps on small windows.
- For 10-NN the R*-tree and both packed trees open 8 to 14 nodes. The k-d tree opens more buckets (they hold 8 items) yet is often the fastest in wall time, about 4 to 5 µs.
- The grid is good for windows (each cell holds about 8 items), but its k-NN degrades on clustered data: a query point in empty space walks many empty rings (210 cells and about 105 µs for 10-NN, against about 4.5 µs for the R*-tree).
- Deletion is slowest in the linear tree, whose overlapping boxes make the search for the leaf branch more.

## Usage

```sh
cargo test                       # unit, property and brute-force tests
sh scripts/planted-bugs.sh       # every planted bug must be caught
cargo run --release -- gen --dataset roads --n 20000 > roads.csv
cargo run --release -- build roads.csv --method str -o roads.ls
cargo run --release -- query roads.ls --window 0.4,0.4,0.6,0.6
cargo run --release -- query roads.ls --knn 0.5,0.5,10
cargo run --release -- bench --n 100000 --runs 3 --out docs/bench.md
sh scripts/build-web.sh          # the demo page in web/dist
```

As a library:

```rust
use loamstead::{BulkMethod, Params, Pred, RTree, Rect};

let mut t = RTree::<f64, 2>::new(Params::rstar(16));
t.insert(Rect::new([0.0, 0.0], [1.0, 2.0]), 1);
t.insert_point([3.0, 1.0], 2);
let hits: Vec<u64> = t.window(Rect::new([0.5, 0.5], [4.0, 4.0]), Pred::Intersects).map(|(_, id)| id).collect();
let nearest = t.nearest([2.0, 2.0]).next().unwrap(); // lazy, exact order
let (knn, nodes_opened) = t.knn([2.0, 2.0], 2);
let packed = RTree::bulk_load(Params::rstar(16), t.items(), BulkMethod::Hilbert);
```

`scripts/check-web.mjs` is the browser check used during development (Playwright, 1024 px and 375 px with Verdana forced): it drags a window, runs a k-NN animation, adds a point, and fails on blank canvases, overflow or console errors.

## Limitations

- NaN coordinates make `insert`, `bulk_load`, `Grid::insert` and `KdTree::build` panic; there is no fallible variant. A NaN query point gives meaningless (but memory-safe) results.
- Float distances are rounded `f64` arithmetic, not exact: two different points can tie, and then the smaller id wins. Heuristics (area, overlap, margin) are computed in `f64` for every coordinate type.
- The file format stores one tree per file. Opening checks only the superblocks, the free-list chain and the root page; other pages are verified when a query or `load()` reads them. Only the newest superblock is guaranteed readable; the older slot may point at pages a later save reused. A crafted page with a valid checksum whose child pointers form a cycle is caught by `load()` but would make a disk query loop.
- The disk k-NN shares its search with the in-memory one; the disk window query is still separate (eager) code, tested against the in-memory tree. Updates go through `load()` into memory followed by `save()`. There is no concurrent access or locking.
- The linear split assigns entries in input order, so on degenerate data (points on a line) it stays about four times worse than quadratic or R* (in one run on 20,000 points on a line, about 22 nodes per window 0.1% of the line wide, against about 6).
- The CLI handles 2D points only. The browser page uses 2D points with at most 20,000 of them, and rebuilds the packed trees after each added point.
- The grid and k-d tree are for comparison: the grid's size is fixed at build time and the k-d tree is static.
- Benchmark times are medians of three runs on a loaded machine without warm-up control or CPU pinning; treat times as rough and node counts as the comparable figure.

## License

MIT, see [LICENSE](LICENSE).
