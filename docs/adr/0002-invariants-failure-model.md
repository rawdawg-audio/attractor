# ADR 0002 — Invariants, failure model, accepted limitations, verification

Status: accepted · 2026-12-22
Contract: TDD §3.1, §4.4, §6, §7, §11.

A counter-example to an invariant or to the failure model below is a defect. A scenario listed under accepted
limitations is not. The "Evidence" column names the test that is to prove each line; whether that test exists and
has passed is recorded in `PROGRESS.md` and `docs/verification/README.md`, not here.

## Invariants and how each is kept

| Invariant | Mechanism | Evidence |
|---|---|---|
| Finite output, never above 0.99 | every voice contribution is checked for finiteness before it is summed; fixed voice gain 1/4; soft ceiling (linear to 0.85, exponential knee to 0.99, hard bound); non-finite guard on the output frame | `engine` unit tests, `at03_pitch_audio`, `at06_realtime`, `at12` soak |
| Exact silence when idle | no voice and no residual → the tick is `(0, 0)`; after 65 zero internal samples the decimator returns exact zeros without convolving: at most 33 frames after the last non-zero input | `resample` unit tests, `at04_voices` |
| The systems are integrated as written | three `Field` implementations of TDD §3; classical RK4 in `f64`; no wrap, clip or forcing inside a field; the readout bound `g` is applied to the output only | `at01_dynamics` against an independent oracle |
| Bounded solver work | 1–4 equal RK4 steps per voice per tick (≤ 16 derivative evaluations), fixed by `StepPlan`; a larger request is capped and flagged | `integrator` unit tests, `at01_dynamics` |
| A divergent state is never clamped | every derivative, stage and state (the starting state included) must be finite and within ±1000, else `Fault` | `integrator` unit tests, `at04_voices`, `at12` fault injection |
| No heap allocation **or deallocation**, lock, spin-wait, block, log, I/O or panic on the audio thread | everything allocated in `Engine::new`, `EventBuffer::new` and adapter activation; fixed arrays; atomics only in `rt` | `at06_realtime` and the ABI tests, under a counting allocator |
| Bounded work per frame and per event | 8 voices, 16 residuals, 4096-entry ledger, 4096 events per call, bounded note-end queue and telemetry staging | code review; `at06_realtime` |
| Output independent of block partition | per-frame engine; events applied before both internal ticks of their frame; smoothers, phases, the decimator and the note serial persist across calls; nothing depends on whether a voice sounds except the voices themselves | `at05_events` (bit-identical across partitions at every named rate), ABI tests |
| Fixed latency | the decimator's group delay, 32 internal samples = 16 frames, in every mode, patch and activation | `resample` unit tests, `at03_pitch_audio`, ABI tests |
| Phases and trajectories never reset after note-on | automation, bend and state loads change targets only | `at02_sonification`, `at05_events` |
| Determinism | warm tables from fixed integer step counts; SplitMix64 of seed, channel, key and note serial; no clock, OS randomness or keyed hash | `seed` unit tests, `at05_events` (seeded replay) |
| One parameter, state and DSP implementation | `at_core`; adapters translate events and values only | ABI tests compare both formats with the engine |
| Complete, ordered note lifecycle | ledger of logical note-ons with FIFO release per dialect; every voice and residual reports its end exactly once | `at04_voices` |
| A late or stale note-off never releases another note | an off consumes the ledger entry of *its* note-on; stolen and faulted notes stay as tombstones until their key-up | `at04_voices` |
| State is transactional | whole document parsed and validated into a new value before anything is applied | `at07_state`, ABI tests |
| A restore is newer than every edit made before it | edits carry the restore generation; older values are dropped, gesture ends still delivered | `rt` unit tests, adapter tests |
| Honest telemetry | trajectory records are the traced voice's raw state; the scope is the frames written to the host; meters come from the audio thread; "audio not running" is shown instead of old data | `at02_sonification`, `at08_editor` |
| The editor never changes the audio | telemetry is lossy, wait-free and one-way; publishing is skipped entirely while no editor is open | `at08_editor` (identical audio, open or closed, under ring pressure) |
| No silent degradation | steals, residual evictions, solver faults, output faults, ledger overflows, rejected calls, malformed events, dropped note ends, the rate cap and protection activity are counted and shown | `at04`, `at05`, `at06`, `at08` |
| No denormal stall | parameter values below 1e-30 are 0 at admission; the DC blocker's state is 0 below 1e-30; smoothers and envelopes end on exact values | `oscillator` unit tests (a constant input for four million samples), `at06_realtime` |

## Failure model

Each failure is bounded, counted and visible; none is hidden by normalization.

