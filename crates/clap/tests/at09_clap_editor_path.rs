//! AT-07 / AT-09 (concurrency) at the CLAP adapter: editor edits, host
//! automation and state restores racing each other.
//!
//! The first group drives the adapter's own production functions
//! (`editor_port`, `drain_editor`, `Core::post_restore`, `apply_restore`)
//! with a real engine and real CLAP output event buffers. The second group
//! plays the editor port of an instance against the real `process` and
//! `flush` callbacks of the plugin's C function table (the statically
//! linked adapter, so the instance's core can be reached; see `common`).
//!
//! The rules under test (ADR 0002, ADR 0005): a restore is newer than every
//! edit made before it; every gesture the host saw begin also ends; a full
//! queue is bounded, visible and never breaks a gesture; an editor edit is
//! not part of the host's transaction and survives a rejected call; the
//! panic button silences every note at the next call; whatever needs audio
//! time while the plugin may be asleep asks the host for it.
#![allow(clippy::unnecessary_mut_passed)] // host extension wrappers differ in which calls take `&mut`

mod common;

use at_core::analysis::{Stereo, Timeline};
use at_core::engine::{Engine, PrepareSpec, SCOPE_STAGE};
use at_core::midi::{EventKind, Origin};
use at_core::params::{ParamId as P, ParamValues, PARAM_COUNT};
use attractor_clap::{apply_restore, drain_editor, editor_port, main_thread_flush, settle_restore, Core, GIVE_UP_AFTER};
use clack_extensions::params::PluginParams;
use clack_host::events::event_types::{NoteOnEvent, ParamValueEvent};
use clack_host::events::io::{EventBuffer, OutputEventBuffer, TryPushError};
use clack_host::events::spaces::CoreEventSpace;
use clack_host::events::{Pckn, UnknownEvent};
use clack_host::prelude::{InputEvents, OutputEvents, ProcessStatus, StartedPluginAudioProcessor};
use clack_host::utils::ClapId;
use common::{call, instantiate_static, pckn, run, start, values_of, Returned, TestHost, FS};
use std::sync::atomic::Ordering;
use std::sync::Arc;

/// What the host received from one drain, in order.
#[derive(Debug, PartialEq, Clone, Copy)]
enum Out {
    Begin(P),
    Value(P, f64),
    End(P),
}

struct Rig {
    core: Arc<Core>,
    engine: Engine,
    seen: u32,
    epoch: u8,
    renotify: [bool; PARAM_COUNT],
}

impl Rig {
    fn new() -> Rig {
        let core = Arc::new(Core::detached());
        let engine = Engine::new(PrepareSpec { sample_rate: 48_000.0, max_block: 64 }, &core.params.snapshot()).unwrap();
        Rig { core, engine, seen: 0, epoch: 0, renotify: [false; PARAM_COUNT] }
    }

    /// One audio block's worth of the adapter's bookkeeping.
    fn block(&mut self) -> Vec<Out> {
        self.block_with(&mut EventBuffer::new())
    }

    fn block_with(&mut self, buffer: &mut EventBuffer) -> Vec<Out> {
        // The plugin's main-thread timer moves backlog entries into the
        // lock-free queue as room appears; here it runs once per block.
        self.core.pump_backlog();
        apply_restore(&self.core, &mut self.engine, &mut self.seen, &mut self.epoch);
        drain_editor(&self.core, &mut self.engine, self.epoch, &mut self.renotify, &mut OutputEvents::from_buffer(buffer));
        buffer
            .iter()
            .filter_map(|e| match e.as_core_event() {
                Some(CoreEventSpace::ParamGestureBegin(g)) => Some(Out::Begin(P::from_id(g.param_id().unwrap().get()).unwrap())),
                Some(CoreEventSpace::ParamGestureEnd(g)) => Some(Out::End(P::from_id(g.param_id().unwrap().get()).unwrap())),
                Some(CoreEventSpace::ParamValue(v)) => Some(Out::Value(P::from_id(v.param_id().unwrap().get()).unwrap(), v.value())),
                _ => None,
            })
            .collect()
    }
}

fn well_formed(events: &[Out]) -> bool {
    let mut open: Option<P> = None;
    for e in events {
        match (*e, open) {
            (Out::Begin(id), None) => open = Some(id),
            (Out::Value(id, _), Some(o)) if id == o => {}
            (Out::End(id), Some(o)) if id == o => open = None,
            _ => return false,
        }
    }
    open.is_none()
}

