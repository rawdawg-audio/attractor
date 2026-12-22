# ADR 0005 — State, event and thread contract

Status: accepted for the core; the adapter rules are requirements on code that is not written yet · 2026-12-22
Contract: TDD §5, §6, §7, §9, §10. Code: `crates/core/src/{midi,voice,engine,rt,state}.rs`.

## Event model

Adapters translate protocol events into `at_core::midi::EventKind`; the note and controller logic exists once, in
`voice.rs` and `engine.rs`.

| Event | Meaning |
|---|---|
| `NoteOn { origin, channel, key, note_id, velocity }` | a key goes down; `note_id` is −1 when the protocol gave none; velocity 0…1 (0 is a valid, silent-level note-on here) |
| `NoteOff { origin, addr }` | a key goes up, subject to the pedal; `addr` may hold wildcards (−1) |
| `NoteChoke { addr }` | silence the addressed notes at once, whatever their origin |
| `Param { id, plain }` | automation of a patch parameter in plain units |
| `PitchBend { channel, value }` | −1…1 of ±2 semitones |
| `Sustain { channel, down }` | CC64 (≥ 64 is down) |
| `AllNotesOff { channel }` | CC123 |
| `AllSoundOff { channel }` | CC120 |
| `ResetControllers { channel }` | CC121 |

`origin` is `Midi` (a MIDI 1.0 channel message: CLAP MIDI events) or `Native` (CLAP note events, VST3 note events).
`decode_midi1` applies the MIDI rule "note-on with velocity 0 is a note-off" and ignores everything it does not
support (aftertouch, program change, other controllers, system messages). The checked constructors refuse
out-of-range channels and keys, note IDs below −1 and non-finite values; the engine checks every event again
(`is_well_formed`) and counts what fails.

## Admission (TDD §6.2)

`EventBuffer` holds at most **4096** events per call in memory allocated once; pushing more sets its overflow flag
and stores nothing further. `Engine::process(events, left, right)` decides about the whole call before anything is
applied. The call is **rejected** if

* the buffer overflowed (or the adapter marked it over budget because the host offered more input than it may
  traverse), or
* an event's offset is smaller than its predecessor's, or
* an event's offset is beyond the block length (`offset > frames`). An offset **equal** to the block length is
  admitted: it is the first frame of the next call, and the event is applied after this call's last frame, which
  is bit-identical to sending it as offset 0 of the next call (`at05_events`). Ended notes it causes are stamped at
  the block's last frame. (Until the code review of 2026-12-22 this case was rejected too; some hosts stamp
  end-of-block events this way.)

A rejected call fails closed (ADR 0002): no event of it is applied, automation included; every voice and residual
ends and is reported; ledger, pedals and bends are cleared; the decimator is cleared; the output is exact silence;
`rejected_calls` counts it. The next valid call plays normally. This is deliberately stricter than clamping a bad
offset to the block: an out-of-order or out-of-range timeline cannot be played sample-accurately, and guessing
would make the output depend on the guess. Malformed *individual* events in a valid call are dropped and counted
and do not reject it.

In an admitted call every event is applied before the frame at its offset (before both internal ticks of that
frame), in buffer order for equal offsets. A continuous parameter change starts its smoother's move at that frame.

**Zero frames.** A call with no frames is a parameter flush: its `Param` events are applied in order, every other
event in it is ignored (no note mutation) and counted in `Meter::flush_ignored`, no time passes, and the values are in effect for the next rendered frame
and for state queries. An overflowed zero-frame call is rejected like any other.

**Controls while idle.** The smoothers run on every tick, whether or not anything sounds: a change starts its glide
at the frame it arrives at (TDD §5), and a note that starts a few milliseconds later hears the rest of that glide.
An engine is *idle* (`Engine::is_idle`, the condition for CLAP sleep and for skipping work) only when nothing sounds,
the decimator has drained **and** every smoothed control and bend has reached its target; from then on its state does
not change until an event arrives, so how long it idled, or whether the host stopped calling it, cannot change what
the next note sounds like. An earlier draft of the engine snapped controls to their targets while nothing sounded;
that was replaced because it contradicted TDD §5.

**Block length.** The engine keeps no per-block scratch; a call of any length is processed like any other. The
`max_block` of `PrepareSpec` is what the host announced and is not a limit.

## Tie order at one offset

* **CLAP** delivers one ordered list. It is taken as is (and rejected if its offsets decrease).
* **VST3** delivers one queue per parameter and one event list. The adapter pushes every point and event with a
  rank (`EventBuffer::push_ranked`) and sorts once (`EventBuffer::sort`) by `(offset, rank, push order)`, in place,
  in preallocated memory. All keys are distinct, so the unstable in-place sort is deterministic. Ranks:
  * patch parameters: their ID (100…113), so **ascending parameter ID**, points of one queue in queue order;
  * mapped controllers (pitch bend, CC64, CC120, CC121, CC123): their controller parameter ID (1000…1079), so after
    every patch parameter and **before** notes, in a fixed order;
  * note events: `RANK_NOTE` (the largest rank), so last, in event-list order.

