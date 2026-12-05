//! Coordinate types and axis-aligned rectangles.

use std::fmt::Debug;

/// A coordinate type. Distances are computed exactly in an associated
/// `Dist` type so that nearest-neighbour ordering never depends on rounding
/// differences between two code paths.
pub trait Coord: Copy + PartialOrd + Debug + Default + Send + Sync + 'static {
    /// Squared-distance type (f64 for floats, [`WideDist`] for i64).
    type Dist: Copy + PartialOrd + Debug + Default + Send + Sync + 'static;
    /// Tag stored in the file header.
    const TAG: u8;
    fn to_f64(self) -> f64;
    fn from_f64(v: f64) -> Self;
    /// `(a - b)^2` for `a >= b`.
    fn sq_gap(a: Self, b: Self) -> Self::Dist;
    fn dist_add(a: Self::Dist, b: Self::Dist) -> Self::Dist;
    fn dist_to_f64(d: Self::Dist) -> f64;
    fn to_bits(self) -> u64;
    fn from_bits(b: u64) -> Self;
    fn zero() -> Self {
        Self::default()
    }
    /// True for a float NaN. Such coordinates are rejected on insert.
    #[allow(clippy::eq_op)]
    fn is_nan(self) -> bool {
        self != self
    }
    fn min_c(self, o: Self) -> Self {
        if o < self {
            o
        } else {
            self
        }
    }
    fn max_c(self, o: Self) -> Self {
        if o > self {
            o
        } else {
            self
        }
    }
    /// The squared form of a length, used for distance thresholds.
    fn squared(len: Self) -> Self::Dist {
        Self::sq_gap(len.max_c(Self::zero()), Self::zero())
    }
}

impl Coord for f64 {
    type Dist = f64;
    const TAG: u8 = 1;
    fn to_f64(self) -> f64 {
        self
    }
    fn from_f64(v: f64) -> Self {
        v
    }
    fn sq_gap(a: Self, b: Self) -> f64 {
        let d = a - b;
        d * d
    }
    fn dist_add(a: f64, b: f64) -> f64 {
        a + b
    }
    fn dist_to_f64(d: f64) -> f64 {
        d
    }
    fn to_bits(self) -> u64 {
        f64::to_bits(self)
    }
    fn from_bits(b: u64) -> Self {
        f64::from_bits(b)
    }
}

impl Coord for f32 {
    type Dist = f64;
    const TAG: u8 = 2;
    fn to_f64(self) -> f64 {
        self as f64
    }
    fn from_f64(v: f64) -> Self {
        v as f32
    }
    fn sq_gap(a: Self, b: Self) -> f64 {
        let d = a as f64 - b as f64;
        d * d
    }
    fn dist_add(a: f64, b: f64) -> f64 {
        a + b
    }
    fn dist_to_f64(d: f64) -> f64 {
        d
    }
    fn to_bits(self) -> u64 {
        f32::to_bits(self) as u64
    }
    fn from_bits(b: u64) -> Self {
        f32::from_bits(b as u32)
    }
}

/// An exact squared distance for `i64` coordinates. One squared gap is
/// below 2^128, but a sum of two or three of them is not, so the sum keeps
/// a carry word. Comparison is exact (high word first).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WideDist {
    hi: u64,
    lo: u128,
}

impl WideDist {
    pub fn from_u128(v: u128) -> Self {
        WideDist { hi: 0, lo: v }
    }
    /// The value if it fits in a `u128`.
    pub fn to_u128(self) -> Option<u128> {
        (self.hi == 0).then_some(self.lo)
    }
    pub fn to_f64(self) -> f64 {
        self.hi as f64 * 2f64.powi(128) + self.lo as f64
    }
}

impl Coord for i64 {
    type Dist = WideDist;
    const TAG: u8 = 3;
    fn to_f64(self) -> f64 {
        self as f64
    }
    fn from_f64(v: f64) -> Self {
        v as i64
    }
    fn sq_gap(a: Self, b: Self) -> WideDist {
        // |a - b| <= 2^64 - 1, so the square is below 2^128.
        let d = (a as i128 - b as i128).unsigned_abs();
        WideDist::from_u128(d * d)
    }
    fn dist_add(a: WideDist, b: WideDist) -> WideDist {
        let (lo, carry) = a.lo.overflowing_add(b.lo);
        WideDist { hi: a.hi + b.hi + carry as u64, lo }
    }
    fn dist_to_f64(d: WideDist) -> f64 {
        d.to_f64()
    }
    fn to_bits(self) -> u64 {
        self as u64
    }
    fn from_bits(b: u64) -> Self {
        b as i64
    }
}

/// An axis-aligned box in `D` dimensions. Points are boxes with `min == max`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect<C, const D: usize> {
    pub min: [C; D],
    pub max: [C; D],
}

impl<C: Coord, const D: usize> Rect<C, D> {
    /// Builds a box from two corners in any order.
    pub fn new(a: [C; D], b: [C; D]) -> Self {
        let mut min = a;
        let mut max = b;
        for i in 0..D {
            min[i] = a[i].min_c(b[i]);
            max[i] = a[i].max_c(b[i]);
        }
        Rect { min, max }
    }

    pub fn point(p: [C; D]) -> Self {
        Rect { min: p, max: p }
    }

