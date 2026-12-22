//! Voices and note ownership (TDD §6.1, ADR 0005).
//!
//! [`VoiceBank`] owns the eight voices, the sixteen residual fade slots, the
//! bounded ledger of logical note-ons, the per-channel sustain pedals and
//! the queue of ended notes. It is the single implementation of "which note
//! does this event mean":
//!
//! * A **note-on** always starts a new voice: the lowest free slot, else the
//!   releasing voice with the lowest envelope (ties: lowest slot), else the
//!   oldest voice. A stolen voice hands its last stereo contribution to a
//!   **residual**: a 32-internal-sample linear fade that keeps the stolen
//!   note's own address and reports its end when the fade is done.
//! * A **note-off** that names channel and key ends one logical note of the
//!   same dialect: the oldest still-held note-on that matches (FIFO), by
//!   note ID when one is given. If that note's voice was stolen or faulted
//!   in the meantime the off consumes the ledger entry (a tombstone) and
//!   touches nothing else, so a late off can never release a newer note.
//!   An off with a wildcard channel or key applies to every held note of
//!   its dialect that it matches. A wildcard off is a release, not a panic.
//! * The **sustain pedal** of a channel defers key-ups of that channel only.
//! * A **choke** silences every matching voice and residual at once, pedal
//!   or not, whatever dialect started them.
//! * A **solver fault** ends the voice with a 5 ms fade of its last good
//!   contribution (a residual, no further integration). Its ledger entry
//!   stays as a tombstone until its key-up.

use crate::dynamics::{thomas, Mode, Model, State};
use crate::envelope::{Adsr, Stage};
use crate::integrator::{self, Fault, StepPlan};
use crate::midi::{NoteAddr, Origin, CHANNELS, MAX_EVENTS};
use crate::oscillator::{wrap_phase, Carrier, DcBlocker};
use crate::projection::{coordinates, StereoReadout};

/// Polyphony.
pub const MAX_VOICES: usize = 8;
/// Residual fade slots.
pub const RESIDUALS: usize = 16;
/// Length of the fade of a stolen voice, in internal samples.
pub const STEAL_FADE: u32 = 32;
/// Length of the fade of a faulted voice, in milliseconds.
pub const FAULT_FADE_MS: f64 = 5.0;
/// Logical note-ons the ledger can hold (keys down, or held by a pedal,
/// including the tombstones of stolen and faulted notes).
pub const LEDGER_CAPACITY: usize = 4096;
/// Ended notes kept for the adapter between two drains.
pub const NOTE_END_CAPACITY: usize = MAX_EVENTS + MAX_VOICES + RESIDUALS;
/// Fixed gain of every voice before the output gain: eight voices at full
/// level sum to 2 (6 dB over one). It does not change with the voice count.
pub const VOICE_GAIN: f64 = 0.25;

const NO_VOICE: u8 = u8::MAX;

/// A note the plugin has finished playing (release ended, fade of a stolen
/// or faulted voice ended, or choked).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NoteEnd {
    /// Host-frame offset inside the call in which it ended.
    pub offset: u32,
    pub origin: Origin,
    pub channel: u8,
    pub key: u8,
    /// `-1` when the note-on carried no ID.
    pub note_id: i32,
}

/// What a new note reads from the patch and the engine at note-on.
#[derive(Clone, Copy, Debug)]
pub struct NoteStart {
    pub model: Model,
    pub mode: Mode,
    /// The warm state the system starts on.
    pub state: State,
    /// Frequency of the key at bend 0, in hertz.
    pub base_hz: f64,
    /// Key velocity, `0..=1`.
    pub velocity: f64,
    /// Attack length in internal samples.
    pub attack_samples: u32,
}

/// The smoothed controls of one internal tick, the same for every voice.
#[derive(Clone, Copy, Debug)]
pub struct Controls {
    /// Dynamics `u`.
    pub dynamics: f64,
    pub rate: f64,
    pub readout: StereoReadout,
    pub influence: f64,
    pub sustain: f64,
    /// Velocity sensitivity.
    pub velocity: f64,
    /// Decay length in internal samples (read at decay entry).
    pub decay_samples: u32,
    /// `1 / f_i`.
    pub inv_internal: f64,
    /// `1 / f_s`.
    pub inv_host: f64,
    /// DC blocker coefficient.
    pub dc_r: f64,
}

