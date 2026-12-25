//! AT-10 (and the ABI side of AT-04 … AT-07): the built module is loaded
//! with `dlopen`, its factory is obtained from the exported
//! `GetPluginFactory`, and the processor and controller are driven through
//! their COM interfaces by a small host written in this file.
//!
//! The audio a host gets through the ABI is compared bit for bit with the
//! core engine fed the same canonical event sequence (`at_core::analysis`).
#![allow(clippy::unnecessary_cast)] // binding integer types differ per platform
#![allow(non_snake_case)]

use at_core::analysis::{render, render_into, Rng, Stereo, Timeline};
use at_core::engine::{release_tail_frames, Engine, PrepareSpec};
use at_core::midi::{EventBuffer, EventKind, NoteAddr, Origin, MAX_EVENTS};
use at_core::params::{ParamId as P, ParamValues, DESCRIPTORS, PARAM_COUNT};
use at_core::presets::FACTORY;
use at_core::state::PluginState;
use attractor_vst3::{
    midi_param, midi_param_id, MidiKind, CONTROLLER_CID, MIDI_PARAM_BASE, MIDI_PARAM_COUNT, PROCESSOR_CID, SUBCATEGORIES,
};
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_void, CStr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use vst3::Steinberg::Vst::*;
use vst3::Steinberg::*;
use vst3::{Class, ComPtr, ComWrapper, Interface};

#[path = "../../../test-support/alloc_guard.rs"]
mod alloc_guard;

#[global_allocator]
static ALLOC: alloc_guard::Counting = alloc_guard::Counting;

const FS: f64 = 48_000.0;

// ---- Host-side objects ------------------------------------------------------

/// In-memory `IBStream`.
struct MemStream {
    data: RefCell<Vec<u8>>,
    pos: Cell<usize>,
}

impl Class for MemStream {
    type Interfaces = (IBStream,);
}

impl IBStreamTrait for MemStream {
    unsafe fn read(&self, buffer: *mut c_void, numBytes: int32, numBytesRead: *mut int32) -> tresult {
        let data = self.data.borrow();
        let n = (numBytes.max(0) as usize).min(data.len() - self.pos.get());
        // SAFETY: the plugin passes a buffer of at least `numBytes` bytes.
        unsafe { std::ptr::copy_nonoverlapping(data[self.pos.get()..].as_ptr(), buffer as *mut u8, n) };
        self.pos.set(self.pos.get() + n);
        if !numBytesRead.is_null() {
            // SAFETY: checked for null.
            unsafe { *numBytesRead = n as int32 };
        }
        kResultOk
    }
    unsafe fn write(&self, buffer: *mut c_void, numBytes: int32, numBytesWritten: *mut int32) -> tresult {
        let n = numBytes.max(0) as usize;
        // SAFETY: the plugin passes a buffer of `numBytes` readable bytes.
        let src = unsafe { std::slice::from_raw_parts(buffer as *const u8, n) };
        self.data.borrow_mut().extend_from_slice(src);
        if !numBytesWritten.is_null() {
            // SAFETY: checked for null.
            unsafe { *numBytesWritten = n as int32 };
        }
        kResultOk
    }
    unsafe fn seek(&self, _pos: int64, _mode: int32, _result: *mut int64) -> tresult {
        kNotImplemented
    }
    unsafe fn tell(&self, _pos: *mut int64) -> tresult {
        kNotImplemented
    }
}

fn stream(bytes: &[u8]) -> (ComWrapper<MemStream>, ComPtr<IBStream>) {
    let w = ComWrapper::new(MemStream { data: RefCell::new(bytes.to_vec()), pos: Cell::new(0) });
    let p = w.to_com_ptr::<IBStream>().unwrap();
    (w, p)
}

struct Queue {
    id: u32,
    points: Vec<(i32, f64)>,
    /// When not zero, the point count the queue claims to have (a host that lies).
    claim: i32,
}

impl Class for Queue {
    type Interfaces = (IParamValueQueue,);
}

impl IParamValueQueueTrait for Queue {
    unsafe fn getParameterId(&self) -> ParamID {
        self.id
    }
    unsafe fn getPointCount(&self) -> int32 {
        if self.claim != 0 {
            self.claim
        } else {
            self.points.len() as int32
        }
    }
    unsafe fn getPoint(&self, index: int32, sampleOffset: *mut int32, value: *mut ParamValue) -> tresult {
        match usize::try_from(index).ok().and_then(|i| self.points.get(i)) {
            Some((o, v)) => {
                // SAFETY: the plugin passes valid out-pointers.
                unsafe {
                    *sampleOffset = *o;
                    *value = *v;
                }
                kResultOk
            }
            None => kResultFalse,
        }
    }
    unsafe fn addPoint(&self, _sampleOffset: int32, _value: ParamValue, _index: *mut int32) -> tresult {
        kNotImplemented
    }
}

struct Changes {
    queues: Vec<ComPtr<IParamValueQueue>>,
}

impl Class for Changes {
    type Interfaces = (IParameterChanges,);
}

impl IParameterChangesTrait for Changes {
    unsafe fn getParameterCount(&self) -> int32 {
        self.queues.len() as int32
    }
    unsafe fn getParameterData(&self, index: int32) -> *mut IParamValueQueue {
        self.queues.get(index as usize).map(|q| q.as_ptr()).unwrap_or(std::ptr::null_mut())
    }
    unsafe fn addParameterData(&self, _id: *const ParamID, _index: *mut int32) -> *mut IParamValueQueue {
        // Like rawDAWg: output parameter changes are not accepted.
        std::ptr::null_mut()
    }
}

/// The host's event list for one block.
struct Events {
    events: Vec<Event>,
}

impl Class for Events {
    type Interfaces = (IEventList,);
}

impl IEventListTrait for Events {
    unsafe fn getEventCount(&self) -> int32 {
        self.events.len() as int32
    }
    unsafe fn getEvent(&self, index: int32, e: *mut Event) -> tresult {
        match self.events.get(index as usize) {
            Some(event) => {
                // SAFETY: the plugin passes a valid out-pointer.
                unsafe { *e = *event };
                kResultOk
            }
            None => kResultFalse,
        }
    }
    unsafe fn addEvent(&self, _e: *mut Event) -> tresult {
        kNotImplemented
    }
}

fn note_on_event(offset: i32, channel: i16, pitch: i16, note_id: i32, velocity: f32) -> Event {
    Event {
        busIndex: 0,
        sampleOffset: offset,
        ppqPosition: 0.0,
        flags: 0,
        r#type: Event_::EventTypes_::kNoteOnEvent as u16,
        __field0: Event__type0 { noteOn: NoteOnEvent { channel, pitch, tuning: 0.0, velocity, length: 0, noteId: note_id } },
    }
}

fn note_off_event(offset: i32, channel: i16, pitch: i16, note_id: i32) -> Event {
    Event {
        busIndex: 0,
        sampleOffset: offset,
        ppqPosition: 0.0,
        flags: 0,
        r#type: Event_::EventTypes_::kNoteOffEvent as u16,
        __field0: Event__type0 { noteOff: NoteOffEvent { channel, pitch, velocity: 0.0, noteId: note_id, tuning: 0.0 } },
    }
}

// ---- Loading ------------------------------------------------------------------

fn library_path() -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    let name = if cfg!(windows) { "attractor_vst3.dll" } else { "libattractor_vst3.so" };
    let path = exe.parent().unwrap().join(name);
    assert!(path.is_file(), "plugin module not found at {}", path.display());
    path
}

struct Module {
    factory: ComPtr<IPluginFactory>,
    _lib: Option<libloading::Library>,
}

/// The same module, linked into this test executable instead of loaded
/// from the shared library.
///
/// A dynamically loaded Rust library carries its own allocator: what it
/// allocates never passes through this executable's counting allocator, so
/// a "no allocation" check through `dlopen` would observe nothing. The
/// adapter's code is therefore also linked statically (the crate is built
/// as a library too) and driven through the same `GetPluginFactory` and
/// the same COM interfaces; then every allocation and every free inside
/// `IAudioProcessor::process` is counted.
fn static_module() -> Module {
    // SAFETY: the crate's own factory function; it returns an owned reference.
    let factory = unsafe { ComPtr::from_raw(attractor_vst3::GetPluginFactory()) }.expect("in-process factory");
    Module { factory, _lib: None }
}

fn load_module() -> Module {
    // SAFETY: loads this repository's own freshly built VST3 module and
    // calls its documented entry points with the documented signatures.
    unsafe {
        let lib = libloading::Library::new(library_path()).expect("module must load");
        #[cfg(target_os = "linux")]
        {
            let entry: libloading::Symbol<unsafe extern "system" fn(*mut c_void) -> bool> =
                lib.get(b"ModuleEntry\0").expect("ModuleEntry export");
            // rawDAWg passes NULL here; the module must not depend on the handle.
            assert!(entry(std::ptr::null_mut()));
            let _exit: libloading::Symbol<unsafe extern "system" fn() -> bool> = lib.get(b"ModuleExit\0").expect("ModuleExit export");
        }
        #[cfg(target_os = "windows")]
        {
            let entry: libloading::Symbol<unsafe extern "system" fn() -> bool> = lib.get(b"InitDll\0").expect("InitDll export");
            assert!(entry());
            let _exit: libloading::Symbol<unsafe extern "system" fn() -> bool> = lib.get(b"ExitDll\0").expect("ExitDll export");
        }
        let get: libloading::Symbol<unsafe extern "system" fn() -> *mut IPluginFactory> =
            lib.get(b"GetPluginFactory\0").expect("GetPluginFactory export");
        let factory = ComPtr::from_raw(get()).expect("factory");
        Module { factory, _lib: Some(lib) }
    }
}

fn iid<I: Interface>() -> FIDString {
    std::ptr::from_ref(&I::IID).cast()
}

fn create<I: Interface>(factory: &ComPtr<IPluginFactory>, cid: &TUID) -> Option<ComPtr<I>> {
    let mut obj: *mut c_void = std::ptr::null_mut();
    // SAFETY: valid class and interface IDs and a valid out-pointer.
    let r = unsafe { factory.createInstance(cid.as_ptr(), iid::<I>(), &mut obj) };
    if r != kResultOk {
        return None;
    }
    // SAFETY: on success `obj` is an owned reference to the requested interface.
    unsafe { ComPtr::from_raw(obj as *mut I) }
}

fn cstr(buf: &[c_char]) -> String {
    // SAFETY: the plugin NUL-terminates every fixed string it fills.
    unsafe { CStr::from_ptr(buf.as_ptr()) }.to_str().unwrap().to_owned()
}

fn wstr(buf: &[TChar]) -> String {
    let end = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    String::from_utf16(&buf[..end]).unwrap()
}

struct Plugin {
    component: ComPtr<IComponent>,
    processor: ComPtr<IAudioProcessor>,
    controller: ComPtr<IEditController>,
}

fn instantiate(module: &Module) -> Plugin {
    let component = create::<IComponent>(&module.factory, &PROCESSOR_CID).expect("processor instance");
    let processor = component.cast::<IAudioProcessor>().expect("IAudioProcessor");
    // The host asks the component which controller class to create.
    let mut cid: TUID = [0; 16];
    // SAFETY: valid out-pointer.
    assert_eq!(unsafe { component.getControllerClassId(&mut cid) }, kResultOk);
    assert_eq!(cid, CONTROLLER_CID);
    let controller = create::<IEditController>(&module.factory, &cid).expect("controller instance");
    // SAFETY: plain lifecycle calls with a null host context.
    unsafe {
        assert_eq!(component.initialize(std::ptr::null_mut()), kResultOk);
        assert_eq!(controller.initialize(std::ptr::null_mut()), kResultOk);
    }
    Plugin { component, processor, controller }
}

/// The activation sequence rawDAWg uses for an instrument: no input
/// arrangement (a dangling, non-null pointer and a count of zero), one
/// stereo output, 32-bit samples, real-time mode.
fn activate(p: &Plugin, rate: f64, max_block: i32) -> tresult {
    // SAFETY: valid pointers to locals; documented call order.
    unsafe {
        let mut o = SpeakerArr::kStereo;
        let dangling = std::ptr::NonNull::<SpeakerArrangement>::dangling().as_ptr();
        let r = p.processor.setBusArrangements(dangling, 0, &mut o, 1);
        if r != kResultTrue && r != kResultOk {
            return kResultFalse;
        }
        if p.processor.canProcessSampleSize(SymbolicSampleSizes_::kSample32 as i32) != kResultOk {
            return kResultFalse;
        }
        let mut setup = ProcessSetup {
            processMode: ProcessModes_::kRealtime as i32,
            symbolicSampleSize: SymbolicSampleSizes_::kSample32 as i32,
            maxSamplesPerBlock: max_block,
            sampleRate: rate,
        };
        let r = p.processor.setupProcessing(&mut setup);
        if r != kResultOk {
            return r;
        }
        assert_eq!(p.component.activateBus(MediaTypes_::kAudio as i32, BusDirections_::kOutput as i32, 0, 1), kResultOk);
        assert_eq!(p.component.activateBus(MediaTypes_::kEvent as i32, BusDirections_::kInput as i32, 0, 1), kResultOk);
        let r = p.component.setActive(1);
        if r != kResultOk {
            return r;
        }
        // rawDAWg requires exactly kResultOk here.
        assert_eq!(p.processor.setProcessing(1), kResultOk);
        kResultOk
    }
}

fn deactivate(p: &Plugin) {
    // SAFETY: plain lifecycle calls.
    unsafe {
        p.processor.setProcessing(0);
        assert_eq!(p.component.setActive(0), kResultOk);
    }
}

/// One block's input in host form.
#[derive(Default)]
struct BlockInput {
    /// `(parameter ID, sample offset, normalized value)`, grouped into queues by ID in first-seen order.
    points: Vec<(u32, i32, f64)>,
    events: Vec<Event>,
}

