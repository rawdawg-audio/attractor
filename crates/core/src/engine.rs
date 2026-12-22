//! The instrument: parameters, smoothing, the voice bank, the 2x decimator,
//! output staging, telemetry and the call timeline.
//!
//! Everything is allocated in [`Engine::new`]. [`Engine::process`],
//! [`Engine::handle`] and [`Engine::reset`] never allocate, free, lock,
//! block, log or panic.
//!
//! The engine is a per-frame machine. For host frame `n` the events at
//! offset `n` are applied, then internal samples `2n` and `2n + 1` are
//! computed; the frame's output is the decimator's result at internal sample
//! `2n`. The output therefore depends on the event timeline and never on
//! how a host cuts that timeline into blocks, and it is 16 frames late,
//! always.

use crate::dynamics::{Mode, Model};
use crate::envelope::{smooth_coefficient, smooth_step, stage_samples};
use crate::midi::{EventBuffer, EventKind, BEND_RANGE, CHANNELS};
use crate::oscillator::{dc_coefficient, key_hz, semitone_ratio};
use crate::params::{flush_tiny, ParamId as P, ParamValues, PARAM_COUNT};
use crate::projection::StereoReadout;
use crate::resample::{Decimator, DRAIN_FRAMES};
use crate::seed::{warm_index, WarmError, WarmTables};
use crate::voice::{BankStats, Controls, NoteEnd, NoteStart, VoiceBank, FAULT_FADE_MS};
use std::fmt;

/// Lowest accepted sample rate in hertz.
pub const MIN_SAMPLE_RATE: f64 = 32_000.0;
/// Highest accepted sample rate in hertz.
pub const MAX_SAMPLE_RATE: f64 = 192_000.0;
/// Internal samples per host frame. Fixed: there are no quality modes.
pub const OVERSAMPLING: usize = 2;
/// Time constant of pitch-bend smoothing in milliseconds (in semitones).
pub const BEND_SMOOTH_MS: f64 = 5.0;
/// Below this magnitude the output stage is exactly linear.
pub const CEILING_KNEE: f32 = 0.85;
/// The output never exceeds this magnitude.
pub const CEILING: f32 = 0.99;
/// Longest release in milliseconds (the range of the Release parameter).
pub const MAX_RELEASE_MS: f64 = 20_000.0;
/// Host frames between two trajectory records.
pub const TRAJECTORY_INTERVAL: u32 = 16;
/// Trajectory records one call can stage (calls of up to 8192 frames lose none).
pub const TRAJECTORY_STAGE: usize = 512;
/// Output frames one call stages for the scope (the first ones of the call).
pub const SCOPE_STAGE: usize = 2048;

/// What the host promised at activation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PrepareSpec {
    pub sample_rate: f64,
    /// Largest block the host said it will ask for, in frames. The engine
    /// keeps no per-block scratch, so this is not a limit: a longer call is
    /// processed like any other.
    pub max_block: usize,
}

/// Why an engine could not be prepared.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PrepareError {
    /// Not a finite rate inside 32 kHz … 192 kHz.
    SampleRate(f64),
    /// A maximum block size of zero.
    BlockSize(usize),
    /// The warm-state tables could not be generated or verified.
    Warm(WarmError),
}

impl fmt::Display for PrepareError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PrepareError::SampleRate(r) => write!(f, "unsupported sample rate {r} Hz (supported: {MIN_SAMPLE_RATE} to {MAX_SAMPLE_RATE})"),
            PrepareError::BlockSize(n) => write!(f, "unsupported maximum block size {n} (it must be at least 1)"),
            PrepareError::Warm(e) => write!(f, "cannot prepare the dynamics: {e}"),
        }
    }
}

impl std::error::Error for PrepareError {}

impl PrepareSpec {
    /// Checks the spec without preparing anything.
    pub fn validate(&self) -> Result<(), PrepareError> {
        if !(self.sample_rate.is_finite() && (MIN_SAMPLE_RATE..=MAX_SAMPLE_RATE).contains(&self.sample_rate)) {
            return Err(PrepareError::SampleRate(self.sample_rate));
        }
        if self.max_block == 0 {
            return Err(PrepareError::BlockSize(self.max_block));
        }
        Ok(())
    }
}

/// How long sound can continue with no further input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tail {
    /// A key or pedal holds a note: it does not end by itself.
    Infinite,
    /// Nothing is held. A conservative bound in host frames.
    Frames(u64),
}

