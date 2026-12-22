//! Format-independent performance events, MIDI 1.0 decoding, and the bounded
//! per-block event buffer the adapters fill.
//!
//! The adapters translate CLAP and VST3 events into [`EventKind`]; the note
//! and controller logic itself lives in [`crate::voice`] and exists once.

use crate::params::ParamId;

/// MIDI channels.
pub const CHANNELS: usize = 16;
/// Events admitted per processing call, automation included. A call that
/// carries more is rejected as a whole (see `Engine::process`).
pub const MAX_EVENTS: usize = 4096;
/// Pitch-bend range in semitones, fixed (no RPN negotiation).
pub const BEND_RANGE: f64 = 2.0;

/// Wildcard or "not provided" for a channel, key or note ID.
pub const ANY: i32 = -1;

/// Which protocol dialect a note came from. A key-up only ever ends a note
/// of its own dialect: MIDI note-offs pair with MIDI note-ons, native
/// note-offs with native note-ons.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Origin {
    /// A MIDI 1.0 channel message (CLAP MIDI events).
    Midi = 0,
    /// A native note event (CLAP note events, VST3 note events).
    Native = 1,
}

/// Address of the notes an off or choke applies to. `-1` in `channel` or
/// `key` matches every channel or key; `-1` in `note_id` means "no ID".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NoteAddr {
    pub channel: i16,
    pub key: i16,
    pub note_id: i32,
}

impl NoteAddr {
    /// Channel and key, no note ID (MIDI 1.0).
    pub const fn key(channel: u8, key: u8) -> NoteAddr {
        NoteAddr { channel: channel as i16, key: key as i16, note_id: ANY }
    }

    /// Everything.
    pub const ALL: NoteAddr = NoteAddr { channel: -1, key: -1, note_id: ANY };

    /// Checked constructor for protocol values: `None` unless each field is
    /// a valid value or the wildcard `-1`.
    pub fn checked(channel: i32, key: i32, note_id: i32) -> Option<NoteAddr> {
        let channel_ok = channel == ANY || (0..CHANNELS as i32).contains(&channel);
        let key_ok = key == ANY || (0..128).contains(&key);
        (channel_ok && key_ok && note_id >= ANY).then_some(NoteAddr { channel: channel as i16, key: key as i16, note_id })
    }

    /// `true` if each field is a valid value or the wildcard.
    #[inline]
    pub fn is_valid(&self) -> bool {
        (ANY as i16..CHANNELS as i16).contains(&self.channel) && (ANY as i16..128).contains(&self.key) && self.note_id >= ANY
    }

    /// `true` when both channel and key are given: the address of one key.
    #[inline]
    pub fn is_one_key(&self) -> bool {
        self.channel >= 0 && self.key >= 0
    }

    /// `true` if a note on `channel`/`key` with `note_id` falls under this address.
    #[inline]
    pub fn matches(&self, channel: u8, key: u8, note_id: i32) -> bool {
        (self.channel < 0 || self.channel == channel as i16)
            && (self.key < 0 || self.key == key as i16)
            && (self.note_id < 0 || self.note_id == note_id)
    }
}

/// One performance or automation event.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EventKind {
    /// A key goes down. `note_id` is `-1` when the protocol gave none.
    /// `velocity` is `0..=1`; zero is a valid (silent-level) note-on here,
    /// the MIDI 1.0 "velocity 0 means off" rule is applied in [`decode_midi1`].
    NoteOn { origin: Origin, channel: u8, key: u8, note_id: i32, velocity: f32 },
    /// A key goes up (subject to the sustain pedal).
    NoteOff { origin: Origin, addr: NoteAddr },
    /// Silence the addressed notes at once, pedal or not, whatever their origin.
    NoteChoke { addr: NoteAddr },
    /// Host automation of a patch parameter, plain units.
    Param { id: ParamId, plain: f64 },
    /// Channel pitch bend, `-1..=1` of ±2 semitones.
    PitchBend { channel: u8, value: f32 },
    /// Sustain pedal (CC64 >= 64 is down).
    Sustain { channel: u8, down: bool },
    /// CC123: every note of the channel is released, pedal-held ones too,
    /// and the channel's pedal is lifted.
    AllNotesOff { channel: u8 },
    /// CC120: silence the channel at once.
    AllSoundOff { channel: u8 },
    /// CC121: bend to centre, pedal up (releasing what it held).
    ResetControllers { channel: u8 },
}

