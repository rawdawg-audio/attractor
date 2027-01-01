//! Transport between the audio thread and everything else.
//!
//! The audio-thread side of every type here uses atomics only: nothing can
//! block, allocate, or be left torn by a thread that stops at an arbitrary
//! point.
//!
//! * [`SharedParams`]: the current patch, readable from any thread.
//! * [`EditQueue`]: bounded lock-free queue of editor edits (one producer,
//!   one consumer).
//! * [`EditBacklog`]: the bounded, non-real-time buffer in front of it,
//!   with an explicit rule for what happens when it is full.
//! * [`RestoreMailbox`]: whole validated patches (state restores) for the
//!   audio thread, each delivered complete or not at all.
//! * [`SharedMeter`]: real measurements for the editor.
//! * [`Telemetry`]: the traced voice's trajectory and the output scope, in
//!   bounded lossy rings.

use crate::engine::{Engine, Meter, TrajectoryPoint};
use crate::params::{ParamId, ParamValues, PARAM_COUNT};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};

/// Current plain parameter values, readable from any thread: what the host
/// is told when it asks and what a saved state holds.
#[derive(Debug)]
pub struct SharedParams {
    values: [AtomicU64; PARAM_COUNT],
}

impl Default for SharedParams {
    fn default() -> Self {
        Self::new(&ParamValues::default())
    }
}

impl SharedParams {
    pub fn new(values: &ParamValues) -> Self {
        SharedParams { values: std::array::from_fn(|i| AtomicU64::new(values.0[i].to_bits())) }
    }

    #[inline]
    pub fn get(&self, id: ParamId) -> f64 {
        f64::from_bits(self.values[id.index()].load(Ordering::Relaxed))
    }

    /// Stores a plain value. The caller has validated it.
    #[inline]
    pub fn set(&self, id: ParamId, plain: f64) {
        self.values[id.index()].store(plain.to_bits(), Ordering::Relaxed);
    }

    /// Writes `new` only if the value is still `expected`; `false` if
    /// another writer changed it in between. An edit that has to take itself
    /// back uses this, so that it never overwrites a value written after it.
    #[inline]
    pub fn replace_if(&self, id: ParamId, expected: f64, new: f64) -> bool {
        self.values[id.index()].compare_exchange(expected.to_bits(), new.to_bits(), Ordering::Relaxed, Ordering::Relaxed).is_ok()
    }

    /// Replaces every value (state restore).
    pub fn set_all(&self, values: &ParamValues) {
        for (slot, v) in self.values.iter().zip(values.0.iter()) {
            slot.store(v.to_bits(), Ordering::Relaxed);
        }
    }

    pub fn snapshot(&self) -> ParamValues {
        ParamValues(std::array::from_fn(|i| f64::from_bits(self.values[i].load(Ordering::Relaxed))))
    }
}

/// Kind of an editor edit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum EditKind {
    Value = 0,
    Begin = 1,
    End = 2,
}

/// One editor edit on its way to the engine and the host.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EditEvent {
    pub kind: EditKind,
    pub id: ParamId,
    /// Plain value (meaningful for [`EditKind::Value`]).
    pub value: f64,
    /// Restore generation the edit was made in (see [`edit_epoch`]).
    pub epoch: u8,
}

/// Number of distinct restore generations an edit can carry.
pub const EDIT_EPOCHS: u32 = 64;

/// The generation tag of restore number `restores`. It wraps: an edit would
/// have to wait in a queue across 32 restores to be mistaken for a newer one.
#[inline]
pub fn edit_epoch(restores: u32) -> u8 {
    (restores % EDIT_EPOCHS) as u8
}

/// Where an edit made in generation `event` stands relative to the
/// generation `current` of the patch it would be applied to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditAge {
    /// Made on the patch that is current.
    Current,
    /// Made before a restore that has since replaced the patch: superseded.
    Stale,
    /// Made after a restore the consumer has not taken yet: it must wait.
    Ahead,
}

/// Classifies an edit's generation (both wrap at [`EDIT_EPOCHS`]).
#[inline]
pub fn edit_age(event: u8, current: u8) -> EditAge {
    match (event as u32 + EDIT_EPOCHS - current as u32) % EDIT_EPOCHS {
        0 => EditAge::Current,
        d if d < EDIT_EPOCHS / 2 => EditAge::Ahead,
        _ => EditAge::Stale,
    }
}

impl EditEvent {
    fn meta(&self) -> u64 {
        1 << 32 | (self.epoch as u64 % EDIT_EPOCHS as u64) << 16 | (self.kind as u64) << 8 | self.id.index() as u64
    }

    fn from_parts(meta: u64, value_bits: u64) -> Option<EditEvent> {
        if meta >> 32 != 1 {
            return None;
        }
        let kind = match (meta >> 8) & 0xff {
            0 => EditKind::Value,
            1 => EditKind::Begin,
            2 => EditKind::End,
            _ => return None,
        };
        let id = *ParamId::ALL.get((meta & 0xff) as usize)?;
        Some(EditEvent { kind, id, value: f64::from_bits(value_bits), epoch: ((meta >> 16) & 0xff) as u8 })
    }
}

/// Bounded single-producer single-consumer queue of [`EditEvent`]s.
///
/// `push` fails when the queue is full and the producer keeps the event, so
/// an overload is never a silent loss. The consumer side (`peek`, `pop`) is
/// wait-free. With several producers the queue stays memory-safe but could
/// reorder; producers are serialized by the lock that guards the
/// [`EditBacklog`] on the non-real-time side.
#[derive(Debug)]
pub struct EditQueue {
    meta: Box<[AtomicU64]>,
    value: Box<[AtomicU64]>,
    mask: usize,
    head: AtomicUsize,
    tail: AtomicUsize,
}

