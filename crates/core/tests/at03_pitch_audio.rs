//! AT-03 — pitch, latency, tapers, rate cap and aliasing, measured on the
//! production engine.

mod common;

use at_core::analysis::{blackman_harris, features, render_into, spectrum, tone, Stereo, Timeline};
use at_core::dynamics::{Mode, Model};
use at_core::engine::CEILING;
use at_core::midi::EventKind;
use at_core::params::{ParamId as P, ParamValues};
use at_core::seed::warm_index;
use common::{cents, engine, held, patch, refine_frequency, render, RATES};
use std::f64::consts::{PI, TAU};

fn hz(key: f64) -> f64 {
    440.0 * 2f64.powf((key - 69.0) / 12.0)
}

/// A Tuned patch that is the carrier alone at full level.
fn carrier() -> ParamValues {
    patch(Model::Rossler, Mode::Tuned)
        .with(P::Influence, 0.0)
        .with(P::Attack, 2.0)
        .with(P::Decay, 2.0)
        .with(P::Sustain, 1.0)
        .with(P::Width, 0.0)
}

fn mid(a: &Stereo, from: usize, to: usize) -> Vec<f64> {
    a.l[from..to].iter().map(|x| *x as f64).collect()
}

#[test]
fn tuned_reference_pitch_is_within_two_cents_at_every_rate() {
    println!("Tuned, Influence 0: measured pitch error in cents (limit 2)");
    let mut worst = 0.0f64;
    for fs in RATES {
        let mut row = format!("{:>7} Hz:", fs as u32);
        for key in [45u8, 57, 69, 81] {
            let frames = (fs * 0.9) as usize;
            let a = render(fs, &carrier(), &mut held(key, 1.0), frames).0;
            // After the attack and the blocker's onset: the last half second.
            let x = mid(&a, frames - (fs * 0.5) as usize, frames);
            let f = refine_frequency(&x, fs, hz(key as f64));
            let c = cents(f, hz(key as f64));
            worst = worst.max(c.abs());
            row.push_str(&format!("  key {key}: {c:+.4}"));
            assert!(c.abs() < 2.0, "{fs} Hz key {key}: {f} Hz is {c} cents off");
        }
        println!("{row}");
    }
    // The carrier is an exact phase accumulator: the error is measurement noise, far inside the limit.
    assert!(worst < 0.05, "worst error {worst} cents");
}

