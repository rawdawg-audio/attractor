//! Thomas' cyclically symmetric system: `x' = sin(y) − bx`,
//! `y' = sin(z) − by`, `z' = sin(x) − bz`, with `b` the control coefficient.

use super::{Field, State};
use crate::trig::sin;

/// The value of `b` of the usual chaotic example.
pub const B_CANONICAL: f64 = 0.208186;

pub struct Thomas;

impl Field for Thomas {
    #[inline(always)]
    fn eval(s: &State, b: f64) -> State {
        let [x, y, z] = *s;
        [sin(y) - b * x, sin(z) - b * y, sin(x) - b * z]
    }
}

#[inline(always)]
fn field_lanes<const N: usize>(x: &[f64; N], y: &[f64; N], z: &[f64; N], b: &[f64; N]) -> [[f64; N]; 3] {
    let mut k = [[0.0; N]; 3];
    for i in 0..N {
        k[0][i] = sin(y[i]) - b[i] * x[i];
        k[1][i] = sin(z[i]) - b[i] * y[i];
        k[2][i] = sin(x[i]) - b[i] * z[i];
    }
    k
}

#[inline(always)]
fn stage<const N: usize>(s: &[f64; N], a: &[f64; N], k: &[f64; N]) -> [f64; N] {
    std::array::from_fn(|i| s[i] + a[i] * k[i])
}

/// One classical RK4 step of `N` Thomas systems at once, lane `i` with
/// coefficient `b[i]` and step `h[i]`.
///
/// Every lane is computed with exactly the operations of
/// `rk4_step::<Thomas>`, in the same order, so each lane's result is
/// bit-identical to the scalar step; written lane-wise so the compiler can
/// evaluate two lanes per instruction (the sine is branch-free arithmetic).
/// A lane with `h = 0` keeps its state exactly. Returns a bit per lane that
/// is set if the lane stayed admitted (see [`crate::integrator::admitted`]).
#[inline]
pub fn rk4_step_lanes<const N: usize>(s: &mut [[f64; N]; 3], b: &[f64; N], h: &[f64; N]) -> u32 {
    use crate::integrator::FAULT_ENVELOPE as E;
    let half: [f64; N] = std::array::from_fn(|i| 0.5 * h[i]);
    let [x, y, z] = *s;
    let k1 = field_lanes(&x, &y, &z, b);
    let (x2, y2, z2) = (stage(&x, &half, &k1[0]), stage(&y, &half, &k1[1]), stage(&z, &half, &k1[2]));
    let k2 = field_lanes(&x2, &y2, &z2, b);
    let (x3, y3, z3) = (stage(&x, &half, &k2[0]), stage(&y, &half, &k2[1]), stage(&z, &half, &k2[2]));
    let k3 = field_lanes(&x3, &y3, &z3, b);
    let (x4, y4, z4) = (stage(&x, h, &k3[0]), stage(&y, h, &k3[1]), stage(&z, h, &k3[2]));
    let k4 = field_lanes(&x4, &y4, &z4, b);
    let mut next = [[0.0; N]; 3];
    for c in 0..3 {
        for i in 0..N {
            next[c][i] = s[c][i] + h[i] * (k1[c][i] + 2.0 * k2[c][i] + 2.0 * k3[c][i] + k4[c][i]) / 6.0;
        }
    }
    // A derivative of an admitted state is finite (|sin| ≤ 1, |b·x| ≤ 300), so
    // the envelope test on the start, the three stage states and the result
    // is the whole check; a non-finite value anywhere fails it (NaN compares false).
    let mut ok = 0u32;
    for i in 0..N {
        let inside = |v: [f64; 3]| v[0].abs() <= E && v[1].abs() <= E && v[2].abs() <= E;
        let good = inside([x[i], y[i], z[i]])
            & inside([x2[i], y2[i], z2[i]])
            & inside([x3[i], y3[i], z3[i]])
            & inside([x4[i], y4[i], z4[i]])
            & inside([next[0][i], next[1][i], next[2][i]])
            & (k4[0][i].is_finite() & k4[1][i].is_finite() & k4[2][i].is_finite());
        ok |= (good as u32) << i;
    }
    *s = next;
    ok
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::integrator::rk4_step;

    const LANES: usize = 8;

    #[test]
    fn the_lane_step_is_bit_identical_to_the_scalar_step() {
        let mut state = 0x1234_5678_9abc_def0u64;
        let mut unit = || {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (state >> 11) as f64 / (1u64 << 53) as f64
        };
        for round in 0..2000 {
            let mut s = [[0.0; LANES]; 3];
            let (mut b, mut h) = ([0.0; LANES], [0.0; LANES]);
            for i in 0..LANES {
                for c in 0..3 {
                    s[c][i] = (unit() - 0.5) * if round % 7 == 0 { 1900.0 } else { 12.0 };
                }
                b[i] = 0.18 + 0.12 * unit();
                h[i] = if i == round % LANES { 0.0 } else { 0.04 * unit() };
            }
            // Now and then a lane that is not a number.
            if round % 11 == 0 {
                s[round % 3][3] = f64::NAN;
            }
            let before = s;
            // The narrower forms are the same lanes.
            for n in [2usize, 4] {
                let cut = |a: &[f64; LANES]| -> Vec<f64> { a[..n].to_vec() };
                let (ok_n, out): (u32, Vec<Vec<f64>>) = if n == 2 {
                    let mut t: [[f64; 2]; 3] = std::array::from_fn(|c| [before[c][0], before[c][1]]);
                    let ok = rk4_step_lanes(&mut t, &[b[0], b[1]], &[h[0], h[1]]);
                    (ok, t.iter().map(|v| v.to_vec()).collect())
                } else {
                    let mut t: [[f64; 4]; 3] = std::array::from_fn(|c| std::array::from_fn(|i| before[c][i]));
                    let ok = rk4_step_lanes(&mut t, &std::array::from_fn(|i| b[i]), &std::array::from_fn(|i| h[i]));
                    (ok, t.iter().map(|v| v.to_vec()).collect())
                };
                let mut wide = before;
                let ok_wide = rk4_step_lanes(&mut wide, &b, &h);
                assert_eq!(ok_n, ok_wide & ((1 << n) - 1), "round {round} width {n}");
                for c in 0..3 {
                    let (a, w) = (&out[c], cut(&wide[c]));
                    assert!(a.iter().zip(w.iter()).all(|(p, q)| p.to_bits() == q.to_bits()), "round {round} width {n} component {c}");
                }
            }
            let ok = rk4_step_lanes(&mut s, &b, &h);
            for i in 0..LANES {
                let scalar = rk4_step::<Thomas>(&[before[0][i], before[1][i], before[2][i]], b[i], h[i]);
                match scalar {
                    Ok(want) => {
                        assert!(ok & (1 << i) != 0, "round {round} lane {i}: the lanes report a fault the scalar step does not");
                        for c in 0..3 {
                            assert_eq!(s[c][i].to_bits(), want[c].to_bits(), "round {round} lane {i} component {c}");
                        }
                        if h[i] == 0.0 {
                            assert_eq!([s[0][i], s[1][i], s[2][i]], [before[0][i], before[1][i], before[2][i]], "h = 0 keeps the state");
                        }
                    }
                    Err(_) => assert!(ok & (1 << i) == 0, "round {round} lane {i}: the scalar step faults, the lanes do not"),
                }
            }
        }
    }
}