/// The finite tail at `sample_rate`: the longest release (20 s, with 10 ms
/// of allowance for the residual fades) plus the 33 frames the decimator
/// needs to drain: `ceil(20.01 · f_s) + 33`.
pub fn release_tail_frames(sample_rate: f64) -> u64 {
    // 20.01 s written as 2001/100 so that integer rates give exact products.
    ((MAX_RELEASE_MS + 10.0) / 10.0 * sample_rate / 100.0).ceil() as u64 + DRAIN_FRAMES as u64
}

/// What one [`Engine::process`] call did.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct ProcessStatus {
    /// Every output sample of the call is exactly zero.
    pub silent: bool,
    /// The call's events were refused as a whole (over budget, out of
    /// order, or an offset outside the block): nothing of them was applied,
    /// every note was dropped and the output is silence.
    pub rejected: bool,
    /// Nothing sounds, the decimator has drained and no control is gliding:
    /// with no new input the output stays exactly zero and nothing changes.
    pub idle: bool,
}

/// One record of the traced voice's raw state, taken every
/// [`TRAJECTORY_INTERVAL`] host frames while a voice sounds.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct TrajectoryPoint {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    /// Low 32 bits of the voice's note-on serial: a change means another note.
    pub serial: u32,
    /// [`Model::index`] of the voice.
    pub model: u8,
    /// The voice's flow was limited by the step budget on that tick.
    pub capped: bool,
    /// Set by the transport ([`crate::rt::Telemetry`]) on the first record
    /// delivered after records were lost: it does not continue the one
    /// before it. The engine always stages `false`.
    pub after_gap: bool,
}

/// Real measurements of the audio thread since the last [`Engine::take_meter`].
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Meter {
    /// Peak magnitude of the actual output, per channel.
    pub peak_l: f32,
    pub peak_r: f32,
    /// Peak magnitude before the soft ceiling, both channels.
    pub pre_peak: f32,
    /// Output frames whose level was above the ceiling's knee (0.85), so the
    /// protection was shaping them. Cumulative.
    pub protection: u32,
    /// Voices sounding now.
    pub voices: u32,
    /// Residual fades in progress now.
    pub residuals: u32,
    /// Voices whose flow is limited by the step budget now.
    pub capped_voices: u32,
    /// The traced (most recent) voice: 1 + its model index, 0 if none sounds.
    pub traced_model: u32,
    /// 1 + its mode index, 0 if none.
    pub traced_mode: u32,
    /// Its coefficient (ρ, c or b) now.
    pub coefficient: f32,
    /// Its key frequency including bend, in hertz.
    pub hz: f32,
    /// Its flow speed now, in model-time units per second (after the cap).
    pub speed: f32,
    /// Sample rate the engine is running at, in hertz.
    pub sample_rate: f32,
    /// Voices ended by a solver fault. Stays 0 with admitted settings.
    pub solver_faults: u32,
    /// Non-finite output frames replaced by silence. Stays 0.
    pub output_faults: u32,
    /// Voices cut to make room.
    pub steals: u32,
    /// Residual fades cut short.
    pub residual_evictions: u32,
    /// Note-ons that found the note ledger full.
    pub ledger_overflows: u32,
    /// Calls whose events were refused as a whole.
    pub rejected_calls: u32,
    /// Malformed events dropped.
    pub malformed_events: u32,
    /// Ended notes nobody collected.
    pub note_ends_dropped: u32,
    /// Performance events (notes, pedals, bends) that arrived in a call of
    /// zero frames and were ignored: a flush applies automation only.
    pub flush_ignored: u32,
}

/// The output stage: exactly linear up to 0.85, then
/// `sign(a)·(0.85 + 0.14·(1 − exp(−(|a| − 0.85)/0.14)))`, which approaches
/// 0.99 and never passes it. Odd, monotonic, continuous in value and slope.
#[inline]
pub fn soft_ceiling(x: f32) -> f32 {
    let a = x.abs();
    if a <= CEILING_KNEE {
        x
    } else {
        let room = CEILING - CEILING_KNEE;
        let y = CEILING_KNEE + room * (1.0 - (-(a - CEILING_KNEE) / room).exp());
        y.min(CEILING).copysign(x)
    }
}

fn db_to_gain(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}