/// One voice: a system, a carrier phase, an envelope, two DC blockers.
#[derive(Clone, Debug)]
pub struct Voice {
    pub env: Adsr,
    pub origin: Origin,
    pub channel: u8,
    pub key: u8,
    pub note_id: i32,
    /// Note-on serial (larger is newer).
    pub serial: u64,
    pub model: Model,
    pub mode: Mode,
    state: State,
    /// Carrier phase in cycles, `0..1` (Tuned).
    phase: f64,
    base_hz: f64,
    velocity: f64,
    dc: [DcBlocker; 2],
    /// Stereo contribution of the last rendered tick.
    last: (f64, f64),
    /// The last tick asked for more model time than the step budget allows.
    capped: bool,
    /// Model time advanced by the last tick.
    advanced: f64,
    /// Test hook: the next tick starts from a non-finite state.
    poison: bool,
}

impl Default for Voice {
    fn default() -> Self {
        Voice {
            env: Adsr::default(),
            origin: Origin::Midi,
            channel: 0,
            key: 0,
            note_id: -1,
            serial: 0,
            model: Model::Rossler,
            mode: Mode::Tuned,
            state: [0.0; 3],
            phase: 0.0,
            base_hz: 0.0,
            velocity: 0.0,
            dc: [DcBlocker::default(); 2],
            last: (0.0, 0.0),
            capped: false,
            advanced: 0.0,
            poison: false,
        }
    }
}

impl Voice {
    #[inline]
    pub fn is_idle(&self) -> bool {
        self.env.is_idle()
    }

    /// The raw state `(x, y, z)` of the system.
    #[inline]
    pub fn state(&self) -> &State {
        &self.state
    }

    /// Carrier phase in cycles.
    #[inline]
    pub fn phase(&self) -> f64 {
        self.phase
    }

    /// `true` if the last tick was limited by the step budget.
    #[inline]
    pub fn capped(&self) -> bool {
        self.capped
    }

    /// Model time advanced by the last tick.
    #[inline]
    pub fn advanced(&self) -> f64 {
        self.advanced
    }

    fn start(&mut self, origin: Origin, channel: u8, key: u8, note_id: i32, serial: u64, s: &NoteStart) {
        self.env.note_on(s.attack_samples);
        self.origin = origin;
        self.channel = channel;
        self.key = key;
        self.note_id = note_id;
        self.serial = serial;
        self.model = s.model;
        self.mode = s.mode;
        self.state = s.state;
        // A reused slot inherits nothing.
        self.phase = 0.0;
        self.base_hz = s.base_hz;
        self.velocity = s.velocity;
        self.dc = [DcBlocker::default(); 2];
        self.last = (0.0, 0.0);
        self.capped = false;
        self.advanced = 0.0;
        self.poison = false;
    }

    /// Ends the voice at once and clears what must not leak into a reuse.
    fn end(&mut self) {
        self.env.kill();
        self.dc = [DcBlocker::default(); 2];
        self.last = (0.0, 0.0);
        self.capped = false;
    }

    /// First part of a tick: the voice's frequency and the plan for this
    /// tick's model time. `bend_ratio` is `2^(bend/12)` of the voice's channel.
    #[inline(always)]
    fn plan(&mut self, c: &Controls, bend_ratio: f64) -> (f64, StepPlan) {
        let hz = self.base_hz * bend_ratio;
        let requested = self.model.time_scale() * hz * c.rate * c.inv_internal * self.mode.speed_scale();
        if self.poison {
            self.poison = false;
            self.state[0] = f64::NAN;
        }
        (hz, StepPlan::new(self.model, requested))
    }