    /// True if any coordinate is NaN.
    pub fn has_nan(&self) -> bool {
        self.min.iter().chain(self.max.iter()).any(|v| v.is_nan())
    }

    pub fn union(&self, o: &Self) -> Self {
        let mut r = *self;
        r.expand(o);
        r
    }

    pub fn expand(&mut self, o: &Self) {
        for i in 0..D {
            self.min[i] = self.min[i].min_c(o.min[i]);
            self.max[i] = self.max[i].max_c(o.max[i]);
        }
    }

    pub fn intersects(&self, o: &Self) -> bool {
        (0..D).all(|i| self.min[i] <= o.max[i] && o.min[i] <= self.max[i])
    }

    /// True if `o` lies entirely inside `self` (boundaries included).
    pub fn contains(&self, o: &Self) -> bool {
        (0..D).all(|i| self.min[i] <= o.min[i] && o.max[i] <= self.max[i])
    }

    pub fn area(&self) -> f64 {
        (0..D).map(|i| self.max[i].to_f64() - self.min[i].to_f64()).product()
    }

    /// Sum of edge lengths (half the perimeter in 2D).
    pub fn margin(&self) -> f64 {
        (0..D).map(|i| self.max[i].to_f64() - self.min[i].to_f64()).sum()
    }

    pub fn overlap(&self, o: &Self) -> f64 {
        let mut a = 1.0;
        for i in 0..D {
            let lo = self.min[i].max_c(o.min[i]).to_f64();
            let hi = self.max[i].min_c(o.max[i]).to_f64();
            if hi <= lo {
                return 0.0;
            }
            a *= hi - lo;
        }
        a
    }

    pub fn enlargement(&self, o: &Self) -> f64 {
        self.union(o).area() - self.area()
    }

    /// Growth of the margin when `o` is added. Breaks ties between boxes
    /// whose area is zero (points, or data on a line or plane), where area
    /// enlargement is always zero and says nothing about position.
    pub fn margin_enlargement(&self, o: &Self) -> f64 {
        self.union(o).margin() - self.margin()
    }

    pub fn center(&self) -> [f64; D] {
        let mut c = [0.0; D];
        for (i, v) in c.iter_mut().enumerate() {
            *v = (self.min[i].to_f64() + self.max[i].to_f64()) * 0.5;
        }
        c
    }

    /// Exact squared minimum distance from a point to this box.
    pub fn min_dist2(&self, p: &[C; D]) -> C::Dist {
        let mut s = C::Dist::default();
        for (i, &v) in p.iter().enumerate() {
            if v < self.min[i] {
                s = C::dist_add(s, C::sq_gap(self.min[i], v));
            } else if v > self.max[i] {
                s = C::dist_add(s, C::sq_gap(v, self.max[i]));
            }
        }
        s
    }

    /// Exact squared maximum distance from a point to the farthest corner.
    pub fn max_dist2(&self, p: &[C; D]) -> C::Dist {
        let mut s = C::Dist::default();
        for (i, &v) in p.iter().enumerate() {
            let a = if v > self.min[i] { C::sq_gap(v, self.min[i]) } else { C::sq_gap(self.min[i], v) };
            let b = if v > self.max[i] { C::sq_gap(v, self.max[i]) } else { C::sq_gap(self.max[i], v) };
            s = C::dist_add(s, if a > b { a } else { b });
        }
        s
    }

    /// Exact squared minimum distance between two boxes.
    pub fn rect_dist2(&self, o: &Self) -> C::Dist {
        let mut s = C::Dist::default();
        for i in 0..D {
            if o.max[i] < self.min[i] {
                s = C::dist_add(s, C::sq_gap(self.min[i], o.max[i]));
            } else if self.max[i] < o.min[i] {
                s = C::dist_add(s, C::sq_gap(o.min[i], self.max[i]));
            }
        }
        s
    }
}

/// Spatial predicate for window queries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pred {
    /// Item and window share at least one point.
    Intersects,
    /// Item contains the whole window.
    Contains,
    /// Item lies entirely inside the window.
    Within,
}

impl Pred {
    pub fn test<C: Coord, const D: usize>(self, item: &Rect<C, D>, q: &Rect<C, D>) -> bool {
        match self {
            Pred::Intersects => item.intersects(q),
            Pred::Contains => item.contains(q),
            Pred::Within => q.contains(item),
        }
    }

    /// Whether a subtree with bounding box `node` may hold a match.
    pub fn may_descend<C: Coord, const D: usize>(self, node: &Rect<C, D>, q: &Rect<C, D>) -> bool {
        match self {
            Pred::Intersects | Pred::Within => node.intersects(q),
            Pred::Contains => node.contains(q),
        }
    }
}

/// Total order on squared distances (inputs are never NaN).
pub(crate) fn dcmp<T: PartialOrd>(a: &T, b: &T) -> std::cmp::Ordering {
    a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal)
}

/// Bounding box of a non-empty slice of rectangles.
pub fn mbr_of<C: Coord, const D: usize>(rects: impl Iterator<Item = Rect<C, D>>) -> Option<Rect<C, D>> {
    let mut it = rects;
    let mut r = it.next()?;
    for o in it {
        r.expand(&o);
    }
    Some(r)
}