/// One-pole coefficients of the smoothed controls at the internal rate.
#[derive(Clone, Copy, Debug)]
struct Coefficients {
    dynamics: f64,
    rate: f64,
    projection: f64,
    influence: f64,
    width: f64,
    sustain: f64,
    velocity: f64,
    gain: f64,
    bend: f64,
}

/// The instrument.
pub struct Engine {
    spec: PrepareSpec,
    internal_rate: f64,
    /// The base patch: what the host and the editor set (plain units).
    values: ParamValues,
    // Smoothed controls.
    dynamics: f64,
    rate: f64,
    projection: f64,
    influence: f64,
    width: f64,
    sustain: f64,
    velocity: f64,
    gain: f64,
    gain_target: f64,
    k: Coefficients,
    dc_r: f64,
    warm: Box<WarmTables>,
    bank: VoiceBank,
    fir: Decimator,
    bend_target: [f64; CHANNELS],
    bend: [f64; CHANNELS],
    bend_ratio: [f64; CHANNELS],
    /// Bit per channel whose bend is still gliding.
    bend_moving: u16,
    // Telemetry.
    peak_l: f32,
    peak_r: f32,
    pre_peak: f32,
    protection: u32,
    output_faults: u32,
    rejected_calls: u32,
    malformed: u32,
    flush_ignored: u32,
    /// Host frames since the last trajectory record.
    trajectory_clock: u32,
    trajectory: Box<[TrajectoryPoint; TRAJECTORY_STAGE]>,
    trajectory_len: usize,
    trajectory_lost: u32,
    scope: Box<[[f32; 2]; SCOPE_STAGE]>,
    scope_len: usize,
    block_silent: bool,
}

impl Engine {
    /// Prepares an engine for `spec` with the patch `values`. Allocates and
    /// generates the warm-state tables: not for the audio thread.
    pub fn new(spec: PrepareSpec, values: &ParamValues) -> Result<Engine, PrepareError> {
        spec.validate()?;
        let fi = spec.sample_rate * OVERSAMPLING as f64;
        let warm = Box::new(WarmTables::generate().map_err(PrepareError::Warm)?);
        let mut clean = ParamValues::default();
        for id in P::ALL {
            clean.set(id, values.get(id));
        }
        let k = |id: P| smooth_coefficient(id.desc().smooth_ms, fi);
        let mut e = Engine {
            spec,
            internal_rate: fi,
            values: clean,
            dynamics: 0.0,
            rate: 0.0,
            projection: 0.0,
            influence: 0.0,
            width: 0.0,
            sustain: 0.0,
            velocity: 0.0,
            gain: 0.0,
            gain_target: db_to_gain(clean.get(P::OutputDb)),
            k: Coefficients {
                dynamics: k(P::Dynamics),
                rate: k(P::Rate),
                projection: k(P::Projection),
                influence: k(P::Influence),
                width: k(P::Width),
                sustain: k(P::Sustain),
                velocity: k(P::Velocity),
                gain: k(P::OutputDb),
                bend: smooth_coefficient(BEND_SMOOTH_MS, fi),
            },
            dc_r: dc_coefficient(fi),
            warm,
            bank: VoiceBank::new(stage_samples(FAULT_FADE_MS, fi)),
            fir: Decimator::new(),
            bend_target: [0.0; CHANNELS],
            bend: [0.0; CHANNELS],
            bend_ratio: [1.0; CHANNELS],
            bend_moving: 0,
            peak_l: 0.0,
            peak_r: 0.0,
            pre_peak: 0.0,
            protection: 0,
            output_faults: 0,
            rejected_calls: 0,
            malformed: 0,
            flush_ignored: 0,
            trajectory_clock: 0,
            trajectory: Box::new([TrajectoryPoint::default(); TRAJECTORY_STAGE]),
            trajectory_len: 0,
            trajectory_lost: 0,
            scope: Box::new([[0.0; 2]; SCOPE_STAGE]),
            scope_len: 0,
            block_silent: true,
        };
        e.snap_controls();
        Ok(e)
    }

    pub fn spec(&self) -> PrepareSpec {
        self.spec
    }

    pub fn sample_rate(&self) -> f64 {
        self.spec.sample_rate
    }

    /// The rate the voices run at: twice the host rate.
    pub fn internal_rate(&self) -> f64 {
        self.internal_rate
    }