    /// Last part of a tick, after the system was advanced by `plan`: reads
    /// it out and returns the voice's stereo contribution (envelope,
    /// velocity and voice gain applied).
    #[inline(always)]
    fn readout(&mut self, c: &Controls, hz: f64, plan: &StepPlan) -> Result<(f64, f64), Fault> {
        self.capped = plan.capped;
        self.advanced = plan.advance;
        let (ql, qr) = c.readout.read(&coordinates(self.model, &self.state));
        let (xl, xr) = match self.mode {
            Mode::Orbit => (ql, qr),
            Mode::Tuned => {
                let carrier = Carrier::new(self.phase, hz * c.inv_host);
                self.phase = wrap_phase(self.phase + hz * c.inv_internal);
                (carrier.sample(ql, c.influence), carrier.sample(qr, c.influence))
            }
        };
        let (yl, yr) = (self.dc[0].process(xl, c.dc_r), self.dc[1].process(xr, c.dc_r));
        let level = self.env.next(c.sustain, c.decay_samples) * ((1.0 - c.velocity) + c.velocity * self.velocity) * VOICE_GAIN;
        let out = (yl * level, yr * level);
        if !(out.0.is_finite() && out.1.is_finite()) {
            return Err(Fault);
        }
        self.last = out;
        Ok(out)
    }
}

/// The fading remainder of a voice that was stolen or faulted. It keeps the
/// address of the note it came from; no system is integrated for it.
#[derive(Clone, Copy, Debug)]
struct Residual {
    active: bool,
    origin: Origin,
    channel: u8,
    key: u8,
    note_id: i32,
    /// Creation order (larger is newer).
    order: u64,
    start: (f64, f64),
    left: u32,
    len: u32,
}

impl Default for Residual {
    fn default() -> Self {
        Residual { active: false, origin: Origin::Midi, channel: 0, key: 0, note_id: -1, order: 0, start: (0.0, 0.0), left: 0, len: 1 }
    }
}

/// One logical note-on that has not been fully released yet.
#[derive(Clone, Copy, Debug)]
struct Held {
    /// Note-on serial.
    serial: u64,
    origin: Origin,
    channel: u8,
    key: u8,
    note_id: i32,
    /// The key is still down (no note-off yet).
    key_down: bool,
    /// Slot of the voice that plays it, or `NO_VOICE` (a tombstone: the
    /// voice was stolen or faulted).
    voice: u8,
}

const EMPTY: Held = Held { serial: 0, origin: Origin::Midi, channel: 0, key: 0, note_id: -1, key_down: false, voice: NO_VOICE };

/// Counters for conditions that are handled but worth knowing about.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BankStats {
    /// Voices cut to make room for a new note.
    pub steals: u32,
    /// Voices ended by a solver fault.
    pub solver_faults: u32,
    /// Note-ons that found the ledger full (everything was dropped).
    pub ledger_overflows: u32,
    /// Residual fades cut short because all sixteen slots were in use.
    pub residual_evictions: u32,
    /// Ended notes discarded because nobody drained the queue.
    pub note_ends_dropped: u32,
}

/// The eight voices and everything that decides who owns them.
#[derive(Debug)]
pub struct VoiceBank {
    pub voices: [Voice; MAX_VOICES],
    residuals: [Residual; RESIDUALS],
    /// The first `held` entries are live, in no particular order.
    ledger: Box<[Held]>,
    held: usize,
    sustain: [bool; CHANNELS],
    next_serial: u64,
    next_residual: u64,
    ends: Vec<NoteEnd>,
    /// Internal samples of a fault fade at the prepared rate.
    fault_fade: u32,
    /// Host-frame offset stamped on ended notes.
    pub now: u32,
    pub stats: BankStats,
}

impl VoiceBank {
    /// Allocates the bank. Not for the audio thread. `fault_fade` is the
    /// length of a fault fade in internal samples.
    pub fn new(fault_fade: u32) -> VoiceBank {
        VoiceBank {
            voices: std::array::from_fn(|_| Voice::default()),
            residuals: [Residual::default(); RESIDUALS],
            ledger: vec![EMPTY; LEDGER_CAPACITY].into_boxed_slice(),
            held: 0,
            sustain: [false; CHANNELS],
            next_serial: 0,
            next_residual: 0,
            ends: Vec::with_capacity(NOTE_END_CAPACITY),
            fault_fade: fault_fade.max(1),
            now: 0,
            stats: BankStats::default(),
        }
    }