/// Calls `IAudioProcessor::process` once and returns the result and the
/// output bus's silence flags.
fn process_block(proc_: &ComPtr<IAudioProcessor>, input: &BlockInput, ol: &mut [f32], or: &mut [f32]) -> (tresult, u64) {
    let n = ol.len();
    let mut order: Vec<u32> = Vec::new();
    for (id, _, _) in input.points.iter() {
        if !order.contains(id) {
            order.push(*id);
        }
    }
    let queues: Vec<ComPtr<IParamValueQueue>> = order
        .iter()
        .map(|id| {
            let points = input.points.iter().filter(|p| p.0 == *id).map(|p| (p.1, p.2)).collect();
            ComWrapper::new(Queue { id: *id, points, claim: 0 }).to_com_ptr::<IParamValueQueue>().unwrap()
        })
        .collect();
    let changes = ComWrapper::new(Changes { queues }).to_com_ptr::<IParameterChanges>().unwrap();
    let events = ComWrapper::new(Events { events: input.events.clone() }).to_com_ptr::<IEventList>().unwrap();
    let mut out_ptrs = [ol.as_mut_ptr(), or.as_mut_ptr()];
    let mut output =
        AudioBusBuffers { numChannels: 2, silenceFlags: 0, __field0: AudioBusBuffers__type0 { channelBuffers32: out_ptrs.as_mut_ptr() } };
    let mut data = ProcessData {
        processMode: ProcessModes_::kRealtime as i32,
        symbolicSampleSize: SymbolicSampleSizes_::kSample32 as i32,
        numSamples: n as i32,
        numInputs: 0,
        numOutputs: 1,
        inputs: std::ptr::null_mut(),
        outputs: &mut output,
        inputParameterChanges: changes.as_ptr(),
        outputParameterChanges: std::ptr::null_mut(),
        inputEvents: events.as_ptr(),
        outputEvents: std::ptr::null_mut(),
        processContext: std::ptr::null_mut(),
    };
    // SAFETY: every pointer in `data` refers to a live local for the duration of the call.
    let r = unsafe { proc_.process(&mut data) };
    (r, output.silenceFlags)
}

/// Puts one canonical event into the block input the way a VST3 host
/// delivers it: notes on the event bus, automation as normalized parameter
/// points, controllers as points of the mapped hidden parameters.
fn push_event(input: &mut BlockInput, offset: i32, kind: &EventKind) {
    match *kind {
        // VST3 has one note dialect: every note is a native one.
        EventKind::NoteOn { origin: Origin::Native, channel, key, note_id, velocity } => {
            input.events.push(note_on_event(offset, channel as i16, key as i16, note_id, velocity))
        }
        EventKind::NoteOff { origin: Origin::Native, addr } => {
            input.events.push(note_off_event(offset, addr.channel, addr.key, addr.note_id))
        }
        EventKind::NoteOn { .. } | EventKind::NoteOff { .. } => panic!("a VST3 host has no MIDI note dialect"),
        EventKind::Param { id, plain } => input.points.push((id.id(), offset, id.desc().to_normalized(plain))),
        EventKind::PitchBend { channel, value } => {
            input.points.push((midi_param_id(channel, MidiKind::PitchBend), offset, (value as f64 + 1.0) / 2.0))
        }
        EventKind::Sustain { channel, down } => {
            input.points.push((midi_param_id(channel, MidiKind::Sustain), offset, if down { 1.0 } else { 0.0 }))
        }
        EventKind::AllNotesOff { channel } => input.points.push((midi_param_id(channel, MidiKind::AllNotesOff), offset, 0.0)),
        EventKind::AllSoundOff { channel } => input.points.push((midi_param_id(channel, MidiKind::AllSoundOff), offset, 0.0)),
        EventKind::ResetControllers { channel } => input.points.push((midi_param_id(channel, MidiKind::ResetControllers), offset, 0.0)),
        EventKind::NoteChoke { .. } => panic!("VST3 has no choke event"),
    }
}

/// Renders `frames` samples of `timeline` through an activated processor.
fn run(proc_: &ComPtr<IAudioProcessor>, timeline: &mut Timeline, frames: usize, blocks: &[usize]) -> (Stereo, Vec<u64>) {
    let mut out = Stereo::silence(frames);
    let mut flags = Vec::new();
    let events = timeline.events().to_vec();
    let (mut pos, mut b, mut next) = (0usize, 0usize, 0usize);
    while pos < frames {
        let len = blocks[b % blocks.len()].min(frames - pos);
        b += 1;
        let mut input = BlockInput::default();
        while next < events.len() && (events[next].0 as usize) < pos + len {
            push_event(&mut input, (events[next].0 as usize - pos) as i32, &events[next].1);
            next += 1;
        }
        let (r, silence) = process_block(proc_, &input, &mut out.l[pos..pos + len], &mut out.r[pos..pos + len]);
        assert_eq!(r, kResultOk);
        flags.push(silence);
        pos += len;
    }
    (out, flags)
}

/// VST3 automation is normalized: the plain value the plugin ends up with
/// is `to_plain(n)`, and `to_plain(to_normalized(x))` can differ from `x` in
/// the last bit. The canonical timeline is written in values that survive
/// the wire exactly: a plain value `w` with `to_plain(to_normalized(w)) == w`
/// (found by going round until it stops moving, which takes a step or two),
/// so the host's normalized point maps back to exactly the plain value the
/// engine reference is given.
fn wire(id: P, plain: f64) -> f64 {
    let d = id.desc();
    let round_trip = |v: f64| d.to_plain(d.to_normalized(v));
    let mut on_the_wire = round_trip(plain);
    for _ in 0..16 {
        let again = round_trip(on_the_wire);
        if again.to_bits() == on_the_wire.to_bits() {
            break;
        }
        on_the_wire = again;
    }
    assert_eq!(round_trip(on_the_wire).to_bits(), on_the_wire.to_bits(), "{}: {plain} has no exact wire value", d.key);
    // What the adapter stores for that normalized value is exactly this plain value.
    assert_eq!(d.sanitize_normalized(d.to_normalized(on_the_wire)), Some(on_the_wire), "{}", d.key);
    on_the_wire
}

/// The tie rank the adapter gives an event (TDD §6.2): patch parameters by
/// ID, then controller parameters by ID, then notes.
fn rank(kind: &EventKind) -> u32 {
    match *kind {
        EventKind::Param { id, .. } => id.id(),
        EventKind::PitchBend { channel, .. } => midi_param_id(channel, MidiKind::PitchBend),
        EventKind::Sustain { channel, .. } => midi_param_id(channel, MidiKind::Sustain),
        EventKind::AllSoundOff { channel } => midi_param_id(channel, MidiKind::AllSoundOff),
        EventKind::ResetControllers { channel } => midi_param_id(channel, MidiKind::ResetControllers),
        EventKind::AllNotesOff { channel } => midi_param_id(channel, MidiKind::AllNotesOff),
        EventKind::NoteOn { .. } | EventKind::NoteOff { .. } | EventKind::NoteChoke { .. } => u32::MAX,
    }
}

/// Canonical tie order of VST3: at one sample, patch parameters first in
/// ascending ID, then controllers in ascending controller-parameter ID,
/// then notes in list order. The timeline is rewritten in that order (and
/// in the values the wire carries) so the engine reference applies ties the
/// way the adapter defines.
fn canonical(timeline: &mut Timeline) -> Timeline {
    let events = timeline.events().to_vec();
    let mut sorted: Vec<(u64, EventKind)> = events
        .iter()
        .map(|(at, k)| match k {
            EventKind::Param { id, plain } => (*at, EventKind::Param { id: *id, plain: wire(*id, *plain) }),
            other => (*at, *other),
        })
        .collect();
    sorted.sort_by_key(|(at, k)| (*at, rank(k)));
    let mut t = Timeline::new();
    for (at, k) in sorted {
        t.at(at, k);
    }
    t
}

fn quick() -> ParamValues {
    ParamValues::default().with(P::Release, 20.0)
}

fn set_component_state(p: &Plugin, values: &ParamValues) -> tresult {
    let (_w, s) = stream(&PluginState::new(*values).to_bytes());
    // SAFETY: valid stream for the call.
    unsafe { p.component.setState(s.as_ptr()) }
}

fn native_on(channel: u8, key: u8, note_id: i32, velocity: f32) -> EventKind {
    EventKind::NoteOn { origin: Origin::Native, channel, key, note_id, velocity }
}

fn native_off(channel: u8, key: u8, note_id: i32) -> EventKind {
    EventKind::NoteOff { origin: Origin::Native, addr: NoteAddr { channel: channel as i16, key: key as i16, note_id } }
}

/// A core engine prepared like an activated processor.
fn engine(rate: f64, values: &ParamValues) -> Engine {
    Engine::new(PrepareSpec { sample_rate: rate, max_block: 1024 }, values).unwrap()
}

/// Notes with IDs on several channels, dense automation of every kind of
/// parameter (smoothed, stage-latched, note-latched), and every mapped
/// controller.
fn performance() -> Timeline {
    let mut t = Timeline::new();
    t.note_id(0, 9_000, 0, 57, 1, 1.0).note_id(700, 6_000, 0, 64, 2, 0.5).note_id(2_048, 12_000, 1, 76, 3, 0.75);
    t.note_id(4_000, 2_000, 0, 57, 4, 0.25);
    t.ramp(500, 4_000, 64, P::Dynamics, 0.2, 0.95);
    t.ramp(1_000, 5_000, 37, P::Rate, 1.0, 2.7);
    t.ramp(3_000, 3_000, 1, P::Projection, 0.0, 1.0);
    t.param(8_191, P::Width, 1.0);
    t.param(8_192, P::Influence, 0.9);
    t.param(8_192, P::Sustain, 0.5);
    t.param(9_500, P::OutputDb, -3.0);
    t.at(5_000, EventKind::PitchBend { channel: 0, value: 1.0 });
    t.at(6_500, EventKind::Sustain { channel: 1, down: true });
    t.at(15_000, EventKind::Sustain { channel: 1, down: false });
    // The next notes are a Thomas system in Orbit, from another seed.
    t.param(15_500, P::Seed, 77.0).param(15_500, P::Mode, 0.0).param(15_500, P::Model, 2.0);
    t.at(16_000, native_on(2, 40, 9, 1.0));
    t.at(17_000, EventKind::AllSoundOff { channel: 2 });
    t.at(18_000, EventKind::PitchBend { channel: 0, value: -0.5 });
    t.at(19_000, native_on(3, 52, 10, 0.9));
    t.at(19_500, EventKind::ResetControllers { channel: 0 });
    t.at(20_000, EventKind::AllNotesOff { channel: 3 });
    t
}

// ---- Tests ----------------------------------------------------------------

/// The 16 bytes of a class ID given as four big-endian words, in the Linux
/// layout (the digits in order) and in the Windows (COM GUID) layout.
fn layouts(words: [u32; 4]) -> (String, String) {
    let be: Vec<u8> = words.iter().flat_map(|w| w.to_be_bytes()).collect();
    let mut com = be.clone();
    com[0..4].reverse();
    com[4..6].reverse();
    com[6..8].reverse();
    let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02X}")).collect::<String>();
    (hex(&be), hex(&com))
}

#[test]
fn factory_exports_two_classes_with_the_stable_instrument_identity() {
    let module = load_module();
    let f = &module.factory;
    // SAFETY: plain factory queries with valid out-pointers.
    unsafe {
        let mut info: PFactoryInfo = std::mem::zeroed();
        assert_eq!(f.getFactoryInfo(&mut info), kResultOk);
        assert_eq!(cstr(&info.vendor), "leo-aa88");
        assert_eq!(cstr(&info.url), "https://github.com/rawdawg-audio/attractor");
        assert_eq!(f.countClasses(), 2);
        let mut c0: PClassInfo = std::mem::zeroed();
        let mut c1: PClassInfo = std::mem::zeroed();
        assert_eq!(f.getClassInfo(0, &mut c0), kResultOk);
        assert_eq!(f.getClassInfo(1, &mut c1), kResultOk);
        assert_eq!(c0.cid, PROCESSOR_CID);
        assert_eq!(c1.cid, CONTROLLER_CID);
        assert_eq!(cstr(&c0.category), "Audio Module Class");
        assert_eq!(cstr(&c1.category), "Component Controller Class");
        assert_eq!(cstr(&c0.name), "Attractor");
        assert_ne!(f.getClassInfo(2, &mut c0), kResultOk);
        assert_ne!(f.getClassInfo(0, std::ptr::null_mut()), kResultOk);
        let f2 = f.cast::<IPluginFactory2>().expect("IPluginFactory2 (hosts read the sub-categories from it)");
        let mut i2: PClassInfo2 = std::mem::zeroed();
        assert_eq!(f2.getClassInfo2(0, &mut i2), kResultOk);
        assert_eq!(cstr(&i2.subCategories), "Instrument|Synth");
        assert_eq!(cstr(&i2.subCategories), SUBCATEGORIES);
        assert!(!cstr(&i2.subCategories).contains("Fx"), "an instrument, not an effect");
        assert_eq!(cstr(&i2.name), at_core::PRODUCT_NAME);
        assert_eq!(cstr(&i2.version), at_core::VERSION);
        assert_eq!(cstr(&i2.vendor), "leo-aa88");
        assert_eq!(f2.getClassInfo2(1, &mut i2), kResultOk);
        assert_eq!(cstr(&i2.version), at_core::VERSION);
        assert_eq!(cstr(&i2.subCategories), "");
    }
    // The canonical class IDs of ADR 0001, pinned in both byte layouts.
    let processor = layouts([0x1CD9111E, 0x93BB470F, 0xB82722B8, 0xB3ABC044]);
    let controller = layouts([0x2697D44A, 0xE54047DB, 0x9B1E3E6B, 0xE6DAB6FA]);
    assert_eq!(processor, ("1CD9111E93BB470FB82722B8B3ABC044".to_owned(), "1E11D91CBB930F47B82722B8B3ABC044".to_owned()));
    assert_eq!(controller, ("2697D44AE54047DB9B1E3E6BE6DAB6FA".to_owned(), "4AD4972640E5DB479B1E3E6BE6DAB6FA".to_owned()));
    let hex = |cid: &TUID| cid.iter().map(|b| format!("{:02X}", *b as u8)).collect::<String>();
    if cfg!(windows) {
        assert_eq!((hex(&PROCESSOR_CID), hex(&CONTROLLER_CID)), (processor.1, controller.1), "Windows: COM GUID layout");
    } else {
        assert_eq!((hex(&PROCESSOR_CID), hex(&CONTROLLER_CID)), (processor.0, controller.0), "Linux: the digits in order");
    }
    assert_ne!(PROCESSOR_CID, CONTROLLER_CID);
    // Not Mandelbrot's class IDs (7F68D91F… / 27C5C640…) and not Event Horizon's (00414361… / 637F70B6…).
    for sibling in [
        vst3::uid(0x7F68D91F, 0x9BEB4C72, 0x92F650C3, 0xA016EF83),
        vst3::uid(0x27C5C640, 0x2B5141BD, 0xB621C5CE, 0x6E5AABC0),
        vst3::uid(0x00414361, 0x6AAF28E0, 0xB1A796E7, 0x250F1D1B),
        vst3::uid(0x637F70B6, 0x675F1420, 0x4F65D500, 0xEEF03D78),
    ] {
        assert!(PROCESSOR_CID != sibling && CONTROLLER_CID != sibling);
    }
    // An unknown class is refused.
    let unknown: TUID = [7; 16];
    assert!(create::<IComponent>(f, &unknown).is_none());
    // The processor does not pretend to be a controller and vice versa.
    assert!(create::<IEditController>(f, &PROCESSOR_CID).is_none());
    assert!(create::<IAudioProcessor>(f, &CONTROLLER_CID).is_none());
}