    /// The base patch as the engine holds it.
    pub fn values(&self) -> &ParamValues {
        &self.values
    }

    /// The voices and note ownership, for inspection.
    pub fn bank(&self) -> &VoiceBank {
        &self.bank
    }

    /// Test hook into note ownership (e.g. to inject a solver fault).
    #[doc(hidden)]
    pub fn bank_mut(&mut self) -> &mut VoiceBank {
        &mut self.bank
    }

    /// The warm-state tables this engine starts notes from.
    pub fn warm(&self) -> &WarmTables {
        &self.warm
    }

    /// Every smoothed control jumps to its target.
    fn snap_controls(&mut self) {
        let v = &self.values;
        self.dynamics = v.get(P::Dynamics);
        self.rate = v.get(P::Rate);
        self.projection = v.get(P::Projection);
        self.influence = v.get(P::Influence);
        self.width = v.get(P::Width);
        self.sustain = v.get(P::Sustain);
        self.velocity = v.get(P::Velocity);
        self.gain = self.gain_target;
        if self.bend_moving != 0 {
            for c in 0..CHANNELS {
                self.bend[c] = self.bend_target[c];
                self.bend_ratio[c] = semitone_ratio(self.bend[c]);
            }
            self.bend_moving = 0;
        }
    }

    /// Sets the base value of a parameter (plain units). Non-finite values
    /// are ignored; finite values are clamped into the range (and rounded
    /// if the parameter is stepped). Takes effect according to the
    /// parameter's [`crate::params::Scope`].
    #[inline]
    pub fn set_param(&mut self, id: P, plain: f64) {
        let Some(v) = id.desc().sanitize_plain(plain) else { return };
        self.values.0[id.index()] = v;
        if id == P::OutputDb {
            self.gain_target = db_to_gain(v);
        }
    }

    fn release_samples(&self) -> u32 {
        stage_samples(self.values.get(P::Release), self.internal_rate)
    }

    /// Applies one event at the current frame.
    #[inline]
    pub fn handle(&mut self, kind: &EventKind) {
        if !kind.is_well_formed() {
            // Dropped and counted, whatever built it (ADR 0005).
            self.malformed = self.malformed.saturating_add(1);
            return;
        }
        match *kind {
            EventKind::Param { id, plain } => self.set_param(id, plain),
            EventKind::NoteOn { origin, channel, key, note_id, velocity } => {
                let (model, mode, seed) = (self.values.model(), self.values.mode(), self.values.seed());
                let start = NoteStart {
                    model,
                    mode,
                    state: self.warm.state(model, warm_index(seed, channel, key, self.bank.next_serial())),
                    base_hz: key_hz(key as f64),
                    velocity: flush_tiny(velocity.clamp(0.0, 1.0) as f64),
                    attack_samples: stage_samples(self.values.get(P::Attack), self.internal_rate),
                };
                self.bank.note_on(origin, channel, key, note_id, &start);
            }
            EventKind::NoteOff { origin, addr } => {
                let n = self.release_samples();
                self.bank.note_off(origin, &addr, n, self.sustain);
            }
            EventKind::NoteChoke { addr } => self.bank.choke(&addr),
            EventKind::PitchBend { channel, value } => {
                let c = channel as usize & (CHANNELS - 1);
                self.bend_target[c] = flush_tiny(value.clamp(-1.0, 1.0) as f64) * BEND_RANGE;
                self.bend_moving |= 1 << c;
            }
            EventKind::Sustain { channel, down } => {
                let n = self.release_samples();
                self.bank.set_sustain(channel, down, n, self.sustain);
            }
            EventKind::AllNotesOff { channel } => {
                let n = self.release_samples();
                self.bank.all_notes_off(channel, n, self.sustain);
            }
            EventKind::AllSoundOff { channel } => self.bank.all_sound_off(channel),
            EventKind::ResetControllers { channel } => {
                let c = channel as usize & (CHANNELS - 1);
                self.bend_target[c] = 0.0;
                self.bend_moving |= 1 << c;
                let n = self.release_samples();
                self.bank.set_sustain(channel, false, n, self.sustain);
            }
        }
    }

