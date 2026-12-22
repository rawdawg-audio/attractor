//! Readout of the trajectory (TDD §4.1).
//!
//! The state is mapped to three bounded coordinates with `g(t) = t/(1+|t|)`
//! and fixed, per-model centres and scales. This is a readout only: the
//! system that is integrated never sees it. The Projection control `p`
//! sweeps X → Y → Z → X; the two channels read the same trajectory at
//! projections a third and two thirds further on, blended by Width.

use crate::dynamics::{Model, State};

/// The soft bound: odd, monotonic, `|g| < 1`, `g(t) ≈ t` near zero.
#[inline(always)]
pub fn g(t: f64) -> f64 {
    t / (1.0 + t.abs())
}

/// Centres and scales of the readout: coordinate `k` is `g((s[k] − centre[k]) / scale[k])`.
#[inline(always)]
pub const fn readout(model: Model) -> ([f64; 3], [f64; 3]) {
    match model {
        Model::Lorenz => ([0.0, 0.0, 25.0], [20.0, 25.0, 20.0]),
        Model::Rossler => ([0.0, 0.0, 4.0], [10.0, 10.0, 20.0]),
        Model::Thomas => ([0.0, 0.0, 0.0], [4.0, 4.0, 4.0]),
    }
}

/// The three bounded coordinates of `s`.
#[inline(always)]
pub fn coordinates(model: Model, s: &State) -> [f64; 3] {
    let (centre, scale) = readout(model);
    [g((s[0] - centre[0]) / scale[0]), g((s[1] - centre[1]) / scale[1]), g((s[2] - centre[2]) / scale[2])]
}

/// Where a projection value sits on the X → Y → Z → X loop: the index `i`
/// of the first coordinate and the weight `t` of the next one, from
/// `q = 3p`, `i = floor(q) mod 3`, `t = fract(q)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Segment {
    pub i: usize,
    pub t: f64,
}

impl Segment {
    /// The segment of `p` (clamped to `0..=1`; `p = 1` is X again).
    #[inline(always)]
    pub fn new(p: f64) -> Segment {
        let q = 3.0 * p.clamp(0.0, 1.0);
        // q is in 0..=3, so the truncating cast is its floor.
        let whole = q as u32;
        Segment { i: (whole % 3) as usize, t: q - whole as f64 }
    }

    /// `Q = (1 − t)·C[i] + t·C[(i + 1) mod 3]`.
    #[inline(always)]
    pub fn read(&self, c: &[f64; 3]) -> f64 {
        (1.0 - self.t) * c[self.i] + self.t * c[(self.i + 1) % 3]
    }
}

/// `p + shift` wrapped into `0..1` (for the two side projections).
#[inline(always)]
fn shifted(p: f64, shift: f64) -> f64 {
    let v = p.clamp(0.0, 1.0) + shift;
    if v >= 1.0 {
        v - 1.0
    } else {
        v
    }
}

/// The three segments one tick reads: `Q0 = Q(p)`, `Q1 = Q(fract(p + 1/3))`,
/// `Q2 = Q(fract(p + 2/3))`, and the Width that blends them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StereoReadout {
    pub centre: Segment,
    pub left: Segment,
    pub right: Segment,
    pub width: f64,
}

impl StereoReadout {
    #[inline(always)]
    pub fn new(p: f64, width: f64) -> StereoReadout {
        StereoReadout {
            centre: Segment::new(p),
            left: Segment::new(shifted(p, 1.0 / 3.0)),
            right: Segment::new(shifted(p, 2.0 / 3.0)),
            width: width.clamp(0.0, 1.0),
        }
    }

    /// `(left, right) = ((1 − w)·Q0 + w·Q1, (1 − w)·Q0 + w·Q2)`. At `w = 0`
    /// both channels are the same arithmetic on the same numbers.
    #[inline(always)]
    pub fn read(&self, c: &[f64; 3]) -> (f64, f64) {
        let q0 = self.centre.read(c);
        let w = self.width;
        ((1.0 - w) * q0 + w * self.left.read(c), (1.0 - w) * q0 + w * self.right.read(c))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn soft_bound_is_odd_monotonic_and_inside_one() {
        assert_eq!(g(0.0), 0.0);
        assert_eq!(g(1.0), 0.5);
        assert_eq!(g(-3.0), -0.75);
        let mut last = -1.0;
        for k in -4000..=4000 {
            let t = k as f64 * 0.25;
            let v = g(t);
            assert!(v > last && v.abs() < 1.0, "{t}");
            assert_eq!(g(-t), -v);
            last = v;
        }
        assert!(g(1.0e300).abs() <= 1.0 && g(1.0e-9) > 0.0);
    }

    #[test]
    fn projection_sweeps_x_y_z_x_and_is_continuous() {
        let c = [0.25, -0.5, 0.75];
        assert_eq!(Segment::new(0.0).read(&c), 0.25);
        assert_eq!(Segment::new(1.0 / 3.0).read(&c), -0.5);
        assert_eq!(Segment::new(2.0 / 3.0).read(&c), 0.75);
        assert_eq!(Segment::new(1.0).read(&c), 0.25, "the ends coincide");
        assert_eq!(Segment::new(1.0 / 6.0).read(&c), 0.5 * 0.25 + 0.5 * -0.5);
        assert_eq!(Segment::new(-4.0), Segment::new(0.0));
        assert_eq!(Segment::new(9.0), Segment::new(1.0));
        let mut last = Segment::new(0.0).read(&c);
        for k in 1..=30_000 {
            let v = Segment::new(k as f64 / 30_000.0).read(&c);
            assert!((v - last).abs() < 2.0e-4, "jump at {k}");
            last = v;
        }
    }

    #[test]
    fn width_zero_is_bit_identical_channels_and_width_one_is_the_side_projections() {
        let c = [0.3, -0.6, 0.9];
        for k in 0..=1000 {
            let p = k as f64 / 1000.0;
            let (l, r) = StereoReadout::new(p, 0.0).read(&c);
            assert_eq!(l.to_bits(), r.to_bits(), "p {p}");
            assert_eq!(l, Segment::new(p).read(&c));
        }
        let (l, r) = StereoReadout::new(0.0, 1.0).read(&c);
        assert_eq!((l, r), (Segment::new(1.0 / 3.0).read(&c), Segment::new(2.0 / 3.0).read(&c)));
        let (l, r) = StereoReadout::new(0.9, 1.0).read(&c);
        assert!((l - Segment::new(0.9 + 1.0 / 3.0 - 1.0).read(&c)).abs() < 1e-15);
        assert!((r - Segment::new(0.9 + 2.0 / 3.0 - 1.0).read(&c)).abs() < 1e-15);
    }

    #[test]
    fn readout_centres_and_scales_are_the_documented_ones() {
        assert_eq!(coordinates(Model::Lorenz, &[20.0, -25.0, 45.0]), [0.5, -0.5, 0.5]);
        assert_eq!(coordinates(Model::Rossler, &[10.0, -10.0, 24.0]), [0.5, -0.5, 0.5]);
        assert_eq!(coordinates(Model::Thomas, &[4.0, -4.0, 12.0]), [0.5, -0.5, 0.75]);
        assert_eq!(coordinates(Model::Lorenz, &[0.0, 0.0, 25.0]), [0.0, 0.0, 0.0]);
    }
}