#[test]
fn an_editor_gesture_reaches_the_engine_and_the_host_exactly_once() {
    let mut rig = Rig::new();
    let port = editor_port(&rig.core);
    assert!(port.begin(P::Rate));
    port.set(P::Rate, 2.25);
    port.set(P::Rate, 2.5);
    port.end(P::Rate);
    // Visible to the host's `get_value` and to a state save at once, before any audio block.
    assert_eq!(rig.core.params.get(P::Rate), 2.5);
    assert_eq!(rig.engine.values().get(P::Rate), 1.0, "the engine has not run yet");
    let out = rig.block();
    assert_eq!(out, vec![Out::Begin(P::Rate), Out::Value(P::Rate, 2.25), Out::Value(P::Rate, 2.5), Out::End(P::Rate)]);
    assert_eq!(rig.engine.values().get(P::Rate), 2.5);
    assert!(rig.block().is_empty(), "delivered once, not again");
    // Values are exact plain values, and out-of-range ones are clamped on the way in.
    assert!(port.begin(P::Attack));
    port.set(P::Attack, 123.456_789_012_345);
    port.set(P::Attack, 99_999.0);
    port.set(P::Attack, f64::NAN);
    port.end(P::Attack);
    let out = rig.block();
    assert_eq!(
        out,
        vec![Out::Begin(P::Attack), Out::Value(P::Attack, 123.456_789_012_345), Out::Value(P::Attack, 10_000.0), Out::End(P::Attack)]
    );
    assert_eq!(rig.core.params.get(P::Attack), 10_000.0);
    // A choice edited from the editor arrives as a whole step, in the store, the engine and the report alike.
    assert!(port.begin(P::Model));
    port.set(P::Model, 1.6);
    port.end(P::Model);
    assert_eq!(rig.core.params.get(P::Model), 2.0);
    assert_eq!(rig.block(), vec![Out::Begin(P::Model), Out::Value(P::Model, 2.0), Out::End(P::Model)]);
    assert_eq!(rig.engine.values().get(P::Model), 2.0);
}

#[test]
fn an_edit_queued_before_a_restore_cannot_override_it() {
    let mut rig = Rig::new();
    let port = editor_port(&rig.core);
    // The editor is in the middle of a drag; its values are still queued.
    assert!(port.begin(P::Width));
    port.set(P::Width, 0.80);
    port.set(P::Width, 0.85);
    // The host restores a state (main thread) before the audio thread ran.
    let restored = ParamValues::default().with(P::Width, 0.10).with(P::Rate, 2.9);
    rig.core.post_restore(&restored);
    assert_eq!(rig.core.params.snapshot(), restored, "the host reads the restored patch at once");
    assert_eq!(port.restore_generation(), 1);
    // The editor (which has not noticed yet) ends its drag.
    port.end(P::Width);
    let out = rig.block();
    assert_eq!(out, vec![Out::Begin(P::Width), Out::End(P::Width)], "the stale values are dropped; the gesture still opens and closes");
    assert_eq!(*rig.engine.values(), restored, "the engine holds the restored patch, untouched by the older edits");
    assert_eq!(rig.core.params.snapshot(), restored);
    // An edit made after the restore is newer and does apply.
    assert!(port.begin(P::Width));
    port.set(P::Width, 0.33);
    port.end(P::Width);
    let out = rig.block();
    assert_eq!(out, vec![Out::Begin(P::Width), Out::Value(P::Width, 0.33), Out::End(P::Width)]);
    assert_eq!(rig.engine.values().get(P::Width), 0.33);
}

#[test]
fn an_edit_made_after_a_restore_waits_for_the_restore_to_arrive() {
    let mut rig = Rig::new();
    let port = editor_port(&rig.core);
    let restored = ParamValues::default().with(P::Projection, 0.9);
    rig.core.post_restore(&restored);
    // The user edits on top of the restored patch before the audio thread has taken it.
    assert!(port.begin(P::Projection));
    port.set(P::Projection, 0.5);
    port.end(P::Projection);
    // Drain *without* taking the restore first (as if the mailbox read lost a race this block).
    let mut buffer = EventBuffer::new();
    drain_editor(&rig.core, &mut rig.engine, rig.epoch, &mut rig.renotify, &mut OutputEvents::from_buffer(&mut buffer));
    assert_eq!(buffer.len(), 0, "an edit from a newer generation is not applied to the older patch");
    assert_eq!(rig.engine.values().get(P::Projection), 0.0);
    // Next block the restore arrives, then the edit lands on top of it.
    let out = rig.block();
    assert_eq!(out, vec![Out::Begin(P::Projection), Out::Value(P::Projection, 0.5), Out::End(P::Projection)]);
    assert_eq!(rig.engine.values().get(P::Projection), 0.5);
    assert_eq!(rig.core.params.get(P::Projection), 0.5);
}

