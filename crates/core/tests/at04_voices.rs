//! AT-04 — voices, note ownership and lifecycles on the production engine.

mod common;

use at_core::analysis::Rng;
use at_core::dynamics::{Mode, Model};
use at_core::engine::{release_tail_frames, Engine, Tail};
use at_core::envelope::Stage;
use at_core::midi::{decode_midi1, EventBuffer, EventKind, NoteAddr, Origin};
use at_core::params::{ParamId as P, ParamValues};
use at_core::voice::{NoteEnd, LEDGER_CAPACITY, MAX_VOICES, RESIDUALS};
use common::{engine, patch};
use std::collections::BTreeMap;

const FS: f64 = 48_000.0;

/// An engine with a clock, an event buffer and a record of ended notes.
struct Rig {
    e: Engine,
    buffer: EventBuffer,
    /// Ended notes with the absolute frame each ended at.
    ends: Vec<(u64, NoteEnd)>,
    now: u64,
    l: Vec<f32>,
    r: Vec<f32>,
}

fn midi_on(channel: u8, key: u8) -> EventKind {
    EventKind::NoteOn { origin: Origin::Midi, channel, key, note_id: -1, velocity: 1.0 }
}
fn midi_off(channel: u8, key: u8) -> EventKind {
    EventKind::NoteOff { origin: Origin::Midi, addr: NoteAddr::key(channel, key) }
}
fn native_on(channel: u8, key: u8, id: i32) -> EventKind {
    EventKind::NoteOn { origin: Origin::Native, channel, key, note_id: id, velocity: 1.0 }
}
fn native_off(channel: i16, key: i16, id: i32) -> EventKind {
    EventKind::NoteOff { origin: Origin::Native, addr: NoteAddr { channel, key, note_id: id } }
}

impl Rig {
    fn new(v: &ParamValues) -> Rig {
        Rig { e: engine(FS, v), buffer: EventBuffer::new(), ends: Vec::new(), now: 0, l: Vec::new(), r: Vec::new() }
    }

    /// Applies `events` at the current frame and renders `frames` frames.
    fn play(&mut self, events: &[EventKind], frames: usize) -> &mut Self {
        self.buffer.clear();
        for e in events {
            self.buffer.push(0, *e);
        }
        let start = self.l.len();
        self.l.resize(start + frames, 0.0);
        self.r.resize(start + frames, 0.0);
        let status = self.e.process(&self.buffer, &mut self.l[start..], &mut self.r[start..]);
        assert!(!status.rejected);
        let now = self.now;
        let ends = &mut self.ends;
        self.e.drain_note_ends(|end| {
            ends.push((now + end.offset as u64, *end));
            true
        });
        self.now += frames as u64;
        self
    }

    fn run(&mut self, frames: usize) -> &mut Self {
        self.play(&[], frames)
    }

    fn voices(&self) -> usize {
        self.e.active_voices()
    }

    /// Keys of the sounding voices that are not releasing, sorted.
    fn held_keys(&self) -> Vec<u8> {
        let mut k: Vec<u8> =
            self.e.bank().voices.iter().filter(|v| !v.is_idle() && v.env.stage() != Stage::Release).map(|v| v.key).collect();
        k.sort();
        k
    }

    fn ended_keys(&self) -> Vec<u8> {
        self.ends.iter().map(|(_, e)| e.key).collect()
    }

    fn peak_of_last(&self, frames: usize) -> f32 {
        let n = self.l.len();
        self.l[n - frames..].iter().chain(self.r[n - frames..].iter()).fold(0.0f32, |a, b| a.max(b.abs()))
    }
}

/// Short envelope times so lifecycles fit in a few thousand frames.
fn quick() -> ParamValues {
    patch(Model::Rossler, Mode::Tuned).with(P::Attack, 2.0).with(P::Decay, 2.0).with(P::Sustain, 1.0).with(P::Release, 10.0)
}