    /// One internal sample of the mix, after the output gain.
    #[inline(always)]
    fn tick(&mut self) -> (f64, f64) {
        // Controls move first, whether or not anything sounds (a change
        // starts its glide at the sample it arrives at, TDD §5); the sample
        // is rendered with the new values.
        let v = &self.values;
        self.dynamics = smooth_step(self.dynamics, v.get(P::Dynamics), self.k.dynamics);
        self.rate = smooth_step(self.rate, v.get(P::Rate), self.k.rate);
        self.projection = smooth_step(self.projection, v.get(P::Projection), self.k.projection);
        self.influence = smooth_step(self.influence, v.get(P::Influence), self.k.influence);
        self.width = smooth_step(self.width, v.get(P::Width), self.k.width);
        self.sustain = smooth_step(self.sustain, v.get(P::Sustain), self.k.sustain);
        self.velocity = smooth_step(self.velocity, v.get(P::Velocity), self.k.velocity);
        self.gain = smooth_step(self.gain, self.gain_target, self.k.gain);
        if self.bend_moving != 0 {
            for c in 0..CHANNELS {
                if self.bend_moving & (1 << c) != 0 {
                    self.bend[c] = smooth_step(self.bend[c], self.bend_target[c], self.k.bend);
                    self.bend_ratio[c] = semitone_ratio(self.bend[c]);
                    if self.bend[c] == self.bend_target[c] {
                        self.bend_moving &= !(1 << c);
                    }
                }
            }
        }
        if !self.bank.is_sounding() {
            // Exact silence when nothing plays.
            return (0.0, 0.0);
        }
        let controls = Controls {
            dynamics: self.dynamics,
            rate: self.rate,
            readout: StereoReadout::new(self.projection, self.width),
            influence: self.influence,
            sustain: self.sustain,
            velocity: self.velocity,
            decay_samples: stage_samples(v.get(P::Decay), self.internal_rate),
            inv_internal: 1.0 / self.internal_rate,
            inv_host: 1.0 / self.spec.sample_rate,
            dc_r: self.dc_r,
        };
        let (l, r) = self.bank.tick(&controls, &self.bend_ratio);
        (l * self.gain, r * self.gain)
    }

    /// One host frame: two internal samples in, one output frame out.
    #[inline(always)]
    fn frame(&mut self) -> (f32, f32) {
        let (l, r) = self.tick();
        self.fir.push(l, r);
        let (yl, yr) = self.fir.output();
        let (l, r) = self.tick();
        self.fir.push(l, r);
        self.trajectory_clock += 1;
        if self.trajectory_clock >= TRAJECTORY_INTERVAL {
            self.trajectory_clock = 0;
            self.record_trajectory();
        }
        let (pl, pr) = (yl as f32, yr as f32);
        if !(pl.is_finite() && pr.is_finite()) {
            // Never expected: every voice contribution is checked before it
            // is summed. Silence, everything ended, and a count.
            self.output_faults = self.output_faults.saturating_add(1);
            self.bank.panic();
            self.fir.reset();
            return (0.0, 0.0);
        }
        let pre = pl.abs().max(pr.abs());
        self.pre_peak = self.pre_peak.max(pre);
        if pre > CEILING_KNEE {
            self.protection = self.protection.saturating_add(1);
        }
        let (ol, or) = (soft_ceiling(pl), soft_ceiling(pr));
        self.peak_l = self.peak_l.max(ol.abs());
        self.peak_r = self.peak_r.max(or.abs());
        if ol != 0.0 || or != 0.0 {
            self.block_silent = false;
        }
        (ol, or)
    }

    fn record_trajectory(&mut self) {
        let Some(slot) = self.bank.newest_voice() else { return };
        if self.trajectory_len >= TRAJECTORY_STAGE {
            self.trajectory_lost = self.trajectory_lost.saturating_add(1);
            return;
        }
        let v = &self.bank.voices[slot];
        let s = v.state();
        self.trajectory[self.trajectory_len] = TrajectoryPoint {
            x: s[0] as f32,
            y: s[1] as f32,
            z: s[2] as f32,
            serial: v.serial as u32,
            model: v.model.index() as u8,
            capped: v.capped(),
            after_gap: false,
        };
        self.trajectory_len += 1;
    }

    #[inline]
    fn render(&mut self, left: &mut [f32], right: &mut [f32], base: usize) {
        for (i, (l, r)) in left.iter_mut().zip(right.iter_mut()).enumerate() {
            self.bank.now = (base + i) as u32;
            let (a, b) = self.frame();
            *l = a;
            *r = b;
            let at = base + i;
            if at < SCOPE_STAGE {
                self.scope[at] = [a, b];
                self.scope_len = at + 1;
            }
        }
    }