An equivalent CLAP sequence written in that order produces the same samples (to be shown by the ABI tests).

## Notes and ownership

* **Allocation.** The lowest free voice; else the voice in release with the lowest envelope value (ties: the lowest
  slot); else the oldest voice (smallest note serial). The serial is a 64-bit count of admitted note-ons; it also
  feeds the seed mixer (its low 32 bits) and is reset only by a full reset.
* **Stealing.** The stolen voice's last stereo contribution moves into a **residual**: a linear fade over 32
  internal samples that reaches exactly 0 on its last sample. No system is integrated for a residual. It keeps the
  stolen note's own origin, channel, key and note ID, and the note's end is reported when the fade completes. The
  residual goes to the lowest free of 16 slots; if none is free, the oldest is cut and its end reported at once.
  A faulted voice does the same with a 5 ms fade.
* **Ledger.** Every admitted note-on is a logical note (serial, origin, channel, key, optional note ID, key down,
  its voice or none) in a fixed array of 4096, kept compact. A note leaves the ledger when its key goes up and no
  pedal holds it, when it is choked, or when its key is already up and its voice is stolen. A note whose voice was
  stolen or faulted while its key is down stays as a **tombstone** until its key-up.
* **Note-off** applies only to notes of its own origin (a MIDI off never ends a native note, and the reverse):
  * naming channel and key: ends **one** note, the oldest still-down one that matches, and matches the note ID when
    one is given. With no note ID: the oldest of that key, whatever IDs the note-ons carried (hosts that send no IDs
    send one off per on, so FIFO pairing is the model). With a note ID that matches nothing: falls back to the
    oldest note of that key that carried **no** ID; never to a note with a different ID;
  * with a wildcard channel or key: every still-down note of that origin that it matches is released. A wildcard
    off is a release, not a panic;
  * if the matching entry is a tombstone, the off consumes it and does nothing else.
* **Choke** (CLAP `NOTE_CHOKE`): every matching voice and every matching residual stops at once, pedal or not,
  whatever its origin; each reports its end there; matching ledger entries are removed. No fade.
* **Sustain** (CC64) is per channel and applies to every origin: key-ups of that channel are deferred; pedal up
  releases exactly the notes of that channel whose keys are already up. A pedal cannot hold a tombstone.
* **CC123** (All Notes Off) releases every note of the channel, whether its key is down or the pedal holds it, and
  lifts that channel's pedal. **CC120** (All Sound Off) chokes the channel's voices and residuals. **CC121**
  (Reset Controllers) centres the bend and lifts the pedal, releasing what it held.
* **Release** starts from the envelope's current value in any stage, with the Release time read at that moment and
  the current smoothed Sustain. A release from exactly 0 ends at once.
* **Tail.** The tail is infinite while a note that still owns a voice is held (key or pedal) or a voice has not
  reached its release. A tombstone cannot sound again and does not keep the tail open.
* **Note ends** (for CLAP `NOTE_END`): exactly one per admitted note that got a voice, at the frame its sound
  ended: release finished, residual fade finished or evicted, choked, or dropped by a rejected call or a ledger
  overflow. Each carries the origin, channel, key and note ID of its note-on, so an adapter can report native notes
  and keep MIDI-dialect notes to itself. They wait in a fixed queue of 4120; ends not yet taken by the host are
  re-stamped to offset 0 of the next call; if nobody drains, the oldest are dropped and counted. A note-on that was
  not played (ledger overflow) produces none.
* **Reset** (host reset): voices, residuals, ledger, pedals, bends, the note serial, the decimator's history and
  pending note ends are cleared at once; smoothed controls jump to their targets; the patch stays. No fade.
* **Transport stop** is not a reset: sustain and held notes follow the events the host delivers.

## State load on a running engine

`Engine::restore(values)` replaces the whole patch at a call boundary as one generation and does nothing else:
held notes keep sounding with the model and mode they latched, continuous controls glide to the restored values
through their smoothers, and no phase, trajectory, envelope, pedal or bend is touched.
Model, Mode and Seed of the restored patch apply from the next note. A restored session is a playable patch, not a
sample-exact continuation.

## Thread ownership and transport (`rt.rs`)

The audio thread alone owns and mutates the `Engine`. Everything that crosses to or from it is atomics, bounded,
and wait-free on the audio side; the audio thread is never given a mutex (not even `try_lock`), never spins, never
allocates or frees, and never drops the last reference to shared storage.

