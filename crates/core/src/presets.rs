//! The factory patches: fixed parameter data, no randomness, nothing that
//! needs another plugin.
//!
//! Each row is the complete patch in schema order. `docs/USER_GUIDE.md`
//! describes how to play them; `cargo xtask listen` renders each one, and
//! `docs/verification/listening-manifest.md` records what was measured.

use crate::params::{ParamValues, PARAM_COUNT};
use crate::state::Preset;

/// One factory patch.
#[derive(Clone, Copy, Debug)]
pub struct FactoryPreset {
    pub name: &'static str,
    /// What it is and how to play it.
    pub description: &'static str,
    /// Plain values in schema order: model, mode, dynamics, rate,
    /// projection, influence, width, attack_ms, decay_ms, sustain,
    /// release_ms, velocity, output_db, seed.
    pub values: [f64; PARAM_COUNT],
}

impl FactoryPreset {
    pub fn values(&self) -> ParamValues {
        ParamValues(self.values)
    }

    pub fn to_preset(&self) -> Preset {
        Preset { name: self.name.to_owned(), description: self.description.to_owned(), params: self.values() }
    }
}

const LORENZ: f64 = 0.0;
const ROSSLER: f64 = 1.0;
const THOMAS: f64 = 2.0;
const ORBIT: f64 = 0.0;
const TUNED: f64 = 1.0;

/// Dynamics values of the classical coefficients.
const U_LORENZ: f64 = 0.4;
const U_ROSSLER: f64 = 3.2 / 3.5;
const U_THOMAS: f64 = (0.30 - 0.208186) / 0.12;

/// Number of factory patches.
pub const FACTORY_COUNT: usize = 15;

