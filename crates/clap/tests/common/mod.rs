//! A minimal CLAP host for the AT-09 tests (clack-host): it loads the built
//! plugin library through its real `clap_entry`, counts what the plugin
//! asks of it, puts canonical events on the wire and collects what comes
//! back. Nothing here calls the engine except to compute expected output.
#![allow(dead_code)]
#![allow(clippy::unnecessary_mut_passed)] // host extension wrappers differ in which calls take `&mut`

use at_core::analysis::{render, Stereo, Timeline};
use at_core::midi::{EventKind, Origin};
use at_core::params::{ParamId as P, ParamValues, DESCRIPTORS};
use at_core::state::PluginState as AtState;
use clack_extensions::params::{
    HostParams, HostParamsImplMainThread, HostParamsImplShared, ParamClearFlags, ParamRescanFlags, PluginParams,
};
use clack_extensions::state::PluginState;
use clack_extensions::tail::{HostTail, HostTailImpl};
use clack_host::events::event_types::{MidiEvent, NoteChokeEvent, NoteOffEvent, NoteOnEvent, ParamValueEvent};
use clack_host::events::io::EventBuffer;
use clack_host::events::spaces::CoreEventSpace;
use clack_host::events::Pckn;
use clack_host::prelude::*;
use clack_host::utils::ClapId;
use std::ffi::CString;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

/// What the plugin asked of the host.
#[derive(Default)]
pub struct Counters {
    pub callbacks: AtomicU32,
    pub flushes: AtomicU32,
    pub processes: AtomicU32,
    pub restarts: AtomicU32,
    pub tail_changed: AtomicU32,
    pub rescans: AtomicU32,
}

impl Counters {
    pub fn get(&self, counter: &AtomicU32) -> u32 {
        counter.load(Ordering::Relaxed)
    }
}

pub struct HostShared(pub Arc<Counters>);

impl<'a> SharedHandler<'a> for HostShared {
    fn request_restart(&self) {
        self.0.restarts.fetch_add(1, Ordering::Relaxed);
    }
    fn request_process(&self) {
        self.0.processes.fetch_add(1, Ordering::Relaxed);
    }
    fn request_callback(&self) {
        self.0.callbacks.fetch_add(1, Ordering::Relaxed);
    }
}

impl HostParamsImplShared for HostShared {
    fn request_flush(&self) {
        self.0.flushes.fetch_add(1, Ordering::Relaxed);
    }
}

pub struct HostMain(pub Arc<Counters>);

impl<'a> MainThreadHandler<'a> for HostMain {}

impl HostParamsImplMainThread for HostMain {
    fn rescan(&self, _flags: ParamRescanFlags) {
        self.0.rescans.fetch_add(1, Ordering::Relaxed);
    }
    fn clear(&self, _param_id: ClapId, _flags: ParamClearFlags) {}
}

pub struct HostAudio(pub Arc<Counters>);

impl<'a> AudioProcessorHandler<'a> for HostAudio {}

impl HostTailImpl for HostAudio {
    fn changed(&mut self) {
        self.0.tail_changed.fetch_add(1, Ordering::Relaxed);
    }
}

pub struct TestHost;

impl HostHandlers for TestHost {
    type Shared<'a> = HostShared;
    type MainThread<'a> = HostMain;
    type AudioProcessor<'a> = HostAudio;

    fn declare_extensions(builder: &mut HostExtensions<Self>, _shared: &Self::Shared<'_>) {
        builder.register::<HostParams>().register::<HostTail>();
    }
}

/// Path of the plugin library that Cargo built for this test run. It sits
/// next to the test executable (`target/<profile>/deps`); the copy one
/// level up is only refreshed by `cargo build` and may be stale.
pub fn library_path() -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    let name = if cfg!(windows) { "attractor_clap.dll" } else { "libattractor_clap.so" };
    let path = exe.parent().unwrap().join(name);
    assert!(path.is_file(), "plugin library not found at {}", path.display());
    path
}

/// The shared library, loaded with `dlopen` through its exported `clap_entry`.
pub fn load_entry() -> PluginEntry {
    // SAFETY: loads this repository's own freshly built CLAP library.
    unsafe { PluginEntry::load(library_path()) }.expect("clap_entry must load")
}

