//! The one parameter schema (TDD §5).
//!
//! Every consumer derives from [`DESCRIPTORS`]: the engine, the state
//! format, CLAP (plain values), VST3 (normalized values through
//! [`ParamDesc::to_normalized`] / [`ParamDesc::to_plain`]), the editor and
//! the command-line tools.
//!
//! Values are stored in **plain** (physical) units everywhere. IDs and keys
//! are append-only and never repurposed (ADR 0001); `stable_schema_snapshot`
//! pins them.

use crate::dynamics::{Mode, Model};
use std::fmt::Write as _;

/// Number of parameters.
pub const PARAM_COUNT: usize = 14;

/// Stable parameter identity. The discriminant is the index into
/// [`DESCRIPTORS`]; the host-visible numeric ID is [`ParamId::id`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u8)]
pub enum ParamId {
    Model = 0,
    Mode = 1,
    Dynamics = 2,
    Rate = 3,
    Projection = 4,
    Influence = 5,
    Width = 6,
    Attack = 7,
    Decay = 8,
    Sustain = 9,
    Release = 10,
    Velocity = 11,
    OutputDb = 12,
    Seed = 13,
}

/// First host-visible parameter ID.
pub const FIRST_ID: u32 = 100;

impl ParamId {
    /// Every parameter in schema order.
    pub const ALL: [ParamId; PARAM_COUNT] = [
        ParamId::Model,
        ParamId::Mode,
        ParamId::Dynamics,
        ParamId::Rate,
        ParamId::Projection,
        ParamId::Influence,
        ParamId::Width,
        ParamId::Attack,
        ParamId::Decay,
        ParamId::Sustain,
        ParamId::Release,
        ParamId::Velocity,
        ParamId::OutputDb,
        ParamId::Seed,
    ];

    /// Index into [`DESCRIPTORS`] and [`ParamValues`].
    #[inline]
    pub const fn index(self) -> usize {
        self as usize
    }

    /// Host-visible stable numeric ID (100…113).
    #[inline]
    pub const fn id(self) -> u32 {
        FIRST_ID + self as u32
    }

    /// The parameter with this host-visible ID.
    #[inline]
    pub fn from_id(id: u32) -> Option<ParamId> {
        let index = id.checked_sub(FIRST_ID)? as usize;
        ParamId::ALL.get(index).copied()
    }

    /// The parameter with this state key.
    pub fn from_key(key: &str) -> Option<ParamId> {
        DESCRIPTORS.iter().find(|d| d.key == key).map(|d| d.id)
    }

    #[inline]
    pub fn desc(self) -> &'static ParamDesc {
        &DESCRIPTORS[self as usize]
    }
}

/// How a plain value maps to the normalized `0..=1` range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mapping {
    /// `plain = min + n * (max - min)`.
    Linear,
    /// `plain = min * (max / min)^n` (Rate and the envelope times).
    Log,
    /// Whole numbers: `plain = round(min + n * (max - min))`.
    Stepped,
}

/// When a change of the base value becomes audible.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// Follows the target through a one-pole smoother (see
    /// [`ParamDesc::smooth_ms`]), from the sample the change arrives at.
    Smoothed,
    /// Read when an envelope stage is entered; a running stage keeps its duration.
    StageEntry,
    /// Read at note-on; sounding notes keep their value.
    NoteOn,
}

/// Editor grouping.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    /// Which system, how it is played, where a note starts.
    System,
    /// The flow and its readout.
    Flow,
    /// ADSR and velocity.
    Envelope,
    /// Output level.
    Output,
}

/// Unit, used for text formatting and parsing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    /// Dimensionless; `decimals` digits.
    None,
    /// A model name.
    ModelName,
    /// A mode name.
    ModeName,
    /// A whole number.
    Integer,
    /// A factor, shown as `1.00x`.
    Times,
    Decibels,
    Milliseconds,
}