#[test]
fn polyphony_grows_to_eight_and_the_ninth_note_steals_the_oldest() {
    let mut rig = Rig::new(&quick());
    for n in 1..=MAX_VOICES {
        rig.play(&[midi_on(0, 40 + n as u8)], 64);
        assert_eq!(rig.voices(), n);
        assert_eq!(rig.e.bank().voices[n - 1].key, 40 + n as u8, "notes take the lowest free slot");
    }
    assert_eq!(rig.e.take_meter().steals, 0);
    // The ninth: the oldest voice (slot 0, key 41) gives way; its sound fades in a residual
    // for 32 internal samples (16 frames) and then its note is reported as ended.
    rig.play(&[midi_on(0, 60)], 8);
    assert_eq!((rig.voices(), rig.e.bank().active_residuals()), (8, 1));
    assert_eq!(rig.e.bank().voices[0].key, 60, "the new note took the stolen slot");
    assert!(rig.ends.is_empty(), "the stolen note has not ended yet: it is still fading");
    rig.run(8);
    assert_eq!(rig.e.bank().active_residuals(), 0);
    assert_eq!(rig.ends.len(), 1);
    let (at, end) = rig.ends[0];
    assert_eq!((end.key, end.channel, end.note_id, end.origin), (41, 0, -1, Origin::Midi));
    assert_eq!(at, 8 * 64 + 15, "the fade's last (zero) sample is internal sample 31 after the steal: frame 15");
    let m = rig.e.take_meter();
    assert_eq!((m.steals, m.voices, m.residuals), (1, 8, 0));
    // The ledger still knows the stolen key (a tombstone), so nine logical notes are held.
    assert_eq!(rig.e.bank().held_notes(), 9);
    // A tombstone cannot sound again, so it does not keep the tail open: once the eight voices
    // are released the tail is finite although that key-up has not arrived.
    let mut other = Rig::new(&quick());
    let nine: Vec<EventKind> = (0..9).map(|k| midi_on(0, 41 + k)).collect();
    other.play(&nine, 64);
    assert_eq!(other.e.tail(), Tail::Infinite);
    let offs: Vec<EventKind> = (1..9).map(|k| midi_off(0, 41 + k)).collect();
    other.play(&offs, 4000);
    assert_eq!((other.voices(), other.e.bank().held_notes()), (0, 1), "one tombstone is left");
    assert_eq!(other.e.tail(), Tail::Frames(release_tail_frames(FS)), "a tombstone does not hold the tail open");
    // Its late note-off consumes the tombstone and releases nothing.
    rig.play(&[midi_off(0, 41)], 64);
    assert_eq!((rig.e.bank().held_notes(), rig.held_keys().len()), (8, 8));
}

#[test]
fn a_steal_takes_the_quietest_releasing_voice_first_with_the_lowest_slot_on_ties() {
    // A long linear release, so levels are easy to order.
    let v = quick().with(P::Release, 1000.0);
    let mut rig = Rig::new(&v);
    let ons: Vec<EventKind> = (0..8).map(|k| midi_on(0, 50 + k)).collect();
    rig.play(&ons, 1000);
    // Slots 5 and 2 are released together (equal levels), slot 6 a little later (louder).
    rig.play(&[midi_off(0, 55), midi_off(0, 52)], 2000);
    rig.play(&[midi_off(0, 56)], 100);
    let level = |rig: &Rig, slot: usize| rig.e.bank().voices[slot].env.peek(1.0);
    assert!(level(&rig, 2) == level(&rig, 5) && level(&rig, 6) > level(&rig, 5));
    rig.play(&[midi_on(0, 70)], 1);
    assert_eq!(rig.e.bank().voices[2].key, 70, "equal envelopes: the lower slot is stolen");
    rig.play(&[midi_on(0, 71)], 1);
    assert_eq!(rig.e.bank().voices[5].key, 71, "then the other quiet one");
    rig.play(&[midi_on(0, 72)], 1);
    assert_eq!(rig.e.bank().voices[6].key, 72, "then the remaining releasing voice");
    // No releasing voice left: the oldest note goes (slot 0, the first note-on).
    rig.play(&[midi_on(0, 73)], 1);
    assert_eq!(rig.e.bank().voices[0].key, 73);
    rig.play(&[midi_on(0, 74)], 1);
    assert_eq!(rig.e.bank().voices[1].key, 74, "then the next oldest");
    assert_eq!(rig.e.take_meter().steals, 5);
    // The same sequence again gives the same slots: nothing here depends on anything but the events.
    let mut again = Rig::new(&v);
    again.play(&ons, 1000).play(&[midi_off(0, 55), midi_off(0, 52)], 2000).play(&[midi_off(0, 56)], 100);
    for key in 70..=74 {
        again.play(&[midi_on(0, key)], 1);
    }
    let slots = |r: &Rig| r.e.bank().voices.iter().map(|v| v.key).collect::<Vec<_>>();
    assert_eq!(slots(&rig), slots(&again));
}

