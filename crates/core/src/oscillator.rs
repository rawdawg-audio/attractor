//! The Tuned carrier, its frequency masks, and the voice DC blocker
//! (TDD §4.3, §4.4).

use crate::trig::sin;
use std::f64::consts::{PI, TAU};

/// Below this fraction of the host sample rate a component is untouched.
pub const MASK_FULL: f64 = 0.40;
/// At and above this fraction of the host sample rate a component is silent.
pub const MASK_ZERO: f64 = 0.48;

/// Raised-cosine taper for a component at `ratio = frequency / host sample
/// rate`: exactly 1 through 0.40, exactly 0 from 0.48, monotonic between.
#[inline(always)]
pub fn mask(ratio: f64) -> f64 {
    if ratio <= MASK_FULL {
        1.0
    } else if ratio >= MASK_ZERO {
        0.0
    } else {
        0.5 * (1.0 + (PI * (ratio - MASK_FULL) / (MASK_ZERO - MASK_FULL)).cos())
    }
}

/// `2^(semitones / 12)`.
#[inline(always)]
pub fn semitone_ratio(semitones: f64) -> f64 {
    (semitones / 12.0).exp2()
}

/// Equal-tempered frequency of a MIDI key in hertz (A4 = key 69 = 440 Hz).
#[inline(always)]
pub fn key_hz(key: f64) -> f64 {
    440.0 * semitone_ratio(key - 69.0)
}

/// `x − floor(x)` for `0 <= x < 2`: the phase wrap of an accumulator whose
/// increment is below one cycle per tick.
#[inline(always)]
pub fn wrap_phase(x: f64) -> f64 {
    if x >= 1.0 {
        x - 1.0
    } else {
        x
    }
}

/// What the Tuned path needs that is the same for both channels of a tick.
#[derive(Clone, Copy, Debug)]
pub struct Carrier {
    /// `sin(2πφ)`.
    pub fundamental: f64,
    /// `sin(4πφ)`.
    pub second: f64,
    /// `2πφ`.
    pub angle: f64,
    /// Mask of the fundamental (both first-harmonic paths).
    pub m1: f64,
    /// Mask of the second harmonic.
    pub m2: f64,
}

impl Carrier {
    /// The carrier at phase `phase` (cycles) for a note at `norm = f / f_s`
    /// (frequency over the *host* rate).
    #[inline(always)]
    pub fn new(phase: f64, norm: f64) -> Carrier {
        let angle = TAU * phase;
        Carrier { fundamental: sin(angle), second: sin(2.0 * angle), angle, m1: mask(norm), m2: mask(2.0 * norm) }
    }

    /// One channel of the Tuned signal for the projected coordinate `q` and
    /// Influence `d`:
    ///
    /// ```text
    /// carrier = sin(2πφ)
    /// mutated = 0.75·sin(2πφ + 1.5·q) + 0.25·q·sin(4πφ)
    /// s = (1 − d)·carrier + d·mutated
    /// ```
    ///
    /// with the fundamental's mask on both first-harmonic terms and the
    /// second harmonic's mask on the last one. With both masks at 1 this is
    /// the formula above, bit for bit; at `d = 0` it is the carrier alone.
    #[inline(always)]
    pub fn sample(&self, q: f64, d: f64) -> f64 {
        if d == 0.0 {
            return self.m1 * self.fundamental;
        }
        let mutated = 0.75 * (self.m1 * sin(self.angle + 1.5 * q)) + 0.25 * q * (self.m2 * self.second);
        (1.0 - d) * (self.m1 * self.fundamental) + d * mutated
    }
}

/// Magnitudes below this are exactly zero in the DC blocker's state.
///
/// A blocker fed a constant (a system resting on an equilibrium) decays
/// geometrically towards zero and would otherwise spend seconds in the
/// subnormal range, where arithmetic can be a hundred times slower. 1e-30 is
/// 600 dB below full scale: no admitted output sample changes.
pub const DC_FLOOR: f64 = 1.0e-30;

/// Coefficient `R = exp(−2π·10 / f_i)` of the 10 Hz blocker at the internal rate.
#[inline]
pub fn dc_coefficient(internal_rate: f64) -> f64 {
    (-TAU * 10.0 / internal_rate).exp()
}

/// One channel's DC blocker, `y[n] = x[n] − x[n−1] + R·y[n−1]`.
///
/// The first sample primes `x[−1]` with itself and `y[−1]` with 0, so a note
/// that starts on a non-zero coordinate does not start with a step.
#[derive(Clone, Copy, Debug, Default)]
pub struct DcBlocker {
    x1: f64,
    y1: f64,
    primed: bool,
}