impl EditQueue {
    /// `capacity` is rounded up to a power of two.
    pub fn new(capacity: usize) -> Self {
        let cap = capacity.max(2).next_power_of_two();
        EditQueue {
            meta: (0..cap).map(|_| AtomicU64::new(0)).collect(),
            value: (0..cap).map(|_| AtomicU64::new(0)).collect(),
            mask: cap - 1,
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
        }
    }

    pub fn capacity(&self) -> usize {
        self.mask + 1
    }

    /// Producer side. Returns `false` if the queue is full.
    pub fn push(&self, event: EditEvent) -> bool {
        let tail = self.tail.load(Ordering::Relaxed);
        let head = self.head.load(Ordering::Acquire);
        if tail.wrapping_sub(head) > self.mask {
            return false;
        }
        self.value[tail & self.mask].store(event.value.to_bits(), Ordering::Relaxed);
        self.meta[tail & self.mask].store(event.meta(), Ordering::Relaxed);
        // Publishing the tail makes both words visible together.
        self.tail.store(tail.wrapping_add(1), Ordering::Release);
        true
    }

    fn read(&self, head: usize) -> Option<EditEvent> {
        EditEvent::from_parts(self.meta[head & self.mask].load(Ordering::Relaxed), self.value[head & self.mask].load(Ordering::Relaxed))
    }

    /// Consumer side: the next event without removing it. Wait-free.
    pub fn peek(&self) -> Option<EditEvent> {
        let head = self.head.load(Ordering::Relaxed);
        if head == self.tail.load(Ordering::Acquire) {
            return None;
        }
        self.read(head)
    }

    /// Consumer side. Wait-free.
    pub fn pop(&self) -> Option<EditEvent> {
        let head = self.head.load(Ordering::Relaxed);
        if head == self.tail.load(Ordering::Acquire) {
            return None;
        }
        let event = self.read(head);
        self.head.store(head.wrapping_add(1), Ordering::Release);
        event
    }

    pub fn is_empty(&self) -> bool {
        self.head.load(Ordering::Acquire) == self.tail.load(Ordering::Acquire)
    }
}

/// What [`EditBacklog::push`] did with an edit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pushed {
    /// Queued in order.
    Accepted,
    /// The buffer was full; the value replaced the newest queued value of
    /// the same parameter (which nothing had consumed yet).
    Coalesced,
    /// The buffer was full and nothing could be replaced. The edit is not
    /// delivered and the rejection is counted for the editor to show.
    Rejected,
}

/// Bounded, ordered, non-real-time buffer of editor edits.
///
/// Full behaviour, by kind:
///
/// * `Begin` is accepted only while there is room for it **and** for its
///   `End`; otherwise the gesture is rejected as a whole (the editor does
///   not start the drag).
/// * `End` of an accepted `Begin` always fits: its slot was reserved.
/// * `Value` is replaceable: when there is no room it overwrites the newest
///   queued `Value` of the same parameter and generation, provided no
///   `Begin`/`End` of that parameter was queued after it. Otherwise it is
///   rejected.
///
/// So gesture pairs are never broken and nothing grows without bound.
#[derive(Debug)]
pub struct EditBacklog {
    pending: VecDeque<EditEvent>,
    capacity: usize,
    /// Gestures whose `Begin` was accepted and whose `End` has not been pushed.
    open: [bool; PARAM_COUNT],
    rejected: u64,
}

impl EditBacklog {
    pub fn new(capacity: usize) -> EditBacklog {
        let capacity = capacity.max(4);
        EditBacklog { pending: VecDeque::with_capacity(capacity), capacity, open: [false; PARAM_COUNT], rejected: 0 }
    }

    fn reserved(&self) -> usize {
        self.open.iter().filter(|o| **o).count()
    }

    fn reject(&mut self) -> Pushed {
        self.rejected += 1;
        Pushed::Rejected
    }

    pub fn push(&mut self, event: EditEvent) -> Pushed {
        let used = self.pending.len() + self.reserved();
        let i = event.id.index();
        match event.kind {
            EditKind::Begin => {
                if self.open[i] || used + 2 > self.capacity {
                    return self.reject();
                }
                self.open[i] = true;
                self.pending.push_back(event);
                Pushed::Accepted
            }
            EditKind::End => {
                if !self.open[i] {
                    // Its Begin was rejected: the pair stays whole by dropping both.
                    return self.reject();
                }
                self.open[i] = false;
                self.pending.push_back(event);
                Pushed::Accepted
            }
            EditKind::Value => {
                if used < self.capacity {
                    self.pending.push_back(event);
                    return Pushed::Accepted;
                }
                match self.pending.iter_mut().rev().find(|e| e.id == event.id) {
                    Some(last) if last.kind == EditKind::Value && last.epoch == event.epoch => {
                        last.value = event.value;
                        Pushed::Coalesced
                    }
                    _ => self.reject(),
                }
            }
        }
    }

    /// Moves queued edits into `queue`, oldest first, while it has room.
    pub fn pump(&mut self, queue: &EditQueue) {
        while let Some(first) = self.pending.front().copied() {
            if queue.push(first) {
                self.pending.pop_front();
            } else {
                break;
            }
        }
    }

    /// Removes and returns the oldest queued edit.
    pub fn pop(&mut self) -> Option<EditEvent> {
        self.pending.pop_front()
    }