#[test]
fn many_restores_and_edits_interleaved_always_end_on_the_newest_writer() {
    let mut rig = Rig::new();
    let port = editor_port(&rig.core);
    let mut expected = 1.0;
    for round in 0..200u32 {
        let from_editor = 0.5 + (round % 19) as f64 * 0.1;
        let from_state = 0.55 + (round % 17) as f64 * 0.1;
        match round % 4 {
            // edit, then restore: the restore wins
            0 => {
                assert!(port.begin(P::Rate));
                port.set(P::Rate, from_editor);
                port.end(P::Rate);
                rig.core.post_restore(&ParamValues::default().with(P::Rate, from_state));
                expected = from_state;
            }
            // restore, then edit: the edit wins
            1 => {
                rig.core.post_restore(&ParamValues::default().with(P::Rate, from_state));
                assert!(port.begin(P::Rate));
                port.set(P::Rate, from_editor);
                port.end(P::Rate);
                expected = from_editor;
            }
            // two restores back to back: the later one wins
            2 => {
                rig.core.post_restore(&ParamValues::default().with(P::Rate, from_editor));
                rig.core.post_restore(&ParamValues::default().with(P::Rate, from_state));
                expected = from_state;
            }
            // nothing but an audio block
            _ => {}
        }
        let out = rig.block();
        assert!(well_formed(&out), "round {round}: {out:?}");
        assert_eq!(rig.engine.values().get(P::Rate), expected, "round {round}: the engine");
        assert_eq!(rig.core.params.get(P::Rate), expected, "round {round}: what the host reads back");
    }
    // The generation counter wrapped (more than 64 restores) without confusing old and new.
    assert!(rig.core.restores() > 64);
}

#[test]
fn a_flood_of_edits_is_bounded_visible_and_never_breaks_a_gesture() {
    let mut rig = Rig::new();
    let port = editor_port(&rig.core);
    // No audio block runs: 20 000 gestures on several parameters pile up.
    let ids = [P::Rate, P::Dynamics, P::Width, P::Projection];
    let mut accepted = 0;
    for i in 0..20_000usize {
        let id = ids[i % ids.len()];
        if port.begin(id) {
            accepted += 1;
            port.set(id, id.desc().to_plain((i % 100) as f64 / 100.0));
            port.end(id);
        }
    }
    assert!(accepted > 1_000 && accepted < 20_000, "some gestures fit, the rest were refused: {accepted}");
    assert!(port.rejected_edits() > 0, "the refusals are counted for the editor to show");
    // Everything that was accepted comes out as whole gestures, in order, over as many blocks as it takes.
    let mut all = Vec::new();
    let mut blocks = 0;
    loop {
        let out = rig.block();
        if out.is_empty() {
            break;
        }
        all.extend(out);
        blocks += 1;
        assert!(blocks < 100, "the queue never emptied");
    }
    assert!(well_formed(&all), "a gesture was split or left open");
    assert_eq!(all.iter().filter(|e| matches!(e, Out::Begin(_))).count(), accepted, "every accepted gesture reached the host, no other");
    assert!(blocks > 1, "more than one block was needed: the lock-free queue is smaller than the backlog");
    // The editor works normally afterwards.
    assert!(port.begin(P::Rate));
    port.set(P::Rate, 1.5);
    port.end(P::Rate);
    assert_eq!(rig.block(), vec![Out::Begin(P::Rate), Out::Value(P::Rate, 1.5), Out::End(P::Rate)]);
    assert_eq!(rig.engine.values().get(P::Rate), 1.5);
}

/// A host output list that takes `room` events and refuses the rest.
struct Limited {
    room: usize,
    taken: Vec<Out>,
}

impl OutputEventBuffer for Limited {
    fn try_push(&mut self, event: &UnknownEvent) -> Result<(), TryPushError> {
        if self.room == 0 {
            return Err(TryPushError::new());
        }
        self.room -= 1;
        let id = |raw: Option<clack_plugin::utils::ClapId>| P::from_id(raw.unwrap().get()).unwrap();
        match event.as_core_event() {
            Some(CoreEventSpace::ParamGestureBegin(g)) => self.taken.push(Out::Begin(id(g.param_id()))),
            Some(CoreEventSpace::ParamGestureEnd(g)) => self.taken.push(Out::End(id(g.param_id()))),
            Some(CoreEventSpace::ParamValue(v)) => self.taken.push(Out::Value(id(v.param_id()), v.value())),
            _ => {}
        }
        Ok(())
    }
}

