//! AT-02 — the sound comes from the integrated trajectory.
//!
//! The production engine against the independent single-note oracle of
//! `common`, and the properties TDD §11 names: changing model, dynamics or
//! projection changes the signal's shape and not just its level; Tuned at
//! Influence 0 is the carrier alone; Orbit has no hidden oscillator and
//! comes to rest where the system does; the scope is the output; Width 0 is
//! bit-identical channels.

mod common;

use at_core::analysis::{features, render_into, spectral_distance, Stereo, Timeline};
use at_core::dynamics::{Mode, Model};
use at_core::engine::CEILING;
use at_core::midi::EventKind;
use at_core::params::{ParamId as P, ParamValues};
use at_core::seed::warm_index;
use common::{engine, held, oracle_error, oracle_note, patch, render};

const FS: f64 = 48_000.0;

/// The warm state the first note of a fresh engine starts on.
fn first_state(v: &ParamValues, key: u8) -> [f64; 3] {
    let e = engine(FS, v);
    e.warm().state(v.model(), warm_index(v.seed(), 0, key, 0))
}

fn note(v: &ParamValues, key: u8, frames: usize) -> Stereo {
    render(FS, v, &mut held(key, 1.0), frames).0
}

/// Drops the first `skip` frames.
fn tail(a: &Stereo, skip: usize) -> Stereo {
    Stereo { l: a.l[skip..].to_vec(), r: a.r[skip..].to_vec() }
}

#[test]
fn the_engine_matches_the_literal_oracle_over_a_short_horizon() {
    // Every model in both modes, with stereo, a non-trivial projection and envelope:
    // 4000 frames (83 ms) of the whole path, decimator and latency included.
    println!("largest |engine − oracle| over 4000 frames at 48 kHz (peak of the oracle in brackets)");
    for model in Model::ALL {
        for mode in Mode::ALL {
            for (key, rate) in [(45u8, 1.0), (69, 2.0), (93, 4.0)] {
                let v = patch(model, mode)
                    .with(P::Rate, rate)
                    .with(P::Projection, 0.27)
                    .with(P::Width, 0.8)
                    .with(P::Influence, 0.9)
                    .with(P::Attack, 5.0)
                    .with(P::Decay, 30.0)
                    .with(P::Sustain, 0.6)
                    .with(P::OutputDb, 3.0);
                let want = oracle_note(FS, &v, key, 0.7, first_state(&v, key), 4000);
                let got = render(FS, &v, &mut held(key, 0.7), 4000).0;
                let peak = want.0.iter().chain(want.1.iter()).fold(0.0f64, |a, b| a.max(b.abs()));
                let e = oracle_error(&got, &want);
                println!("{:<8} {:<5} key {key:>2} rate {rate}: {e:.3e} ({peak:.3})", model.name(), mode.name());
                assert!(peak > 0.01, "{model:?} {mode:?}: the oracle is not silent");
                // f32 output against an f64 reference: a few units of 1e-8 relative to full scale, plus
                // whatever ordering of the same arithmetic differs. Chaos has had 83 ms to amplify it.
                assert!(e < 2.0e-5, "{model:?} {mode:?} key {key}: {e:e}");
            }
        }
    }
}

#[test]
fn model_dynamics_and_projection_change_the_shape_of_the_signal_not_just_its_level() {
    let frames = 96_000;
    let skip = 12_000;
    for mode in Mode::ALL {
        // Rate 4 in Tuned so the flow is fast enough to leave marks in two seconds.
        let base = patch(Model::Rossler, mode)
            .with(P::Rate, if mode == Mode::Tuned { 4.0 } else { 1.0 })
            .with(P::Influence, 1.0)
            .with(P::Width, 0.0);
        let reference = tail(&note(&base, 57, frames), skip);
        let same = tail(&note(&base, 57, frames), skip);
        assert!(reference.bit_equal(&same), "the same events and seed give the same audio");
        let variants = [
            ("model Lorenz", base.with(P::Model, 0.0).with(P::Dynamics, Model::Lorenz.canonical_u())),
            ("model Thomas", base.with(P::Model, 2.0).with(P::Dynamics, Model::Thomas.canonical_u())),
            ("dynamics 0.2", base.with(P::Dynamics, 0.2)),
            ("projection Y", base.with(P::Projection, 1.0 / 3.0)),
            ("projection Z", base.with(P::Projection, 2.0 / 3.0)),
        ];
        // The control: the same patch 6 dB louder has the same shape.
        let louder = tail(&note(&base.with(P::OutputDb, 0.0), 57, frames), skip);
        let level_only = spectral_distance(&reference, &louder, 8192);
        println!("{:<5} level change alone: spectral distance {level_only:.2e}", mode.name());
        assert!(level_only < 1e-5, "{mode:?}: a gain change is not a timbre change ({level_only:e})");
        assert!((features(&louder, FS, 8192).rms_db - features(&reference, FS, 8192).rms_db - 6.0).abs() < 0.01);
        for (what, v) in variants {
            let other = tail(&note(&v, 57, frames), skip);
            let d = spectral_distance(&reference, &other, 8192);
            println!("{:<5} {what:<14} spectral distance {d:.4}", mode.name());
            // Rössler's X and Y are the same spiral a quarter turn apart: the closest pair here.
            let least = if mode == Mode::Orbit { 0.05 } else { 0.02 };
            assert!(d > least, "{mode:?} {what}: shape distance only {d}");
            assert!(d > 1000.0 * level_only);
        }
    }
}