#[test]
fn semitones_octaves_and_bend_endpoints_track() {
    let fs = 48_000.0;
    let measure = |timeline: &mut Timeline, want: f64| -> f64 {
        let a = render(fs, &carrier(), timeline, 96_000).0;
        cents(refine_frequency(&mid(&a, 60_000, 96_000), fs, want), want)
    };
    // Every semitone of two octaves, and octaves across the keyboard.
    for key in (48u8..=72).chain([21, 33, 96, 108]) {
        let c = measure(&mut held(key, 1.0), hz(key as f64));
        assert!(c.abs() < 0.05, "key {key}: {c} cents");
    }
    // Pitch bend: the wheel's ends are ±2 semitones, within 3 cents once the 5 ms glide has settled.
    println!("pitch bend endpoints on A3 and A5, cents off ±2 semitones (limit 3)");
    for key in [57u8, 81] {
        for (value, semis) in [(1.0f32, 2.0), (-1.0, -2.0), (0.5, 1.0), (-0.25, -0.5), (0.0, 0.0)] {
            let mut t = held(key, 1.0);
            t.at(2400, EventKind::PitchBend { channel: 0, value });
            let c = measure(&mut t, hz(key as f64 + semis));
            println!("  key {key} bend {value:+}: {c:+.5}");
            assert!(c.abs() < 3.0 && c.abs() < 0.05, "key {key} bend {value}: {c} cents");
        }
    }
    // Bend is per channel: a note on another channel does not move.
    let mut t = Timeline::new();
    t.at(0, EventKind::NoteOn { origin: at_core::midi::Origin::Midi, channel: 3, key: 69, note_id: -1, velocity: 1.0 });
    t.at(10, EventKind::PitchBend { channel: 0, value: 1.0 });
    assert!(measure(&mut t, 440.0).abs() < 0.05);
    // The bend glides (5 ms time constant, in semitones): half a time constant after the event the
    // frequency is strictly between the two, about 39 % of the way.
    let mut e = engine(fs, &carrier());
    let mut t = held(69, 1.0);
    t.at(4800, EventKind::PitchBend { channel: 0, value: 1.0 });
    let (_, log) = render_into(&mut e, &mut t, 4800 + 120, &[4920]);
    let (from, to): (f64, f64) = (440.0, hz(71.0));
    let reached = (log.last.hz as f64).log2() - from.log2();
    let share = reached / (to.log2() - from.log2());
    assert!((share - (1.0 - (-0.5f64).exp())).abs() < 0.02, "2.5 ms after the bend the pitch is {share:.3} of the way");
    // Output glides too (20 ms, in linear amplitude): 10 ms after a step from −6 dB to 0 dB the level
    // is about 39 % of the way from 1× to 2×, not there yet.
    let mut t = held(69, 1.0);
    t.param(24_000, P::OutputDb, 0.0);
    let a = render(fs, &carrier(), &mut t, 48_000).0;
    let peak = |from: usize, to: usize| a.l[from..to].iter().fold(0.0f32, |m, x| m.max(x.abs()));
    let ratio = peak(24_000 + 480 - 55, 24_000 + 480 + 55) / peak(23_000, 24_000);
    assert!((1.2..1.6).contains(&ratio), "10 ms into the Output glide the level is {ratio}× (2× at the end)");
    assert!((peak(40_000, 48_000) / peak(23_000, 24_000) - 1.9953).abs() < 0.01);
    // The bend glides (5 ms in semitones) rather than jumping: no click-sized step at the event.
    let mut t = held(69, 1.0);
    t.at(24_000, EventKind::PitchBend { channel: 0, value: 1.0 });
    let a = render(fs, &carrier(), &mut t, 48_000).0;
    let step = (23_900..24_400).map(|i| (a.l[i + 1] - a.l[i]).abs()).fold(0.0f32, f32::max);
    let usual = (20_000..23_000).map(|i| (a.l[i + 1] - a.l[i]).abs()).fold(0.0f32, f32::max);
    assert!(step < 1.3 * usual, "sample-to-sample step {step} at the bend against {usual} before it");
}