#[test]
fn a_full_host_output_queue_delays_events_but_loses_none_and_keeps_their_order() {
    let edits = [(P::Rate, 2.5), (P::Dynamics, 0.4), (P::Width, 0.2)];
    let want: Vec<Out> = edits.iter().flat_map(|(id, v)| [Out::Begin(*id), Out::Value(*id, *v), Out::End(*id)]).collect();
    // `room` events are accepted per block, the rest refused: 0 for the
    // first blocks, then every pattern from one event per block upwards.
    for room in 1..=4usize {
        let mut rig = Rig::new();
        let port = editor_port(&rig.core);
        for (id, v) in edits {
            assert!(port.begin(id));
            port.set(id, v);
            port.end(id);
        }
        // What the host reads back is the edit, at once.
        assert_eq!(rig.core.params.get(P::Rate), 2.5);
        // The host's output list refuses everything: nothing is consumed and nothing is lost.
        for _ in 0..3 {
            let mut full = Limited { room: 0, taken: Vec::new() };
            drain_editor(&rig.core, &mut rig.engine, rig.epoch, &mut rig.renotify, &mut OutputEvents::from_buffer(&mut full));
            assert!(full.taken.is_empty());
        }
        let mut seen = Vec::new();
        for _ in 0..40 {
            let mut some = Limited { room, taken: Vec::new() };
            drain_editor(&rig.core, &mut rig.engine, rig.epoch, &mut rig.renotify, &mut OutputEvents::from_buffer(&mut some));
            seen.extend(some.taken);
        }
        assert_eq!(seen, want, "room for {room} per block: every gesture begins, carries its value and ends, in order");
        assert_eq!(
            (rig.engine.values().get(P::Rate), rig.engine.values().get(P::Dynamics), rig.engine.values().get(P::Width)),
            (2.5, 0.4, 0.2)
        );
        assert!(rig.renotify.iter().all(|r| !r), "nothing is owed to the host any more");
        assert!(rig.block().is_empty());
    }
}

#[test]
fn a_value_the_audio_thread_published_after_a_restore_was_posted_does_not_survive_it() {
    let mut rig = Rig::new();
    rig.block();
    // Block k is running. The main thread loads a state...
    rig.core.post_restore(&ParamValues::default().with(P::Dynamics, 0.9));
    // ...and the audio thread, which has not seen it yet, publishes an
    // automation point of the old patch (what it does after an accepted call).
    rig.core.params.set(P::Dynamics, 0.1);
    // Block k+1 takes the restore.
    rig.block();
    assert_eq!(rig.engine.values().get(P::Dynamics), 0.9);
    assert_eq!(rig.core.params.get(P::Dynamics), 0.9, "what the host reads back and saves is what the engine plays");
}

#[test]
fn a_restore_the_audio_thread_never_took_survives_deactivation() {
    let mut rig = Rig::new();
    let port = editor_port(&rig.core);
    rig.block();
    // Block k is running and has already looked for a restore. The main
    // thread loads a state...
    rig.core.post_restore(&ParamValues::default().with(P::Dynamics, 0.9));
    // ...block k publishes an automation point of the old patch...
    rig.core.params.set(P::Dynamics, 0.1);
    // ...and the user moves Influence after the load.
    assert!(port.begin(P::Influence));
    port.set(P::Influence, 0.9);
    port.end(P::Influence);
    // No further block: the host deactivates (the audio thread has stopped).
    settle_restore(&rig.core, &mut rig.seen);
    assert_eq!(rig.core.params.get(P::Dynamics), 0.9, "the restore is what the host reads back, not the older automation");
    // While inactive the host flushes: the edit made after the restore is reported and stands.
    let mut out = EventBuffer::new();
    main_thread_flush(&rig.core, &InputEvents::from_buffer(&EventBuffer::new()), &mut OutputEvents::from_buffer(&mut out));
    assert_eq!(rig.core.params.get(P::Influence), 0.9, "the edit made after the restore is newer than it");
    // Activation builds the engine from the store: the restored patch with the later edit.
    let engine = Engine::new(PrepareSpec { sample_rate: 48_000.0, max_block: 64 }, &rig.core.params.snapshot()).unwrap();
    assert_eq!((engine.values().get(P::Dynamics), engine.values().get(P::Influence)), (0.9, 0.9));
}

