//! AT-12 — resilience of the engine: seeded property tests over random
//! patches, legal extremes, sweeps, restores, invalid data, an injected
//! solver fault in the middle of a chord, and independent instances on
//! separate threads. The long soak is `cargo xtask soak`.

mod common;

use at_core::analysis::{render_into, Rng, Timeline};
use at_core::dynamics::{Mode, Model};
use at_core::engine::{Engine, PrepareSpec, CEILING};
use at_core::midi::{EventBuffer, EventKind, NoteAddr, Origin, MAX_EVENTS};
use at_core::params::{ParamId as P, ParamValues, DESCRIPTORS};
use at_core::state::PluginState;
use common::{engine, patch, RATES};

fn random_patch(rng: &mut Rng) -> ParamValues {
    let mut v = ParamValues::default();
    for d in DESCRIPTORS.iter() {
        // One time in five a control sits exactly on an end of its range.
        let n = match rng.below(10) {
            0 => 0.0,
            1 => 1.0,
            _ => rng.unit(),
        };
        v.set(d.id, d.to_plain(n));
    }
    assert!(v.is_valid());
    v
}

fn random_event(rng: &mut Rng) -> EventKind {
    let channel = rng.below(16) as u8;
    let key = rng.below(128) as u8;
    let origin = if rng.below(2) == 0 { Origin::Midi } else { Origin::Native };
    match rng.below(24) {
        0..=9 => EventKind::NoteOn {
            origin,
            channel,
            key,
            note_id: if origin == Origin::Midi { -1 } else { rng.below(40) as i32 - 1 },
            velocity: rng.unit() as f32,
        },
        10..=13 => EventKind::NoteOff { origin, addr: NoteAddr { channel: channel as i16, key: key as i16, note_id: -1 } },
        14 => EventKind::Sustain { channel, down: rng.below(2) == 0 },
        15 => EventKind::PitchBend { channel, value: rng.range(-1.0, 1.0) as f32 },
        16 => match rng.below(5) {
            0 => EventKind::AllNotesOff { channel },
            1 => EventKind::AllSoundOff { channel },
            2 => EventKind::ResetControllers { channel },
            3 => EventKind::NoteChoke { addr: NoteAddr { channel: -1, key: key as i16, note_id: -1 } },
            _ => EventKind::NoteOff { origin, addr: NoteAddr::ALL },
        },
        _ => {
            let d = &DESCRIPTORS[rng.below(DESCRIPTORS.len() as u64) as usize];
            // Automation may be anything finite: far outside the range, tiny, negative.
            let plain = match rng.below(8) {
                0 => 1.0e12,
                1 => -1.0e12,
                2 => 1.0e-300,
                _ => d.to_plain(rng.unit()),
            };
            EventKind::Param { id: d.id, plain }
        }
    }
}

/// Runs `calls` random calls on `e` and checks every output sample and counter.
fn hammer(e: &mut Engine, rng: &mut Rng, calls: usize, what: &str) {
    let mut events = EventBuffer::new();
    let (mut l, mut r) = (vec![0.0f32; 2048], vec![0.0f32; 2048]);
    let sizes = [1usize, 2, 7, 64, 127, 256, 511, 1024, 2048, 0];
    for call in 0..calls {
        let n = sizes[rng.below(sizes.len() as u64) as usize];
        events.clear();
        let count = rng.below(40) as usize;
        let mut offsets: Vec<u32> = (0..count).map(|_| rng.below(n.max(1) as u64) as u32).collect();
        offsets.sort();
        for at in offsets {
            events.push(at, random_event(rng));
        }
        let status = e.process(&events, &mut l[..n], &mut r[..n]);
        assert!(!status.rejected, "{what}, call {call}: a valid call was rejected");
        for i in 0..n {
            assert!(
                l[i].is_finite() && r[i].is_finite() && l[i].abs() <= CEILING && r[i].abs() <= CEILING,
                "{what}, call {call}: sample {} / {}",
                l[i],
                r[i]
            );
        }
        let m = e.take_meter();
        assert_eq!((m.solver_faults, m.output_faults, m.rejected_calls, m.ledger_overflows), (0, 0, 0, 0), "{what}, call {call}: {m:?}");
        assert!(m.voices <= 8 && m.residuals <= 16);
        assert!(e.values().is_valid(), "{what}, call {call}: the patch left its ranges");
        e.drain_note_ends(|_| true);
    }
}

