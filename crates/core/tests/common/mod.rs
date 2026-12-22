//! Shared helpers and the **oracle**: an independent reference model written
//! from the equations of the TDD, not from the engine's code.
//!
//! Nothing in the oracle calls `at_core::dynamics`, `integrator`,
//! `projection`, `oscillator`, `resample` or `envelope`. It is plain,
//! slow, allocating `f64` code: the vector fields, a different fourth-order
//! Runge–Kutta tableau (Kutta's 3/8 rule) with Richardson extrapolation as
//! the high-accuracy solver, and a literal single-voice signal path.
#![allow(dead_code)]

use at_core::analysis::{render_into, RenderLog, Stereo, Timeline};
use at_core::dynamics::{Mode, Model};
use at_core::engine::{Engine, PrepareSpec};
use at_core::params::{ParamId as P, ParamValues};
use std::f64::consts::PI;

pub type V3 = [f64; 3];

/// The rates the acceptance tests run at.
pub const RATES: [f64; 7] = [32_000.0, 44_100.0, 48_000.0, 88_200.0, 96_000.0, 176_400.0, 192_000.0];
/// Block partitions for the invariance tests (TDD AT-05), cycled.
pub const PARTITIONS: [&[usize]; 8] = [&[1], &[7], &[64], &[127], &[256], &[511], &[1024], &[1, 5, 64, 3, 480, 2, 31, 1000]];

pub fn engine(fs: f64, values: &ParamValues) -> Engine {
    Engine::new(PrepareSpec { sample_rate: fs, max_block: 1024 }, values).expect("a supported rate")
}

/// The default patch with the given model and mode and that model's canonical Dynamics.
pub fn patch(model: Model, mode: Mode) -> ParamValues {
    ParamValues::default().with(P::Model, model.index() as f64).with(P::Mode, mode.index() as f64).with(P::Dynamics, model.canonical_u())
}

/// Renders `frames` of `timeline` with a fresh engine in blocks of 512.
pub fn render(fs: f64, values: &ParamValues, timeline: &mut Timeline, frames: usize) -> (Stereo, RenderLog) {
    let mut e = engine(fs, values);
    render_into(&mut e, timeline, frames, &[512])
}

/// One MIDI note held from frame 0 for `frames` (never released).
pub fn held(key: u8, velocity: f32) -> Timeline {
    let mut t = Timeline::new();
    t.at(0, at_core::midi::EventKind::NoteOn { origin: at_core::midi::Origin::Midi, channel: 0, key, note_id: -1, velocity });
    t
}

pub fn norm(v: &V3) -> f64 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

/// The AT-01 error measure: `|a − reference| / max(1, |reference|)`.
pub fn normalized_error(a: &V3, reference: &V3) -> f64 {
    norm(&[a[0] - reference[0], a[1] - reference[1], a[2] - reference[2]]) / norm(reference).max(1.0)
}

// ---------------------------------------------------------------- the fields

/// Model index as the TDD numbers them: 0 Lorenz, 1 Rössler, 2 Thomas.
pub fn field(model: usize, s: &V3, c: f64) -> V3 {
    let (x, y, z) = (s[0], s[1], s[2]);
    match model {
        // x' = σ(y − x); y' = x(ρ − z) − y; z' = xy − βz, σ = 10, β = 8/3.
        0 => [10.0 * (y - x), x * (c - z) - y, x * y - (8.0 / 3.0) * z],
        // x' = −y − z; y' = x + ay; z' = b + z(x − c), a = b = 0.2.
        1 => [-y - z, x + 0.2 * y, 0.2 + z * (x - c)],
        // x' = sin y − bx; y' = sin z − by; z' = sin x − bz.
        2 => [y.sin() - c * x, z.sin() - c * y, x.sin() - c * z],
        _ => panic!("no such model"),
    }
}

/// The coefficient for Dynamics `u`: ρ = 20 + 20u, c = 2.5 + 3.5u, b = 0.30 − 0.12u.
pub fn coefficient(model: usize, u: f64) -> f64 {
    match model {
        0 => 20.0 + 20.0 * u,
        1 => 2.5 + 3.5 * u,
        2 => 0.30 - 0.12 * u,
        _ => panic!("no such model"),
    }
}

