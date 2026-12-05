//! Exact Hilbert curve index in `D` dimensions (Skilling, 2004).
//!
//! `index` maps a cell of a `2^bits`-per-axis grid to its position along the
//! curve, `point` is the inverse. Both work for any `D` with `D * bits <= 64`;
//! the library uses them for 2D and 3D.

fn axes_to_transpose<const D: usize>(x: &mut [u32; D], bits: u32) {
    let m = 1u32 << (bits - 1);
    // Inverse undo of the excess work: per level, reflect or exchange axes.
    let mut q = m;
    while q > 1 {
        let p = q - 1;
        for i in 0..D {
            if x[i] & q != 0 {
                x[0] ^= p;
            } else {
                let t = (x[0] ^ x[i]) & p;
                x[0] ^= t;
                x[i] ^= t;
            }
        }
        q >>= 1;
    }
    // Gray encode.
    for i in 1..D {
        x[i] ^= x[i - 1];
    }
    let mut t = 0;
    let mut q = m;
    while q > 1 {
        if x[D - 1] & q != 0 {
            t ^= q - 1;
        }
        q >>= 1;
    }
    for v in x.iter_mut() {
        *v ^= t;
    }
}

fn transpose_to_axes<const D: usize>(x: &mut [u32; D], bits: u32) {
    let n = 2u64 << (bits - 1);
    // Gray decode.
    let t = x[D - 1] >> 1;
    for i in (1..D).rev() {
        x[i] ^= x[i - 1];
    }
    x[0] ^= t;
    // Undo the excess work.
    let mut q = 2u64;
    while q != n {
        let qq = q as u32;
        let p = qq - 1;
        for i in (0..D).rev() {
            if x[i] & qq != 0 {
                x[0] ^= p;
            } else {
                let t = (x[0] ^ x[i]) & p;
                x[0] ^= t;
                x[i] ^= t;
            }
        }
        q <<= 1;
    }
}

/// Hilbert index of a grid cell. Coordinates must be below `2^bits`.
pub fn index<const D: usize>(cell: [u32; D], bits: u32) -> u64 {
    assert!(bits >= 1 && D as u32 * bits <= 64 && bits <= 32);
    let mut x = cell;
    axes_to_transpose(&mut x, bits);
    let mut h = 0u64;
    for j in (0..bits).rev() {
        for v in x.iter() {
            h = (h << 1) | ((v >> j) & 1) as u64;
        }
    }
    h
}

/// Grid cell at a Hilbert index (inverse of [`index`]).
pub fn point<const D: usize>(h: u64, bits: u32) -> [u32; D] {
    assert!(bits >= 1 && D as u32 * bits <= 64 && bits <= 32);
    let mut x = [0u32; D];
    let total = D as u32 * bits;
    for k in 0..total {
        let bit = ((h >> (total - 1 - k)) & 1) as u32;
        let axis = (k % D as u32) as usize;
        let level = bits - 1 - k / D as u32;
        x[axis] |= bit << level;
    }
    transpose_to_axes(&mut x, bits);
    x
}

/// Bits per axis used by the bulk loader for a given dimension.
pub fn default_bits(d: usize) -> u32 {
    (64 / d as u32).min(16)
}