#[test]
fn random_patches_events_and_block_sizes_at_every_rate_never_break_an_invariant() {
    let mut rng = Rng(2026);
    for round in 0..42 {
        let fs = RATES[round % RATES.len()];
        let v = random_patch(&mut rng);
        let mut e = engine(fs, &v);
        hammer(&mut e, &mut rng, 160, &format!("round {round} at {fs} Hz"));
        // Let go of everything: the engine becomes exactly silent and idle.
        let mut events = EventBuffer::new();
        events.push(0, EventKind::NoteChoke { addr: NoteAddr::ALL });
        for c in 0..16 {
            events.push(0, EventKind::PitchBend { channel: c, value: 0.0 });
        }
        let (mut l, mut r) = (vec![0.0f32; 4096], vec![0.0f32; 4096]);
        let mut status = e.process(&events, &mut l, &mut r);
        events.clear();
        for _ in 0..40 {
            status = e.process(&events, &mut l, &mut r);
        }
        assert!(status.idle && status.silent, "round {round}: not idle after everything was let go");
    }
}

#[test]
fn legal_extremes_of_every_control_with_full_polyphony() {
    let mut rng = Rng(7);
    for model in Model::ALL {
        for mode in Mode::ALL {
            for extreme in [false, true] {
                // Every continuous control at its minimum, then at its maximum.
                let mut v = patch(model, mode);
                for d in DESCRIPTORS.iter().filter(|d| !matches!(d.id, P::Model | P::Mode)) {
                    v.set(d.id, if extreme { d.max } else { d.min });
                }
                for fs in [32_000.0, 192_000.0] {
                    let mut e = engine(fs, &v);
                    let mut events = EventBuffer::new();
                    for k in 0..8 {
                        events.push(
                            0,
                            EventKind::NoteOn {
                                origin: Origin::Midi,
                                channel: k,
                                key: if extreme { 120 + k } else { k },
                                note_id: -1,
                                velocity: 1.0,
                            },
                        );
                        events.push(0, EventKind::PitchBend { channel: k, value: if extreme { 1.0 } else { -1.0 } });
                    }
                    let (mut l, mut r) = (vec![0.0f32; 1024], vec![0.0f32; 1024]);
                    for _ in 0..40 {
                        e.process(&events, &mut l, &mut r);
                        events.clear();
                        assert!(
                            l.iter().chain(r.iter()).all(|x| x.is_finite() && x.abs() <= CEILING),
                            "{model:?} {mode:?} extreme {extreme} at {fs}"
                        );
                    }
                    let m = e.take_meter();
                    assert_eq!((m.solver_faults, m.output_faults, m.voices), (0, 0, 8), "{model:?} {mode:?} extreme {extreme} at {fs}");
                    hammer(&mut e, &mut rng, 30, &format!("{model:?} {mode:?} extreme {extreme}"));
                }
            }
        }
    }
}