pub const CANONICAL: [f64; 3] = [28.0, 5.7, 0.208186];
pub const P_SCALE: [f64; 3] = [0.8, 6.0, 10.0];
pub const H_MAX: [f64; 3] = [0.01, 0.025, 0.04];
pub const STARTS: [V3; 3] = [[1.0, 1.0, 1.0], [1.0, 0.0, 0.0], [1.0, 0.0, 0.0]];

fn axpy(s: &V3, a: f64, k: &V3) -> V3 {
    [s[0] + a * k[0], s[1] + a * k[1], s[2] + a * k[2]]
}

/// The classical RK4 step, written out from TDD §3.1.
pub fn rk4_classic(model: usize, s: &V3, c: f64, h: f64) -> V3 {
    let k1 = field(model, s, c);
    let k2 = field(model, &axpy(s, h / 2.0, &k1), c);
    let k3 = field(model, &axpy(s, h / 2.0, &k2), c);
    let k4 = field(model, &axpy(s, h, &k3), c);
    std::array::from_fn(|i| s[i] + h * (k1[i] + 2.0 * k2[i] + 2.0 * k3[i] + k4[i]) / 6.0)
}

/// Kutta's 3/8 rule: a fourth-order method with a different tableau.
fn rk4_38(model: usize, s: &V3, c: f64, h: f64) -> V3 {
    let k1 = field(model, s, c);
    let k2 = field(model, &axpy(s, h / 3.0, &k1), c);
    let s3: V3 = std::array::from_fn(|i| s[i] + h * (-k1[i] / 3.0 + k2[i]));
    let k3 = field(model, &s3, c);
    let s4: V3 = std::array::from_fn(|i| s[i] + h * (k1[i] - k2[i] + k3[i]));
    let k4 = field(model, &s4, c);
    std::array::from_fn(|i| s[i] + h * (k1[i] + 3.0 * k2[i] + 3.0 * k3[i] + k4[i]) / 8.0)
}

fn run_38(model: usize, s: &V3, c: f64, duration: f64, steps: usize) -> V3 {
    let h = duration / steps as f64;
    let mut s = *s;
    for _ in 0..steps {
        s = rk4_38(model, &s, c, h);
    }
    s
}

/// The high-accuracy reference flow: the 3/8 rule at about `1e-4` per step,
/// Richardson-extrapolated with the half step (fifth order, error far below
/// 1e-10 over a few model-time units).
pub fn reference_flow(model: usize, s: &V3, c: f64, duration: f64) -> V3 {
    let steps = ((duration / 1.0e-4).ceil() as usize).max(1);
    let coarse = run_38(model, s, c, duration, steps);
    let fine = run_38(model, s, c, duration, 2 * steps);
    std::array::from_fn(|i| fine[i] + (fine[i] - coarse[i]) / 15.0)
}

// ------------------------------------------------------- the signal oracle

/// `g(t) = t / (1 + |t|)`.
pub fn g(t: f64) -> f64 {
    t / (1.0 + t.abs())
}

/// The three bounded coordinates of TDD §4.1.
pub fn coordinates(model: usize, s: &V3) -> V3 {
    match model {
        0 => [g(s[0] / 20.0), g(s[1] / 25.0), g((s[2] - 25.0) / 20.0)],
        1 => [g(s[0] / 10.0), g(s[1] / 10.0), g((s[2] - 4.0) / 20.0)],
        2 => [g(s[0] / 4.0), g(s[1] / 4.0), g(s[2] / 4.0)],
        _ => panic!("no such model"),
    }
}

/// `Q(p)`: q = 3p, i = floor(q) mod 3, t = fract(q), (1 − t)·C[i] + t·C[(i+1) mod 3].
pub fn q_of(c: &V3, p: f64) -> f64 {
    let q = 3.0 * p;
    let i = (q.floor() as usize) % 3;
    let t = q - q.floor();
    (1.0 - t) * c[i] + t * c[(i + 1) % 3]
}

