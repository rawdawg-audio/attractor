//! Attractor core: the dynamical-system engine and everything that is
//! independent of a plugin format or a window system.
//!
//! * [`params`]: the one parameter schema (IDs, keys, ranges, mappings, text).
//! * [`dynamics`]: the Lorenz, Rössler and Thomas vector fields and their
//!   fixed constants; [`integrator`]: bounded classical RK4 with the fault
//!   envelope; [`seed`]: warm-state tables and the deterministic seed mixer.
//! * [`projection`], [`oscillator`], [`resample`]: readout of the trajectory,
//!   the Tuned carrier, the DC blocker and the 2x decimator.
//! * [`trig`]: the pure-arithmetic sine both of them use.
//! * [`envelope`], [`voice`], [`midi`]: ADSR, voices, note ownership, events.
//! * [`engine`]: the instrument. Sample-accurate, allocation-free processing.
//! * [`state`], [`presets`]: the versioned document format and factory patches.
//! * [`rt`]: lock-free transport between the audio thread and the rest.
//! * [`analysis`]: measurement and offline rendering helpers for tests and tools.
//!
//! No `unsafe`, no host SDK, no UI.
#![forbid(unsafe_code)]

pub mod analysis;
pub mod dynamics;
pub mod engine;
pub mod envelope;
pub mod integrator;
pub mod midi;
pub mod oscillator;
pub mod params;
pub mod presets;
pub mod projection;
pub mod resample;
pub mod rt;
pub mod seed;
pub mod state;
pub mod trig;
pub mod voice;

/// Product name shown to hosts and users.
pub const PRODUCT_NAME: &str = "Attractor";
/// Stable CLAP plugin ID (ADR 0001). Never change after a release.
pub const CLAP_ID: &str = "com.leo-aa88.attractor";
/// Vendor string (ADR 0001).
pub const VENDOR: &str = "leo-aa88";
/// Project URL.
pub const URL: &str = "https://github.com/rawdawg-audio/attractor";
/// One-line description shown by hosts.
pub const DESCRIPTION: &str = "Nonlinear dynamical-system synthesizer";
/// Plugin version (the workspace version).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Fixed processing latency in host frames: the group delay of the 65-tap
/// decimator (32 internal samples at twice the host rate). TDD §4.4.
pub const LATENCY_FRAMES: u32 = 16;