/// The factory patches, in menu order: five per model.
pub static FACTORY: [FactoryPreset; FACTORY_COUNT] = [
    // ---- Lorenz ----
    FactoryPreset {
        name: "Butterfly Engine",
        description: "Lorenz, Orbit: the classical butterfly heard along X. A rough, lobe-switching growl whose speed follows the key. Play low and mid keys.",
        //       model   mode   dyn       rate  proj  infl  width atk   dec    sus   rel    vel  out   seed
        values: [LORENZ, ORBIT, U_LORENZ, 1.0, 0.0, 0.65, 0.5, 8.0, 300.0, 0.85, 400.0, 0.7, -6.0, 2026.0],
    },
    FactoryPreset {
        name: "Edge of Order",
        description: "Lorenz, Orbit, slow: ρ near the low end of the range, heard along Z. Long irregular pulses; hold a low note and wait.",
        values: [LORENZ, ORBIT, 0.22, 0.25, 0.667, 0.65, 0.7, 400.0, 1500.0, 0.9, 2500.0, 0.4, -5.0, 1963.0],
    },
    FactoryPreset {
        name: "Double Scroll Choir",
        description: "Lorenz, Tuned: a stable sine at the key, phase-bent by the butterfly. Slow attack, wide; chords shimmer without drifting off pitch.",
        values: [LORENZ, TUNED, U_LORENZ, 0.5, 0.2, 0.45, 0.9, 350.0, 1200.0, 0.8, 1800.0, 0.5, -6.0, 28.0],
    },
    FactoryPreset {
        name: "Magnetic Growl",
        description: "Lorenz, Tuned, full Influence at a high rate: a pitched bass with a restless, buzzing edge. Play below middle C.",
        values: [LORENZ, TUNED, 0.7, 3.0, 0.0, 1.0, 0.3, 4.0, 180.0, 0.7, 250.0, 0.85, -6.0, 77.0],
    },
    FactoryPreset {
        name: "Event Disturbance",
        description: "Lorenz, Orbit, fast and short: a percussive burst of the attractor that decays to nothing. Each strike starts somewhere else.",
        values: [LORENZ, ORBIT, 0.9, 2.5, 0.333, 0.65, 0.8, 2.0, 220.0, 0.0, 180.0, 0.9, -4.0, 404.0],
    },
    // ---- Rössler ----
    FactoryPreset {
        name: "Spiral Bass",
        description: "Rössler, Tuned: the classical spiral gently wobbling a sine. A round bass with slow internal motion; the default kind of sound.",
        values: [ROSSLER, TUNED, U_ROSSLER, 1.0, 0.0, 0.6, 0.25, 6.0, 250.0, 0.75, 300.0, 0.8, -6.0, 2026.0],
    },
    FactoryPreset {
        name: "Folded Signal",
        description: "Rössler, Orbit: the spiral itself along X with the fold along Z on the sides. A reedy, almost-periodic tone near the key's pitch.",
        values: [ROSSLER, ORBIT, U_ROSSLER, 1.0, 0.0, 0.65, 0.6, 15.0, 400.0, 0.8, 500.0, 0.7, -5.0, 57.0],
    },
    FactoryPreset {
        name: "Period Doubling",
        description: "Rössler, Orbit, c lowered into the period-doubling range: a steady tone with a clear sub-octave. Move Dynamics to hear the orbit split.",
        values: [ROSSLER, ORBIT, 0.30, 1.0, 0.0, 0.65, 0.4, 10.0, 300.0, 0.85, 400.0, 0.6, -5.0, 1976.0],
    },
    FactoryPreset {
        name: "Tidal Lead",
        description: "Rössler, Tuned, fast flow and strong Influence: a singing lead whose brightness surges with the spiral. Play melodies above middle C.",
        values: [ROSSLER, TUNED, 0.8, 2.0, 0.15, 0.85, 0.45, 12.0, 350.0, 0.7, 450.0, 0.75, -6.0, 310.0],
    },
    FactoryPreset {
        name: "Slow Collapse",
        description: "Rössler, Tuned, very slow flow along Z: mostly a pure tone, with the fold arriving now and then as a swell of colour. Long release.",
        values: [ROSSLER, TUNED, U_ROSSLER, 0.125, 0.667, 0.9, 0.7, 900.0, 2500.0, 0.85, 5000.0, 0.3, -6.0, 9.0],
    },
    // ---- Thomas ----
    FactoryPreset {
        name: "Cyclic Glass",
        description: "Thomas, Tuned: a clear bell-like tone with slow, symmetric colour changes. Short attack, long decay; play single notes high up.",
        values: [THOMAS, TUNED, U_THOMAS, 1.0, 0.0, 0.7, 0.6, 3.0, 2200.0, 0.15, 1800.0, 0.85, -6.0, 208.0],
    },
    FactoryPreset {
        name: "Labyrinth",
        description: "Thomas, Orbit: the wandering walk between the system's cells. A hollow, unstable tone that never quite repeats.",
        values: [THOMAS, ORBIT, U_THOMAS, 1.0, 0.0, 0.65, 0.8, 20.0, 500.0, 0.8, 700.0, 0.6, -4.0, 186.0],
    },
    FactoryPreset {
        name: "Symmetry Break",
        description: "Thomas, Orbit, b lowered: wider excursions and rougher motion. The three coordinates are spread across the stereo field.",
        values: [THOMAS, ORBIT, 1.0, 1.5, 0.5, 0.65, 1.0, 5.0, 350.0, 0.7, 350.0, 0.8, -4.0, 3.0],
    },
    FactoryPreset {
        name: "Alien Reed",
        description: "Thomas, Tuned, fast flow and full Influence: a nasal, vocal reed with a restless second harmonic. Play short phrases.",
        values: [THOMAS, TUNED, 0.9, 4.0, 0.333, 1.0, 0.35, 25.0, 200.0, 0.8, 220.0, 0.8, -6.0, 51.0],
    },
    FactoryPreset {
        name: "Pendular Veil",
        description: "Thomas, Tuned, slow and wide: a soft pad whose stereo image swings as the system turns. Hold chords.",
        values: [THOMAS, TUNED, 0.55, 0.25, 0.1, 0.55, 1.0, 600.0, 1800.0, 0.8, 3000.0, 0.4, -6.0, 1999.0],
    },
];

/// The factory patch called `name` (exact match).
pub fn find(name: &str) -> Option<&'static FactoryPreset> {
    FACTORY.iter().find(|p| p.name == name)
}
