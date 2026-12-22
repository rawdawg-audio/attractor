//! Classical fourth-order Runge–Kutta with a bounded step budget and the
//! fault envelope (TDD §3.1).
//!
//! One tick of a voice advances its system by exactly the model time the
//! [`StepPlan`] names, in one to four equal RK4 steps none longer than the
//! model's `h_max`. A request beyond `4 · h_max` is capped and flagged; the
//! equations are never altered to make a request fit.
//!
//! Every derivative and every stage and completed state is checked: a value
//! that is not finite, or a coordinate beyond [`FAULT_ENVELOPE`], is a
//! [`Fault`]. Nothing is clamped back.

use crate::dynamics::lorenz::Lorenz;
use crate::dynamics::rossler::Rossler;
use crate::dynamics::thomas::Thomas;
use crate::dynamics::{Field, Model, State};

/// Largest admitted magnitude of a state coordinate.
pub const FAULT_ENVELOPE: f64 = 1000.0;
/// Most RK4 steps per tick.
pub const MAX_STEPS: u32 = 4;

/// The solver left the admitted domain (a non-finite value or a coordinate
/// beyond the fault envelope).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fault;

/// `true` if every coordinate is finite and inside the fault envelope.
#[inline(always)]
pub fn admitted(s: &State) -> bool {
    // Written so that NaN fails.
    s[0].abs() <= FAULT_ENVELOPE && s[1].abs() <= FAULT_ENVELOPE && s[2].abs() <= FAULT_ENVELOPE
}

#[inline(always)]
fn finite(k: &State) -> bool {
    k[0].is_finite() && k[1].is_finite() && k[2].is_finite()
}

/// One classical RK4 step of length `h`:
///
/// ```text
/// k1 = F(s)            k2 = F(s + h·k1/2)
/// k3 = F(s + h·k2/2)   k4 = F(s + h·k3)
/// s_next = s + h·(k1 + 2·k2 + 2·k3 + k4)/6
/// ```
#[inline(always)]
pub fn rk4_step<F: Field>(s: &State, c: f64, h: f64) -> Result<State, Fault> {
    let half = 0.5 * h;
    let k1 = F::eval(s, c);
    let s2 = [s[0] + half * k1[0], s[1] + half * k1[1], s[2] + half * k1[2]];
    let k2 = F::eval(&s2, c);
    let s3 = [s[0] + half * k2[0], s[1] + half * k2[1], s[2] + half * k2[2]];
    let k3 = F::eval(&s3, c);
    let s4 = [s[0] + h * k3[0], s[1] + h * k3[1], s[2] + h * k3[2]];
    let k4 = F::eval(&s4, c);
    let next = [
        s[0] + h * (k1[0] + 2.0 * k2[0] + 2.0 * k3[0] + k4[0]) / 6.0,
        s[1] + h * (k1[1] + 2.0 * k2[1] + 2.0 * k3[1] + k4[1]) / 6.0,
        s[2] + h * (k1[2] + 2.0 * k2[2] + 2.0 * k3[2] + k4[2]) / 6.0,
    ];
    let ok = admitted(s)
        & finite(&k1)
        & finite(&k2)
        & finite(&k3)
        & finite(&k4)
        & admitted(&s2)
        & admitted(&s3)
        & admitted(&s4)
        & admitted(&next);
    if ok {
        Ok(next)
    } else {
        Err(Fault)
    }
}

/// One explicit Euler step. Not used by the instrument; it exists so tests
/// can show that the convergence tests tell RK4 from a first-order method.
#[doc(hidden)]
pub fn euler_step<F: Field>(s: &State, c: f64, h: f64) -> Result<State, Fault> {
    let k = F::eval(s, c);
    let next = [s[0] + h * k[0], s[1] + h * k[1], s[2] + h * k[2]];
    if admitted(s) && finite(&k) && admitted(&next) {
        Ok(next)
    } else {
        Err(Fault)
    }
}

/// How one tick's model time is integrated.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StepPlan {
    /// RK4 steps this tick: 0 (no advance) to 4.
    pub steps: u32,
    /// Length of each step.
    pub h: f64,
    /// Model time actually advanced: `steps · h`, at most `4 · h_max`.
    pub advance: f64,
    /// The request was larger than `4 · h_max` and was cut down to it.
    pub capped: bool,
}

impl StepPlan {
    /// No advance.
    pub const NONE: StepPlan = StepPlan { steps: 0, h: 0.0, advance: 0.0, capped: false };
}

impl StepPlan {
    /// The plan for a requested advance of `requested` model-time units.
    ///
    /// `steps` is the smallest count in `1..=4` whose steps are no longer
    /// than `h_max` (that is `ceil(Δτ / h_max)` clamped to `1..=4`), written
    /// as comparisons so the audio path needs no rounding call. A request
    /// that is zero, negative or not a number advances nothing.
    #[inline(always)]
    pub fn new(model: Model, requested: f64) -> StepPlan {
        let h_max = model.h_max();
        if !(requested > 0.0) {
            return StepPlan { steps: 0, h: 0.0, advance: 0.0, capped: false };
        }
        let cap = MAX_STEPS as f64 * h_max;
        let capped = requested > cap;
        let advance = if capped { cap } else { requested };
        let steps = 1 + (advance > h_max) as u32 + (advance > 2.0 * h_max) as u32 + (advance > 3.0 * h_max) as u32;
        StepPlan { steps, h: advance / steps as f64, advance, capped }
    }
}