/// Everything known about one parameter.
#[derive(Clone, Copy, Debug)]
pub struct ParamDesc {
    pub id: ParamId,
    /// Stable key in state and preset documents.
    pub key: &'static str,
    /// Name shown by hosts and the editor.
    pub label: &'static str,
    pub unit: Unit,
    pub min: f64,
    pub max: f64,
    pub default: f64,
    pub mapping: Mapping,
    pub scope: Scope,
    /// Smoothing time constant in milliseconds ([`Scope::Smoothed`] only).
    pub smooth_ms: f64,
    pub group: Group,
    /// Digits after the decimal point in value text.
    pub decimals: u8,
    /// Every parameter here is automatable; the flag exists so adapters
    /// derive their host flags from the schema rather than assume it.
    pub automatable: bool,
    /// What the control does to the sound.
    pub tooltip: &'static str,
}

const fn p(
    id: ParamId,
    key: &'static str,
    label: &'static str,
    unit: Unit,
    range: (f64, f64, f64),
    mapping: Mapping,
    scope: Scope,
    smooth_ms: f64,
    group: Group,
    decimals: u8,
    tooltip: &'static str,
) -> ParamDesc {
    ParamDesc {
        id,
        key,
        label,
        unit,
        min: range.0,
        max: range.1,
        default: range.2,
        mapping,
        scope,
        smooth_ms,
        group,
        decimals,
        automatable: true,
        tooltip,
    }
}

use Group as G;
use Mapping::{Linear, Log, Stepped};
use ParamId as P;
use Scope as S;
use Unit as U;

/// The canonical default of Dynamics: Rössler's classical `c = 5.7`.
pub const DYNAMICS_DEFAULT: f64 = 3.2 / 3.5;