#[test]
fn the_carrier_phase_is_steady_and_the_output_is_sixteen_frames_late() {
    let fs = 48_000.0;
    let fi = 2.0 * fs;
    let v = carrier();
    let a = render(fs, &v, &mut held(69, 1.0), 72_000).0;
    // Internal sample k carries sin(2π·440·k/f_i) through the 10 Hz blocker and then the decimator,
    // whose group delay is 32 internal samples: frame n is the carrier at time (n − 16)/fs, plus the
    // blocker's phase lead at 440 Hz, H(z) = (1 − z⁻¹)/(1 − R·z⁻¹) at the internal rate.
    let r = (-TAU * 10.0 / fi).exp();
    let w = TAU * 440.0 / fi;
    let (num_re, num_im) = (1.0 - w.cos(), w.sin());
    let (den_re, den_im) = (1.0 - r * w.cos(), r * w.sin());
    let lead = num_im.atan2(num_re) - den_im.atan2(den_re);
    let gain = num_re.hypot(num_im) / den_re.hypot(den_im);
    let from = 24_000;
    let (amp, phase) = tone(&mid(&a, from, 72_000), fs, 440.0);
    let want = (TAU * 440.0 * (from as f64 - 16.0) / fs + lead).rem_euclid(TAU);
    let off = (phase.rem_euclid(TAU) - want + PI).rem_euclid(TAU) - PI;
    let frames_off = off / (TAU * 440.0 / fs);
    println!("carrier phase against a 16-frame delay: {off:+.2e} rad = {frames_off:+.5} frames; amplitude {amp:.6}");
    assert!(frames_off.abs() < 1e-3, "the output is {frames_off} frames away from a 16-frame delay");
    let level = 0.25 * 10f64.powf(-6.0 / 20.0) * gain;
    assert!((amp - level).abs() < 1e-6, "amplitude {amp} vs {level}");
    assert_eq!(at_core::LATENCY_FRAMES, 16);

    // Nothing that is automated resets the phase: with Influence 0 the output does not care about
    // Rate, Dynamics, Projection, Width or Seed at all, however densely they move.
    let mut t = held(69, 1.0);
    let mut rng = at_core::analysis::Rng(9);
    for k in 0..2000u64 {
        let id = [P::Rate, P::Dynamics, P::Projection, P::Width, P::Seed, P::Model, P::Mode][(k % 7) as usize];
        t.param(100 + k * 33, id, id.desc().to_plain(rng.unit()));
    }
    let b = render(fs, &v, &mut t, 72_000).0;
    assert!(a.bit_equal(&b), "automation of the flow changed the pure carrier");
    // Influence in and out again: half a second after it is back at 0 the carrier is where it always was.
    let mut t = held(69, 1.0);
    t.param(12_000, P::Influence, 1.0);
    t.param(24_000, P::Influence, 0.0);
    let c = render(fs, &v, &mut t, 72_000).0;
    assert!((12_100..24_000).any(|i| (c.l[i] - a.l[i]).abs() > 1e-3), "Influence was audible while it was up");
    let late = (60_000..72_000).map(|i| (c.l[i] - a.l[i]).abs()).fold(0.0f32, f32::max);
    assert!(late < 1e-6, "the carrier came back {late} away from its phase");
}

#[test]
fn a_note_starts_at_its_frame_and_the_latency_does_not_depend_on_anything() {
    // The first non-zero output frame of a note at offset N is N + 1 (the decimator's first
    // non-zero tap) at every rate, mode and model; the bulk arrives 16 frames later.
    for fs in [44_100.0, 48_000.0, 96_000.0] {
        for model in Model::ALL {
            for mode in Mode::ALL {
                let v = patch(model, mode).with(P::Attack, 2.0);
                let mut t = Timeline::new();
                t.note(1000, 4000, 0, 60, 1.0);
                let a = render(fs, &v, &mut t, 6000).0;
                let first = a.l.iter().zip(a.r.iter()).position(|(l, r)| *l != 0.0 || *r != 0.0).unwrap();
                assert!((1001..=1003).contains(&first), "{fs} {model:?} {mode:?}: first non-zero frame {first}");
                assert!((0..1000).all(|i| a.l[i] == 0.0 && a.r[i] == 0.0));
            }
        }
    }
}