#[test]
fn buses_are_an_event_input_and_a_stereo_output_and_nothing_else() {
    let module = load_module();
    let p = instantiate(&module);
    let (audio, event) = (MediaTypes_::kAudio as i32, MediaTypes_::kEvent as i32);
    let (input, output) = (BusDirections_::kInput as i32, BusDirections_::kOutput as i32);
    // SAFETY: plain queries with valid out-pointers.
    unsafe {
        assert_eq!(p.component.getBusCount(audio, input), 0, "no audio input");
        assert_eq!(p.component.getBusCount(audio, output), 1);
        assert_eq!(p.component.getBusCount(event, input), 1);
        assert_eq!(p.component.getBusCount(event, output), 0, "no event output");
        let mut bus: BusInfo = std::mem::zeroed();
        assert_eq!(p.component.getBusInfo(audio, output, 0, &mut bus), kResultOk);
        assert_eq!((bus.channelCount, wstr(&bus.name).as_str()), (2, "Output"));
        assert_eq!(bus.busType, BusTypes_::kMain as i32);
        assert!(bus.flags & BusInfo_::BusFlags_::kDefaultActive as u32 != 0);
        assert_eq!(p.component.getBusInfo(event, input, 0, &mut bus), kResultOk);
        assert_eq!((bus.channelCount, wstr(&bus.name).as_str()), (16, "Notes"));
        assert_eq!(bus.mediaType, event);
        for (media, dir, index) in [(audio, input, 0), (audio, output, 1), (event, output, 0), (event, input, 1), (7, input, 0)] {
            assert_ne!(p.component.getBusInfo(media, dir, index, &mut bus), kResultOk, "bus {media}/{dir}/{index} must not exist");
            assert_ne!(p.component.activateBus(media, dir, index, 1), kResultOk);
        }

        // Arrangements: exactly "no inputs, one stereo output".
        let dangling = std::ptr::NonNull::<SpeakerArrangement>::dangling().as_ptr();
        let (mut stereo, mut mono) = (SpeakerArr::kStereo, SpeakerArr::kMono);
        assert_eq!(p.processor.setBusArrangements(dangling, 0, &mut stereo, 1), kResultTrue);
        assert_eq!(p.processor.setBusArrangements(std::ptr::null_mut(), 0, &mut stereo, 1), kResultTrue);
        assert_ne!(p.processor.setBusArrangements(dangling, 0, &mut mono, 1), kResultTrue, "mono output");
        let mut one_in = SpeakerArr::kStereo;
        assert_ne!(p.processor.setBusArrangements(&mut one_in, 1, &mut stereo, 1), kResultTrue, "an audio input");
        let mut two = [SpeakerArr::kStereo, SpeakerArr::kStereo];
        assert_ne!(p.processor.setBusArrangements(dangling, 0, two.as_mut_ptr(), 2), kResultTrue, "two outputs");
        assert_ne!(p.processor.setBusArrangements(dangling, 0, std::ptr::null_mut(), 0), kResultTrue, "no output");
        assert_ne!(p.processor.setBusArrangements(dangling, 0, std::ptr::null_mut(), 1), kResultTrue, "a null output array");
        let mut surround = SpeakerArr::k51;
        assert_ne!(p.processor.setBusArrangements(dangling, 0, &mut surround, 1), kResultTrue, "5.1 output");
        let mut arr: SpeakerArrangement = 0;
        assert_eq!(p.processor.getBusArrangement(output, 0, &mut arr), kResultOk);
        assert_eq!(arr, SpeakerArr::kStereo);
        assert_ne!(p.processor.getBusArrangement(input, 0, &mut arr), kResultOk);
        assert_ne!(p.processor.getBusArrangement(output, 1, &mut arr), kResultOk);

        // 32-bit samples only, at every stage (the engine's 64-bit arithmetic is not a 64-bit ABI).
        assert_eq!(p.processor.canProcessSampleSize(SymbolicSampleSizes_::kSample32 as i32), kResultTrue);
        assert_ne!(p.processor.canProcessSampleSize(SymbolicSampleSizes_::kSample64 as i32), kResultTrue);
        let mut setup64 = ProcessSetup {
            processMode: 0,
            symbolicSampleSize: SymbolicSampleSizes_::kSample64 as i32,
            maxSamplesPerBlock: 512,
            sampleRate: FS,
        };
        assert_ne!(p.processor.setupProcessing(&mut setup64), kResultOk);
        assert_ne!(p.processor.setupProcessing(std::ptr::null_mut()), kResultOk);
        assert_eq!(p.processor.getLatencySamples(), 16, "the decimator's group delay");
        let req = p.processor.cast::<IProcessContextRequirements>().expect("IProcessContextRequirements");
        assert_eq!(req.getProcessContextRequirements(), 0, "no transport dependency");
    }
}

#[test]
fn parameters_are_the_schema_plus_hidden_midi_controllers() {
    let module = load_module();
    let p = instantiate(&module);
    let c = &p.controller;
    // SAFETY: plain controller queries with valid out-pointers.
    unsafe {
        assert_eq!(c.getParameterCount() as usize, PARAM_COUNT + MIDI_PARAM_COUNT as usize);
        assert_eq!((PARAM_COUNT, MIDI_PARAM_COUNT), (14, 80));
        for (i, d) in DESCRIPTORS.iter().enumerate() {
            let mut info: ParameterInfo = std::mem::zeroed();
            assert_eq!(c.getParameterInfo(i as i32, &mut info), kResultOk);
            assert_eq!(info.id, d.id.id(), "{}", d.key);
            assert_eq!(info.id, 100 + i as u32);
            assert_eq!(wstr(&info.title), d.label);
            // The value text carries the unit; a second one here would be shown twice.
            assert_eq!(wstr(&info.units), "", "{}", d.key);
            assert_eq!(info.stepCount as u32, d.step_count(), "{}", d.key);
            assert_eq!(info.flags, ParameterInfo_::ParameterFlags_::kCanAutomate as i32, "{}: automatable, visible, writable", d.key);
            assert!((info.defaultNormalizedValue - d.default_normalized()).abs() < 1e-15);
            // The controller's mapping is the schema's.
            assert_eq!(c.getParamNormalized(info.id), d.default_normalized());
            for n in [0.0, 0.25, 0.5, 0.8, 1.0] {
                assert_eq!(c.normalizedParamToPlain(info.id, n), d.to_plain(n), "{}", d.key);
                let back_n = c.plainParamToNormalized(info.id, d.to_plain(n));
                assert_eq!(back_n, d.to_normalized(d.to_plain(n)), "{}", d.key);
                if !d.is_stepped() {
                    assert!((back_n - n).abs() < 1e-12, "{}", d.key);
                }
                let mut text: String128 = [0; 128];
                assert_eq!(c.getParamStringByValue(info.id, n, &mut text), kResultOk);
                assert_eq!(wstr(&text), d.format_normalized(n), "{}", d.key);
                let mut back = -1.0;
                assert_eq!(c.getParamValueByString(info.id, text.as_mut_ptr(), &mut back), kResultOk);
                assert_eq!(back, d.to_normalized(d.parse_plain(&wstr(&text)).unwrap()), "{}: the schema's parser", d.key);
                let tolerance = if d.is_stepped() { 0.0 } else { (d.max - d.min) * 0.006 + 1e-9 };
                assert!((d.to_plain(back) - d.to_plain(n)).abs() <= tolerance, "{} {} -> {back}", d.key, wstr(&text));
            }
            // Set from the host, read back: what is stored is what the engine would play.
            assert_eq!(c.setParamNormalized(info.id, 0.75), kResultOk);
            let stored = d.to_normalized(d.sanitize_normalized(0.75).unwrap());
            assert_eq!(c.getParamNormalized(info.id), stored, "{}", d.key);
            assert_ne!(c.setParamNormalized(info.id, f64::NAN), kResultOk);
            assert_eq!(c.getParamNormalized(info.id), stored, "a non-finite value changes nothing");
            let mut text: String128 = [0; 128];
            assert_ne!(c.getParamStringByValue(info.id, f64::NAN, &mut text), kResultOk);
            assert_ne!(c.getParamStringByValue(info.id, 0.5, std::ptr::null_mut()), kResultOk);
        }
        // The names of the discrete values come from the schema, both ways.
        let mut text: String128 = [0; 128];
        for (n, name) in [(0.0, "Lorenz"), (0.5, "Rössler"), (1.0, "Thomas")] {
            assert_eq!(c.getParamStringByValue(P::Model.id(), n, &mut text), kResultOk);
            assert_eq!(wstr(&text), name);
            let mut back = -1.0;
            assert_eq!(c.getParamValueByString(P::Model.id(), text.as_mut_ptr(), &mut back), kResultOk);
            assert_eq!(back, n);
        }
        let mut garbage: Vec<u16> = "not a value".encode_utf16().chain(std::iter::once(0)).collect();
        let mut back = -1.0;
        assert_ne!(c.getParamValueByString(P::Rate.id(), garbage.as_mut_ptr(), &mut back), kResultOk);
        assert_eq!(back, -1.0);
        // The hidden controller parameters: not patch settings.
        for i in 0..MIDI_PARAM_COUNT {
            let mut info: ParameterInfo = std::mem::zeroed();
            assert_eq!(c.getParameterInfo((PARAM_COUNT as u32 + i) as i32, &mut info), kResultOk);
            assert_eq!(info.id, MIDI_PARAM_BASE + i);
            assert_eq!(info.flags, ParameterInfo_::ParameterFlags_::kIsHidden as i32, "hidden and not automatable");
            assert_eq!(info.stepCount, 0);
            let (channel, kind) = midi_param(info.id).unwrap();
            assert_eq!(midi_param_id(channel, kind), info.id);
            assert!(wstr(&info.title).starts_with(&format!("MIDI Ch {} ", channel + 1)), "{}", wstr(&info.title));
            let rest = if kind == MidiKind::PitchBend { 0.5 } else { 0.0 };
            assert_eq!((info.defaultNormalizedValue, c.getParamNormalized(info.id)), (rest, rest));
        }
        let mut info: ParameterInfo = std::mem::zeroed();
        assert_ne!(c.getParameterInfo((PARAM_COUNT as u32 + MIDI_PARAM_COUNT) as i32, &mut info), kResultOk);
        assert_ne!(c.getParameterInfo(-1, &mut info), kResultOk);
        assert_ne!(c.getParameterInfo(0, std::ptr::null_mut()), kResultOk);
        assert_eq!(c.getParamNormalized(5), 0.0);
        assert_ne!(c.setParamNormalized(5, 0.5), kResultOk);
        assert_ne!(c.setParamNormalized(MIDI_PARAM_BASE + MIDI_PARAM_COUNT, 0.5), kResultOk);
    }
    assert_eq!(midi_param(999), None);
    assert_eq!(midi_param(MIDI_PARAM_BASE + MIDI_PARAM_COUNT), None);
    assert_eq!(midi_param_id(15, MidiKind::AllNotesOff), 1079);
    // No overlap between the two ID ranges, and the hidden parameters are never in a state document.
    assert!(DESCRIPTORS.iter().all(|d| midi_param(d.id.id()).is_none()));
    // SAFETY: plain controller call.
    assert_eq!(unsafe { c.setParamNormalized(midi_param_id(3, MidiKind::PitchBend), 1.0) }, kResultOk);
    let (w, s) = stream(&[]);
    // SAFETY: valid stream for the call.
    assert_eq!(unsafe { c.getState(s.as_ptr()) }, kResultOk);
    let text = String::from_utf8(w.data.borrow().clone()).unwrap();
    assert!(PluginState::from_bytes(text.as_bytes()).is_ok() && !text.contains("MIDI") && !text.contains("1015"));
}

#[test]
fn midi_mapping_assigns_bend_pedal_and_channel_modes_on_every_channel() {
    let module = load_module();
    let p = instantiate(&module);
    let mapping = p.controller.cast::<IMidiMapping>().expect("IMidiMapping");
    // SAFETY: plain queries with a valid out-pointer.
    unsafe {
        for channel in 0..16i16 {
            for (cc, kind) in [
                (ControllerNumbers_::kPitchBend, MidiKind::PitchBend),
                (ControllerNumbers_::kCtrlSustainOnOff, MidiKind::Sustain),
                (ControllerNumbers_::kCtrlAllSoundsOff, MidiKind::AllSoundOff),
                (ControllerNumbers_::kCtrlResetAllCtrlers, MidiKind::ResetControllers),
                (ControllerNumbers_::kCtrlAllNotesOff, MidiKind::AllNotesOff),
            ] {
                let mut id: ParamID = 0;
                assert_eq!(
                    mapping.getMidiControllerAssignment(0, channel, cc as i16, &mut id),
                    kResultTrue,
                    "channel {channel} controller {cc}"
                );
                assert_eq!(id, 1000 + channel as u32 * 5 + kind as u32);
                assert_eq!(midi_param(id), Some((channel as u8, kind)));
            }
            // Controllers the instrument does not implement are not assigned.
            for cc in [1i16, 7, 10, 11, 74, 128 /* aftertouch */, 130] {
                let mut id: ParamID = 4242;
                assert_ne!(mapping.getMidiControllerAssignment(0, channel, cc, &mut id), kResultTrue, "controller {cc}");
                assert_eq!(id, 4242);
            }
        }
        // The numbers VST3 gives these controllers (pinned bindings): CC64, CC120, CC121, CC123 and 129 for pitch bend.
        assert_eq!(
            (
                ControllerNumbers_::kCtrlSustainOnOff,
                ControllerNumbers_::kCtrlAllSoundsOff,
                ControllerNumbers_::kCtrlResetAllCtrlers,
                ControllerNumbers_::kCtrlAllNotesOff,
                ControllerNumbers_::kPitchBend
            ),
            (64, 120, 121, 123, 129)
        );
        let mut id: ParamID = 0;
        assert_ne!(mapping.getMidiControllerAssignment(1, 0, 64, &mut id), kResultTrue, "there is one event bus");
        assert_ne!(mapping.getMidiControllerAssignment(0, 16, 64, &mut id), kResultTrue);
        assert_ne!(mapping.getMidiControllerAssignment(0, -1, 64, &mut id), kResultTrue);
        assert_ne!(mapping.getMidiControllerAssignment(0, 0, 64, std::ptr::null_mut()), kResultTrue);
    }
}