#[test]
fn repeated_keys_pair_first_in_first_out_and_a_late_off_never_releases_a_newer_note() {
    let mut rig = Rig::new(&quick().with(P::Release, 200.0));
    // Three presses of the same key: each off ends the oldest press still down.
    rig.play(&[midi_on(0, 60)], 100).play(&[midi_on(0, 60)], 100).play(&[midi_on(0, 60)], 100);
    assert_eq!(rig.voices(), 3);
    let releasing = |rig: &Rig| -> Vec<bool> { rig.e.bank().voices[..3].iter().map(|v| v.env.stage() == Stage::Release).collect() };
    rig.play(&[midi_off(0, 60)], 10);
    assert_eq!(releasing(&rig), [true, false, false]);
    rig.play(&[midi_off(0, 60)], 10);
    assert_eq!(releasing(&rig), [true, true, false]);
    rig.play(&[midi_off(0, 60)], 10);
    assert_eq!(releasing(&rig), [true, true, true]);
    // A fourth off has nothing to pair with and does nothing.
    rig.play(&[midi_off(0, 60)], 10);
    assert_eq!(rig.e.bank().held_notes(), 0);

    // A stolen press keeps its place in the queue: its off is consumed by the tombstone.
    let mut rig = Rig::new(&quick());
    rig.play(&[midi_on(0, 60)], 50);
    let fill: Vec<EventKind> = (0..7).map(|k| midi_on(0, 70 + k)).collect();
    rig.play(&fill, 50);
    // The ninth note is the same key again: it steals the first press (the oldest voice).
    rig.play(&[midi_on(0, 60)], 50);
    assert_eq!((rig.voices(), rig.e.bank().held_notes()), (8, 9));
    assert_eq!(rig.e.bank().voices[0].key, 60);
    let newer_serial = rig.e.bank().voices[0].serial;
    rig.play(&[midi_off(0, 60)], 50);
    assert_ne!(rig.e.bank().voices[0].env.stage(), Stage::Release, "the off belonged to the stolen press; the newer press still sounds");
    assert_eq!((rig.e.bank().voices[0].serial, rig.e.bank().held_notes()), (newer_serial, 8));
    rig.play(&[midi_off(0, 60)], 50);
    assert_eq!(rig.e.bank().voices[0].env.stage(), Stage::Release, "the second off is the newer press's own");
}

#[test]
fn velocity_zero_follows_each_dialect() {
    // MIDI: a note-on with velocity 0 is a note-off.
    let mut rig = Rig::new(&quick());
    rig.play(&[decode_midi1([0x90, 60, 100]).unwrap()], 500);
    assert_eq!(rig.voices(), 1);
    rig.play(&[decode_midi1([0x90, 60, 0]).unwrap()], 10);
    assert_eq!(rig.e.bank().voices[0].env.stage(), Stage::Release);
    // Native: velocity 0 is a note that sounds at the level the Velocity control leaves it.
    let mut rig = Rig::new(&quick().with(P::Velocity, 1.0));
    rig.play(&[EventKind::note_on(0, 60, 5, 0.0).unwrap()], 2000);
    assert_eq!(rig.voices(), 1);
    assert_eq!(rig.peak_of_last(2000), 0.0, "full sensitivity and velocity 0: a silent, held note");
    let mut rig = Rig::new(&quick().with(P::Velocity, 0.5));
    rig.play(&[EventKind::note_on(0, 60, 5, 0.0).unwrap()], 2000);
    let half = rig.peak_of_last(500);
    let mut full = Rig::new(&quick().with(P::Velocity, 0.5));
    full.play(&[EventKind::note_on(0, 60, 5, 1.0).unwrap()], 2000);
    assert!((half / full.peak_of_last(500) - 0.5).abs() < 1e-3, "level = (1 − s) + s·velocity");
}

#[test]
fn the_sustain_pedal_holds_its_own_channel_only() {
    let mut rig = Rig::new(&quick());
    rig.play(&[EventKind::Sustain { channel: 0, down: true }, midi_on(0, 60), midi_on(0, 64), midi_on(1, 67)], 500);
    rig.play(&[midi_off(0, 60), midi_off(1, 67)], 100);
    assert_eq!(rig.held_keys(), vec![60, 64], "channel 0's key-up is deferred; channel 1 has no pedal");
    assert!(rig.e.bank().sustain_down(0) && !rig.e.bank().sustain_down(1));
    assert_eq!(rig.e.tail(), Tail::Infinite);
    // Pedal up: the key that is already up is released; the key still down is not.
    rig.play(&[EventKind::Sustain { channel: 0, down: false }], 100);
    assert_eq!(rig.held_keys(), vec![64]);
    // A pedal on another channel changes nothing here.
    rig.play(&[EventKind::Sustain { channel: 5, down: true }, midi_off(0, 64)], 100);
    assert!(rig.held_keys().is_empty());
    rig.run(2000);
    assert_eq!(rig.voices(), 0);
    assert_eq!(rig.ended_keys().len(), 3);
    // Two pedals, one deferred key-up on each channel: lifting one pedal lets go of its own channel only.
    let mut rig = Rig::new(&quick());
    rig.play(
        &[EventKind::Sustain { channel: 0, down: true }, EventKind::Sustain { channel: 1, down: true }, midi_on(0, 60), midi_on(1, 67)],
        300,
    );
    rig.play(&[midi_off(0, 60), midi_off(1, 67)], 100);
    assert_eq!(rig.held_keys(), vec![60, 67]);
    rig.play(&[EventKind::Sustain { channel: 0, down: false }], 100);
    assert_eq!(rig.held_keys(), vec![67], "channel 1's pedal still holds its note");
    assert!(rig.e.bank().sustain_down(1));
    // A note pressed again while the pedal holds its earlier press: two voices, both held.
    let mut rig = Rig::new(&quick());
    rig.play(&[EventKind::Sustain { channel: 0, down: true }, midi_on(0, 60)], 100)
        .play(&[midi_off(0, 60)], 100)
        .play(&[midi_on(0, 60)], 100);
    assert_eq!(rig.held_keys(), vec![60, 60]);
    rig.play(&[EventKind::Sustain { channel: 0, down: false }], 10);
    assert_eq!(rig.held_keys(), vec![60], "the pedal let go of the first press only");
}