    pub fn len(&self) -> usize {
        self.pending.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Edits rejected so far because the buffer was full.
    pub fn rejected(&self) -> u64 {
        self.rejected
    }

    /// `true` if the gesture of `id` was begun and not yet ended here.
    pub fn is_open(&self, id: ParamId) -> bool {
        self.open[id.index()]
    }
}

/// Mailbox for a complete patch (a state restore) on its way to the audio
/// thread. A sequence lock makes the set atomic: the reader gets one whole
/// post, with the tag posted with it, or nothing (and tries again next
/// block). One writer at a time; callers serialize posts.
#[derive(Debug)]
pub struct RestoreMailbox {
    seq: AtomicU32,
    values: [AtomicU64; PARAM_COUNT],
    tag: AtomicU32,
}

impl Default for RestoreMailbox {
    fn default() -> Self {
        RestoreMailbox { seq: AtomicU32::new(0), values: std::array::from_fn(|_| AtomicU64::new(0)), tag: AtomicU32::new(0) }
    }
}

impl RestoreMailbox {
    /// Posts a complete patch with a caller-defined tag (the restore count).
    pub fn post(&self, values: &ParamValues, tag: u32) {
        self.seq.fetch_add(1, Ordering::AcqRel); // odd: writing
        self.tag.store(tag, Ordering::Release);
        for (slot, v) in self.values.iter().zip(values.0.iter()) {
            slot.store(v.to_bits(), Ordering::Release);
        }
        self.seq.fetch_add(1, Ordering::AcqRel); // even: complete
    }

    /// Takes the latest complete post that `last_seen` has not consumed,
    /// with its tag. Wait-free; never returns a mixture of two posts.
    pub fn take(&self, last_seen: &mut u32) -> Option<(ParamValues, u32)> {
        let s1 = self.seq.load(Ordering::Acquire);
        if s1 & 1 == 1 || s1 == *last_seen {
            return None;
        }
        let tag = self.tag.load(Ordering::Acquire);
        let v = ParamValues(std::array::from_fn(|i| f64::from_bits(self.values[i].load(Ordering::Acquire))));
        if self.seq.load(Ordering::Acquire) != s1 {
            return None;
        }
        *last_seen = s1;
        Some((v, tag))
    }

    /// Marks everything posted so far as seen (activation: the patch was
    /// already read from [`SharedParams`]).
    pub fn skip(&self, last_seen: &mut u32) {
        let s = self.seq.load(Ordering::Acquire);
        if s & 1 == 0 {
            *last_seen = s;
        }
    }
}

/// Deactivation: a restore that was posted but never taken by an audio
/// block is written to `params` again, and marked as taken. Returns whether
/// there was one.
///
/// While a block runs, the audio thread publishes the values it applies
/// (automation, editor edits). If a state is loaded during that block, those
/// writes can land after the restored patch was published, and the next
/// block, which would republish it, may never come: the host deactivates.
/// Activation builds the engine from `params` and skips the mailbox, so the
/// restore would be lost. Called on the main thread after the audio thread
/// has stopped, with mailbox writers excluded by the caller.
pub fn settle_untaken_restore(mailbox: &RestoreMailbox, params: &SharedParams, last_seen: &mut u32) -> bool {
    match mailbox.take(last_seen) {
        Some((values, _)) => {
            params.set_all(&values);
            true
        }
        None => false,
    }
}

/// Number of 32-bit words a [`Meter`] is published as.
const METER_WORDS: usize = 22;
/// The first words are peaks, which accumulate until the reader takes them.
const METER_PEAKS: usize = 3;

fn meter_words(m: &Meter) -> [u32; METER_WORDS] {
    [
        m.peak_l.to_bits(),
        m.peak_r.to_bits(),
        m.pre_peak.to_bits(),
        m.protection,
        m.voices,
        m.residuals,
        m.capped_voices,
        m.traced_model,
        m.traced_mode,
        m.coefficient.to_bits(),
        m.hz.to_bits(),
        m.speed.to_bits(),
        m.sample_rate.to_bits(),
        m.solver_faults,
        m.output_faults,
        m.steals,
        m.residual_evictions,
        m.ledger_overflows,
        m.rejected_calls,
        m.malformed_events,
        m.note_ends_dropped,
        m.flush_ignored,
    ]
}

fn meter_from(w: &[u32; METER_WORDS]) -> Meter {
    Meter {
        peak_l: f32::from_bits(w[0]),
        peak_r: f32::from_bits(w[1]),
        pre_peak: f32::from_bits(w[2]),
        protection: w[3],
        voices: w[4],
        residuals: w[5],
        capped_voices: w[6],
        traced_model: w[7],
        traced_mode: w[8],
        coefficient: f32::from_bits(w[9]),
        hz: f32::from_bits(w[10]),
        speed: f32::from_bits(w[11]),
        sample_rate: f32::from_bits(w[12]),
        solver_faults: w[13],
        output_faults: w[14],
        steals: w[15],
        residual_evictions: w[16],
        ledger_overflows: w[17],
        rejected_calls: w[18],
        malformed_events: w[19],
        note_ends_dropped: w[20],
        flush_ignored: w[21],
    }
}

/// Real measurements published by the audio thread for the editor.
#[derive(Debug)]
pub struct SharedMeter {
    words: [AtomicU32; METER_WORDS],
    /// Incremented on every publish. A reader that sees no change knows the
    /// audio thread is not running and must not present old data as live.
    seq: AtomicU32,
    /// Sequence lock over everything but the peaks: odd while a publish is
    /// writing.
    guard: AtomicU32,
}

impl Default for SharedMeter {
    fn default() -> Self {
        let zero = meter_words(&Meter::default());
        SharedMeter { words: std::array::from_fn(|i| AtomicU32::new(zero[i])), seq: AtomicU32::new(0), guard: AtomicU32::new(0) }
    }
}

impl SharedMeter {
    /// How often [`take`](Self::take) re-reads when a publish got in the
    /// way. A publish takes some tens of nanoseconds and happens once per
    /// audio block, so even a second collision in a row is not expected,
    /// unless the audio thread lost the processor in the middle of one.
    const READ_ATTEMPTS: usize = 64;