#[test]
fn tuned_at_influence_zero_is_the_pure_carrier_whatever_the_system_does() {
    let frames = 48_000;
    let quiet = |v: ParamValues| v.with(P::Influence, 0.0).with(P::Attack, 2.0).with(P::Decay, 2.0).with(P::Sustain, 1.0);
    let reference = note(&quiet(patch(Model::Rossler, Mode::Tuned)), 69, frames);
    // Model, dynamics, rate, projection, width and seed do not reach the output at Influence 0.
    for v in [
        patch(Model::Lorenz, Mode::Tuned),
        patch(Model::Thomas, Mode::Tuned).with(P::Rate, 4.0),
        patch(Model::Rossler, Mode::Tuned).with(P::Dynamics, 0.1).with(P::Projection, 0.5).with(P::Width, 1.0),
        patch(Model::Rossler, Mode::Tuned).with(P::Seed, 7.0),
    ] {
        assert!(note(&quiet(v), 69, frames).bit_equal(&reference), "Influence 0 must not depend on the trajectory");
    }
    // It is a sine at 440 Hz: fit amplitude and phase at exactly 440 Hz, subtract, and nothing is left
    // above the resolution of the 32-bit output.
    // Half a second in, the 10 Hz blocker's onset transient (16 ms time constant) is gone.
    let mid = tail(&reference, 24_000).mono();
    let (peak, phase) = at_core::analysis::tone(&mid, FS, 440.0);
    let residual = mid
        .iter()
        .enumerate()
        .fold(0.0f64, |worst, (i, x)| worst.max((x - peak * (std::f64::consts::TAU * 440.0 * i as f64 / FS + phase).sin()).abs()));
    println!("carrier amplitude {peak:.6}, largest residual after subtracting it {:.1} dB below", 20.0 * (peak / residual).log10());
    assert!(residual < peak * 10f64.powf(-120.0 / 20.0), "not a pure tone: residual {residual:e} against {peak}");
    // Amplitude: velocity 1, sustain 1, voice gain 1/4, output −6 dB; the 10 Hz blocker takes 0.0003 dB at 440 Hz.
    let want = 0.25 * 10f64.powf(-6.0 / 20.0);
    assert!((peak - want).abs() < 2e-4 * want, "carrier amplitude {peak} vs {want}");
    // With Influence above zero the same note is no longer that sine.
    let moved = note(&quiet(patch(Model::Rossler, Mode::Tuned)).with(P::Influence, 0.5), 69, frames);
    assert!(!moved.bit_equal(&reference));
}