#[test]
fn notes_automation_and_mapped_controllers_match_the_engine_for_any_block_size() {
    let module = load_module();
    let frames = 24_000;
    let mut timeline = canonical(&mut performance());
    for (rate, partitions) in [
        (44_100.0, vec![&[64usize][..], &[127], &[1, 5, 64, 3, 480, 2, 31, 1000]]),
        (48_000.0, vec![&[7usize][..], &[64], &[256], &[511], &[1024], &[8192], &[1, 5, 64, 3, 480, 2, 31, 1000]]),
        (96_000.0, vec![&[256usize][..], &[1024], &[17, 4096]]),
    ] {
        let (expected, log) = render(&quick(), rate, &mut timeline, frames, &[64]);
        assert!(expected.peak() > 0.03, "{rate}: the performance is audible ({})", expected.peak());
        assert_eq!((log.last.solver_faults, log.last.rejected_calls, log.last.malformed_events), (0, 0, 0));
        assert!(log.last.steals == 0 && log.last.protection == 0);
        for blocks in partitions {
            let p = instantiate(&module);
            assert_eq!(set_component_state(&p, &quick()), kResultOk);
            assert_eq!(activate(&p, rate, 8192), kResultOk);
            let (out, flags) = run(&p.processor, &mut timeline, frames, blocks);
            assert!(
                out.bit_equal(&expected),
                "{rate} Hz, blocks {blocks:?}: the VST3 module is not bit-identical to the engine (difference {:?})",
                out.difference(&expected)
            );
            assert!(flags.contains(&0), "sounding blocks are not flagged silent");
            deactivate(&p);
        }
    }
    // Single-sample blocks.
    let p = instantiate(&module);
    assert_eq!(set_component_state(&p, &quick()), kResultOk);
    assert_eq!(activate(&p, FS, 64), kResultOk);
    let (expected, _) = render(&quick(), FS, &mut timeline, 6_000, &[64]);
    let (out, _) = run(&p.processor, &mut timeline, 6_000, &[1]);
    assert!(out.bit_equal(&expected));
    deactivate(&p);
}

/// Renders two 1024-frame blocks: `first` then `second`, through a fresh
/// instance with the `quick` patch. Returns the second block.
fn two_blocks(module: &Module, first: &BlockInput, second: &BlockInput) -> Stereo {
    let p = instantiate(module);
    assert_eq!(set_component_state(&p, &quick()), kResultOk);
    assert_eq!(activate(&p, FS, 1024), kResultOk);
    let mut scratch = Stereo::silence(1024);
    assert_eq!(process_block(&p.processor, first, &mut scratch.l, &mut scratch.r).0, kResultOk);
    let mut got = Stereo::silence(1024);
    assert_eq!(process_block(&p.processor, second, &mut got.l, &mut got.r).0, kResultOk);
    deactivate(&p);
    got
}

/// The second 1024 frames of the engine playing `events` (absolute frames, in the order given).
fn engine_second_block(events: &[(u64, EventKind)]) -> Stereo {
    let mut t = Timeline::new();
    for (at, kind) in events {
        t.at(*at, *kind);
    }
    let (all, log) = render(&quick(), FS, &mut t, 2048, &[1024]);
    assert_eq!(log.last.rejected_calls, 0);
    Stereo { l: all.l[1024..].to_vec(), r: all.r[1024..].to_vec() }
}

#[test]
fn the_tie_order_between_queues_and_the_event_list_is_the_documented_one() {
    let module = load_module();
    let n = |id: P, plain: f64| id.desc().to_normalized(plain);
    let param = |id: P, plain: f64| EventKind::Param { id, plain: wire(id, plain) };
    let mut first = BlockInput::default();
    first.events.push(note_on_event(0, 0, 60, 1, 1.0));
    let start = (0u64, native_on(0, 60, 1, 1.0));

    // 1. Parameters and controllers before notes. At one sample: a pedal, a
    // note-off, a note-on and an attack change, delivered by the host as
    // events first and queues after. The note-off must find the pedal down,
    // and the note-on must read the attack set at this same sample.
    let mut tie = BlockInput::default();
    tie.events.push(note_off_event(500, 0, 60, 1)); // listed first, applied last: the pedal holds it
    tie.events.push(note_on_event(500, 0, 72, 2, 1.0)); // reads the attack set at this same sample
    tie.points.push((midi_param_id(0, MidiKind::Sustain), 500, 1.0));
    tie.points.push((P::Attack.id(), 500, n(P::Attack, 500.0)));
    let got = two_blocks(&module, &first, &tie);
    let want = engine_second_block(&[
        start,
        (1524, param(P::Attack, 500.0)),
        (1524, EventKind::Sustain { channel: 0, down: true }),
        (1524, native_off(0, 60, 1)),
        (1524, native_on(0, 72, 2, 1.0)),
    ]);
    assert!(got.bit_equal(&want), "ties were applied in another order");
    // And it matters: notes before parameters and controllers gives different audio.
    let notes_first = engine_second_block(&[
        start,
        (1524, native_off(0, 60, 1)),
        (1524, native_on(0, 72, 2, 1.0)),
        (1524, EventKind::Sustain { channel: 0, down: true }),
        (1524, param(P::Attack, 500.0)),
    ]);
    assert!(!notes_first.bit_equal(&want), "the test's tie would not distinguish the orders");
    // So does each half alone: the parameter after the note-on, or the pedal after the note-off.
    let param_last = engine_second_block(&[
        start,
        (1524, EventKind::Sustain { channel: 0, down: true }),
        (1524, native_off(0, 60, 1)),
        (1524, native_on(0, 72, 2, 1.0)),
        (1524, param(P::Attack, 500.0)),
    ]);
    assert!(!param_last.bit_equal(&want), "a parameter applied after the note at its offset is heard");

    // 2. Patch parameters before controllers: at one sample the release time
    // changes and the pedal comes up. The pedal-held note must release with
    // the *new* time, although the host lists the controller queue first.
    let mut setup = BlockInput::default();
    setup.events.push(note_on_event(0, 0, 60, 1, 1.0));
    setup.points.push((midi_param_id(0, MidiKind::Sustain), 10, 1.0));
    setup.events.push(note_off_event(20, 0, 60, 1)); // held by the pedal
    let mut tie = BlockInput::default();
    tie.points.push((midi_param_id(0, MidiKind::Sustain), 100, 0.0)); // listed first, applied second
    tie.points.push((P::Release.id(), 100, n(P::Release, 500.0)));
    let got = two_blocks(&module, &setup, &tie);
    let held = [start, (10, EventKind::Sustain { channel: 0, down: true }), (20, native_off(0, 60, 1))];
    let (release, pedal_up) = ((1124, param(P::Release, 500.0)), (1124, EventKind::Sustain { channel: 0, down: false }));
    let param_first = engine_second_block(&[held[0], held[1], held[2], release, pedal_up]);
    let controller_first = engine_second_block(&[held[0], held[1], held[2], pedal_up, release]);
    assert!(!param_first.bit_equal(&controller_first), "the two orders must differ for this to be a test");
    assert!(got.bit_equal(&param_first), "parameters are applied before controllers at one sample");

    // 3. Controllers in ascending controller-parameter ID: the pedal (…+1)
    // before All Notes Off (…+4), although the host lists them the other way
    // round. All Notes Off then lifts the pedal it finds down, and the note
    // that follows is released by its note-off instead of being held.
    let mut tie = BlockInput::default();
    tie.points.push((midi_param_id(0, MidiKind::AllNotesOff), 100, 1.0));
    tie.points.push((midi_param_id(0, MidiKind::Sustain), 100, 1.0));
    tie.events.push(note_on_event(300, 0, 64, 2, 1.0));
    tie.events.push(note_off_event(400, 0, 64, 2));
    let got = two_blocks(&module, &first, &tie);
    let (pedal, all_off) = ((1124, EventKind::Sustain { channel: 0, down: true }), (1124, EventKind::AllNotesOff { channel: 0 }));
    let after = [(1324, native_on(0, 64, 2, 1.0)), (1424, native_off(0, 64, 2))];
    let ascending = engine_second_block(&[start, pedal, all_off, after[0], after[1]]);
    let descending = engine_second_block(&[start, all_off, pedal, after[0], after[1]]);
    assert!(!ascending.bit_equal(&descending), "the two orders must differ for this to be a test");
    assert!(got.bit_equal(&ascending), "controllers are applied in ascending controller-parameter ID");

    // 4. Points of one queue at one offset keep their queue order: the last one stands.
    let mut tie = BlockInput::default();
    tie.points.push((P::Model.id(), 500, n(P::Model, 2.0)));
    tie.points.push((P::Model.id(), 500, n(P::Model, 0.0)));
    tie.events.push(note_on_event(500, 0, 72, 2, 1.0));
    let got = two_blocks(&module, &first, &tie);
    let lorenz =
        engine_second_block(&[start, (1524, param(P::Model, 2.0)), (1524, param(P::Model, 0.0)), (1524, native_on(0, 72, 2, 1.0))]);
    let thomas =
        engine_second_block(&[start, (1524, param(P::Model, 0.0)), (1524, param(P::Model, 2.0)), (1524, native_on(0, 72, 2, 1.0))]);
    assert!(!lorenz.bit_equal(&thomas));
    assert!(got.bit_equal(&lorenz), "two points of one parameter at one offset: the later one in the queue stands");

    // 5. Unsorted entries of the event list are put in time order too.
    let mut scrambled = BlockInput::default();
    scrambled.events.push(note_off_event(900, 0, 62, 5));
    scrambled.events.push(note_on_event(100, 0, 62, 5, 1.0));
    let got = two_blocks(&module, &BlockInput::default(), &scrambled);
    let want = engine_second_block(&[(1124, native_on(0, 62, 5, 1.0)), (1924, native_off(0, 62, 5))]);
    assert!(got.bit_equal(&want) && got.peak() > 0.0, "an out-of-order event list must still be applied in time order");
}

fn component_state(p: &Plugin) -> Vec<u8> {
    let (w, s) = stream(&[]);
    // SAFETY: valid stream for the call.
    assert_eq!(unsafe { p.component.getState(s.as_ptr()) }, kResultOk);
    let bytes = w.data.borrow().clone();
    bytes
}

fn saved(p: &Plugin) -> ParamValues {
    PluginState::from_bytes(&component_state(p)).expect("the component writes a valid document").params
}

fn controller_values(p: &Plugin) -> ParamValues {
    // SAFETY: plain queries.
    ParamValues(std::array::from_fn(|i| unsafe {
        let id = DESCRIPTORS[i].id.id();
        p.controller.normalizedParamToPlain(id, p.controller.getParamNormalized(id))
    }))
}

#[test]
fn state_is_the_core_document_in_both_streams_and_rejections_change_nothing() {
    let module = load_module();
    let p = instantiate(&module);
    assert_eq!(component_state(&p), PluginState::default().to_bytes(), "component state bytes are the core state document");
    assert!(String::from_utf8(component_state(&p)).unwrap().contains("\"kind\": \"attractor-state\""));
    // The same bytes a CLAP instance saves: one format for both plugin formats.
    for preset in FACTORY.iter() {
        let doc = PluginState::new(preset.values()).to_bytes();
        assert_eq!(set_component_state(&p, &preset.values()), kResultOk, "{}", preset.name);
        assert_eq!(component_state(&p), doc, "{}: component state does not round-trip bit for bit", preset.name);
        // Host hand-off: the component's state goes to the controller.
        let (_w, s) = stream(&doc);
        // SAFETY: valid stream for the call.
        assert_eq!(unsafe { p.controller.setComponentState(s.as_ptr()) }, kResultOk);
        let shown = controller_values(&p);
        for d in DESCRIPTORS.iter() {
            let (got, want) = (shown.get(d.id), preset.values().get(d.id));
            assert!(
                (got - want).abs() <= 1e-12 * want.abs().max(1.0),
                "{} {}: controller shows {got}, state has {want}",
                preset.name,
                d.key
            );
        }
        // The controller's own stream is the same document.
        let (w, s) = stream(&[]);
        // SAFETY: valid stream for the call.
        assert_eq!(unsafe { p.controller.getState(s.as_ptr()) }, kResultOk);
        assert_eq!(*w.data.borrow(), doc, "{}: controller state bytes", preset.name);
        let (_w, s) = stream(&doc);
        // SAFETY: valid stream for the call.
        assert_eq!(unsafe { p.controller.setState(s.as_ptr()) }, kResultOk);
    }
    // Rejections on every entry point: nothing changes.
    let good = component_state(&p);
    let shown = controller_values(&p);
    let text = String::from_utf8(good.clone()).unwrap();
    let mut oversized = good.clone();
    oversized.resize(64 * 1024 + 1, b' ');
    let replaced = |from: &str, to: &str| {
        assert!(text.contains(from), "the test's edit `{from}` does not apply");
        text.replacen(from, to, 1).into_bytes()
    };
    let bad: Vec<Vec<u8>> = vec![
        Vec::new(),
        b"not json".to_vec(),
        good[..good.len() - 9].to_vec(),
        oversized,
        replaced("\"version\": 1", "\"version\": 3"),
        replaced("attractor-state", "mandelbrot-state"),
        replaced("attractor-state", "attractor-preset"),
        replaced("\"width\"", "\"spread\""),
        replaced("\"params\": {", "\"params\": {\n    \"extra\": 1,"),
        replaced("\"output_db\": ", "\"output_db\": 1e9, \"output_db\": "),
        replaced("\"output_db\": ", "\"output_db\": 60"),
        replaced("\"model\": ", "\"model\": 0.5, \"was\": "),
        replaced("\"seed\": ", "\"seed\": 65536, \"was\": "),
        replaced("\"rate\": ", "\"rate\": null, \"was\": "),
        [good.as_slice(), b"{}"].concat(),
    ];
    for (i, doc) in bad.iter().enumerate() {
        assert!(PluginState::from_bytes(doc).is_err(), "bad document {i} is not bad");
        for target in 0..3 {
            let (_w, s) = stream(doc);
            // SAFETY: valid stream for each call.
            let r = unsafe {
                match target {
                    0 => p.component.setState(s.as_ptr()),
                    1 => p.controller.setComponentState(s.as_ptr()),
                    _ => p.controller.setState(s.as_ptr()),
                }
            };
            assert_ne!(r, kResultOk, "bad document {i} accepted by entry point {target}");
        }
        assert_eq!(component_state(&p), good, "bad document {i} changed the component");
        assert_eq!(controller_values(&p), shown, "bad document {i} changed the controller");
    }
    // SAFETY: null streams are refused, not dereferenced.
    unsafe {
        assert_ne!(p.component.setState(std::ptr::null_mut()), kResultOk);
        assert_ne!(p.component.getState(std::ptr::null_mut()), kResultOk);
        assert_ne!(p.controller.setComponentState(std::ptr::null_mut()), kResultOk);
        assert_ne!(p.controller.setState(std::ptr::null_mut()), kResultOk);
        assert_ne!(p.controller.getState(std::ptr::null_mut()), kResultOk);
    }
}