    /// Audio thread: publishes one block's measurements. Peaks accumulate
    /// until the reader takes them; everything else is the latest value.
    /// Wait-free: plain atomic stores, no loop.
    pub fn publish(&self, m: &Meter) {
        let w = meter_words(m);
        for i in 0..METER_PEAKS {
            if f32::from_bits(w[i]) > f32::from_bits(self.words[i].load(Ordering::Relaxed)) {
                self.words[i].store(w[i], Ordering::Relaxed);
            }
        }
        // Odd while the fields below are being written (a sequence lock over
        // atomics: the reader takes only a set that belongs to one block).
        self.guard.fetch_add(1, Ordering::AcqRel);
        for i in METER_PEAKS..METER_WORDS {
            self.words[i].store(w[i], Ordering::Release);
        }
        self.guard.fetch_add(1, Ordering::AcqRel);
        self.seq.fetch_add(1, Ordering::Release);
    }

    /// Editor: reads the accumulated window, starts a new one, and returns
    /// the publish counter. Everything but the peaks comes from one block
    /// (the peaks are the largest since the last call).
    ///
    /// Never waits for the audio thread. If that thread was interrupted in
    /// the middle of a publish there is no complete set to read: the call
    /// then returns `None` (nothing to show this time) and leaves the peaks
    /// where they are for the next call.
    pub fn take(&self) -> Option<(Meter, u32)> {
        let mut reading = None;
        for _ in 0..Self::READ_ATTEMPTS {
            let before = self.guard.load(Ordering::Acquire);
            let mut w = [0u32; METER_WORDS];
            for i in METER_PEAKS..METER_WORDS {
                w[i] = self.words[i].load(Ordering::Acquire);
            }
            if before % 2 == 0 && self.guard.load(Ordering::Acquire) == before {
                reading = Some(w);
                break;
            }
            std::hint::spin_loop();
        }
        let mut w = reading?;
        for i in 0..METER_PEAKS {
            w[i] = self.words[i].swap(0f32.to_bits(), Ordering::Relaxed);
        }
        Some((meter_from(&w), self.seq.load(Ordering::Acquire)))
    }

    pub fn seq(&self) -> u32 {
        self.seq.load(Ordering::Acquire)
    }
}

/// Bounded single-producer single-consumer ring of items of `W` 64-bit
/// words. Lossy by design: `push` refuses when the ring is full and the
/// producer counts the loss. Both sides are wait-free; every cell is an
/// atomic, so no read can be torn.
#[derive(Debug)]
pub struct SpscRing<const W: usize> {
    cells: Box<[AtomicU64]>,
    mask: usize,
    head: AtomicUsize,
    tail: AtomicUsize,
}

impl<const W: usize> SpscRing<W> {
    /// `capacity` items, rounded up to a power of two.
    pub fn new(capacity: usize) -> Self {
        let cap = capacity.max(2).next_power_of_two();
        SpscRing {
            cells: (0..cap * W).map(|_| AtomicU64::new(0)).collect(),
            mask: cap - 1,
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
        }
    }

    pub fn capacity(&self) -> usize {
        self.mask + 1
    }

    /// Producer side. Returns `false` if the ring is full.
    #[inline]
    pub fn push(&self, item: [u64; W]) -> bool {
        let tail = self.tail.load(Ordering::Relaxed);
        let head = self.head.load(Ordering::Acquire);
        if tail.wrapping_sub(head) > self.mask {
            return false;
        }
        let base = (tail & self.mask) * W;
        for (k, word) in item.iter().enumerate() {
            self.cells[base + k].store(*word, Ordering::Relaxed);
        }
        // Publishing the tail makes all the words visible together.
        self.tail.store(tail.wrapping_add(1), Ordering::Release);
        true
    }

    /// Consumer side.
    #[inline]
    pub fn pop(&self) -> Option<[u64; W]> {
        let head = self.head.load(Ordering::Relaxed);
        if head == self.tail.load(Ordering::Acquire) {
            return None;
        }
        let base = (head & self.mask) * W;
        let item = std::array::from_fn(|k| self.cells[base + k].load(Ordering::Relaxed));
        self.head.store(head.wrapping_add(1), Ordering::Release);
        Some(item)
    }

    pub fn is_empty(&self) -> bool {
        self.head.load(Ordering::Acquire) == self.tail.load(Ordering::Acquire)
    }
}

/// Trajectory records the ring holds (about 1.4 s at 48 kHz).
pub const TRAJECTORY_RING: usize = 4096;
/// Output frames the scope ring holds.
pub const SCOPE_RING: usize = 16_384;

fn trajectory_words(p: &TrajectoryPoint) -> [u64; 2] {
    let meta = (p.serial as u64 & 0x00FF_FFFF) | (p.model as u64 & 0x3) << 24 | (p.capped as u64) << 26 | (p.after_gap as u64) << 27;
    [p.x.to_bits() as u64 | (p.y.to_bits() as u64) << 32, p.z.to_bits() as u64 | meta << 32]
}

fn trajectory_from(w: [u64; 2]) -> TrajectoryPoint {
    let meta = w[1] >> 32;
    TrajectoryPoint {
        x: f32::from_bits(w[0] as u32),
        y: f32::from_bits((w[0] >> 32) as u32),
        z: f32::from_bits(w[1] as u32),
        serial: (meta & 0x00FF_FFFF) as u32,
        model: ((meta >> 24) & 0x3) as u8,
        capped: (meta >> 26) & 1 == 1,
        after_gap: (meta >> 27) & 1 == 1,
    }
}

/// The picture data the audio thread publishes for the editor: the traced
/// voice's raw state at a fixed sample cadence, and the actual output.
///
/// Delivery is lossy and never blocks: when the editor is closed nothing
/// is published at all; when it is open but slow, records that do not fit
/// are dropped and counted. Nothing here feeds back into the audio.
#[derive(Debug)]
pub struct Telemetry {
    trajectory: SpscRing<2>,
    scope: SpscRing<1>,
    enabled: AtomicBool,
    trajectory_dropped: AtomicU32,
    scope_dropped: AtomicU32,
    /// Records were lost since the last one that got through (audio thread only).
    trajectory_gap: AtomicBool,
    scope_gap: AtomicBool,
}

/// The word that marks a loss in the scope ring: not a frame (both halves
/// are NaN bit patterns, and the output is always finite).
const SCOPE_GAP: u64 = u64::MAX;

impl Default for Telemetry {
    fn default() -> Self {
        Telemetry {
            trajectory: SpscRing::new(TRAJECTORY_RING),
            scope: SpscRing::new(SCOPE_RING),
            enabled: AtomicBool::new(false),
            trajectory_dropped: AtomicU32::new(0),
            scope_dropped: AtomicU32::new(0),
            trajectory_gap: AtomicBool::new(false),
            scope_gap: AtomicBool::new(false),
        }
    }
}

impl Telemetry {
    /// Editor: turns publishing on (open) or off (closed).
    pub fn set_enabled(&self, on: bool) {
        self.enabled.store(on, Ordering::Release);
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::Acquire)
    }

