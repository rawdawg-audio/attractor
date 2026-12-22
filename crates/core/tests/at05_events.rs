//! AT-05 — the event timeline: sample accuracy, partition invariance,
//! ordering, the zero-frame flush and the rejection of malformed calls.

mod common;

use at_core::analysis::{render_into, Rng, Stereo, Timeline};
use at_core::dynamics::{Mode, Model};
use at_core::engine::Engine;
use at_core::midi::{EventBuffer, EventKind, NoteAddr, Origin, MAX_EVENTS};
use at_core::params::{ParamId as P, DESCRIPTORS};
use at_core::voice::NoteEnd;
use common::{engine, patch, PARTITIONS, RATES};

fn midi_on(channel: u8, key: u8, velocity: f32) -> EventKind {
    EventKind::NoteOn { origin: Origin::Midi, channel, key, note_id: -1, velocity }
}

/// A dense admissible performance: MIDI and native notes on several
/// channels, more notes than voices, bends, pedals, channel mode messages
/// and automation of every parameter, latched ones included.
fn performance(seed: u64, frames: u64) -> Timeline {
    let mut rng = Rng(seed);
    let mut t = Timeline::new();
    let mut id = 0i32;
    let mut at = 0u64;
    while at < frames * 4 / 5 {
        at += rng.below(120);
        let channel = rng.below(3) as u8;
        let key = 30 + rng.below(70) as u8;
        match rng.below(24) {
            0..=6 => {
                t.note(at, 200 + rng.below(6000), channel, key, rng.range(0.1, 1.0) as f32);
            }
            7..=11 => {
                id += 1;
                t.note_id(at, 200 + rng.below(6000), channel, key, id, rng.range(0.1, 1.0) as f32);
            }
            12 => {
                t.at(at, EventKind::PitchBend { channel, value: rng.range(-1.0, 1.0) as f32 });
            }
            13 => {
                t.at(at, EventKind::Sustain { channel, down: rng.below(2) == 0 });
            }
            14 => {
                let kind = match rng.below(5) {
                    0 => EventKind::AllNotesOff { channel },
                    1 => EventKind::AllSoundOff { channel },
                    2 => EventKind::ResetControllers { channel },
                    3 => EventKind::NoteChoke { addr: NoteAddr { channel: -1, key: key as i16, note_id: -1 } },
                    _ => EventKind::NoteOff { origin: Origin::Native, addr: NoteAddr { channel: channel as i16, key: -1, note_id: -1 } },
                };
                t.at(at, kind);
            }
            _ => {
                let d = &DESCRIPTORS[rng.below(DESCRIPTORS.len() as u64) as usize];
                t.param(at, d.id, d.to_plain(rng.unit()));
            }
        }
    }
    // Let everything go before the end, so the tail is part of the comparison.
    t.at(frames * 4 / 5, EventKind::NoteOff { origin: Origin::Native, addr: NoteAddr::ALL });
    t.at(frames * 4 / 5, EventKind::NoteOff { origin: Origin::Midi, addr: NoteAddr::ALL });
    for c in 0..3 {
        t.at(frames * 4 / 5, EventKind::Sustain { channel: c, down: false });
    }
    t
}

fn ends(log: &at_core::analysis::RenderLog) -> Vec<(u64, NoteEnd)> {
    // Within one call the offsets are exact; across partitions the absolute frame must agree.
    log.note_ends.iter().map(|(at, e)| (*at, NoteEnd { offset: 0, ..*e })).collect()
}