    /// Voices that are not idle.
    pub fn active_voices(&self) -> usize {
        self.voices.iter().filter(|v| !v.is_idle()).count()
    }

    /// Residual fades in progress.
    pub fn active_residuals(&self) -> usize {
        self.residuals.iter().filter(|r| r.active).count()
    }

    /// `true` if any voice or residual still produces output.
    #[inline]
    pub fn is_sounding(&self) -> bool {
        self.voices.iter().any(|v| !v.is_idle()) || self.residuals.iter().any(|r| r.active)
    }

    /// `true` while a key is down or a pedal holds a note: the sound does
    /// not end by itself.
    ///
    /// A tombstone (a key still down whose voice was stolen or faulted) holds
    /// nothing: it cannot sound again, so it does not count.
    pub fn any_held(&self) -> bool {
        self.ledger[..self.held].iter().any(|h| h.voice != NO_VOICE)
            || self.voices.iter().any(|v| !v.is_idle() && v.env.stage() != Stage::Release)
    }

    /// Logical notes in the ledger, tombstones included.
    pub fn held_notes(&self) -> usize {
        self.held
    }

    pub fn sustain_down(&self, channel: u8) -> bool {
        self.sustain[channel as usize & (CHANNELS - 1)]
    }

    /// The serial the next admitted note-on will get.
    #[inline]
    pub fn next_serial(&self) -> u64 {
        self.next_serial
    }

    /// Slot of the most recent sounding voice (the one telemetry traces).
    pub fn newest_voice(&self) -> Option<usize> {
        let mut best: Option<usize> = None;
        for (i, v) in self.voices.iter().enumerate() {
            if !v.is_idle() && best.is_none_or(|b| v.serial > self.voices[b].serial) {
                best = Some(i);
            }
        }
        best
    }

    fn push_end(&mut self, origin: Origin, channel: u8, key: u8, note_id: i32) {
        if self.ends.len() >= NOTE_END_CAPACITY {
            // Nobody is draining. Keep the newest: drop the oldest entry.
            self.ends.remove(0);
            self.stats.note_ends_dropped = self.stats.note_ends_dropped.saturating_add(1);
        }
        self.ends.push(NoteEnd { offset: self.now, origin, channel, key, note_id });
    }

    /// Hands ended notes to `sink` in order. `sink` returns `false` to
    /// refuse one (a full host queue): that one and the rest stay queued.
    pub fn drain_note_ends(&mut self, mut sink: impl FnMut(&NoteEnd) -> bool) {
        let mut taken = 0;
        for end in self.ends.iter() {
            if !sink(end) {
                break;
            }
            taken += 1;
        }
        self.ends.drain(..taken);
    }

    /// Ended notes waiting to be drained.
    pub fn pending_note_ends(&self) -> usize {
        self.ends.len()
    }

    /// Re-stamps queued ends to offset 0 (they are reported in a later call).
    pub fn rebase_note_ends(&mut self) {
        for e in self.ends.iter_mut() {
            e.offset = 0;
        }
    }

    fn ledger_remove(&mut self, index: usize) {
        debug_assert!(index < self.held);
        self.held -= 1;
        self.ledger[index] = self.ledger[self.held];
    }

    /// The ledger entry that pointed at `slot` becomes a tombstone; one
    /// whose key is already up (held only by the pedal) has nothing left to
    /// wait for and is removed.
    fn orphan_ledger(&mut self, slot: usize) {
        let mut i = 0;
        while i < self.held {
            if self.ledger[i].voice == slot as u8 {
                if self.ledger[i].key_down {
                    self.ledger[i].voice = NO_VOICE;
                } else {
                    self.ledger_remove(i);
                    continue;
                }
            }
            i += 1;
        }
    }