#[test]
fn a_host_that_keeps_refusing_reports_does_not_hold_back_the_edits() {
    let mut rig = Rig::new();
    let port = editor_port(&rig.core);
    let edits = [(P::Rate, 2.5), (P::Dynamics, 0.4), (P::Width, 0.2)];
    for (id, v) in edits {
        assert!(port.begin(id));
        port.set(id, v);
        port.end(id);
    }
    // The host refuses every output event, for good. After at most 16 blocks
    // per stuck report (about 85 ms at 48 kHz and 256 frames), the edits flow.
    const { assert!(GIVE_UP_AFTER <= 16, "the stall a refusing host can cause is bounded") };
    for _ in 0..48 {
        let mut none = Limited { room: 0, taken: Vec::new() };
        drain_editor(&rig.core, &mut rig.engine, rig.epoch, &mut rig.renotify, &mut OutputEvents::from_buffer(&mut none));
    }
    for (id, v) in edits {
        assert_eq!(rig.engine.values().get(id), v, "{id:?}: the engine plays the edit");
        assert_eq!(rig.core.params.get(id), v, "{id:?}: and the host reads back what it plays");
    }
    assert_eq!(port.refused_reports(), 6, "the three gestures' begin and end reports were dropped, and counted");
    // When the host takes events again the values it missed are reported, and new gestures are whole.
    assert!(port.begin(P::Influence));
    port.set(P::Influence, 0.7);
    port.end(P::Influence);
    let seen = rig.block();
    assert!(seen.contains(&Out::Value(P::Rate, 2.5)) && seen.contains(&Out::Value(P::Dynamics, 0.4)));
    assert!(seen.ends_with(&[Out::Begin(P::Influence), Out::Value(P::Influence, 0.7), Out::End(P::Influence)]), "{seen:?}");
    assert_eq!(port.refused_reports(), 6);
}

#[test]
fn a_host_that_refuses_for_a_while_still_gets_every_gesture() {
    // Up to GIVE_UP_AFTER - 1 refused attempts in a row lose nothing.
    let mut rig = Rig::new();
    let port = editor_port(&rig.core);
    assert!(port.begin(P::Rate));
    port.set(P::Rate, 2.0);
    port.end(P::Rate);
    for _ in 0..GIVE_UP_AFTER - 1 {
        let mut none = Limited { room: 0, taken: Vec::new() };
        drain_editor(&rig.core, &mut rig.engine, rig.epoch, &mut rig.renotify, &mut OutputEvents::from_buffer(&mut none));
    }
    assert_eq!(rig.block(), vec![Out::Begin(P::Rate), Out::Value(P::Rate, 2.0), Out::End(P::Rate)]);
    assert_eq!(port.refused_reports(), 0);
}

#[test]
fn a_value_the_full_backlog_refuses_is_not_published_either() {
    let rig = Rig::new();
    let port = editor_port(&rig.core);
    let before = rig.core.params.get(P::Rate);
    assert!(port.begin(P::Rate));
    // Nobody drains: fill the backlog with other gestures until it refuses.
    let mut rounds = 0;
    while port.rejected_edits() == 0 {
        for id in P::ALL {
            if id != P::Rate && port.begin(id) {
                port.set(id, id.desc().min);
                port.end(id);
            }
        }
        rounds += 1;
        assert!(rounds < 100_000, "the backlog never filled");
    }
    let refused = port.rejected_edits();
    port.set(P::Rate, 2.9);
    assert!(port.rejected_edits() > refused, "the value was expected to be refused by the full backlog");
    assert_eq!(rig.core.params.get(P::Rate), before, "a refused edit must not be what the host reads back");
    // The gesture that was begun can still be ended.
    port.end(P::Rate);
}

#[test]
fn editor_threads_and_restores_running_concurrently_stay_consistent() {
    // A real second thread plays the editor while this thread plays the
    // host main thread (restores) and the audio thread (blocks).
    let mut rig = Rig::new();
    let core = rig.core.clone();
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let made = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let editor = {
        let (stop, made) = (stop.clone(), made.clone());
        std::thread::spawn(move || {
            let port = editor_port(&core);
            let mut n = 0u64;
            while !stop.load(Ordering::Relaxed) {
                if port.begin(P::Rate) {
                    port.set(P::Rate, 0.5 + (n % 100) as f64 * 0.019);
                    port.end(P::Rate);
                }
                n += 1;
                made.store(n, Ordering::Relaxed);
                if n % 64 == 0 {
                    std::thread::yield_now();
                }
            }
            n
        })
    };
    // The two threads have to overlap: wait until the editor is editing.
    while made.load(Ordering::Relaxed) == 0 {
        std::thread::yield_now();
    }
    let mut all = Vec::new();
    // At least 3000 blocks, and on until the editor thread has made a few hundred gestures: on a
    // machine with few cores (a CI runner) it gets little time while this thread runs blocks, and
    // a fixed number of rounds says nothing about how much the two overlapped.
    let mut round = 0u32;
    while round < 3_000 || (made.load(Ordering::Relaxed) < 500 && round < 2_000_000) {
        round += 1;
        if round % 64 == 0 {
            std::thread::yield_now();
        }
        if round % 7 == 0 {
            rig.core.post_restore(&ParamValues::default().with(P::Rate, 0.6 + (round % 13) as f64 * 0.1));
        }
        all.extend(rig.block());
        // After every block the engine and the published value are each a valid rate.
        let (engine, shown) = (rig.engine.values().get(P::Rate), rig.core.params.get(P::Rate));
        assert!((0.125..=4.0).contains(&engine) && (0.125..=4.0).contains(&shown));
    }
    stop.store(true, Ordering::Relaxed);
    let edits = editor.join().unwrap();
    // Drain what is left; once everything is quiet the engine and the host-visible value agree.
    for _ in 0..100 {
        all.extend(rig.block());
    }
    assert!(well_formed(&all), "gestures were torn by the race");
    assert_eq!(rig.engine.values().get(P::Rate), rig.core.params.get(P::Rate), "engine and host-visible value agree at rest");
    assert!(edits >= 500, "the editor thread really ran ({edits} gestures in {round} blocks)");
}