#[test]
fn a_release_during_the_attack_starts_from_where_the_envelope_is() {
    let v = quick().with(P::Attack, 100.0).with(P::Release, 50.0).with(P::Influence, 0.0);
    let mut rig = Rig::new(&v);
    rig.play(&[midi_on(0, 69)], 2400);
    // Half way up the 100 ms attack.
    let level = rig.e.bank().voices[0].env.peek(1.0);
    assert!((level - 0.5).abs() < 1e-3 && rig.e.bank().voices[0].env.stage() == Stage::Attack);
    let before = rig.peak_of_last(200);
    rig.play(&[midi_off(0, 69)], 200);
    assert_eq!(rig.e.bank().voices[0].env.stage(), Stage::Release);
    let after = rig.peak_of_last(200);
    assert!(after < before * 1.05 && after > 0.5 * before, "no jump at the release: {before} then {after}");
    // It ends after the release time (50 ms = 2400 frames) and reports the end at that frame.
    rig.run(2400);
    assert_eq!(rig.voices(), 0);
    let (at, end) = rig.ends[0];
    assert_eq!(end.key, 69);
    assert_eq!(at, 2400 + 2400, "release entered at frame 2400, 4800 internal samples long, its zero is the 4801st: frame 4800");
}

#[test]
fn native_note_ids_wildcards_and_chokes() {
    let mut rig = Rig::new(&quick());
    rig.play(&[native_on(0, 60, 10), native_on(0, 60, 11), native_on(1, 64, 12), native_on(2, 67, -1)], 200);
    // Off by ID alone (channel and key wildcards) releases exactly that note.
    rig.play(&[native_off(-1, -1, 11)], 10);
    let stages: Vec<Stage> = rig.e.bank().voices[..4].iter().map(|v| v.env.stage()).collect();
    assert_eq!(stages, vec![Stage::Sustain, Stage::Release, Stage::Sustain, Stage::Sustain]);
    // An off that names key, channel and an ID no note has falls back to an ID-less note of that key only.
    rig.play(&[native_off(2, 67, 99)], 10);
    assert_eq!(rig.e.bank().voices[3].env.stage(), Stage::Release, "the ID-less note of the key takes it");
    rig.play(&[native_off(0, 60, 99)], 10);
    assert_eq!(rig.e.bank().voices[0].env.stage(), Stage::Sustain, "never another ID's note");
    // A wildcard off is a release of everything it matches, not a panic.
    rig.play(&[native_off(-1, -1, -1)], 10);
    assert!(rig.e.bank().voices[..4].iter().all(|v| v.env.stage() == Stage::Release));
    assert_eq!(rig.voices(), 4, "released, still fading");
    // A choke by key silences that key at once and reports it.
    let mut rig = Rig::new(&quick());
    rig.play(&[native_on(0, 60, 1), native_on(0, 62, 2), native_on(3, 60, 3)], 200);
    rig.play(&[EventKind::note_choke(-1, 60, -1).unwrap()], 1);
    assert_eq!(rig.held_keys(), vec![62]);
    let mut ended: Vec<i32> = rig
        .ends
        .iter()
        .map(|(at, e)| {
            assert_eq!(*at, 200, "a choke ends the note at its own frame");
            e.note_id
        })
        .collect();
    ended.sort();
    assert_eq!(ended, vec![1, 3]);
    // A choke of everything.
    rig.play(&[EventKind::note_choke(-1, -1, -1).unwrap()], 40);
    assert_eq!((rig.voices(), rig.e.bank().held_notes()), (0, 0));
    assert_eq!(rig.peak_of_last(6), 0.0, "33 frames after a choke the decimator has drained to exact zero");
    assert_eq!(rig.ends.len(), 3);
    // Idle means drained: right after a choke nothing sounds, but the decimator still holds history.
    let mut rig = Rig::new(&quick());
    rig.play(&[native_on(0, 60, 1)], 2000);
    let mut b = EventBuffer::new();
    b.push(0, EventKind::note_choke(-1, -1, -1).unwrap());
    let (mut l, mut r) = ([0.0f32; 8], [0.0f32; 8]);
    let status = rig.e.process(&b, &mut l, &mut r);
    assert!(!status.idle && !status.silent, "eight frames after a choke the decimator is still draining");
    b.clear();
    let (mut l, mut r) = ([0.0f32; 40], [0.0f32; 40]);
    assert!(rig.e.process(&b, &mut l, &mut r).idle, "idle once the 33 frames have passed");
    // A choke reaches the residual of a stolen note too.
    let mut rig = Rig::new(&quick());
    let fill: Vec<EventKind> = (0..8).map(|k| native_on(0, 40 + k, 100 + k as i32)).collect();
    rig.play(&fill, 100);
    rig.play(&[native_on(0, 90, 200)], 2);
    assert_eq!(rig.e.bank().active_residuals(), 1);
    rig.play(&[EventKind::note_choke(0, 40, 100).unwrap()], 2);
    assert_eq!(rig.e.bank().active_residuals(), 0);
    assert_eq!(rig.ends.iter().filter(|(_, e)| e.note_id == 100).count(), 1, "the stolen note ended once, at the choke");
    rig.run(64);
    assert_eq!(rig.ends.len(), 1);
}