* **Solver fault** (a non-finite derivative, stage or state, or a coordinate beyond ±1000; also a voice
  contribution that is not finite). That voice stops integrating at once. Its last good stereo contribution moves
  into a residual that fades linearly over 5 ms; `solver_faults` is incremented; the voice slot is free. The note's
  ledger entry stays as a tombstone, so its later key-up consumes that entry and cannot touch a newer note. The
  next note-on starts normally from its deterministic warm state. Admitted settings must not fault in the tested
  grids and soaks; the path is exercised by injection (`VoiceBank::poison`, which makes the production solver see a
  non-finite state). **Reaching a stable equilibrium is not a fault.**
* **Rejected call** (event buffer overflowed past 4096 events, offsets that decrease, an offset outside the block).
  Decided before anything is applied: none of the call's events takes effect, automation included; every voice and
  residual ends and is reported as ended; ledger, pedals and bends are cleared; the decimator is cleared; the output
  is exact silence; `rejected_calls` is incremented. The next valid call plays normally. Rejected calls are the one
  case excluded from partition invariance.
* **Malformed event** inside an otherwise valid call (channel ≥ 16, key ≥ 128, non-finite velocity or bend, note ID
  below −1): dropped and counted, by the adapters' checked constructors and again by the engine. Non-finite
  automation is ignored; finite out-of-range automation is clamped (and rounded for discrete parameters).
* **Ledger overflow** (a note-on while 4096 logical notes are outstanding, tombstones included). Pairing later
  key-ups with the right notes is no longer certain, so ownership is dropped openly: every voice and residual ends
  and is reported, the ledger and all pedals are cleared, `ledger_overflows` is incremented, and that note-on is
  **not played**. The next note-on is.
* **Residual eviction** (a steal or fault while all 16 residual slots are fading). The oldest residual is cut short,
  its note end is reported there and then, `residual_evictions` is incremented, and its slot is reused. This can
  click; it cannot leak a note or block a choke.
* **Note-end queue overflow** (nobody drains 4120 pending ends). The oldest entry is dropped, the newest kept,
  `note_ends_dropped` is incremented. No unbounded retry. A host output queue that refuses an end leaves it queued
  for the next call.
* **Non-finite output frame.** Never expected, because contributions are checked before summing. If it happens:
  that frame is silence, everything ends as in a rejected call, the decimator is cleared, `output_faults` is
  incremented.
* **Preparation errors** (`PrepareError`): a sample rate that is not finite or outside 32 kHz … 192 kHz; a maximum
  block of 0; warm tables that faulted or collapsed onto one point (`WarmError`). Activation is refused with the
  message; nothing is prepared. There is no upper limit on the block length: the engine keeps no per-block scratch.
* **Unsupported layout or sample format** (anything but no input, one stereo output, 32-bit float): refused at
  negotiation by the adapters.
* **Invalid state or preset document:** rejected as a whole; the current patch, the pending edits and the file on
  disk stay as they were (ADR 0005).
* **The editor cannot open** (no display, no OpenGL): the adapter reports the failure; audio, parameters and state
  are unaffected, and the plugin stays fully operable through the host's generic parameter view.
* **Telemetry pressure** (the editor is slow or stalled): records that do not fit the rings are dropped and counted;
  the plot shows a gap. The audio thread never waits.
* **A host that destroys the parent window, closes during a drag, or opens and closes repeatedly:** the open gesture
  is ended, the window is released, GL libraries stay pinned (Linux).
* **A host window that clips the editor** (smaller than the editor, a small screen, a host that does not grow).
  The editor keeps its size and is drawn clipped. On Windows this needs care that the window toolkit does not take
  (baseview 0.4.2, `platform/win/window.rs`, `WM_PAINT`): Windows reports only the visible part of the invalid
  area, the toolkit validates exactly that rectangle after drawing, and the clipped part stays invalid for ever.
  Windows then sends `WM_PAINT` without pause, each with an empty rectangle that the toolkit neither draws nor
  validates, and because paint requests come before timers the frame timer never fires again: the editor freezes
  and the host's message loop spins. Measured with a standalone Win32 program
  (`docs/verification/repro/win32_paint_loop.rs`, a parent 200 px narrower than its child): 214 817 paint messages
  and no timer message in one second; with the whole window validated after each draw, 59 paints and 58 timers.
  The editor therefore validates its whole window in every frame (`crates/editor/src/window.rs`, `paint`).
  Growing or moving the child inside the clipped area, shrinking the parent, hiding and showing, and a redraw of
  the parent with its children were measured not to restart the loop; a child wholly outside its parent receives
  no paint message at all. Both embedding tests clip the editor and bound the messages the host has to dispatch.
* **Closing the editor while its thread is still busy (X11).** The editor's last acts (ending a held gesture, its
  final `HostPort::frame_done`) run on the editor's thread when the window closes. The toolkit's close does not
  always wait for that thread (baseview 0.4.2, `platform/x11/window_thread.rs`: after the stop signal it sends
  the thread one more request, and when the thread has already left its loop the request fails and the join is
  skipped). `EditorWindow::close` therefore waits until the editor has been dropped, for at most 2 s, and the VST3
  port's rule for who calls the host (a run-loop timer on the UI thread, or the port after each frame) is fixed
  when the editor opens and never changes for that editor. Without the wait, the end of a gesture held while the
  view was removed reached the host from the editor's thread, or not at all (CI found it; reproduced here on one
  CPU core: 4 failures in 8 runs before, 16 passes in 16 after, 9 failures in 10 with the wait removed).

