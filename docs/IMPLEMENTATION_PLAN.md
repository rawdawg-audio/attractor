# Attractor — implementation plan

Contract: [Attractor-TDD.md](../Attractor-TDD.md) (AT-01 … AT-15, slices of §14). Decisions:
[ADR 0001](adr/0001-scope-identities-license.md), [ADR 0002](adr/0002-invariants-failure-model.md),
[ADR 0003](adr/0003-dynamics-and-pitch.md), [ADR 0004](adr/0004-antialiasing-and-budget.md),
[ADR 0005](adr/0005-state-event-and-thread-contract.md). Status and evidence: [PROGRESS.md](../PROGRESS.md),
[docs/verification/](verification/README.md).

The work is built in the nine vertical slices of TDD §14. Each slice states its scope, the invariants it must keep,
how it can fail, what is accepted as a limitation, and how it is verified. A slice is finished when its tests and
evidence exist, not when its code compiles. Windows is checked inside every slice (clippy and tests for
`x86_64-pc-windows-gnu`, run natively through WSL interop), not at the end; native MSVC is CI's job and is recorded
separately.

Scope guard for the whole plan: three fixed models, two modes, eight voices, one fixed 2× signal path. No further
models, no DSP graph, no built-in effects or filters, no unison, MPE or microtonal tuning (TDD §1).

**Status words.** "Done" below means the listed code exists in the tree; whether a *gate* has passed is recorded only
in `PROGRESS.md` and `docs/verification/README.md`, from runs that actually happened. Everything not marked done is
planned.

## Slice 1 — baseline (AT-00)

* **Scope.** Orientation in the target and the reference repositories; workspace, pinned toolchain and dependencies,
  lints; identities and IDs; ADRs 0001–0005; agent and contributor instructions; CI and release skeleton with their
  script logic; `PROGRESS.md`; the test inventory check.
* **Invariants.** Sibling checkouts are read-only; nothing is pushed, tagged or published; adapted infrastructure is
  listed with its source revision; identities are unique against the siblings.
* **Failure model.** A reference repository that cannot be read, a tool that is not installed: recorded as a blocker
  with the exact command; independent work continues.
* **Accepted limitations.** Workflows cannot be run from the development machine; they are checked statically
  (`scripts/test_release_scripts.py`) until the owner authorizes a push.
* **Verification.** `python3 scripts/test_release_scripts.py`; `cargo build`; the ID grep recorded in ADR 0001.
* **Status.** Done: the workspace with all five crates, policy files, `test-support/`, the documents, ADRs 0001–0005, the scripts and the workflow files. The workflows have never run (no push authorized).

## Slice 2 — numerical core (AT-01)

* **Scope.** `dynamics/` (the three fields, coefficient maps, constants), `integrator` (RK4 step, step plan, fault
  envelope), `trig` (the shared sine), `seed` (warm tables, SplitMix64 index); the independent oracle in `crates/core/tests/common`.
* **Invariants.** The fields are exactly TDD §3 (ADR 0003); one to four equal steps per tick, none longer than
  `h_max`; the advance of a tick is exactly the planned model time, whatever the host block size; every derivative,
  stage and state is finite and inside ±1000 or the step is a fault; warm tables are deterministic and generated off
  the audio thread.
* **Failure model.** Non-finite or out-of-envelope values: `Fault`, never a clamp. Warm-up fault or a collapsed
  table: `PrepareError::Warm`, activation refused with a diagnostic.
* **Accepted limitations.** Trajectories of chaotic settings diverge between platforms and builds over long
  horizons; only short-horizon agreement and invariants are tested. The Dynamics ranges are exploration ranges, not
  guaranteed chaotic everywhere.
* **Verification.** `at01_dynamics`: hand-calculated derivative fixtures; RK4 single-step fixtures computed
  independently; convergence against the fine-step reference over ≤ 1 model-time unit from the warm states
  (normalized error ≤ 1e-3 at `h_max` and at the capped step); step-halving order; Euler is told apart from RK4;
  attractor geometry, Thomas' cyclic symmetry, fixed points, divergence of nearby starts; no fault on the
  coefficient/rate grid. Unit tests in each module.
* **Status.** Done: the modules, their unit tests, `at01_dynamics` (12 tests) and the oracle. The numerical envelope holds with the TDD's limits (worst case 5.7e-4 of 1e-3).

## Slice 3 — playable engine, first audio (AT-02, AT-03)

