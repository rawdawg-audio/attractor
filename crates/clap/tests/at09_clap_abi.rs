//! AT-09 (and the ABI side of AT-04 … AT-07): the built plugin library is
//! loaded with `dlopen` through its real `clap_entry` and driven by a small
//! host (clack-host, in `common`). Nothing here calls the engine directly
//! except to compute the expected output.
#![allow(clippy::unnecessary_mut_passed)] // host extension wrappers differ in which calls take `&mut`

mod common;

use at_core::analysis::{render_into, Rng, Stereo, Timeline};
use at_core::engine::{release_tail_frames, Engine, PrepareSpec};
use at_core::midi::{EventKind, NoteAddr, Origin, ANY, MAX_EVENTS};
use at_core::params::{ParamId as P, ParamValues, Unit, DESCRIPTORS, PARAM_COUNT};
use at_core::presets::FACTORY;
use at_core::state::PluginState as AtState;
use clack_extensions::audio_ports::{AudioPortFlags, AudioPortInfoBuffer, AudioPortType, PluginAudioPorts};
use clack_extensions::latency::PluginLatency;
use clack_extensions::note_ports::{NoteDialect, NoteDialects, NotePortInfoBuffer, PluginNotePorts};
use clack_extensions::params::{ParamInfoBuffer, ParamInfoFlags, PluginParams};
use clack_extensions::tail::{PluginTail, TailLength};
use clack_host::events::event_types::{
    Midi2Event, MidiEvent, NoteOffEvent, NoteOnEvent, ParamGestureBeginEvent, ParamModEvent, ParamValueEvent,
};
use clack_host::events::io::EventBuffer;
use clack_host::events::Pckn;
use clack_host::prelude::*;
use clack_host::utils::ClapId;
use common::*;
use std::ffi::CString;
use std::sync::atomic::Ordering;

#[path = "../../../test-support/alloc_guard.rs"]
mod alloc_guard;

#[global_allocator]
static ALLOC: alloc_guard::Counting = alloc_guard::Counting;

fn native_on(channel: u8, key: u8, note_id: i32, velocity: f32) -> EventKind {
    EventKind::NoteOn { origin: Origin::Native, channel, key, note_id, velocity }
}

fn native_off(channel: i16, key: i16, note_id: i32) -> EventKind {
    EventKind::NoteOff { origin: Origin::Native, addr: NoteAddr { channel, key, note_id } }
}

/// A performance with CLAP-native notes (IDs), a MIDI note beside them,
/// sample-offset automation of continuous and latched parameters, and
/// controllers.
fn performance() -> Timeline {
    let mut t = Timeline::new();
    t.note_id(0, 9_000, 0, 57, 1, 1.0).note_id(700, 6_000, 0, 64, 2, 0.4).note_id(2_048, 12_000, 1, 76, 3, 0.8);
    t.note_id(4_000, 2_000, 0, 57, 4, 0.6); // same key again while the first still sounds: told apart by ID
    t.note(1_500, 5_000, 2, 45, 100.0 / 127.0); // a MIDI note among them
    t.ramp(1_000, 5_000, 37, P::Dynamics, 0.2, 0.9);
    t.ramp(3_000, 3_000, 1, P::Rate, 0.5, 2.0);
    t.param(8_191, P::Width, 1.0);
    t.param(8_192, P::Projection, 0.5);
    // Latched parameters: the note at 16 000 is a Thomas system in Orbit; the sounding ones keep theirs.
    t.param(9_000, P::Model, 2.0);
    t.param(9_000, P::Mode, 0.0);
    t.at(5_000, EventKind::PitchBend { channel: 0, value: 1.0 }); // (values MIDI's 14 bits represent exactly)
    t.at(5_600, EventKind::PitchBend { channel: 0, value: bend_value(-3_000) });
    t.at(6_500, EventKind::Sustain { channel: 1, down: true });
    t.at(15_000, EventKind::Sustain { channel: 1, down: false });
    t.at(16_000, native_on(2, 40, 9, 1.0));
    t.at(17_000, EventKind::NoteChoke { addr: NoteAddr { channel: -1, key: -1, note_id: 9 } });
    t
}

/// `Sleep` is a promise about what follows: from the end of a call that
/// reported it until the next event of the timeline, every sample the host
/// would not have asked for is exactly zero.
fn sleep_means_rest(out: &Stereo, back: &Returned, timeline: &mut Timeline, frames: usize) {
    let events: Vec<usize> = timeline.events().iter().map(|e| e.0 as usize).collect();
    for (i, (pos, status)) in back.statuses.iter().enumerate() {
        if *status == ProcessStatus::Sleep {
            let from = back.statuses.get(i + 1).map_or(frames, |s| s.0);
            let until = events.iter().copied().find(|at| *at >= from).unwrap_or(frames).min(frames);
            assert!(
                out.l[from..until].iter().chain(out.r[from..until].iter()).all(|v| *v == 0.0),
                "the call at frame {pos} reported Sleep, but frames {from}..{until} (no event in between) are not silent"
            );
        }
    }
}

// ---- Tests ----------------------------------------------------------------

#[test]
fn entry_factory_and_descriptor_have_the_stable_instrument_identity() {
    let entry = load_entry();
    let factory = entry.get_plugin_factory().expect("plugin factory");
    let descriptors: Vec<_> = factory.plugin_descriptors().collect();
    assert_eq!(descriptors.len(), 1, "exactly one plugin in the bundle");
    let d = &descriptors[0];
    assert_eq!(d.id().unwrap().to_str().unwrap(), "com.leo-aa88.attractor");
    assert_eq!(d.id().unwrap().to_str().unwrap(), at_core::CLAP_ID);
    assert_eq!(d.name().unwrap().to_str().unwrap(), "Attractor");
    assert_eq!(d.vendor().unwrap().to_str().unwrap(), "leo-aa88");
    assert_eq!(d.version().unwrap().to_str().unwrap(), at_core::VERSION);
    assert_eq!(d.url().unwrap().to_str().unwrap(), "https://github.com/rawdawg-audio/attractor");
    assert_eq!(d.description().unwrap().to_str().unwrap(), at_core::DESCRIPTION);
    let features: Vec<String> = d.features().map(|f| f.to_str().unwrap().to_owned()).collect();
    for f in ["instrument", "synthesizer", "stereo"] {
        assert!(features.iter().any(|x| x == f), "missing feature {f}: {features:?}");
    }
    assert!(!features.iter().any(|x| x == "audio-effect" || x == "note-effect"), "an instrument, not an effect: {features:?}");
    // Not a sibling's identity.
    for other in ["com.leo-aa88.mandelbrot", "com.leo-aa88.event-horizon"] {
        assert_ne!(at_core::CLAP_ID, other);
        // A sibling's ID is refused by the factory.
        let info = HostInfo::new("h", "v", "https://example.invalid", "0").unwrap();
        let wrong = CString::new(other).unwrap();
        assert!(PluginInstance::<TestHost>::new(
            |_| HostShared(Default::default()),
            |_| HostMain(Default::default()),
            &entry,
            &wrong,
            &info
        )
        .is_err());
    }
    assert!(!at_core::CLAP_ID.contains("rawdawg"));
}