#[test]
fn harmonics_are_tapered_towards_the_host_nyquist() {
    let fs = 32_000.0;
    let level = |a: &Stereo, f: f64| tone(&mid(a, 16_000, 32_000), fs, f).0;
    // Key 127 is 12 543.85 Hz: 0.392 of 32 kHz, untouched. Bent up two semitones it is 14 080 Hz,
    // 0.44: the middle of the taper, where the mask is exactly one half.
    let plain = render(fs, &carrier(), &mut held(127, 1.0), 32_000).0;
    let mut t = held(127, 1.0);
    t.at(0, EventKind::PitchBend { channel: 0, value: 1.0 });
    let bent = render(fs, &carrier(), &mut t, 32_000).0;
    let (a0, a1) = (level(&plain, hz(127.0)), level(&bent, hz(129.0)));
    println!("fundamental at 0.392·fs: {a0:.5}; at 0.440·fs: {a1:.5}; ratio {:.4} (mask 0.5)", a1 / a0);
    assert!((a0 - 0.25 * 10f64.powf(-6.0 / 20.0)).abs() < 2e-3 * a0);
    // The decimator itself is no longer flat at 0.44·fs (0.22 of the internal rate, the start of its
    // transition band): its response there, from the oracle's own design of the filter, is part of
    // the expected ratio.
    let taps = common::fir_taps();
    let response = |f: f64| -> f64 {
        let (re, im) = taps
            .iter()
            .enumerate()
            .fold((0.0, 0.0), |(re, im), (k, h)| (re + h * (TAU * f * k as f64).cos(), im - h * (TAU * f * k as f64).sin()));
        re.hypot(im)
    };
    let droop = response(hz(129.0) / (2.0 * fs)) / response(hz(127.0) / (2.0 * fs));
    println!("decimator response at 0.440·fs relative to 0.392·fs: {:.3} dB", 20.0 * droop.log10());
    assert!((a1 / a0 - 0.5 * droop).abs() < 1e-3, "{} vs {}", a1 / a0, 0.5 * droop);
    assert!(droop > 0.97 && droop < 1.0);
    // The second harmonic: present low down, gone once 2f reaches 0.48·fs, and it does not come back
    // as an alias. Its amplitude is 0.25·q with q the moving projection, so it is a band around 2f
    // (sidebands at the flow's rate), not a line: measure the band's amplitude, ±6 % around a centre.
    let v = carrier().with(P::Influence, 1.0);
    let band = |a: &Stereo, centre: f64| -> f64 {
        let n = 16_384;
        let s = spectrum(&mid(a, 15_000, 15_000 + n), &blackman_harris(n));
        let (lo, hi) = ((0.94 * centre * n as f64 / fs) as usize, (1.06 * centre * n as f64 / fs).ceil() as usize);
        s[lo..=hi.min(n / 2)].iter().map(|x| x * x).sum::<f64>().sqrt()
    };
    let second = |key: u8| -> (f64, f64) {
        let a = render(fs, &v, &mut held(key, 1.0), 32_000).0;
        let f2 = 2.0 * hz(key as f64);
        let folded = if f2 > fs / 2.0 { fs - f2 } else { f2 };
        (band(&a, hz(key as f64)), band(&a, folded))
    };
    let (f_low, h_low) = second(69);
    println!("A4 at 32 kHz: second-harmonic band {:.1} dB below the fundamental's", 20.0 * (f_low / h_low).log10());
    assert!(h_low > 0.02 * f_low, "A4 has a second harmonic: {h_low} against {f_low}");
    // Key 114 is 5919.9 Hz: 2f/fs = 0.37, full. Key 118 is 7458.6 Hz: 0.466, most of the way down
    // the taper. Key 119 is 7902 Hz: 0.494, gone, and nothing appears where it would fold to.
    let (f114, h114) = second(114);
    let (f118, h118) = second(118);
    let (f119, h119) = second(119);
    println!(
        "second-harmonic band relative to the fundamental: key 114 {:.1} dB, key 118 {:.1} dB, key 119 (folded place) {:.1} dB",
        20.0 * (h114 / f114).log10(),
        20.0 * (h118 / f118).log10(),
        20.0 * (h119 / f119).log10()
    );
    assert!(h114 > 0.02 * f114, "full below the taper");
    assert!(h118 / f118 < 0.5 * h114 / f114, "the taper is under way at 0.466·fs");
    assert!(h119 < 1e-3 * f119, "the masked second harmonic leaks or folds: {h119} against {f119}");
}