impl EventKind {
    /// `true` if the engine admits this event: channels below 16, keys below
    /// 128, note IDs of `-1` or more, finite velocity and bend. The checked
    /// constructors only build such events; the engine checks again and
    /// counts what fails (an event built by hand, a corrupted one).
    #[inline]
    pub fn is_well_formed(&self) -> bool {
        let channel_ok = |c: u8| (c as usize) < CHANNELS;
        match *self {
            EventKind::NoteOn { channel, key, note_id, velocity, .. } => {
                channel_ok(channel) && key < 128 && note_id >= ANY && velocity.is_finite()
            }
            EventKind::NoteOff { addr, .. } | EventKind::NoteChoke { addr } => addr.is_valid(),
            EventKind::Param { .. } => true,
            EventKind::PitchBend { channel, value } => channel_ok(channel) && value.is_finite(),
            EventKind::Sustain { channel, .. }
            | EventKind::AllNotesOff { channel }
            | EventKind::AllSoundOff { channel }
            | EventKind::ResetControllers { channel } => channel_ok(channel),
        }
    }

    /// Checked native note-on from protocol values: `None` for an
    /// out-of-range channel or key, an invalid note ID or a non-finite
    /// velocity. A finite velocity outside `0..=1` is clamped.
    pub fn note_on(channel: i32, key: i32, note_id: i32, velocity: f64) -> Option<EventKind> {
        if !(0..CHANNELS as i32).contains(&channel) || !(0..128).contains(&key) || note_id < ANY || !velocity.is_finite() {
            return None;
        }
        Some(EventKind::NoteOn {
            origin: Origin::Native,
            channel: channel as u8,
            key: key as u8,
            note_id,
            velocity: velocity.clamp(0.0, 1.0) as f32,
        })
    }

    /// Checked native note-off; wildcards allowed.
    pub fn note_off(channel: i32, key: i32, note_id: i32) -> Option<EventKind> {
        NoteAddr::checked(channel, key, note_id).map(|addr| EventKind::NoteOff { origin: Origin::Native, addr })
    }

    /// Checked choke; wildcards allowed.
    pub fn note_choke(channel: i32, key: i32, note_id: i32) -> Option<EventKind> {
        NoteAddr::checked(channel, key, note_id).map(|addr| EventKind::NoteChoke { addr })
    }

    /// Checked automation: `None` for a non-finite value (ignored, TDD §5).
    pub fn param(id: ParamId, plain: f64) -> Option<EventKind> {
        plain.is_finite().then_some(EventKind::Param { id, plain })
    }

    /// Checked pitch bend: `value` in `-1..=1` (clamped), `None` if not finite.
    pub fn pitch_bend(channel: i32, value: f64) -> Option<EventKind> {
        ((0..CHANNELS as i32).contains(&channel) && value.is_finite())
            .then(|| EventKind::PitchBend { channel: channel as u8, value: value.clamp(-1.0, 1.0) as f32 })
    }

    /// `true` for automation, `false` for performance events.
    #[inline]
    pub fn is_param(&self) -> bool {
        matches!(self, EventKind::Param { .. })
    }
}

/// An event with its sample offset inside the block.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimedEvent {
    pub offset: u32,
    pub kind: EventKind,
}