| Type | Direction | Semantics |
|---|---|---|
| `SharedParams` | any → any | the patch as 14 atomics: what the host reads back and what a state save writes |
| `EditBacklog` → `EditQueue` | editor → audio (and host) | bounded, ordered edits with begin/value/end. Full policy: a `Begin` is accepted only with room for its `End`; an `End` of an accepted `Begin` always fits; a `Value` that does not fit replaces the newest queued value of the same parameter and generation, or is rejected and counted. Gesture pairs are never broken. The backlog is behind a non-real-time mutex the audio thread never touches; the queue is a lock-free SPSC |
| `RestoreMailbox` | main → audio | a whole validated patch plus a tag under a sequence lock over atomics: the audio thread reads one complete post or nothing; lossless (the latest post wins) |
| `SharedMeter` | audio → editor | 21 words under a sequence lock; peaks accumulate until read, everything else belongs to one block; the reader never waits and may get "nothing this time" |
| `Telemetry` | audio → editor | two lossy SPSC rings (`SpscRing`): 4096 trajectory records and 16 384 scope frames. Publishing is skipped entirely unless an editor has enabled it; records that do not fit are dropped and counted |

* **Generations.** Every restore increments a counter; every editor edit carries the counter's value (6 bits) from
  when it was made. A value older than the patch it would be applied to is dropped; one made after a restore the
  audio thread has not taken yet waits for it. Gesture ends are still delivered.
* **Authority.** Host automation is the base value at each sample; editor gestures go through the protocol's
  begin/perform/end, never into a private copy of the DSP state. A successful state load supersedes older pending
  values; later automation wins. An invalid load leaves the patch and everything pending untouched.
* **The store the host reads back** has three writers, ordered as in Mandelbrot: an editor edit and a restore are
  serialized by a mutex held only by non-real-time threads; the editor publishes its value before queueing it (and
  takes back a value the full backlog refused only if the store still holds it); the audio thread republishes the
  engine's whole patch when it takes a restore; deactivation settles a restore no block took
  (`settle_untaken_restore`).
* **Rejected calls and the store** (a requirement on both adapters): values carried by a call the engine rejected
  were not applied, so they must not be published to `SharedParams` either. An adapter publishes from the engine's
  patch after `process` returns, or publishes per event only for calls whose status is not `rejected`.
* **Telemetry content.** Every 16 host frames, on the sample timeline (not per block, not per redraw), the engine
  stages the raw `(x, y, z)` of the most recent sounding voice with the low bits of its note serial, its model and
  its cap flag; nothing is staged while no voice sounds. It also stages the first 2048 output frames of each call
  exactly as written to the host. The adapter hands both to `Telemetry` after `process`. The editor treats a change
  of serial or model, or a change of the drop counters, as a discontinuity and does not draw a line across it.
* **Sleep and tail.** `Engine::is_idle()` (no voice, no residual, decimator drained) means the output is exactly
  zero until a note arrives; the CLAP adapter may sleep then and must wake for any note or parameter event. The
  tail is infinite while a key or pedal holds a note, otherwise `ceil(20.01·f_s) + 33` frames. Latency is 16
  frames, always.

## State and preset documents (`state.rs`)

One canonical UTF-8 JSON document is the CLAP state and both VST3 state streams:

```json
{
  "kind": "attractor-state",
  "version": 1,
  "params": {
    "model": 1,
    "mode": 1,
    "dynamics": 0.9142857142857143,
    "rate": 1.0,
    "projection": 0.0,
    "influence": 0.65,
    "width": 0.35,
    "attack_ms": 20.0,
    "decay_ms": 250.0,
    "sustain": 0.75,
    "release_ms": 800.0,
    "velocity": 0.8,
    "output_db": -6.0,
    "seed": 2026
  }
}
```

A preset (`.attractorpreset`) is `{"kind": "attractor-preset", "version": 1, "name": …, "description": …,
"params": {…}}` with the same `params`; `description` is optional and omitted by the writer when empty.

* **Strict version 1.** A document is accepted only if it is at most 64 KiB (checked before parsing) of valid UTF-8
  JSON with exactly the expected keys at every level: no unknown key, no missing key, no duplicate key (the reader
  refuses duplicates while parsing), the right `kind`, `version` the integer token `1` (`1.0` is refused), and all
  fourteen parameters present as finite numbers inside their ranges. Trailing non-whitespace, truncation and
  non-finite numbers are parse errors.
* **Discrete fields are integral.** `model`, `mode` and `seed` must have whole-number values (`1` and `1.0` are both
  the number one; `1.5` is refused). Nothing is clamped, rounded or defaulted on load: automation is clamped and
  rounded, documents are validated.
* **Canonical writer.** Fixed key order, parameters in schema order, `\n` line ends; discrete parameters are
  written as integer tokens, continuous ones as the shortest decimal that parses back to exactly the same `f64`
  (`serde_json` with `float_roundtrip`). Serializing a parsed document reproduces the canonical bytes. The TDD's
  example prints some continuous values without a decimal point (`"attack_ms": 20`); the reader accepts both forms
  and they denote the same state.