// ---- The editor port against the real callbacks ---------------------------

fn native_on(channel: u8, key: u8, note_id: i32, velocity: f32) -> EventKind {
    EventKind::NoteOn { origin: Origin::Native, channel, key, note_id, velocity }
}

/// One real `process` call of `frames` frames.
fn block(proc_: &mut StartedPluginAudioProcessor<TestHost>, ev: &EventBuffer, frames: usize) -> (Stereo, Returned) {
    let mut out = Stereo::silence(frames);
    let mut back = Returned::default();
    call(proc_, ev, &mut out, 0, &mut back);
    (out, back)
}

#[test]
fn the_panic_button_silences_sounding_notes_through_the_real_process_callback() {
    let (mut inst, core) = instantiate_static();
    let port = editor_port(&core);
    let mut proc_ = start(&mut inst, 256);
    // Three native notes and a MIDI note under a held pedal, with a bend.
    let mut t = Timeline::new();
    t.at(0, native_on(0, 57, 1, 1.0));
    t.at(0, native_on(0, 64, 2, 1.0));
    t.at(0, native_on(3, 72, 3, 1.0));
    t.note(0, 100, 5, 40, 1.0);
    t.at(0, EventKind::Sustain { channel: 5, down: true });
    t.at(0, EventKind::PitchBend { channel: 0, value: 1.0 });
    let (playing, back) = run(&mut proc_, &mut t, 4_096, &[256]);
    assert!(playing.peak() > 0.02 && back.note_ends.is_empty());
    let processes = inst.counters.processes.load(Ordering::Relaxed);
    // The user presses the panic button (the editor's thread).
    port.panic();
    assert_eq!(inst.counters.processes.load(Ordering::Relaxed), processes + 1, "the host is asked to process, should it be idling");
    // The very next call: every native note is reported as ended at its first frame, the output
    // is the decimator's remaining history (at most 33 frames) and then exact silence.
    let (after, back) = block(&mut proc_, &EventBuffer::new(), 256);
    let mut ended: Vec<(u64, i32)> = back.note_ends.iter().map(|e| (e.0, e.3)).collect();
    ended.sort();
    assert_eq!(ended, vec![(0, 1), (0, 2), (0, 3)], "the three native notes ended at the panic; the MIDI note ends unreported");
    assert!(after.l[..33].iter().any(|v| *v != 0.0), "the decimator's history still drains");
    assert!(after.l[33..].iter().chain(after.r[33..].iter()).all(|v| *v == 0.0), "exact silence 33 frames after the panic");
    // The pedal was lifted and ownership forgotten: nothing comes back, and the plugin goes to sleep once the bend is back at centre.
    let mut none = Timeline::new();
    let (quiet, back) = run(&mut proc_, &mut none, 48_000, &[256]);
    assert_eq!(quiet.peak(), 0.0);
    assert!(back.note_ends.is_empty());
    assert_eq!(back.statuses.last().unwrap().1, ProcessStatus::Sleep);
    // The patch is untouched and a new note plays; the panic happens once, not on every call.
    assert_eq!(values_of(&mut inst), ParamValues::default());
    let mut ev = EventBuffer::new();
    ev.push(&NoteOnEvent::new(0, pckn(0, 60, 9), 1.0));
    let (again, _) = block(&mut proc_, &ev, 2_048);
    let (still, back) = block(&mut proc_, &EventBuffer::new(), 2_048);
    assert!(again.peak() > 0.01 && still.peak() > 0.01 && back.note_ends.is_empty());
    inst.plugin.deactivate(proc_.stop_processing());
}