/// Decodes one MIDI 1.0 channel message. Supported: note on (velocity 0 is
/// a note-off), note off, pitch bend (14 bit, ±2 semitones), CC64 sustain,
/// CC120, CC121, CC123. Everything else (aftertouch, program change, other
/// controllers, system messages) returns `None` and is ignored by design.
pub fn decode_midi1(data: [u8; 3]) -> Option<EventKind> {
    let status = data[0];
    if status < 0x80 || status >= 0xF0 {
        return None;
    }
    let channel = status & 0x0F;
    // Data bytes have the top bit clear; a set bit is a malformed message.
    let (d1, d2) = (data[1], data[2]);
    if d1 > 127 || d2 > 127 {
        return None;
    }
    match status & 0xF0 {
        0x90 if d2 > 0 => Some(EventKind::NoteOn { origin: Origin::Midi, channel, key: d1, note_id: ANY, velocity: d2 as f32 / 127.0 }),
        0x90 | 0x80 => Some(EventKind::NoteOff { origin: Origin::Midi, addr: NoteAddr::key(channel, d1) }),
        0xE0 => {
            let raw = ((d2 as i32) << 7 | d1 as i32) - 8192;
            // 8191 steps up, 8192 down: both ends reach exactly ±1.
            let value = if raw >= 0 { raw as f32 / 8191.0 } else { raw as f32 / 8192.0 };
            Some(EventKind::PitchBend { channel, value })
        }
        0xB0 => match d1 {
            64 => Some(EventKind::Sustain { channel, down: d2 >= 64 }),
            120 => Some(EventKind::AllSoundOff { channel }),
            121 => Some(EventKind::ResetControllers { channel }),
            123 => Some(EventKind::AllNotesOff { channel }),
            _ => None,
        },
        _ => None,
    }
}

/// Tie rank of a note event in [`EventBuffer::push_ranked`]: after every
/// parameter and controller at the same offset.
pub const RANK_NOTE: u32 = u32::MAX;

/// The events of one processing call, in a buffer of fixed capacity
/// [`MAX_EVENTS`].
///
/// Adapters fill it on the audio thread; nothing here allocates after
/// [`EventBuffer::new`]. Pushing more than the capacity does not grow the
/// buffer: the call is marked as overflowed, and the engine then rejects it
/// as a whole (TDD §6.2).
#[derive(Debug)]
pub struct EventBuffer {
    events: Vec<TimedEvent>,
    /// `(rank, push index)` of each event, for [`sort`](Self::sort).
    order: Vec<(u32, u32)>,
    /// Scratch for [`sort`](Self::sort).
    perm: Vec<u32>,
    scratch: Vec<TimedEvent>,
    overflowed: bool,
    malformed: u32,
}

impl Default for EventBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl EventBuffer {
    /// Allocates the buffer. Not for the audio thread.
    pub fn new() -> EventBuffer {
        EventBuffer {
            events: Vec::with_capacity(MAX_EVENTS),
            order: Vec::with_capacity(MAX_EVENTS),
            perm: Vec::with_capacity(MAX_EVENTS),
            scratch: Vec::with_capacity(MAX_EVENTS),
            overflowed: false,
            malformed: 0,
        }
    }

    /// Empties the buffer for the next call. No allocation or deallocation.
    #[inline]
    pub fn clear(&mut self) {
        self.events.clear();
        self.order.clear();
        self.overflowed = false;
        self.malformed = 0;
    }

    /// Adds an event in host order. Never allocates; beyond [`MAX_EVENTS`]
    /// the call becomes an overflow.
    #[inline]
    pub fn push(&mut self, offset: u32, kind: EventKind) {
        self.push_ranked(offset, 0, kind);
    }

    /// Adds an event with a tie rank for [`sort`](Self::sort): among events
    /// at one offset, lower ranks come first and equal ranks keep push order.
    #[inline]
    pub fn push_ranked(&mut self, offset: u32, rank: u32, kind: EventKind) {
        if self.events.len() < MAX_EVENTS {
            self.order.push((rank, self.events.len() as u32));
            self.events.push(TimedEvent { offset, kind });
        } else {
            self.overflowed = true;
        }
    }

    /// Adds the result of a checked constructor; `None` (a malformed
    /// protocol event) is counted and dropped.
    #[inline]
    pub fn push_checked(&mut self, offset: u32, kind: Option<EventKind>) {
        match kind {
            Some(kind) => self.push(offset, kind),
            None => self.count_malformed(),
        }
    }

    /// Counts one malformed protocol event that could not be represented.
    #[inline]
    pub fn count_malformed(&mut self) {
        self.malformed = self.malformed.saturating_add(1);
    }

    /// Marks the call as over budget (the adapter saw more input than it may traverse).
    #[inline]
    pub fn mark_overflowed(&mut self) {
        self.overflowed = true;
    }