/// A factory preset chosen in the editor reaches the processor as normalized
/// values. After a save and a reload it is still shown under its name.
#[test]
fn a_factory_preset_keeps_its_name_when_the_session_is_reopened() {
    let module = load_module();
    for (i, preset) in at_core::presets::FACTORY.iter().enumerate() {
        let p = instantiate(&module);
        assert_eq!(activate(&p, FS, 256), kResultOk);
        let mut input = BlockInput::default();
        for d in DESCRIPTORS.iter().filter(|d| preset.values().get(d.id) != d.default) {
            input.points.push((d.id.id(), 0, d.to_normalized(preset.values().get(d.id))));
        }
        let mut out = Stereo::silence(256);
        assert_eq!(process_block(&p.processor, &input, &mut out.l, &mut out.r).0, kResultOk);
        let document = component_state(&p);
        deactivate(&p);

        let reopened = instantiate(&module);
        for to_controller in [false, true] {
            let (_keep, s) = stream(&document);
            // SAFETY: valid stream for the call.
            let result = unsafe {
                if to_controller {
                    reopened.controller.setComponentState(s.as_ptr())
                } else {
                    reopened.component.setState(s.as_ptr())
                }
            };
            assert_eq!(result, kResultOk);
        }
        assert_eq!(at_editor::ui::matching_factory(&saved(&reopened)), Some(i), "{}: the processor's patch", preset.name);
        assert_eq!(at_editor::ui::matching_factory(&controller_values(&reopened)), Some(i), "{}: the controller's patch", preset.name);
    }
}

#[test]
fn a_controller_without_a_processor_is_a_complete_parameter_store() {
    let module = load_module();
    let controller = create::<IEditController>(&module.factory, &CONTROLLER_CID).expect("a controller on its own");
    let patch = FACTORY[3].values();
    // SAFETY: plain controller calls with valid arguments; no component exists.
    unsafe {
        assert_eq!(controller.initialize(std::ptr::null_mut()), kResultOk);
        assert_eq!(controller.getParameterCount() as usize, PARAM_COUNT + MIDI_PARAM_COUNT as usize);
        let (_w, s) = stream(&PluginState::new(patch).to_bytes());
        assert_eq!(controller.setComponentState(s.as_ptr()), kResultOk);
        for d in DESCRIPTORS.iter() {
            let shown = controller.normalizedParamToPlain(d.id.id(), controller.getParamNormalized(d.id.id()));
            assert!((shown - patch.get(d.id)).abs() <= 1e-12 * patch.get(d.id).abs().max(1.0), "{}", d.key);
        }
        let (w, s) = stream(&[]);
        assert_eq!(controller.getState(s.as_ptr()), kResultOk);
        assert_eq!(*w.data.borrow(), PluginState::new(patch).to_bytes());
        assert_eq!(controller.setParamNormalized(P::Width.id(), 1.0), kResultOk);
        assert_eq!(controller.getParamNormalized(P::Width.id()), 1.0);
        assert!(controller.cast::<IMidiMapping>().is_some() && controller.cast::<IConnectionPoint>().is_some());
        assert!(controller.cast::<IAudioProcessor>().is_none() && controller.cast::<IComponent>().is_none());
        assert_eq!(controller.setComponentHandler(std::ptr::null_mut()), kResultOk);
        assert_eq!(controller.terminate(), kResultOk);
    }
    // And its editor port says honestly that there is no telemetry path.
    let alone = ComWrapper::new(attractor_vst3::Controller::new());
    let port = attractor_vst3::editor_port(alone.shared());
    assert!(port.meter().is_none() && port.telemetry().is_none());
    port.panic(); // nothing to reach; must not fail
    assert_eq!(port.param(P::Rate), 1.0);
}

#[test]
fn a_state_set_while_playing_replaces_the_patch_at_the_next_call_without_cutting_notes() {
    let module = load_module();
    let p = instantiate(&module);
    assert_eq!(activate(&p, FS, 256), kResultOk);
    let mut held = Timeline::new();
    held.at(0, native_on(0, 60, 7, 1.0));
    let (playing, _) = run(&p.processor, &mut held, 4_096, &[256]);
    assert!(playing.peak() > 0.01);
    // A Lorenz Orbit patch, louder, with other continuous controls.
    let restored = FACTORY[0].values().with(P::OutputDb, 0.0).with(P::Width, 1.0);
    assert!(restored.model() != ParamValues::default().model() && restored.mode() != ParamValues::default().mode());
    assert_eq!(set_component_state(&p, &restored), kResultOk);
    assert_eq!(component_state(&p), PluginState::new(restored).to_bytes(), "a saved state is the restored patch at once");
    let mut none = Timeline::new();
    let (after, flags) = run(&p.processor, &mut none, 2_048, &[256]);
    let mut next = Timeline::new();
    next.at(0, native_on(0, 69, 9, 1.0));
    let (new_note, _) = run(&p.processor, &mut next, 2_048, &[256]);

    // The engine doing the same: the held note keeps its model and mode, the
    // continuous controls glide, the next note is a Lorenz system in Orbit.
    let mut e = engine(FS, &ParamValues::default());
    let (want_playing, _) = render_into(&mut e, &mut held, 4_096, &[256]);
    e.restore(&restored);
    let (want_after, _) = render_into(&mut e, &mut none, 2_048, &[256]);
    let (want_new, log) = render_into(&mut e, &mut next, 2_048, &[256]);
    assert!(playing.bit_equal(&want_playing));
    assert!(after.bit_equal(&want_after), "the restore is the engine's restore at the call boundary");
    assert!(new_note.bit_equal(&want_new));
    assert_eq!(log.last.voices, 2, "the held note was not cut by the restore");
    assert!(after.peak() > playing.peak(), "the held note is still sounding, now at the restored output level");
    assert!(flags.iter().all(|f| *f == 0), "no silent block: nothing was cut");
    // Without the restore the audio is different (the restore is audible).
    let mut plain = engine(FS, &ParamValues::default());
    render_into(&mut plain, &mut held, 4_096, &[256]);
    assert!(!render_into(&mut plain, &mut none, 2_048, &[256]).0.bit_equal(&after));
    deactivate(&p);
    assert_eq!(component_state(&p), PluginState::new(restored).to_bytes());
}

/// A core engine driven call for call like the processor under test: a
/// state set from the UI thread is taken at the start of the next call,
/// before that call's automation.
struct Mirror {
    engine: Engine,
    pending: Option<ParamValues>,
}

impl Mirror {
    /// One 256-frame call with automation points at offset 0 (normalized, as the host sends them).
    fn call(&mut self, points: &[(P, f64)], note: Option<EventKind>) -> Stereo {
        if let Some(values) = self.pending.take() {
            self.engine.restore(&values);
        }
        let mut sorted = points.to_vec();
        sorted.sort_by_key(|(id, _)| id.id());
        let mut events = EventBuffer::new();
        for (id, normalized) in sorted {
            events.push(0, EventKind::Param { id, plain: id.desc().sanitize_normalized(normalized).unwrap() });
        }
        if let Some(note) = note {
            events.push(0, note);
        }
        let mut out = Stereo::silence(256);
        assert!(!self.engine.process(&events, &mut out.l, &mut out.r).rejected);
        out
    }
}

#[test]
fn state_and_automation_are_ordered_by_arrival() {
    let module = load_module();
    let n = |id: P, plain: f64| id.desc().to_normalized(plain);
    let a = ParamValues::default().with(P::Rate, 2.0).with(P::Width, 0.9).with(P::Model, 0.0);
    let b = ParamValues::default().with(P::Rate, 0.5).with(P::Width, 0.1).with(P::Seed, 9.0);

    // Active: every call is mirrored on a core engine, so what the engine
    // inside the processor holds is checked as well as what the store says.
    let p = instantiate(&module);
    assert_eq!(activate(&p, FS, 256), kResultOk);
    let mut mirror = Mirror { engine: engine(FS, &ParamValues::default()), pending: None };
    let call = |mirror: &mut Mirror, points: &[(P, f64)], note: Option<(i16, i32)>| {
        let mut input = BlockInput::default();
        // The host lists the queues in the order given, which is not ascending ID.
        let normalized: Vec<(P, f64)> = points.iter().map(|(id, plain)| (*id, n(*id, *plain))).collect();
        for (id, value) in normalized.iter() {
            input.points.push((id.id(), 0, *value));
        }
        if let Some((key, id)) = note {
            input.events.push(note_on_event(0, 0, key, id, 1.0));
        }
        let mut got = Stereo::silence(256);
        assert_eq!(process_block(&p.processor, &input, &mut got.l, &mut got.r).0, kResultOk);
        let want = mirror.call(&normalized, note.map(|(key, id)| native_on(0, key as u8, id, 1.0)));
        assert!(got.bit_equal(&want), "the processor's engine is not where the mirrored engine is");
    };
    let set_state = |mirror: &mut Mirror, values: &ParamValues| {
        assert_eq!(set_component_state(&p, values), kResultOk);
        assert_eq!(saved(&p), *values, "a state is what a save returns from the moment it is set");
        mirror.pending = Some(*values);
    };
    call(&mut mirror, &[], Some((57, 1)));
    // A state, then automation: the automation is the newer value of what it touches.
    set_state(&mut mirror, &a);
    call(&mut mirror, &[(P::Rate, 3.0)], None);
    assert_eq!(saved(&p), a.with(P::Rate, wire(P::Rate, 3.0)), "automation after a state wins, the rest is the state");
    // Automation, then a state: the state replaces everything, at once and after the next call.
    call(&mut mirror, &[(P::Width, 0.5), (P::Rate, 1.5)], None);
    assert_eq!(saved(&p).get(P::Width), 0.5);
    set_state(&mut mirror, &b);
    call(&mut mirror, &[], None);
    assert_eq!(saved(&p), b, "a state after automation wins, and still does after the audio thread took it");
    // A state and, in the very next call, automation: the automation wins.
    set_state(&mut mirror, &a);
    call(&mut mirror, &[(P::Width, 0.25), (P::Mode, 0.0)], Some((64, 2)));
    assert_eq!(saved(&p), a.with(P::Width, 0.25).with(P::Mode, 0.0));
    // Two states with no call between them: the later one.
    set_state(&mut mirror, &b);
    set_state(&mut mirror, &a);
    call(&mut mirror, &[], Some((69, 3)));
    assert_eq!(saved(&p), a);
    for _ in 0..8 {
        call(&mut mirror, &[], None);
    }
    assert_eq!(mirror.engine.values(), &a, "and the engine holds the same patch as the store");
    assert_eq!(mirror.engine.active_voices(), 3, "none of the restores cut a note");
    deactivate(&p);
    assert_eq!(saved(&p), a, "deactivation keeps the patch");

    // Never activated: the state is simply the patch, and it survives activation.
    let p = instantiate(&module);
    assert_eq!(set_component_state(&p, &a), kResultOk);
    assert_eq!(saved(&p), a);
    assert_eq!(set_component_state(&p, &b), kResultOk);
    assert_eq!(activate(&p, FS, 256), kResultOk);
    let mut note = Timeline::new();
    note.at(0, native_on(0, 57, 1, 1.0));
    let (got, _) = run(&p.processor, &mut note, 1_024, &[256]);
    let (want, _) = render(&b, FS, &mut note, 1_024, &[256]);
    assert!(got.bit_equal(&want), "activation starts from the last state");
    // A state set while active and never taken by a call is not lost by deactivation.
    assert_eq!(set_component_state(&p, &a), kResultOk);
    deactivate(&p);
    assert_eq!(saved(&p), a);
    assert_eq!(activate(&p, FS, 256), kResultOk);
    let (got, _) = run(&p.processor, &mut note, 1_024, &[256]);
    let (want, _) = render(&a, FS, &mut note, 1_024, &[256]);
    assert!(got.bit_equal(&want) && got.peak() > 0.0);
    deactivate(&p);
}