#[test]
fn a_key_up_only_ends_a_note_of_its_own_dialect() {
    let mut rig = Rig::new(&quick());
    rig.play(&[midi_on(0, 60), native_on(0, 60, 7)], 200);
    rig.play(&[native_off(0, 60, -1)], 10);
    let stage = |rig: &Rig, slot: usize| rig.e.bank().voices[slot].env.stage();
    assert_eq!(
        [stage(&rig, 0), stage(&rig, 1)],
        [Stage::Sustain, Stage::Release],
        "the native off took the native press, although the MIDI press is older"
    );
    rig.play(&[native_off(-1, -1, -1)], 10);
    assert_eq!(stage(&rig, 0), Stage::Sustain, "a native wildcard off leaves MIDI presses alone");
    rig.play(&[midi_off(0, 60)], 10);
    assert_eq!(stage(&rig, 0), Stage::Release);
    // Controllers and chokes are not dialect-bound.
    let mut rig = Rig::new(&quick());
    rig.play(&[midi_on(0, 60), native_on(0, 62, 7), EventKind::Sustain { channel: 0, down: true }], 100);
    rig.play(&[midi_off(0, 60), native_off(0, 62, 7)], 100);
    assert_eq!(rig.held_keys(), vec![60, 62]);
    rig.play(&[EventKind::NoteChoke { addr: NoteAddr::key(0, 60) }], 10);
    assert_eq!(rig.held_keys(), vec![62]);
}

#[test]
fn channel_mode_messages_do_what_they_say() {
    let hold = |rig: &mut Rig| {
        rig.play(
            &[EventKind::Sustain { channel: 0, down: true }, midi_on(0, 60), midi_on(0, 62), native_on(0, 64, 1), midi_on(1, 72)],
            300,
        );
        rig.play(&[midi_off(0, 60)], 50);
    };
    // CC123 All Notes Off: every note of the channel is released, the pedal-held one too, and the pedal is lifted.
    let mut rig = Rig::new(&quick());
    hold(&mut rig);
    rig.play(&[EventKind::AllNotesOff { channel: 0 }], 10);
    assert_eq!(rig.held_keys(), vec![72], "channel 1 is untouched");
    assert_eq!(rig.voices(), 4, "released, not cut");
    assert!(!rig.e.bank().sustain_down(0));
    rig.run(1200);
    assert_eq!(rig.voices(), 1);
    // CC120 All Sound Off: the channel is silent at once.
    let mut rig = Rig::new(&quick());
    hold(&mut rig);
    rig.play(&[EventKind::AllSoundOff { channel: 0 }], 1);
    assert_eq!((rig.voices(), rig.held_keys()), (1, vec![72]));
    assert_eq!(rig.ends.len(), 3);
    // CC121 Reset Controllers: bend to centre and pedal up (which releases what it held).
    let mut rig = Rig::new(&quick());
    hold(&mut rig);
    rig.play(&[EventKind::PitchBend { channel: 0, value: 1.0 }], 500);
    rig.play(&[EventKind::ResetControllers { channel: 0 }], 2000);
    assert_eq!(rig.held_keys(), vec![62, 64, 72]);
    assert!((rig.e.take_meter().hz - 523.251).abs() < 0.01, "the newest voice (C5 on channel 1) reads its own, unbent frequency");
    // A key pressed on the reset channel afterwards plays unbent.
    rig.play(&[midi_on(0, 69)], 100);
    assert!((rig.e.take_meter().hz - 440.0).abs() < 0.01, "CC121 centred channel 0's bend");
    // The decoded MIDI bytes are these events.
    assert_eq!(decode_midi1([0xB0, 123, 0]), Some(EventKind::AllNotesOff { channel: 0 }));
    assert_eq!(decode_midi1([0xB0, 120, 0]), Some(EventKind::AllSoundOff { channel: 0 }));
}

