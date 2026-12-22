# Attractor — instructions for coding agents

This file is the single source of instructions for AI coding agents working in this repository
(Claude Code reads it through `CLAUDE.md`). Human contributors: see `CONTRIBUTING.md`.

## Product identity

- Product name and display brand: **Attractor**, a nonlinear dynamical-system synthesizer: a
  playable instrument whose sound comes from integrating the Lorenz, Rössler and Thomas
  differential equations in real time. Distributed as **CLAP** and **VST3** for **Windows x64**
  and **Ubuntu x86_64**.
- Repository `rawdawg-audio/attractor`; packages `attractor-<version>-<linux|windows>-x86_64`;
  plugin files `Attractor.clap` and `Attractor.vst3`; preset files end in `.attractorpreset`.
- Stable identities (ADR 0001; changing any of them breaks saved sessions): CLAP ID
  `com.leo-aa88.attractor`, the two VST3 class IDs recorded in ADR 0001 (to live in
  `crates/vst3`), vendor `leo-aa88`, the 14 parameter IDs (100…113) and keys in
  `crates/core/src/params.rs`, the MIDI-controller parameter IDs (1000…1079) in `crates/vst3`,
  state document `attractor-state` version 1, preset document `attractor-preset` version 1.
- The vendor string, the CLAP ID, the class IDs and the licence expression (`AGPL-3.0-or-later`
  against the AGPL v3 text in `LICENSE`) are implemented as the TDD proposes and are the owner's
  to confirm. Do not change them, `LICENSE`, or the legal publisher identity on your own.

## Boundaries