#[test]
fn a_normalized_value_too_small_to_mean_anything_is_stored_as_zero() {
    // The engine takes |v| < 1e-30 as 0 (`params::flush_tiny`). What the
    // processor and the controller store, and so what a saved state holds,
    // must be the same 0, not the 1e-33 the host sent.
    let module = load_module();
    let p = instantiate(&module);
    assert_eq!(activate(&p, FS, 256), kResultOk);
    let mut input = BlockInput::default();
    input.points.push((P::Projection.id(), 0, 1.0e-33));
    input.points.push((P::Width.id(), 0, 1.0e-40));
    let (mut l, mut r) = (vec![0.0f32; 256], vec![0.0f32; 256]);
    assert_eq!(process_block(&p.processor, &input, &mut l, &mut r).0, kResultOk);
    let stored = saved(&p);
    assert_eq!(stored.get(P::Projection).to_bits(), 0f64.to_bits(), "processor: projection");
    assert_eq!(stored.get(P::Width).to_bits(), 0f64.to_bits(), "processor: width");
    // SAFETY: plain controller calls.
    unsafe {
        assert_eq!(p.controller.setParamNormalized(P::Width.id(), 1.0e-33), kResultOk);
        assert_eq!(p.controller.getParamNormalized(P::Width.id()).to_bits(), 0f64.to_bits(), "controller: width");
    }
    assert_eq!(controller_values(&p).get(P::Width).to_bits(), 0f64.to_bits());
    // A stepped parameter stores the whole number the engine plays.
    let mut input = BlockInput::default();
    input.points.push((P::Model.id(), 0, 0.8));
    input.points.push((P::Seed.id(), 0, 0.123_456));
    assert_eq!(process_block(&p.processor, &input, &mut l, &mut r).0, kResultOk);
    let stored = saved(&p);
    assert_eq!(stored.get(P::Model), 2.0);
    assert_eq!(stored.get(P::Seed), (0.123_456f64 * 65_535.0).round());
    deactivate(&p);
}

/// A `ProcessData` for a call without buses.
fn bare(frames: i32, changes: *mut IParameterChanges, events: *mut IEventList) -> ProcessData {
    ProcessData {
        processMode: ProcessModes_::kOffline as i32,
        symbolicSampleSize: SymbolicSampleSizes_::kSample32 as i32,
        numSamples: frames,
        numInputs: 0,
        numOutputs: 0,
        inputs: std::ptr::null_mut(),
        outputs: std::ptr::null_mut(),
        inputParameterChanges: changes,
        outputParameterChanges: std::ptr::null_mut(),
        inputEvents: events,
        outputEvents: std::ptr::null_mut(),
        processContext: std::ptr::null_mut(),
    }
}

fn one_queue(id: u32, points: Vec<(i32, f64)>) -> ComPtr<IParameterChanges> {
    let queue = ComWrapper::new(Queue { id, points, claim: 0 }).to_com_ptr::<IParamValueQueue>().unwrap();
    ComWrapper::new(Changes { queues: vec![queue] }).to_com_ptr::<IParameterChanges>().unwrap()
}

#[test]
fn lifecycle_tail_latency_and_sample_rate_changes() {
    let module = load_module();
    let p = instantiate(&module);
    let setup = |rate: f64, max: i32| -> tresult {
        let mut setup = ProcessSetup {
            processMode: 0,
            symbolicSampleSize: SymbolicSampleSizes_::kSample32 as i32,
            maxSamplesPerBlock: max,
            sampleRate: rate,
        };
        // SAFETY: valid pointer to a local.
        unsafe { p.processor.setupProcessing(&mut setup) }
    };
    // Unsupported setups are refused; the plugin stays usable.
    for (rate, max) in [(8_000.0, 256), (31_999.0, 256), (384_000.0, 256), (f64::NAN, 256), (f64::INFINITY, 256), (FS, 0), (FS, -4)] {
        assert_ne!(setup(rate, max), kResultOk, "setup {rate} Hz / {max} frames must be refused");
    }
    // The engine keeps no per-block scratch: any positive maximum block is fine.
    assert_eq!(setup(FS, 1 << 20), kResultOk);
    assert_eq!(setup(FS, 512), kResultOk);
    // Processing while inactive renders silence and says so: every supplied sample is overwritten.
    let mut out = Stereo { l: vec![0.25; 64], r: vec![0.25; 64] };
    let mut input = BlockInput::default();
    input.events.push(note_on_event(0, 0, 60, 1, 1.0));
    assert_eq!(process_block(&p.processor, &input, &mut out.l, &mut out.r), (kResultOk, 0b11));
    assert!(out.l.iter().chain(out.r.iter()).all(|v| v.to_bits() == 0));

    // SAFETY: plain queries.
    let tail = || unsafe { p.processor.getTailSamples() };
    assert_eq!(release_tail_frames(48_000.0), 960_513, "ceil(20.01 s) plus the 33 frames the decimator drains");
    for rate in [32_000.0, 44_100.0, 48_000.0, 88_200.0, 96_000.0, 176_400.0, 192_000.0] {
        assert_eq!(activate(&p, rate, 512), kResultOk, "{rate}");
        let finite = release_tail_frames(rate) as u32;
        assert_eq!(finite, (20.01 * rate).round() as u32 + 33);
        assert_eq!(tail(), finite, "nothing held: the longest release at {rate} Hz");
        // A held note: not a finite tail.
        let mut t = Timeline::new();
        t.at(0, native_on(0, 69, 1, 1.0));
        let (out, _) = run(&p.processor, &mut t, 2_048, &[512]);
        assert_eq!(tail(), kInfiniteTail, "a held key is not a finite tail");
        // The pitch is right at this rate: the same samples as the engine prepared for it.
        let (want, _) = render(&ParamValues::default(), rate, &mut t, 2_048, &[512]);
        assert!(out.bit_equal(&want) && out.peak() > 0.0, "{rate} Hz");
        // Pedal down, key up: still held. Pedal up: finite again.
        let mut input = BlockInput::default();
        input.points.push((midi_param_id(0, MidiKind::Sustain), 0, 1.0));
        input.events.push(note_off_event(10, 0, 69, 1));
        let mut scratch = Stereo::silence(512);
        process_block(&p.processor, &input, &mut scratch.l, &mut scratch.r);
        assert_eq!(tail(), kInfiniteTail, "a pedal-held note is not a finite tail");
        let mut input = BlockInput::default();
        input.points.push((midi_param_id(0, MidiKind::Sustain), 0, 0.0));
        process_block(&p.processor, &input, &mut scratch.l, &mut scratch.r);
        assert_eq!(tail(), finite);
        // SAFETY: plain query.
        assert_eq!(unsafe { p.processor.getLatencySamples() }, 16, "the latency is the same at every rate");
        // Deactivate before the rate changes (the VST3 lifecycle); the next activation starts clean.
        deactivate(&p);
        assert_eq!(tail(), finite, "deactivated: nothing is held");
    }

    // A zero-sample call without buses applies parameter changes and nothing else (how rawDAWg flushes).
    assert_eq!(activate(&p, FS, 64), kResultOk);
    let rate = P::Rate.desc().to_normalized(2.5);
    let changes = one_queue(P::Rate.id(), vec![(0, 0.1), (0, rate)]);
    let notes = ComWrapper::new(Events { events: vec![note_on_event(0, 0, 60, 1, 1.0)] }).to_com_ptr::<IEventList>().unwrap();
    let mut data = bare(0, changes.as_ptr(), notes.as_ptr());
    // SAFETY: valid `ProcessData` with null buses and zero samples.
    assert_eq!(unsafe { p.processor.process(&mut data) }, kResultOk);
    assert_eq!(saved(&p).get(P::Rate), wire(P::Rate, 2.5), "the flushed value (the last of its queue) is in the saved state at once");
    // No note changed and no time passed: the next call is silent, and a note
    // after it is the engine that was flushed the same way before its first frame.
    let mut silent = Stereo::silence(64);
    assert_eq!(process_block(&p.processor, &BlockInput::default(), &mut silent.l, &mut silent.r), (kResultOk, 0b11));
    let mut note = Timeline::new();
    note.at(0, native_on(0, 64, 2, 1.0));
    let (got, _) = run(&p.processor, &mut note, 1_024, &[64]);
    let mut e = engine(FS, &ParamValues::default());
    let mut flush = EventBuffer::new();
    flush.push(0, EventKind::Param { id: P::Rate, plain: wire(P::Rate, 0.1 * 0.0 + P::Rate.desc().to_plain(0.1)) });
    flush.push(0, EventKind::Param { id: P::Rate, plain: wire(P::Rate, 2.5) });
    flush.push(0, native_on(0, 60, 1, 1.0));
    let status = e.process(&flush, &mut [], &mut []);
    assert!(!status.rejected && status.silent);
    render_into(&mut e, &mut Timeline::new(), 64, &[64]);
    let (want, _) = render_into(&mut e, &mut note, 1_024, &[64]);
    assert!(got.bit_equal(&want) && got.peak() > 0.0, "the flushed value is in effect for the next rendered frame");
    deactivate(&p);

    // Samples asked for with nowhere to put them: the call fails and takes nothing.
    assert_eq!(activate(&p, FS, 64), kResultOk);
    let before = component_state(&p);
    let changes = one_queue(P::Rate.id(), vec![(0, 0.0)]);
    let mut data = bare(64, changes.as_ptr(), std::ptr::null_mut());
    // SAFETY: a `ProcessData` whose bus pointers are null; the plugin must not dereference them.
    assert_ne!(unsafe { p.processor.process(&mut data) }, kResultOk, "64 samples and no output bus");
    let mut one = [0.0f32; 64];
    let mut ptrs = [one.as_mut_ptr(), std::ptr::null_mut()];
    let mut bus =
        AudioBusBuffers { numChannels: 2, silenceFlags: 0, __field0: AudioBusBuffers__type0 { channelBuffers32: ptrs.as_mut_ptr() } };
    data.numOutputs = 1;
    data.outputs = &mut bus;
    // SAFETY: valid structures; the right channel pointer is null and must not be written.
    assert_ne!(unsafe { p.processor.process(&mut data) }, kResultOk, "a null channel");
    // SAFETY: `data.outputs` points to `bus`, a live local; as above, with a mono bus.
    let mono = unsafe {
        (*data.outputs).numChannels = 1;
        p.processor.process(&mut data)
    };
    assert_ne!(mono, kResultOk, "a mono bus");
    assert_eq!(component_state(&p), before, "a failed call applied none of its automation");
    data.numSamples = -1;
    // SAFETY: as above.
    assert_ne!(unsafe { p.processor.process(&mut data) }, kResultOk, "a negative sample count");
    // 64-bit processing is refused at process time too.
    let mut data = bare(0, std::ptr::null_mut(), std::ptr::null_mut());
    data.symbolicSampleSize = SymbolicSampleSizes_::kSample64 as i32;
    // SAFETY: as above.
    assert_ne!(unsafe { p.processor.process(&mut data) }, kResultOk);
    // SAFETY: a null `ProcessData` is refused, not dereferenced.
    assert_ne!(unsafe { p.processor.process(std::ptr::null_mut()) }, kResultOk);

    // setProcessing(true) after a pause lets go of every key and pedal: held notes fade with their
    // release, nothing is cut, the patch stays. (A fresh engine comes only with setActive.)
    let mut t = Timeline::new();
    t.at(0, native_on(0, 69, 1, 1.0));
    t.at(0, EventKind::Sustain { channel: 0, down: true });
    let (sounding, _) = run(&p.processor, &mut t, 512, &[64]);
    assert!(sounding.peak() > 0.0 && tail() == kInfiniteTail);
    let patch = component_state(&p);
    // SAFETY: plain lifecycle calls.
    unsafe {
        assert_eq!(p.processor.setProcessing(0), kResultOk);
        assert_eq!(p.processor.setProcessing(1), kResultOk);
    }
    let (after, _) = run(&p.processor, &mut Timeline::new(), 256, &[64]);
    assert!(after.peak() > 0.5 * sounding.peak(), "the note is releasing, not cut");
    assert!(tail() != kInfiniteTail, "nothing is held any more: key and pedal were let go");
    assert_eq!(component_state(&p), patch);
    // The default release is 0.8 s: two seconds later the output is exact silence and flagged so.
    let (later, flags) = run(&p.processor, &mut Timeline::new(), 2 * FS as usize, &[512]);
    assert!(later.l[later.len() - 512..].iter().all(|v| v.to_bits() == 0) && flags.last() == Some(&0b11), "the released note ended");
    deactivate(&p);

    // Activation, deactivation and termination in any number and order.
    for _ in 0..3 {
        assert_eq!(activate(&p, FS, 64), kResultOk);
        assert_eq!(activate(&p, 96_000.0, 64), kResultOk, "activating twice re-prepares");
        deactivate(&p);
        deactivate(&p);
    }
    // SAFETY: plain lifecycle calls.
    unsafe {
        assert_eq!(p.controller.terminate(), kResultOk);
        assert_eq!(p.component.terminate(), kResultOk);
        assert_eq!(p.component.terminate(), kResultOk, "terminating twice is harmless");
    }
}

