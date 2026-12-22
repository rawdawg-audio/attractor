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
///
/// Output values are balanced by measurement (`cargo xtask listen`), on the
/// **A-weighted** level of a single A3 at velocity 0.8, so that energy below
/// the range of hearing does not count as loudness: the sustained patches
/// sit between −44 and −34 dB(A). Plain RMS was used first and let two
/// Orbit patches through whose energy was mostly below 40 Hz; the owner
/// found one of them inaudible.
pub static FACTORY: [FactoryPreset; FACTORY_COUNT] = [
    // ---- Lorenz ----
    FactoryPreset {
        name: "Butterfly Engine",
        description: "Lorenz, Orbit, heard along Z with X and Y on the sides: the butterfly's wing-beat as a rough, breathing growl near the key. Not a tuned pitch. Play low and mid keys; move Dynamics to speed the beat.",
        //       model   mode   dyn       rate  proj   infl  width atk   dec    sus   rel    vel  out   seed
        values: [LORENZ, ORBIT, U_LORENZ, 1.0, 0.667, 0.65, 0.6, 8.0, 300.0, 0.85, 400.0, 0.7, 3.5, 2026.0],
    },
    FactoryPreset {
        name: "Edge of Order",
        description: "Lorenz, Orbit, at three quarters speed, just above the ρ where the system would come to rest, heard between Y and Z: a low, rough tone that surges irregularly. Its energy sits well below the key, so play from middle C up; on low keys most of it is below hearing. Below Dynamics 0.24 it eventually falls silent.",
        values: [LORENZ, ORBIT, 0.26, 0.75, 0.6, 0.65, 0.8, 400.0, 1500.0, 0.9, 2500.0, 0.4, 6.0, 1963.0],
    },
    FactoryPreset {
        name: "Double Scroll Choir",
        description: "Lorenz, Tuned: a sine at the key whose phase drifts with the butterfly, slowly and differently left and right. Slow attack; chords beat gently without leaving their pitch.",
        values: [LORENZ, TUNED, U_LORENZ, 0.5, 0.2, 0.6, 1.0, 350.0, 1200.0, 0.8, 1800.0, 0.5, -8.0, 28.0],
    },
    FactoryPreset {
        name: "Magnetic Growl",
        description: "Lorenz, Tuned, full Influence, the flow at four times the usual speed along Z, exact mono: a punchy pitched bass with a rough, unsteady edge. Play below middle C.",
        values: [LORENZ, TUNED, 0.7, 4.0, 0.667, 1.0, 0.0, 4.0, 120.0, 0.55, 250.0, 0.85, -2.0, 77.0],
    },
    FactoryPreset {
        name: "Event Disturbance",
        description: "Lorenz, Orbit, fast and short: a burst of the attractor that dies away by itself. Percussive; every strike starts somewhere else on the butterfly, so no two are alike.",
        values: [LORENZ, ORBIT, 0.9, 2.5, 0.333, 0.65, 0.8, 2.0, 220.0, 0.0, 180.0, 0.9, 3.0, 404.0],
    },
    // ---- Rössler ----
    FactoryPreset {
        name: "Spiral Bass",
        description: "Rössler, Tuned, nearly mono: a sine at the key, bent by the spiral at twice the usual flow speed, with a plucked envelope. A round bass with a slow internal wobble. Play below middle C.",
        values: [ROSSLER, TUNED, U_ROSSLER, 2.0, 0.0, 0.7, 0.1, 4.0, 700.0, 0.45, 250.0, 0.8, -4.0, 2026.0],
    },
    FactoryPreset {
        name: "Folded Signal",
        description: "Rössler, Orbit: the chaotic spiral itself along X, with Y and the folding Z on the sides. A reedy, never quite repeating tone about half a semitone above the key.",
        values: [ROSSLER, ORBIT, U_ROSSLER, 1.0, 0.1, 0.65, 0.9, 40.0, 400.0, 0.8, 500.0, 0.7, 1.5, 57.0],
    },
    FactoryPreset {
        name: "Period Doubling",
        description: "Rössler, Orbit, c lowered to 3.55 where the orbit closes after two turns: a steady periodic tone with a real octave below. Sweep Dynamics up to hear it split again and dissolve.",
        values: [ROSSLER, ORBIT, 0.30, 1.0, 0.0, 0.65, 0.4, 10.0, 300.0, 0.85, 400.0, 0.6, 2.5, 1976.0],
    },
    FactoryPreset {
        name: "Tidal Lead",
        description: "Rössler, Tuned, the flow at four times the usual speed and strong Influence, wide: a sustained lead at the key's pitch with a quick, irregular shimmer. Play melodies above middle C.",
        values: [ROSSLER, TUNED, 0.8, 4.0, 0.15, 0.85, 0.8, 40.0, 350.0, 0.9, 600.0, 0.75, -6.5, 310.0],
    },
    FactoryPreset {
        name: "Slow Collapse",
        description: "Rössler, Tuned, the slowest flow, heard along Z: almost a pure tone, with the fold arriving now and then as a brief change of colour. Long attack and release.",
        values: [ROSSLER, TUNED, U_ROSSLER, 0.125, 0.667, 0.9, 0.7, 900.0, 2500.0, 0.85, 5000.0, 0.3, -8.0, 9.0],
    },
    // ---- Thomas ----
    FactoryPreset {
        name: "Cyclic Glass",
        description: "Thomas, Tuned: a struck tone at the key with a long decay, its colour turning slowly as the system walks. Play single notes high up.",
        values: [THOMAS, TUNED, U_THOMAS, 1.0, 0.0, 0.7, 0.6, 3.0, 2200.0, 0.15, 1800.0, 0.85, -5.5, 208.0],
    },
    FactoryPreset {
        name: "Labyrinth",
        description: "Thomas, Orbit, b lowered to 0.18 where the walk between the system's cells is chaotic: a hollow, wandering murmur an octave or more below the key. Play above middle C; on low keys most of it is below hearing.",
        values: [THOMAS, ORBIT, 1.0, 1.4, 0.0, 0.65, 0.8, 20.0, 500.0, 0.8, 700.0, 0.6, 4.5, 186.0],
    },
    FactoryPreset {
        name: "Symmetry Break",
        description: "Thomas, Orbit, on a closed orbit (b = 0.216): a steady, hollow periodic tone about a fifth below the key. Left and right are the same wave a third of a period apart.",
        values: [THOMAS, ORBIT, 0.7, 1.4, 0.0, 0.65, 1.0, 5.0, 350.0, 0.8, 350.0, 0.8, 4.5, 3.0],
    },
    FactoryPreset {
        name: "Alien Reed",
        description: "Thomas, Tuned, the flow at four times the usual speed, full Influence, wide: a nasal tone at the key whose second harmonic and stereo image never sit still. Play sustained phrases.",
        values: [THOMAS, TUNED, 0.9, 4.0, 0.333, 1.0, 0.9, 60.0, 300.0, 0.9, 350.0, 0.8, -6.0, 51.0],
    },
    FactoryPreset {
        name: "Pendular Veil",
        description: "Thomas, Tuned, slow and wide: a soft pad at the key whose stereo image swings as the system turns. Hold chords.",
        values: [THOMAS, TUNED, 0.55, 0.25, 0.1, 0.55, 1.0, 600.0, 1800.0, 0.8, 3000.0, 0.4, -8.0, 1999.0],
    },
];

/// The factory patch called `name` (exact match).
pub fn find(name: &str) -> Option<&'static FactoryPreset> {
    FACTORY.iter().find(|p| p.name == name)
}