* **Names.** A preset name is 1…128 bytes of UTF-8 without control characters or surrounding whitespace; a
  description is at most 512 bytes, control characters other than a line feed refused.
* **Transactional.** The whole document is validated into a new value before anything is applied; a rejected
  document changes nothing. Preset files are written to a temporary file in the same directory and renamed into
  place (editor, planned); a failed write leaves the old file and the current patch as they were.
* **What a state never holds:** voices, trajectories, carrier phases, envelopes, the note serial, controllers and
  bends, meters, editor geometry, paths or code.

## Format adapters: what each one decides (2026-12-22)

Both adapters translate into `EventKind`, call `Engine::process` once per host call and publish what the host reads
back **after** the call, from the events the engine accepted. Editor edits are applied with `Engine::set_param`
before the call and are never part of the host's transaction.

**CLAP (`crates/clap`)**

* *Budget.* A host input list longer than 4096 events **of any kind** is rejected without being traversed (the
  adapter marks the buffer over budget). Events on a port other than 0 and unknown, well-formed event types inside
  an admitted list are ignored and do not count as malformed.
* *`NOTE_END`.* Sent only for notes that arrived as CLAP note events, with the port, channel, key and note ID of
  their note-on. Notes that arrived as MIDI are taken off the queue without a report: `NOTE_END` answers a CLAP
  note-on, and a MIDI-dialect host has no note identity to match it with. The pinned `clap-sys` crates carry the
  constants but not the header's prose, so this rule rests on the upstream `clap/events.h` wording ("those given by
  the host in the NOTE_ON event") as remembered, not on a text checked in this repository. A full or refusing
  output list keeps the remaining ends queued for the next call.
* *Sleep.* `process` returns `CONTINUE` while the engine is not idle and `SLEEP` when it is idle, no note end is
  waiting and no edit or restore is pending; the call in which a tail finishes may already return `SLEEP`. An
  editor edit made while asleep requests a parameter flush; a flush that starts a glide, a state load and the panic
  button request processing again.
* *Flags.* Model, Mode and Seed are stepped; Model and Mode are also enumerations.
* *Latency and tail.* `latency` reports 16 frames, constant; `tail` reports `Engine::tail()`.

**VST3 (`crates/vst3`)**

* *Order.* Parameter points, controller points and note events are merged with `EventBuffer::push_ranked` and
  `sort`: by sample offset, then parameters in ascending parameter ID, then the hidden MIDI-controller parameters
  in ascending ID, then note events in list order.
* *Budget.* At most 94 parameter queues (14 parameters and 80 controller parameters) and 4097 examined points and
  events per call; beyond that the call is rejected. A negative sample offset is outside the block: the call is
  rejected.
* *Buffers.* With `numSamples > 0` and no usable 32-bit output buffers the call fails before any event is taken.
  An inactive processor writes zeros and sets the silence flags. The engine sits in a cell guarded by one atomic
  flag (not a mutex; never a wait) that only `setActive` and `terminate` take besides `process`; VST3 forbids those
  during `process`. If a host does it anyway, that call is silent, its events are not applied, and
  `ProcLink::skipped_blocks` counts it.
* *Processing restart.* `setProcessing(true)` requests `Engine::release_all` at the start of the next call: every
  key and pedal is let go and the voices fade with their release. It is not a reset: hosts toggle processing
  around transport changes, and a reset there cut sustained notes (code review, 2026-12-22). A fresh engine comes
  with `setActive`.
* *Editor edits.* They go to the host with `beginEdit` / `performEdit` / `endEdit` and come back as parameter
  queues like any automation, so there is no separate edit queue on the processor side.
* *MIDI controllers.* `IMidiMapping::getMidiControllerAssignment` maps CC64, CC120, CC121, CC123 and pitch bend
  (controller number 129) of each of the 16 channels to the hidden parameters `1000 + 5·channel + k`.
* *Latency, tail, silence.* `getLatencySamples` is 16; `getTailSamples` is `Engine::tail()` (`kInfiniteTail` while
  a note is held); silence flags are set only for a call whose samples were all exactly zero.

## Telemetry and loss (2026-12-22)

The trajectory and scope rings are lossy by design. When a record does not fit it is dropped and counted, and the
**first record that fits afterwards is marked** (`TrajectoryPoint::after_gap`; a NaN pair in the scope ring, which
no real frame can be). The editor keeps what precedes a marker as a continuation of its picture and starts over at
the marker, so nothing is joined across a gap and the newest unbroken run is always visible. Before this, the
editor discarded everything it drained whenever the drop counter had moved, which left the portrait and the scope
empty for as long as a host rendered faster than real time (found in the rawDAWg journey).
