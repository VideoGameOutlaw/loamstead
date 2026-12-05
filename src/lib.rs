//! Loamstead: dependency-free spatial indexes.
//!
//! * [`RTree`]: Guttman linear and quadratic split, the R*-tree, deletion with
//!   condense-tree, and bulk loading by STR or Hilbert order.
//! * [`Grid`] and [`KdTree`] for comparison, all behind [`SpatialIndex`].
//! * [`disk`]: a paged, checksummed, copy-on-write file format.
//!
//! Everything is generic over the dimension `D` (2 or 3 in practice) and the
//! coordinate type (`f32`, `f64`, `i64`).

pub mod data;
pub mod disk;
pub mod geom;
pub mod grid;
pub mod hilbert;
pub mod index;
pub mod kdtree;
pub mod rtree;
#[cfg(target_arch = "wasm32")]
mod wasm;

pub use geom::{Coord, Pred, Rect, WideDist};
pub use grid::Grid;
pub use index::{BruteForce, SpatialIndex, Stats};
pub use kdtree::KdTree;
pub use rtree::{BulkMethod, Params, RTree, SplitKind};

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;