#[test]
fn orbit_speed_follows_key_and_rate_until_the_explicit_cap() {
    let fs = 48_000.0;
    let fi = 2.0 * fs;
    println!("Orbit flow speed in model-time units per second (meter) against P·f·Rate");
    for model in Model::ALL {
        let cap = 4.0 * model.h_max() * fi;
        let mut last = 0.0f64;
        let mut capped_seen = false;
        for (key, rate) in [(33u8, 0.125), (33, 1.0), (57, 1.0), (57, 2.0), (81, 1.0), (81, 4.0), (105, 1.0), (105, 4.0), (127, 4.0)] {
            let v = patch(model, Mode::Orbit).with(P::Rate, rate);
            let mut e = engine(fs, &v);
            let (_, log) = render_into(&mut e, &mut held(key, 1.0), 4800, &[480]);
            let want = model.time_scale() * hz(key as f64) * rate;
            let m = log.last;
            let capped = want > cap;
            capped_seen |= capped;
            println!(
                "  {:<8} key {key:>3} rate {rate:<5}: {:>10.1} (nominal {want:>10.1}, cap {cap:.0}) {}",
                model.name(),
                m.speed,
                if m.capped_voices > 0 { "CAPPED" } else { "" }
            );
            assert_eq!(m.capped_voices > 0, capped, "{model:?} key {key} rate {rate}: the cap flag");
            let expect = want.min(cap);
            assert!((m.speed as f64 - expect).abs() < 1e-4 * expect, "{model:?} key {key} rate {rate}: {} vs {expect}", m.speed);
            assert!(m.speed as f64 >= last * (1.0 - 1e-6), "speed never falls as key and rate rise");
            last = m.speed as f64;
            assert_eq!((m.solver_faults, m.traced_model, m.traced_mode), (0, 1 + model.index() as u32, 1));
        }
        assert!(capped_seen, "{model:?}: the highest key at Rate 4 reaches the cap");
    }
    // Tuned runs the flow at a sixteenth, and its carrier keeps tracking the key when the flow is capped.
    let v = patch(Model::Thomas, Mode::Tuned).with(P::Rate, 4.0).with(P::Influence, 0.0).with(P::Sustain, 1.0);
    let mut e = engine(fs, &v);
    let (a, log) = render_into(&mut e, &mut held(120, 1.0), 48_000, &[480]);
    assert!(log.last.capped_voices == 1, "Thomas, Tuned, key 120, Rate 4 is over the cap");
    assert!((log.last.hz as f64 - hz(120.0)).abs() < 0.01);
    let f = refine_frequency(&mid(&a, 24_000, 48_000), fs, hz(120.0));
    assert!(cents(f, hz(120.0)).abs() < 0.05, "the carrier is at the key although the flow is capped");
    let v = patch(Model::Rossler, Mode::Tuned);
    let mut e = engine(fs, &v);
    let (_, log) = render_into(&mut e, &mut held(69, 1.0), 4800, &[480]);
    assert!((log.last.speed as f64 - 6.0 * 440.0 / 16.0).abs() < 0.02);
}

#[test]
fn high_notes_and_sweeps_stay_finite_and_bounded() {
    for fs in [32_000.0, 44_100.0, 192_000.0] {
        for model in Model::ALL {
            for mode in Mode::ALL {
                let v = patch(model, mode).with(P::Influence, 1.0).with(P::OutputDb, 6.0).with(P::Rate, 4.0);
                let mut t = Timeline::new();
                // The top two octaves, with the wheel swept across its whole range and Rate and
                // Dynamics moving too.
                let step = (fs * 0.02) as u64;
                for (i, key) in (104u8..=127).enumerate() {
                    t.note(i as u64 * step, 6 * step, (i % 3) as u8, key, 1.0);
                }
                for k in 0..200u64 {
                    let x = k as f32 / 199.0;
                    t.at(k * step / 6, EventKind::PitchBend { channel: (k % 3) as u8, value: 2.0 * x - 1.0 });
                    t.param(k * step / 6, P::Dynamics, x as f64);
                    t.param(k * step / 6 + 1, P::Rate, 0.125 + 3.875 * (1.0 - x as f64));
                }
                let (a, log) = render(fs, &v, &mut t, (fs * 0.8) as usize);
                assert!(a.is_finite() && a.peak() <= CEILING, "{fs} {model:?} {mode:?}: peak {}", a.peak());
                assert_eq!(log.last.solver_faults + log.last.output_faults, 0, "{fs} {model:?} {mode:?}");
                assert!(a.peak() > 0.0);
            }
        }
    }
}