#[test]
fn output_is_bit_identical_for_every_block_partition_at_every_named_rate() {
    for (i, fs) in RATES.iter().enumerate() {
        let frames = (*fs * 0.6) as usize;
        let v = patch(Model::ALL[i % 3], Mode::ALL[i % 2]).with(P::Release, 120.0).with(P::Attack, 3.0);
        let mut timeline = performance(40 + i as u64, frames as u64);
        assert!(timeline.len() > 100);
        let mut e = engine(*fs, &v);
        let (reference, log) = render_into(&mut e, &mut timeline, frames, &[frames]);
        let reference_ends = ends(&log);
        assert!(reference.peak() > 0.01 && reference_ends.len() > 10, "{fs}: the performance sounds and notes end");
        assert_eq!((log.last.solver_faults, log.last.rejected_calls, log.last.malformed_events), (0, 0, 0));
        assert!(log.last.steals > 0, "{fs}: the performance steals voices");
        let mut rng = Rng(7 + i as u64);
        let random: Vec<usize> = (0..97).map(|_| 1 + rng.below(1500) as usize).collect();
        let mut partitions: Vec<&[usize]> = PARTITIONS.to_vec();
        partitions.push(&random);
        // Size 1 at the highest rates is slow and adds nothing the lower rates do not cover.
        for partition in partitions.iter().filter(|p| *fs <= 96_000.0 || p[0] != 1 || p.len() > 1) {
            let mut e = engine(*fs, &v);
            let (got, log) = render_into(&mut e, &mut timeline, frames, partition);
            assert!(got.bit_equal(&reference), "{fs} Hz, partition {:?}: the audio differs", &partition[..partition.len().min(8)]);
            assert_eq!(ends(&log), reference_ends, "{fs} Hz, partition {:?}: note ends differ", &partition[..partition.len().min(8)]);
        }
    }
}

#[test]
fn shifting_the_timeline_shifts_the_output_and_nothing_else() {
    let fs = 48_000.0;
    for (model, mode) in [(Model::Lorenz, Mode::Orbit), (Model::Thomas, Mode::Tuned)] {
        let v = patch(model, mode).with(P::Release, 50.0);
        let frames = 20_000usize;
        let mut base = performance(3, 16_000);
        let (a, _) = render_into(&mut engine(fs, &v), &mut base, frames, &[512]);
        for shift in [1u64, 37, 511, 512] {
            let mut shifted = Timeline::new();
            for (at, kind) in base.events().to_vec() {
                shifted.at(at + shift, kind);
            }
            let (b, _) = render_into(&mut engine(fs, &v), &mut shifted, frames + shift as usize, &[512]);
            assert!((0..shift as usize).all(|i| b.l[i] == 0.0 && b.r[i] == 0.0), "silence before the first event");
            let moved = Stereo { l: b.l[shift as usize..].to_vec(), r: b.r[shift as usize..].to_vec() };
            assert!(moved.bit_equal(&a), "{model:?} {mode:?}: a shift of {shift} frames is not a pure delay");
        }
    }
}