    /// Moves the last contribution of the voice in `slot` into a residual
    /// fading over `len` internal samples, and ends the voice.
    fn retire(&mut self, slot: usize, len: u32) {
        let v = &self.voices[slot];
        let (origin, channel, key, note_id, start) = (v.origin, v.channel, v.key, v.note_id, v.last);
        self.voices[slot].end();
        self.orphan_ledger(slot);
        let free = match self.residuals.iter().position(|r| !r.active) {
            Some(free) => free,
            None => {
                // All sixteen are fading: the oldest gives way, and its note ends here.
                let mut oldest = 0;
                for (i, r) in self.residuals.iter().enumerate() {
                    if r.order < self.residuals[oldest].order {
                        oldest = i;
                    }
                }
                let r = self.residuals[oldest];
                self.push_end(r.origin, r.channel, r.key, r.note_id);
                self.stats.residual_evictions = self.stats.residual_evictions.saturating_add(1);
                oldest
            }
        };
        let order = self.next_residual;
        self.next_residual += 1;
        self.residuals[free] = Residual { active: true, origin, channel, key, note_id, order, start, left: len.max(1), len: len.max(1) };
    }

    /// Picks the slot for a new note, stealing if all eight are busy.
    fn allocate(&mut self) -> usize {
        if let Some(slot) = self.voices.iter().position(|v| v.is_idle()) {
            return slot;
        }
        // Releasing voice with the lowest envelope; equal: the lowest slot.
        let mut pick: Option<(usize, f64)> = None;
        for (i, v) in self.voices.iter().enumerate() {
            if v.env.stage() == Stage::Release {
                // A release does not depend on the sustain level.
                let level = v.env.peek(0.0);
                if pick.is_none_or(|(_, best)| level < best) {
                    pick = Some((i, level));
                }
            }
        }
        // Otherwise the oldest voice.
        let slot = pick.map(|(i, _)| i).unwrap_or_else(|| {
            let mut oldest = 0;
            for (i, v) in self.voices.iter().enumerate() {
                if v.serial < self.voices[oldest].serial {
                    oldest = i;
                }
            }
            oldest
        });
        self.retire(slot, STEAL_FADE);
        self.stats.steals = self.stats.steals.saturating_add(1);
        slot
    }

    /// A key goes down. Returns the slot of the new voice, or `None` if the
    /// ledger was full: then every note, residual and pedal is dropped (and
    /// reported as ended), the overflow is counted and this note-on is not
    /// played. The next one is.
    pub fn note_on(&mut self, origin: Origin, channel: u8, key: u8, note_id: i32, start: &NoteStart) -> Option<usize> {
        if self.held >= LEDGER_CAPACITY {
            self.stats.ledger_overflows = self.stats.ledger_overflows.saturating_add(1);
            self.panic();
            return None;
        }
        let slot = self.allocate();
        let serial = self.next_serial;
        self.next_serial += 1;
        self.voices[slot].start(origin, channel, key, note_id, serial, start);
        self.ledger[self.held] = Held { serial, origin, channel, key, note_id, key_down: true, voice: slot as u8 };
        self.held += 1;
        Some(slot)
    }

    fn release_voice(&mut self, slot: usize, release_samples: u32, sustain: f64) {
        let v = &mut self.voices[slot];
        if v.is_idle() {
            return;
        }
        v.env.release(release_samples, sustain);
        if v.is_idle() {
            // Released at amplitude zero: it ended right here.
            let (origin, channel, key, note_id) = (v.origin, v.channel, v.key, v.note_id);
            v.end();
            self.push_end(origin, channel, key, note_id);
        }
    }

    /// The key of ledger entry `index` went up. Returns `true` if the entry
    /// was removed (so the caller's scan must look at `index` again).
    fn key_up(&mut self, index: usize, release_samples: u32, sustain: f64) -> bool {
        let h = self.ledger[index];
        if self.sustain[h.channel as usize & (CHANNELS - 1)] && h.voice != NO_VOICE {
            // The pedal holds it.
            self.ledger[index].key_down = false;
            return false;
        }
        if h.voice != NO_VOICE {
            self.release_voice(h.voice as usize, release_samples, sustain);
        }
        self.ledger_remove(index);
        true
    }