/// Left and right projections for Projection `p` and Width `w`.
pub fn stereo_q(c: &V3, p: f64, w: f64) -> (f64, f64) {
    let q0 = q_of(c, p);
    let q1 = q_of(c, (p + 1.0 / 3.0).fract());
    let q2 = q_of(c, (p + 2.0 / 3.0).fract());
    ((1.0 - w) * q0 + w * q1, (1.0 - w) * q0 + w * q2)
}

/// Raised-cosine mask: 1 through 0.40 of the host rate, 0 from 0.48.
pub fn mask(ratio: f64) -> f64 {
    if ratio <= 0.40 {
        1.0
    } else if ratio >= 0.48 {
        0.0
    } else {
        0.5 * (1.0 + (PI * (ratio - 0.40) / 0.08).cos())
    }
}

fn bessel_i0(x: f64) -> f64 {
    // Direct series: sum of ((x/2)^k / k!)^2.
    let mut sum = 0.0;
    let mut term = 1.0f64;
    for k in 0..80 {
        if k > 0 {
            term *= x / 2.0 / k as f64;
        }
        sum += term * term;
    }
    sum
}

/// The 65-tap half-band Kaiser (β = 8) low-pass of TDD §4.4, from the
/// textbook formulas.
pub fn fir_taps() -> Vec<f64> {
    let n = 65usize;
    let mut h: Vec<f64> = (0..n)
        .map(|k| {
            let m = k as f64 - 32.0;
            let sinc = if m == 0.0 { 1.0 } else { (PI * 0.5 * m).sin() / (PI * 0.5 * m) };
            let window = bessel_i0(8.0 * (1.0 - (m / 32.0) * (m / 32.0)).max(0.0).sqrt()) / bessel_i0(8.0);
            0.5 * sinc * window
        })
        .collect();
    let sum: f64 = h.iter().sum();
    h.iter_mut().for_each(|v| *v /= sum);
    h
}