#[test]
fn an_editor_edit_wakes_a_sleeping_plugin_and_survives_a_rejected_call() {
    let (mut inst, core) = instantiate_static();
    let port = editor_port(&core);
    let mut proc_ = start(&mut inst, 256);
    // Idle from the start: the plugin tells the host it may stop calling.
    let (_, back) = block(&mut proc_, &EventBuffer::new(), 256);
    assert_eq!(back.statuses[0].1, ProcessStatus::Sleep);
    assert_eq!(core.sleeps(), 1);
    let blocks = core.blocks_processed();
    // The host stops calling `process`. The user turns a knob.
    let (callbacks, flushes, processes) = (
        inst.counters.get(&inst.counters.callbacks),
        inst.counters.get(&inst.counters.flushes),
        inst.counters.get(&inst.counters.processes),
    );
    assert!(port.begin(P::Rate));
    port.set(P::Rate, 3.0);
    port.end(P::Rate);
    assert_eq!(values_of(&mut inst).get(P::Rate), 3.0, "the host reads the edit back at once");
    assert!(
        inst.counters.get(&inst.counters.callbacks) > callbacks,
        "no audio block is taking the edits: the plugin asks for its main thread"
    );
    // The host answers on its main thread; the plugin asks for a flush there.
    inst.plugin.call_on_main_thread_callback();
    assert!(inst.counters.get(&inst.counters.flushes) > flushes, "with edits waiting and no audio running, a flush is requested");
    assert_eq!(core.blocks_processed(), blocks, "no process call happened in between");
    // The host flushes on the audio thread (the plugin is active): the gesture is reported whole, exactly once.
    let mut out = EventBuffer::new();
    {
        let mut handle = proc_.plugin_handle();
        let params = handle.get_extension::<PluginParams>().unwrap();
        params.flush_active(&mut handle, &InputEvents::from_buffer(&EventBuffer::new()), &mut OutputEvents::from_buffer(&mut out));
    }
    let mut back = Returned::default();
    common::collect(&out, 0, &mut back);
    assert_eq!(back.gestures, vec![(true, P::Rate), (false, P::Rate)]);
    assert_eq!(back.values, vec![(P::Rate, 3.0)]);
    // No time passes in a flush and Rate now glides: the plugin asks to be processed.
    assert!(inst.counters.get(&inst.counters.processes) > processes, "the flushed edit needs audio time: request_process");
    // Processed again, it stays awake while the control glides and then sleeps again.
    let mut none = Timeline::new();
    let (quiet, back) = run(&mut proc_, &mut none, 48_000, &[256]);
    assert_eq!(quiet.peak(), 0.0);
    assert_eq!(back.statuses[0].1, ProcessStatus::Continue);
    assert_eq!(back.statuses.last().unwrap().1, ProcessStatus::Sleep);
    assert!(back.values.is_empty() && back.gestures.is_empty(), "reported once, not again");

    // An editor edit is not part of the host's transaction: a call the engine rejects
    // discards the host's values and keeps the editor's.
    assert!(port.begin(P::Width));
    port.set(P::Width, 0.9);
    port.end(P::Width);
    let mut ev = EventBuffer::new();
    ev.push(&ParamValueEvent::new(20, ClapId::new(P::Projection.id()), Pckn::match_all(), 0.7));
    ev.push(&ParamValueEvent::new(10, ClapId::new(P::Rate.id()), Pckn::match_all(), 0.5)); // out of order
    let rejected = core.rejected_calls();
    let (out, back) = block(&mut proc_, &ev, 256);
    assert_eq!(core.rejected_calls(), rejected + 1);
    assert!(out.l.iter().chain(out.r.iter()).all(|v| v.to_bits() == 0));
    assert_eq!(back.gestures, vec![(true, P::Width), (false, P::Width)], "the editor's gesture is reported in the rejected call too");
    assert_eq!(back.values, vec![(P::Width, 0.9)]);
    let v = values_of(&mut inst);
    assert_eq!(
        (v.get(P::Width), v.get(P::Projection), v.get(P::Rate)),
        (0.9, 0.0, 3.0),
        "the edit stands; the host's values were discarded"
    );
    // And the engine plays exactly that patch: a note now equals the engine's with Width 0.9 arriving one call earlier.
    let mut ev = EventBuffer::new();
    ev.push(&NoteOnEvent::new(0, pckn(0, 60, 1), 1.0));
    let (got, _) = block(&mut proc_, &ev, 4_096);
    assert!(got.peak() > 0.01);
    assert_ne!(got.l, got.r, "Width 0.9 is in effect");
    inst.plugin.deactivate(proc_.stop_processing());
}

