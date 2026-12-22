//! Warm start states and the deterministic seed mixer (TDD §3.2).
//!
//! A note does not start its system at an arbitrary point: it starts on a
//! state taken from a table of 64 points per model that lie on the canonical
//! attractor. The tables are generated off the audio thread, at preparation,
//! by the production RK4 (`h = 0.005`, canonical coefficient): 100 model-time
//! units of transient from the model's fixed start, then one state every 2
//! units. Nothing is computed at note-on but an index.
//!
//! The index is a pure function of the patch Seed, the note's channel and
//! key, and the engine's note-on serial. No clock, no operating-system
//! randomness, no hash with a per-process key.

use crate::dynamics::lorenz::Lorenz;
use crate::dynamics::rossler::Rossler;
use crate::dynamics::thomas::Thomas;
use crate::dynamics::{Model, State, MODELS};
use crate::integrator::{rk4_step, Fault};

/// Warm states per model.
pub const WARM_STATES: usize = 64;
/// RK4 step of the warm-up run.
pub const WARM_STEP: f64 = 0.005;
/// Steps of transient before the first retained state (100 model-time units).
pub const WARM_TRANSIENT_STEPS: u32 = 20_000;
/// Steps between retained states (2 model-time units).
pub const WARM_SPACING_STEPS: u32 = 400;
/// The table of a model must spread at least this far in some coordinate;
/// a table collapsed onto one point is refused.
pub const WARM_MIN_SPREAD: f64 = 1.0e-3;

/// Why the warm tables could not be generated. Preparation fails with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WarmError {
    /// The warm-up run left the admitted domain.
    Fault(Model),
    /// Every retained state is (nearly) the same point.
    Degenerate(Model),
}

impl std::fmt::Display for WarmError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WarmError::Fault(m) => write!(f, "warm-up of the {} system left the admitted domain", m.name()),
            WarmError::Degenerate(m) => write!(f, "warm states of the {} system collapsed onto one point", m.name()),
        }
    }
}

/// 64 states on the canonical attractor of each model.
#[derive(Clone, Debug, PartialEq)]
pub struct WarmTables {
    states: [[State; WARM_STATES]; MODELS],
}

fn step(model: Model, s: &State, h: f64) -> Result<State, Fault> {
    let c = model.canonical_coefficient();
    match model {
        Model::Lorenz => rk4_step::<Lorenz>(s, c, h),
        Model::Rossler => rk4_step::<Rossler>(s, c, h),
        Model::Thomas => rk4_step::<Thomas>(s, c, h),
    }
}

/// The largest extent of a table along any one coordinate.
fn spread(table: &[State; WARM_STATES]) -> f64 {
    (0..3)
        .map(|k| {
            let (lo, hi) = table.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| (lo.min(p[k]), hi.max(p[k])));
            hi - lo
        })
        .fold(0.0f64, f64::max)
}

/// Refuses a table whose states are (nearly) one point.
fn verify_spread(model: Model, table: &[State; WARM_STATES]) -> Result<(), WarmError> {
    if !(spread(table) >= WARM_MIN_SPREAD) {
        return Err(WarmError::Degenerate(model));
    }
    Ok(())
}

impl WarmTables {
    /// Generates and verifies the tables. Not for the audio thread (about
    /// 135,000 RK4 steps).
    pub fn generate() -> Result<WarmTables, WarmError> {
        let mut states = [[[0.0; 3]; WARM_STATES]; MODELS];
        for model in Model::ALL {
            let mut s = model.warm_start();
            let fault = |_| WarmError::Fault(model);
            for _ in 0..WARM_TRANSIENT_STEPS {
                s = step(model, &s, WARM_STEP).map_err(fault)?;
            }
            let table = &mut states[model.index()];
            table[0] = s;
            for slot in table.iter_mut().skip(1) {
                for _ in 0..WARM_SPACING_STEPS {
                    s = step(model, &s, WARM_STEP).map_err(fault)?;
                }
                *slot = s;
            }
            verify_spread(model, table)?;
        }
        Ok(WarmTables { states })
    }

    /// The warm state `index` (taken modulo 64) of `model`.
    #[inline]
    pub fn state(&self, model: Model, index: usize) -> State {
        self.states[model.index()][index % WARM_STATES]
    }

    /// All 64 states of `model`.
    pub fn table(&self, model: Model) -> &[State; WARM_STATES] {
        &self.states[model.index()]
    }
}