#[test]
fn full_range_sweeps_of_every_control_while_eight_voices_sound() {
    for model in Model::ALL {
        for mode in Mode::ALL {
            let v = patch(model, mode).with(P::Sustain, 1.0);
            let mut t = Timeline::new();
            for k in 0..8u8 {
                t.note(0, 200_000, 0, 30 + 11 * k, 1.0);
            }
            // Each control in turn: bottom to top and back in 50 ms steps and in 1-frame jumps.
            let mut at = 2000u64;
            for d in DESCRIPTORS.iter().filter(|d| !matches!(d.id, P::Model | P::Mode | P::Seed)) {
                t.ramp(at, 2400, 16, d.id, d.min, d.max);
                t.ramp(at + 2400, 2400, 16, d.id, d.max, d.min);
                for k in 0..40 {
                    t.param(at + 4800 + k, d.id, if k % 2 == 0 { d.max } else { d.min });
                }
                t.param(at + 4900, d.id, v.get(d.id));
                at += 5000;
            }
            let (a, log) = render_into(&mut engine(48_000.0, &v), &mut t, at as usize + 4000, &[333]);
            assert!(a.is_finite() && a.peak() <= CEILING, "{model:?} {mode:?}");
            assert_eq!(
                (log.last.solver_faults, log.last.output_faults, log.last.rejected_calls),
                (0, 0, 0),
                "{model:?} {mode:?}: a sweep faulted"
            );
            assert_eq!(log.last.voices, 8);
        }
    }
}

#[test]
fn repeated_presses_restores_and_invalid_documents() {
    let mut rng = Rng(99);
    let mut e = engine(48_000.0, &ParamValues::default());
    let mut current = *e.values();
    let (mut l, mut r) = (vec![0.0f32; 256], vec![0.0f32; 256]);
    let mut events = EventBuffer::new();
    for round in 0..400 {
        events.clear();
        // The same key, again and again, on and off in the same call or not at all.
        for _ in 0..rng.below(6) {
            events.push(0, EventKind::NoteOn { origin: Origin::Midi, channel: 0, key: 60, note_id: -1, velocity: 1.0 });
        }
        if rng.below(3) == 0 {
            events.push(0, EventKind::NoteOff { origin: Origin::Midi, addr: NoteAddr::key(0, 60) });
        }
        e.process(&events, &mut l, &mut r);
        // A state document: valid ones are restored, damaged ones must leave the patch alone.
        let candidate = random_patch(&mut rng);
        let mut bytes = PluginState::new(candidate).to_bytes();
        let damaged = rng.below(2) == 0;
        if damaged {
            match rng.below(4) {
                0 => bytes.truncate(rng.below(bytes.len() as u64) as usize),
                1 => {
                    let at = rng.below(bytes.len() as u64) as usize;
                    bytes[at] = b'#';
                }
                2 => bytes.extend_from_slice(b"junk"),
                _ => bytes = String::from_utf8(bytes).unwrap().replace("\"seed\"", "\"sede\"").into_bytes(),
            }
        }
        match PluginState::from_bytes(&bytes) {
            Ok(state) => {
                // (A flipped byte can land in whitespace or keep a number valid.)
                assert!(state.params.is_valid());
                e.restore(&state.params);
                current = state.params;
            }
            Err(_) => assert!(damaged, "round {round}: a canonical document was rejected"),
        }
        assert_eq!(*e.values(), current, "round {round}: the patch is the last valid document, whole");
        assert!(l.iter().chain(r.iter()).all(|x| x.is_finite() && x.abs() <= CEILING));
        e.drain_note_ends(|_| true);
    }
    let m = e.take_meter();
    assert_eq!((m.solver_faults, m.output_faults), (0, 0));
    assert!(m.steals > 100, "the repeated key stole voices: {}", m.steals);
}

