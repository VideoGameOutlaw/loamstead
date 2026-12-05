use loamstead::hilbert::{index, point};

/// Reference 2D Hilbert curve (the classic rotate-and-flip formulation).
fn classic_xy2d(order: u32, mut x: u32, mut y: u32) -> u64 {
    let n = 1u32 << order;
    let mut d = 0u64;
    let mut s = n / 2;
    while s > 0 {
        let rx = (x & s > 0) as u32;
        let ry = (y & s > 0) as u32;
        d += s as u64 * s as u64 * ((3 * rx) ^ ry) as u64;
        if ry == 0 {
            if rx == 1 {
                x = n - 1 - x;
                y = n - 1 - y;
            }
            std::mem::swap(&mut x, &mut y);
        }
        s /= 2;
    }
    d
}

fn check_curve<const D: usize>(bits: u32) {
    let cells = 1u64 << (D as u32 * bits);
    let side = 1u32 << bits;
    let mut seen = vec![false; cells as usize];
    let mut prev: Option<[u32; D]> = None;
    for h in 0..cells {
        let p = point::<D>(h, bits);
        assert!(p.iter().all(|&v| v < side));
        assert_eq!(index(p, bits), h, "index(point(h)) != h for h={h}, D={D}, bits={bits}");
        let flat = p.iter().fold(0u64, |a, &v| a * side as u64 + v as u64) as usize;
        assert!(!seen[flat], "cell visited twice");
        seen[flat] = true;
        if let Some(q) = prev {
            let step: u32 = p.iter().zip(q.iter()).map(|(a, b)| a.abs_diff(*b)).sum();
            assert_eq!(step, 1, "curve jumps between h={} and h={h} (D={D}, bits={bits})", h - 1);
        }
        prev = Some(p);
    }
    assert!(seen.iter().all(|&s| s));
    assert_eq!(point::<D>(0, bits), [0; D], "curve starts at the origin");
}

#[test]
fn hilbert_2d_is_a_continuous_bijection() {
    for bits in 1..=6 {
        check_curve::<2>(bits);
    }
}

#[test]
fn hilbert_3d_is_a_continuous_bijection() {
    for bits in 1..=4 {
        check_curve::<3>(bits);
    }
}

#[test]
fn hilbert_4d_small_grid() {
    check_curve::<4>(2);
}

#[test]
fn hilbert_2d_matches_the_classic_curve_up_to_axis_order() {
    for order in 1..=6 {
        let side = 1u32 << order;
        let same = (0..side).all(|x| (0..side).all(|y| index([x, y], order) == classic_xy2d(order, x, y)));
        let swapped = (0..side).all(|x| (0..side).all(|y| index([x, y], order) == classic_xy2d(order, y, x)));
        assert!(same || swapped, "order {order} differs from the reference curve");
    }
}

#[test]
fn hilbert_full_width_round_trip() {
    let mut s = 12345u64;
    for _ in 0..2000 {
        s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let p = [(s >> 40) as u32 & 0xFFFF, (s >> 8) as u32 & 0xFFFF, (s >> 24) as u32 & 0xFFFF];
        assert_eq!(point::<3>(index(p, 16), 16), p);
        let q = [(s >> 1) as u32, (s >> 32) as u32];
        assert_eq!(point::<2>(index(q, 32), 32), q);
    }
}