/// One RK4 step of `model` (the voices are stepped in turn, one step each,
/// so that their independent evaluations overlap in the processor).
#[inline(always)]
pub fn step(model: Model, s: &State, c: f64, h: f64) -> Result<State, Fault> {
    match model {
        Model::Lorenz => rk4_step::<Lorenz>(s, c, h),
        Model::Rossler => rk4_step::<Rossler>(s, c, h),
        Model::Thomas => rk4_step::<Thomas>(s, c, h),
    }
}

#[inline(always)]
fn run<F: Field>(mut s: State, c: f64, plan: &StepPlan) -> Result<State, Fault> {
    for _ in 0..plan.steps {
        s = rk4_step::<F>(&s, c, plan.h)?;
    }
    Ok(s)
}

/// Advances `s` by `plan` with the coefficient `c` held constant.
#[inline]
pub fn advance(model: Model, s: &State, c: f64, plan: &StepPlan) -> Result<State, Fault> {
    match model {
        Model::Lorenz => run::<Lorenz>(*s, c, plan),
        Model::Rossler => run::<Rossler>(*s, c, plan),
        Model::Thomas => run::<Thomas>(*s, c, plan),
    }
}

/// Integrates `duration` model-time units from `s` in equal RK4 steps of at
/// most `h` (off the audio thread: warm tables, previews, tools). Calls
/// `visit` with the model time and state after every step.
pub fn integrate(model: Model, s: &State, c: f64, duration: f64, h: f64, mut visit: impl FnMut(f64, &State)) -> Result<State, Fault> {
    if !(duration > 0.0 && h > 0.0 && duration.is_finite()) {
        return Ok(*s);
    }
    let steps = (duration / h).round().max(1.0) as u64;
    let h = duration / steps as f64;
    let mut s = *s;
    for i in 0..steps {
        s = match model {
            Model::Lorenz => rk4_step::<Lorenz>(&s, c, h)?,
            Model::Rossler => rk4_step::<Rossler>(&s, c, h)?,
            Model::Thomas => rk4_step::<Thomas>(&s, c, h)?,
        };
        visit((i + 1) as f64 * h, &s);
    }
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_uses_the_fewest_steps_that_respect_h_max_and_caps_at_four() {
        for m in Model::ALL {
            let h = m.h_max();
            let cases = [
                (0.0, 0, 0.0, false),
                (-1.0, 0, 0.0, false),
                (f64::NAN, 0, 0.0, false),
                (0.25 * h, 1, 0.25 * h, false),
                (h, 1, h, false),
                (1.5 * h, 2, 1.5 * h, false),
                (2.0 * h, 2, 2.0 * h, false),
                (2.5 * h, 3, 2.5 * h, false),
                (3.5 * h, 4, 3.5 * h, false),
                (4.0 * h, 4, 4.0 * h, false),
                (4.5 * h, 4, 4.0 * h, true),
                (1.0e9, 4, 4.0 * h, true),
                (f64::INFINITY, 4, 4.0 * h, true),
            ];
            for (requested, steps, advance, capped) in cases {
                let p = StepPlan::new(m, requested);
                assert_eq!((p.steps, p.capped), (steps, capped), "{m:?} {requested}");
                assert_eq!(p.advance, advance, "{m:?} {requested}");
                assert!(p.h <= h * (1.0 + 1e-15), "{m:?} {requested}: h {}", p.h);
                assert!((p.h * p.steps as f64 - p.advance).abs() <= 1e-15, "{m:?} {requested}");
            }
        }
    }

    #[test]
    fn a_state_outside_the_envelope_or_not_finite_is_a_fault_not_a_clamp() {
        for m in Model::ALL {
            let c = m.canonical_coefficient();
            let plan = StepPlan::new(m, m.h_max());
            for bad in
                [[f64::NAN, 0.0, 0.0], [0.0, f64::INFINITY, 0.0], [0.0, 0.0, 1.0e6], [-1000.5, 0.0, 0.0], [1.0e300, 1.0e300, 1.0e300]]
            {
                assert_eq!(advance(m, &bad, c, &plan), Err(Fault), "{m:?} {bad:?}");
            }
            // The boundary itself is admitted as a starting point; whether the step stays inside is the solver's business.
            assert!(admitted(&[1000.0, -1000.0, 0.0]));
            assert!(!admitted(&[1000.000001, 0.0, 0.0]));
            // No advance: nothing is evaluated and nothing can fault.
            let still = advance(m, &[1.5, -2.5, 3.5], c, &StepPlan::new(m, 0.0));
            assert_eq!(still, Ok([1.5, -2.5, 3.5]));
        }
    }
}