/// The same plugin, linked into the test executable instead of loaded from
/// the shared library.
///
/// A dynamically loaded Rust library carries its own allocator and its own
/// statics: what it allocates never passes through the test executable's
/// counting allocator, and its instances' cores cannot be reached. The
/// adapter's code is therefore also linked statically (the crate is built
/// as a library too) and driven through the very same `clap_entry`
/// descriptor and C function table.
pub fn static_entry() -> PluginEntry {
    // SAFETY: the descriptor is this crate's own exported entry, compiled into this executable.
    unsafe { PluginEntry::load_from_raw(&attractor_clap::clap_entry, c"/in-process/Attractor.clap") }.expect("in-process clap_entry")
}

pub struct Instance {
    pub counters: Arc<Counters>,
    pub plugin: PluginInstance<TestHost>,
}

pub fn instantiate(entry: &PluginEntry) -> Instance {
    let counters = Arc::new(Counters::default());
    let info = HostInfo::new("at-test-host", "attractor", "https://example.invalid", "0.0.0").unwrap();
    let id = CString::new(at_core::CLAP_ID).unwrap();
    let (c1, c2) = (counters.clone(), counters.clone());
    let plugin = PluginInstance::<TestHost>::new(move |_| HostShared(c1), move |_| HostMain(c2), entry, &id, &info).expect("create plugin");
    Instance { counters, plugin }
}

/// Serializes the creation of statically linked instances, so the core of a
/// new one can be told from every other in `attractor_clap::live_cores`.
static CREATING: Mutex<()> = Mutex::new(());

/// A statically linked instance together with its core: what the editor
/// window of that instance would be given.
pub fn instantiate_static() -> (Instance, Arc<attractor_clap::Core>) {
    let _one_at_a_time = CREATING.lock().unwrap_or_else(|p| p.into_inner());
    let before = attractor_clap::live_cores();
    let inst = instantiate(&static_entry());
    let mut new: Vec<_> = attractor_clap::live_cores().into_iter().filter(|c| !before.iter().any(|b| Arc::ptr_eq(b, c))).collect();
    assert_eq!(new.len(), 1, "exactly one core belongs to the instance just created");
    (inst, new.remove(0))
}

pub const FS: f64 = 48_000.0;

pub fn config(rate: f64, max: u32) -> PluginAudioConfiguration {
    PluginAudioConfiguration { sample_rate: rate, min_frames_count: 1, max_frames_count: max }
}

/// The patch the render tests use: the default with a short release, so
/// notes end (and are reported) inside the rendered stretch.
pub fn quick() -> ParamValues {
    ParamValues::default().with(P::Release, 20.0)
}

pub fn save_state(inst: &mut Instance) -> Vec<u8> {
    let mut handle = inst.plugin.plugin_handle();
    let state = handle.get_extension::<PluginState>().expect("state extension");
    let mut bytes = Vec::new();
    state.save(&mut handle, &mut bytes).expect("state.save");
    bytes
}

pub fn load_state(inst: &mut Instance, bytes: &[u8]) -> bool {
    let mut handle = inst.plugin.plugin_handle();
    let state = handle.get_extension::<PluginState>().expect("state extension");
    state.load(&mut handle, &mut std::io::Cursor::new(bytes)).is_ok()
}

/// Every parameter as the host reads it back.
pub fn values_of(inst: &mut Instance) -> ParamValues {
    let mut h = inst.plugin.plugin_handle();
    let params = h.get_extension::<PluginParams>().unwrap();
    ParamValues(std::array::from_fn(|i| params.get_value(&mut h, ClapId::new(DESCRIPTORS[i].id.id())).unwrap()))
}

/// Loads `values` through the state extension.
pub fn set_patch(inst: &mut Instance, values: &ParamValues) {
    assert!(load_state(inst, &AtState::new(*values).to_bytes()), "state.load");
}

pub fn start_at(inst: &mut Instance, rate: f64, max: u32) -> StartedPluginAudioProcessor<TestHost> {
    let c = inst.counters.clone();
    inst.plugin.activate(move |_, _| HostAudio(c), config(rate, max)).expect("activate").start_processing().expect("start_processing")
}

pub fn start(inst: &mut Instance, max: u32) -> StartedPluginAudioProcessor<TestHost> {
    start_at(inst, FS, max)
}