    /// Audio thread, after a `process` call: publishes what the engine
    /// staged in that call. Bounded by the staging sizes; wait-free.
    #[inline]
    pub fn publish(&self, engine: &Engine) {
        if !self.enabled.load(Ordering::Relaxed) {
            return;
        }
        // A record that does not fit is dropped and counted, and the next
        // one that fits is marked, so the reader knows where the picture
        // breaks instead of having to throw away everything it drains.
        let mut dropped = 0u32;
        let mut gap = self.trajectory_gap.load(Ordering::Relaxed);
        for p in engine.trajectory() {
            if self.trajectory.push(trajectory_words(&TrajectoryPoint { after_gap: gap, ..*p })) {
                gap = false;
            } else {
                gap = true;
                dropped += 1;
            }
        }
        self.trajectory_gap.store(gap, Ordering::Relaxed);
        if dropped > 0 {
            self.trajectory_dropped.fetch_add(dropped, Ordering::Relaxed);
        }
        let mut dropped = 0u32;
        let mut gap = self.scope_gap.load(Ordering::Relaxed);
        for f in engine.scope() {
            if gap && !self.scope.push([SCOPE_GAP]) {
                dropped += 1;
                continue;
            }
            if self.scope.push([f[0].to_bits() as u64 | (f[1].to_bits() as u64) << 32]) {
                gap = false;
            } else {
                gap = true;
                dropped += 1;
            }
        }
        self.scope_gap.store(gap, Ordering::Relaxed);
        if dropped > 0 {
            self.scope_dropped.fetch_add(dropped, Ordering::Relaxed);
        }
    }

    /// Editor: takes every trajectory record published since the last call.
    pub fn drain_trajectory(&self, mut sink: impl FnMut(TrajectoryPoint)) {
        while let Some(w) = self.trajectory.pop() {
            sink(trajectory_from(w));
        }
    }

    /// Editor: takes every output frame published since the last call. A
    /// pair of NaN is not a frame: it marks the place where frames were lost.
    pub fn drain_scope(&self, mut sink: impl FnMut(f32, f32)) {
        while let Some([w]) = self.scope.pop() {
            sink(f32::from_bits(w as u32), f32::from_bits((w >> 32) as u32));
        }
    }