    /// Processes one call: `left.len()` frames (the shorter of the two
    /// slices). Every event is applied before the frame at its offset, in
    /// buffer order for equal offsets. The output replaces what the buffers
    /// held.
    ///
    /// **Admission.** The events are checked as a whole before anything is
    /// applied: the buffer must not have overflowed, offsets must not
    /// decrease, and no offset may be beyond the block length. (An offset
    /// equal to the block length is the first frame of the next call and is
    /// applied after this call's last frame.) A call that
    /// fails is *rejected* (TDD §6.2): none of its events is applied, every
    /// note, pedal and bend is dropped, the decimator is cleared, the output
    /// is exact silence and [`Meter::rejected_calls`] counts it. The next
    /// valid call plays normally.
    ///
    /// **Zero frames.** A call with no frames is a parameter flush: its
    /// automation is applied in order, performance events in it are ignored
    /// and counted in [`Meter::flush_ignored`], and no time passes.
    pub fn process(&mut self, events: &EventBuffer, left: &mut [f32], right: &mut [f32]) -> ProcessStatus {
        let frames = left.len().min(right.len());
        let (left, right) = (&mut left[..frames], &mut right[..frames]);
        self.block_silent = true;
        self.bank.now = 0;
        self.bank.rebase_note_ends();
        self.trajectory_len = 0;
        self.scope_len = 0;
        self.malformed = self.malformed.saturating_add(events.malformed());
        let list = events.events();
        if frames == 0 {
            if events.overflowed() {
                self.reject();
                return ProcessStatus { silent: true, rejected: true, idle: self.is_idle() };
            }
            for e in list {
                match e.kind {
                    EventKind::Param { id, plain } => self.set_param(id, plain),
                    // Not applied (no note changes in a flush), but not hidden either.
                    _ => self.flush_ignored = self.flush_ignored.saturating_add(1),
                }
            }
            return ProcessStatus { silent: true, rejected: false, idle: self.is_idle() };
        }
        let ordered = list.windows(2).all(|w| w[0].offset <= w[1].offset);
        // An offset equal to the block length is admitted: the event applies after the last
        // frame, which is exactly where it would be as offset 0 of the next call.
        let in_block = list.last().is_none_or(|e| (e.offset as usize) <= frames);
        if events.overflowed() || !ordered || !in_block {
            self.reject();
            left.fill(0.0);
            right.fill(0.0);
            return ProcessStatus { silent: true, rejected: true, idle: self.is_idle() };
        }
        let mut cursor = 0usize;
        for e in list {
            let at = e.offset as usize;
            if at > cursor {
                self.render(&mut left[cursor..at], &mut right[cursor..at], cursor);
                cursor = at;
            }
            // Ended notes are stamped inside the block even for an event at its very end.
            self.bank.now = at.min(frames - 1) as u32;
            self.handle(&e.kind);
        }
        if cursor < frames {
            self.render(&mut left[cursor..], &mut right[cursor..], cursor);
        }
        ProcessStatus { silent: self.block_silent, rejected: false, idle: self.is_idle() }
    }

    /// The editor's panic button: every voice and residual ends at once
    /// (and is reported as ended), pedals are lifted, bends return to
    /// centre and note ownership is forgotten. The patch and the smoothers
    /// are untouched; the decimator's history drains normally.
    pub fn panic(&mut self) {
        self.bank.panic();
        for c in 0..CHANNELS {
            if self.bend_target[c] != 0.0 || self.bend[c] != 0.0 {
                self.bend_target[c] = 0.0;
                self.bend_moving |= 1 << c;
            }
        }
    }

    /// Lets go of every note: all keys up and all pedals lifted, on every
    /// channel and for both dialects. Voices fade with the Release time;
    /// nothing is cut, and the note-on serial is kept.
    pub fn release_all(&mut self) {
        let n = self.release_samples();
        self.bank.release_all(n, self.sustain);
    }

    /// Fails closed on a refused call.
    fn reject(&mut self) {
        self.rejected_calls = self.rejected_calls.saturating_add(1);
        self.bank.panic();
        self.clear_bends();
        self.fir.reset();
    }