#[test]
fn orbit_has_no_hidden_oscillator_and_rests_where_the_system_rests() {
    // Lorenz at Dynamics 0 (ρ = 20): the fixed points C± are stable, and from the warm states
    // the trajectory spirals into one of them. The signal then is a constant, which the DC
    // blocker removes: the note decays to nothing although the key is still down.
    let v = patch(Model::Lorenz, Mode::Orbit).with(P::Dynamics, 0.0).with(P::Sustain, 1.0).with(P::OutputDb, 6.0);
    let mut e = engine(FS, &v);
    let (audio, log) = render_into(&mut e, &mut held(45, 1.0), 48_000 * 60, &[4096]);
    assert_eq!(e.active_voices(), 1, "the note is still held");
    assert_eq!(log.last.solver_faults, 0, "resting is not a fault");
    let early = Stereo { l: audio.l[4800..48_000].to_vec(), r: audio.r[4800..48_000].to_vec() };
    let late = tail(&audio, 48_000 * 55);
    println!(
        "Lorenz ρ = 20, Orbit, A2: RMS {:.1} dBFS in the first second, peak {:.2e} in the last five of sixty",
        features(&early, FS, 4096).rms_db,
        late.peak()
    );
    assert!(early.rms() > 1e-3, "the transient is audible");
    assert!(late.peak() < 1e-6, "the system has come to rest: {}", late.peak());
    let s = e.bank().voices[0].state();
    let r = ((8.0 / 3.0) * 19.0f64).sqrt();
    assert!((s[0].abs() - r).abs() < 1e-3 && (s[2] - 19.0).abs() < 1e-3, "resting on C±: {s:?}");
    // The canonical systems do not rest: after a minute they are as loud as ever.
    for model in Model::ALL {
        let v = patch(model, Mode::Orbit).with(P::Sustain, 1.0);
        let (audio, _) = render(FS, &v, &mut held(45, 1.0), 48_000 * 60);
        let first = Stereo { l: audio.l[48_000..96_000].to_vec(), r: audio.r[48_000..96_000].to_vec() };
        let last = tail(&audio, 48_000 * 59);
        println!(
            "{:<8} Orbit, A2: RMS {:.1} dBFS in second 2, {:.1} dBFS in second 60",
            model.name(),
            20.0 * first.rms().log10(),
            20.0 * last.rms().log10()
        );
        assert!(last.rms() > 0.25 * first.rms() && last.rms() > 2e-3, "{model:?} went quiet");
    }
    // No carrier: in Orbit the phase accumulator never moves, and Influence does nothing.
    let v = patch(Model::Rossler, Mode::Orbit);
    let mut e = engine(FS, &v);
    let (a, _) = render_into(&mut e, &mut held(69, 1.0), 9600, &[512]);
    assert_eq!(e.bank().voices[0].phase(), 0.0);
    let (b, _) = render(FS, &v.with(P::Influence, 0.0), &mut held(69, 1.0), 9600);
    assert!(a.bit_equal(&b), "Influence is inactive in Orbit");
    // And the note's spectrum has no line at the key's frequency standing apart from the flow:
    // doubling Rate moves the whole spectrum, key unchanged.
    let slow = tail(&note(&v.with(P::Rate, 0.5), 69, 96_000), 9600);
    let fast = tail(&note(&v.with(P::Rate, 1.0), 69, 96_000), 9600);
    let (fs_, ff) = (features(&slow, FS, 16_384), features(&fast, FS, 16_384));
    println!("Rössler Orbit A4: dominant {:.1} Hz at Rate 0.5, {:.1} Hz at Rate 1", fs_.dominant_hz, ff.dominant_hz);
    assert!((ff.dominant_hz / fs_.dominant_hz - 2.0).abs() < 0.05, "the tone follows the flow, not a fixed carrier");
}

#[test]
fn orbit_variance_is_real_for_every_canonical_system() {
    for model in Model::ALL {
        for key in [36u8, 57, 69] {
            let a = tail(&note(&patch(model, Mode::Orbit).with(P::Sustain, 1.0), key, 96_000), 24_000);
            let f = features(&a, FS, 8192);
            assert!(a.rms() > 2e-3, "{model:?} key {key}: RMS {}", a.rms());
            assert!(f.dc.abs() < 0.05 * a.rms(), "{model:?} key {key}: DC {} against RMS {}", f.dc, a.rms());
        }
    }
}

#[test]
fn width_zero_is_bit_identical_channels_and_width_spreads_the_same_trajectory() {
    for model in Model::ALL {
        for mode in Mode::ALL {
            let v = patch(model, mode).with(P::Width, 0.0).with(P::Projection, 0.4);
            let a = note(&v, 60, 24_000);
            assert!(a.l.iter().zip(a.r.iter()).all(|(l, r)| l.to_bits() == r.to_bits()), "{model:?} {mode:?}: Width 0 is exact mono");
            assert!(a.peak() > 0.0);
            let wide = note(&v.with(P::Width, 1.0), 60, 24_000);
            assert!(wide.l.iter().zip(wide.r.iter()).any(|(l, r)| l != r), "{model:?} {mode:?}: Width 1 differs between the channels");
        }
    }
    // Width glides: an automation step from 0 to 1 opens the image gradually, with no jump.
    let v = patch(Model::Thomas, Mode::Orbit).with(P::Width, 0.0);
    let mut t = held(57, 1.0);
    t.param(24_000, P::Width, 1.0);
    let (a, _) = render(FS, &v, &mut t, 48_000);
    let side = |i: usize| (a.l[i] - a.r[i]).abs();
    // The decimator is causal: nothing of the change can show before its frame.
    assert!((0..=24_000).all(|i| side(i) == 0.0), "exact mono up to the frame of the event");
    assert!(side(24_020) < 1e-3 && (24_100..48_000).any(|i| side(i) > 1e-3), "then the image opens gradually");
}