    /// Orders the events by `(offset, rank, push order)`. For protocols that
    /// deliver several streams (VST3: one queue per parameter plus the event
    /// list). In place, in memory allocated by [`EventBuffer::new`]: an
    /// unstable sort over keys that are all distinct, which is therefore
    /// deterministic.
    pub fn sort(&mut self) {
        let n = self.events.len();
        let key = |events: &[TimedEvent], order: &[(u32, u32)], i: usize| (events[i].offset, order[i].0, order[i].1);
        // Already ordered is the common case and costs one pass.
        if (1..n).all(|i| key(&self.events, &self.order, i - 1) <= key(&self.events, &self.order, i)) {
            return;
        }
        self.perm.clear();
        self.perm.extend(0..n as u32);
        let (events, order) = (&self.events, &self.order);
        self.perm.sort_unstable_by_key(|i| key(events, order, *i as usize));
        self.scratch.clear();
        self.scratch.extend(self.perm.iter().map(|i| self.events[*i as usize]));
        std::mem::swap(&mut self.events, &mut self.scratch);
        // The events are final; ranks are not needed again until the next clear.
        for (i, o) in self.order.iter_mut().enumerate() {
            *o = (0, i as u32);
        }
    }

    #[inline]
    pub fn events(&self) -> &[TimedEvent] {
        &self.events
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.events.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    /// `true` if more than [`MAX_EVENTS`] events were pushed.
    #[inline]
    pub fn overflowed(&self) -> bool {
        self.overflowed
    }

    /// Malformed protocol events dropped while filling.
    #[inline]
    pub fn malformed(&self) -> u32 {
        self.malformed
    }

    /// Capacities of the internal buffers (a test hook: they never change).
    #[doc(hidden)]
    pub fn capacities(&self) -> [usize; 4] {
        [self.events.capacity(), self.order.capacity(), self.perm.capacity(), self.scratch.capacity()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn midi1_notes_follow_the_velocity_zero_rule() {
        assert_eq!(
            decode_midi1([0x90, 60, 127]),
            Some(EventKind::NoteOn { origin: Origin::Midi, channel: 0, key: 60, note_id: ANY, velocity: 1.0 })
        );
        assert_eq!(
            decode_midi1([0x93, 61, 1]),
            Some(EventKind::NoteOn { origin: Origin::Midi, channel: 3, key: 61, note_id: ANY, velocity: 1.0 / 127.0 })
        );
        assert_eq!(
            decode_midi1([0x9F, 62, 0]),
            Some(EventKind::NoteOff { origin: Origin::Midi, addr: NoteAddr::key(15, 62) }),
            "note-on velocity 0 is a note-off"
        );
        assert_eq!(decode_midi1([0x82, 63, 99]), Some(EventKind::NoteOff { origin: Origin::Midi, addr: NoteAddr::key(2, 63) }));
    }

    #[test]
    fn midi1_controllers_and_bend() {
        assert_eq!(decode_midi1([0xB1, 64, 63]), Some(EventKind::Sustain { channel: 1, down: false }));
        assert_eq!(decode_midi1([0xB1, 64, 64]), Some(EventKind::Sustain { channel: 1, down: true }));
        assert_eq!(decode_midi1([0xB1, 64, 127]), Some(EventKind::Sustain { channel: 1, down: true }));
        assert_eq!(decode_midi1([0xB2, 120, 0]), Some(EventKind::AllSoundOff { channel: 2 }));
        assert_eq!(decode_midi1([0xB2, 121, 0]), Some(EventKind::ResetControllers { channel: 2 }));
        assert_eq!(decode_midi1([0xB2, 123, 0]), Some(EventKind::AllNotesOff { channel: 2 }));
        assert_eq!(decode_midi1([0xE0, 0x00, 0x40]), Some(EventKind::PitchBend { channel: 0, value: 0.0 }));
        assert_eq!(decode_midi1([0xE5, 0x7F, 0x7F]), Some(EventKind::PitchBend { channel: 5, value: 1.0 }));
        assert_eq!(decode_midi1([0xE5, 0x00, 0x00]), Some(EventKind::PitchBend { channel: 5, value: -1.0 }));
    }

    #[test]
    fn unsupported_and_malformed_midi_is_ignored() {
        for data in [
            [0xB0, 1, 64],     // mod wheel
            [0xB0, 7, 100],    // volume
            [0xC0, 5, 0],      // program change
            [0xD0, 64, 0],     // channel pressure
            [0xA0, 60, 64],    // poly pressure
            [0xF8, 0, 0],      // clock
            [0xF0, 1, 2],      // sysex start
            [0x45, 60, 100],   // not a status byte
            [0x90, 0x80, 100], // data byte with the top bit set
            [0x90, 60, 0xFF],
            [0xE0, 0xFF, 0],
        ] {
            assert_eq!(decode_midi1(data), None, "{data:02X?}");
        }
    }

    #[test]
    fn checked_constructors_reject_malformed_protocol_values() {
        assert!(EventKind::note_on(0, 60, -1, 0.5).is_some());
        assert_eq!(
            EventKind::note_on(0, 60, 7, 3.0),
            Some(EventKind::NoteOn { origin: Origin::Native, channel: 0, key: 60, note_id: 7, velocity: 1.0 })
        );
        assert_eq!(
            EventKind::note_on(0, 60, 7, -3.0),
            Some(EventKind::NoteOn { origin: Origin::Native, channel: 0, key: 60, note_id: 7, velocity: 0.0 })
        );
        for (c, k, id, v) in [(16, 60, -1, 0.5), (-1, 60, -1, 0.5), (0, 128, -1, 0.5), (0, -1, -1, 0.5), (0, 60, -2, 0.5)] {
            assert_eq!(EventKind::note_on(c, k, id, v), None, "{c} {k} {id}");
        }
        assert_eq!(EventKind::note_on(0, 60, -1, f64::NAN), None);
        assert_eq!(EventKind::note_on(0, 60, -1, f64::INFINITY), None);
        assert!(EventKind::note_off(-1, -1, -1).is_some(), "wildcards are valid for off");
        assert!(EventKind::note_off(3, -1, 9).is_some());
        assert_eq!(EventKind::note_off(16, 60, -1), None);
        assert_eq!(EventKind::note_off(0, 128, -1), None);
        assert_eq!(EventKind::note_choke(0, 60, -2), None);
        assert_eq!(EventKind::param(ParamId::Rate, f64::NAN), None);
        assert!(EventKind::param(ParamId::Rate, 99.0).is_some(), "finite out-of-range automation is clamped later, not dropped");
        assert_eq!(EventKind::pitch_bend(0, 5.0), Some(EventKind::PitchBend { channel: 0, value: 1.0 }));
        assert_eq!(EventKind::pitch_bend(16, 0.0), None);
        assert_eq!(EventKind::pitch_bend(0, f64::NAN), None);
        // Hand-built events are checked again by the engine.
        assert!(!EventKind::NoteOn { origin: Origin::Midi, channel: 16, key: 1, note_id: -1, velocity: 1.0 }.is_well_formed());
        assert!(!EventKind::NoteOn { origin: Origin::Midi, channel: 0, key: 200, note_id: -1, velocity: 1.0 }.is_well_formed());
        assert!(!EventKind::NoteOn { origin: Origin::Midi, channel: 0, key: 1, note_id: -1, velocity: f32::NAN }.is_well_formed());
        assert!(!EventKind::NoteOff { origin: Origin::Midi, addr: NoteAddr { channel: 99, key: 1, note_id: -1 } }.is_well_formed());
        assert!(!EventKind::Sustain { channel: 16, down: true }.is_well_formed());
    }

    #[test]
    fn address_matching_honours_wildcards() {
        let one = NoteAddr::key(2, 60);
        assert!(one.is_one_key());
        assert!(one.matches(2, 60, 5) && one.matches(2, 60, -1));
        assert!(!one.matches(3, 60, 5) && !one.matches(2, 61, 5));
        let by_id = NoteAddr::checked(-1, -1, 9).unwrap();
        assert!(!by_id.is_one_key());
        assert!(by_id.matches(0, 1, 9) && by_id.matches(15, 127, 9) && !by_id.matches(0, 1, 8) && !by_id.matches(0, 1, -1));
        let channel = NoteAddr::checked(4, -1, -1).unwrap();
        assert!(channel.matches(4, 0, 3) && !channel.matches(5, 0, 3));
        assert!(NoteAddr::ALL.matches(7, 7, 7) && NoteAddr::ALL.is_valid());
    }

    #[test]
    fn buffer_is_bounded_and_an_overflow_is_flagged_not_grown() {
        let mut b = EventBuffer::new();
        let capacities = b.capacities();
        for i in 0..MAX_EVENTS {
            b.push(i as u32 % 64, EventKind::Param { id: ParamId::Rate, plain: 1.5 });
        }
        assert!(!b.overflowed() && b.len() == MAX_EVENTS);
        b.push(3, EventKind::Param { id: ParamId::Width, plain: 0.25 });
        assert!(b.overflowed());
        assert_eq!(b.len(), MAX_EVENTS, "nothing is stored past the limit");
        b.sort();
        assert_eq!(b.capacities(), capacities, "the buffer never grows");
        b.push_checked(0, None);
        b.count_malformed();
        assert_eq!(b.malformed(), 2);
        b.clear();
        assert!(b.is_empty() && !b.overflowed() && b.malformed() == 0);
        b.mark_overflowed();
        assert!(b.overflowed());
        assert_eq!(b.capacities(), capacities);
    }

    #[test]
    fn sorting_orders_by_offset_then_rank_then_push_order() {
        let mut b = EventBuffer::new();
        let note = |k: u8| EventKind::NoteOn { origin: Origin::Native, channel: 0, key: k, note_id: ANY, velocity: 1.0 };
        let param = |id: ParamId| EventKind::Param { id, plain: 0.5 };
        // A VST3-shaped block: notes first in push order, then queues in an arbitrary order.
        b.push_ranked(5, RANK_NOTE, note(1));
        b.push_ranked(5, RANK_NOTE, note(2));
        b.push_ranked(0, RANK_NOTE, note(3));
        b.push_ranked(5, ParamId::Width.id(), param(ParamId::Width));
        b.push_ranked(5, ParamId::Rate.id(), param(ParamId::Rate));
        b.push_ranked(5, 1000, EventKind::Sustain { channel: 0, down: true });
        b.push_ranked(9, ParamId::Rate.id(), param(ParamId::Rate));
        b.push_ranked(5, ParamId::Rate.id(), EventKind::Param { id: ParamId::Rate, plain: 0.75 });
        b.sort();
        let got: Vec<(u32, EventKind)> = b.events().iter().map(|e| (e.offset, e.kind)).collect();
        assert_eq!(
            got,
            vec![
                (0, note(3)),
                (5, param(ParamId::Rate)),
                (5, EventKind::Param { id: ParamId::Rate, plain: 0.75 }),
                (5, param(ParamId::Width)),
                (5, EventKind::Sustain { channel: 0, down: true }),
                (5, note(1)),
                (5, note(2)),
                (9, param(ParamId::Rate)),
            ]
        );
        // A full buffer of interleaved streams: equal to the standard library's stable sort, without allocating.
        let mut b = EventBuffer::new();
        let capacities = b.capacities();
        let mut state = 12345u32;
        let mut want = Vec::new();
        for i in 0..MAX_EVENTS {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            let (offset, rank) = ((state >> 20) % 8192, (state >> 8) % 5);
            b.push_ranked(offset, rank, note((i % 128) as u8));
            want.push((offset, rank, note((i % 128) as u8)));
        }
        want.sort_by_key(|e| (e.0, e.1));
        b.sort();
        assert!(b.events().iter().zip(want.iter()).all(|(e, w)| (e.offset, e.kind) == (w.0, w.2)));
        assert_eq!(b.capacities(), capacities, "sorting never grows a buffer");
        // Sorting an already sorted or empty buffer changes nothing.
        let before = b.events().to_vec();
        b.sort();
        assert_eq!(b.events(), &before[..]);
        b.clear();
        b.sort();
        assert!(b.is_empty());
    }
}