    fn clear_bends(&mut self) {
        self.bend_target = [0.0; CHANNELS];
        self.bend = [0.0; CHANNELS];
        self.bend_ratio = [1.0; CHANNELS];
        self.bend_moving = 0;
    }

    /// `true` if every sample of the last [`process`](Self::process) call was exactly zero.
    pub fn last_block_silent(&self) -> bool {
        self.block_silent
    }

    /// `true` when nothing sounds, the decimator has drained and every
    /// smoothed control has reached its target: until an event arrives the
    /// output is exactly zero and no state changes, so a host may stop
    /// calling `process` without changing what the next note sounds like.
    pub fn is_idle(&self) -> bool {
        !self.bank.is_sounding() && self.fir.is_drained() && self.controls_settled()
    }

    /// `true` when no smoothed control is still gliding.
    pub fn controls_settled(&self) -> bool {
        let v = &self.values;
        self.bend_moving == 0
            && self.dynamics == v.get(P::Dynamics)
            && self.rate == v.get(P::Rate)
            && self.projection == v.get(P::Projection)
            && self.influence == v.get(P::Influence)
            && self.width == v.get(P::Width)
            && self.sustain == v.get(P::Sustain)
            && self.velocity == v.get(P::Velocity)
            && self.gain == self.gain_target
    }

    /// Host reset: voices, residuals, controllers, the note ledger, the
    /// note-on serial, the decimator's history and pending note ends are
    /// cleared at once and every smoothed control jumps to its target. The
    /// patch is kept. No fade: a reset is a discontinuity by definition.
    pub fn reset(&mut self) {
        self.bank.reset();
        self.clear_bends();
        self.fir.reset();
        self.snap_controls();
        self.trajectory_clock = 0;
        self.trajectory_len = 0;
        self.scope_len = 0;
        self.block_silent = true;
    }

    /// Replaces the whole patch (state restore) at a call boundary. Sounding
    /// notes keep playing with the model and mode they started with; the
    /// continuous controls glide to the restored values through their
    /// smoothers; nothing resets a phase or a trajectory.
    pub fn restore(&mut self, values: &ParamValues) {
        for id in P::ALL {
            self.set_param(id, values.get(id));
        }
    }

    /// See [`Tail`].
    pub fn tail(&self) -> Tail {
        if self.bank.any_held() {
            Tail::Infinite
        } else {
            Tail::Frames(release_tail_frames(self.spec.sample_rate))
        }
    }

    /// Hands ended notes to `sink`; see [`VoiceBank::drain_note_ends`].
    #[inline]
    pub fn drain_note_ends(&mut self, sink: impl FnMut(&NoteEnd) -> bool) {
        self.bank.drain_note_ends(sink);
    }

    /// Voices sounding now.
    pub fn active_voices(&self) -> usize {
        self.bank.active_voices()
    }

    /// Trajectory records of the last call, oldest first.
    pub fn trajectory(&self) -> &[TrajectoryPoint] {
        &self.trajectory[..self.trajectory_len]
    }

    /// Trajectory records that did not fit the staging area, cumulative.
    pub fn trajectory_lost(&self) -> u32 {
        self.trajectory_lost
    }

    /// The first [`SCOPE_STAGE`] output frames of the last call, exactly as
    /// they were written to the host's buffers.
    pub fn scope(&self) -> &[[f32; 2]] {
        &self.scope[..self.scope_len]
    }

    /// Reads the meter and starts a new peak window. O(1) apart from one
    /// pass over the eight voices.
    pub fn take_meter(&mut self) -> Meter {
        let BankStats { steals, solver_faults, ledger_overflows, residual_evictions, note_ends_dropped } = self.bank.stats;
        let mut m = Meter {
            peak_l: self.peak_l,
            peak_r: self.peak_r,
            pre_peak: self.pre_peak,
            protection: self.protection,
            voices: self.bank.active_voices() as u32,
            residuals: self.bank.active_residuals() as u32,
            capped_voices: self.bank.voices.iter().filter(|v| !v.is_idle() && v.capped()).count() as u32,
            sample_rate: self.spec.sample_rate as f32,
            solver_faults,
            output_faults: self.output_faults,
            steals,
            residual_evictions,
            ledger_overflows,
            rejected_calls: self.rejected_calls,
            malformed_events: self.malformed,
            note_ends_dropped,
            flush_ignored: self.flush_ignored,
            ..Meter::default()
        };
        if let Some(slot) = self.bank.newest_voice() {
            let v = &self.bank.voices[slot];
            m.traced_model = 1 + v.model.index() as u32;
            m.traced_mode = 1 + v.mode.index() as u32;
            m.coefficient = v.model.coefficient(self.dynamics) as f32;
            m.hz = (key_hz(v.key as f64) * self.bend_ratio[v.channel as usize & (CHANNELS - 1)]) as f32;
            m.speed = (v.advanced() * self.internal_rate) as f32;
        }
        self.peak_l = 0.0;
        self.peak_r = 0.0;
        self.pre_peak = 0.0;
        m
    }
}