pub fn pckn(channel: i16, key: i16, note_id: i32) -> Pckn {
    Pckn::from_raw(0, channel, key, note_id)
}

/// The 14-bit MIDI pitch-bend word of a canonical bend value.
pub fn bend_word(value: f32) -> i32 {
    if value >= 0.0 {
        8192 + (value * 8191.0).round() as i32
    } else {
        8192 + (value * 8192.0).round() as i32
    }
}

/// The canonical bend value of a 14-bit word offset `raw` (`-8192..=8191`),
/// exactly as the MIDI decoder computes it.
pub fn bend_value(raw: i32) -> f32 {
    if raw >= 0 {
        raw as f32 / 8191.0
    } else {
        raw as f32 / 8192.0
    }
}

/// Encodes one canonical event as the CLAP event a host would send: native
/// note events for notes of native origin, MIDI 1.0 messages for notes of
/// MIDI origin and for every controller.
pub fn push_event(buf: &mut EventBuffer, time: u32, kind: &EventKind) {
    match *kind {
        EventKind::NoteOn { origin: Origin::Native, channel, key, note_id, velocity } => {
            buf.push(&NoteOnEvent::new(time, pckn(channel as i16, key as i16, note_id), velocity as f64));
        }
        EventKind::NoteOn { origin: Origin::Midi, channel, key, velocity, .. } => {
            let v = (velocity * 127.0).round().clamp(1.0, 127.0) as u8;
            buf.push(&MidiEvent::new(time, 0, [0x90 | channel, key, v]));
        }
        EventKind::NoteOff { origin: Origin::Native, addr } => {
            buf.push(&NoteOffEvent::new(time, pckn(addr.channel, addr.key, addr.note_id), 0.0));
        }
        EventKind::NoteOff { origin: Origin::Midi, addr } => {
            buf.push(&MidiEvent::new(time, 0, [0x80 | addr.channel as u8, addr.key as u8, 0]));
        }
        EventKind::NoteChoke { addr } => buf.push(&NoteChokeEvent::new(time, pckn(addr.channel, addr.key, addr.note_id))),
        EventKind::Param { id, plain } => buf.push(&ParamValueEvent::new(time, ClapId::new(id.id()), Pckn::match_all(), plain)),
        EventKind::PitchBend { channel, value } => {
            let raw = bend_word(value);
            buf.push(&MidiEvent::new(time, 0, [0xE0 | channel, (raw & 0x7F) as u8, (raw >> 7) as u8]));
        }
        EventKind::Sustain { channel, down } => buf.push(&MidiEvent::new(time, 0, [0xB0 | channel, 64, if down { 127 } else { 0 }])),
        EventKind::AllNotesOff { channel } => buf.push(&MidiEvent::new(time, 0, [0xB0 | channel, 123, 0])),
        EventKind::AllSoundOff { channel } => buf.push(&MidiEvent::new(time, 0, [0xB0 | channel, 120, 0])),
        EventKind::ResetControllers { channel } => buf.push(&MidiEvent::new(time, 0, [0xB0 | channel, 121, 0])),
    }
}

/// What the plugin sent back.
#[derive(Default, Debug)]
pub struct Returned {
    /// `(absolute frame, channel, key, note_id)` of every NOTE_END.
    pub note_ends: Vec<(u64, i16, i16, i32)>,
    /// `(parameter, plain value)` of every PARAM_VALUE.
    pub values: Vec<(P, f64)>,
    /// `(is begin, parameter)` of every gesture event.
    pub gestures: Vec<(bool, P)>,
    /// The status of every call and the frame it started at.
    pub statuses: Vec<(usize, ProcessStatus)>,
}

/// Sorts what one call returned into `back`; `pos` is the call's first frame.
pub fn collect(out_buf: &EventBuffer, pos: usize, back: &mut Returned) {
    for e in out_buf.iter() {
        let at = pos as u64 + e.header().time() as u64;
        match e.as_core_event() {
            Some(CoreEventSpace::NoteEnd(n)) => {
                let raw = n.as_raw();
                assert_eq!(raw.port_index, 0, "NOTE_END names the one note port");
                back.note_ends.push((at, raw.channel, raw.key, raw.note_id));
            }
            Some(CoreEventSpace::ParamValue(v)) => back.values.push((P::from_id(v.param_id().unwrap().get()).unwrap(), v.value())),
            Some(CoreEventSpace::ParamGestureBegin(g)) => back.gestures.push((true, P::from_id(g.param_id().unwrap().get()).unwrap())),
            Some(CoreEventSpace::ParamGestureEnd(g)) => back.gestures.push((false, P::from_id(g.param_id().unwrap().get()).unwrap())),
            other => panic!("the plugin sent an event it does not declare: {other:?}"),
        }
    }
}