#[test]
fn events_take_effect_at_their_frame_not_at_the_block_boundary() {
    let fs = 48_000.0;
    let v = patch(Model::Rossler, Mode::Tuned).with(P::Influence, 0.0).with(P::Sustain, 1.0).with(P::Attack, 2.0);
    let render = |timeline: &mut Timeline| render_into(&mut engine(fs, &v), timeline, 8192, &[4096]).0;
    let base = |t: &mut Timeline| {
        t.at(0, midi_on(0, 69, 1.0));
    };
    let mut plain = Timeline::new();
    base(&mut plain);
    let reference = render(&mut plain);
    // Each event, at a frame in the middle of a block, changes the output from that frame and not before.
    let cases: [(&str, EventKind); 6] = [
        ("output automation", EventKind::Param { id: P::OutputDb, plain: 0.0 }),
        ("influence automation", EventKind::Param { id: P::Influence, plain: 1.0 }),
        ("pitch bend", EventKind::PitchBend { channel: 0, value: 1.0 }),
        ("note off", EventKind::NoteOff { origin: Origin::Midi, addr: NoteAddr::key(0, 69) }),
        ("all sound off", EventKind::AllSoundOff { channel: 0 }),
        ("second note", midi_on(0, 76, 1.0)),
    ];
    for (name, kind) in cases {
        for at in [1000u64, 1001, 2777] {
            let mut t = Timeline::new();
            base(&mut t);
            t.at(at, kind);
            let got = render(&mut t);
            let first = (0..8192).find(|i| got.l[*i] != reference.l[*i] || got.r[*i] != reference.r[*i]).unwrap_or(usize::MAX);
            // Causal: never before its own frame. Prompt: within a millisecond (a glide's first
            // steps can be below the resolution of the 32-bit output for a few frames).
            assert!(first > at as usize && first <= at as usize + 40, "{name} at {at}: the output first differs at {first}");
        }
    }
    // The last frame of a block is a valid offset.
    let mut e = engine(fs, &v);
    let mut b = EventBuffer::new();
    b.push(63, midi_on(0, 60, 1.0));
    let (mut l, mut r) = ([0.0f32; 64], [0.0f32; 64]);
    assert!(!e.process(&b, &mut l, &mut r).rejected);
    assert_eq!(e.active_voices(), 1);
    // An offset equal to the block length is the first frame of the next call: admitted, applied
    // after this call's last frame, and bit-identical to sending it as offset 0 of the next call.
    let two_calls = |at_end: bool| -> (Vec<f32>, Vec<u32>) {
        let mut e = engine(fs, &v);
        let mut b = EventBuffer::new();
        let (mut l, mut r) = (vec![0.0f32; 512], vec![0.0f32; 512]);
        b.push(0, EventKind::note_on(0, 60, 7, 1.0).unwrap());
        if at_end {
            b.push(256, EventKind::note_on(0, 67, 8, 1.0).unwrap());
            b.push(256, EventKind::note_choke(0, 60, 7).unwrap());
        }
        assert!(!e.process(&b, &mut l[..256], &mut r[..256]).rejected, "an offset at the block length is admitted");
        let mut ends = Vec::new();
        e.drain_note_ends(|end| {
            ends.push(end.offset);
            true
        });
        b.clear();
        if !at_end {
            b.push(0, EventKind::note_on(0, 67, 8, 1.0).unwrap());
            b.push(0, EventKind::note_choke(0, 60, 7).unwrap());
        }
        e.process(&b, &mut l[256..], &mut r[256..]);
        e.drain_note_ends(|end| {
            ends.push(256 + end.offset);
            true
        });
        (l, ends)
    };
    let (at_end, ends_at_end) = two_calls(true);
    let (at_start, ends_at_start) = two_calls(false);
    assert_eq!(at_end, at_start, "offset == frames is offset 0 of the next call");
    assert_eq!(
        (ends_at_end, ends_at_start),
        (vec![255], vec![256]),
        "an end at the block's edge is stamped inside the block it was reported in"
    );
}