## Accepted limitations (documented, not hidden)

1. **Orbit pitch is nominal.** The key and Rate set the flow speed through the fixed scales `P`; the period of the
   resulting motion is whatever the system has. Aperiodic settings have no fundamental. No tuning claim is made for
   Orbit, and its tests measure rate, not pitch.
2. **The flow speed is capped** at `4·h_max` of model time per internal sample. High keys with high Rate saturate;
   the cap is flagged per voice and shown. The Tuned carrier keeps tracking the key regardless.
3. **Equilibria are quiet.** Some Dynamics settings spiral into a fixed point; after the DC blocker that is near
   silence while the note is still held. It is a supported behaviour, not a fault, and a held note is not idle.
4. **Cross-platform and cross-build divergence.** Renders are deterministic for one build, target and sample rate.
   Different compilers, targets or math libraries may differ in the last bit, and a chaotic trajectory amplifies
   that: only short-horizon agreement and statistical invariants are promised across platforms.
5. **A choke is abrupt.** CLAP `NOTE_CHOKE`, CC120 and a rejected call cut voices and residuals with no fade; only
   the decimator's 65-sample history smooths the edge.
6. **Extreme stealing is audible.** Each steal is a 32-internal-sample fade of a held value, not a release; beyond
   sixteen simultaneous fades the oldest is cut. Polyphony is 8.
7. **Scope staging.** A call stages its first 2048 output frames for the scope; later frames of a longer call are
   not shown. Trajectory staging holds 512 records per call (one every 16 frames: calls of up to 8192 frames lose
   none); beyond that records are dropped and counted.
8. **Trajectory serial in transport.** A trajectory record carries the low 24 bits of the voice's note serial,
   enough to tell one note from the next; it is not a unique identity over a whole session.
9. **Aliasing is reduced, not eliminated.** A 65-tap half-band filter and the Tuned masks cannot remove every
   folded component of aggressive modulation. The residual is measured and published (ADR 0004), not promised away.
10. **Tuned is a reference tone, not a guaranteed pitch percept.** Strong Influence adds sidebands.
11. **Envelope times are latched at stage entry.** Changing Attack, Decay or Release does not re-time a stage that
    is already running; Sustain moves continuously.
12. **MIDI scope.** Pitch bend is fixed at ±2 semitones (no RPN), per channel. Supported controllers: CC64, CC120,
    CC121, CC123. No aftertouch, mod wheel, program change, MPE, MIDI 2.0 or per-note expression. All 16 channels
    play the same patch.
13. **VST3 controllers need the host's `IMidiMapping` support.** The tie order between VST3 queues is defined by
    this plugin (ADR 0005), not by the format.
14. **Tail reporting is conservative:** infinite while a key or pedal holds a note, otherwise
    `ceil(20.01·f_s) + 33` frames, whatever the patch's actual release is.
15. **Editor embedding:** Win32 `HWND` and X11 (including XWayland), embedded only, OpenGL only; no fallback
    renderer.
16. **Panics.** None by design on the audio path. CLAP entry points catch one (clack); a VST3 entry point would
    abort the process.
17. **Performance numbers** come from one disclosed machine; no audio-device xrun measurement is possible in the
    development environment (WSL2, no sound card).
18. **The editor's thread may outlive the close by a moment (X11).** When the toolkit skips its join (failure
    model, "Closing the editor"), the thread is still releasing its window and GL context when
    `EditorWindow::close` returns; the editor itself is gone by then (or 2 s have passed). A host that unloads the
    plugin library in that instant would pull code from under a running thread. Not observed; the cure belongs in
    the toolkit (join unconditionally), and nothing in the plugin can force it.

## Verification layers

1. Unit tests in every core module.
2. Acceptance tests AT-01 … AT-07 on the production engine (`crates/core/tests`), with an independent reference for
   the dynamics and the signal path (`tests/common`).
3. AT-08 editor tests with real pointer and keyboard input (`crates/editor/tests`).
4. AT-09 / AT-10 ABI tests that load the built plugin binaries and drive them through CLAP / VST3, including native
   X11 and Win32 embedding (`crates/*/tests`).
5. Tools: `cargo xtask abi-smoke` on packaged artifacts, `bench`, `soak`, `listen`.
6. Release logic: `scripts/test_release_scripts.py` (negative cases).
7. External: validators and hosts; results and open gates in `docs/verification/`.
8. Mutation checks: `scripts/mutation_check.py`, `docs/verification/mutation.md`.
9. The owner's listening (AT-15), which no measurement replaces.