/// The reference for the alias measurement: the same single-note Orbit or
/// Tuned signal computed at eight times the host rate (flow, readout and
/// carrier evaluated four times as densely as the engine does) and brought
/// down with a long, steep low-pass, so that almost nothing folds.
fn reference_8x(fs: f64, v: &ParamValues, key: u8, start: [f64; 3], frames: usize) -> Vec<f64> {
    const OS: usize = 8;
    let fo = OS as f64 * fs;
    let model = v.get(P::Model) as usize;
    let tuned = v.get(P::Mode) == 1.0;
    let f = hz(key as f64);
    let c = common::coefficient(model, v.get(P::Dynamics));
    let advance = common::P_SCALE[model] * f * v.get(P::Rate) / if tuned { 16.0 } else { 1.0 } / fo;
    assert!(advance <= common::H_MAX[model], "the reference takes one step per sample");
    let (d, p) = (v.get(P::Influence), v.get(P::Projection));
    let mut s = start;
    let mut dense = Vec::with_capacity(OS * frames);
    for n in 0..OS * frames {
        s = common::rk4_classic(model, &s, c, advance);
        let q = common::q_of(&common::coordinates(model, &s), p);
        dense.push(if tuned {
            let phase = f * n as f64 / fo;
            // The masks are the engine's: they depend on the host rate, not on the oversampling.
            let (m1, m2) = (common::mask(f / fs), common::mask(2.0 * f / fs));
            (1.0 - d) * (TAU * phase).sin() * m1
                + d * (0.75 * (TAU * phase + 1.5 * q).sin() * m1 + 0.25 * q * (2.0 * TAU * phase).sin() * m2)
        } else {
            q
        });
    }
    // 1025-tap Kaiser (β = 14) low-pass at 0.45·fs, about −140 dB by 0.5·fs.
    let taps = 1025usize;
    let half = (taps / 2) as isize;
    let cutoff = 0.45 / OS as f64;
    let i0 = |x: f64| -> f64 {
        let (mut sum, mut term) = (1.0, 1.0);
        for k in 1..200 {
            term *= (x / 2.0 / k as f64) * (x / 2.0 / k as f64);
            sum += term;
        }
        sum
    };
    let mut h: Vec<f64> = (0..taps)
        .map(|k| {
            let m = (k as isize - half) as f64;
            let sinc = if m == 0.0 { 2.0 * cutoff } else { (TAU * cutoff * m).sin() / (PI * m) };
            sinc * i0(14.0 * (1.0 - (m / half as f64).powi(2)).max(0.0).sqrt()) / i0(14.0)
        })
        .collect();
    let sum: f64 = h.iter().sum();
    h.iter_mut().for_each(|x| *x /= sum);
    (0..frames)
        .map(|n| {
            let centre = (OS * n) as isize;
            (0..taps)
                .map(|k| (centre + k as isize - half, h[k]))
                .filter(|(i, _)| *i >= 0 && (*i as usize) < dense.len())
                .map(|(i, w)| w * dense[i as usize])
                .sum()
        })
        .collect()
}