#[test]
fn events_on_one_frame_apply_in_order() {
    let fs = 48_000.0;
    let v = patch(Model::Rossler, Mode::Tuned);
    let run = |events: &[EventKind]| -> Engine {
        let mut e = engine(fs, &v);
        let mut b = EventBuffer::new();
        for k in events {
            b.push(5, *k);
        }
        let (mut l, mut r) = ([0.0f32; 64], [0.0f32; 64]);
        e.process(&b, &mut l, &mut r);
        e
    };
    let lorenz = EventKind::Param { id: P::Model, plain: 0.0 };
    let orbit = EventKind::Param { id: P::Mode, plain: 0.0 };
    let on = midi_on(0, 60, 1.0);
    // Automation before the note on the same frame: the note is latched with the new model and mode.
    let e = run(&[lorenz, orbit, on]);
    assert_eq!((e.bank().voices[0].model, e.bank().voices[0].mode), (Model::Lorenz, Mode::Orbit));
    // The note first: it keeps what was there; the patch has changed for the next note.
    let e = run(&[on, lorenz, orbit]);
    assert_eq!((e.bank().voices[0].model, e.bank().voices[0].mode), (Model::Rossler, Mode::Tuned));
    assert_eq!((e.values().model(), e.values().mode()), (Model::Lorenz, Mode::Orbit));
    // On then off on one frame: a note that was pressed and let go (released from amplitude 0: it ended).
    let mut e = run(&[on, EventKind::NoteOff { origin: Origin::Midi, addr: NoteAddr::key(0, 60) }]);
    assert_eq!(e.active_voices(), 0);
    let mut ended = 0;
    e.drain_note_ends(|end| {
        assert_eq!((end.offset, end.key), (5, 60));
        ended += 1;
        true
    });
    assert_eq!(ended, 1);
    // Off then on: the off has nothing to end, the note sounds.
    assert_eq!(run(&[EventKind::NoteOff { origin: Origin::Midi, addr: NoteAddr::key(0, 60) }, on]).active_voices(), 1);
    // Seed before the note: the note starts from the new seed's state.
    let a = run(&[EventKind::Param { id: P::Seed, plain: 5.0 }, on]);
    let b = run(&[on, EventKind::Param { id: P::Seed, plain: 5.0 }]);
    let c = engine(fs, &v.with(P::Seed, 5.0));
    assert_eq!(a.values().seed(), 5);
    let start = |e: &Engine, seed: u16| e.warm().state(Model::Rossler, at_core::seed::warm_index(seed, 0, 60, 0));
    assert_ne!(start(&c, 5), start(&c, 2026));
    assert_ne!(a.bank().voices[0].state(), b.bank().voices[0].state(), "the two orders start on different warm states");
}

#[test]
fn a_zero_frame_call_is_a_parameter_flush_and_nothing_else() {
    let fs = 48_000.0;
    let v = patch(Model::Thomas, Mode::Orbit);
    let mut flushed = engine(fs, &v);
    let mut direct = engine(fs, &v);
    let mut b = EventBuffer::new();
    let (mut l, mut r) = (vec![0.0f32; 4096], vec![0.0f32; 4096]);
    let (mut l2, mut r2) = (vec![0.0f32; 4096], vec![0.0f32; 4096]);
    b.push(0, midi_on(0, 57, 1.0));
    flushed.process(&b, &mut l[..1000], &mut r[..1000]);
    direct.process(&b, &mut l2[..1000], &mut r2[..1000]);
    // A flush between two blocks: automation in order (the last value of a parameter wins), with a
    // note-on and a pedal in it that must be ignored.
    b.clear();
    b.push(0, EventKind::Param { id: P::Width, plain: 0.1 });
    b.push(0, midi_on(0, 90, 1.0));
    b.push(7, EventKind::Param { id: P::Width, plain: 1.0 });
    b.push(7, EventKind::Sustain { channel: 0, down: true });
    b.push(9, EventKind::Param { id: P::OutputDb, plain: 3.0 });
    let status = flushed.process(&b, &mut [], &mut []);
    assert!(!status.rejected && status.silent);
    assert_eq!((flushed.values().get(P::Width), flushed.values().get(P::OutputDb)), (1.0, 3.0), "visible to a state query at once");
    assert_eq!(flushed.active_voices(), 1, "no note was started by the flush");
    assert_eq!(flushed.take_meter().flush_ignored, 2, "the note-on and the pedal were ignored, and that is counted");
    assert!(!flushed.bank().sustain_down(0));
    // The same values as ordinary automation on the first frame of the next block.
    b.clear();
    flushed.process(&b, &mut l[1000..], &mut r[1000..]);
    b.push(0, EventKind::Param { id: P::Width, plain: 1.0 });
    b.push(0, EventKind::Param { id: P::OutputDb, plain: 3.0 });
    direct.process(&b, &mut l2[1000..], &mut r2[1000..]);
    assert!(l == l2 && r == r2, "a flush is the automation at the next rendered frame: no time passed in between");
    // A flush of nothing is nothing.
    b.clear();
    let before = *flushed.values();
    flushed.process(&b, &mut [], &mut []);
    assert_eq!(*flushed.values(), before);
}