/// SplitMix64 (Steele, Lea, Flood 2014): the finalizer applied to `z` plus
/// the golden-gamma increment. A fixed, platform-independent integer mixer.
#[inline]
pub fn splitmix64(z: u64) -> u64 {
    let mut z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Index of the warm state a note starts on.
///
/// The 64-bit word `seed | channel << 16 | key << 24 | serial << 32` (the
/// low 32 bits of the note-on serial) goes through [`splitmix64`]; the top
/// six bits of the result are the index. Stable across builds and platforms.
#[inline]
pub fn warm_index(seed: u16, channel: u8, key: u8, serial: u64) -> usize {
    let word = seed as u64 | (channel as u64) << 16 | (key as u64) << 24 | (serial & 0xFFFF_FFFF) << 32;
    (splitmix64(word) >> 58) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splitmix_matches_the_published_sequence() {
        // The first outputs of SplitMix64 seeded with 0 and with 1234567
        // (the reference vectors used by its public-domain implementations):
        // state advances by the golden gamma, output is the finalizer.
        let mut state = 0u64;
        let mut next = || {
            let out = splitmix64(state);
            state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
            out
        };
        assert_eq!([next(), next(), next()], [0xE220_A839_7B1D_CDAF, 0x6E78_9E6A_A1B9_65F4, 0x06C4_5D18_8009_454F]);
        let mut state = 1_234_567u64;
        let mut next = || {
            let out = splitmix64(state);
            state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
            out
        };
        assert_eq!([next(), next()], [6_457_827_717_110_365_317, 3_203_168_211_198_807_973]);
    }

    #[test]
    fn warm_index_is_pinned_bounded_and_uses_every_input() {
        // Pinned: changing the mixer changes what every saved Seed sounds like.
        assert_eq!(warm_index(2026, 0, 69, 0), (splitmix64(2026 | 69 << 24) >> 58) as usize);
        let base = (0..4096u64).map(|n| warm_index(2026, 0, 60, n)).collect::<Vec<_>>();
        assert!(base.iter().all(|i| *i < WARM_STATES));
        let mut seen = [0u32; WARM_STATES];
        for i in &base {
            seen[*i] += 1;
        }
        // 4096 draws over 64 cells: every cell is hit, none grossly over-used.
        assert!(seen.iter().all(|n| *n > 20 && *n < 130), "{seen:?}");
        let differs = |other: Vec<usize>| base.iter().zip(other.iter()).filter(|(a, b)| a != b).count();
        assert!(differs((0..4096u64).map(|n| warm_index(2027, 0, 60, n)).collect()) > 3800, "seed");
        assert!(differs((0..4096u64).map(|n| warm_index(2026, 1, 60, n)).collect()) > 3800, "channel");
        assert!(differs((0..4096u64).map(|n| warm_index(2026, 0, 61, n)).collect()) > 3800, "key");
        assert!(differs((0..4096u64).map(|n| warm_index(2026, 0, 60, n + 1)).collect()) > 3800, "serial");
        assert_eq!(warm_index(7, 3, 9, 5), warm_index(7, 3, 9, 5 + (1 << 32)), "only the low 32 bits of the serial are used");
    }

    #[test]
    fn a_collapsed_table_is_recognised() {
        assert_eq!(spread(&[[1.5, -2.0, 0.25]; WARM_STATES]), 0.0, "64 equal states have no extent");
        let mut table = [[1.5, -2.0, 0.25]; WARM_STATES];
        table[7][2] += 0.5 * WARM_MIN_SPREAD;
        assert_eq!(
            verify_spread(Model::Lorenz, &table),
            Err(WarmError::Degenerate(Model::Lorenz)),
            "below the threshold the table is refused"
        );
        assert_eq!(verify_spread(Model::Thomas, &[[f64::NAN; 3]; WARM_STATES]), Err(WarmError::Degenerate(Model::Thomas)));
        table[9][1] -= 3.0;
        assert_eq!(spread(&table), 3.0);
        let real = WarmTables::generate().unwrap();
        for m in Model::ALL {
            assert!(
                spread(real.table(m)) > 1.0 && verify_spread(m, real.table(m)).is_ok(),
                "{m:?}: the real tables are spread over the attractor"
            );
        }
        assert!(WarmError::Degenerate(Model::Thomas).to_string().contains("collapsed"));
    }

    #[test]
    fn tables_are_finite_spread_and_reproducible() {
        let a = WarmTables::generate().unwrap();
        let b = WarmTables::generate().unwrap();
        assert_eq!(a, b, "generation is deterministic");
        for m in Model::ALL {
            let t = a.table(m);
            assert!(t.iter().all(crate::integrator::admitted));
            for i in 0..WARM_STATES {
                for j in i + 1..WARM_STATES {
                    assert_ne!(t[i], t[j], "{m:?}: states {i} and {j} coincide");
                }
            }
            assert_eq!(a.state(m, 3), a.state(m, 3 + WARM_STATES));
        }
    }
}