/// Share of a signal's power in each tenth of the host rate, in dB.
fn bands(x: &[f64], fs: f64) -> [f64; 5] {
    let n = 16_384;
    let w = blackman_harris(n);
    let mut power = vec![0.0; n / 2 + 1];
    let mut start = 0;
    while start + n <= x.len() {
        for (acc, a) in power.iter_mut().zip(spectrum(&x[start..start + n], &w)) {
            *acc += a * a;
        }
        start += n / 2;
    }
    // Skip the first 60 Hz: the engine's DC blocker and the slow part of the flow live there.
    let lowest = (60.0 * n as f64 / fs).ceil() as usize;
    let total: f64 = power[lowest..].iter().sum();
    std::array::from_fn(|b| {
        let (lo, hi) = ((b * n / 10).max(lowest), (b + 1) * n / 10);
        10.0 * (power[lo..hi].iter().sum::<f64>() / total).max(1e-30).log10()
    })
}

/// Measures what the fixed 2x path folds, against the 8x reference. The
/// numbers are printed for `docs/verification/acceptance.md`; the assertions
/// only keep them from getting worse unnoticed. This is a measurement of a
/// finite filter, not a claim of ideal band-limiting (TDD §4.4).
#[test]
fn alias_residual_against_an_eight_times_reference() {
    let fs = 48_000.0;
    let frames = 48_000 * 6;
    println!("power share per band of the host rate, dB: engine (2x) / reference (8x)");
    println!("{:<34} {:>15} {:>15} {:>15} {:>15} {:>15}", "case", "0–0.1", "0.1–0.2", "0.2–0.3", "0.3–0.4", "0.4–0.5");
    let cases: [(&str, ParamValues, u8, f64); 8] = [
        ("Lorenz Orbit A4", patch(Model::Lorenz, Mode::Orbit), 69, 3.0),
        ("Lorenz Orbit C7", patch(Model::Lorenz, Mode::Orbit), 96, 4.0),
        ("Rössler Orbit A4", patch(Model::Rossler, Mode::Orbit), 69, 3.0),
        ("Rössler Orbit A5, Rate 1.5", patch(Model::Rossler, Mode::Orbit).with(P::Rate, 1.5), 81, 6.0),
        ("Thomas Orbit A4", patch(Model::Thomas, Mode::Orbit), 69, 3.0),
        ("Thomas Orbit A5, Rate 1.5", patch(Model::Thomas, Mode::Orbit).with(P::Rate, 1.5), 81, 6.0),
        ("Rössler Tuned C7, Infl 1, Rate 4", patch(Model::Rossler, Mode::Tuned).with(P::Influence, 1.0).with(P::Rate, 4.0), 96, 3.0),
        ("Lorenz Tuned C8, Infl 1, Rate 4", patch(Model::Lorenz, Mode::Tuned).with(P::Influence, 1.0).with(P::Rate, 4.0), 108, 3.0),
    ];
    for (name, base, key, allowed) in cases {
        let v = base
            .with(P::Width, 0.0)
            .with(P::Sustain, 1.0)
            .with(P::Attack, 2.0)
            .with(P::Decay, 2.0)
            .with(P::Velocity, 0.0)
            .with(P::OutputDb, 0.0);
        let e = engine(fs, &v);
        let start = e.warm().state(v.model(), warm_index(v.seed(), 0, key, 0));
        let got = render(fs, &v, &mut held(key, 1.0), frames).0;
        let ours = bands(&mid(&got, 4800, frames), fs);
        let reference = bands(&reference_8x(fs, &v, key, start, frames)[4800..], fs);
        let mut row = format!("{name:<34}");
        for b in 0..5 {
            row.push_str(&format!(" {:>7.1}/{:<7.1}", ours[b], reference[b]));
        }
        println!("{row}");
        // Where the reference has real content (above −70 dB) the engine's share agrees with it;
        // where it has none, the engine's excess is what folded or leaked.
        for b in 0..5 {
            if reference[b] > -70.0 {
                assert!((ours[b] - reference[b]).abs() < allowed, "{name}, band {b}: {} vs {}", ours[b], reference[b]);
            }
        }
        let f = features(&Stereo { l: got.l[4800..].to_vec(), r: got.r[4800..].to_vec() }, fs, 8192);
        assert!(f.rms_db > -60.0, "{name}: the case is audible");
    }
}
