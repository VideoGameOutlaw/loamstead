//! Deterministic random numbers and the benchmark datasets. Only IEEE
//! `+ - * /` and `sqrt` are used, so every platform produces the same data.

use crate::geom::Rect;

/// SplitMix64: small, fast, and identical everywhere.
#[derive(Clone, Debug)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed ^ 0x9E37_79B9_7F4A_7C15)
    }
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    /// Uniform in [0, 1).
    pub fn f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
    /// Uniform in [0, n).
    pub fn below(&mut self, n: u64) -> u64 {
        ((self.next_u64() as u128 * n as u128) >> 64) as u64
    }
    /// Approximately standard normal (sum of 12 uniforms minus 6).
    pub fn normal(&mut self) -> f64 {
        let mut s = 0.0;
        for _ in 0..12 {
            s += self.f64();
        }
        s - 6.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dataset {
    Uniform,
    /// Gaussian blobs.
    Clustered,
    /// Each axis is u^3: dense near the origin, a power law.
    Skewed,
    /// Line segments of a synthetic road network (2D only).
    Roads,
}

impl Dataset {
    pub const ALL: [Dataset; 4] = [Dataset::Uniform, Dataset::Clustered, Dataset::Skewed, Dataset::Roads];
    pub fn name(self) -> &'static str {
        match self {
            Dataset::Uniform => "uniform",
            Dataset::Clustered => "clustered",
            Dataset::Skewed => "skewed",
            Dataset::Roads => "roads",
        }
    }
}

/// Points in the unit cube (`Roads` gives segment boxes and needs D = 2).
pub fn generate<const D: usize>(kind: Dataset, n: usize, seed: u64) -> Vec<(Rect<f64, D>, u64)> {
    let mut rng = Rng::new(seed);
    match kind {
        Dataset::Uniform => (0..n)
            .map(|i| {
                let mut p = [0.0; D];
                for v in p.iter_mut() {
                    *v = rng.f64();
                }
                (Rect::point(p), i as u64)
            })
            .collect(),
        Dataset::Clustered => {
            let blobs = 24;
            let mut centers = Vec::with_capacity(blobs);
            for _ in 0..blobs {
                let mut c = [0.0; D];
                for v in c.iter_mut() {
                    *v = 0.1 + 0.8 * rng.f64();
                }
                let sigma = 0.005 + 0.03 * rng.f64();
                centers.push((c, sigma));
            }
            (0..n)
                .map(|i| {
                    let (c, s) = centers[rng.below(blobs as u64) as usize];
                    let mut p = [0.0; D];
                    for (j, v) in p.iter_mut().enumerate() {
                        let g = rng.normal();
                        *v = c[j] + s * g;
                    }
                    (Rect::point(p), i as u64)
                })
                .collect()
        }
        Dataset::Skewed => (0..n)
            .map(|i| {
                let mut p = [0.0; D];
                for v in p.iter_mut() {
                    let u = rng.f64();
                    *v = u * u * u;
                }
                (Rect::point(p), i as u64)
            })
            .collect(),
        Dataset::Roads => {
            assert_eq!(D, 2, "the road network is 2D");
            roads(&mut rng, n)
                .into_iter()
                .enumerate()
                .map(|(i, (a, b))| {
                    let mut lo = [0.0; D];
                    let mut hi = [0.0; D];
                    lo[0] = a[0];
                    lo[1] = a[1];
                    hi[0] = b[0];
                    hi[1] = b[1];
                    (Rect::new(lo, hi), i as u64)
                })
                .collect()
        }
    }
}

/// About `n` road segments: towns with street grids, joined by wandering
/// highways to their nearest neighbours.
pub fn roads(rng: &mut Rng, n: usize) -> Vec<([f64; 2], [f64; 2])> {
    let towns = (n / 400).clamp(3, 200);
    let mut pos = Vec::with_capacity(towns);
    for _ in 0..towns {
        let x = 0.05 + 0.9 * rng.f64();
        let y = 0.05 + 0.9 * rng.f64();
        let size = 0.004 + 0.02 * rng.f64();
        pos.push(([x, y], size));
    }
    let mut segs = Vec::with_capacity(n);
    // Highways: each town to its two nearest towns.
    let highway_budget = n / 3;
    'outer: for i in 0..towns {
        let mut order: Vec<usize> = (0..towns).filter(|&j| j != i).collect();
        let d2 = |j: usize| {
            let dx = pos[i].0[0] - pos[j].0[0];
            let dy = pos[i].0[1] - pos[j].0[1];
            dx * dx + dy * dy
        };
        order.sort_by(|&a, &b| d2(a).total_cmp(&d2(b)));
        for &j in order.iter().take(2) {
            let (mut x, mut y) = (pos[i].0[0], pos[i].0[1]);
            let (tx, ty) = (pos[j].0[0], pos[j].0[1]);
            loop {
                let (dx, dy) = (tx - x, ty - y);
                let len = (dx * dx + dy * dy).sqrt();
                if len < 0.004 || segs.len() >= highway_budget {
                    break;
                }
                let step = 0.003_f64.min(len);
                let jx = (rng.f64() - 0.5) * 0.002;
                let jy = (rng.f64() - 0.5) * 0.002;
                let nx = x + dx / len * step + jx;
                let ny = y + dy / len * step + jy;
                segs.push(([x, y], [nx, ny]));
                x = nx;
                y = ny;
            }
            if segs.len() >= highway_budget {
                break 'outer;
            }
        }
    }
    // Streets: short axis-aligned blocks around towns until n is reached.
    while segs.len() < n {
        let (c, size) = pos[rng.below(towns as u64) as usize];
        let gx = ((rng.f64() - 0.5) * 2.0 * 8.0) as i64 as f64;
        let gy = ((rng.f64() - 0.5) * 2.0 * 8.0) as i64 as f64;
        let cell = size / 4.0;
        let x = c[0] + gx * cell;
        let y = c[1] + gy * cell;
        if rng.below(2) == 0 {
            segs.push(([x, y], [x + cell, y]));
        } else {
            segs.push(([x, y], [x, y + cell]));
        }
    }
    segs
}