/// The schema, in ID order.
pub static DESCRIPTORS: [ParamDesc; PARAM_COUNT] = [
    p(
        P::Model,
        "model",
        "Attractor",
        U::ModelName,
        (0.0, 2.0, 1.0),
        Stepped,
        S::NoteOn,
        0.0,
        G::System,
        0,
        "The system the next note integrates: Lorenz, Rössler or Thomas. Notes that are sounding keep theirs; there is no crossfade.",
    ),
    p(
        P::Mode,
        "mode",
        "Mode",
        U::ModeName,
        (0.0, 1.0, 1.0),
        Stepped,
        S::NoteOn,
        0.0,
        G::System,
        0,
        "Orbit: the trajectory itself is the sound, the key sets how fast it runs. Tuned: a sine at the key's pitch, reshaped by the trajectory. Applies to the next note.",
    ),
    p(
        P::Dynamics,
        "dynamics",
        "Dynamics",
        U::None,
        (0.0, 1.0, DYNAMICS_DEFAULT),
        Linear,
        S::Smoothed,
        30.0,
        G::Flow,
        3,
        "Moves the system's coefficient: Lorenz ρ 20 to 40, Rössler c 2.5 to 6, Thomas b 0.30 to 0.18. Not a chaos amount: some settings are periodic or come to rest.",
    ),
    p(
        P::Rate,
        "rate",
        "Rate",
        U::Times,
        (0.125, 4.0, 1.0),
        Log,
        S::Smoothed,
        20.0,
        G::Flow,
        2,
        "How fast the system runs relative to the key. High keys and high rates reach a speed limit, shown as a cap.",
    ),
    p(
        P::Projection,
        "projection",
        "Projection",
        U::None,
        (0.0, 1.0, 0.0),
        Linear,
        S::Smoothed,
        15.0,
        G::Flow,
        3,
        "Which coordinate is heard: X at 0, Y at a third, Z at two thirds, X again at 1, blending in between.",
    ),
    p(
        P::Influence,
        "influence",
        "Influence",
        U::None,
        (0.0, 1.0, 0.65),
        Linear,
        S::Smoothed,
        20.0,
        G::Flow,
        3,
        "Tuned mode only: how far the trajectory bends the sine's phase and shape. 0 is a pure sine. Has no effect in Orbit.",
    ),
    p(
        P::Width,
        "width",
        "Stereo Width",
        U::None,
        (0.0, 1.0, 0.35),
        Linear,
        S::Smoothed,
        20.0,
        G::Flow,
        3,
        "Left and right read the same trajectory along different coordinates. 0 is exact mono.",
    ),
    p(
        P::Attack,
        "attack_ms",
        "Attack",
        U::Milliseconds,
        (2.0, 10_000.0, 20.0),
        Log,
        S::StageEntry,
        0.0,
        G::Envelope,
        1,
        "Time to rise from silence to full level. Read when a note starts.",
    ),
    p(
        P::Decay,
        "decay_ms",
        "Decay",
        U::Milliseconds,
        (2.0, 10_000.0, 250.0),
        Log,
        S::StageEntry,
        0.0,
        G::Envelope,
        1,
        "Time to fall from full level to the sustain level. Read when the decay starts.",
    ),
    p(
        P::Sustain,
        "sustain",
        "Sustain",
        U::None,
        (0.0, 1.0, 0.75),
        Linear,
        S::Smoothed,
        10.0,
        G::Envelope,
        3,
        "Level held while the key (or the pedal) is down. Moves sounding notes.",
    ),
    p(
        P::Release,
        "release_ms",
        "Release",
        U::Milliseconds,
        (2.0, 20_000.0, 800.0),
        Log,
        S::StageEntry,
        0.0,
        G::Envelope,
        1,
        "Time to fade to silence after the key and the pedal are up. Read when the release starts.",
    ),
    p(
        P::Velocity,
        "velocity",
        "Velocity",
        U::None,
        (0.0, 1.0, 0.8),
        Linear,
        S::Smoothed,
        10.0,
        G::Envelope,
        3,
        "How much key velocity changes loudness. 0 plays every note at full level.",
    ),
    p(
        P::OutputDb,
        "output_db",
        "Output",
        U::Decibels,
        (-60.0, 6.0, -6.0),
        Linear,
        S::Smoothed,
        20.0,
        G::Output,
        1,
        "Output level. Each voice also has a fixed 12 dB of headroom, so one note is quieter than a chord.",
    ),
    p(
        P::Seed,
        "seed",
        "Seed",
        U::Integer,
        (0.0, 65_535.0, 2026.0),
        Stepped,
        S::NoteOn,
        0.0,
        G::System,
        0,
        "Chooses where on the attractor each note starts. The same seed and the same notes give the same performance. Applies to the next note.",
    ),
];

impl ParamDesc {
    /// `true` for whole-number parameters (Attractor, Mode, Seed).
    #[inline]
    pub fn is_stepped(&self) -> bool {
        self.mapping == Mapping::Stepped
    }

    /// Number of steps between `min` and `max` for a stepped parameter, 0 otherwise.
    pub fn step_count(&self) -> u32 {
        if self.is_stepped() {
            (self.max - self.min) as u32
        } else {
            0
        }
    }

    /// Plain value for a normalized one. `n` is clamped to `0..=1`; the
    /// ends map to exactly `min` and `max`. Stepped parameters round to the
    /// nearest whole number (halves away from zero).
    pub fn to_plain(&self, n: f64) -> f64 {
        let n = if n.is_nan() { 0.0 } else { n.clamp(0.0, 1.0) };
        if n <= 0.0 {
            return self.min;
        }
        if n >= 1.0 {
            return self.max;
        }
        let v = match self.mapping {
            Mapping::Linear => self.min + n * (self.max - self.min),
            Mapping::Log => self.min * (self.max / self.min).powf(n),
            Mapping::Stepped => (self.min + n * (self.max - self.min)).round(),
        };
        v.clamp(self.min, self.max)
    }