#[test]
fn ports_latency_and_parameters_match_the_schema() {
    let entry = load_entry();
    let mut inst = instantiate(&entry);
    let mut handle = inst.plugin.plugin_handle();
    let ports = handle.get_extension::<PluginAudioPorts>().expect("audio-ports extension");
    assert_eq!(ports.count(&mut handle, true), 0, "an instrument has no audio input");
    assert_eq!(ports.count(&mut handle, false), 1);
    let mut buf = AudioPortInfoBuffer::new();
    assert!(ports.get(&mut handle, 0, true, &mut buf).is_none());
    let info = ports.get(&mut handle, 0, false, &mut buf).expect("output port info");
    assert_eq!(info.channel_count, 2);
    assert!(info.flags.contains(AudioPortFlags::IS_MAIN));
    assert!(!info.flags.contains(AudioPortFlags::SUPPORTS_64BITS), "32-bit float only; 64-bit buffers are not advertised");
    assert_eq!(info.port_type, Some(AudioPortType::STEREO));
    assert_eq!(info.in_place_pair, None);
    assert!(ports.get(&mut handle, 1, false, &mut buf).is_none());

    let notes = handle.get_extension::<PluginNotePorts>().expect("note-ports extension");
    assert_eq!(notes.count(&mut handle, true), 1);
    assert_eq!(notes.count(&mut handle, false), 0, "no note output");
    let mut buf = NotePortInfoBuffer::new();
    let port = notes.get(&mut handle, 0, true, &mut buf).expect("note port info");
    assert_eq!(port.supported_dialects, NoteDialects::CLAP | NoteDialects::MIDI, "CLAP notes and MIDI 1.0, nothing more");
    assert_eq!(port.preferred_dialect, Some(NoteDialect::Clap));
    assert!(notes.get(&mut handle, 1, true, &mut buf).is_none());
    assert!(notes.get(&mut handle, 0, false, &mut buf).is_none());

    // The decimator's group delay, declared before and (below) after activation.
    assert_eq!(handle.get_extension::<PluginLatency>().expect("latency extension").get(&mut handle), 16);
    assert_eq!(at_core::LATENCY_FRAMES, 16);

    let params = handle.get_extension::<PluginParams>().expect("params extension");
    assert_eq!(params.count(&mut handle) as usize, PARAM_COUNT);
    assert_eq!(PARAM_COUNT, 14);
    for (i, d) in DESCRIPTORS.iter().enumerate() {
        let mut buf = ParamInfoBuffer::new();
        let info = params.get_info(&mut handle, i as u32, &mut buf).expect("param info");
        assert_eq!(info.id.get(), d.id.id(), "{}", d.key);
        assert_eq!(info.id.get(), 100 + i as u32);
        assert_eq!(std::str::from_utf8(info.name).unwrap().trim_end_matches('\0'), d.label);
        assert_eq!((info.min_value, info.max_value, info.default_value), (d.min, d.max, d.default), "{}", d.key);
        assert!(info.flags.contains(ParamInfoFlags::IS_AUTOMATABLE), "{}", d.key);
        let stepped = matches!(d.id, P::Model | P::Mode | P::Seed);
        assert_eq!(info.flags.contains(ParamInfoFlags::IS_STEPPED), stepped, "{}: stepped flag", d.key);
        assert_eq!(
            info.flags.contains(ParamInfoFlags::IS_ENUM),
            matches!(d.unit, Unit::ModelName | Unit::ModeName),
            "{}: the two name choices are enumerations",
            d.key
        );
        assert!(!info.flags.intersects(ParamInfoFlags::IS_BYPASS | ParamInfoFlags::IS_READONLY | ParamInfoFlags::IS_HIDDEN));
        // No polyphonic modulation or per-note automation is advertised.
        assert!(!info.flags.intersects(
            ParamInfoFlags::IS_MODULATABLE | ParamInfoFlags::IS_MODULATABLE_PER_NOTE_ID | ParamInfoFlags::IS_AUTOMATABLE_PER_NOTE_ID
        ));
        assert_eq!(params.get_value(&mut handle, info.id), Some(d.default), "{}", d.key);
        // Text both ways, over the whole range.
        let mut text = [0u8; 128];
        for k in 0..=8 {
            let v = d.to_plain(k as f64 / 8.0);
            let shown = params.value_to_text(&mut handle, info.id, v, &mut text).expect("value_to_text");
            let shown = std::str::from_utf8(shown).unwrap().to_owned();
            assert_eq!(shown, d.format_plain(v), "{}", d.key);
            let back = params.text_to_value(&mut handle, info.id, &CString::new(shown.clone()).unwrap()).expect("text_to_value");
            assert_eq!(Some(back), d.parse_plain(&shown), "{} {shown}", d.key);
            assert!((back - v).abs() <= (d.max - d.min) * 0.01, "{} {shown} -> {back}", d.key);
        }
        assert!(params.value_to_text(&mut handle, info.id, f64::NAN, &mut text).is_err());
        assert!(params.text_to_value(&mut handle, info.id, c"not a value").is_none());
    }
    // The names a host shows for the two choices.
    let mut text = [0u8; 128];
    let shown = params.value_to_text(&mut handle, ClapId::new(P::Model.id()), 2.0, &mut text).unwrap();
    assert_eq!(std::str::from_utf8(shown).unwrap(), "Thomas");
    assert_eq!(params.text_to_value(&mut handle, ClapId::new(P::Mode.id()), c"Orbit"), Some(0.0));
    let mut buf = ParamInfoBuffer::new();
    assert!(params.get_info(&mut handle, PARAM_COUNT as u32, &mut buf).is_none());
    assert_eq!(params.get_value(&mut handle, ClapId::new(999)), None);
    assert_eq!(params.get_value(&mut handle, ClapId::new(1)), None);

    // Activated, the latency is the same, at another rate too.
    let proc_ = start_at(&mut inst, 96_000.0, 256);
    let mut handle = inst.plugin.plugin_handle();
    assert_eq!(handle.get_extension::<PluginLatency>().unwrap().get(&mut handle), 16);
    inst.plugin.deactivate(proc_.stop_processing());
}

#[test]
fn notes_automation_and_controllers_match_the_engine_at_every_rate_and_block_size() {
    let entry = load_entry();
    let frames = 24_000;
    let mut timeline = performance();
    for rate in [44_100.0, 48_000.0, 96_000.0] {
        let (expected, expected_ends) = reference_at(&quick(), rate, &mut timeline, frames);
        assert!(expected.peak() > 0.03, "{rate}: the reference really plays: {}", expected.peak());
        assert_eq!(expected_ends.len(), 5, "{rate}: five native notes end: {expected_ends:?}");
        let partitions: &[&[usize]] = if rate == 48_000.0 {
            &[&[7], &[64], &[127], &[256], &[511], &[1024], &[8192], &[1, 5, 64, 3, 480, 2, 31, 1000]]
        } else {
            &[&[64], &[511], &[1, 5, 64, 3, 480, 2, 31, 1000]]
        };
        for blocks in partitions {
            let mut inst = instantiate(&entry);
            set_patch(&mut inst, &quick());
            let mut proc_ = start_at(&mut inst, rate, 8192);
            let (out, back) = run(&mut proc_, &mut timeline, frames, blocks);
            assert!(
                out.bit_equal(&expected),
                "{rate} Hz, blocks {blocks:?}: the CLAP binary is not bit-identical to the engine (difference {:?})",
                out.difference(&expected)
            );
            assert_eq!(back.note_ends, expected_ends, "{rate} Hz, blocks {blocks:?}: NOTE_END events differ from the engine's");
            assert!(back.values.is_empty() && back.gestures.is_empty(), "host automation must not be echoed back");
            sleep_means_rest(&out, &back, &mut timeline, frames);
            // The host reads back the last value of everything it automated.
            let v = values_of(&mut inst);
            assert_eq!(
                (v.get(P::Dynamics), v.get(P::Rate), v.get(P::Width), v.get(P::Projection), v.get(P::Model), v.get(P::Mode)),
                (0.9, 2.0, 1.0, 0.5, 2.0, 0.0)
            );
            inst.plugin.deactivate(proc_.stop_processing());
        }
        // Every NOTE_END names the note it belongs to; the MIDI note (key 45) is not among them.
        let ids: Vec<i32> = expected_ends.iter().map(|e| e.3).collect();
        for id in [1, 2, 3, 4, 9] {
            assert!(ids.contains(&id), "note {id} never ended: {expected_ends:?}");
        }
        assert!(expected_ends.iter().all(|e| e.2 != 45));
    }
}

