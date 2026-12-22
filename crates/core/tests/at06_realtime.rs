//! AT-06 — the audio path does no heap work, and its per-tick work is bounded.
//!
//! The counting allocator counts allocations **and** frees made by the
//! thread inside `guarded`. Everything an adapter calls on the audio thread
//! is exercised: `process` under dense notes and automation, steals,
//! residual eviction, a solver fault, a rejected call, a ledger overflow,
//! zero-frame flushes, calls far longer than the prepared block, `reset`,
//! `panic`, `restore`, the meter, note-end draining and telemetry.

#[path = "../../../test-support/alloc_guard.rs"]
mod alloc_guard;
mod common;

use alloc_guard::{guarded, HeapUse};
use at_core::analysis::Rng;
use at_core::dynamics::{Mode, Model};
use at_core::engine::{Engine, PrepareSpec};
use at_core::integrator::StepPlan;
use at_core::midi::{EventBuffer, EventKind, NoteAddr, Origin, MAX_EVENTS};
use at_core::params::{ParamId as P, ParamValues, DESCRIPTORS};
use at_core::rt::{SharedMeter, Telemetry};
use at_core::voice::LEDGER_CAPACITY;
use common::patch;

#[global_allocator]
static ALLOCATOR: alloc_guard::Counting = alloc_guard::Counting;

fn random_event(rng: &mut Rng) -> EventKind {
    let channel = rng.below(16) as u8;
    let key = 20 + rng.below(100) as u8;
    let origin = if rng.below(2) == 0 { Origin::Midi } else { Origin::Native };
    match rng.below(20) {
        0..=8 => EventKind::NoteOn {
            origin,
            channel,
            key,
            note_id: if origin == Origin::Midi { -1 } else { rng.below(64) as i32 },
            velocity: rng.unit() as f32,
        },
        9..=11 => EventKind::NoteOff { origin, addr: NoteAddr { channel: channel as i16, key: key as i16, note_id: -1 } },
        12 => EventKind::Sustain { channel, down: rng.below(2) == 0 },
        13 => EventKind::PitchBend { channel, value: rng.range(-1.0, 1.0) as f32 },
        14 => match rng.below(5) {
            0 => EventKind::AllNotesOff { channel },
            1 => EventKind::AllSoundOff { channel },
            2 => EventKind::ResetControllers { channel },
            3 => EventKind::NoteChoke { addr: NoteAddr { channel: -1, key: key as i16, note_id: -1 } },
            _ => EventKind::NoteOff { origin, addr: NoteAddr::ALL },
        },
        _ => {
            let d = &DESCRIPTORS[rng.below(DESCRIPTORS.len() as u64) as usize];
            EventKind::Param { id: d.id, plain: d.to_plain(rng.unit()) }
        }
    }
}

#[test]
fn the_guard_itself_counts() {
    let (_, used) = guarded(|| {
        let v: Vec<u8> = Vec::with_capacity(64);
        drop(v);
    });
    assert_eq!(used, HeapUse { allocs: 1, frees: 1 }, "the allocator sees an allocation and a free on this thread");
    let (_, used) = guarded(|| std::hint::black_box(3 + 4));
    assert_eq!(used, HeapUse::NONE);
}

#[test]
fn processing_never_allocates_or_frees() {
    for (i, fs) in [44_100.0, 48_000.0, 192_000.0].iter().enumerate() {
        let v = patch(Model::ALL[i % 3], Mode::ALL[i % 2]);
        // Prepared for 256 frames; calls of up to 16 384 follow.
        let mut e = Engine::new(PrepareSpec { sample_rate: *fs, max_block: 256 }, &v).unwrap();
        let mut events = EventBuffer::new();
        let telemetry = Telemetry::default();
        telemetry.set_enabled(true);
        let meter = SharedMeter::default();
        let (mut l, mut r) = (vec![0.0f32; 16_384], vec![0.0f32; 16_384]);
        let mut rng = Rng(5 + i as u64);
        let sizes = [1usize, 7, 64, 256, 511, 1024, 4096, 16_384, 0];
        let mut ended = 0u64;
        let (_, used) = guarded(|| {
            for block in 0..600 {
                let n = sizes[block % sizes.len()];
                events.clear();
                if n > 0 {
                    // Dense: up to 300 events in a block, sorted by offset.
                    let count = rng.below(300) as usize;
                    let mut at = 0u32;
                    for k in 0..count {
                        at = (at + rng.below(1 + (2 * n / count.max(1)) as u64) as u32).min(n as u32 - 1);
                        let _ = k;
                        events.push(at, random_event(&mut rng));
                    }
                } else {
                    for _ in 0..40 {
                        events.push(0, random_event(&mut rng));
                    }
                }
                let status = e.process(&events, &mut l[..n], &mut r[..n]);
                assert!(!status.rejected);
                telemetry.publish(&e);
                meter.publish(&e.take_meter());
                e.drain_note_ends(|_| {
                    ended += 1;
                    true
                });
                // Nobody reads the telemetry for the first half: the rings fill and records are dropped.
                if block > 300 {
                    telemetry.drain_trajectory(|_| {});
                    telemetry.drain_scope(|_, _| {});
                }
                if block % 97 == 96 {
                    e.reset();
                }
                if block % 131 == 130 {
                    e.panic();
                }
                if block % 53 == 52 {
                    e.restore(&ParamValues::default());
                }
            }
        });
        assert_eq!(used, HeapUse::NONE, "{fs} Hz: heap activity on the audio path");
        assert!(ended > 100, "the run played and ended notes");
        let m = e.take_meter();
        assert_eq!((m.solver_faults, m.output_faults, m.rejected_calls), (0, 0, 0));
        assert!(m.steals > 0 && telemetry.dropped().1 > 0, "steals and telemetry pressure were part of the run");
        assert!(l.iter().chain(r.iter()).all(|x| x.is_finite() && x.abs() <= 0.99));
    }
}