#[test]
fn the_scope_and_trajectory_the_editor_reads_are_the_plugin_s_real_output() {
    let (mut inst, core) = instantiate_static();
    let port = editor_port(&core);
    let telemetry = port.telemetry().expect("the adapter gives the editor its telemetry");
    assert!(!telemetry.is_enabled(), "nothing is published while no editor is open");
    let mut proc_ = start(&mut inst, 512);
    let mut ev = EventBuffer::new();
    ev.push(&NoteOnEvent::new(0, pckn(0, 57, 1), 1.0));
    let (_, _) = block(&mut proc_, &ev, 512);
    let (mut points, mut frames) = (0, 0);
    telemetry.drain_trajectory(|_| points += 1);
    telemetry.drain_scope(|_, _| frames += 1);
    assert_eq!((points, frames), (0, 0), "closed editor: nothing published");
    // The editor opens.
    telemetry.set_enabled(true);
    let mut heard = Vec::new();
    let mut scope = Vec::new();
    let mut trajectory = Vec::new();
    for _ in 0..8 {
        let (out, _) = block(&mut proc_, &EventBuffer::new(), 512);
        heard.extend(out.l.iter().zip(out.r.iter()).map(|(l, r)| (*l, *r)));
        telemetry.drain_scope(|l, r| scope.push((l, r)));
        telemetry.drain_trajectory(|p| trajectory.push(p));
    }
    const { assert!(SCOPE_STAGE >= 512, "a 512-frame call is staged whole") };
    assert_eq!(scope.len(), 8 * 512);
    assert!(
        scope.iter().zip(heard.iter()).all(|(a, b)| a.0.to_bits() == b.0.to_bits() && a.1.to_bits() == b.1.to_bits()),
        "the scope is the output, sample for sample"
    );
    assert!(heard.iter().any(|s| s.0 != 0.0));
    // One trajectory record every 16 frames while the voice sounds: the default patch's Rössler system.
    assert_eq!(trajectory.len(), 8 * 512 / 16);
    assert!(trajectory.iter().all(|p| p.model == 1 && p.serial == 0 && p.x.is_finite() && p.y.is_finite() && p.z.is_finite()));
    assert!(trajectory.windows(2).any(|w| w[0].x != w[1].x), "the trajectory moves");
    assert_eq!(telemetry.dropped(), (0, 0));
    // The meter is real too: one voice, the model and mode of the note.
    let (meter, seq) = port.meter().expect("a meter path").expect("a complete reading");
    assert!(seq > 0 && meter.voices == 1 && meter.sample_rate == FS as f32);
    assert_eq!((meter.model(), meter.mode()), (Some(at_core::dynamics::Model::Rossler), Some(at_core::dynamics::Mode::Tuned)));
    // Audio is the same with the editor open or closed (telemetry on or off, drained or full).
    let render = |enabled: bool, drain: bool| -> Stereo {
        let (mut inst, core) = instantiate_static();
        let port = editor_port(&core);
        port.telemetry().unwrap().set_enabled(enabled);
        let mut proc_ = start(&mut inst, 512);
        let mut t = Timeline::new();
        t.note_id(0, 20_000, 0, 57, 1, 1.0).note_id(3_000, 9_000, 0, 64, 2, 0.6);
        let mut out = Stereo::silence(0);
        let mut pos = 0;
        while pos < 40_000 {
            let mut shifted = Timeline::new();
            for (at, kind) in t.events().to_vec() {
                if (pos..pos + 4_000).contains(&(at as usize)) {
                    shifted.at(at - pos as u64, kind);
                }
            }
            let (part, _) = run(&mut proc_, &mut shifted, 4_000, &[512]);
            out.l.extend_from_slice(&part.l);
            out.r.extend_from_slice(&part.r);
            if drain {
                port.telemetry().unwrap().drain_scope(|_, _| {});
                port.telemetry().unwrap().drain_trajectory(|_| {});
            }
            pos += 4_000;
        }
        if enabled && !drain {
            assert!(port.telemetry().unwrap().dropped().1 > 0, "the undrained scope ring filled and dropped frames");
        }
        inst.plugin.deactivate(proc_.stop_processing());
        out
    };
    let closed = render(false, false);
    assert!(closed.peak() > 0.02);
    assert!(render(true, true).bit_equal(&closed), "an open, drawing editor changes no sample");
    assert!(render(true, false).bit_equal(&closed), "a stalled editor (full rings, dropped records) changes no sample");
    inst.plugin.deactivate(proc_.stop_processing());
}