impl Meter {
    /// The traced voice's model, if a voice sounds.
    pub fn model(&self) -> Option<Model> {
        Model::ALL.get((self.traced_model as usize).wrapping_sub(1)).copied()
    }

    /// The traced voice's mode, if a voice sounds.
    pub fn mode(&self) -> Option<Mode> {
        Mode::ALL.get((self.traced_mode as usize).wrapping_sub(1)).copied()
    }
}

/// Number of patch parameters, re-exported for adapters that size arrays.
pub const PARAMS: usize = PARAM_COUNT;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ceiling_is_linear_then_bounded_odd_monotonic_and_smooth() {
        for k in 0..=850 {
            let x = k as f32 / 1000.0;
            assert_eq!(soft_ceiling(x), x);
            assert_eq!(soft_ceiling(-x), -x);
        }
        let mut last = soft_ceiling(0.85);
        let mut last_slope = 1.0f32;
        for k in 1..=40_000 {
            let x = 0.85 + k as f32 * 0.0005;
            let y = soft_ceiling(x);
            assert!(y >= last, "monotonic at {x}");
            assert!(y <= CEILING, "bounded at {x}: {y}");
            assert_eq!(soft_ceiling(-x), -y, "odd");
            let slope = (y - last) / 0.0005;
            assert!(slope <= last_slope + 2e-3, "slope never grows: {slope} after {last_slope} at {x}");
            last = y;
            last_slope = slope.max(0.0);
        }
        // The documented formula.
        let want = 0.85 + 0.14 * (1.0 - (-(1.0f32 - 0.85) / 0.14).exp());
        assert!((soft_ceiling(1.0) - want).abs() < 1e-6);
        // Slope is continuous through the knee: just above it the curve still tracks the line.
        assert!((soft_ceiling(0.851) - 0.851).abs() < 1e-5);
        assert_eq!(soft_ceiling(1.0e9), CEILING);
        assert_eq!(soft_ceiling(f32::INFINITY), CEILING);
        assert_eq!(soft_ceiling(f32::NEG_INFINITY), -CEILING);
    }

    #[test]
    fn prepare_accepts_the_documented_rates_only() {
        let v = ParamValues::default();
        for rate in [32_000.0, 44_100.0, 48_000.0, 88_200.0, 96_000.0, 176_400.0, 192_000.0, 50_000.0] {
            for block in [1, 64, 8192, 1 << 20] {
                let e = Engine::new(PrepareSpec { sample_rate: rate, max_block: block }, &v).unwrap();
                assert_eq!(e.internal_rate(), 2.0 * rate);
            }
        }
        for rate in [0.0, 8_000.0, 31_999.9, 192_000.1, 384_000.0, -48_000.0, f64::NAN, f64::INFINITY] {
            assert!(matches!(Engine::new(PrepareSpec { sample_rate: rate, max_block: 64 }, &v), Err(PrepareError::SampleRate(_))));
        }
        assert_eq!(Engine::new(PrepareSpec { sample_rate: 48_000.0, max_block: 0 }, &v).err(), Some(PrepareError::BlockSize(0)));
        assert!(PrepareError::SampleRate(1.0).to_string().contains("sample rate"));
        assert!(PrepareError::Warm(WarmError::Fault(Model::Lorenz)).to_string().contains("Lorenz"));
    }

    #[test]
    fn tail_constants() {
        assert_eq!(release_tail_frames(48_000.0), 960_480 + 33);
        assert_eq!(release_tail_frames(44_100.0), 882_441 + 33);
        let e = Engine::new(PrepareSpec { sample_rate: 48_000.0, max_block: 64 }, &ParamValues::default()).unwrap();
        assert_eq!(e.tail(), Tail::Frames(960_513));
        assert!(e.is_idle());
    }
}