#[test]
fn faults_rejections_and_overflows_do_not_allocate_either() {
    let v = patch(Model::Thomas, Mode::Orbit);
    let mut e = Engine::new(PrepareSpec { sample_rate: 48_000.0, max_block: 512 }, &v).unwrap();
    let mut events = EventBuffer::new();
    let mut overflow = EventBuffer::new();
    let mut disorder = EventBuffer::new();
    let (mut l, mut r) = (vec![0.0f32; 512], vec![0.0f32; 512]);
    let on = |key: u8, id: i32| EventKind::NoteOn { origin: Origin::Native, channel: 0, key, note_id: id, velocity: 1.0 };
    let (_, used) = guarded(|| {
        // A solver fault and its fade.
        events.clear();
        for k in 0..8 {
            events.push(0, on(40 + k, k as i32));
        }
        e.process(&events, &mut l, &mut r);
        e.bank_mut().poison(3);
        events.clear();
        e.process(&events, &mut l, &mut r);
        // A burst that exhausts the residual pool.
        for k in 0..40 {
            events.push(1, on(50 + k, 100 + k as i32));
        }
        e.process(&events, &mut l, &mut r);
        // More events than the budget (the buffer refuses to grow), then offsets out of order.
        for _ in 0..MAX_EVENTS + 10 {
            overflow.push(0, EventKind::Param { id: P::Rate, plain: 2.0 });
        }
        assert!(e.process(&overflow, &mut l, &mut r).rejected);
        disorder.push(9, on(60, 1));
        disorder.push(8, on(61, 2));
        assert!(e.process(&disorder, &mut l, &mut r).rejected);
        // The ledger filled to the brim and over.
        for round in 0..=(LEDGER_CAPACITY / 512) {
            events.clear();
            for k in 0..512 {
                events.push(0, on((k % 128) as u8, (round * 512 + k) as i32));
            }
            e.process(&events, &mut l, &mut r);
        }
        // Nobody collects the ended notes: the queue drops its oldest, without growing.
        for _ in 0..6 {
            e.process(&events, &mut l, &mut r);
        }
    });
    assert_eq!(used, HeapUse::NONE);
    let m = e.take_meter();
    assert_eq!(m.solver_faults, 1);
    assert!(m.residual_evictions > 0 && m.rejected_calls == 2 && m.ledger_overflows >= 1 && m.note_ends_dropped > 0, "{m:?}");
    assert!(l.iter().chain(r.iter()).all(|x| x.is_finite()));
}

#[test]
fn work_per_tick_is_bounded_by_four_steps_whatever_is_asked() {
    // The plan never exceeds four steps, none longer than h_max, for any request.
    let mut rng = Rng(1);
    for m in Model::ALL {
        for _ in 0..200_000 {
            let requested = match rng.below(8) {
                0 => f64::INFINITY,
                1 => f64::NAN,
                2 => -rng.unit(),
                3 => rng.unit() * 1.0e12,
                _ => rng.unit() * 8.0 * m.h_max(),
            };
            let p = StepPlan::new(m, requested);
            assert!(p.steps <= 4 && p.h <= m.h_max() * (1.0 + 1e-15) && p.advance <= 4.0 * m.h_max(), "{m:?} {requested}: {p:?}");
            assert!(p.h.is_finite() && p.advance.is_finite());
        }
    }
    // Through the engine: the highest keys bent up at Rate 4 at the lowest sample rate ask for the
    // most; every voice reports the cap and advances exactly 4·h_max per tick.
    for model in Model::ALL {
        let v = patch(model, Mode::Orbit).with(P::Rate, 4.0);
        let mut e = Engine::new(PrepareSpec { sample_rate: 32_000.0, max_block: 64 }, &v).unwrap();
        let mut events = EventBuffer::new();
        for k in 0..8 {
            events.push(0, EventKind::NoteOn { origin: Origin::Midi, channel: 0, key: 120 + k, note_id: -1, velocity: 1.0 });
        }
        events.push(0, EventKind::PitchBend { channel: 0, value: 1.0 });
        let (mut l, mut r) = ([0.0f32; 64], [0.0f32; 64]);
        for _ in 0..200 {
            e.process(&events, &mut l, &mut r);
            events.clear();
            for voice in e.bank().voices.iter() {
                assert!(voice.capped() && voice.advanced() == 4.0 * model.h_max(), "{model:?}");
            }
        }
        let m = e.take_meter();
        assert_eq!((m.capped_voices, m.solver_faults), (8, 0));
        assert_eq!(m.speed as f64, 4.0 * model.h_max() * 64_000.0);
    }
}

