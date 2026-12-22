//! The fixed 2x decimator (TDD §4.4).
//!
//! The whole voice path runs at twice the host rate. The stereo mix is
//! brought down by a 65-tap symmetric windowed-sinc half-band low-pass
//! (cutoff 0.25 cycles per internal sample, Kaiser β = 8, unity gain at DC):
//! host frame `n` is the filter's output at internal sample `2n`. The group
//! delay is 32 internal samples, 16 host frames, always.

use std::f64::consts::PI;

/// Filter length.
pub const TAPS: usize = 65;
/// Kaiser window parameter.
pub const KAISER_BETA: f64 = 8.0;
/// Group delay in internal samples.
pub const GROUP_DELAY_INTERNAL: usize = (TAPS - 1) / 2;
/// Host frames after the last non-zero input until the output is exactly
/// zero again (65 internal samples of history, two per frame).
pub const DRAIN_FRAMES: usize = TAPS / 2 + 1;

/// Modified Bessel function of the first kind, order zero (power series;
/// converges to full double precision for the arguments a Kaiser window uses).
fn bessel_i0(x: f64) -> f64 {
    let half = 0.5 * x;
    let (mut term, mut sum) = (1.0, 1.0);
    for k in 1..64 {
        term *= (half / k as f64) * (half / k as f64);
        sum += term;
        if term < 1.0e-18 * sum {
            break;
        }
    }
    sum
}

/// The coefficients: `sinc` at a quarter of the internal rate times a
/// Kaiser window, scaled so they sum to exactly 1 (to rounding). Taps at an
/// even distance from the centre are the ideal filter's exact zeros.
pub fn design() -> [f64; TAPS] {
    let mut h = [0.0; TAPS];
    let centre = GROUP_DELAY_INTERNAL as isize;
    let i0_beta = bessel_i0(KAISER_BETA);
    for (k, tap) in h.iter_mut().enumerate() {
        let m = k as isize - centre;
        let ideal = if m == 0 {
            0.5
        } else if m % 2 == 0 {
            0.0
        } else {
            (0.5 * PI * m as f64).sin() / (PI * m as f64)
        };
        let x = m as f64 / centre as f64;
        let window = bessel_i0(KAISER_BETA * (1.0 - x * x).max(0.0).sqrt()) / i0_beta;
        *tap = ideal * window;
    }
    let sum: f64 = h.iter().sum();
    for tap in h.iter_mut() {
        *tap /= sum;
    }
    h
}

/// Magnitude response of `h` at `f` cycles per sample.
pub fn response(h: &[f64], f: f64) -> f64 {
    let (mut re, mut im) = (0.0, 0.0);
    for (k, tap) in h.iter().enumerate() {
        let a = 2.0 * PI * f * k as f64;
        re += tap * a.cos();
        im -= tap * a.sin();
    }
    re.hypot(im)
}

/// The stereo decimating filter with its history. Fixed size, no heap.
#[derive(Clone, Debug)]
pub struct Decimator {
    h: [f64; TAPS],
    /// Each channel's last 65 inputs, stored twice so a window is contiguous.
    hist: [[f64; 2 * TAPS]; 2],
    /// Next write index, `0..TAPS`.
    pos: usize,
    /// Consecutive exactly-zero inputs, saturating at `TAPS`.
    zero_run: usize,
}

impl Default for Decimator {
    fn default() -> Self {
        Self::new()
    }
}

impl Decimator {
    pub fn new() -> Decimator {
        Decimator { h: design(), hist: [[0.0; 2 * TAPS]; 2], pos: 0, zero_run: TAPS }
    }

    /// The coefficients in use.
    pub fn taps(&self) -> &[f64; TAPS] {
        &self.h
    }

    /// Feeds one internal sample.
    #[inline(always)]
    pub fn push(&mut self, l: f64, r: f64) {
        if l == 0.0 && r == 0.0 {
            if self.zero_run >= TAPS {
                // The history is all zeros already; nothing changes.
                return;
            }
            self.zero_run += 1;
        } else {
            self.zero_run = 0;
        }
        self.hist[0][self.pos] = l;
        self.hist[0][self.pos + TAPS] = l;
        self.hist[1][self.pos] = r;
        self.hist[1][self.pos + TAPS] = r;
        self.pos = if self.pos + 1 == TAPS { 0 } else { self.pos + 1 };
    }