/// One `process` call with the given wire events; the output replaces `out`.
pub fn call(proc_: &mut StartedPluginAudioProcessor<TestHost>, ev: &EventBuffer, out: &mut Stereo, pos: usize, back: &mut Returned) {
    let mut ports = AudioPorts::with_capacity(2, 1);
    let mut out_buf = EventBuffer::new();
    let status = {
        let mut audio = ports.with_output_buffers([AudioPortBuffer {
            latency: 0,
            channels: AudioPortBufferType::f32_output_only([&mut out.l[..], &mut out.r[..]]),
        }]);
        proc_
            .process(
                &InputAudioBuffers::empty(),
                &mut audio,
                &InputEvents::from_buffer(ev),
                &mut OutputEvents::from_buffer(&mut out_buf),
                None,
                None,
            )
            .expect("process must succeed")
    };
    back.statuses.push((pos, status));
    collect(&out_buf, pos, back);
}

/// Renders `frames` frames of `timeline` through an activated processor,
/// cut into blocks cycling through `blocks`, each event at its sample
/// offset inside its block.
pub fn run(
    proc_: &mut StartedPluginAudioProcessor<TestHost>,
    timeline: &mut Timeline,
    frames: usize,
    blocks: &[usize],
) -> (Stereo, Returned) {
    let mut out = Stereo::silence(frames);
    let mut out_ports = AudioPorts::with_capacity(2, 1);
    let mut back = Returned::default();
    let events = timeline.events().to_vec();
    let (mut pos, mut b, mut next) = (0usize, 0usize, 0usize);
    while pos < frames {
        let len = blocks[b % blocks.len()].min(frames - pos);
        b += 1;
        let mut ev_buf = EventBuffer::new();
        while next < events.len() && (events[next].0 as usize) < pos + len {
            push_event(&mut ev_buf, (events[next].0 as usize - pos) as u32, &events[next].1);
            next += 1;
        }
        let mut out_buf = EventBuffer::new();
        let status = {
            let mut out_audio = out_ports.with_output_buffers([AudioPortBuffer {
                latency: 0,
                channels: AudioPortBufferType::f32_output_only([&mut out.l[pos..pos + len], &mut out.r[pos..pos + len]]),
            }]);
            proc_
                .process(
                    &InputAudioBuffers::empty(),
                    &mut out_audio,
                    &InputEvents::from_buffer(&ev_buf),
                    &mut OutputEvents::from_buffer(&mut out_buf),
                    None,
                    None,
                )
                .expect("process must succeed")
        };
        back.statuses.push((pos, status));
        collect(&out_buf, pos, &mut back);
        pos += len;
    }
    (out, back)
}

/// The canonical timeline as the engine renders it, with the ends of its
/// native notes (the ones the adapter reports).
pub fn reference_at(values: &ParamValues, rate: f64, timeline: &mut Timeline, frames: usize) -> (Stereo, Vec<(u64, i16, i16, i32)>) {
    let (out, log) = render(values, rate, timeline, frames, &[64]);
    assert_eq!(log.last.rejected_calls, 0, "the canonical timeline is admitted");
    let ends = log
        .note_ends
        .iter()
        .filter(|(_, n)| n.origin == Origin::Native)
        .map(|(at, n)| (*at, n.channel as i16, n.key as i16, n.note_id))
        .collect();
    (out, ends)
}

pub fn reference(values: &ParamValues, timeline: &mut Timeline, frames: usize) -> (Stereo, Vec<(u64, i16, i16, i32)>) {
    reference_at(values, FS, timeline, frames)
}

/// `true` if every sample is exactly zero.
pub fn silent(audio: &Stereo) -> bool {
    audio.l.iter().chain(audio.r.iter()).all(|v| *v == 0.0)
}