#[test]
fn single_sample_blocks_and_blocks_longer_than_announced_match_the_engine_too() {
    let entry = load_entry();
    let mut timeline = performance();
    let (expected, _) = reference(&quick(), &mut timeline, 6_000);
    let mut inst = instantiate(&entry);
    set_patch(&mut inst, &quick());
    let mut proc_ = start(&mut inst, 64);
    let (out, _) = run(&mut proc_, &mut timeline, 6_000, &[1]);
    assert!(out.bit_equal(&expected));
    inst.plugin.deactivate(proc_.stop_processing());
    // A host that hands over more frames than it announced at activation is
    // still rendered: the engine keeps no per-block scratch.
    let (expected, expected_ends) = reference(&quick(), &mut timeline, 24_000);
    let mut inst = instantiate(&entry);
    set_patch(&mut inst, &quick());
    let mut proc_ = start(&mut inst, 32);
    let (out, back) = run(&mut proc_, &mut timeline, 24_000, &[4096, 20_000]);
    assert!(out.bit_equal(&expected), "{:?}", out.difference(&expected));
    assert_eq!(back.note_ends, expected_ends);
    inst.plugin.deactivate(proc_.stop_processing());
}

#[test]
fn the_midi_dialect_plays_the_same_notes_with_midi_semantics_and_without_note_ends() {
    let entry = load_entry();
    let frames = 16_000;
    // MIDI has no note IDs: same-key overlaps release first in, first out.
    let mut canonical = Timeline::new();
    canonical.note(0, 6_000, 0, 60, 1.0).note(1_000, 6_000, 0, 60, 64.0 / 127.0).note(2_000, 3_000, 3, 72, 32.0 / 127.0);
    canonical.at(500, EventKind::PitchBend { channel: 0, value: -1.0 });
    canonical.at(3_500, EventKind::Sustain { channel: 3, down: true });
    canonical.at(9_000, EventKind::ResetControllers { channel: 3 });
    canonical.at(10_000, EventKind::NoteOn { origin: Origin::Midi, channel: 5, key: 48, note_id: ANY, velocity: 1.0 });
    canonical.at(10_500, EventKind::AllNotesOff { channel: 5 });
    canonical.at(11_000, EventKind::NoteOn { origin: Origin::Midi, channel: 5, key: 50, note_id: ANY, velocity: 1.0 });
    canonical.at(11_500, EventKind::AllSoundOff { channel: 5 });
    let (expected, expected_ends) = reference(&quick(), &mut canonical, frames);
    assert!(expected.peak() > 0.02);
    assert!(expected_ends.is_empty(), "the engine ended five MIDI notes; none of them answers a CLAP note-on");
    let mut inst = instantiate(&entry);
    set_patch(&mut inst, &quick());
    let mut proc_ = start(&mut inst, 512);
    let (out, back) = run(&mut proc_, &mut canonical, frames, &[512, 100]);
    assert!(out.bit_equal(&expected), "MIDI dialect differs from the engine: {:?}", out.difference(&expected));
    assert!(back.note_ends.is_empty(), "NOTE_END is not sent for notes that arrived as MIDI: {:?}", back.note_ends);
    // The notes did end: the plugin goes back to sleep, which it never does with an end still queued.
    assert_eq!(back.statuses.last().unwrap().1, ProcessStatus::Sleep);
    sleep_means_rest(&out, &back, &mut canonical, frames);

    // A MIDI note-on with velocity 0 is a note-off; a CLAP note-on with velocity 0 is a note.
    // A native off does not release a MIDI note of the same key, and the other way round.
    let mut ev = EventBuffer::new();
    ev.push(&MidiEvent::new(0, 0, [0x90, 60, 100]));
    ev.push(&NoteOnEvent::new(0, pckn(0, 60, 5), 0.0));
    ev.push(&NoteOnEvent::new(0, pckn(0, 72, 6), 1.0));
    ev.push(&MidiEvent::new(10, 0, [0x80, 72, 0])); // MIDI off for a key only a native note holds: nothing
    ev.push(&MidiEvent::new(20, 0, [0x90, 60, 0])); // releases the MIDI note on key 60, not the native one
                                                    // MIDI this instrument does not implement is ignored without harm.
    for data in [[0xB0, 1, 127], [0xC0, 5, 0], [0xD0, 100, 0], [0xA0, 60, 100], [0xF8, 0, 0], [0x90, 0xFF, 0x40]] {
        ev.push(&MidiEvent::new(30, 0, data));
    }
    // MIDI on a port this plugin does not have.
    ev.push(&MidiEvent::new(40, 1, [0x90, 80, 127]));
    let mut out = Stereo::silence(4_800);
    let mut back = Returned::default();
    call(&mut proc_, &ev, &mut out, 0, &mut back);
    assert!(back.note_ends.is_empty(), "the two native notes are still held: {:?}", back.note_ends);
    // Releasing the native notes by ID ends exactly those two.
    let mut ev = EventBuffer::new();
    ev.push(&NoteOffEvent::new(0, pckn(0, 60, 5), 0.0));
    ev.push(&NoteOffEvent::new(0, pckn(0, 72, 6), 0.0));
    call(&mut proc_, &ev, &mut out, 4_800, &mut back);
    let mut ended: Vec<(i16, i32)> = back.note_ends.iter().map(|e| (e.2, e.3)).collect();
    ended.sort();
    assert_eq!(ended, vec![(60, 5), (72, 6)]);
    inst.plugin.deactivate(proc_.stop_processing());
}

#[test]
fn events_at_the_edges_of_a_block_and_ties_keep_their_order() {
    let entry = load_entry();
    // Notes exactly on block boundaries, at offset 0 and at the last sample,
    // and same-sample ties: pedal before key-up holds, key-up before pedal releases.
    let mut t = Timeline::new();
    t.at(0, native_on(0, 60, 1, 1.0));
    t.at(255, native_on(0, 64, 2, 1.0));
    t.at(256, native_on(0, 67, 3, 1.0));
    t.at(1_023, EventKind::Sustain { channel: 0, down: true });
    t.at(1_023, native_off(0, 60, 1)); // held by the pedal
    t.at(1_024, native_off(1, 60, 1)); // other channel: no-op
    t.at(2_047, native_off(0, 64, 2));
    t.at(2_047, EventKind::Sustain { channel: 0, down: false }); // releases 60 and 64
    t.at(2_048, EventKind::Param { id: P::OutputDb, plain: -30.0 });
    t.at(2_048, EventKind::Param { id: P::OutputDb, plain: 0.0 }); // the later one wins
    let frames = 8_192;
    let (expected, expected_ends) = reference(&quick(), &mut t, frames);
    for blocks in [&[256usize][..], &[1024], &[255, 1, 768]] {
        let mut inst = instantiate(&entry);
        set_patch(&mut inst, &quick());
        let mut proc_ = start(&mut inst, 1024);
        let (out, back) = run(&mut proc_, &mut t, frames, blocks);
        assert!(out.bit_equal(&expected), "blocks {blocks:?}");
        assert_eq!(back.note_ends, expected_ends);
        assert!(back.statuses.iter().all(|s| s.1 == ProcessStatus::Continue), "note 3 is held: the plugin must not ask to sleep");
        assert_eq!(values_of(&mut inst).get(P::OutputDb), 0.0, "the host reads back the last value it sent");
        inst.plugin.deactivate(proc_.stop_processing());
    }
    assert_eq!(expected_ends.iter().map(|e| e.3).collect::<Vec<_>>(), vec![1, 2], "notes 1 and 2 ended; 3 is still held");
}