    /// Normalized value for a plain one (clamped to the range).
    pub fn to_normalized(&self, plain: f64) -> f64 {
        let v = if plain.is_nan() { self.default } else { plain.clamp(self.min, self.max) };
        if v <= self.min {
            return 0.0;
        }
        if v >= self.max {
            return 1.0;
        }
        let n = match self.mapping {
            Mapping::Linear | Mapping::Stepped => (v - self.min) / (self.max - self.min),
            Mapping::Log => (v / self.min).ln() / (self.max / self.min).ln(),
        };
        n.clamp(0.0, 1.0)
    }

    /// Normalized default.
    pub fn default_normalized(&self) -> f64 {
        self.to_normalized(self.default)
    }

    /// Automation input: `None` for NaN or infinity (the event is ignored),
    /// otherwise the value clamped into the range, rounded if the parameter
    /// is stepped, with [`flush_tiny`] applied.
    #[inline]
    pub fn sanitize_plain(&self, plain: f64) -> Option<f64> {
        if !plain.is_finite() {
            return None;
        }
        let v = flush_tiny(plain).clamp(self.min, self.max);
        Some(if self.is_stepped() { v.round() } else { v })
    }

    /// Automation input in normalized form (VST3): `None` for non-finite,
    /// otherwise the plain value exactly as [`sanitize_plain`](Self::sanitize_plain)
    /// would store it: what the adapter stores must be what the engine plays.
    #[inline]
    pub fn sanitize_normalized(&self, n: f64) -> Option<f64> {
        if !n.is_finite() {
            return None;
        }
        self.sanitize_plain(self.to_plain(n))
    }

    /// State input: only finite values inside the range are valid, and a
    /// stepped parameter's value must be a whole number. Nothing is clamped
    /// or rounded.
    #[inline]
    pub fn is_valid_plain(&self, plain: f64) -> bool {
        plain.is_finite() && plain >= self.min && plain <= self.max && (!self.is_stepped() || plain.fract() == 0.0)
    }

    /// Unit text for hosts that show it separately from the number.
    pub fn unit_label(&self) -> &'static str {
        match self.unit {
            Unit::None | Unit::ModelName | Unit::ModeName | Unit::Integer => "",
            Unit::Times => "x",
            Unit::Decibels => "dB",
            Unit::Milliseconds => "ms",
        }
    }

    /// Value text with its unit, e.g. `Rössler`, `Tuned`, `0.914`, `1.00x`,
    /// `20.0 ms`, `1.50 s`, `-6.0 dB`, `2026`.
    pub fn format_plain(&self, plain: f64) -> String {
        let v = if plain.is_finite() { plain.clamp(self.min, self.max) } else { self.default };
        let mut s = String::new();
        let d = self.decimals as usize;
        match self.unit {
            Unit::None => {
                let _ = write!(s, "{v:.d$}");
            }
            Unit::ModelName => s.push_str(Model::from_plain(v).name()),
            Unit::ModeName => s.push_str(Mode::from_plain(v).name()),
            Unit::Integer => {
                let _ = write!(s, "{}", v.round() as i64);
            }
            Unit::Times => {
                let _ = write!(s, "{v:.d$}x");
            }
            Unit::Decibels => {
                let _ = write!(s, "{v:.d$} dB");
            }
            Unit::Milliseconds => {
                if v < 1000.0 {
                    let _ = write!(s, "{v:.d$} ms");
                } else {
                    let _ = write!(s, "{:.2} s", v / 1000.0);
                }
            }
        }
        s
    }

    /// Value text for a normalized value.
    pub fn format_normalized(&self, n: f64) -> String {
        self.format_plain(self.to_plain(n))
    }

    /// Parses value text: a name (Attractor, Mode) or a number with an
    /// optional unit. Times accept `ms` and `s`. Returns the plain value
    /// clamped into the range (and rounded if stepped), or `None`.
    pub fn parse_plain(&self, text: &str) -> Option<f64> {
        let t = text.trim();
        match self.unit {
            Unit::ModelName => {
                let lower = t.to_lowercase();
                for m in Model::ALL {
                    if lower == m.name().to_lowercase() || (m == Model::Rossler && (lower == "rossler" || lower == "roessler")) {
                        return Some(m.index() as f64);
                    }
                }
            }
            Unit::ModeName => {
                let lower = t.to_lowercase();
                for m in Mode::ALL {
                    if lower == m.name().to_lowercase() {
                        return Some(m.index() as f64);
                    }
                }
            }
            _ => {}
        }
        let split = t.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-' || c == '+' || c == 'e' || c == 'E')).unwrap_or(t.len());
        // "1e" or "e" alone are not numbers; `parse` rejects them.
        let (number, suffix) = t.split_at(split);
        let value: f64 = number.trim().parse().ok()?;
        if !value.is_finite() {
            return None;
        }
        let suffix = suffix.trim().to_ascii_lowercase();
        let plain = match (self.unit, suffix.as_str()) {
            (_, "") => value,
            (Unit::Milliseconds, "ms") => value,
            (Unit::Milliseconds, "s") => value * 1000.0,
            (Unit::Decibels, "db") => value,
            (Unit::Times, "x") => value,
            _ => return None,
        };
        self.sanitize_plain(plain)
    }
}