#[test]
fn the_scope_is_the_output_and_the_trajectory_is_the_voice() {
    let v = patch(Model::Lorenz, Mode::Orbit);
    let mut e = engine(FS, &v);
    let mut events = at_core::midi::EventBuffer::new();
    events.push(0, EventKind::NoteOn { origin: at_core::midi::Origin::Midi, channel: 0, key: 60, note_id: -1, velocity: 1.0 });
    for block in 0..40 {
        let (mut l, mut r) = (vec![0.0f32; 480], vec![0.0f32; 480]);
        e.process(&events, &mut l, &mut r);
        events.clear();
        // The staged scope frames are the frames written to the host's buffers.
        assert_eq!(e.scope().len(), 480);
        assert!(
            e.scope().iter().enumerate().all(|(i, f)| f[0].to_bits() == l[i].to_bits() && f[1].to_bits() == r[i].to_bits()),
            "block {block}"
        );
        // One trajectory record every 16 frames, of the sounding voice's raw state.
        assert_eq!(e.trajectory().len(), 30, "block {block}");
        let last = e.trajectory().last().unwrap();
        let s = e.bank().voices[0].state();
        assert_eq!((last.x, last.y, last.z), (s[0] as f32, s[1] as f32, s[2] as f32), "the newest record is the voice's state now");
        assert_eq!((last.model, last.serial), (0, 0));
        assert!(
            e.trajectory().iter().all(|p| p.x.abs() < 25.0 && p.z > 0.0 && p.z < 55.0),
            "raw Lorenz coordinates, not the bounded readout"
        );
    }
    // A call longer than the staging area keeps its first 2048 frames; nothing sounds afterwards → no records.
    e.reset();
    let (mut l, mut r) = (vec![0.0f32; 5000], vec![0.0f32; 5000]);
    e.process(&events, &mut l, &mut r);
    assert_eq!((e.scope().len(), e.trajectory().len()), (2048, 0));
}

#[test]
fn output_is_finite_and_bounded_at_the_loudest_admitted_setting() {
    for model in Model::ALL {
        for mode in Mode::ALL {
            // Eight voices at full level and +6 dB, all struck at once: far past the ceiling's knee.
            let v = patch(model, mode).with(P::OutputDb, 6.0).with(P::Velocity, 0.0).with(P::Sustain, 1.0).with(P::Influence, 1.0);
            let mut t = Timeline::new();
            for k in 0..8u8 {
                t.note(0, 96_000, 0, 40 + 5 * k, 1.0);
            }
            let (a, log) = render(FS, &v, &mut t, 120_000);
            assert!(a.is_finite());
            assert!(a.peak() <= CEILING, "{model:?} {mode:?}: peak {}", a.peak());
            assert_eq!(log.last.solver_faults + log.last.output_faults, 0);
            let pre = log.meters.iter().fold(0.0f32, |m, x| m.max(x.pre_peak));
            println!(
                "{:<8} {:<5} eight voices at +6 dB: peak {:.3}, pre-ceiling peak {pre:.3}, protection frames {}",
                model.name(),
                mode.name(),
                a.peak(),
                log.last.protection
            );
            assert!(pre > 0.85 || mode == Mode::Orbit, "the case is meant to reach the ceiling");
            assert_eq!(log.last.protection > 0, pre > 0.85, "the protection counter says when the ceiling shaped the output");
        }
    }
}

#[test]
fn sustained_notes_carry_no_dc_and_do_not_touch_the_ceiling_at_default_level() {
    // The mean over ten seconds after one second of settling (a shorter window would count the
    // slow part of a chaotic signal as an offset).
    for model in Model::ALL {
        for mode in Mode::ALL {
            let v = patch(model, mode).with(P::Sustain, 1.0);
            let mut t = Timeline::new();
            for key in [45u8, 57, 64] {
                t.note(0, 600_000, 0, key, 1.0);
            }
            let (a, log) = render(FS, &v, &mut t, 48_000 * 11);
            let held = tail(&a, 48_000);
            let (dc_l, dc_r) = (
                held.l.iter().map(|x| *x as f64).sum::<f64>() / held.len() as f64,
                held.r.iter().map(|x| *x as f64).sum::<f64>() / held.len() as f64,
            );
            let db = |x: f64| 20.0 * x.abs().max(1e-12).log10();
            println!(
                "{:<8} {:<5} three notes: RMS {:.1} dBFS, peak {:.3}, DC L {:.1} dBFS, R {:.1} dBFS, protection frames {}",
                model.name(),
                mode.name(),
                db(held.rms()),
                held.peak(),
                db(dc_l),
                db(dc_r),
                log.last.protection
            );
            assert!(db(dc_l) < -50.0 && db(dc_r) < -50.0, "{model:?} {mode:?}: DC {dc_l} {dc_r}");
            assert_eq!(log.last.protection, 0, "{model:?} {mode:?}: the default level stays below the ceiling's knee");
            assert!(held.peak() < 0.85);
        }
    }
}