    /// Oldest ledger entry with the key down that satisfies `pred`.
    fn oldest_down(&self, pred: impl Fn(&Held) -> bool) -> Option<usize> {
        let mut best: Option<(usize, u64)> = None;
        for (i, h) in self.ledger[..self.held].iter().enumerate() {
            if h.key_down && pred(h) && best.is_none_or(|(_, serial)| h.serial < serial) {
                best = Some((i, h.serial));
            }
        }
        best.map(|(i, _)| i)
    }

    /// A key goes up. `sustain` is the current sustain level (the release
    /// starts from the envelope's current value).
    pub fn note_off(&mut self, origin: Origin, addr: &NoteAddr, release_samples: u32, sustain: f64) {
        if addr.is_one_key() {
            let (channel, key) = (addr.channel as u8, addr.key as u8);
            // One key-up ends one note-on of its dialect: the oldest that
            // matches. With a note ID that names a note-on which carried
            // none, fall back to the oldest ID-less note of the key, never
            // to another ID.
            let found = self.oldest_down(|h| h.origin == origin && addr.matches(h.channel, h.key, h.note_id)).or_else(|| {
                (addr.note_id >= 0)
                    .then(|| self.oldest_down(|h| h.origin == origin && h.channel == channel && h.key == key && h.note_id < 0))
                    .flatten()
            });
            if let Some(index) = found {
                self.key_up(index, release_samples, sustain);
            }
        } else {
            let mut i = 0;
            while i < self.held {
                let h = self.ledger[i];
                if h.key_down && h.origin == origin && addr.matches(h.channel, h.key, h.note_id) && self.key_up(i, release_samples, sustain)
                {
                    continue;
                }
                i += 1;
            }
        }
    }

    /// Silences every matching voice and residual at once, pedal or not,
    /// and forgets the matching logical notes. No fade: the decimator's
    /// history is all that still drains.
    pub fn choke(&mut self, addr: &NoteAddr) {
        for slot in 0..MAX_VOICES {
            let v = &self.voices[slot];
            if !v.is_idle() && addr.matches(v.channel, v.key, v.note_id) {
                let (origin, channel, key, note_id) = (v.origin, v.channel, v.key, v.note_id);
                self.voices[slot].end();
                self.push_end(origin, channel, key, note_id);
            }
        }
        for i in 0..RESIDUALS {
            let r = self.residuals[i];
            if r.active && addr.matches(r.channel, r.key, r.note_id) {
                self.residuals[i].active = false;
                self.push_end(r.origin, r.channel, r.key, r.note_id);
            }
        }
        let mut i = 0;
        while i < self.held {
            let h = self.ledger[i];
            if addr.matches(h.channel, h.key, h.note_id) {
                self.ledger_remove(i);
            } else {
                i += 1;
            }
        }
    }

    /// Sustain pedal of one channel. Lifting it releases the notes of that
    /// channel whose keys are already up, and no others.
    pub fn set_sustain(&mut self, channel: u8, down: bool, release_samples: u32, sustain: f64) {
        let c = channel as usize & (CHANNELS - 1);
        let was = std::mem::replace(&mut self.sustain[c], down);
        if was && !down {
            let mut i = 0;
            while i < self.held {
                let h = self.ledger[i];
                if h.channel as usize == c && !h.key_down {
                    if h.voice != NO_VOICE {
                        self.release_voice(h.voice as usize, release_samples, sustain);
                    }
                    self.ledger_remove(i);
                } else {
                    i += 1;
                }
            }
        }
    }

    /// CC123: every note of the channel is released, whether its key is
    /// down or the pedal holds it, and the channel's pedal is lifted.
    pub fn all_notes_off(&mut self, channel: u8, release_samples: u32, sustain: f64) {
        let c = channel as usize & (CHANNELS - 1);
        self.sustain[c] = false;
        let mut i = 0;
        while i < self.held {
            let h = self.ledger[i];
            if h.channel as usize == c {
                if h.voice != NO_VOICE {
                    self.release_voice(h.voice as usize, release_samples, sustain);
                }
                self.ledger_remove(i);
            } else {
                i += 1;
            }
        }
    }