/// A complete set of plain parameter values, in schema order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ParamValues(pub [f64; PARAM_COUNT]);

impl Default for ParamValues {
    fn default() -> Self {
        ParamValues(std::array::from_fn(|i| DESCRIPTORS[i].default))
    }
}

/// Magnitudes below this are taken as exactly zero wherever a value enters
/// the instrument (parameters, state documents, velocities).
pub const TINY: f64 = 1.0e-30;

/// `0.0` for a magnitude below [`TINY`], otherwise `v` unchanged.
///
/// No control of this instrument means anything at 1e-30 of its range, and
/// a value like 1e-310 would otherwise turn into subnormal arithmetic in
/// the voice loop, which some processors execute a hundred times slower.
/// Applied at admission, so the engine, the host's read-back and a saved
/// state all hold the same number.
#[inline]
pub fn flush_tiny(v: f64) -> f64 {
    if v.abs() < TINY {
        0.0
    } else {
        v
    }
}

impl ParamValues {
    #[inline]
    pub fn get(&self, id: ParamId) -> f64 {
        self.0[id.index()]
    }

    /// Stores a plain value, clamped into the range (rounded if stepped);
    /// non-finite values are ignored.
    #[inline]
    pub fn set(&mut self, id: ParamId, plain: f64) {
        if let Some(v) = id.desc().sanitize_plain(plain) {
            self.0[id.index()] = v;
        }
    }

    /// Builder form of [`set`](Self::set).
    pub fn with(mut self, id: ParamId, plain: f64) -> Self {
        self.set(id, plain);
        self
    }

    #[inline]
    pub fn normalized(&self, id: ParamId) -> f64 {
        id.desc().to_normalized(self.get(id))
    }

    /// `true` if every value is valid state input (finite, in range, whole where stepped).
    pub fn is_valid(&self) -> bool {
        DESCRIPTORS.iter().all(|d| d.is_valid_plain(self.0[d.id.index()]))
    }

    /// The model the next note will use.
    #[inline]
    pub fn model(&self) -> Model {
        Model::from_plain(self.get(ParamId::Model))
    }

    /// The mode the next note will use.
    #[inline]
    pub fn mode(&self) -> Mode {
        Mode::from_plain(self.get(ParamId::Mode))
    }