#[test]
fn reset_and_panic_leave_nothing_behind() {
    let mut rig = Rig::new(&quick());
    let busy = |rig: &mut Rig| {
        let ons: Vec<EventKind> = (0..12).map(|k| native_on(k % 3, 40 + k, k as i32)).collect();
        rig.play(&ons, 4);
        rig.play(&[EventKind::Sustain { channel: 1, down: true }, EventKind::PitchBend { channel: 2, value: -1.0 }], 4);
    };
    busy(&mut rig);
    assert!(rig.e.bank().active_residuals() > 0 && rig.voices() == 8);
    // Panic (the editor's button): everything ends now and is reported; the engine stays usable.
    rig.e.panic();
    rig.run(40);
    assert_eq!((rig.voices(), rig.e.bank().active_residuals(), rig.e.bank().held_notes()), (0, 0, 0));
    assert!(!rig.e.bank().sustain_down(1));
    let mut ids: Vec<i32> = rig.ends.iter().map(|(_, e)| e.note_id).collect();
    ids.sort();
    assert_eq!(ids, (0..12).collect::<Vec<_>>(), "every note that started ended exactly once");
    assert_eq!(rig.peak_of_last(4), 0.0);
    // Reset (the host's): the same, but silently and at once, and the note-on serial starts over.
    busy(&mut rig);
    rig.ends.clear();
    rig.e.reset();
    assert_eq!((rig.voices(), rig.e.bank().active_residuals(), rig.e.bank().held_notes(), rig.e.bank().next_serial()), (0, 0, 0, 0));
    assert!(rig.e.is_idle());
    rig.run(8);
    assert!(rig.ends.is_empty(), "a reset reports nothing: the host knows");
    assert_eq!(rig.peak_of_last(8), 0.0, "no tail after a reset");
    // Release-all (what a processing restart asks for): every key and pedal let go, nothing cut.
    let mut soft = Rig::new(&quick().with(P::Release, 100.0));
    soft.play(&[EventKind::Sustain { channel: 1, down: true }, midi_on(0, 60), native_on(1, 64, 5), midi_on(1, 67)], 500);
    soft.play(&[midi_off(1, 67)], 10);
    soft.e.release_all();
    assert_eq!((soft.voices(), soft.e.bank().held_notes(), soft.held_keys().len()), (3, 0, 0), "all three are releasing, none was cut");
    assert!(!soft.e.bank().sustain_down(1) && soft.e.bank().next_serial() == 3);
    soft.run(200);
    assert!(soft.peak_of_last(100) > 0.0, "the release is audible, not a cut");
    soft.run(6000);
    assert_eq!((soft.voices(), soft.ends.len()), (0, 3));
    // The patch survives both.
    assert_eq!(rig.e.values(), &quick());
    // After a reset the same performance sounds the same as on a fresh engine.
    let mut fresh = Rig::new(&quick());
    fresh.play(&[midi_on(0, 60)], 2000);
    let from = rig.l.len();
    rig.play(&[midi_on(0, 60)], 2000);
    assert_eq!(&rig.l[from..], &fresh.l[..], "the seed's note-on serial was reset");
}