    /// The filter's output at the internal sample pushed last. Exactly
    /// `(0, 0)` once 65 zeros in a row have been pushed.
    #[inline(always)]
    pub fn output(&self) -> (f64, f64) {
        if self.zero_run >= TAPS {
            return (0.0, 0.0);
        }
        let (wl, wr) = (&self.hist[0][self.pos..self.pos + TAPS], &self.hist[1][self.pos..self.pos + TAPS]);
        let (mut l, mut r) = (0.0, 0.0);
        for k in 0..TAPS {
            l += self.h[k] * wl[k];
            r += self.h[k] * wr[k];
        }
        (l, r)
    }

    /// `true` when the history holds nothing but zeros.
    #[inline]
    pub fn is_drained(&self) -> bool {
        self.zero_run >= TAPS
    }

    /// Clears the history. The filter's phase needs no reset: every host
    /// frame pushes exactly two samples.
    pub fn reset(&mut self) {
        self.hist = [[0.0; 2 * TAPS]; 2];
        self.pos = 0;
        self.zero_run = TAPS;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn design_is_symmetric_half_band_with_unity_dc_gain() {
        let h = design();
        assert!((h.iter().sum::<f64>() - 1.0).abs() < 1e-15);
        for k in 0..TAPS {
            assert_eq!(h[k].to_bits(), h[TAPS - 1 - k].to_bits(), "symmetric at {k}");
            let m = k as isize - 32;
            if m != 0 && m % 2 == 0 {
                assert_eq!(h[k], 0.0, "half-band zero at {k}");
            }
        }
        assert!((h[32] - 0.5).abs() < 1e-3, "centre tap {}", h[32]);
        assert!((bessel_i0(0.0) - 1.0).abs() < 1e-15);
        // I0(8) = 427.564115721805 (Abramowitz & Stegun table 9.11).
        assert!((bessel_i0(8.0) - 427.564_115_721_805).abs() < 1e-9, "{}", bessel_i0(8.0));
    }

    #[test]
    fn response_meets_the_passband_and_stopband_contract() {
        let h = design();
        let db = |x: f64| 20.0 * x.max(1e-300).log10();
        let (mut ripple, mut stop) = (0.0f64, f64::NEG_INFINITY);
        for k in 0..=2000 {
            let f = 0.20 * k as f64 / 2000.0;
            ripple = ripple.max(db(response(&h, f)).abs());
        }
        for k in 0..=2000 {
            let f = 0.30 + 0.20 * k as f64 / 2000.0;
            stop = stop.max(db(response(&h, f)));
        }
        assert!(ripple <= 1.0, "passband ripple {ripple} dB");
        assert!(stop <= -60.0, "stopband {stop} dB");
        // Measured, not just bounded: the numbers the documentation quotes.
        assert!(ripple < 0.01, "passband ripple {ripple} dB");
        assert!(stop < -75.0, "stopband {stop} dB");
        assert!((db(response(&h, 0.25)) + 6.02).abs() < 0.05, "half-band point");
    }

    #[test]
    fn impulse_comes_out_after_32_internal_samples_and_then_exact_zero() {
        let mut d = Decimator::new();
        assert!(d.is_drained());
        assert_eq!(d.output(), (0.0, 0.0));
        d.push(1.0, -2.0);
        let h = *d.taps();
        let mut seen = Vec::new();
        seen.push(d.output());
        for _ in 1..TAPS + 10 {
            d.push(0.0, 0.0);
            seen.push(d.output());
        }
        for (n, (l, r)) in seen.iter().enumerate() {
            let want = if n < TAPS { h[n] } else { 0.0 };
            assert_eq!(*l, want, "left at {n}");
            assert_eq!(*r, -2.0 * want, "right at {n}");
        }
        let peak = seen.iter().enumerate().max_by(|a, b| a.1 .0.abs().total_cmp(&b.1 .0.abs())).unwrap().0;
        assert_eq!(peak, GROUP_DELAY_INTERNAL);
        assert!(d.is_drained());
        assert_eq!(DRAIN_FRAMES, 33);
        d.push(0.5, 0.5);
        assert!(!d.is_drained());
        d.reset();
        assert!(d.is_drained());
        assert_eq!(d.output(), (0.0, 0.0));
    }
}