    /// The seed the next note will use.
    #[inline]
    pub fn seed(&self) -> u16 {
        self.get(ParamId::Seed).clamp(0.0, 65_535.0) as u16
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn automation_too_small_to_mean_anything_is_zero_in_both_forms() {
        for d in DESCRIPTORS.iter() {
            for tiny in [1.0e-33, -1.0e-33, 1.0e-300, -0.0] {
                if let Some(v) = d.sanitize_plain(tiny) {
                    assert!(v.to_bits() == 0f64.to_bits() || v == d.min, "{}: plain {tiny} -> {v}", d.key);
                }
                let v = d.sanitize_normalized(tiny).unwrap();
                if d.min == 0.0 {
                    assert_eq!(v.to_bits(), 0f64.to_bits(), "{}: normalized {tiny} -> {v}", d.key);
                }
            }
        }
    }

    /// The contract of TDD §5. Changing a line here changes what saved
    /// sessions and host automation mean: IDs and keys are append-only.
    #[test]
    fn stable_schema_snapshot() {
        let expected: [(u32, &str, &str, f64, f64, f64, Mapping, Scope, f64); PARAM_COUNT] = [
            (100, "model", "Attractor", 0.0, 2.0, 1.0, Stepped, S::NoteOn, 0.0),
            (101, "mode", "Mode", 0.0, 1.0, 1.0, Stepped, S::NoteOn, 0.0),
            (102, "dynamics", "Dynamics", 0.0, 1.0, 3.2 / 3.5, Linear, S::Smoothed, 30.0),
            (103, "rate", "Rate", 0.125, 4.0, 1.0, Log, S::Smoothed, 20.0),
            (104, "projection", "Projection", 0.0, 1.0, 0.0, Linear, S::Smoothed, 15.0),
            (105, "influence", "Influence", 0.0, 1.0, 0.65, Linear, S::Smoothed, 20.0),
            (106, "width", "Stereo Width", 0.0, 1.0, 0.35, Linear, S::Smoothed, 20.0),
            (107, "attack_ms", "Attack", 2.0, 10_000.0, 20.0, Log, S::StageEntry, 0.0),
            (108, "decay_ms", "Decay", 2.0, 10_000.0, 250.0, Log, S::StageEntry, 0.0),
            (109, "sustain", "Sustain", 0.0, 1.0, 0.75, Linear, S::Smoothed, 10.0),
            (110, "release_ms", "Release", 2.0, 20_000.0, 800.0, Log, S::StageEntry, 0.0),
            (111, "velocity", "Velocity", 0.0, 1.0, 0.8, Linear, S::Smoothed, 10.0),
            (112, "output_db", "Output", -60.0, 6.0, -6.0, Linear, S::Smoothed, 20.0),
            (113, "seed", "Seed", 0.0, 65_535.0, 2026.0, Stepped, S::NoteOn, 0.0),
        ];
        assert_eq!(DESCRIPTORS.len(), expected.len());
        for (i, (d, e)) in DESCRIPTORS.iter().zip(expected.iter()).enumerate() {
            assert_eq!(d.id.index(), i, "descriptor order is ID order");
            assert_eq!(d.id, ParamId::ALL[i]);
            assert_eq!((d.id.id(), d.key, d.label, d.min, d.max, d.default, d.mapping, d.scope, d.smooth_ms), *e, "parameter {i}");
            assert!(d.automatable && !d.tooltip.is_empty());
            assert_eq!(ParamId::from_id(d.id.id()), Some(d.id));
            assert_eq!(ParamId::from_key(d.key), Some(d.id));
            assert!(d.is_valid_plain(d.default), "{}", d.key);
        }
        assert_eq!(ParamId::from_id(99), None);
        assert_eq!(ParamId::from_id(114), None);
        assert_eq!(ParamId::from_id(0), None);
        assert_eq!(ParamId::from_key("Model"), None, "keys are case-sensitive");
        for a in 0..PARAM_COUNT {
            for b in a + 1..PARAM_COUNT {
                assert_ne!(DESCRIPTORS[a].key, DESCRIPTORS[b].key);
                assert_ne!(DESCRIPTORS[a].label, DESCRIPTORS[b].label);
            }
        }
        // The default patch is the canonical Rössler system, Tuned.
        let v = ParamValues::default();
        assert_eq!((v.model(), v.mode(), v.seed()), (Model::Rossler, Mode::Tuned, 2026));
        assert!((Model::Rossler.coefficient(v.get(P::Dynamics)) - 5.7).abs() < 1e-14);
    }

    #[test]
    fn mapping_is_monotonic_exact_at_the_ends_and_round_trips() {
        for d in DESCRIPTORS.iter() {
            assert_eq!(d.to_plain(0.0), d.min);
            assert_eq!(d.to_plain(1.0), d.max);
            assert_eq!(d.to_normalized(d.min), 0.0);
            assert_eq!(d.to_normalized(d.max), 1.0);
            let mut last = d.min;
            for k in 1..=1000 {
                let n = k as f64 / 1000.0;
                let v = d.to_plain(n);
                assert!(v >= d.min && v <= d.max);
                if d.is_stepped() {
                    assert!(v >= last && v.fract() == 0.0, "{} at {n}", d.key);
                    assert_eq!(d.to_plain(d.to_normalized(v)), v, "{} {v}", d.key);
                } else {
                    assert!(v > last || k == 1000 && v == d.max, "{} not increasing at {n}", d.key);
                    let back = d.to_normalized(v);
                    assert!((back - n).abs() < 1e-12, "{} {n} -> {v} -> {back}", d.key);
                }
                last = v;
            }
            let dn = d.default_normalized();
            assert!((d.to_plain(dn) - d.default).abs() <= 1e-12 * d.default.abs().max(1.0), "{}", d.key);
        }
        // The log mapping is geometric: the midpoint is the geometric mean.
        assert!((P::Rate.desc().to_plain(0.5) - (0.125f64 * 4.0).sqrt()).abs() < 1e-12);
        assert!((P::Rate.desc().to_normalized(1.0) - 0.6).abs() < 1e-12, "Rate 1x sits at 3/5 of the travel");
        // Stepped: every model, mode and seed has an exact normalized value.
        assert_eq!(P::Model.desc().to_plain(0.5), 1.0);
        assert_eq!(P::Model.desc().to_plain(0.24), 0.0);
        assert_eq!(P::Model.desc().to_plain(0.26), 1.0);
        assert_eq!(P::Model.desc().to_plain(0.76), 2.0);
        assert_eq!(P::Mode.desc().to_plain(0.49), 0.0);
        assert_eq!(P::Mode.desc().to_plain(0.51), 1.0);
        for seed in [0.0, 1.0, 2026.0, 32_768.0, 65_534.0, 65_535.0] {
            assert_eq!(P::Seed.desc().to_plain(P::Seed.desc().to_normalized(seed)), seed);
        }
        assert_eq!((P::Model.desc().step_count(), P::Mode.desc().step_count(), P::Seed.desc().step_count()), (2, 1, 65_535));
        assert_eq!(P::Rate.desc().step_count(), 0);
    }

    #[test]
    fn automation_clamps_finite_values_rounds_steps_and_ignores_non_finite_ones() {
        for d in DESCRIPTORS.iter() {
            assert_eq!(d.sanitize_plain(f64::NAN), None);
            assert_eq!(d.sanitize_plain(f64::INFINITY), None);
            assert_eq!(d.sanitize_plain(f64::NEG_INFINITY), None);
            assert_eq!(d.sanitize_plain(d.max + 1e9), Some(d.max));
            assert_eq!(d.sanitize_plain(d.min - 1e9), Some(d.min));
            assert_eq!(d.sanitize_plain(d.default), Some(d.default));
            assert_eq!(d.sanitize_normalized(f64::NAN), None);
            assert_eq!(d.sanitize_normalized(7.0), Some(d.max));
            assert_eq!(d.sanitize_normalized(-7.0), Some(d.min));
            // State validation never clamps.
            assert!(d.is_valid_plain(d.min) && d.is_valid_plain(d.max) && d.is_valid_plain(d.default));
            assert!(!d.is_valid_plain(d.max + 1e-9) && !d.is_valid_plain(d.min - 1e-9) && !d.is_valid_plain(f64::NAN));
        }
        assert_eq!(P::Model.desc().sanitize_plain(1.4), Some(1.0));
        assert_eq!(P::Model.desc().sanitize_plain(1.5), Some(2.0));
        assert_eq!(P::Seed.desc().sanitize_plain(2026.49), Some(2026.0));
        assert!(!P::Model.desc().is_valid_plain(1.5), "a state document may not hold half a model");
        assert!(!P::Seed.desc().is_valid_plain(0.5));
        let mut v = ParamValues::default();
        v.set(P::Rate, f64::NAN);
        assert_eq!(v.get(P::Rate), 1.0);
        v.set(P::Rate, 99.0);
        assert_eq!(v.get(P::Rate), 4.0);
        assert!(v.is_valid());
        v.0[P::Rate.index()] = 4.5;
        assert!(!v.is_valid());
    }

    #[test]
    fn text_formats_with_units_and_parses_back() {
        assert_eq!(P::Model.desc().format_plain(0.0), "Lorenz");
        assert_eq!(P::Model.desc().format_plain(1.0), "Rössler");
        assert_eq!(P::Model.desc().format_plain(2.0), "Thomas");
        assert_eq!(P::Mode.desc().format_plain(0.0), "Orbit");
        assert_eq!(P::Mode.desc().format_plain(1.0), "Tuned");
        assert_eq!(P::Dynamics.desc().format_plain(DYNAMICS_DEFAULT), "0.914");
        assert_eq!(P::Rate.desc().format_plain(1.0), "1.00x");
        assert_eq!(P::Attack.desc().format_plain(20.0), "20.0 ms");
        assert_eq!(P::Release.desc().format_plain(2500.0), "2.50 s");
        assert_eq!(P::OutputDb.desc().format_plain(-6.0), "-6.0 dB");
        assert_eq!(P::Seed.desc().format_plain(2026.0), "2026");
        assert_eq!(P::Dynamics.desc().format_plain(f64::NAN), "0.914");
        assert_eq!(P::Model.desc().parse_plain("rössler"), Some(1.0));
        assert_eq!(P::Model.desc().parse_plain("Rossler"), Some(1.0));
        assert_eq!(P::Model.desc().parse_plain(" THOMAS "), Some(2.0));
        assert_eq!(P::Model.desc().parse_plain("2"), Some(2.0));
        assert_eq!(P::Model.desc().parse_plain("Henon"), None);
        assert_eq!(P::Mode.desc().parse_plain("orbit"), Some(0.0));
        assert_eq!(P::Attack.desc().parse_plain("20 ms"), Some(20.0));
        assert_eq!(P::Attack.desc().parse_plain("1.5s"), Some(1500.0));
        assert_eq!(P::Attack.desc().parse_plain("250"), Some(250.0));
        assert_eq!(P::Attack.desc().parse_plain("90 s"), Some(10_000.0), "clamped");
        assert_eq!(P::OutputDb.desc().parse_plain(" -6 dB "), Some(-6.0));
        assert_eq!(P::Rate.desc().parse_plain("2x"), Some(2.0));
        assert_eq!(P::Seed.desc().parse_plain("77.6"), Some(78.0));
        for bad in ["", "abc", "1.5 dB", "nan", "inf", "--3", "1e", "3 ms"] {
            assert_eq!(P::Dynamics.desc().parse_plain(bad), None, "{bad:?}");
        }
        // Every parameter's own text parses back to (nearly) the same value.
        for d in DESCRIPTORS.iter() {
            for k in 0..=20 {
                let v = d.to_plain(k as f64 / 20.0);
                let back = d.parse_plain(&d.format_plain(v)).unwrap_or_else(|| panic!("{} {}", d.key, d.format_plain(v)));
                let step = 0.5 * 10f64.powi(-(d.decimals as i32)) + 1e-12;
                let tolerance = if d.unit == Unit::Milliseconds && v >= 1000.0 { 5.0 + 1e-9 } else { step };
                assert!((back - v).abs() <= tolerance, "{} {v} -> {:?} -> {back}", d.key, d.format_plain(v));
            }
        }
    }
}