#[test]
fn malformed_events_are_dropped_and_over_budget_calls_are_rejected_whole() {
    let module = load_module();
    let p = instantiate(&module);
    assert_eq!(activate(&p, FS, 512), kResultOk);
    let mut out = Stereo::silence(512);
    // Malformed notes and values: nothing sounds, nothing changes, and the call is not rejected.
    let mut input = BlockInput::default();
    input.events.push(note_on_event(0, 16, 60, 1, 1.0));
    input.events.push(note_on_event(0, -1, 60, 1, 1.0));
    input.events.push(note_on_event(0, 0, 128, 1, 1.0));
    input.events.push(note_on_event(0, 0, -5, 1, 1.0));
    input.events.push(note_on_event(0, 0, 60, 1, f32::NAN));
    input.events.push(note_off_event(0, 0, -1, 1));
    input.events.push(note_off_event(0, 99, 60, 1));
    let mut other_bus = note_on_event(0, 0, 60, 1, 1.0);
    other_bus.busIndex = 3;
    input.events.push(other_bus);
    let mut unknown_type = note_on_event(0, 0, 60, 1, 1.0);
    unknown_type.r#type = Event_::EventTypes_::kDataEvent as u16;
    input.events.push(unknown_type);
    input.points.push((P::Rate.id(), 0, f64::NAN));
    input.points.push((4242, 0, 0.5));
    input.points.push((midi_param_id(0, MidiKind::PitchBend), 0, f64::INFINITY));
    let before = component_state(&p);
    assert_eq!(process_block(&p.processor, &input, &mut out.l, &mut out.r), (kResultOk, 0b11));
    assert_eq!(out.peak(), 0.0);
    assert_eq!(component_state(&p), before);
    // Normalized values outside 0..1 clamp to the range ends.
    let mut input = BlockInput::default();
    input.points.push((P::Rate.id(), 0, 7.0));
    input.points.push((P::OutputDb.id(), 0, -3.0));
    process_block(&p.processor, &input, &mut out.l, &mut out.r);
    let v = saved(&p);
    assert_eq!((v.get(P::Rate), v.get(P::OutputDb)), (4.0, -60.0));
    // A well-formed event of a type the instrument does not implement is ignored; the note beside it plays.
    let mut input = BlockInput::default();
    input.points.push((P::OutputDb.id(), 0, P::OutputDb.desc().to_normalized(0.0)));
    input.events.push(unknown_type);
    input.events.push(note_on_event(0, 0, 60, 1, 1.0));
    assert_eq!(process_block(&p.processor, &input, &mut out.l, &mut out.r), (kResultOk, 0));
    assert!(out.peak() > 0.0);
    let good = saved(&p);

    // Exactly 4096 points and events: the admission limit, accepted.
    let ramp = |count: usize| -> BlockInput {
        let mut input = BlockInput::default();
        for i in 0..count {
            input.points.push((P::Projection.id(), (i * 512 / count) as i32, i as f64 / (count - 1) as f64));
        }
        input
    };
    assert_eq!(MAX_EVENTS, 4096);
    assert_eq!(process_block(&p.processor, &ramp(4096), &mut out.l, &mut out.r), (kResultOk, 0));
    assert_eq!(saved(&p), good.with(P::Projection, 1.0), "4096 points are all applied");
    assert!(out.peak() > 0.0, "and the note is still sounding");
    let good = saved(&p);

    // Every kind of call the engine refuses: silence, flagged so, nothing
    // of the call applied, every note dropped; the next note plays.
    let rejected = |what: &str, input: &BlockInput| {
        let mut out = Stereo { l: vec![0.5; 512], r: vec![0.5; 512] };
        let mut note = BlockInput::default();
        note.events.push(note_on_event(0, 1, 62, 5, 1.0));
        assert_eq!(process_block(&p.processor, &note, &mut out.l, &mut out.r), (kResultOk, 0), "{what}: a note sounds first");
        out.l.fill(0.5);
        assert_eq!(process_block(&p.processor, input, &mut out.l, &mut out.r), (kResultOk, 0b11), "{what}: silent and flagged so");
        assert!(out.l.iter().chain(out.r.iter()).all(|v| v.to_bits() == 0), "{what}: every sample is zero");
        assert_eq!(saved(&p), good, "{what}: none of the call's automation reached the store");
        assert_eq!(process_block(&p.processor, &BlockInput::default(), &mut out.l, &mut out.r), (kResultOk, 0b11), "{what}: notes dropped");
        // SAFETY: plain query.
        assert_ne!(unsafe { p.processor.getTailSamples() }, kInfiniteTail, "{what}: nothing is held any more");
    };
    rejected("4097 points", &ramp(4097));
    let mut flood = BlockInput::default();
    for i in 0..3_000 {
        flood.events.push(note_on_event(i % 512, 0, 40 + (i % 40) as i16, 100 + i, 1.0));
        flood.points.push((P::Width.id(), i % 512, (i % 10) as f64 / 10.0));
    }
    rejected("3000 notes and 3000 points", &flood);
    let mut late = BlockInput::default();
    late.points.push((P::Width.id(), 3, 0.9));
    late.points.push((P::Width.id(), 513, 0.1));
    rejected("a point past the block's length", &late);
    let mut early = BlockInput::default();
    early.points.push((P::Width.id(), -1, 0.9));
    rejected("a point at a negative offset", &early);
    let mut late = BlockInput::default();
    late.points.push((P::Width.id(), 0, 0.9));
    late.events.push(note_on_event(100_000, 0, 60, 8, 1.0));
    rejected("a note far past the block", &late);
    let mut early = BlockInput::default();
    early.events.push(note_off_event(-7, 0, 60, 8));
    rejected("a note-off at a negative offset", &early);
    let mut controller = BlockInput::default();
    controller.points.push((midi_param_id(0, MidiKind::Sustain), 513, 1.0));
    rejected("a controller point past the block's length", &controller);

    // More queues than there are parameters: refused without reading them all.
    let call = |changes: &ComPtr<IParameterChanges>, out: &mut Stereo| -> (tresult, u64) {
        let mut ptrs = [out.l.as_mut_ptr(), out.r.as_mut_ptr()];
        let mut bus =
            AudioBusBuffers { numChannels: 2, silenceFlags: 0, __field0: AudioBusBuffers__type0 { channelBuffers32: ptrs.as_mut_ptr() } };
        let mut data = bare(out.l.len() as i32, changes.as_ptr(), std::ptr::null_mut());
        data.numOutputs = 1;
        data.outputs = &mut bus;
        // SAFETY: every pointer in `data` refers to a live local for the duration of the call.
        let r = unsafe { p.processor.process(&mut data) };
        (r, bus.silenceFlags)
    };
    let queue = |points: Vec<(i32, f64)>, claim: i32| {
        ComWrapper::new(Queue { id: P::Width.id(), points, claim }).to_com_ptr::<IParamValueQueue>().unwrap()
    };
    let many =
        ComWrapper::new(Changes { queues: (0..95).map(|_| queue(vec![(0, 0.9)], 0)).collect() }).to_com_ptr::<IParameterChanges>().unwrap();
    let mut note = BlockInput::default();
    note.events.push(note_on_event(0, 1, 62, 5, 1.0));
    assert_eq!(process_block(&p.processor, &note, &mut out.l, &mut out.r), (kResultOk, 0));
    assert_eq!(call(&many, &mut out), (kResultOk, 0b11), "95 queues");
    assert_eq!(saved(&p), good);
    let exactly =
        ComWrapper::new(Changes { queues: (0..94).map(|_| queue(vec![(0, 0.9)], 0)).collect() }).to_com_ptr::<IParameterChanges>().unwrap();
    assert_eq!(process_block(&p.processor, &note, &mut out.l, &mut out.r), (kResultOk, 0));
    assert_eq!(call(&exactly, &mut out), (kResultOk, 0), "94 queues are within the bound");
    assert_eq!(saved(&p), good.with(P::Width, 0.9));
    let good = saved(&p);
    // A host that declares two billion points and delivers three: the
    // traversal stops at the budget, and the call is refused.
    let liar = ComWrapper::new(Changes { queues: vec![queue(vec![(0, 0.1), (1, 0.2), (2, 0.3)], i32::MAX)] })
        .to_com_ptr::<IParameterChanges>()
        .unwrap();
    let started = std::time::Instant::now();
    assert_eq!(call(&liar, &mut out), (kResultOk, 0b11), "a queue that lies about its length");
    assert!(started.elapsed() < std::time::Duration::from_secs(2), "the traversal is bounded: {:?}", started.elapsed());
    assert_eq!(saved(&p), good);

    // After all of that the instrument still plays, and the engine counted no fault.
    let mut input = BlockInput::default();
    input.events.push(note_on_event(0, 0, 60, 1, 1.0));
    assert_eq!(process_block(&p.processor, &input, &mut out.l, &mut out.r), (kResultOk, 0));
    assert!(out.peak() > 0.0 && out.is_finite(), "and the next note plays");
    deactivate(&p);
}

/// The processor and the controller as COM objects of this executable (the
/// crate linked statically), connected the way a host connects them.
struct Linked {
    plugin: Plugin,
    port: Arc<dyn at_editor::HostPort>,
    connections: (ComPtr<IConnectionPoint>, ComPtr<IConnectionPoint>),
}

fn linked() -> Linked {
    let processor = ComWrapper::new(attractor_vst3::Processor::new());
    let controller = ComWrapper::new(attractor_vst3::Controller::new());
    let component = processor.to_com_ptr::<IComponent>().unwrap();
    let plugin = Plugin {
        processor: component.cast::<IAudioProcessor>().unwrap(),
        component,
        controller: controller.to_com_ptr::<IEditController>().unwrap(),
    };
    let early = attractor_vst3::editor_port(controller.shared());
    assert!(early.meter().is_none() && early.telemetry().is_none(), "not connected yet: no telemetry path");
    let a = plugin.component.cast::<IConnectionPoint>().expect("processor IConnectionPoint");
    let b = plugin.controller.cast::<IConnectionPoint>().expect("controller IConnectionPoint");
    // SAFETY: valid connection points; the order a host uses.
    unsafe {
        assert_eq!(a.connect(b.as_ptr()), kResultOk);
        assert_eq!(b.connect(a.as_ptr()), kResultOk);
        assert_ne!(a.connect(std::ptr::null_mut()), kResultOk);
    }
    let port = attractor_vst3::editor_port(controller.shared());
    assert!(port.meter().is_some() && port.telemetry().is_some(), "connected: the editor has a telemetry path");
    assert!(early.telemetry().is_none(), "a port keeps the link it was made with (the editor is opened after connecting)");
    Linked { plugin, port, connections: (a, b) }
}

#[test]
fn telemetry_meter_and_panic_cross_the_processor_controller_link() {
    let Linked { plugin: p, port, connections } = linked();
    assert_eq!(activate(&p, FS, 256), kResultOk);
    let telemetry = port.telemetry().unwrap();
    // Editor closed: nothing is published.
    let mut note = Timeline::new();
    note.at(0, native_on(0, 57, 1, 1.0));
    run(&p.processor, &mut note, 256, &[256]);
    let mut count = 0;
    telemetry.drain_trajectory(|_| count += 1);
    telemetry.drain_scope(|_, _| count += 1);
    assert_eq!(count, 0, "telemetry is off until an editor turns it on");
    // Editor open: the trajectory of the sounding voice at a fixed cadence, and the output itself.
    telemetry.set_enabled(true);
    let (out, _) = run(&p.processor, &mut Timeline::new(), 2_048, &[256]);
    let mut points = Vec::new();
    telemetry.drain_trajectory(|point| points.push(point));
    assert_eq!(points.len(), 2_048 / 16, "one record every 16 frames while a voice sounds");
    assert!(points.iter().all(|q| q.model == 1 && q.x.is_finite() && q.y.is_finite() && q.z.is_finite()), "the Rössler voice");
    assert!(points.windows(2).any(|w| w[0].x != w[1].x), "the trajectory moves");
    assert!(points.iter().all(|q| q.serial == points[0].serial), "one voice");
    let (mut l, mut r) = (Vec::new(), Vec::new());
    telemetry.drain_scope(|a, b| {
        l.push(a);
        r.push(b);
    });
    assert!(l == out.l && r == out.r, "the scope is the samples the host received");
    let (meter, seq) = port.meter().unwrap().expect("a complete reading");
    assert!(meter.voices == 1 && seq >= 9 && meter.peak_l > 0.0 && meter.sample_rate == 48_000.0);
    assert_eq!((meter.solver_faults, meter.rejected_calls, meter.malformed_events), (0, 0, 0));
    assert_eq!(telemetry.dropped(), (0, 0));

    // The panic button: only a flag from the editor's side; the next call silences everything.
    // SAFETY: plain query.
    assert_eq!(unsafe { p.processor.getTailSamples() }, kInfiniteTail);
    port.panic();
    let (after, flags) = run(&p.processor, &mut Timeline::new(), 512, &[256]);
    assert!(after.l[33..].iter().chain(after.r[33..].iter()).all(|v| v.to_bits() == 0), "silent once the decimator has drained");
    assert_eq!(flags[1], 0b11);
    // SAFETY: plain query.
    assert_ne!(unsafe { p.processor.getTailSamples() }, kInfiniteTail);
    let (meter, _) = port.meter().unwrap().expect("a complete reading");
    assert_eq!(meter.voices, 0);
    // One press is one panic: the next note plays.
    let mut next = Timeline::new();
    next.at(0, native_on(0, 60, 2, 1.0));
    assert!(run(&p.processor, &mut next, 512, &[256]).0.peak() > 0.0);

    // A rejected call counts in the meter the editor shows.
    let mut late = BlockInput::default();
    late.events.push(note_on_event(999, 0, 60, 3, 1.0));
    let mut out = Stereo::silence(256);
    assert_eq!(process_block(&p.processor, &late, &mut out.l, &mut out.r), (kResultOk, 0b11));
    assert_eq!(port.meter().unwrap().unwrap().0.rejected_calls, 1);

    // Disconnected: the editor is told there is no telemetry path any more.
    // SAFETY: valid connection points.
    unsafe {
        assert_eq!(connections.1.disconnect(connections.0.as_ptr()), kResultOk);
        assert_eq!(connections.0.disconnect(connections.1.as_ptr()), kResultOk);
    }
    assert!(port.meter().is_none() && port.telemetry().is_none());
    port.panic();
    deactivate(&p);
}

#[test]
fn the_allocation_guard_observes_the_statically_linked_adapter() {
    // Positive control: activation allocates (engine, tables) and the guard sees it.
    let module = static_module();
    let p = instantiate(&module);
    let (r, heap) = alloc_guard::guarded(|| activate(&p, FS, 256));
    assert_eq!(r, kResultOk);
    assert!(heap.allocs > 1, "activation must be seen allocating: {heap:?}");
    let (_, heap) = alloc_guard::guarded(|| deactivate(&p));
    assert!(heap.frees > 1, "deactivation must be seen freeing: {heap:?}");
    // And it is the same plugin as the shared library: same audio.
    let mut t = canonical(&mut performance());
    let render_with = |module: &Module, t: &mut Timeline| {
        let p = instantiate(module);
        assert_eq!(set_component_state(&p, &quick()), kResultOk);
        assert_eq!(activate(&p, FS, 512), kResultOk);
        let (out, _) = run(&p.processor, t, 12_000, &[512]);
        deactivate(&p);
        out
    };
    let a = render_with(&module, &mut t);
    let b = render_with(&load_module(), &mut t);
    assert!(a.bit_equal(&b) && a.peak() > 0.01);
    // The objects the next test builds directly are the same class again.
    let Linked { plugin: direct, .. } = linked();
    assert_eq!(set_component_state(&direct, &quick()), kResultOk);
    assert_eq!(activate(&direct, FS, 512), kResultOk);
    assert!(run(&direct.processor, &mut t, 12_000, &[512]).0.bit_equal(&a));
    deactivate(&direct);
}