#[test]
fn note_ends_follow_steals_chokes_wildcards_and_note_ids() {
    let entry = load_entry();
    let mut t = Timeline::new();
    // Ten held notes on eight voices: notes 9 and 10 steal the two oldest.
    for k in 0..10u8 {
        t.at(100 * k as u64, native_on(0, 50 + k, 1 + k as i32, 0.9));
    }
    // A key-up that names only a note ID, a choke of one key on any channel, a late off for a stolen note
    // (which must not touch anything), a same-key pair told apart by ID, and a wildcard choke of everything.
    t.at(3_000, native_off(-1, -1, 7));
    t.at(3_500, EventKind::NoteChoke { addr: NoteAddr { channel: -1, key: 55, note_id: -1 } });
    t.at(3_600, native_off(0, 50, 1));
    t.at(4_000, native_on(1, 70, 21, 1.0));
    t.at(4_010, native_on(1, 70, 22, 1.0));
    t.at(4_500, native_off(1, 70, 22));
    t.at(8_000, EventKind::NoteChoke { addr: NoteAddr::ALL });
    let frames = 9_000;
    let (expected, expected_ends) = reference(&quick(), &mut t, frames);
    let mut inst = instantiate(&entry);
    set_patch(&mut inst, &quick());
    let mut proc_ = start(&mut inst, 512);
    let (out, back) = run(&mut proc_, &mut t, frames, &[512, 77]);
    assert!(out.bit_equal(&expected), "{:?}", out.difference(&expected));
    assert_eq!(back.note_ends, expected_ends);
    let end_of = |id: i32| -> u64 {
        let all: Vec<_> = back.note_ends.iter().filter(|e| e.3 == id).collect();
        assert_eq!(all.len(), 1, "note {id} ends exactly once: {:?}", back.note_ends);
        all[0].0
    };
    // The stolen notes end when their 32-internal-sample residual fade is over: 16 frames after the steal.
    assert_eq!((end_of(1), end_of(2)), (800 + 15, 900 + 15), "stolen notes end with their residual fades");
    // The release by ID ends note 7 after its release (20 ms = 960 frames, 1920 internal samples and the exact zero).
    assert_eq!(end_of(7), 3_000 + 960);
    // The choke ends key 55 (note 6) in the frame of the choke.
    assert_eq!(end_of(6), 3_500);
    // Same key, two IDs: the off for 22 ended 22, not 21.
    assert_eq!(end_of(22), 4_500 + 960);
    // Everything else ends at the wildcard choke; nothing ends twice, no ID is left over.
    for id in [3, 4, 5, 8, 9, 10, 21] {
        assert_eq!(end_of(id), 8_000, "note {id}");
    }
    assert_eq!(back.note_ends.len(), 12);
    assert_eq!(back.statuses.last().unwrap().1, ProcessStatus::Sleep, "nothing is left sounding or queued");
    inst.plugin.deactivate(proc_.stop_processing());
}

#[test]
fn state_is_the_core_document_round_trips_and_rejects_bad_input_untouched() {
    let entry = load_entry();
    let mut a = instantiate(&entry);
    // A fresh instance saves exactly the core's default document.
    assert_eq!(save_state(&mut a), AtState::default().to_bytes(), "CLAP state bytes are the core state document");
    // Every factory preset survives a round trip through the ABI bit for bit.
    for preset in FACTORY.iter() {
        let doc = AtState::new(preset.values()).to_bytes();
        let rescans = a.counters.rescans.load(Ordering::Relaxed);
        assert!(load_state(&mut a, &doc), "{}", preset.name);
        assert_eq!(a.counters.rescans.load(Ordering::Relaxed), rescans + 1, "after a state load the host is asked to rescan values");
        assert_eq!(values_of(&mut a), preset.values(), "{}", preset.name);
        assert_eq!(save_state(&mut a), doc, "{}: saved bytes differ from what was loaded", preset.name);
    }
    // A second instance loads what the first saved.
    let mut b = instantiate(&entry);
    assert!(load_state(&mut b, &save_state(&mut a)));
    assert_eq!(values_of(&mut b), values_of(&mut a));

    // Rejections: nothing changes, no rescan is requested.
    assert!(load_state(&mut a, &AtState::default().to_bytes()));
    let good = save_state(&mut a);
    let before = values_of(&mut a);
    let rescans = a.counters.rescans.load(Ordering::Relaxed);
    let text = String::from_utf8(good.clone()).unwrap();
    let mut oversized = good.clone();
    oversized.resize(64 * 1024 + 1, b' ');
    let changed = |from: &str, to: &str| -> Vec<u8> {
        assert!(text.contains(from), "the default document has no {from:?}");
        text.replacen(from, to, 1).into_bytes()
    };
    let bad: Vec<Vec<u8>> = vec![
        Vec::new(),
        b"not json".to_vec(),
        good[..good.len() / 2].to_vec(),
        oversized,
        changed("\"version\": 1", "\"version\": 2"),
        changed("attractor-state", "attractor-preset"),
        changed("attractor-state", "mandelbrot-state"),
        changed("\"rate\"", "\"ratee\""),
        changed("\"params\": {", "\"params\": {\n    \"extra\": 1,"),
        changed("\"rate\":", "\"rate\": 1.0,\n    \"rate\":"),
        changed("\"output_db\": ", "\"output_db\": 9"),
        changed("\"sustain\": ", "\"sustain\": 1e999, \"x\": "),
        changed("\"model\": 1", "\"model\": 1.5"),
        changed("\"seed\": 2026", "\"seed\": 70000"),
        changed("\"mode\": 1,\n", ""),
        [good.as_slice(), b"{}"].concat(),
    ];
    for (i, doc) in bad.iter().enumerate() {
        assert!(!load_state(&mut a, doc), "bad document {i} was accepted: {:?}", String::from_utf8_lossy(&doc[..doc.len().min(80)]));
        assert_eq!(values_of(&mut a), before, "bad document {i} changed the patch");
        assert_eq!(save_state(&mut a), good, "bad document {i} changed the saved state");
    }
    assert_eq!(a.counters.rescans.load(Ordering::Relaxed), rescans, "a rejected state must not trigger a rescan");
}

#[test]
fn a_state_loaded_while_playing_replaces_the_patch_and_keeps_the_notes_sounding() {
    let entry = load_entry();
    let mut inst = instantiate(&entry);
    let mut proc_ = start(&mut inst, 256);
    let mut held = Timeline::new();
    held.at(0, native_on(0, 60, 7, 1.0));
    held.at(0, native_on(0, 67, 8, 1.0));
    let (playing, _) = run(&mut proc_, &mut held, 4_096, &[256]);
    assert!(playing.peak() > 0.01);
    // The host loads a state from its main thread while audio runs: another model and mode, other controls.
    let restored = FACTORY[0].values().with(P::OutputDb, 0.0);
    assert_ne!((restored.get(P::Model), restored.get(P::Mode)), (1.0, 1.0), "the restored patch latches another system");
    let processes = inst.counters.processes.load(Ordering::Relaxed);
    assert!(load_state(&mut inst, &AtState::new(restored).to_bytes()));
    assert_eq!(values_of(&mut inst), restored, "visible to the host at once");
    assert_eq!(
        inst.counters.processes.load(Ordering::Relaxed),
        processes + 1,
        "an active plugin asks to be processed so it takes the load"
    );
    let mut none = Timeline::new();
    let (after, back) = run(&mut proc_, &mut none, 1_024, &[256]);
    assert!(back.note_ends.is_empty(), "a state load does not end notes: {:?}", back.note_ends);
    assert!(after.peak() > 0.01, "the held notes keep sounding");
    // A new note plays the restored patch.
    let mut note = Timeline::new();
    note.at(0, native_on(0, 69, 9, 1.0));
    let (new_note, _) = run(&mut proc_, &mut note, 2_048, &[256]);
    // All of it is exactly the engine: the patch replaced at the call boundary, the
    // held notes with the model and mode they started with, the controls gliding.
    let mut engine = Engine::new(PrepareSpec { sample_rate: FS, max_block: 256 }, &ParamValues::default()).unwrap();
    let (want_playing, _) = render_into(&mut engine, &mut held, 4_096, &[256]);
    engine.restore(&restored);
    let (want_after, _) = render_into(&mut engine, &mut none, 1_024, &[256]);
    let (want_new, _) = render_into(&mut engine, &mut note, 2_048, &[256]);
    assert!(playing.bit_equal(&want_playing));
    assert!(after.bit_equal(&want_after), "after the load: {:?}", after.difference(&want_after));
    assert!(new_note.bit_equal(&want_new), "a note of the restored patch: {:?}", new_note.difference(&want_new));
    inst.plugin.deactivate(proc_.stop_processing());
    // The state survives deactivation.
    assert_eq!(values_of(&mut inst), restored);
}