    /// Every key up and every pedal lifted, on all channels and for both
    /// dialects: each sounding voice enters its release, tombstones are
    /// forgotten.
    pub fn release_all(&mut self, release_samples: u32, sustain: f64) {
        self.sustain = [false; CHANNELS];
        for i in 0..self.held {
            let voice = self.ledger[i].voice;
            if voice != NO_VOICE {
                self.release_voice(voice as usize, release_samples, sustain);
            }
        }
        self.held = 0;
    }

    /// CC120: silence the channel at once (voices and residuals).
    pub fn all_sound_off(&mut self, channel: u8) {
        self.choke(&NoteAddr { channel: channel as i16, key: -1, note_id: -1 });
    }

    /// Overload or rejected input: every voice and residual ends at once
    /// and is reported as ended; ownership and pedals are forgotten. Note
    /// ends still waiting for the host are kept. No allocation, no
    /// deallocation.
    pub fn panic(&mut self) {
        self.choke(&NoteAddr::ALL);
        self.held = 0;
        self.sustain = [false; CHANNELS];
    }

    /// Hard reset: voices, residuals, ledger, pedals, the note-on serial and
    /// pending note ends are cleared at once. No allocation, no deallocation.
    pub fn reset(&mut self) {
        for v in self.voices.iter_mut() {
            v.end();
        }
        for r in self.residuals.iter_mut() {
            r.active = false;
        }
        self.held = 0;
        self.sustain = [false; CHANNELS];
        self.next_serial = 0;
        self.next_residual = 0;
        self.ends.clear();
    }

    /// Test hook: the next tick of the voice in `slot` starts from a
    /// non-finite state, so the fault path (which admitted settings never
    /// reach) can be exercised through the production solver.
    #[doc(hidden)]
    pub fn poison(&mut self, slot: usize) {
        if let Some(v) = self.voices.get_mut(slot) {
            v.poison = true;
        }
    }

    /// `true` if any DC blocker holds a subnormal number (never; a test hook).
    #[doc(hidden)]
    pub fn has_subnormal(&self) -> bool {
        self.voices.iter().any(|v| v.dc.iter().any(|d| d.has_subnormal()))
    }

    /// Advances the Thomas voices in the first `N` slots (bits of `thomas`)
    /// by their plans, all lanes together. Returns a bit per voice that
    /// stayed inside the admitted domain.
    #[inline(always)]
    fn advance_thomas<const N: usize>(
        &mut self,
        thomas: u32,
        most: u32,
        plans: &[StepPlan; MAX_VOICES],
        coefficient: &[f64; MAX_VOICES],
    ) -> u32 {
        let mut s = [[0.0f64; N]; 3];
        let mut b = [0.0f64; N];
        for slot in 0..N {
            if thomas & (1 << slot) != 0 {
                let state = &self.voices[slot].state;
                (s[0][slot], s[1][slot], s[2][slot]) = (state[0], state[1], state[2]);
                b[slot] = coefficient[slot];
            }
        }
        let mut ok = thomas;
        for step in 0..most {
            // A lane that has taken its steps (or is not in use, or has faulted) advances by zero.
            let h: [f64; N] =
                std::array::from_fn(|slot| if ok & (1 << slot) != 0 && step < plans[slot].steps { plans[slot].h } else { 0.0 });
            // A lane that is not in use holds the origin, a fixed point: it stays admitted.
            ok &= thomas::rk4_step_lanes(&mut s, &b, &h) | !thomas;
        }
        for slot in 0..N {
            if ok & (1 << slot) != 0 {
                self.voices[slot].state = [s[0][slot], s[1][slot], s[2][slot]];
            }
        }
        ok
    }