* **Scope.** `projection`, `oscillator` (carrier, masks, DC blocker), `resample` (decimator), `envelope`, the voice
  render path, engine smoothing, gain, ceiling; `xtask render`; first dry WAVs and measurements.
* **Invariants.** Orbit contains no carrier, noise or fallback tone; Tuned at Influence 0 is the pure carrier; Width
  0 is bit-identical channels; phases are never reset by automation or bend; latency is exactly 16 frames; output is
  finite and ≤ 0.99; exact zeros once the decimator has drained (≤ 33 frames).
* **Failure model.** A voice whose contribution is not finite is faulted like a solver fault. A non-finite output
  frame (not expected) is replaced by silence, everything is ended and counted.
* **Accepted limitations.** Orbit pitch is nominal; flow speed is capped at `4·h_max` per tick; a finite filter does
  not remove all aliasing of aggressive modulation (measured and published, ADR 0004); the Tuned timbre change given
  by the contract formula is subtle (measured, ADR 0003).
* **Verification.** `at02_sonification` (model, Dynamics and Projection change the spectrum shape, not just the
  level; Influence 0 is a sine; Orbit variance and the documented equilibrium case; scope equals output; Width 0),
  `at03_pitch_audio` (tuning within 2 cents at 44.1–192 kHz, bend end points within 3 cents, masks, decimator
  response and 16-frame impulse delay, DC, ceiling, alias residual against an 8× reference).
* **Status.** Done: the modules, `at02_sonification` (9), `at03_pitch_audio` (8), `cargo xtask render` and `survey`, the listening set. The Thomas path uses a pure-arithmetic sine and a lane-wise RK4 step (ADR 0004), both tested bit-identical or within one unit in the last place.

## Slice 4 — voices, events, real time (AT-04, AT-05, AT-06)

* **Scope.** `voice` (eight voices, sixteen residuals, ledger, pedals, note ends), `midi` (events, MIDI 1.0
  decoding, the bounded event buffer with ranked sort), `engine` (call timeline, admission, zero-frame flush, reset,
  restore, meter, telemetry staging), `analysis` (offline rendering, measurement).
* **Invariants.** ADR 0002 "Invariants"; ADR 0005 "Notes and ownership" and "Admission"; bit-identical output for
  any partition of an admitted timeline on one build, target and rate; no heap traffic, lock, I/O or panic in
  `process`, `handle` and `reset`.
* **Failure model.** ADR 0002: rejected call, ledger overflow, residual eviction, note-end queue overflow, solver
  fault.
* **Accepted limitations.** ADR 0002: a choke is abrupt; a burst of steals beyond sixteen residuals can click; a
  rejected call is excluded from partition invariance.
* **Verification.** `at04_voices`, `at05_events` (partitions 1, 7, 64, 127, 256, 511, 1024 and random at every
  named rate), `at06_realtime` (counting allocator on allocate and free; dense notes and automation, fault, steal,
  telemetry, oversized blocks); a first CPU measurement before anything else is added.
* **Status.** Done: `at04_voices` (15), `at05_events` (8), `at06_realtime` (6). The official benchmark is not run yet.

## Slice 5 — state, presets, tools (AT-07, AT-11 draft)

* **Scope.** `state` (strict documents), `presets` (fifteen factory patches), `rt` (transport), `xtask render` and
  `listen` with a manifest (preset, seed, rate, timeline, commit, target, peak, RMS, faults, caps, WAV hash).
* **Invariants.** A rejected document changes nothing; round trips are bit-exact and canonical; schema and IDs are
  pinned by golden fixtures; a state never holds voices, trajectories, controllers or meters.
* **Failure model.** Malformed, truncated, oversized, duplicate-key, missing-key, unknown-key, out-of-range or
  fractional-discrete documents: rejected whole.
* **Accepted limitations.** A restored session is a playable patch, not a sample-exact continuation of a note.
* **Verification.** `state` unit tests, `at07_state` (including stale-generation races through `rt`), the listening
  set with hashes. Listening itself is a manual gate (AT-15).
* **Status.** Done: `state`, `presets` (fifteen patches chosen from a measured map of each system and balanced by measurement), `rt`, `at07_state` (10), `xtask render`, `listen`, `survey`, `bench`, `soak`.

## Slice 6 — CLAP and VST3 adapters (AT-09, AT-10)