#[test]
fn a_solver_fault_fades_five_milliseconds_and_keeps_note_ownership() {
    let v = quick().with(P::Mode, 0.0).with(P::Release, 300.0);
    let mut rig = Rig::new(&v);
    rig.play(&[midi_on(0, 60), midi_on(0, 64)], 4000);
    assert_eq!(rig.e.take_meter().solver_faults, 0);
    // The next tick of voice 0 starts from a non-finite state: the production solver refuses it.
    rig.e.bank_mut().poison(0);
    let before = rig.l.len();
    rig.run(1);
    let m = rig.e.take_meter();
    assert_eq!((m.solver_faults, m.voices, m.residuals), (1, 1, 1), "the voice ended; a residual carries its last good output");
    assert!(rig.ends.is_empty(), "the note ends when its fade does");
    // 5 ms at the internal rate is 480 samples: the residual's zero is in frame 239 after the fault.
    rig.run(238);
    assert_eq!(rig.e.bank().active_residuals(), 1);
    rig.run(1);
    assert_eq!(rig.e.bank().active_residuals(), 0);
    assert_eq!(rig.ends.len(), 1);
    assert_eq!((rig.ends[0].0, rig.ends[0].1.key), (4000 + 239, 60));
    rig.run(60);
    // No click: across the fault the output moves no faster than it did before it.
    let step = |from: usize, to: usize| (from..to).map(|i| (rig.l[i + 1] - rig.l[i]).abs()).fold(0.0f32, f32::max);
    assert!(step(before - 8, before + 260) <= 1.5 * step(before - 2000, before - 8), "a jump at the fault");
    assert!(rig.l.iter().chain(rig.r.iter()).all(|x| x.is_finite()));
    // The faulted note's key is still down in the ledger (a tombstone). A new press of the same key
    // must not be released by the old press's key-up.
    rig.play(&[midi_on(0, 60)], 100);
    rig.play(&[midi_off(0, 60)], 100);
    assert_eq!(rig.held_keys(), vec![60, 64], "the first off belonged to the faulted press");
    rig.play(&[midi_off(0, 60)], 100);
    assert_eq!(rig.held_keys(), vec![64]);
    // The slot is usable again and the new note is a normal one.
    assert_eq!(rig.e.take_meter().solver_faults, 1, "one fault, counted once");
}

#[test]
fn a_full_ledger_fails_closed_and_the_next_note_plays() {
    let mut rig = Rig::new(&quick());
    // 4096 presses that are never released: eight sound, the rest are tombstones.
    let mut pressed = 0usize;
    while pressed < LEDGER_CAPACITY {
        let batch: Vec<EventKind> = (0..256).map(|k| native_on((k % 16) as u8, (k % 128) as u8, (pressed + k) as i32)).collect();
        rig.play(&batch, 64);
        pressed += 256;
    }
    assert_eq!((rig.e.bank().held_notes(), rig.voices()), (LEDGER_CAPACITY, 8));
    assert_eq!(rig.e.take_meter().ledger_overflows, 0);
    let ended_before = rig.ends.len();
    assert_eq!(ended_before, LEDGER_CAPACITY - 8, "every stolen note was reported as ended");
    // One more: ownership can no longer be tracked. Everything is dropped and reported; this note is not played.
    rig.play(&[native_on(0, 60, 50_000)], 64);
    let m = rig.e.take_meter();
    assert_eq!((m.ledger_overflows, m.voices, m.residuals), (1, 0, 0));
    assert_eq!(rig.e.bank().held_notes(), 0);
    assert_eq!(rig.ends.len(), LEDGER_CAPACITY, "the eight that were sounding ended at the overflow");
    assert!(rig.ends.iter().all(|(_, e)| e.note_id != 50_000));
    assert_eq!(rig.peak_of_last(20), 0.0);
    // The next note-on is a normal note.
    rig.play(&[native_on(0, 60, 50_001)], 500);
    assert_eq!((rig.voices(), rig.e.bank().held_notes()), (1, 1));
    assert!(rig.peak_of_last(100) > 0.01);
}

#[test]
fn a_burst_of_steals_evicts_the_oldest_residual_and_still_ends_every_note_once() {
    let mut rig = Rig::new(&quick());
    // Forty notes on one frame: 8 sound, 32 were stolen, but only 16 residuals exist.
    let burst: Vec<EventKind> = (0..40).map(|k| native_on(0, 30 + k, k as i32)).collect();
    rig.play(&burst, 1);
    let m = rig.e.take_meter();
    assert_eq!((m.steals, m.residual_evictions, m.residuals, m.voices), (32, 16, RESIDUALS as u32, 8));
    // The evicted ones ended at once, in the order they were stolen.
    let early: Vec<i32> = rig.ends.iter().map(|(_, e)| e.note_id).collect();
    assert_eq!(early, (0..16).collect::<Vec<_>>());
    rig.run(32);
    assert_eq!(rig.ends.len(), 32);
    rig.play(&[native_off(-1, -1, -1)], 2000);
    let mut ids: Vec<i32> = rig.ends.iter().map(|(_, e)| e.note_id).collect();
    ids.sort();
    assert_eq!(ids, (0..40).collect::<Vec<_>>(), "forty notes, forty ends, none twice");
    assert!(rig.e.is_idle());
}