impl DcBlocker {
    #[inline(always)]
    pub fn process(&mut self, x: f64, r: f64) -> f64 {
        if !self.primed {
            self.primed = true;
            self.x1 = x;
            self.y1 = 0.0;
        }
        let y = x - self.x1 + r * self.y1;
        self.x1 = x;
        self.y1 = if y.abs() < DC_FLOOR { 0.0 } else { y };
        self.y1
    }

    /// Forgets everything (the voice ended).
    #[inline]
    pub fn clear(&mut self) {
        *self = DcBlocker::default();
    }

    /// `true` if the state holds a subnormal number (never; a test hook).
    #[doc(hidden)]
    pub fn has_subnormal(&self) -> bool {
        self.x1.is_subnormal() || self.y1.is_subnormal()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mask_is_exact_outside_the_taper_and_monotonic_inside() {
        assert_eq!(mask(0.0), 1.0);
        assert_eq!(mask(0.40), 1.0);
        assert_eq!(mask(0.48), 0.0);
        assert_eq!(mask(0.7), 0.0);
        assert!((mask(0.44) - 0.5).abs() < 1e-12);
        let mut last = 1.0;
        for k in 0..=800 {
            let m = mask(0.40 + k as f64 * 0.0001);
            assert!(m <= last && (0.0..=1.0).contains(&m));
            last = m;
        }
    }

    #[test]
    fn pitch_helpers() {
        assert_eq!(key_hz(69.0), 440.0);
        assert!((key_hz(57.0) - 220.0).abs() < 1e-12);
        assert!((key_hz(81.0) - 880.0).abs() < 1e-12);
        assert!((semitone_ratio(2.0) - 1.122_462_048_309_373).abs() < 1e-15);
        assert_eq!(wrap_phase(0.25), 0.25);
        assert_eq!(wrap_phase(1.25), 0.25);
        assert_eq!(wrap_phase(1.0), 0.0);
    }

    #[test]
    fn tuned_formula_reference_and_pure_carrier_at_zero_influence() {
        for (phase, q, d) in [(0.0, 0.0, 0.65), (0.1, 0.4, 0.65), (0.37, -0.8, 1.0), (0.9, 0.99, 0.2), (0.5, 0.3, 0.0)] {
            let c = Carrier::new(phase, 0.01);
            let carrier = (TAU * phase).sin();
            let mutated = 0.75 * (TAU * phase + 1.5 * q).sin() + 0.25 * q * (2.0 * TAU * phase).sin();
            let want = (1.0 - d) * carrier + d * mutated;
            assert!((c.sample(q, d) - want).abs() < 2e-15, "{phase} {q} {d}");
            assert!((c.sample(q, 0.0) - carrier).abs() < 3e-16, "influence 0 is the carrier whatever q is");
            assert_eq!(c.sample(q, 0.0), c.sample(-q, 0.0));
        }
        // Near the host Nyquist the second harmonic goes first, then the fundamental.
        let c = Carrier::new(0.1, 0.22);
        assert_eq!((c.m1, c.m2), (1.0, mask(0.44)));
        let c = Carrier::new(0.1, 0.25);
        assert_eq!((c.m1, c.m2), (1.0, 0.0));
        let c = Carrier::new(0.1, 0.49);
        assert_eq!((c.m1, c.m2), (0.0, 0.0));
        assert_eq!(c.sample(0.7, 0.65), 0.0);
    }

    #[test]
    fn dc_blocker_starts_without_a_step_removes_dc_and_never_goes_subnormal() {
        let r = dc_coefficient(96_000.0);
        assert!((r - (-TAU * 10.0 / 96_000.0f64).exp()).abs() < 1e-18 && r < 1.0 && r > 0.999);
        let mut b = DcBlocker::default();
        assert_eq!(b.process(0.7, r), 0.0, "the first sample of a constant is not a step");
        let mut y = 1.0;
        for n in 0..4_000_000 {
            y = b.process(0.7, r);
            assert!(!b.has_subnormal(), "subnormal state at {n}");
        }
        assert_eq!(y, 0.0);
        // A 1 kHz sine passes essentially unchanged; an offset on top of it is removed.
        let mut b = DcBlocker::default();
        let (mut sum, mut peak) = (0.0, 0.0f64);
        let n = 960_000;
        for k in 0..n {
            let x = 0.3 + 0.5 * (TAU * 1000.0 * k as f64 / 96_000.0).sin();
            let y = b.process(x, r);
            if k >= n / 2 {
                sum += y;
                peak = peak.max(y.abs());
            }
        }
        assert!((sum / (n / 2) as f64).abs() < 1e-6);
        assert!((peak - 0.5).abs() < 1e-3, "{peak}");
        b.clear();
        assert_eq!(b.process(-0.2, r), 0.0);
    }
}