#[test]
fn a_malformed_call_is_rejected_as_a_whole_and_the_next_one_plays() {
    let fs = 48_000.0;
    let v = patch(Model::Rossler, Mode::Tuned);
    let filled = |e: &mut Engine| {
        let mut b = EventBuffer::new();
        b.push(0, EventKind::note_on(0, 60, 1, 1.0).unwrap());
        b.push(0, EventKind::note_on(1, 64, 2, 1.0).unwrap());
        b.push(0, EventKind::Sustain { channel: 0, down: true });
        b.push(0, EventKind::PitchBend { channel: 1, value: 1.0 });
        let (mut l, mut r) = ([0.0f32; 512], [0.0f32; 512]);
        e.process(&b, &mut l, &mut r);
        e.drain_note_ends(|_| true);
        assert_eq!(e.active_voices(), 2);
    };
    let bad_calls: [(&str, Box<dyn Fn(&mut EventBuffer)>); 4] = [
        (
            "offsets that go backwards",
            Box::new(|b| {
                b.push(10, EventKind::Param { id: P::Width, plain: 1.0 });
                b.push(9, EventKind::Param { id: P::Rate, plain: 4.0 });
            }),
        ),
        (
            "an offset past the block length",
            Box::new(|b| {
                b.push(3, EventKind::Param { id: P::Width, plain: 1.0 });
                b.push(257, EventKind::Param { id: P::Rate, plain: 4.0 });
            }),
        ),
        ("an offset far outside", Box::new(|b| b.push(u32::MAX, EventKind::Param { id: P::Width, plain: 1.0 }))),
        (
            "more events than the budget",
            Box::new(|b| {
                for _ in 0..=MAX_EVENTS {
                    b.push(0, EventKind::Param { id: P::Width, plain: 1.0 });
                }
            }),
        ),
    ];
    for (name, fill) in bad_calls.iter() {
        let mut e = engine(fs, &v);
        filled(&mut e);
        let mut b = EventBuffer::new();
        fill(&mut b);
        let (mut l, mut r) = ([0.5f32; 256], [0.5f32; 256]);
        let status = e.process(&b, &mut l, &mut r);
        assert!(status.rejected && status.silent, "{name}");
        assert!(l.iter().chain(r.iter()).all(|x| *x == 0.0), "{name}: the output is exact silence, whatever the buffers held");
        assert_eq!(*e.values(), v, "{name}: none of the call's automation was applied");
        assert_eq!(
            (e.active_voices(), e.bank().held_notes(), e.bank().sustain_down(0)),
            (0, 0, false),
            "{name}: notes and pedals are dropped"
        );
        let mut ended = Vec::new();
        e.drain_note_ends(|end| {
            ended.push(end.note_id);
            true
        });
        ended.sort();
        assert_eq!(ended, vec![1, 2], "{name}: the dropped notes are reported as ended");
        let m = e.take_meter();
        assert_eq!((m.rejected_calls, m.solver_faults), (1, 0), "{name}");
        // The next valid call is an ordinary one: same audio as on an engine that never saw the bad call.
        let mut fresh = engine(fs, &v);
        let mut b = EventBuffer::new();
        b.push(17, EventKind::note_on(0, 67, 9, 0.8).unwrap());
        let (mut fl, mut fr) = ([0.0f32; 256], [0.0f32; 256]);
        fresh.process(&b, &mut fl, &mut fr);
        e.process(&b, &mut l, &mut r);
        // (The note-on serial differs, so the start state may: compare what must be equal.)
        assert_eq!((e.active_voices(), e.take_meter().rejected_calls), (1, 1), "{name}");
        assert!(l.iter().any(|x| *x != 0.0) && fl.iter().any(|x| *x != 0.0), "{name}: the next call sounds");
        assert!((0..17).all(|i| l[i] == 0.0), "{name}: bend and decimator history were cleared, nothing leaks into the next call");
    }
    // A rejected zero-frame call (over budget) is rejected too.
    let mut e = engine(fs, &v);
    filled(&mut e);
    let mut b = EventBuffer::new();
    for _ in 0..=MAX_EVENTS {
        b.push(0, EventKind::Param { id: P::Width, plain: 1.0 });
    }
    assert!(e.process(&b, &mut [], &mut []).rejected);
    assert_eq!((*e.values(), e.active_voices()), (v, 0));
}