#[test]
fn nothing_goes_subnormal_when_a_system_rests_or_a_control_is_tiny() {
    // Lorenz at ρ = 20 comes to rest: the DC blockers decay towards zero for a minute.
    let v = patch(Model::Lorenz, Mode::Orbit).with(P::Dynamics, 0.0);
    let mut e = Engine::new(PrepareSpec { sample_rate: 48_000.0, max_block: 4096 }, &v).unwrap();
    let mut events = EventBuffer::new();
    for k in 0..8 {
        events.push(0, EventKind::NoteOn { origin: Origin::Midi, channel: 0, key: 36 + 5 * k, note_id: -1, velocity: 1.0 });
    }
    let (mut l, mut r) = (vec![0.0f32; 4096], vec![0.0f32; 4096]);
    let mut slowest = 0.0f64;
    let mut usual = f64::INFINITY;
    for block in 0..700 {
        let start = std::time::Instant::now();
        e.process(&events, &mut l, &mut r);
        let took = start.elapsed().as_secs_f64();
        events.clear();
        assert!(!e.bank().has_subnormal(), "block {block}: a DC blocker holds a subnormal number");
        assert!(l.iter().chain(r.iter()).all(|x| !x.is_subnormal()), "block {block}: a subnormal output sample");
        if block > 5 {
            usual = usual.min(took);
            slowest = slowest.max(took);
        }
    }
    assert_eq!(e.active_voices(), 8);
    assert!(l.iter().chain(r.iter()).all(|x| *x == 0.0), "at rest the output is exactly zero");
    println!(
        "blocks of 4096 frames while eight Lorenz voices come to rest: fastest {:.0} µs, slowest {:.0} µs",
        usual * 1e6,
        slowest * 1e6
    );
    // Tiny control values are zero at admission, so they cannot seed subnormal arithmetic.
    let mut e = Engine::new(PrepareSpec { sample_rate: 48_000.0, max_block: 64 }, &ParamValues::default()).unwrap();
    for id in [P::Influence, P::Width, P::Sustain, P::Velocity, P::Projection, P::Dynamics] {
        e.set_param(id, 1.0e-300);
        assert_eq!(e.values().get(id).to_bits(), 0f64.to_bits(), "{id:?}");
    }
    events.push(0, EventKind::NoteOn { origin: Origin::Midi, channel: 0, key: 60, note_id: -1, velocity: 1.0e-40 });
    e.process(&events, &mut l[..64], &mut r[..64]);
    assert!(l[..64].iter().all(|x| !x.is_subnormal()));
}

/// The files of the audio path contain no lock, no I/O, no formatting and no
/// explicit panic outside their tests. (The counting allocator would catch
/// most of these at run time; this catches the ones on paths the tests above
/// do not reach.)
#[test]
fn audio_path_sources_use_no_locks_io_formatting_or_panics() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let files = [
        "engine.rs",
        "voice.rs",
        "integrator.rs",
        "projection.rs",
        "oscillator.rs",
        "resample.rs",
        "envelope.rs",
        "trig.rs",
        "dynamics/mod.rs",
        "dynamics/lorenz.rs",
        "dynamics/rossler.rs",
        "dynamics/thomas.rs",
    ];
    let forbidden = [
        "Mutex",
        "RwLock",
        "Condvar",
        "try_lock",
        "println!",
        "eprintln!",
        "print!(",
        "dbg!(",
        "std::fs",
        "std::io",
        "std::net",
        "thread::",
        "panic!(",
        "unreachable!(",
        "todo!(",
        "unimplemented!(",
        ".unwrap()",
        ".expect(",
        "assert!(",
        "assert_eq!(",
        "Arc<",
        "Rc<",
        "Box::new(",
        "vec![",
        "String::",
        "to_owned()",
        "to_string()",
    ];
    for file in files {
        let text = std::fs::read_to_string(root.join(file)).unwrap();
        let code = text.split("#[cfg(test)]").next().unwrap();
        // Preparation (`Engine::new`, `VoiceBank::new`, the error's Display) is off the audio
        // thread and marked so; everything else must be clean.
        for (n, line) in code.lines().enumerate() {
            let line = line.trim();
            if line.starts_with("//") {
                continue;
            }
            for word in forbidden {
                if line.contains(word) {
                    let allowed = (file == "engine.rs"
                        && (line.contains("Box::new(WarmTables") || line.contains("Box::new([") || line.contains("write!(f")))
                        || (file == "voice.rs" && (line.contains("vec![EMPTY; LEDGER_CAPACITY]") || line.contains("debug_assert!")))
                        || line.contains("debug_assert!");
                    assert!(allowed, "{file}:{}: `{word}` on the audio path: {line}", n + 1);
                }
            }
        }
    }
}