#[test]
fn reset_silences_everything_and_the_tail_follows_held_notes() {
    let entry = load_entry();
    let mut inst = instantiate(&entry);
    let counters = inst.counters.clone();
    let mut proc_ = start(&mut inst, 256);
    let tail = |proc_: &mut StartedPluginAudioProcessor<TestHost>| {
        let mut h = proc_.plugin_handle();
        h.get_extension::<PluginTail>().expect("tail extension").get(&mut h)
    };
    // Nothing held: a finite, conservative tail (the 20 s release, 10 ms of fades, 33 frames of decimator).
    let finite = TailLength::Finite(release_tail_frames(FS) as u32);
    assert_eq!(finite, TailLength::Finite(960_513));
    assert_eq!(tail(&mut proc_), finite);
    let mut t = Timeline::new();
    t.at(10, native_on(0, 60, 1, 1.0));
    let (out, _) = run(&mut proc_, &mut t, 1_024, &[256]);
    assert!(out.peak() > 0.01);
    assert_eq!(tail(&mut proc_), TailLength::Infinite, "a held note does not end by itself");
    assert_eq!(counters.tail_changed.load(Ordering::Relaxed), 1, "the host is told the tail changed");
    // Host reset: silence at once, no tail, nothing held.
    proc_.reset();
    let mut none = Timeline::new();
    let (after, back) = run(&mut proc_, &mut none, 512, &[256]);
    assert!(after.l.iter().chain(after.r.iter()).all(|v| v.to_bits() == 0), "exact silence after reset");
    assert!(back.note_ends.is_empty(), "a reset reports no note ends: the host dropped the notes itself");
    assert_eq!(tail(&mut proc_), finite);
    assert_eq!(counters.tail_changed.load(Ordering::Relaxed), 2);
    // A stale off for the note that the reset removed is harmless; a new note plays, and
    // starts from the same warm state as the first note of a fresh engine (the serial restarted).
    let mut t = Timeline::new();
    t.at(0, native_off(0, 60, 1));
    t.at(0, native_on(0, 72, 2, 1.0));
    let (again, _) = run(&mut proc_, &mut t, 1_024, &[256]);
    let (fresh, _) = reference(&ParamValues::default(), &mut t, 1_024);
    assert!(again.peak() > 0.01);
    assert!(again.bit_equal(&fresh), "after a reset the plugin replays like a fresh engine");
    inst.plugin.deactivate(proc_.stop_processing());
}

#[test]
fn the_plugin_sleeps_when_idle_and_wakes_for_notes_and_parameters() {
    let entry = load_entry();
    let mut inst = instantiate(&entry);
    set_patch(&mut inst, &quick());
    let mut proc_ = start(&mut inst, 256);
    // One short note, then nothing; later a parameter alone; later a pitch-bend alone.
    let mut t = Timeline::new();
    t.note_id(1_000, 2_000, 0, 60, 1, 1.0);
    t.param(20_000, P::Rate, 2.0);
    t.at(60_000, EventKind::PitchBend { channel: 3, value: 1.0 });
    let frames = 96_000;
    let (expected, expected_ends) = reference(&quick(), &mut t, frames);
    let (out, back) = run(&mut proc_, &mut t, frames, &[256]);
    assert!(out.bit_equal(&expected), "sleeping changes nothing that is rendered: {:?}", out.difference(&expected));
    assert_eq!(back.note_ends, expected_ends);
    sleep_means_rest(&out, &back, &mut t, frames);
    let status_at = |frame: usize| back.statuses.iter().rev().find(|s| s.0 <= frame).unwrap().1;
    // Before the note: asleep from the first call (nothing sounds, nothing glides).
    assert_eq!(status_at(0), ProcessStatus::Sleep);
    assert_eq!(status_at(767), ProcessStatus::Sleep);
    // The call that carries the note-on, the held note and its 960-frame release: awake.
    for frame in [1_000, 2_000, 3_000, 3_839] {
        assert_eq!(status_at(frame), ProcessStatus::Continue, "frame {frame}");
    }
    let end = back.note_ends[0].0 as usize;
    assert_eq!(end, 3_000 + 960);
    // The call in which the release reaches zero, the end is reported and the decimator drains
    // (frames 3840 … 4095) is the one that says: nothing more is needed.
    assert_eq!(status_at(end), ProcessStatus::Sleep);
    assert!(out.l[end + 33..20_000].iter().all(|v| *v == 0.0), "exact silence from 33 frames after the end");
    assert_eq!(status_at(19_967), ProcessStatus::Sleep);
    // A parameter event alone wakes it: the 20 ms glide of Rate takes time, during which it must be processed.
    assert_eq!(status_at(20_000), ProcessStatus::Continue);
    assert_eq!(status_at(20_000 + 4_800), ProcessStatus::Continue, "100 ms later the smoother is still closing in");
    assert_eq!(status_at(59_903), ProcessStatus::Sleep, "and then it is at rest");
    // A controller alone wakes it too (the bend glides for a few tens of milliseconds).
    assert_eq!(status_at(60_000), ProcessStatus::Continue);
    assert_eq!(status_at(95_999), ProcessStatus::Sleep);
    // While asleep the output is exact silence and stays so however long the host keeps calling.
    let sleeping = back.statuses.iter().filter(|s| s.1 == ProcessStatus::Sleep).count();
    assert!(sleeping > 250, "most of this run is rest: {sleeping} of {} calls", back.statuses.len());
    assert_eq!(values_of(&mut inst).get(P::Rate), 2.0);
    inst.plugin.deactivate(proc_.stop_processing());
}

#[test]
fn a_zero_frame_flush_applies_parameters_only_and_is_visible_at_once() {
    let entry = load_entry();
    let mut inst = instantiate(&entry);
    set_patch(&mut inst, &quick());
    let mut proc_ = start(&mut inst, 256);
    let processes = inst.counters.processes.load(Ordering::Relaxed);
    {
        let mut handle = proc_.plugin_handle();
        let params = handle.get_extension::<PluginParams>().unwrap();
        let mut ev = EventBuffer::new();
        ev.push(&ParamValueEvent::new(0, ClapId::new(P::Rate.id()), Pckn::match_all(), 3.0));
        ev.push(&ParamValueEvent::new(0, ClapId::new(P::Rate.id()), Pckn::match_all(), 2.0)); // the later one wins
        ev.push(&ParamValueEvent::new(0, ClapId::new(P::Model.id()), Pckn::match_all(), 1.6)); // stepped: 2
        ev.push(&ParamValueEvent::new(0, ClapId::new(P::Width.id()), Pckn::match_all(), f64::NAN)); // ignored
        ev.push(&ParamValueEvent::new(0, ClapId::new(P::Attack.id()), Pckn::match_all(), 1.0e9)); // clamped
                                                                                                  // A note in a flush is not played: a flush carries parameters, and no time passes in it.
        ev.push(&NoteOnEvent::new(0, pckn(0, 60, 1), 1.0));
        let mut out = EventBuffer::new();
        params.flush_active(&mut handle, &InputEvents::from_buffer(&ev), &mut OutputEvents::from_buffer(&mut out));
        assert_eq!(out.len(), 0, "nothing to report back");
    }
    // Visible to the host and to a state save before any audio is rendered.
    let v = values_of(&mut inst);
    assert_eq!((v.get(P::Rate), v.get(P::Model), v.get(P::Width), v.get(P::Attack)), (2.0, 2.0, 0.35, 10_000.0));
    assert_eq!(AtState::from_bytes(&save_state(&mut inst)).unwrap().params, v);
    assert_eq!(
        inst.counters.processes.load(Ordering::Relaxed),
        processes + 1,
        "the flushed Rate started a glide: the plugin asks to be processed"
    );
    // The next rendered frames are the engine's with those values arriving at frame 0, and no note 60.
    let mut t = Timeline::new();
    t.at(0, native_on(0, 64, 2, 1.0));
    let (got, back) = run(&mut proc_, &mut t, 2_048, &[256]);
    let mut canonical = Timeline::new();
    canonical.param(0, P::Rate, 2.0).param(0, P::Model, 2.0).param(0, P::Attack, 10_000.0);
    canonical.at(0, native_on(0, 64, 2, 1.0));
    let (want, _) = reference(&quick(), &mut canonical, 2_048);
    assert!(got.bit_equal(&want), "{:?}", got.difference(&want));
    assert!(back.note_ends.is_empty());
    inst.plugin.deactivate(proc_.stop_processing());

    // Inactive: the main-thread flush writes the patch the next activation starts from.
    let mut inst = instantiate(&entry);
    {
        let mut handle = inst.plugin.inactive_plugin_handle().expect("plugin is inactive");
        let params = handle.get_extension::<PluginParams>().unwrap();
        let mut ev = EventBuffer::new();
        ev.push(&ParamValueEvent::new(0, ClapId::new(P::Rate.id()), Pckn::match_all(), 1.5));
        ev.push(&ParamValueEvent::new(0, ClapId::new(P::Attack.id()), Pckn::match_all(), 99_999.0));
        ev.push(&ParamValueEvent::new(0, ClapId::new(P::Dynamics.id()), Pckn::match_all(), f64::NAN));
        ev.push(&ParamValueEvent::new(0, ClapId::new(P::Seed.id()), Pckn::match_all(), 77.4));
        let mut out = EventBuffer::new();
        params.flush(&mut handle, &InputEvents::from_buffer(&ev), &mut OutputEvents::from_buffer(&mut out));
        assert_eq!(out.len(), 0, "nothing to report back");
    }
    let v = values_of(&mut inst);
    assert_eq!((v.get(P::Rate), v.get(P::Attack), v.get(P::Dynamics), v.get(P::Seed)), (1.5, 10_000.0, DESCRIPTORS[2].default, 77.0));
    let mut proc_ = start(&mut inst, 256);
    let mut t = Timeline::new();
    t.at(0, native_on(0, 60, 1, 1.0));
    let (got, _) = run(&mut proc_, &mut t, 1_024, &[256]);
    let (want, _) = reference(&v, &mut t, 1_024);
    assert!(got.bit_equal(&want));
    inst.plugin.deactivate(proc_.stop_processing());
}