#[test]
fn malformed_single_events_are_dropped_and_counted_without_rejecting_the_call() {
    let fs = 48_000.0;
    let v = patch(Model::Rossler, Mode::Tuned);
    let mut e = engine(fs, &v);
    let mut b = EventBuffer::new();
    b.push(0, EventKind::NoteOn { origin: Origin::Midi, channel: 16, key: 60, note_id: -1, velocity: 1.0 });
    b.push(0, EventKind::NoteOn { origin: Origin::Midi, channel: 0, key: 128, note_id: -1, velocity: 1.0 });
    b.push(0, EventKind::NoteOn { origin: Origin::Native, channel: 0, key: 60, note_id: -5, velocity: 1.0 });
    b.push(0, EventKind::NoteOn { origin: Origin::Midi, channel: 0, key: 60, note_id: -1, velocity: f32::NAN });
    b.push(1, EventKind::PitchBend { channel: 0, value: f32::INFINITY });
    b.push(1, EventKind::Sustain { channel: 200, down: true });
    b.push(2, EventKind::NoteOff { origin: Origin::Midi, addr: NoteAddr { channel: 99, key: 3, note_id: -1 } });
    b.push(2, EventKind::Param { id: P::Rate, plain: f64::NAN });
    b.push(2, EventKind::Param { id: P::Rate, plain: 1.0e9 });
    b.push(3, midi_on(0, 62, 1.0));
    b.push_checked(4, EventKind::note_on(0, 300, -1, 1.0));
    b.push_checked(4, EventKind::param(P::Width, f64::INFINITY));
    b.count_malformed();
    let (mut l, mut r) = ([0.0f32; 256], [0.0f32; 256]);
    let status = e.process(&b, &mut l, &mut r);
    assert!(!status.rejected, "bad events do not make a bad call");
    assert_eq!(e.active_voices(), 1, "the one good note plays");
    assert_eq!(e.bank().voices[0].key, 62);
    assert_eq!(e.values().get(P::Rate), 4.0, "finite out-of-range automation is clamped; NaN is ignored");
    let m = e.take_meter();
    assert_eq!(m.malformed_events, 7 + 3, "seven malformed events in the buffer, three counted while filling it");
    assert!(l.iter().all(|x| x.is_finite()));
}

#[test]
fn reset_and_reactivation_replay_identically() {
    let fs = 44_100.0;
    let v = patch(Model::Lorenz, Mode::Orbit).with(P::Release, 40.0);
    let frames = 20_000;
    let mut timeline = performance(77, frames as u64);
    let mut e = engine(fs, &v);
    let (first, _) = render_into(&mut e, &mut timeline, frames, &[256]);
    // Half way through another pass, reset: voices, bends, serial and filter history are gone.
    let (_, _) = render_into(&mut e, &mut performance(78, 9000), 9000, &[100]);
    e.reset();
    // The patch may have been automated by the performance: put it back, as a host would with a state load.
    e.restore(&v);
    e.reset();
    let (second, _) = render_into(&mut e, &mut timeline, frames, &[777]);
    assert!(second.bit_equal(&first), "after a reset the same timeline is the same audio");
    // A newly prepared engine (reactivation) gives it too.
    let (third, _) = render_into(&mut engine(fs, &v), &mut timeline, frames, &[4096]);
    assert!(third.bit_equal(&first));
    // And the seed is what makes it so: another seed, another performance.
    let (other, _) = render_into(&mut engine(fs, &v.with(P::Seed, 1.0)), &mut performance(77, frames as u64), frames, &[256]);
    assert!(!other.bit_equal(&first));
}
