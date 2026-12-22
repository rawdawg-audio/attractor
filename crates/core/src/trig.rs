//! The sine the Thomas field and the Tuned carrier use.
//!
//! Pure IEEE-754 double arithmetic: no library call, no table, no branch.
//! The argument is reduced to `r = x − k·π` with `k = round(x/π)` (π split
//! into three parts so that `k·π` is subtracted exactly), then
//! `sin x = (−1)^k · sin r` with the Taylor polynomial of degree 21 on
//! `|r| ≤ π/2`, whose truncation error there is below 2e-18.
//!
//! Why not `f64::sin`: measured in the Thomas RK4 step (twelve sines), this
//! form is latency-bound rather than call-bound, so the voices' independent
//! evaluations overlap in the processor; eight voices stepped in turn take
//! 38 ns per step against 81 ns with the library sine (ADR 0004). It also
//! gives the same bits on every platform, which the platform's library
//! sine does not promise.
//!
//! Accuracy: within 2.3e-16 (one unit in the last place of 1.0) of
//! `f64::sin` for `|x| ≤ 1000`, the fault envelope of the solver; tested
//! below. For `|x| < 2^20·π` the reduction stays exact; a non-finite
//! argument gives NaN.

/// `1.5 · 2^52`: adding and subtracting it rounds a double of magnitude
/// below `2^51` to the nearest integer, without an integer conversion.
const ROUND: f64 = 6_755_399_441_055_744.0;
const INV_PI: f64 = std::f64::consts::FRAC_1_PI;
/// π to 33 bits, the next 33 bits, and the rest (scripts/at01_reference.py
/// style decimal arithmetic; the three sum to π within 3e-37).
const PI_A: f64 = 3.141_592_653_468_251_2;
const PI_B: f64 = 1.215_420_101_260_793_2e-10;
const PI_C: f64 = 4.044_532_497_591_901e-21;

/// `sin(x)`, `x` in radians.
#[inline(always)]
pub fn sin(x: f64) -> f64 {
    let k = (x * INV_PI + ROUND) - ROUND;
    let r = ((x - k * PI_A) - k * PI_B) - k * PI_C;
    // (−1)^k without an integer: k/2 is a whole number or a whole number and a half.
    let half = 0.5 * k;
    let sign = 1.0 - 4.0 * (half - ((half + ROUND) - ROUND)).abs();
    let u = r * r;
    let w = u * u;
    // The odd Taylor coefficients −1/3!, 1/5!, … 1/21!, as two interleaved
    // chains in r⁴ so that the dependency chain is half as long.
    let a = -1.0 / 6.0
        + w * (-1.0 / 5040.0 + w * (-1.0 / 39_916_800.0 + w * (-1.0 / 1_307_674_368_000.0 + w * (-1.0 / 121_645_100_408_832_000.0))));
    let b = 1.0 / 120.0
        + w * (1.0 / 362_880.0
            + w * (1.0 / 6_227_020_800.0 + w * (1.0 / 355_687_428_096_000.0 + w * (1.0 / 51_090_942_171_709_440_000.0))));
    sign * (r + r * u * (a + u * b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_split_of_pi_is_exact_enough() {
        assert_eq!(PI_A + PI_B, std::f64::consts::PI);
        // PI_A has at most 33 significant bits, so k·PI_A is exact for k below 2^20.
        assert_eq!(PI_A.to_bits() & ((1 << 20) - 1), 0);
        assert_eq!(PI_B.to_bits() & ((1 << 20) - 1), 0);
        assert!(PI_C.abs() < PI_B * 1.0e-9);
    }

    #[test]
    fn matches_the_library_sine_to_the_last_place_over_the_fault_envelope() {
        let mut worst = 0.0f64;
        let mut x = -1000.0f64;
        while x <= 1000.0 {
            worst = worst.max((sin(x) - x.sin()).abs());
            x += 0.000_737;
        }
        let mut x = -8.0f64;
        while x <= 8.0 {
            worst = worst.max((sin(x) - x.sin()).abs());
            x += 0.000_003_7;
        }
        println!("largest |trig::sin − f64::sin|: {worst:e}");
        assert!(worst <= 2.3e-16, "{worst:e}");
    }

    #[test]
    fn exact_and_structural_properties() {
        assert_eq!(sin(0.0), 0.0);
        assert_eq!(sin(-0.0), 0.0);
        for k in 0..2000 {
            let x = k as f64 * 0.0173;
            assert_eq!(sin(-x), -sin(x), "odd at {x}");
            assert!(sin(x).abs() <= 1.0, "bounded at {x}");
        }
        assert!((sin(std::f64::consts::FRAC_PI_2) - 1.0).abs() < 1e-16);
        assert!(sin(std::f64::consts::PI).abs() < 2e-16);
        assert!((sin(1.0) - 0.841_470_984_807_896_5).abs() < 1.2e-16);
        // Small arguments keep their relative accuracy: sin x ≈ x.
        assert_eq!(sin(1.0e-9), 1.0e-9);
        assert_eq!(sin(1.0e-300), 1.0e-300);
        // Far outside the solver's envelope it is still a bounded, finite sine.
        assert!((sin(1.0e6) - 1.0e6f64.sin()).abs() < 1e-10);
        assert!(sin(f64::NAN).is_nan() && sin(f64::INFINITY).is_nan() && sin(f64::NEG_INFINITY).is_nan());
    }
}