#[test]
fn unsupported_configurations_are_refused_cleanly() {
    let entry = load_entry();
    for rate in [8_000.0, 31_999.0, 384_000.0, 0.0] {
        let mut inst = instantiate(&entry);
        let c = inst.counters.clone();
        assert!(inst.plugin.activate(move |_, _| HostAudio(c), config(rate, 256)).is_err(), "activation at {rate} Hz must fail");
        // The instance is still usable: parameters and state work, and a supported activation succeeds.
        assert_eq!(values_of(&mut inst), ParamValues::default());
        let mut proc_ = start(&mut inst, 256);
        let mut t = Timeline::new();
        t.at(0, native_on(0, 60, 1, 1.0));
        assert!(run(&mut proc_, &mut t, 512, &[256]).0.peak() > 0.0);
        inst.plugin.deactivate(proc_.stop_processing());
    }
    // Every documented rate activates, repeatedly, on one instance.
    let mut inst = instantiate(&entry);
    for round in 0..2 {
        for rate in [32_000.0, 44_100.0, 48_000.0, 88_200.0, 96_000.0, 176_400.0, 192_000.0] {
            let c = inst.counters.clone();
            let stopped = inst.plugin.activate(move |_, _| HostAudio(c), config(rate, 8192)).unwrap_or_else(|e| panic!("{rate}: {e}"));
            let mut proc_ = stopped.start_processing().expect("start_processing");
            let mut t = Timeline::new();
            t.note_id(0, 200, 0, 69, 1, 1.0);
            let (out, _) = run(&mut proc_, &mut t, 1_024, &[512]);
            let (want, _) = reference_at(&ParamValues::default(), rate, &mut t, 1_024);
            assert!(out.bit_equal(&want), "round {round}, {rate} Hz");
            inst.plugin.deactivate(proc_.stop_processing());
        }
    }
}

/// One call of `frames` frames with the given wire events on a sounding
/// instance; returns the output and what came back.
fn one_call(proc_: &mut StartedPluginAudioProcessor<TestHost>, ev: &EventBuffer, frames: usize) -> (Stereo, Returned) {
    let mut out = Stereo { l: vec![1.0; frames], r: vec![1.0; frames] };
    let mut back = Returned::default();
    call(proc_, ev, &mut out, 0, &mut back);
    (out, back)
}

#[test]
fn a_call_the_engine_rejects_is_silence_publishes_nothing_and_the_next_call_plays() {
    let entry = load_entry();
    let rate = |v: f64, at: u32| ParamValueEvent::new(at, ClapId::new(P::Rate.id()), Pckn::match_all(), v);
    let width = |v: f64, at: u32| ParamValueEvent::new(at, ClapId::new(P::Width.id()), Pckn::match_all(), v);
    // Three ways to be rejected.
    let out_of_order = || {
        let mut ev = EventBuffer::new();
        ev.push(&rate(3.0, 10));
        ev.push(&width(1.0, 5));
        ev
    };
    let outside = || {
        let mut ev = EventBuffer::new();
        ev.push(&rate(3.0, 0));
        ev.push(&width(1.0, 513)); // the block has frames 0 … 511; 512 would be the next call's first frame
        ev
    };
    let too_many = || {
        let mut ev = EventBuffer::with_capacity(MAX_EVENTS + 1);
        for i in 0..=MAX_EVENTS {
            ev.push(&rate(3.0, (i / 9) as u32));
        }
        ev.push(&width(1.0, 500));
        ev
    };
    // The budget is on what the host hands over, not on what the plugin can use: a list of more than
    // 4096 events is not traversed, even if nearly all of it is of types the plugin ignores.
    let too_long = || {
        let mut ev = EventBuffer::with_capacity(MAX_EVENTS + 1);
        ev.push(&rate(3.0, 0));
        for _ in 0..MAX_EVENTS - 1 {
            ev.push(&ParamModEvent::new(0, ClapId::new(P::Rate.id()), Pckn::match_all(), 0.1));
        }
        ev.push(&width(1.0, 0));
        ev
    };
    for (name, bad) in [
        ("offsets out of order", out_of_order()),
        ("an offset outside the block", outside()),
        ("4098 events", too_many()),
        ("4097 events, 4095 of them ignorable", too_long()),
    ] {
        let mut inst = instantiate(&entry);
        let mut proc_ = start(&mut inst, 512);
        // A sounding native note and an automated value the host can read back.
        let mut ev = EventBuffer::new();
        ev.push(&NoteOnEvent::new(0, pckn(0, 60, 1), 1.0));
        ev.push(&ParamValueEvent::new(0, ClapId::new(P::OutputDb.id()), Pckn::match_all(), 0.0));
        let (out, _) = one_call(&mut proc_, &ev, 512);
        assert!(out.peak() > 0.0);
        let before = values_of(&mut inst);
        assert_eq!(before.get(P::OutputDb), 0.0);
        // The rejected call.
        let (out, back) = one_call(&mut proc_, &bad, 512);
        assert!(out.l.iter().chain(out.r.iter()).all(|v| v.to_bits() == 0), "{name}: the rejected call is exact silence");
        assert_eq!(values_of(&mut inst), before, "{name}: none of the rejected call's values is published");
        assert_eq!(AtState::from_bytes(&save_state(&mut inst)).unwrap().params, before, "{name}: nor saved");
        assert_eq!(back.note_ends, vec![(0, 0, 60, 1)], "{name}: the sounding note was dropped, and reported as ended");
        assert!(back.values.is_empty() && back.gestures.is_empty());
        // The next call is normal: silence (the note is gone, the decimator was cleared), and the engine
        // still plays the values from before the rejected call.
        let (out, back) = one_call(&mut proc_, &EventBuffer::new(), 512);
        assert!(silent(&out) && back.note_ends.is_empty(), "{name}: nothing is left of the rejected call");
        let mut ev = EventBuffer::new();
        ev.push(&NoteOnEvent::new(0, pckn(0, 64, 2), 1.0));
        let (out, _) = one_call(&mut proc_, &ev, 512);
        assert!(out.peak() > 0.0, "{name}: the next valid call plays");
        // That note is the engine's second note with Rate and Width untouched by the rejected call:
        // the same engine history (the first call, every note dropped, one silent call) with no
        // trace of the rejected events. No time passed in the rejected call.
        let mut engine = Engine::new(PrepareSpec { sample_rate: FS, max_block: 512 }, &ParamValues::default()).unwrap();
        let mut t = Timeline::new();
        t.at(0, native_on(0, 60, 1, 1.0));
        t.param(0, P::OutputDb, 0.0);
        let _ = render_into(&mut engine, &mut t, 512, &[512]);
        engine.panic();
        let mut none = Timeline::new();
        let _ = render_into(&mut engine, &mut none, 512, &[512]);
        let mut t = Timeline::new();
        t.at(0, native_on(0, 64, 2, 1.0));
        let (want, _) = render_into(&mut engine, &mut t, 512, &[512]);
        assert!(out.bit_equal(&want), "{name}: the note after the rejection plays the patch from before it: {:?}", out.difference(&want));
        inst.plugin.deactivate(proc_.stop_processing());
    }
    // Exactly 4096 events is inside the budget: accepted, played, published.
    let mut inst = instantiate(&entry);
    let mut proc_ = start(&mut inst, 512);
    let mut ev = EventBuffer::with_capacity(MAX_EVENTS);
    ev.push(&NoteOnEvent::new(0, pckn(0, 60, 1), 1.0));
    for i in 1..MAX_EVENTS {
        ev.push(&rate(0.5 + (i % 7) as f64 * 0.25, (i / 9) as u32));
    }
    let (out, back) = one_call(&mut proc_, &ev, 512);
    assert!(out.peak() > 0.0 && back.note_ends.is_empty());
    assert_eq!(values_of(&mut inst).get(P::Rate), 0.5 + ((MAX_EVENTS - 1) % 7) as f64 * 0.25);
    inst.plugin.deactivate(proc_.stop_processing());
}