#[test]
fn an_injected_solver_fault_in_a_chord_costs_one_voice_and_nothing_else() {
    for model in Model::ALL {
        for mode in Mode::ALL {
            let v = patch(model, mode).with(P::Sustain, 1.0);
            let on = |e: &mut Engine, events: &mut EventBuffer, l: &mut [f32], r: &mut [f32]| {
                for k in 0..6u8 {
                    events.push(
                        0,
                        EventKind::NoteOn { origin: Origin::Native, channel: 0, key: 48 + 4 * k, note_id: k as i32, velocity: 1.0 },
                    );
                }
                e.process(events, l, r);
                events.clear();
            };
            let (mut l, mut r) = (vec![0.0f32; 4800], vec![0.0f32; 4800]);
            let mut events = EventBuffer::new();
            let mut e = engine(48_000.0, &v);
            on(&mut e, &mut events, &mut l, &mut r);
            // A non-finite state in voice 2: the production solver refuses the stage.
            e.bank_mut().poison(2);
            e.process(&events, &mut l, &mut r);
            let m = e.take_meter();
            assert_eq!((m.solver_faults, m.voices, m.output_faults), (1, 5, 0), "{model:?} {mode:?}");
            assert!(l.iter().chain(r.iter()).all(|x| x.is_finite() && x.abs() <= CEILING));
            let mut ended = Vec::new();
            e.drain_note_ends(|end| {
                ended.push((end.note_id, end.offset));
                true
            });
            assert_eq!(ended, vec![(2, 239)], "{model:?} {mode:?}: only the faulted note ended, when its 5 ms fade did");
            // The other five are untouched: bit-identical to a run in which voice 2 was choked at the
            // same frame, once both fades are over.
            let mut reference = engine(48_000.0, &v);
            let (mut rl, mut rr) = (vec![0.0f32; 4800], vec![0.0f32; 4800]);
            on(&mut reference, &mut events, &mut rl, &mut rr);
            events.push(0, EventKind::NoteChoke { addr: NoteAddr { channel: 0, key: 56, note_id: 2 } });
            reference.process(&events, &mut rl, &mut rr);
            events.clear();
            assert_eq!(&l[400..], &rl[400..], "{model:?} {mode:?}: the fault disturbed another voice");
            // The key can be played again at once.
            events.push(0, EventKind::NoteOn { origin: Origin::Native, channel: 0, key: 56, note_id: 9, velocity: 1.0 });
            e.process(&events, &mut l, &mut r);
            assert_eq!(e.take_meter().voices, 6);
        }
    }
}

#[test]
fn instances_are_independent_and_can_run_on_any_thread() {
    let fs = 48_000.0;
    let frames = 30_000;
    let performance = |seed: u64| -> Timeline {
        let mut rng = Rng(seed);
        let mut t = Timeline::new();
        for k in 0..300u64 {
            t.at(k * 97, random_event(&mut rng));
        }
        t
    };
    // Reference renders, one after another on this thread.
    let patches: Vec<ParamValues> = {
        let mut rng = Rng(5);
        (0..8).map(|_| random_patch(&mut rng)).collect()
    };
    let alone: Vec<_> =
        patches.iter().enumerate().map(|(i, v)| render_into(&mut engine(fs, v), &mut performance(i as u64), frames, &[256]).0).collect();
    // The same eight, each on its own thread, all at once, each engine built on one thread and
    // moved to another.
    let handles: Vec<_> = patches
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let mut e = Engine::new(PrepareSpec { sample_rate: fs, max_block: 256 }, v).unwrap();
            std::thread::spawn(move || render_into(&mut e, &mut performance(i as u64), frames, &[256]).0)
        })
        .collect();
    for (i, h) in handles.into_iter().enumerate() {
        let together = h.join().unwrap();
        assert!(together.bit_equal(&alone[i]), "instance {i} was influenced by another instance or by its thread");
    }
    // An over-budget call on one instance does not touch another.
    let mut a = engine(fs, &patches[0]);
    let mut b = engine(fs, &patches[0]);
    let mut events = EventBuffer::new();
    events.push(0, EventKind::NoteOn { origin: Origin::Midi, channel: 0, key: 60, note_id: -1, velocity: 1.0 });
    let (mut l, mut r) = (vec![0.0f32; 512], vec![0.0f32; 512]);
    a.process(&events, &mut l, &mut r);
    b.process(&events, &mut l, &mut r);
    let mut flood = EventBuffer::new();
    for _ in 0..=MAX_EVENTS {
        flood.push(0, EventKind::Param { id: P::Rate, plain: 2.0 });
    }
    assert!(a.process(&flood, &mut l, &mut r).rejected);
    assert_eq!((a.active_voices(), b.active_voices()), (0, 1));
}