- **Mandelbrot** (<https://github.com/rawdawg-audio/mandelbrot>) is the sibling instrument whose
  repository structure, adapters, editor embedding, tools and release machinery this project
  adapts (same owner, same licence). **Event Horizon**
  (<https://github.com/rawdawg-audio/event-horizon>) is a sibling effect and a convention and
  routing reference. **rawDAWg** (<https://github.com/rawdawg-audio/rawDAWg>) is a reference
  **host**. None of them is a dependency, runtime, package or distribution vehicle of Attractor.
- Never change any of those repositories. Treat local checkouts as read-only. Run rawDAWg only
  with its configuration, data and plugin folders redirected to a scratch directory, on copies
  of projects.
- Never copy rawDAWg code or reuse its IDs. Infrastructure adapted from Mandelbrot is listed in
  ADR 0001 with the commit it was read at; keep that list current whenever another file is
  adapted.
- Never special-case a host in the plugin. A host defect gets a minimal standard-plugin
  reproduction in `docs/verification/rawdawg-host-findings.md`; development continues.
- Verify host behaviour by running the host; do not assume documented features work, and do not
  assume that what Mandelbrot's verification found about a host is still true.

## Mission

Build Attractor as `Attractor-TDD.md` describes it: a real, finished instrument, not a plan,
scaffold, demo, mockup or generic parameter panel. The differentiator is that the audible
behaviour is produced by actually integrating the three systems (ADR 0003), played in two
honest modes:

- **Orbit:** the projected coordinates are the signal. The key sets a nominal flow rate; there
  is no guaranteed pitch, a setting may be periodic, aperiodic or come to rest, and the flow
  speed is capped. These are supported behaviours and are shown to the user, never hidden.
- **Tuned:** a phase-continuous sine at the key's pitch, phase-modulated and reshaped by the
  same integrated trajectory. Influence 0 is the pure reference tone.

Out of scope for 0.1 and not to be added behind flags (TDD §1): other models, arbitrary ODE
scripting, built-in effects or filters, generic oscillator banks or FM matrices, unison, MPE,
microtonal tuning, tempo sync, sequencers, evolutionary patch breeding, audio inputs, MIDI
output, macOS, other plugin formats.

- Stack: native Rust; `clack` (CLAP), `vst3` bindings, `baseview` + `egui-baseview` + `egui`
  (editor), `serde`/`serde_json`. Libraries are infrastructure only; the synthesis is
  implemented here. No plugin framework, no external synth or DSP engine.
- Windows and Ubuntu are built and tested together, never one after the other.

## Where things are

| Path | What it holds |
|---|---|
| `Attractor-TDD.md` | The design and acceptance contract (AT-01 … AT-15). **Authoritative.** |
| `docs/IMPLEMENTATION_PLAN.md` | The nine slices the work is built in, each with scope, invariants, failure model, accepted limitations, verification |
| `docs/adr/0001-*.md` | Scope, boundaries, identities, dependencies, licence, reference SHAs, provenance of adapted files |
| `docs/adr/0002-*.md` | Invariants, failure model, accepted limitations, verification layers |
| `docs/adr/0003-*.md` | Dynamics and pitch: the exact equations, step plan, warm states, seed mixer, readout, Orbit and Tuned formulas, measurements, proposed amendments |
| `docs/adr/0004-*.md` | Anti-aliasing and budget: 2× internal rate, the decimator, latency, masks, DC blocker, ceiling, work bound, CPU targets |
| `docs/adr/0005-*.md` | State, event and thread contract: admission, tie order, note ownership, controllers, transport, state documents |
| `docs/USER_GUIDE.md` | User-facing help; update it with every user-visible change |
| `PROGRESS.md` | Current state, last gate run, open gates, owner decisions, next action. Read it first. |
| `docs/verification/` | Evidence: `README.md` (gate table), `acceptance.md`, `hosts-and-validators.md`, `rawdawg.md`, `rawdawg-host-findings.md`, `bench.md`, `mutation.md`, `listening-manifest.md`, `logs/`, `screenshots/` |

Code (Cargo workspace, toolchain pinned in `rust-toolchain.toml`, every dependency pinned with `=`):

| Crate | Role |
|---|---|
| `crates/core` (`at_core`) | Everything format-independent: parameter schema (`params.rs`), the vector fields (`dynamics/`), bounded RK4 and the fault envelope (`integrator.rs`), warm states and the seed mixer (`seed.rs`), readout (`projection.rs`), the Tuned carrier, masks and DC blocker (`oscillator.rs`), the 2× decimator (`resample.rs`), the shared sine (`trig.rs`), ADSR and smoothing (`envelope.rs`), voices, residuals and note ownership (`voice.rs`), events and MIDI decoding (`midi.rs`), the instrument (`engine.rs`), state and presets (`state.rs`, `presets.rs`), thread transport (`rt.rs`), measurement and offline rendering (`analysis.rs`). `#![forbid(unsafe_code)]`. Acceptance tests `tests/at01_*` … `at07_*`; `tests/common/mod.rs` holds the independent reference (the "oracle"). |
| `crates/editor` (`at_editor`) | The shared egui editor, the `HostPort` trait the adapters implement, preset files, the trajectory and scope views, the embedded window. `tests/at08_editor.rs` drives it with real pointer and keyboard input through `egui_kittest`. |
| `crates/clap` | The CLAP adapter. `tests/at09_clap_abi.rs` loads the built library through `clap_entry`; `tests/at09_clap_gui.rs` embeds the editor in a real X11/Win32 window. |
| `crates/vst3` | The VST3 adapter (processor, controller, view, MIDI mapping). `tests/at10_vst3_abi.rs`, `tests/at10_vst3_gui.rs`. |
| `test-support/` | A counting allocator (`alloc_guard.rs`) and a native test host window (`host_window.rs`), included by tests with `#[path]`. |
| `xtask` | `render`, `listen`, `bench`, `soak`, `package`, `install`, `abi-smoke` (and the development aid `survey`) |
| `scripts/` | `release/` (the release workflow's logic as scripts), `check_pins.py` and `check_test_inventory.py` (CI gates), `test_release_scripts.py` (the negative cases of all of these), `windows_gnu_tests.sh` (the whole suite as Windows executables, from WSL); to come: `mutation_check.py`, `rawdawg_journey.py`, `rawdawg_drive.py` |

`PROGRESS.md` says which of these exist today. A path listed here that is not in the tree yet is
planned work, not finished work.

## How to work

1. **Orient.** Read `PROGRESS.md`, the relevant part of the TDD and the ADRs, the branch and the
   working tree. Read the actual dependency APIs (in `~/.cargo/registry`) and the actual
   Mandelbrot file you adapt before coding against them.
2. **Plan nontrivial features before implementing them.** A plan entry or an ADR defines the
   **scope**, the **invariants**, the **failure model**, the **accepted limitations** and the
   **verification criteria**. Reviews judge findings against these: a counter-example to an
   invariant or the failure model is a defect; a scenario listed as an accepted limitation is
   not.
3. **Work in small vertical slices** (TDD §14): implement the behaviour in `crates/core`, test
   it on the production engine, expose it through the one parameter and state implementation,
   reach it from the editor and both adapters, update the user guide and the evidence, then
   move on. Prove the sound before polishing graphics: render dry WAVs with the production
   engine early and measure them.
4. **Keep the records.** `PROGRESS.md` holds facts only: state, exact commands with exit
   statuses, open gates, blockers and the next action. Update it and `docs/verification/` as you
   go. Record decisions as ADRs.
5. **Do not stop at a plan.** Implement, and continue while time and context allow. Before your
   context runs out, write the exact status and the next concrete action to `PROGRESS.md`.
6. **Ask the owner** only for irreversible or product-level decisions; continue independent work
   meanwhile.

Requirements are not negotiable by implementation convenience:

- Do not silently remove or weaken a requirement, a threshold or a test, hide degraded quality,
  or redefine "done".
- Preserve `Attractor-TDD.md`. To change it, propose an explicit amendment with measured
  evidence (and an ADR when it is a decision); do not rewrite requirements to fit the code.
- **Do not "improve" the dynamics, the Tuned formula or any TDD constant on your own**: the
  equations and fixed coefficients, the Dynamics maps, the time scales `P`, `h_max`, the step
  budget, the readout centres and scales, the phase index 1.5 and second-harmonic weight 0.25,
  the 1/16 Tuned flow scale, the decimator, the latency, the gains and the ceiling. A measured
  shortcoming goes into ADR 0003 or 0004 as a proposed amendment for the owner (one is already
  recorded there); the code changes only after the owner approves.

Dependencies:

- crates.io only, pinned exactly in `Cargo.toml` with `Cargo.lock` committed; no Git
  dependencies. After adding or replacing a crate run `cargo deny check licenses sources` and
  regenerate the notices (`cargo about generate about.hbs -o THIRD-PARTY-NOTICES.md`).
- No copyleft or commercially restricted dependency without owner review.

## Engineering rules

Audio path (`Engine::process` and everything it calls, and the adapters' process callbacks):

- No heap allocation **or deallocation**, mutex acquisition (not even `try_lock`), spin-wait,
  blocking, file or network I/O, formatting or logging, thread creation, or panic. `at06_realtime`
  and the adapters' ABI tests run it under a counting allocator.
- **The engine is a per-frame machine.** For host frame `n` the events at offset `n` are applied,
  then internal samples `2n` and `2n + 1` are computed (two ticks of every voice, smoother and
  envelope), and the frame's output is the 65-tap decimator's result at internal sample `2n`.
  Output never depends on how the host partitions blocks (`at05_events`), and it is **16 frames
  late, always** (`at_core::LATENCY_FRAMES`). 2× and the latency are contract, not performance
  knobs.
- **Smoothers never stop, idle means settled.** Controls glide on every tick, sounding or not (TDD §5).
  `Engine::is_idle()` is true only when nothing sounds, the decimator has drained **and** every
  smoothed control and bend has reached its target; only then may the CLAP adapter sleep. Do not
  snap controls while idle and do not let a host's sleep freeze a glide half way.
- **Admission is all-or-nothing.** `Engine::process` rejects a whole call whose event buffer
  overflowed (more than 4096 events), whose offsets decrease, or that has an offset beyond the
  block length (an offset equal to it is the next call's first frame and is admitted). A rejected call fails closed: none of its events is applied (automation included),
  every note, residual, pedal and bend is dropped, the decimator is cleared, the output is exact
  silence, `rejected_calls` counts it, and the next valid call plays. Single malformed events
  (bad channel or key, non-finite velocity or bend) are dropped and counted; they do not reject
  the call.
- **A zero-frame call is a parameter flush only:** its automation is applied in order, note and
  controller events in it are ignored, no time passes.
- **The solver is never bent to fit.** RK4 in `f64`, one to four equal steps per tick, none
  longer than the model's `h_max`; a request beyond `4·h_max` is capped and flagged. A
  non-finite value or a coordinate beyond ±1000 (the starting state included) is a fault: the
  voice ends through a 5 ms residual fade of its last good contribution and a counter. Nothing
  is clamped back, no Euler fallback, no state wrap. Reaching an equilibrium is not a fault.
- **Warm tables are generated in `Engine::new`** (about 135 000 RK4 steps), never on the audio
  thread; a note-on computes an index and nothing else.
- **One sine, `at_core::trig::sin`,** serves the Thomas field and the Tuned carrier: pure
  double arithmetic (three-part π reduction, degree-21 polynomial), no table, no library call,
  tested to stay within one unit in the last place of `f64::sin` over the solver's envelope.
  It replaced the library sine after a measurement (ADR 0004). Do not swap it, shorten it or
  add a table without a new measurement and a documented error bound in ADR 0004; the
  mathematical function it computes is the contract's `sin`.
- Output stays finite and at or below 0.99 for any admitted input; when nothing sounds and the
  decimator has drained (at most 33 frames) the output is exactly 0.0.
- Everything is prepared off the audio thread and handed over through `crates/core/src/rt.rs`.
  Never hand a mutex to the audio thread, and never let it drop the last reference to anything.

Notes and ownership (`crates/core/src/voice.rs`, ADR 0005):

- 8 voices, 16 residual fade slots, a ledger of 4096 logical notes. A stolen voice's last
  contribution fades over 32 internal samples in a residual that keeps the stolen note's own
  address and reports its note end when the fade is done; a faulted voice fades over 5 ms.
- **Note-offs are scoped to their dialect:** a MIDI note-off only ends a MIDI note-on, a native
  note-off only a native note-on (FIFO among the matches, by note ID when given). **Chokes and
  controllers are not scoped:** they act by address or channel on every origin.
- A stolen or faulted note keeps its ledger entry as a **tombstone** until its key-up, so a late
  note-off never releases a newer note. A note-on that finds the ledger full drops everything
  (voices, residuals, ledger, pedals, all reported as ended), counts an overflow, and **is not
  played**; the next note-on is.
- **CC123** releases every note of the channel, pedal-held ones included, and lifts that
  channel's pedal. CC120 silences the channel at once (voices and residuals). CC121 centres the
  bend and lifts the pedal. A choke is abrupt: no fade beyond the decimator's history.
- Model, Mode and Seed are read at note-on; sounding notes keep theirs. Seed selection is a pure
  function of seed, channel, key and the note-on serial (SplitMix64); never a clock, OS
  randomness or a per-process hash.

One implementation:

- Parameters, their ranges and text, state and presets, note ownership and the DSP exist once,
  in `crates/core`. The adapters translate protocol events into `at_core::midi::EventKind`; the
  editor talks to them only through `HostPort`. Audio through the CLAP and VST3 entry points
  must match the engine for the same canonical events (`at09_*`, `at10_*`,
  `cargo xtask abi-smoke`).
- State and preset documents are validated as a whole and rejected as a whole; a rejected
  document leaves the current patch untouched (`at07_state`). Version 1 rejects unknown,
  missing and duplicate keys, out-of-range values, and fractional values of discrete
  parameters; nothing is clamped or rounded on load.
- **Loading a state on a running engine does not choke notes:** held notes keep playing with
  their latched model and mode, continuous controls glide to the restored values, no phase or
  trajectory is reset. Reset is a separate operation.
- Every `unsafe` block has a `SAFETY:` comment stating its invariants
  (`undocumented_unsafe_blocks` is denied).

Editor:

- Dark only. The phase portrait is drawn from records of the real traced voice's raw state
  (published by the audio thread every 16 frames); the scope from real post-ceiling output
  frames; the meters from real engine telemetry. When nothing sounds an optional preview may be
  traced off the audio thread with the production integrator, and it is labelled as a preview.
  Never a simulation presented as live, never fabricated geometry, never a line drawn across a
  gap of dropped records.
- Model, Mode and Seed are visibly "next note"; Influence is disabled and explained in Orbit;
  the rate cap, protection activity and solver-fault counters are shown.
- Edits reach the host as begin/set/end gestures, exactly once per gesture; host automation and
  state restores update the editor without feedback loops. Opening, closing or starving the
  editor never changes the audio.
- Embedded only (X11 including XWayland, Win32). It needs a working OpenGL driver; without one
  it must refuse to open cleanly and leave audio, parameters and state working (ADR 0002).

## Checks

Run these continuously, and all of them before every commit you push (CI runs the same on Ubuntu
22.04 and Windows 2022):

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo clippy --workspace --all-targets --locked --target x86_64-pc-windows-gnu -- -D warnings   # Windows code, checked from Linux (needs a MinGW-w64 linker)
cargo test --workspace --locked --no-fail-fast    # embedding tests need a display; headless Ubuntu: AT_REQUIRE_DISPLAY=1 xvfb-run -a cargo test --workspace --locked --no-fail-fast
cargo build --workspace --release --locked
cargo deny check licenses sources
cargo xtask package
cargo xtask abi-smoke --package "dist/<package>" --expect-version <workspace version>
python3 scripts/test_release_scripts.py
```

When the change touches them: `python3 scripts/mutation_check.py`, `cargo xtask bench --seconds
10 --out docs/verification/bench.md`, `cargo xtask soak --minutes 30`, `cargo xtask listen --out
artifacts/listening`, and the validators (`clap-validator`, `pluginval`, the VST3 SDK
validator; commands in `docs/verification/hosts-and-validators.md`).

## Tests and evidence

- Tests exercise real behaviour: the production engine, the real exported entry points loaded
  from the built library, the real editor driven by input events. No hard-coded success, fake
  sample buffers, skipped assertions, or mocks presented as working features.
- The numerical tests use an **independent** reference (`crates/core/tests/common`): its own
  derivative code and a finer-step integrator. Never compare a function with itself. Chaotic
  trajectories are compared over short horizons with explicit tolerances and by invariants;
  never assert long-horizon bit identity across platforms.
- Tests that need a display print `NOT RUN` and return when there is none; with
  `AT_REQUIRE_DISPLAY` set (CI) a missing display is a failure. Never turn that into a pass.
- **Mutation-check new tests:** break the behaviour on purpose and confirm the test fails, then
  restore it. Add engine mutations to `scripts/mutation_check.py` (an ODE term, RK4 → Euler, a
  projection, a note-off, an automation offset, the decimator delay, the ceiling, state
  validation, the ABI gate). A test that survives its mutation is not evidence.
- **Never fabricate evidence.** If the environment cannot run a display, real audio devices,
  Windows, real hosts, validators or listening, run what is available, mark the rest `BLOCKED`
  or `NOT RUN` in `PROGRESS.md` with the command that would run it, and continue with
  independent work. Never present a validator as a host pass, a cross-build as an MSVC pass,
  a software-GL run as a GPU run, a rendered file or a spectrum as a listening result, or a dry
  run as a release. Statements about how Attractor sounds are measurements or hypotheses until
  the owner has listened and said so (AT-15).

## Definition of done

- A **feature** is complete only when it is reachable from the editor and from host automation
  in both formats, behaves as the TDD specifies, handles failures, survives save and reload, and
  its tests and evidence pass.
- A **release gate** is passed only when it was exercised. Blocked gates may allow independent
  later work, but they stay open in `PROGRESS.md`.
- Report what passed, what failed, what was not run and what remains. No vague completion
  percentages, and no TODOs presented as finished functionality. While any mandatory gate is
  open, say plainly that the plugin is not release-ready.

## Git, GitHub and safety

- Preserve user work. Never reset, force-push, rewrite pushed history, or delete user files.
- **Commits:** write the summary as what changed and the body as the why; add the attribution
  trailer your tool requires. Work on a branch, not on `main`.
- **Pushes, tags, releases, repository settings:** not authorized by default in this repository.
  Do not push, open pull requests, push a `v*` tag, run the Release workflow (not even its dry
  run) or change settings unless the owner asked for exactly that. An authorization given for
  Mandelbrot, Event Horizon or rawDAWg does not apply here.
- Never access secrets, publish packages, run elevated commands, or install anything system-wide
  without permission. Do not run downloaded third-party binaries on the owner's machine without
  asking. `cargo xtask install` is run only when the owner asks, or into a scratch directory.

## Known pitfalls

- **`HostPort` implementations only queue.** A host may call straight back into the plugin from
  its own callback (`getState` from `endEdit`); host calls made from the editor's thread belong
  in `HostPort::frame_done`.
- **The instrument goes idle, and may sleep.** Unlike Mandelbrot there is no free-running
  modulation: when `Engine::is_idle()` (no voice, no residual, decimator drained) the output is
  exactly zero until a note arrives, and the CLAP adapter may return `SLEEP`. It must wake for
  notes and parameter events, and it must not sleep while a held note is silent (sustain 0, an
  Orbit voice resting on an equilibrium): a held voice is not idle. VST3 silence flags are set
  only for blocks whose samples were all exactly zero.
- **Latency is fixed at 16 frames** in both formats, whatever the patch or mode. Tests that
  compare against a dry reference must account for it; nothing may make it conditional.
- **Editor edits and state restores race.** Edits carry the restore generation they were made in
  (`EditEvent::epoch`); keep that in mind when touching the edit queue, `load`/`setState` or the
  mailbox.
- **Who writes the value the host reads back.** `SharedParams` is written by the editor's
  thread, the main thread (restores) and the audio thread. The order rules are in ADR 0005: the
  editor publishes before it queues, a restore and an edit are serialized by a non-real-time
  mutex, the audio thread republishes the patch when it takes a restore, and nothing a rejected
  call carried may be published.
- **Subnormal numbers.** A DC blocker fed a constant (a system at rest) decays geometrically and
  would spend seconds in the subnormal range, where arithmetic can be a hundred times slower.
  The blocker's state is zeroed below 1e-30 (`oscillator::DC_FLOOR`), parameter values below
  1e-30 are zero at admission (`params::flush_tiny`), and smoothers end on the exact target
  (`envelope::SNAP`). Keep all three when touching those paths.
- **Float-to-integer casts and `ceil`/`floor` are slow in the inner loop** on baseline x86-64
  (saturating conversions, library calls). The step plan is written as comparisons and the
  phase wrap as a compare-and-subtract for that reason. Measure before "optimizing" the voice
  loop (`cargo xtask bench`).
- **Synthetic input in tests** (XTEST, `at10_vst3_gui`, `scripts/rawdawg_drive.py`): wait for
  the server's answer after every fake event (`check()` / `XSync`). A release that is still in
  the socket when the connection closes is lost, and the button stays down for every X client
  on the machine until something releases it.
- **Stale plugin binaries in tests.** The ABI and embedding tests load the library that sits
  next to the test executable (`target/<profile>/deps/`). `target/<profile>/` itself is only
  refreshed by `cargo build` and may be stale.
- **WSL (the development machine).** WSL2 with WSLg, no sound card, no `xvfb-run` installed. Its
  D3D12 OpenGL driver crashes intermittently when GL contexts are created and destroyed (in the
  driver, not in the plugin): run GUI tests and `pluginval` there with
  `LIBGL_ALWAYS_SOFTWARE=1`. Windows test executables cross-built for `x86_64-pc-windows-gnu`
  run natively through WSL interop; that is not an MSVC build.
- **A clipped editor on Windows.** When the host's window is smaller than the editor, `baseview`'s `WM_PAINT`
  handler leaves the clipped part invalid and Windows floods the message loop with paint requests that starve the
  frame timer. The editor validates its whole window in every frame (`crates/editor/src/window.rs`, `paint`);
  keep that call. GitHub's Windows runners have a 1024×768 screen, narrower than the embedding tests' window, so
  the tests are clipped there whether they mean to be or not.
- **Closing the editor is not synchronous on X11 by itself.** `baseview` may return from the close before the
  editor's thread has dropped the editor. `EditorWindow::close` waits for that (bounded); an adapter must not
  change who calls the host for an editor that is closing (the VST3 port's rule is fixed per editor). The race
  shows on one CPU core: `taskset -c 0` on the embedding tests, which CI runs.
- **The test host's message pump is bounded** (`test-support/host_window.rs`, `PUMP_LIMIT`) and the embedding
  tests run under a watchdog that prints the stage and, on Windows, every thread's stack. A wait that cannot time
  out is a job that hangs for its whole timeout.
- **GPU-less Windows machines** (GitHub's runners) offer no usable OpenGL: the editor refuses to
  open there. CI places Mesa's software OpenGL next to the test executables for the embedding
  tests only.
- **GL libraries are pinned on Linux.** After the first editor window, the libraries its GL
  context loaded stay loaded (`RTLD_NODELETE`); unloading them crashes the host on the next
  thread exit.
- **Windows-only lints.** Integer types of the bindings differ per platform, so clippy can pass
  on Linux and fail on Windows: run it for the Windows target too.
- **Exact floats.** `serde_json` needs the `float_roundtrip` feature for state to round-trip
  exactly. Parameters are stored in plain units everywhere; discrete parameters are written as
  integers.
- **`egui-baseview`** needs its `tracing` feature to compile. `rustfmt.toml` sets a width of 140.
- **"ö" in Rössler** is in host-visible value text. CLAP strings are UTF-8 and VST3 strings
  UTF-16; the parser also accepts `Rossler`. Do not truncate value text by bytes.
- **rawDAWg**, when Mandelbrot was verified against it, rendered its offline export without
  third-party plugins, read no plugin output events, sent controllers to CLAP plugins only as
  MIDI, and had no VST3 `IMidiMapping`. Those are historical findings about another revision:
  recheck the current host before repeating any of them
  (`docs/verification/rawdawg-host-findings.md`).