    /// One internal tick of all voices and residuals: the stereo sum before
    /// the output gain.
    ///
    /// Each sounding voice advances its system by its own plan and is then
    /// read out. The RK4 steps are taken in turn across the voices (step 1
    /// of every voice, then step 2, …): each voice's arithmetic is exactly
    /// what it would be alone, but the independent evaluations overlap in
    /// the processor, which is what makes eight Thomas voices affordable.
    #[inline]
    pub fn tick(&mut self, c: &Controls, bend_ratio: &[f64; CHANNELS]) -> (f64, f64) {
        let mut plans = [StepPlan::NONE; MAX_VOICES];
        let mut hz = [0.0f64; MAX_VOICES];
        let mut coefficient = [0.0f64; MAX_VOICES];
        // Bit per voice: sounding, and still inside the admitted domain.
        let (mut live, mut sound) = (0u32, 0u32);
        // Bit per voice by solver path, and the most steps any voice of each path takes.
        let (mut thomas, mut others) = (0u32, 0u32);
        let (mut most, mut most_thomas) = (0u32, 0u32);
        for slot in 0..MAX_VOICES {
            let v = &mut self.voices[slot];
            if v.is_idle() {
                continue;
            }
            let (f, plan) = v.plan(c, bend_ratio[v.channel as usize & (CHANNELS - 1)]);
            hz[slot] = f;
            plans[slot] = plan;
            coefficient[slot] = v.model.coefficient(c.dynamics);
            if v.model == Model::Thomas {
                thomas |= 1 << slot;
                most_thomas = most_thomas.max(plan.steps);
            } else {
                others |= 1 << slot;
                most = most.max(plan.steps);
            }
            live |= 1 << slot;
        }
        sound |= live;
        if thomas != 0 {
            // The Thomas voices take their steps together, one lane per slot
            // (ADR 0004): the same arithmetic per voice, two voices per
            // instruction. Only as many lanes as the highest slot in use needs.
            let ok = match 32 - thomas.leading_zeros() {
                0..=2 => self.advance_thomas::<2>(thomas, most_thomas, &plans, &coefficient),
                3..=4 => self.advance_thomas::<4>(thomas, most_thomas, &plans, &coefficient),
                _ => self.advance_thomas::<8>(thomas, most_thomas, &plans, &coefficient),
            };
            sound &= !thomas | ok;
        }
        for step in 0..most {
            for slot in 0..MAX_VOICES {
                if others & sound & (1 << slot) != 0 && step < plans[slot].steps {
                    let v = &mut self.voices[slot];
                    match integrator::step(v.model, &v.state, coefficient[slot], plans[slot].h) {
                        Ok(next) => v.state = next,
                        Err(Fault) => sound &= !(1 << slot),
                    }
                }
            }
        }
        let (mut l, mut r) = (0.0, 0.0);
        for slot in 0..MAX_VOICES {
            if live & (1 << slot) == 0 {
                continue;
            }
            let v = &mut self.voices[slot];
            let result = if sound & (1 << slot) != 0 { v.readout(c, hz[slot], &plans[slot]) } else { Err(Fault) };
            match result {
                Ok((vl, vr)) => {
                    l += vl;
                    r += vr;
                    if v.is_idle() {
                        // The release reached its exact zero on this tick.
                        let (origin, channel, key, note_id) = (v.origin, v.channel, v.key, v.note_id);
                        v.end();
                        self.push_end(origin, channel, key, note_id);
                    }
                }
                Err(Fault) => {
                    self.stats.solver_faults = self.stats.solver_faults.saturating_add(1);
                    self.retire(slot, self.fault_fade);
                }
            }
        }
        for i in 0..RESIDUALS {
            let res = &mut self.residuals[i];
            if !res.active {
                continue;
            }
            res.left -= 1;
            let g = res.left as f64 / res.len as f64;
            l += res.start.0 * g;
            r += res.start.1 * g;
            if res.left == 0 {
                res.active = false;
                let (origin, channel, key, note_id) = (res.origin, res.channel, res.key, res.note_id);
                self.push_end(origin, channel, key, note_id);
            }
        }
        (l, r)
    }
}