* **Scope.** `crates/clap` (entry, factory, audio and note ports with CLAP and MIDI dialects, parameters with
  gestures and flush, state, latency, tail, note ends, sleep and wake) and `crates/vst3` (factory, processor with
  event bus and stereo output, controller with `IMidiMapping`, parameter queues, state streams, latency, tail,
  silence flags), adapted from Mandelbrot; `xtask package` and `abi-smoke`.
* **Invariants.** Both binaries match the engine for the same canonical events (bit for bit where value conversion
  is exact); 16 frames of latency and a finite conservative tail are reported; nothing unsupported is advertised;
  the process callbacks allocate and free nothing; no panic crosses the ABI.
* **Failure model.** Unsupported layout, sample format or rate: refused at negotiation. Host output queue full:
  note ends and parameter echoes wait, bounded. Malformed host event lists: the call is rejected (ADR 0005).
* **Accepted limitations.** VST3 controllers need the host's `IMidiMapping`; the VST3 tie order between queues is
  defined by this plugin.
* **Verification.** `at09_clap_abi`, `at10_vst3_abi` (the built libraries through `clap_entry` and
  `GetPluginFactory`), `cargo xtask abi-smoke` on the package; validators when available, otherwise an open gate.
* **Status.** Done on Linux: both adapters with their ABI, editor-path and embedding tests. Open: a flaky gesture check in `at10_vst3_gui`; validators not run; Windows not run.

## Slice 7 — editor and the listening set (AT-08, AT-11)

* **Scope.** `crates/editor` (controls for all 14 parameters, model and mode selectors with next-note labelling,
  phase portrait from real telemetry, scope, meters, counters, presets and preset files, panic button), embedding
  through both adapters, screenshots at default and minimum size; final factory patch values and the dry album.
* **Invariants.** Pictures are real data or a labelled preview; one begin/end pair per gesture; no feedback loops;
  no host call under a lock; opening, closing or starving the editor never changes the audio.
* **Failure model.** No display, no OpenGL, parent destroyed, repeated open/close, resize below the minimum, full
  edit backlog, full telemetry ring (records dropped and counted, the plot shows a gap).
* **Accepted limitations.** Embedded only (X11/XWayland, Win32), OpenGL only.
* **Verification.** `at08_editor` (`egui_kittest`, real input events), `at09_clap_gui`, `at10_vst3_gui` (real X11
  and Win32 parents), inspected screenshots; `listening-manifest.md` with automated measurements.
* **Status.** Done: the editor with `at08_editor` (26 tests) and six real screenshots; the listening set (64 files). Open: nobody has listened.

## Slice 8 — stress, release machinery, host journey (AT-12, AT-13, AT-14)

* **Scope.** `xtask bench` and `soak`; `scripts/mutation_check.py`; licence audit and notices; packaging, install,
  CI and release dry run; the rawDAWg journey in an isolated configuration, for both formats; validators.
* **Invariants.** Every earlier invariant under load; packages contain exactly the payload; a release needs green
  CI on the exact commit; a dry run publishes nothing; numbers are measured, not estimated.
* **Failure model.** A gate that cannot run here is recorded as BLOCKED or NOT RUN with the command that runs it.
  Stale or missing CI, malformed or existing tag, failed stamp, lock-file drift, missing or corrupted payload: each
  fails closed and has a test.
* **Accepted limitations.** Performance numbers come from one disclosed machine; shared CI runners certify nothing
  about real-time behaviour.
* **Verification.** `docs/verification/bench.md`, `mutation.md`, `hosts-and-validators.md`, `rawdawg.md`,
  `rawdawg-host-findings.md`, the soak log, `scripts/test_release_scripts.py --package`.
* **Status.** Done: `at12_resilience` (6), the 30-minute soak, the release scripts and their tests, the workflow files (not run). In progress: mutation check, package / install / abi-smoke, licence audit, Windows gnu run, release dry-run replay, the rawDAWg journey.

## Slice 9 — owner listening and completion (AT-15)

* **Scope.** The owner's dry audition of the listening set and of the plugin in a host; recorded feedback; fixes and
  the gates they touch; the final gate table and the exact release artifacts.
* **Invariants.** No listening result is inferred from a measurement; nothing is released without the owner's
  explicit authorization.
* **Failure model.** A patch or a mode the owner finds unusable: recorded, changed through an explicit ADR
  amendment where it touches the contract, and re-measured.
* **Verification.** `docs/verification/listening-manifest.md` with the owner's signed-off notes.
* **Status.** Planned. Until it is done the plugin is not release-ready.