#[test]
fn malformed_and_unknown_events_are_dropped_without_touching_the_rest() {
    let entry = load_entry();
    let mut inst = instantiate(&entry);
    let mut proc_ = start(&mut inst, 512);
    // Malformed: wildcard note-ons, key and channel out of range, non-finite values, an unknown parameter.
    let mut ev = EventBuffer::new();
    ev.push(&NoteOnEvent::new(0, pckn(-1, 60, 1), 1.0));
    ev.push(&NoteOnEvent::new(0, pckn(0, -1, 1), 1.0));
    ev.push(&NoteOnEvent::new(0, Pckn::from_raw(-1, 0, 60, 1), 1.0));
    ev.push(&NoteOnEvent::new(0, pckn(16, 60, 1), 1.0));
    ev.push(&NoteOnEvent::new(0, pckn(0, 128, 1), 1.0));
    ev.push(&NoteOnEvent::new(0, pckn(0, 60, 1), f64::NAN));
    ev.push(&NoteOffEvent::new(0, pckn(99, 60, 1), 0.0));
    ev.push(&ParamValueEvent::new(0, ClapId::new(P::Rate.id()), Pckn::match_all(), f64::NAN));
    ev.push(&ParamValueEvent::new(0, ClapId::new(P::Rate.id()), Pckn::match_all(), f64::INFINITY));
    ev.push(&ParamValueEvent::new(0, ClapId::new(4242), Pckn::match_all(), 1.0));
    // A note for a port this plugin does not have.
    ev.push(&NoteOnEvent::new(0, Pckn::from_raw(3, 0, 60, 1), 1.0));
    let (out, back) = one_call(&mut proc_, &ev, 512);
    assert!(silent(&out), "no malformed event started a note");
    assert!(back.note_ends.is_empty());
    assert_eq!(values_of(&mut inst), ParamValues::default(), "no malformed value changed the patch");
    // Finite out-of-range automation clamps; stepped values round.
    let mut ev = EventBuffer::new();
    ev.push(&ParamValueEvent::new(0, ClapId::new(P::Rate.id()), Pckn::match_all(), 99.0));
    ev.push(&ParamValueEvent::new(0, ClapId::new(P::OutputDb.id()), Pckn::match_all(), -500.0));
    ev.push(&ParamValueEvent::new(0, ClapId::new(P::Seed.id()), Pckn::match_all(), 1234.5));
    one_call(&mut proc_, &ev, 512);
    let v = values_of(&mut inst);
    assert_eq!((v.get(P::Rate), v.get(P::OutputDb), v.get(P::Seed)), (4.0, -60.0, 1235.0));
    inst.plugin.deactivate(proc_.stop_processing());

    // Well-formed events of types this plugin does not implement (parameter modulation, MIDI 2,
    // gesture markers) and events it cannot use, mixed into a performance: the audio and the note
    // ends are exactly those of the performance alone.
    let mut plain = Timeline::new();
    plain.note_id(0, 3_000, 0, 57, 1, 1.0).note_id(300, 2_000, 0, 64, 2, 0.5).param(1_000, P::Rate, 2.0);
    let frames = 6_000;
    let (expected, expected_ends) = reference(&quick(), &mut plain, frames);
    let mut inst = instantiate(&entry);
    set_patch(&mut inst, &quick());
    let mut proc_ = start(&mut inst, 512);
    let events = plain.events().to_vec();
    let mut out = Stereo::silence(frames);
    let mut back = Returned::default();
    let mut next = 0;
    for pos in (0..frames).step_by(500) {
        let mut ev = EventBuffer::new();
        let noise = |ev: &mut EventBuffer, at: u32| {
            ev.push(&ParamModEvent::new(at, ClapId::new(P::Rate.id()), Pckn::match_all(), 0.5));
            ev.push(&Midi2Event::new(at, 0, [0x4090_3C00, 0xFFFF_0000, 0, 0]));
            ev.push(&ParamGestureBeginEvent::new(at, ClapId::new(P::Rate.id())));
            ev.push(&MidiEvent::new(at, 0, [0xB0, 7, 0]));
            ev.push(&NoteOnEvent::new(at, Pckn::from_raw(1, 0, 60, 50), 1.0));
            ev.push(&ParamValueEvent::new(at, ClapId::new(99), Pckn::match_all(), 0.0));
        };
        noise(&mut ev, 0);
        while next < events.len() && (events[next].0 as usize) < pos + 500 {
            let at = (events[next].0 as usize - pos) as u32;
            push_event(&mut ev, at, &events[next].1);
            noise(&mut ev, at);
            next += 1;
        }
        noise(&mut ev, 499);
        let mut block = Stereo::silence(500);
        call(&mut proc_, &ev, &mut block, pos, &mut back);
        out.l[pos..pos + 500].copy_from_slice(&block.l);
        out.r[pos..pos + 500].copy_from_slice(&block.r);
    }
    assert!(out.bit_equal(&expected), "{:?}", out.difference(&expected));
    assert_eq!(back.note_ends, expected_ends);
    assert!(back.values.is_empty() && back.gestures.is_empty());
    inst.plugin.deactivate(proc_.stop_processing());
}

#[test]
fn the_allocation_guard_observes_the_statically_linked_adapter() {
    // Positive control: activation allocates (engine, tables, event buffer) and the guard sees it.
    let (mut inst, _core) = instantiate_static();
    let c = inst.counters.clone();
    let (proc_, heap) = alloc_guard::guarded(|| inst.plugin.activate(move |_, _| HostAudio(c), config(FS, 256)).expect("activate"));
    assert!(heap.allocs > 3, "activation must be seen allocating: {heap:?}");
    let (_, heap) = alloc_guard::guarded(|| inst.plugin.deactivate(proc_));
    assert!(heap.frees > 3, "deactivation must be seen freeing: {heap:?}");
    // And it is the same plugin as the shared library: same audio.
    let mut t = performance();
    let (mut inst, _core) = instantiate_static();
    set_patch(&mut inst, &quick());
    let mut proc_ = start(&mut inst, 512);
    let (out, _) = run(&mut proc_, &mut t, 12_000, &[512]);
    inst.plugin.deactivate(proc_.stop_processing());
    let dynamic = load_entry();
    let mut inst = instantiate(&dynamic);
    set_patch(&mut inst, &quick());
    let mut proc_ = start(&mut inst, 512);
    let (out_dynamic, _) = run(&mut proc_, &mut t, 12_000, &[512]);
    inst.plugin.deactivate(proc_.stop_processing());
    assert!(out.bit_equal(&out_dynamic) && out.peak() > 0.01);
}