#[test]
fn every_note_that_starts_ends_exactly_once_and_nothing_hangs() {
    // Random admissible performances, then everything is let go.
    for seed in 0..12u64 {
        let mut rng = Rng(100 + seed);
        let mut rig = Rig::new(&quick().with(P::Mode, (seed % 2) as f64).with(P::Model, (seed % 3) as f64).with(P::Release, 30.0));
        let mut started: BTreeMap<i32, u32> = BTreeMap::new();
        let mut next_id = 0i32;
        for _ in 0..400 {
            let channel = rng.below(4) as u8;
            let key = 40 + rng.below(24) as u8;
            let e = match rng.below(16) {
                0..=6 => {
                    next_id += 1;
                    *started.entry(next_id).or_default() += 1;
                    native_on(channel, key, next_id)
                }
                7..=9 => native_off(channel as i16, key as i16, -1),
                10 => native_off(-1, -1, 1 + rng.below(next_id.max(1) as u64) as i32),
                11 => EventKind::Sustain { channel, down: rng.below(2) == 0 },
                12 => EventKind::note_choke(channel as i32, key as i32, -1).unwrap(),
                13 => EventKind::AllNotesOff { channel },
                14 => EventKind::PitchBend { channel, value: rng.range(-1.0, 1.0) as f32 },
                _ => EventKind::AllSoundOff { channel },
            };
            rig.play(&[e], 1 + rng.below(200) as usize);
            assert!(rig.voices() <= MAX_VOICES && rig.e.bank().active_residuals() <= RESIDUALS);
        }
        // Keys up, pedals up, on every channel.
        let mut all: Vec<EventKind> = vec![native_off(-1, -1, -1)];
        all.extend((0..16).map(|c| EventKind::Sustain { channel: c, down: false }));
        // 30 ms of release, and the 5 ms bend glides need about 110 ms to reach their targets exactly.
        rig.play(&all, 8000);
        assert_eq!((rig.voices(), rig.e.bank().active_residuals()), (0, 0), "seed {seed}: something is still sounding");
        assert!(rig.e.is_idle(), "seed {seed}");
        let mut ended: BTreeMap<i32, u32> = BTreeMap::new();
        for (_, e) in &rig.ends {
            *ended.entry(e.note_id).or_default() += 1;
        }
        assert_eq!(ended, started, "seed {seed}: starts and ends do not pair up");
        let m = rig.e.take_meter();
        assert_eq!((m.solver_faults, m.output_faults, m.ledger_overflows, m.note_ends_dropped, m.malformed_events), (0, 0, 0, 0, 0));
        assert!(rig.l.iter().chain(rig.r.iter()).all(|x| x.is_finite() && x.abs() <= 0.99));
    }
}

#[test]
fn the_engine_is_exactly_silent_and_idle_within_the_declared_tail() {
    for fs in [44_100.0, 48_000.0, 96_000.0] {
        // The longest release, from full level.
        let v = quick().with(P::Release, 20_000.0).with(P::Influence, 0.0);
        let mut e = engine(fs, &v);
        let mut buffer = EventBuffer::new();
        buffer.push(0, midi_on(0, 69));
        let (mut l, mut r) = (vec![0.0f32; 4096], vec![0.0f32; 4096]);
        e.process(&buffer, &mut l, &mut r);
        assert_eq!(e.tail(), Tail::Infinite, "a held note has no end");
        buffer.clear();
        buffer.push(0, midi_off(0, 69));
        let tail = release_tail_frames(fs);
        assert_eq!(tail, (2001.0 * fs / 100.0).ceil() as u64 + 33, "ceil(20.01·fs) + 33");
        let mut frames_after_off = 0u64;
        let mut last_nonzero = 0u64;
        let mut idle_at = None;
        while frames_after_off < tail + 8192 {
            let status = e.process(&buffer, &mut l, &mut r);
            buffer.clear();
            for i in 0..l.len() {
                if l[i] != 0.0 || r[i] != 0.0 {
                    last_nonzero = frames_after_off + i as u64;
                }
            }
            frames_after_off += l.len() as u64;
            if status.idle && idle_at.is_none() {
                idle_at = Some(frames_after_off);
                assert_eq!(e.tail(), Tail::Frames(tail));
            }
        }
        println!("{fs} Hz: last non-zero frame {last_nonzero} after the key-up, declared tail {tail}");
        assert!(last_nonzero < tail, "{fs}: sound after the declared tail");
        // 20 s of release, then the decimator's 33 frames at most.
        assert!(last_nonzero as f64 > 19.9 * fs && last_nonzero <= (20.0 * fs) as u64 + 33);
        assert!(idle_at.is_some_and(|at| at <= tail + 4096), "{fs}: never idle");
        assert_eq!(e.active_voices(), 0);
    }
}