    /// Records dropped so far because a ring was full: `(trajectory, scope)`.
    /// A change between two reads means the picture has a gap.
    pub fn dropped(&self) -> (u32, u32) {
        (self.trajectory_dropped.load(Ordering::Relaxed), self.scope_dropped.load(Ordering::Relaxed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn value(id: ParamId, v: f64, epoch: u8) -> EditEvent {
        EditEvent { kind: EditKind::Value, id, value: v, epoch }
    }
    fn begin(id: ParamId) -> EditEvent {
        EditEvent { kind: EditKind::Begin, id, value: 0.0, epoch: 0 }
    }
    fn end(id: ParamId) -> EditEvent {
        EditEvent { kind: EditKind::End, id, value: 0.0, epoch: 0 }
    }

    #[test]
    fn edit_events_cross_the_queue_exactly() {
        let q = EditQueue::new(4);
        for id in ParamId::ALL {
            for kind in [EditKind::Value, EditKind::Begin, EditKind::End] {
                for (k, v) in [0.1 + 0.2, -36.0, std::f64::consts::GOLDEN_RATIO, 0.0, 5e-324].iter().enumerate() {
                    let e = EditEvent { kind, id, value: *v, epoch: (k as u8 * 13 + id.index() as u8) % EDIT_EPOCHS as u8 };
                    assert!(q.push(e));
                    assert_eq!(q.peek(), Some(e));
                    let back = q.pop().unwrap();
                    assert_eq!(back, e);
                    assert_eq!(back.value.to_bits(), v.to_bits(), "bit exact");
                }
            }
        }
        assert_eq!(EditEvent::from_parts(0, 0), None, "an empty slot is not an event");
        assert_eq!(EditEvent::from_parts(1 << 32 | 3 << 8, 0), None);
        assert_eq!(EditEvent::from_parts(1 << 32 | 200, 0), None);
        assert_eq!(edit_epoch(EDIT_EPOCHS + 3), 3);
    }

    #[test]
    fn edit_age_orders_generations_across_the_wrap() {
        assert_eq!(edit_age(5, 5), EditAge::Current);
        assert_eq!(edit_age(4, 5), EditAge::Stale);
        assert_eq!(edit_age(6, 5), EditAge::Ahead);
        assert_eq!(edit_age(63, 0), EditAge::Stale);
        assert_eq!(edit_age(0, 63), EditAge::Ahead);
        assert_eq!(edit_age(31, 0), EditAge::Ahead);
        assert_eq!(edit_age(32, 0), EditAge::Stale);
    }

    #[test]
    fn queue_is_fifo_bounded_and_reports_full() {
        let q = EditQueue::new(8);
        assert_eq!(q.capacity(), 8);
        for i in 0..8 {
            assert!(q.push(value(ParamId::Rate, i as f64, 0)));
        }
        assert!(!q.push(value(ParamId::Rate, 99.0, 0)), "a full queue refuses, it does not overwrite");
        assert_eq!(q.peek(), q.peek(), "peek does not consume");
        for i in 0..8 {
            assert_eq!(q.pop().unwrap().value, i as f64);
        }
        assert!(q.pop().is_none() && q.is_empty());
    }

    #[test]
    fn queue_survives_a_real_producer_and_consumer() {
        let q = Arc::new(EditQueue::new(64));
        let total = 200_000usize;
        let producer = {
            let q = q.clone();
            std::thread::spawn(move || {
                for i in 0..total {
                    let e = value(ParamId::Width, i as f64, (i % 64) as u8);
                    while !q.push(e) {
                        std::thread::yield_now();
                    }
                }
            })
        };
        let mut got = 0usize;
        while got < total {
            if let Some(e) = q.pop() {
                assert_eq!(
                    (e.value, e.epoch, e.id, e.kind),
                    (got as f64, (got % 64) as u8, ParamId::Width, EditKind::Value),
                    "torn or reordered at {got}"
                );
                got += 1;
            } else {
                std::thread::yield_now();
            }
        }
        producer.join().unwrap();
        assert!(q.is_empty());
    }

    #[test]
    fn backlog_is_bounded_coalesces_values_and_never_breaks_a_gesture() {
        let mut b = EditBacklog::new(6);
        assert_eq!(b.push(begin(ParamId::Rate)), Pushed::Accepted);
        assert!(b.is_open(ParamId::Rate));
        // One slot is reserved for Ratio's End: 4 more values fit (1 + 4 + 1 reserved = 6).
        for i in 0..4 {
            assert_eq!(b.push(value(ParamId::Rate, i as f64, 0)), Pushed::Accepted);
        }
        assert_eq!(b.len(), 5);
        // Full: further values of the same parameter replace the newest one.
        assert_eq!(b.push(value(ParamId::Rate, 2.5, 0)), Pushed::Coalesced);
        assert_eq!(b.len(), 5);
        // A value of another parameter has nothing to replace.
        assert_eq!(b.push(value(ParamId::Width, 0.5, 0)), Pushed::Rejected);
        // A value of a newer generation does not overwrite an older one.
        assert_eq!(b.push(value(ParamId::Rate, 1.1, 1)), Pushed::Rejected);
        // No room for another gesture (it needs two slots).
        assert_eq!(b.push(begin(ParamId::Width)), Pushed::Rejected);
        assert!(!b.is_open(ParamId::Width));
        // ...so its End is dropped with it.
        assert_eq!(b.push(end(ParamId::Width)), Pushed::Rejected);
        // The End of the accepted gesture always fits.
        assert_eq!(b.push(end(ParamId::Rate)), Pushed::Accepted);
        assert_eq!(b.len(), 6);
        assert_eq!(b.rejected(), 4);
        // After the End, a late value may not be folded into the gesture.
        assert_eq!(b.push(value(ParamId::Rate, 3.0, 0)), Pushed::Rejected);
        let drained: Vec<EditEvent> = std::iter::from_fn(|| b.pop()).collect();
        assert_eq!(drained.len(), 6);
        assert_eq!((drained[0].kind, drained[5].kind), (EditKind::Begin, EditKind::End));
        assert_eq!(drained[4].value, 2.5, "the coalesced value is the newest");
        assert_eq!(drained[1..4].iter().map(|e| e.value).collect::<Vec<_>>(), vec![0.0, 1.0, 2.0], "order kept");
        // A second Begin of an open gesture is refused.
        assert_eq!(b.push(begin(ParamId::Rate)), Pushed::Accepted);
        assert_eq!(b.push(begin(ParamId::Rate)), Pushed::Rejected);
        assert_eq!(b.push(end(ParamId::Rate)), Pushed::Accepted);
        // With exactly one slot left a gesture does not start: its End would
        // have nowhere to go.
        let mut b = EditBacklog::new(6);
        for i in 0..5 {
            assert_eq!(b.push(value(ParamId::Projection, i as f64 / 10.0, 0)), Pushed::Accepted);
        }
        assert_eq!(b.push(begin(ParamId::Width)), Pushed::Rejected, "one free slot is not enough for Begin and End");
        assert_eq!(b.push(end(ParamId::Width)), Pushed::Rejected);
        assert_eq!(b.len(), 5);
        // However it is filled, the buffer never holds more than its capacity.
        let mut b = EditBacklog::new(8);
        let mut state = 9u32;
        for _ in 0..5_000 {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            let id = ParamId::ALL[(state >> 8) as usize % 5];
            let e = match (state >> 20) % 3 {
                0 => begin(id),
                1 => value(id, 0.5, 0),
                _ => end(id),
            };
            b.push(e);
            assert!(b.len() <= b.capacity(), "the backlog grew past its capacity");
        }
    }

    #[test]
    fn backlog_pumps_in_order_into_the_queue() {
        let mut b = EditBacklog::new(64);
        let q = EditQueue::new(4);
        for i in 0..10 {
            assert_eq!(b.push(value(ParamId::Projection, i as f64 / 10.0, 0)), Pushed::Accepted);
        }
        b.pump(&q);
        assert_eq!(b.len(), 6, "the queue took what it could hold");
        let mut seen = Vec::new();
        while !b.is_empty() || !q.is_empty() {
            while let Some(e) = q.pop() {
                seen.push(e.value);
            }
            b.pump(&q);
        }
        assert_eq!(seen, (0..10).map(|i| i as f64 / 10.0).collect::<Vec<_>>());
    }

    #[test]
    fn mailbox_delivers_whole_tagged_sets_once() {
        let mb = Arc::new(RestoreMailbox::default());
        let mut seen = 0;
        assert!(mb.take(&mut seen).is_none());
        let a = ParamValues::default().with(ParamId::Rate, 2.75);
        mb.post(&a, 41);
        assert_eq!(mb.take(&mut seen), Some((a, 41)));
        assert!(mb.take(&mut seen).is_none(), "delivered once");
        mb.post(&a, 42);
        let mut other = 0;
        mb.skip(&mut other);
        assert!(mb.take(&mut other).is_none(), "skip marks the current post as seen");
        assert_eq!(mb.take(&mut seen), Some((a, 42)));

        // A writer hammering alternate sets must never produce a mixed read.
        let all = |x: f64| ParamValues([x; PARAM_COUNT]);
        let writer = {
            let mb = mb.clone();
            std::thread::spawn(move || {
                for i in 0..50_000u32 {
                    mb.post(&all(if i % 2 == 0 { 0.25 } else { 0.75 }), i);
                }
            })
        };
        while !writer.is_finished() {
            if let Some((v, tag)) = mb.take(&mut seen) {
                assert!(v.0.iter().all(|x| *x == v.0[0]), "torn read");
                assert_eq!(v.0[0], if tag % 2 == 0 { 0.25 } else { 0.75 }, "the tag belongs to the same post");
            }
        }
        writer.join().unwrap();
    }

    fn numbered(n: u32) -> Meter {
        let f = n as f32;
        Meter {
            peak_l: 0.5,
            peak_r: 0.5,
            pre_peak: 0.5,
            protection: n,
            voices: n,
            residuals: n,
            capped_voices: n,
            traced_model: n,
            traced_mode: n,
            coefficient: f,
            hz: f,
            speed: f,
            sample_rate: f,
            solver_faults: n,
            output_faults: n,
            steals: n,
            residual_evictions: n,
            ledger_overflows: n,
            rejected_calls: n,
            malformed_events: n,
            note_ends_dropped: n,
            flush_ignored: n,
        }
    }

    #[test]
    fn every_meter_field_crosses_exactly() {
        let mut m = numbered(0);
        // A different value in every field: a swapped pair of words would show.
        let w = meter_words(&m);
        assert_eq!(w.len(), METER_WORDS);
        let mut k = 1.0f32;
        for f in [&mut m.peak_l, &mut m.peak_r, &mut m.pre_peak, &mut m.coefficient, &mut m.hz, &mut m.speed, &mut m.sample_rate] {
            *f = k;
            k += 1.25;
        }
        let mut n = 100u32;
        for f in [
            &mut m.protection,
            &mut m.voices,
            &mut m.residuals,
            &mut m.capped_voices,
            &mut m.traced_model,
            &mut m.traced_mode,
            &mut m.solver_faults,
            &mut m.output_faults,
            &mut m.steals,
            &mut m.residual_evictions,
            &mut m.ledger_overflows,
            &mut m.rejected_calls,
            &mut m.malformed_events,
            &mut m.note_ends_dropped,
            &mut m.flush_ignored,
        ] {
            *f = n;
            n += 7;
        }
        assert_eq!(meter_from(&meter_words(&m)), m);
        let shared = SharedMeter::default();
        shared.publish(&m);
        assert_eq!(shared.take().unwrap().0, m);
    }

    /// Everything but the peaks is one block's worth, however the reader
    /// and the audio thread interleave.
    #[test]
    fn a_meter_reading_never_mixes_two_blocks() {
        let meter = Arc::new(SharedMeter::default());
        let stop = Arc::new(AtomicBool::new(false));
        let writer = {
            let (meter, stop) = (meter.clone(), stop.clone());
            std::thread::spawn(move || {
                let mut n = 0u32;
                while !stop.load(Ordering::Relaxed) {
                    n = n.wrapping_add(1) % 1_000_000;
                    meter.publish(&numbered(n));
                    // An audio thread publishes once per block, not in a
                    // tight loop: leave gaps, far shorter than a block.
                    for _ in 0..200 {
                        std::hint::spin_loop();
                    }
                }
            })
        };
        let mut mixed = 0u32;
        let mut distinct = std::collections::BTreeSet::new();
        let started = std::time::Instant::now();
        let mut last = 0;
        // Keep the original observation window, but allow enough time for
        // both threads to be scheduled when they share a CPU.
        loop {
            let elapsed = started.elapsed();
            if elapsed >= std::time::Duration::from_secs(10) || (elapsed >= std::time::Duration::from_millis(400) && distinct.len() > 100) {
                break;
            }
            let Some((m, seq)) = meter.take() else {
                std::thread::yield_now();
                continue;
            };
            if seq == last {
                std::thread::yield_now();
                continue;
            }
            last = seq;
            distinct.insert(m.voices);
            let want = Meter { peak_l: m.peak_l, peak_r: m.peak_r, pre_peak: m.pre_peak, ..numbered(m.voices) };
            mixed += u32::from(m != want);
        }
        stop.store(true, Ordering::Relaxed);
        writer.join().unwrap();
        assert!(distinct.len() > 100, "the two threads did not overlap: {} readings", distinct.len());
        assert_eq!(mixed, 0, "{mixed} readings mixed two blocks");
    }

    #[test]
    fn shared_params_and_meter() {
        let p = SharedParams::default();
        p.set(ParamId::Rate, 1.5);
        assert_eq!(p.get(ParamId::Rate), 1.5);
        // A conditional write only lands on the value it expects.
        assert!(!p.replace_if(ParamId::Rate, 2.9, 2.0), "someone else wrote 1.5 meanwhile");
        assert_eq!(p.get(ParamId::Rate), 1.5);
        assert!(p.replace_if(ParamId::Rate, 1.5, 2.0));
        assert_eq!(p.get(ParamId::Rate), 2.0);
        p.set_all(&ParamValues::default());
        assert_eq!(p.snapshot(), ParamValues::default());

        let m = SharedMeter::default();
        m.publish(&Meter { peak_l: 0.5, pre_peak: 0.9, voices: 3, hz: 440.0, ..Default::default() });
        m.publish(&Meter { peak_l: 0.2, peak_r: 0.7, voices: 2, steals: 4, hz: 220.0, ..Default::default() });
        let (got, seq) = m.take().unwrap();
        assert_eq!((got.peak_l, got.peak_r, got.pre_peak), (0.5, 0.7, 0.9), "peaks accumulate");
        assert_eq!((got.voices, got.steals, got.hz, seq), (2, 4, 220.0, 2), "the rest is the latest");
        let (again, seq2) = m.take().unwrap();
        assert_eq!((again.peak_l, again.pre_peak, again.voices, seq2), (0.0, 0.0, 2, 2));
        // A publish that is in progress (the audio thread lost the processor
        // half way): there is no complete reading, and the peaks wait.
        m.publish(&Meter { peak_l: 0.4, voices: 7, ..Default::default() });
        m.guard.fetch_add(1, Ordering::AcqRel);
        assert!(m.take().is_none(), "a half-written set is not a reading");
        m.guard.fetch_add(1, Ordering::AcqRel);
        let (later, _) = m.take().unwrap();
        assert_eq!((later.peak_l, later.voices), (0.4, 7));
    }

    #[test]
    fn ring_is_fifo_bounded_lossy_and_survives_two_threads() {
        let r = SpscRing::<2>::new(8);
        assert_eq!(r.capacity(), 8);
        for i in 0..8u64 {
            assert!(r.push([i, !i]));
        }
        assert!(!r.push([99, 99]), "a full ring refuses, it does not overwrite");
        for i in 0..8u64 {
            assert_eq!(r.pop(), Some([i, !i]));
        }
        assert!(r.pop().is_none() && r.is_empty());
        let r = Arc::new(SpscRing::<2>::new(64));
        let total = 200_000u64;
        let producer = {
            let r = r.clone();
            std::thread::spawn(move || {
                for i in 0..total {
                    while !r.push([i, i.wrapping_mul(0x9E37_79B9_7F4A_7C15)]) {
                        std::thread::yield_now();
                    }
                }
            })
        };
        let mut got = 0u64;
        while got < total {
            if let Some([a, b]) = r.pop() {
                assert_eq!((a, b), (got, got.wrapping_mul(0x9E37_79B9_7F4A_7C15)), "torn or reordered at {got}");
                got += 1;
            } else {
                std::thread::yield_now();
            }
        }
        producer.join().unwrap();
    }

    #[test]
    fn a_loss_is_marked_on_the_first_record_that_gets_through() {
        use crate::engine::{Engine, PrepareSpec};
        use crate::midi::{EventBuffer, EventKind, Origin};
        let mut e = Engine::new(PrepareSpec { sample_rate: 48_000.0, max_block: 2048 }, &ParamValues::default()).unwrap();
        let mut events = EventBuffer::new();
        events.push(0, EventKind::NoteOn { origin: Origin::Midi, channel: 0, key: 60, note_id: -1, velocity: 1.0 });
        let t = Telemetry::default();
        t.set_enabled(true);
        let (mut l, mut r) = (vec![0.0f32; 2048], vec![0.0f32; 2048]);
        // Nobody reads: the rings fill and records are lost.
        while t.dropped().0 == 0 || t.dropped().1 == 0 {
            e.process(&events, &mut l, &mut r);
            events.clear();
            t.publish(&e);
        }
        // What is in the rings is one unbroken run: no marker in it.
        let (mut points, mut frames, mut marks) = (0, 0, 0);
        t.drain_trajectory(|p| {
            points += 1;
            marks += u32::from(p.after_gap);
        });
        t.drain_scope(|a, _| {
            frames += 1;
            marks += u32::from(a.is_nan());
        });
        assert_eq!((points, frames, marks), (TRAJECTORY_RING, SCOPE_RING, 0));
        // The next call's records are the first after the loss: exactly one marker each, at the front.
        e.process(&events, &mut l, &mut r);
        t.publish(&e);
        let mut flags = Vec::new();
        t.drain_trajectory(|p| flags.push(p.after_gap));
        assert!(flags[0] && flags[1..].iter().all(|f| !f), "{flags:?}");
        let mut scope = Vec::new();
        t.drain_scope(|a, b| scope.push((a, b)));
        assert!(scope[0].0.is_nan() && scope[0].1.is_nan() && scope[1..].iter().all(|f| f.0.is_finite() && f.1.is_finite()));
        assert_eq!(scope.len(), 2048 + 1, "the marker and every frame of the call");
        assert_eq!((scope[1].0, scope[2048].0), (l[0], l[2047]));
        // And then nothing is marked again.
        e.process(&events, &mut l, &mut r);
        t.publish(&e);
        t.drain_trajectory(|p| assert!(!p.after_gap));
        t.drain_scope(|a, _| assert!(a.is_finite()));
    }

    #[test]
    fn trajectory_points_cross_the_ring_exactly() {
        for (i, model) in [0u8, 1, 2].iter().enumerate() {
            let p = TrajectoryPoint {
                x: -12.5 + i as f32,
                y: 1.0e-3,
                z: 44.25,
                serial: 0x00AB_CDEF,
                model: *model,
                capped: i == 1,
                after_gap: i == 2,
            };
            assert_eq!(trajectory_from(trajectory_words(&p)), p);
        }
        // Only the low 24 bits of the serial travel: enough to tell notes apart.
        let p = TrajectoryPoint { serial: 0x12AB_CDEF, ..Default::default() };
        assert_eq!(trajectory_from(trajectory_words(&p)).serial, 0x00AB_CDEF);
    }
}