#[test]
fn process_flush_and_reset_do_not_allocate_or_free_under_worst_case_load() {
    let (mut inst, core) = instantiate_static();
    // Worst case for the adapter: Thomas in Orbit at Rate 4 (every tick at the step cap), constant
    // stealing, dense automation, telemetry on as with an open editor, and the editor editing.
    let worst = ParamValues::default().with(P::Model, 2.0).with(P::Mode, 0.0).with(P::Rate, 4.0).with(P::Release, 50.0);
    set_patch(&mut inst, &worst);
    let port = attractor_clap::editor_port(&core);
    port.telemetry().expect("the adapter has telemetry").set_enabled(true);
    // Announced blocks of 1024 frames; some calls are longer than that.
    let mut started = start(&mut inst, 1024);
    let mut rng = Rng(5);
    let mut out = Stereo::silence(8192);
    let mut out_ports = AudioPorts::with_capacity(2, 1);
    let mut out_buf = EventBuffer::with_capacity(16_384);
    let mut total = alloc_guard::HeapUse::NONE;
    let mut heard = 0.0f32;
    for round in 0..72 {
        let frames = [1usize, 7, 64, 127, 256, 511, 1024, 8192][round % 8];
        let mut ev = EventBuffer::with_capacity(4_200);
        // Rounds 9, 19, …: the full 4096 events; round 35: one more than admitted (a rejected call);
        // round 45: offsets out of order (rejected too).
        let count = if round == 35 {
            4_097
        } else if round % 10 == 9 {
            4_096
        } else {
            60 + round
        };
        let mut offsets: Vec<u32> = (0..count).map(|_| rng.below(frames as u64) as u32).collect();
        offsets.sort();
        if round == 45 {
            offsets.reverse();
        }
        for (i, at) in offsets.into_iter().enumerate() {
            match rng.below(8) {
                0..=2 => ev.push(&NoteOnEvent::new(
                    at,
                    pckn(rng.below(16) as i16, 30 + rng.below(70) as i16, (round * 10_000 + i) as i32),
                    rng.unit(),
                )),
                3 => ev.push(&NoteOffEvent::new(at, pckn(-1, 30 + rng.below(70) as i16, -1), 0.0)),
                4 => ev.push(&MidiEvent::new(at, 0, [0xB0 | rng.below(16) as u8, 64, rng.below(128) as u8])),
                5 => ev.push(&MidiEvent::new(at, 0, [0x90 | rng.below(16) as u8, 30 + rng.below(70) as u8, rng.below(128) as u8])),
                6 => ev.push(&MidiEvent::new(at, 0, [0xE0 | rng.below(16) as u8, rng.below(128) as u8, rng.below(128) as u8])),
                _ => {
                    // Everything but the two latched choices, so the load stays the worst one.
                    let d = &DESCRIPTORS[2 + rng.below(PARAM_COUNT as u64 - 2) as usize];
                    let plain = if d.id == P::Rate { 4.0 } else { d.to_plain(rng.unit()) };
                    ev.push(&ParamValueEvent::new(at, ClapId::new(d.id.id()), Pckn::match_all(), plain));
                }
            }
        }
        // The editor edits and presses its panic button now and then (queued outside the guarded call).
        if round % 6 == 3 {
            assert!(port.begin(P::Width));
            port.set(P::Width, rng.unit());
            port.end(P::Width);
        }
        if round == 50 {
            port.panic();
        }
        out_buf.clear();
        let mut out_audio = out_ports.with_output_buffers([AudioPortBuffer {
            latency: 0,
            channels: AudioPortBufferType::f32_output_only([&mut out.l[..frames], &mut out.r[..frames]]),
        }]);
        let in_events = InputEvents::from_buffer(&ev);
        let mut out_events = OutputEvents::from_buffer(&mut out_buf);
        let (status, heap) =
            alloc_guard::guarded(|| started.process(&InputAudioBuffers::empty(), &mut out_audio, &in_events, &mut out_events, None, None));
        status.expect("process");
        assert_eq!(
            heap,
            alloc_guard::HeapUse::NONE,
            "round {round} ({frames} frames, {count} events): heap activity inside clap_plugin.process"
        );
        total = alloc_guard::HeapUse { allocs: total.allocs + heap.allocs, frees: total.frees + heap.frees };
        heard = heard.max(out.l[..frames].iter().fold(0.0f32, |a, v| a.max(v.abs())));
        assert!(out.l[..frames].iter().chain(out.r[..frames].iter()).all(|v| v.is_finite() && v.abs() <= 0.99));
        // A zero-frame flush on the audio thread, with automation, under the guard.
        if round % 5 == 2 {
            let mut handle = started.plugin_handle();
            let params = handle.get_extension::<PluginParams>().unwrap();
            let mut flush_in = EventBuffer::with_capacity(64);
            for k in 0..40 {
                let d = &DESCRIPTORS[2 + k % (PARAM_COUNT - 2)];
                flush_in.push(&ParamValueEvent::new(0, ClapId::new(d.id.id()), Pckn::match_all(), d.to_plain(rng.unit())));
            }
            flush_in.push(&ParamValueEvent::new(0, ClapId::new(P::Rate.id()), Pckn::match_all(), 4.0));
            out_buf.clear();
            let flush_events = InputEvents::from_buffer(&flush_in);
            let mut flush_out = OutputEvents::from_buffer(&mut out_buf);
            let (_, heap) = alloc_guard::guarded(|| params.flush_active(&mut handle, &flush_events, &mut flush_out));
            assert_eq!(heap, alloc_guard::HeapUse::NONE, "round {round}: heap activity inside clap_plugin_params.flush");
        }
        // The editor's side of the rings is drained off the audio thread, as an open editor does.
        port.telemetry().unwrap().drain_trajectory(|_| {});
        port.telemetry().unwrap().drain_scope(|_, _| {});
        let _ = port.meter();
    }
    assert_eq!(core.rejected_calls(), 2, "the two malformed rounds were rejected, under the guard like the rest");
    assert!(heard > 0.01, "the load really played: peak {heard}");
    let (_, heap) = alloc_guard::guarded(|| started.reset());
    assert_eq!(heap, alloc_guard::HeapUse::NONE, "clap_plugin.reset touched the heap");
    assert_eq!(total, alloc_guard::HeapUse::NONE);
    inst.plugin.deactivate(started.stop_processing());
}

#[test]
fn instances_are_independent() {
    let entry = load_entry();
    let mut a = instantiate(&entry);
    let mut b = instantiate(&entry);
    let mut pa = start(&mut a, 256);
    let mut pb = start(&mut b, 256);
    let mut t = Timeline::new();
    t.at(0, native_on(0, 60, 1, 1.0));
    t.at(0, EventKind::Sustain { channel: 0, down: true });
    t.at(0, EventKind::PitchBend { channel: 0, value: 1.0 });
    t.at(0, EventKind::Param { id: P::Rate, plain: 2.9 });
    t.at(0, EventKind::Param { id: P::Seed, plain: 7.0 });
    let (out_a, _) = run(&mut pa, &mut t, 2_048, &[256]);
    let mut none = Timeline::new();
    let (out_b, back_b) = run(&mut pb, &mut none, 2_048, &[256]);
    assert!(out_a.peak() > 0.01);
    assert!(silent(&out_b), "the second instance heard nothing of the first");
    assert!(back_b.statuses.iter().all(|s| s.1 == ProcessStatus::Sleep));
    assert_eq!(values_of(&mut b), ParamValues::default());
    assert_eq!((values_of(&mut a).get(P::Rate), values_of(&mut a).get(P::Seed)), (2.9, 7.0));
    // b plays the plain default patch from its own note serial: the same as a fresh engine after the same silence.
    let mut note = Timeline::new();
    note.note_id(0, 500, 0, 60, 1, 1.0);
    let (got, _) = run(&mut pb, &mut note, 4_096, &[256]);
    let mut later = Timeline::new();
    later.note_id(2_048, 500, 0, 60, 1, 1.0);
    let (want, _) = reference(&ParamValues::default(), &mut later, 2_048 + 4_096);
    assert!(got.peak() > 0.01 && got.l[..] == want.l[2_048..] && got.r[..] == want.r[2_048..]);
    a.plugin.deactivate(pa.stop_processing());
    b.plugin.deactivate(pb.stop_processing());
}