#[test]
fn process_does_not_allocate_or_free_under_worst_case_load() {
    // Eight Thomas voices in Orbit at the rate cap (the costliest admitted
    // setting), the editor's telemetry on and never drained (so its rings
    // fill and drop), dense notes (steals on almost every call), automation
    // of every parameter, controller queues, flushes, rejected calls,
    // restores, resets and panics.
    let Linked { plugin: p, port, .. } = linked();
    let worst = ParamValues::default()
        .with(P::Model, 2.0)
        .with(P::Mode, 0.0)
        .with(P::Rate, 4.0)
        .with(P::Width, 1.0)
        .with(P::Release, 50.0)
        .with(P::Attack, 2.0);
    assert_eq!(set_component_state(&p, &worst), kResultOk);
    assert_eq!(activate(&p, FS, 1024), kResultOk);
    port.telemetry().unwrap().set_enabled(true);
    let mut rng = Rng(5);
    let mut out = Stereo::silence(4096);
    let (mut sounding, mut rejected_rounds, mut flushes) = (0, 0, 0);
    for round in 0..96 {
        // Oversized-but-valid buffers too: 4096 frames with a declared maximum of 1024.
        let frames = [1usize, 7, 64, 127, 256, 1024, 0, 4096][round % 8];
        // Build the host objects outside the guarded call.
        let count = match round % 12 {
            11 => 4_500,
            5 => 1_300,
            _ => 40 + round,
        };
        let mut points: Vec<Vec<(i32, f64)>> = vec![Vec::new(); PARAM_COUNT + 5];
        let mut events = Vec::new();
        let mut offsets: Vec<i32> = (0..count).map(|_| rng.below(frames.max(1) as u64) as i32).collect();
        offsets.sort();
        for (i, at) in offsets.into_iter().enumerate() {
            match rng.below(8) {
                0..=3 => events.push(note_on_event(
                    at,
                    rng.below(16) as i16,
                    60 + rng.below(40) as i16,
                    if rng.below(3) == 0 { -1 } else { (round * 10_000 + i) as i32 },
                    rng.unit() as f32,
                )),
                4 => events.push(note_off_event(at, rng.below(16) as i16, 60 + rng.below(40) as i16, -1)),
                5 => points[PARAM_COUNT + rng.below(5) as usize].push((at, rng.unit())),
                _ => points[rng.below(PARAM_COUNT as u64) as usize].push((at, rng.unit())),
            }
        }
        let queues: Vec<ComPtr<IParamValueQueue>> = points
            .into_iter()
            .enumerate()
            .filter(|(_, pts)| !pts.is_empty())
            .map(|(i, pts)| {
                let id = if i < PARAM_COUNT {
                    DESCRIPTORS[i].id.id()
                } else {
                    let kinds =
                        [MidiKind::PitchBend, MidiKind::Sustain, MidiKind::AllSoundOff, MidiKind::ResetControllers, MidiKind::AllNotesOff];
                    midi_param_id((round % 16) as u8, kinds[i - PARAM_COUNT])
                };
                ComWrapper::new(Queue { id, points: pts, claim: 0 }).to_com_ptr::<IParamValueQueue>().unwrap()
            })
            .collect();
        let changes = ComWrapper::new(Changes { queues }).to_com_ptr::<IParameterChanges>().unwrap();
        let list = ComWrapper::new(Events { events }).to_com_ptr::<IEventList>().unwrap();
        // Things the other threads do between calls (they may allocate; the call that answers them may not).
        if round % 16 == 3 {
            assert_eq!(set_component_state(&p, &worst.with(P::Dynamics, rng.unit())), kResultOk);
        }
        if round % 16 == 9 {
            port.panic();
        }
        let mut out_ptrs = [out.l.as_mut_ptr(), out.r.as_mut_ptr()];
        let mut output = AudioBusBuffers {
            numChannels: 2,
            silenceFlags: 0,
            __field0: AudioBusBuffers__type0 { channelBuffers32: out_ptrs.as_mut_ptr() },
        };
        let mut data = bare(frames as i32, changes.as_ptr(), list.as_ptr());
        data.processMode = ProcessModes_::kRealtime as i32;
        data.numOutputs = 1;
        data.outputs = &mut output;
        let restart = round % 32 == 20;
        // SAFETY: every pointer in `data` refers to a live local for the duration of the call.
        let (r, heap) = alloc_guard::guarded(|| unsafe {
            if restart {
                // The reset point, on the audio thread as some hosts call it.
                p.processor.setProcessing(1);
            }
            let r = p.processor.process(&mut data);
            (r, p.processor.getTailSamples(), p.processor.getLatencySamples())
        });
        assert_eq!(r.0, kResultOk);
        assert_eq!(
            heap,
            alloc_guard::HeapUse::NONE,
            "round {round} ({frames} frames, {count} events): heap activity inside IAudioProcessor::process"
        );
        assert!(out.l[..frames].iter().chain(out.r[..frames].iter()).all(|v| v.is_finite() && v.abs() <= 0.99));
        sounding += usize::from(frames > 0 && output.silenceFlags == 0);
        rejected_rounds += usize::from(count > 4096);
        flushes += usize::from(frames == 0);
    }
    assert!(sounding > 40 && rejected_rounds == 8 && flushes == 12, "{sounding} {rejected_rounds} {flushes}: the load was real");
    let (meter, _) = port.meter().unwrap().expect("a complete reading");
    assert!(meter.steals > 100, "voices were stolen: {}", meter.steals);
    assert_eq!(meter.rejected_calls, 8, "the over-budget calls were rejected, and only those");
    assert_eq!((meter.solver_faults, meter.output_faults, meter.ledger_overflows), (0, 0, 0));
    let (lost_trajectory, lost_scope) = port.telemetry().unwrap().dropped();
    assert!(lost_scope > 0, "the scope ring filled and dropped ({lost_trajectory}, {lost_scope}): telemetry pressure was real");
    deactivate(&p);
}

#[test]
fn instances_are_independent_and_release_cleanly() {
    let module = load_module();
    let a = instantiate(&module);
    let b = instantiate(&module);
    assert_eq!(activate(&a, FS, 256), kResultOk);
    assert_eq!(activate(&b, FS, 256), kResultOk);
    let mut t = Timeline::new();
    t.at(0, native_on(0, 60, 1, 1.0));
    t.at(0, EventKind::Sustain { channel: 0, down: true });
    t.at(0, EventKind::PitchBend { channel: 0, value: 1.0 });
    t.at(0, EventKind::Param { id: P::Rate, plain: 2.9 });
    let (out_a, _) = run(&a.processor, &mut t, 2_048, &[256]);
    let mut none = Timeline::new();
    let (out_b, flags) = run(&b.processor, &mut none, 2_048, &[256]);
    assert!(out_a.peak() > 0.01);
    assert_eq!(out_b.peak(), 0.0, "the second instance heard nothing of the first");
    assert!(flags.iter().all(|f| *f == 0b11));
    assert_eq!(component_state(&b), PluginState::default().to_bytes());
    assert_ne!(component_state(&a), PluginState::default().to_bytes());
    // The same note in both now: `b` plays the default patch from its own start.
    let mut note = Timeline::new();
    note.at(0, native_on(0, 64, 2, 1.0));
    let (got, _) = run(&b.processor, &mut note, 1_024, &[256]);
    let mut e = engine(FS, &ParamValues::default());
    render_into(&mut e, &mut Timeline::new(), 2_048, &[256]);
    assert!(got.bit_equal(&render_into(&mut e, &mut note, 1_024, &[256]).0));
    deactivate(&a);
    deactivate(&b);
    // Many create/destroy cycles, connected and released in every order:
    // nothing leaks into later instances and nothing crashes on release.
    for round in 0..60 {
        let p = instantiate(&module);
        let (pc, cc) = (p.component.cast::<IConnectionPoint>().unwrap(), p.controller.cast::<IConnectionPoint>().unwrap());
        // SAFETY: plain lifecycle calls on valid objects.
        unsafe {
            assert_eq!(pc.connect(cc.as_ptr()), kResultOk);
            assert_eq!(cc.connect(pc.as_ptr()), kResultOk);
        }
        assert_eq!(activate(&p, FS, 64), kResultOk);
        if round % 2 == 0 {
            let mut t = Timeline::new();
            t.at(0, native_on(0, 60, 1, 1.0));
            assert!(run(&p.processor, &mut t, 128, &[64]).0.peak() > 0.0);
        }
        if round % 3 != 0 {
            deactivate(&p);
        }
        // SAFETY: plain lifecycle calls.
        unsafe {
            if round % 4 < 2 {
                pc.disconnect(cc.as_ptr());
                cc.disconnect(pc.as_ptr());
            }
            if round % 2 == 0 {
                p.controller.terminate();
                p.component.terminate();
            } else {
                p.component.terminate();
                p.controller.terminate();
            }
        }
        let Plugin { component, processor, controller } = p;
        if round % 3 == 0 {
            drop((controller, cc, pc, processor, component));
        } else {
            drop((pc, processor, component, cc, controller));
        }
    }
}

// ---- The controller's editor path, in process -----------------------------
//
// The editor port is not part of the VST3 ABI, so these tests use the same
// controller class through the crate's library target: a real COM object
// with a real `IComponentHandler` attached.

struct Handler {
    log: Arc<Mutex<Vec<String>>>,
    /// Calls straight back into the controller from inside the handler, as some hosts do.
    reenter: RefCell<Option<ComPtr<IEditController>>>,
}

impl Class for Handler {
    type Interfaces = (IComponentHandler,);
}

impl Handler {
    fn note(&self, line: String) {
        self.log.lock().unwrap().push(line);
        if let Some(c) = self.reenter.borrow().as_ref() {
            let (_w, s) = stream(&[]);
            // SAFETY: valid stream; a re-entrant call a host is allowed to make.
            assert_eq!(unsafe { c.getState(s.as_ptr()) }, kResultOk, "getState from inside the handler must not deadlock");
        }
    }
}

impl IComponentHandlerTrait for Handler {
    unsafe fn beginEdit(&self, id: ParamID) -> tresult {
        self.note(format!("begin {id}"));
        kResultOk
    }
    unsafe fn performEdit(&self, id: ParamID, valueNormalized: ParamValue) -> tresult {
        self.note(format!("perform {id} {valueNormalized:.6}"));
        kResultOk
    }
    unsafe fn endEdit(&self, id: ParamID) -> tresult {
        self.note(format!("end {id}"));
        kResultOk
    }
    unsafe fn restartComponent(&self, _flags: int32) -> tresult {
        kResultOk
    }
}

#[test]
fn editor_edits_reach_the_host_as_gestures_and_a_restore_supersedes_queued_ones() {
    let wrapper = ComWrapper::new(attractor_vst3::Controller::new());
    let shared = wrapper.shared().clone();
    let controller = wrapper.to_com_ptr::<IEditController>().unwrap();
    let log = Arc::new(Mutex::new(Vec::new()));
    let handler = ComWrapper::new(Handler { log: log.clone(), reenter: RefCell::new(Some(controller.clone())) });
    let handler_ptr = handler.to_com_ptr::<IComponentHandler>().unwrap();
    // SAFETY: valid handler pointer.
    assert_eq!(unsafe { controller.setComponentHandler(handler_ptr.as_ptr()) }, kResultOk);
    let port = attractor_vst3::editor_port(&shared);
    let take = || std::mem::take(&mut *log.lock().unwrap());

    // A gesture: nothing reaches the host from inside begin/set/end, everything at frame_done, each exactly once.
    assert!(port.begin(P::Rate));
    port.set(P::Rate, 2.5);
    port.end(P::Rate);
    assert!(take().is_empty(), "the port only queues: the host is never called while the editor is mid-frame");
    assert_eq!(port.param(P::Rate), 2.5, "the editor sees its own value at once");
    port.frame_done();
    let n = P::Rate.desc().to_normalized(2.5);
    assert_eq!(take(), vec!["begin 103".to_owned(), format!("perform 103 {n:.6}"), "end 103".to_owned()]);
    port.frame_done();
    assert!(take().is_empty(), "delivered once");
    // A discrete parameter travels as the normalized value of its whole number.
    assert!(port.begin(P::Model));
    port.set(P::Model, 1.7);
    port.end(P::Model);
    port.frame_done();
    assert_eq!(take(), vec!["begin 100".to_owned(), "perform 100 1.000000".to_owned(), "end 100".to_owned()]);
    assert_eq!(port.param(P::Model), 2.0);

    // An edit queued before a component state arrives must not override it.
    assert!(port.begin(P::Width));
    port.set(P::Width, 0.85);
    let (_w, s) = stream(&PluginState::new(ParamValues::default().with(P::Width, 0.1)).to_bytes());
    // SAFETY: valid stream for the call.
    assert_eq!(unsafe { controller.setComponentState(s.as_ptr()) }, kResultOk);
    assert_eq!(port.restore_generation(), 1);
    port.end(P::Width);
    port.frame_done();
    assert_eq!(take(), vec!["begin 106".to_owned(), "end 106".to_owned()], "the stale value is dropped, the gesture still closes");
    assert_eq!(port.param(P::Width), 0.1, "the restored value stands");
    // SAFETY: plain query.
    assert!((unsafe { controller.getParamNormalized(P::Width.id()) } - P::Width.desc().to_normalized(0.1)).abs() < 1e-12);

    // Host automation (setParamNormalized) is shown by the editor and never echoed.
    // SAFETY: plain call.
    assert_eq!(unsafe { controller.setParamNormalized(P::Projection.id(), 1.0) }, kResultOk);
    assert_eq!(port.param(P::Projection), 1.0);
    port.frame_done();
    assert!(take().is_empty());

    // A flood with no delivery: bounded, counted, gestures whole.
    let mut accepted = 0;
    for i in 0..20_000 {
        if port.begin(P::Dynamics) {
            accepted += 1;
            port.set(P::Dynamics, (i % 50) as f64 / 50.0);
            port.end(P::Dynamics);
        }
    }
    assert!(accepted > 500 && accepted < 20_000 && port.rejected_edits() > 0);
    port.frame_done();
    let lines = take();
    assert_eq!(lines.iter().filter(|l| l.starts_with("begin")).count(), accepted);
    assert_eq!(lines.iter().filter(|l| l.starts_with("end")).count(), accepted);
    let mut open = false;
    for line in lines.iter() {
        match line.split(' ').next().unwrap() {
            "begin" => {
                assert!(!open);
                open = true;
            }
            "perform" => assert!(open, "a value outside a gesture"),
            _ => {
                assert!(open);
                open = false;
            }
        }
    }
    assert!(!open);
    // Break the reference cycle of the test fixture before it is dropped.
    *handler.reenter.borrow_mut() = None;
    // SAFETY: plain lifecycle calls.
    unsafe {
        controller.setComponentHandler(std::ptr::null_mut());
        controller.terminate();
    }
}