/// One held note through a literal transcription of TDD §3 and §4: no
/// events, no smoothing (every control is constant), one voice, key down at
/// frame 0 and never released. Returns the stereo output for `frames` host
/// frames in `f64`, after the decimator, the output gain and the ceiling.
///
/// `start` is the warm state the note starts on (taken from the engine,
/// whose tables are verified separately in `at01_dynamics`).
pub fn oracle_note(fs: f64, v: &ParamValues, key: u8, velocity: f64, start: V3, frames: usize) -> (Vec<f64>, Vec<f64>) {
    let fi = 2.0 * fs;
    let model = v.get(P::Model) as usize;
    let tuned = v.get(P::Mode) == 1.0;
    let (u, rate, p, d, w) = (v.get(P::Dynamics), v.get(P::Rate), v.get(P::Projection), v.get(P::Influence), v.get(P::Width));
    let c = coefficient(model, u);
    let f = 440.0 * 2f64.powf((key as f64 - 69.0) / 12.0);
    let speed = P_SCALE[model] * f * rate / if tuned { 16.0 } else { 1.0 };
    let requested = speed / fi;
    let cap = 4.0 * H_MAX[model];
    let advance = requested.min(cap);
    let steps = ((advance / H_MAX[model]).ceil() as usize).clamp(1, 4);
    let h = advance / steps as f64;
    let attack = ((v.get(P::Attack) * fi / 1000.0).round() as usize).max(1);
    let decay = ((v.get(P::Decay) * fi / 1000.0).round() as usize).max(1);
    let sustain = v.get(P::Sustain);
    let level = ((1.0 - v.get(P::Velocity)) + v.get(P::Velocity) * velocity) * 0.25;
    let gain = 10f64.powf(v.get(P::OutputDb) / 20.0);
    let r = (-2.0 * PI * 10.0 / fi).exp();
    let taps = fir_taps();
    let mut s = start;
    let mut phase = 0.0f64;
    let (mut x1, mut y1) = ([0.0f64; 2], [0.0f64; 2]);
    let mut primed = false;
    let mut internal: Vec<[f64; 2]> = Vec::with_capacity(2 * frames);
    for n in 0..2 * frames {
        for _ in 0..steps {
            s = rk4_classic(model, &s, c, h);
        }
        let (ql, qr) = stereo_q(&coordinates(model, &s), p, w);
        let raw = if tuned {
            let (m1, m2) = (mask(f / fs), mask(2.0 * f / fs));
            let one = |q: f64| {
                let carrier = (2.0 * PI * phase).sin();
                let mutated = 0.75 * (2.0 * PI * phase + 1.5 * q).sin() * m1 + 0.25 * q * (4.0 * PI * phase).sin() * m2;
                (1.0 - d) * carrier * m1 + d * mutated
            };
            let out = [one(ql), one(qr)];
            phase = (phase + f / fi).fract();
            out
        } else {
            [ql, qr]
        };
        if !primed {
            x1 = raw;
            primed = true;
        }
        let env = if n < attack {
            n as f64 / attack as f64
        } else if n < attack + decay {
            1.0 + (sustain - 1.0) * ((n - attack) as f64 / decay as f64)
        } else {
            sustain
        };
        let mut out = [0.0; 2];
        for ch in 0..2 {
            let y = raw[ch] - x1[ch] + r * y1[ch];
            x1[ch] = raw[ch];
            y1[ch] = y;
            out[ch] = y * env * level * gain;
        }
        internal.push(out);
    }
    let ceiling = |a: f64| {
        if a.abs() <= 0.85 {
            a
        } else {
            a.signum() * (0.85 + 0.14 * (1.0 - (-(a.abs() - 0.85) / 0.14).exp())).min(0.99)
        }
    };
    let (mut l, mut rr) = (Vec::with_capacity(frames), Vec::with_capacity(frames));
    for n in 0..frames {
        let mut acc = [0.0; 2];
        for (k, tap) in taps.iter().enumerate() {
            if 2 * n >= k {
                acc[0] += tap * internal[2 * n - k][0];
                acc[1] += tap * internal[2 * n - k][1];
            }
        }
        l.push(ceiling(acc[0]));
        rr.push(ceiling(acc[1]));
    }
    (l, rr)
}

/// Largest absolute difference between a render and the oracle.
pub fn oracle_error(got: &Stereo, want: &(Vec<f64>, Vec<f64>)) -> f64 {
    let mut worst = 0.0f64;
    for i in 0..got.len().min(want.0.len()) {
        worst = worst.max((got.l[i] as f64 - want.0[i]).abs()).max((got.r[i] as f64 - want.1[i]).abs());
    }
    worst
}

/// Dominant frequency of `signal` near `guess` hertz, refined to well below
/// one FFT bin: the peak of the Blackman–Harris spectrum, then a golden
/// section search on the single-frequency projection.
pub fn refine_frequency(signal: &[f64], fs: f64, guess: f64) -> f64 {
    let amp = |f: f64| -> f64 {
        let (mut re, mut im) = (0.0, 0.0);
        let n = signal.len();
        for (i, x) in signal.iter().enumerate() {
            let w = 0.5 - 0.5 * (2.0 * PI * i as f64 / (n - 1) as f64).cos();
            let a = 2.0 * PI * f * i as f64 / fs;
            re += w * x * a.cos();
            im += w * x * a.sin();
        }
        re.hypot(im)
    };
    let width = 2.0 * fs / signal.len() as f64;
    let (mut lo, mut hi) = (guess - width, guess + width);
    let phi = 0.5 * (5f64.sqrt() - 1.0);
    for _ in 0..60 {
        let (a, b) = (hi - phi * (hi - lo), lo + phi * (hi - lo));
        if amp(a) > amp(b) {
            hi = b;
        } else {
            lo = a;
        }
    }
    0.5 * (lo + hi)
}

/// Cents between two frequencies.
pub fn cents(f: f64, reference: f64) -> f64 {
    1200.0 * (f / reference).log2()
}
