# ATTRACTOR — Technical Design Document & Acceptance Contract

**Design:** 1.0 · **Target:** 0.1.0 · **Date:** 2026-12-22  
**Product:** Attractor — nonlinear dynamical-system instrument  
**Proposed repository:** `rawdawg-audio/attractor`  
**Platforms:** Windows x64 (MSVC), Ubuntu x86_64 (22.04 minimum)  
**Formats:** CLAP, VST3 · **Proposed license:** AGPL-3.0-or-later

This is a proposed implementation/review contract in the style of Mandelbrot. Requirements and AT identifiers are normative once adopted; examples and Rust type sketches are illustrative. Proposed identities and legal publisher strings require owner confirmation before public distribution. This document does not authorize creating a remote repository, publishing a release, pushing a tag, or modifying sibling projects.

## 1. Product thesis and scope

Attractor is a musical instrument whose oscillations emerge from deterministic nonlinear differential equations. A small number of controls alter the underlying system, its temporal evolution and the projection of its trajectory into sound. It should explore transitions among equilibrium, periodicity, complex oscillation and chaos: unstable organic leads, strange basses, metallic signals, biomechanical pulses, and long evolving drones.

It is **not** a noise generator with an unrelated attractor animation, a conventional synth with a random LFO passing as chaos, or a recreation of Mandelbrot's recursive harmonic tree. Actual integration of the dynamical systems must generate the audible behavior. Provide two explicitly different ways of playing the same systems:

- **Orbit:** sound comes directly from the evolving coordinates. MIDI controls nominal traversal rate; an aperiodic trajectory has no guaranteed fundamental. Some settings settle toward an equilibrium and can be nearly silent.
- **Tuned:** a conventional, phase-continuous MIDI sine carrier is reshaped and phase-modulated by those same integrated coordinates. A stable carrier reference permits playable melodies and chords while dynamics impart evolving timbre. Strong modulation introduces sidebands; do not promise a single perceived pitch at every setting.

A single plugin contains three models: Lorenz, Rössler, Thomas. All three must be audible, visually identifiable and covered by tests; they are not separate plugins. Eight independently evolving polyphonic voices; velocity, ADSR, bend, sustain, deterministic start states, stereo coordinate projections, preset/state handling and embedded editor. Both formats and platforms ship together. Attractor → Event Horizon is an ordinary instrument/insert signal chain; Stargate may visualize the output, but neither sibling is required.

Excluded from v0.1: effects (including reverb, delay, distortion plugins), generic oscillator banks/FM matrices, spectral mutation, cellular automata, gravitational sequencers, evolutionary patch breeding, arbitrary ODE scripting, audio inputs, microtonal tuning/MPE, tempo sync, MIDI output, unison, sample assets, stand-alone app, AU/AAX/VST2/LV2, macOS, native Wayland, cloud services and paid features. No hidden experiments behind flags. Do not introduce a second synth framework or rewrite rawDAWg to accommodate this instrument.

## 2. Reference architecture and repository

Mandelbrot is the primary template. Read its current actual files before coding, record exact commit SHA(s) in ADR 0001 and document every adapted infrastructure component. Relevant references inspected for this design:

- [Mandelbrot repository](https://github.com/rawdawg-audio/mandelbrot): README, AGENTS.md, Mandelbrot-TDD.md, Cargo.toml, crates/{core,editor,clap,vst3}, xtask, CI/release workflows, docs/verification/rawdawg.md.
- [Event Horizon](https://github.com/rawdawg-audio/event-horizon): adjacent effect, license and package conventions.
- [rawDAWg](https://github.com/rawdawg-audio/rawDAWg): docs/PLUGIN_API.md, current source and available host builds; reference host **only**.

The observed Mandelbrot workspace uses Rust 1.99.0, edition 2021, clack-plugin/clack-extensions 0.2.0, vst3 0.3.0, egui 0.37.0, egui-baseview 0.9.0 and baseview 0.4.2. Treat these as the baseline, not a mandate to guess unavailable APIs. Verify actual pinned dependencies, toolchain and licenses; if a change is necessary, record it and use the same version on both platforms. Keep exact dependency pins and committed Cargo.lock. Crates.io only; no git dependencies. No JUCE or external synth engine. Use Mandelbrot infrastructure selectively under the same owner's compatible license, preserving notices and provenance. Never copy rawDAWg code or IDs. Read-only sibling checkouts; no host-specific branches or patches in plugin code.

### 2.1 Layout (mirror Mandelbrot rather than inventing a platform)

```
attractor/
  Attractor-TDD.md
  AGENTS.md
  CLAUDE.md                    # delegates to AGENTS.md
  README.md
  PROGRESS.md
  CHANGELOG.md
  CONTRIBUTING.md
  CODE_OF_CONDUCT.md
  SECURITY.md
  LICENSE
  THIRD-PARTY-NOTICES.md
  Cargo.toml
  Cargo.lock
  rust-toolchain.toml
  deny.toml
  about.hbs
  .cargo/config.toml           # cargo xtask
  .github/
    workflows/ci.yml
    workflows/release.yml
    dependabot.yml
  crates/
    core/
      Cargo.toml
      src/
        lib.rs
        params.rs
        dynamics/{mod,lorenz,rossler,thomas}.rs
        integrator.rs
        projection.rs
        oscillator.rs
        resample.rs
        envelope.rs
        voice.rs
        midi.rs
        engine.rs
        rt.rs
        state.rs
        presets.rs
        analysis.rs
      tests/{at01_*,at02_*,at03_*,at04_*,at05_*,at06_*,at07_*}
      tests/common/mod.rs
    editor/
      Cargo.toml
      src/{lib,ui,port,window,library,trajectory}.rs
      tests/at08_editor.rs
    clap/
      Cargo.toml
      src/...
      tests/{at09_clap_abi,at09_clap_gui}.rs
    vst3/
      Cargo.toml
      src/...
      tests/{at10_vst3_abi,at10_vst3_gui}.rs
  xtask/
    Cargo.toml
    src/...
  test-support/{alloc_guard,host_window}.rs
  scripts/
    check_pins.py
    check_test_inventory.py
    mutation_check.py
    test_release_scripts.py
    release/...
    rawdawg_journey.py
    rawdawg_drive.py
  docs/
    IMPLEMENTATION_PLAN.md
    USER_GUIDE.md
    adr/{0001-scope-identities-license,0002-invariants-failure-model,
         0003-dynamics-and-pitch,0004-antialiasing-and-budget,
         0005-state-event-and-thread-contract}.md
    verification/{README,acceptance,hosts-and-validators,rawdawg,
                  rawdawg-host-findings,bench,mutation,listening-manifest}.md
    verification/{logs,screenshots}/
```

Adjust file granularity where appropriate; do not build a general framework merely to satisfy this tree. Keep core dependency-light and forbid unsafe code there. Editor depends on core; adapters depend on core and editor; core has no host SDK, GUI, DAW, file-system or plugin dependencies. Only adapter boundary/embedding code may require audited unsafe blocks. Each unsafe block has a concrete SAFETY comment; deny undocumented unsafe and unsafe operations in unsafe functions. One parameter schema, event model, state implementation, synthesis engine and editor; never fork DSP by format.

### 2.2 Identity and compatibility

Proposed display name Attractor, vendor `leo-aa88` consistent with Mandelbrot, CLAP ID `com.leo-aa88.attractor`. Assign two unique, immutable VST3 128-bit class IDs (processor, controller) and record values in ADR 0001; check against sibling IDs. State kind `attractor-state`, version 1; preset extension `.attractorpreset`. Packages `attractor-<version>-<linux|windows>-x86_64`, payload `Attractor.clap`, `Attractor.vst3`, LICENSE, notices, INSTALL.txt, SHA256SUMS. Distinct IDs for all params and VST3 MIDI controller mapping IDs. Stable across releases: no recycled IDs, renamed keys, changed meaning, sensitivity or unit without a documented compatible migration. No external services, files or permissions required to play factory presets.

## 3. Dynamics engine (AT-01)

The state is a dimensionless vector s=(x,y,z), evolving in mathematical time τ. Use the actual autonomous ODEs; there is no periodic wrap of the state, per-coordinate clipping inside the vector field, or random forcing to make it look chaotic.

| Model | Differential equations | Fixed coefficients | Dynamics control u ∈ [0,1] | Canonical default |
|---|---|---|---|---|
| Lorenz | x'=σ(y−x); y'=x(ρ−z)−y; z'=xy−βz | σ=10, β=8/3 | ρ=20+20u | ρ=28, u=.4 |
| Rössler | x'=−y−z; y'=x+ay; z'=b+z(x−c) | a=b=.2 | c=2.5+3.5u | c=5.7, u=3.2/3.5 |
| Thomas | x'=sin(y)−bx; y'=sin(z)−by; z'=sin(x)−bz | cyclic symmetry | b=.30−.12u | b=.208186, u=(.30−.208186)/.12 |

These are engineering exploration ranges, not guaranteed mathematically chaotic at every value. Bifurcations may be nonmonotone, and hysteresis, transient behavior and basins of attraction matter. Call the control **Dynamics**, not “percentage chaos”; show the actual coefficient and model name. Smooth u continuously (30 ms) but never substitute another ODE. Rössler's standard parameters and Lorenz's classical parameters agree with J. C. Sprott, [Common Chaotic Systems](https://sprott.physics.wisc.edu/chaos/comchaos.htm) (also references Lorenz 1963 and Rössler 1976); Thomas's equations and example b=.208186 are independently described in [Machine learning for detection of equivariant finite symmetry groups in dynamical systems](https://iopscience.iop.org/article/10.1088/2632-2153/ade04d/meta), §5.1. The sonification and user ranges are original design choices, not results claimed by those references.

### 3.1 Numerical integration

Use f64 classical RK4 with finite arithmetic and a bounded substep budget. For derivative F(s,u):

```
k1 = F(s,u)
k2 = F(s + h*k1/2,u)
k3 = F(s + h*k2/2,u)
k4 = F(s + h*k3,u)
s_next = s + h*(k1 + 2*k2 + 2*k3 + k4)/6
```

Hold the smoothed coefficient constant within an oversampled tick. Fixed internal sample rate f_i=2 f_s. Per-model nominal time scales P={0.8,6.0,10.0} dimensionless units respectively for Lorenz, Rössler and Thomas; these are **reference traversal scales**, not measured periods for all states. Let f=440*2^((MIDI−69+bend)/12) Hz, r=Rate in [.125,4].

- Orbit: target speed v=P*f*r model-time units/s.
- Tuned: v=P*f*r/16, so timbral motion is typically slower relative to the carrier.
- Requested Δτ=v/f_i. For Lorenz use h_max=.01, for Rössler .025, for Thomas .04. Cap Δτ at 4*h_max; steps=ceil(Δτ/h_max) clamped to [1,4], h=Δτ/steps. At zero advance do not integrate. Exactly that bounded time advance is used for the tick, regardless of host buffer size.
- If speed is capped, display a per-voice/aggregate rate-limit flag and actual effective speed. High keys and high Rate may saturate; do not claim exact pitch/transposition in Orbit. Tuned carrier still has independent MIDI tracking even if the flow speed caps.
- Integration tolerances are validated against a finer-step reference in AT-01 before accepting these limits. If the numerical envelope fails, propose a measured explicit amendment to h_max/ranges/caps, not a silent switch to Euler or altered vector fields.

Every derivative, stage and completed state must be finite and remain inside a conservative fault envelope (|coordinate| ≤ 1,000). Never silently clamp a divergent state to the boundary. A fault ends that voice with a bounded 5 ms linear fade from its last good stereo contribution (no further integration), records a solver-fault counter and releases the voice; note ownership is maintained so the subsequent release cannot affect a newer note. Fault recovery is on the next legitimate note-on, using the normal deterministic seed. Ordinary admitted settings must not fault during tested soaks; fault injection tests exercise this behavior. Reaching a stable equilibrium is not a fault. Do not compute Lyapunov exponents in RT; do not claim formal chaos classification based on finite plots.

### 3.2 Initial states and deterministic variation

At prepare time (off RT), generate fixed arrays of 64 warm states/model from the same RK4 at h=.005, canonical coefficients, starts Lorenz (1,1,1), Rössler (1,0,0), Thomas (1,0,0). Integrate 100 model-time units, then retain one state every 2 units. Verify finite/nondegenerate tables against independent reference. A failure prevents activation and provides a diagnostic. No preparation work at each note-on. Canonical warm starts do not eliminate a transient after the coefficient is changed; that is intentional.

Patch Seed is an integer 0..65535 (default 2026). Select table index using a documented stable integer mixer (e.g. SplitMix64) of seed, MIDI channel/key and monotonic note-on serial. Reset serial on full engine reset, not each block or note-off. Never use process time, OS randomness, platform-randomized hash or GUI redraw as entropy. Independent voice trajectories may start at the same table point by chance; do not promise uniqueness. Seed edits affect future notes, not held voices. Re-trigger variation is deterministic for a given event sequence; repeated pitch need not have the same timbre. For identical recorded events and initial patch, renders are deterministic within the same build/target/sample rate; tiny cross-platform floating point differences may diverge into distinct trajectories. Test cross-platform invariants and short-horizon numeric agreement, not long-horizon bit identity.

## 4. Synthesis and audio path (AT-02, AT-03)

### 4.1 Projection

Map evolving state to bounded coordinates using g(t)=t/(1+|t|); this operation is for **readout only**, not the ODE. Use fixed scales/centers (validate/document range):
- Lorenz: g(x/20), g(y/25), g((z−25)/20).
- Rössler: g(x/10), g(y/10), g((z−4)/20).
- Thomas: g(x/4), g(y/4), g(z/4).

Projection p ∈ [0,1] traverses X → Y → Z → X: q=3p, i=floor(q) mod 3, t=fract(q); Q(p)=(1−t)C[i]+t C[(i+1) mod 3]. Endpoints coincide. Smoothing of p operates in the linear parameter domain; moving the slider end-to-end sweeps all three axes. Stereo projects the same physical trajectory, never a fake random pan. Let Q0=Q(p), Q1=Q(fract(p+1/3)), Q2=Q(fract(p+2/3)); effective left=(1−w)Q0+wQ1, right=(1−w)Q0+wQ2 for Width w∈[0,1]. At w=0, both channels use the exact same arithmetic/result and are bit-equal. Projection is smooth at segment boundaries, though derivative may change. No live peak normalization that pumps or converts solver faults to full-scale output.

### 4.2 Orbit signal

For each internal tick, read the projected coordinate(s) from the actual integrated state and pass through voice-local, per-channel DC blocker. A note supplies rate and ADSR, not a hidden regular oscillator. No noise, sample loop, carrier or fallback sine in Orbit. The output may include subharmonics, broadband chaos, long quiet passages or equilibrium. Report rate limit separately from voice count and output level.

### 4.3 Tuned signal

Every active Tuned voice has f64 carrier phase φ∈[0,1), initialized at zero on onset and advanced continuously by f/f_i, modulo 1. Do not reset phase because of bend or parameter changes. At each tick for projected q in either channel and Influence d∈[0,1]:

```
carrier = sin(2πφ)
mutated = .75*sin(2πφ + 1.5*q) + .25*q*sin(4πφ)
s = (1−d)*carrier + d*mutated
```

The second harmonic must be tapered by a raised-cosine frequency mask (2f / f_s: full through .40, zero at .48); similarly attenuate the fundamental near output Nyquist. Apply the fundamental mask to both first-harmonic paths. No harmonic boosting after removal. Use a measured lookup or libm equivalent for sin; preserve accuracy/phase. When d=0, Tuned is the explicit pure-pitch reference. When d>0, the evolving trajectory actually changes phase and spectral distribution; Thomas/Rössler/Lorenz are not merely cosmetic mode labels. Influence is inactive in Orbit and labeled as such in UI/host documentation; it remains a storable automatable parameter. Rate, Dynamics, and Projection affect Orbit directly and Tuned when Influence >0. Do not claim perfect alias suppression or exact perceived pitch under strong modulation.

### 4.4 Gain, DC and oversampling

- Voice-local DC blocker for both modes, y[n]=x[n]−x[n−1]+R*y[n−1], R=exp(−2π·10/f_i); initialize x[-1] to first admitted raw projection/output and y[-1]=0, avoiding a DC step at onset. Clear when voice ends. Finite/denormal guards measured and documented; no FTZ setting that permanently changes host process FP environment.
- Apply ADSR, velocity and fixed headroom before mixing. Velocity factor=(1−sensitivity)+sensitivity*velocity; clamp validated velocity. Fixed per-voice gain 1/4 (no gain change based on current voice count). Master gain default −6 dB, smoothed. Sum only active voices and short bounded steal/fault tails.
- Oversample the entire voice path 2× (including carrier, flow and envelope). Decimate stereo mixed output using a fixed prepared 65-tap symmetric windowed-sinc halfband low-pass, cutoff 0.25 cycles/internal sample, Kaiser β=8, normalized DC gain. Generate coefficients outside RT and test the actual response. Each output n uses FIR result at internal sample index 2n; both internal samples 2n and 2n+1 are computed with that frame's events already applied. Group delay 32 internal samples = 16 host frames; report 16 in both formats, fixed across activation, patches and modes. Verify impulse alignment, passband ripple ≤1 dB through 0.20 cycles/internal sample, stopband attenuation ≥60 dB from .30. No adaptive quality or latency modes in v0.1. The finite filter cannot eliminate all aliasing, especially from aggressive chaotic modulation. Measure alias energy and compare against high-rate references; publish limits.
- After decimation apply a symmetric monotone soft ceiling: linear up to |a|=.85; above, sign(a)*(.85+.14*(1−exp(−(|a|−.85)/.14))). Final safety clamp to ±.99 and finite guard. This is protection, not production coloration; meter pre-ceiling peak, post-ceiling peak and protection activity. Factory listening fixtures should not routinely engage protection. Exact zeros when no voice/tail is active and the FIR history has drained (≤33 host frames after the last nonzero input).
- Max voices 8; independent f64 state and phase for each, fixed preallocated memory. No unbounded per-sample work, malloc/free, locks, file/network I/O, logging/formatting, thread creation, panic or host calls with potentially blocking behavior in RT. All scratch and DSP tables prepared once. Use sample-rate-derived time constants rather than buffer-rate approximations.

## 5. Parameters and modulation (AT-03, AT-07)

One canonical Rust schema maps physical units, normalized values, formatted text, parsing, IDs, flags and defaults. CLAP plain values, VST3 normalized values, GUI editing, state and CLI all go through it. Reject nonfinite input; clamp finite host values to endpoints; round stepped params deterministically. Validate full preset/state rather than silently clamping corrupt documents. All musical parameters automatable except UI-only preferences. A continuous update at sample t starts a one-pole smoothing target change at that sample (internal smoothing coefficient exp(−1/(τ f_i))). No block-size-dependent ramp, phase reset or stale GUI copy. State loads commit the complete patch at the next block boundary as one generation and then use normal continuous/discrete transition rules.

| ID | Stable key / label | Physical domain | Default | Behavior |
|---:|---|---|---|---|
| 100 | model / Attractor | 0 Lorenz, 1 Rössler, 2 Thomas | 1 | note-on latched |
| 101 | mode / Mode | 0 Orbit, 1 Tuned | 1 | note-on latched |
| 102 | dynamics / Dynamics | 0–1 | 3.2/3.5 | 30 ms; model coefficient per §3 |
| 103 | rate / Rate | .125–4×, log mapping | 1 | 20 ms |
| 104 | projection / Projection | 0–1 | 0 | 15 ms |
| 105 | influence / Influence | 0–1 | .65 | 20 ms; Tuned only |
| 106 | width / Stereo Width | 0–1 | .35 | 20 ms |
| 107 | attack_ms / Attack | 2–10,000 ms, log | 20 | continuous segment law |
| 108 | decay_ms / Decay | 2–10,000 ms, log | 250 | continuous segment law |
| 109 | sustain / Sustain | 0–1 | .75 | 10 ms |
| 110 | release_ms / Release | 2–20,000 ms, log | 800 | continuous segment law |
| 111 | velocity / Velocity | 0–1 | .8 | 10 ms |
| 112 | output_db / Output | −60 to +6 dB | −6 | 20 ms in linear amplitude |
| 113 | seed / Seed | integer 0–65535 | 2026 | next note only |

Normalized log parameters use v=min*(max/min)^n; inverse logarithm, endpoint checks. Keep canonical default values, not display-rounded equivalents. Dynamics u remains unchanged when selecting another model; model-specific factory presets provide canonical u. Display u and its actual mapped coefficient; held voices may use the mapped coefficient of their latched model. Explicit tooltip: changes to Model, Mode, Seed affect the next note; no live model crossfade. Other continuous controls work while notes sound. Avoid two model selector params masquerading as one, and do not expose unimplemented MPE/modulation macros.

ADSR: linear attack to 1, decay toward smoothed sustain, sustain tracking, release toward exactly 0. For each stage latch attack/decay/release durations at stage entry (duration rounded to nearest positive internal sample); changes affect the next entry to that stage, sustain moves continuously even mid-decay (interpolate decay from 1 toward current smoothed sustain by elapsed fraction). Release starts from current envelope on key release, including during attack/decay. Sustain pedal defers release; pedal-up enters release. Release always terminates in finite time. Document that envelope time controls are stage-entry latched; do not claim sample-by-sample stage-duration retiming. Pitch bend ±2 semitones per channel via MIDI; 5 ms smoothing in semitones. No persistent MIDI CC/bend in patch; reset clears them.

## 6. Voice and event lifecycle (AT-04, AT-05)

### 6.1 Voice management

Use a fixed-size pool of eight voices plus sixteen fixed residual fade slots, each with its own immutable originating note address. Identity tracks origin/dialect, event port/bus, channel, MIDI key and native note ID when present. Native note IDs/wildcards use the format rules; CLAP native offs/chokes may target by wildcard, active/releasing/tail matches; do not treat wildcard ordinary note-off as panic. MIDI note-on velocity zero = note-off; MIDI repeats on the same key are FIFO among MIDI presses only. VST3 note IDs when nonnegative; key/channel fallback when no ID. Preserve ownership for ended/stolen notes so a late FIFO release cannot release a newer note. Use a bounded outstanding-note ledger (e.g. 4096 records; retain tombstones until release or explicit reset); on ledger exhaustion fail closed (clear voices, ownership and pedal; report overflow; next valid block can play). Document exact native-ID duplicate behavior against actual protocol; do not invent note IDs for hosts that do not provide them.

Allocate lowest-index free voice; otherwise steal releasing voice with lowest envelope, then oldest active voice, with stable ties (voice index). Replace current slot and move its last finite stereo contribution into a residual slot fading over 32 internal samples; no additional ODE instance. Each residual retains its own originating note address and lifecycle. Allocate lowest-index free residual; if all 16 are occupied, terminate the oldest (stable ties by slot) and reuse it, completing its lifecycle notification where required. This pathological burst policy can click but cannot leak notes or prevent selective choke. Fault fade is distinct 5 ms and uses the same fixed residual pool, cleared on choke or panic. Explicit choke silences matched voices and their associated residuals immediately (filter's finite history still drains). Send required native note-end notifications at the correct lifecycle completion per CLAP spec; old note IDs never survive into a new voice. Report notification overflow/failure without unbounded retry.

CC64 channel sustain, CC123 All Notes Off (release notes, clear sustain for that channel as documented), CC120 All Sound Off (cut channel voices/residuals), bend, reset/panic. A true reset clears all voices, residuals, ledger, history, RNG counters and controller state; patch stays loaded. No hanging notes after stop/reset/choke, no resurrection of old events after a load. A normal transport stop is not a substitute for an explicit reset/notes-off by host; sustain behavior follows delivered events. Note-ons do not require transport to be playing.

### 6.2 Timeline and bounded processing

Engine consumes borrowed planar stereo buffers and validated time-ordered events. Support 44.1, 48, 88.2, 96, 176.4, 192 kHz, and 32 kHz; accept other finite rates in [32k,192k] when preparation validated. Reject unsupported rates/layouts explicitly. Event offsets are host-frame indices, apply before both internal ticks. Continuous smoothers/voice phases, FIR phase, and serials persist across calls. For same initial state and admitted event timeline, output identical for arbitrary block partitions (including size 1 and nonpowers of two) on same build/target/rate. No allocating on changed block size; scratch bound negotiated; process larger-than-prepared blocks in chunks with original absolute event offsets where safe.

CLAP preserves host event order at ties. VST3 merge queues/events by sample offset with stable ties: parameter values first, ascending parameter ID, then note event order, mapped CC/bend points as deterministic controller events after musical params and before note events. Document actual ABI mapping and test equivalent canonical event sequences across formats. Zero-frame process is parameter-only flush at offset 0; retain ordered final values, no time advance or note mutation, apply by next rendered sample and include in state queries. Invalid timestamps must never index out of bounds.

Admission bound: max 4096 consumed input events/points per process call, plus bounded host metadata/queue traversal (cap by supported schema and declared point counts); reject malformed counts/order or over-budget input transactionally before audio rendering. For an invalid/overflow call fail closed: discard that call's event changes, cut all voices/ledger/controllers, reset FIR, zero output, increment counter; continue on next valid call. Do not silently drop a release, allocate bigger buffers, or scan unbounded host-owned lists. Engine admission excludes these calls from partition invariance. Test malformed/unknown benign events (ignore unsupported well-formed types while respecting counts), invalid offsets, out-of-range channel/key, null pointers where safe, oversized frames, simultaneous events, MIDI/native overlap, controller queue and overflow. At ABI boundaries validate shape/pointers to the extent permitted by the host contract; no unwinding across FFI.

## 7. Real-time and ownership (AT-06)

An Engine owns voice pool, warm table, prepared FIR, smoothing state, ledger, and output/tail meters. Initialize allocations off RT in prepare, never grow capacity or drop owned heap storage on audio callback. Use fixed arrays or preallocated bounded structures; benchmark actual process path including ABI translators. Core is format-independent; a conceptual signature:

```rust
fn prepare(spec: PrepareSpec, patch: Patch) -> Result<Engine, PrepareError>;
fn process(&mut self, output: StereoBlock<'_>, events: &[TimedEvent]) -> ProcessStatus;
fn reset(&mut self);
fn snapshot_nonrt(&self /* via published RT snapshot */) -> PatchSnapshot;
```

Thread ownership: audio thread alone mutates Engine; main/control thread parses state, manages editor/lifecycle and publishes fixed-size validated patch/control snapshots using a bounded SPSC transport / atomic exchange with documented memory order and slot ownership; never give the audio thread a mutex, even try_lock. No audio thread reference-count final drops, spin-wait, unbounded retries or unsafe seqlock reads of non-atomic memory. A small, documented lock-free IPC implementation or compatible vetted primitive is acceptable. UI telemetry has lossy nonblocking bounded delivery; patch/notes/automation have explicitly lossless admitted semantics or fail-closed admission. Main-thread reading can retry off RT; RT processes at most bounded metadata/copy work. No uncontrolled backlog.

Authority: host automation is base-value authority at each sample; GUI gestures are begin/perform/end via protocol, not writes to an untracked DSP copy. Keep current patch snapshot coherent with host values including active automation and pending zero-frame updates. Successful state load supersedes older pending values, later automation wins; version each load and order pending events/gestures explicitly. Invalid load leaves current state and all pending data untouched. State save while running must represent one coherent parameter generation, not torn combinations; it does not serialize active voices or chaotic trajectory. Loading an active patch retains held notes/latched model and mode, applies new continuous parameters at next block, and resets neither note phase nor flow. Reset semantics are separate. Where protocol requires restart, request on main thread; 16-frame latency remains fixed. Tests cover concurrency, stale callbacks, editor closure, load/reset/flush order, plugin instance isolation.

## 8. Editor and user workflow (AT-08)

Shared native egui/baseview child editor as in Mandelbrot. Dark instrument aesthetic with restrained cyan/amber/magenta accents (Lorenz/Rössler/Thomas distinct), no image assets necessary. Main workflow: load preset, select model/mode, play, watch real trajectory, manipulate Dynamics/Rate/Projection, adjust envelope, save patch. Prioritize large usable controls, labels and numeric values over decorative information. Model/Mode/Seed note-latch behavior visible. Keyboard navigation, accurate hit targets, tooltips, reset-to-default, wheel/drag/text input where appropriate. The plugin must remain operable through generic host parameter UI even when graphics unavailable.

Suggested layout (resizable, initial ~1040×660 logical px, minimum ~760×500 with scroll/reflow; support 100–200% DPI):
- Header: Attractor, preset picker/previous-next, load/save preset, current model/mode, panic button (local all-sound-off command delivered safely).
- Main left ~55%: interactive XY/XZ/YZ phase portrait with optional rotation-free projection tabs, recent trajectory points, model/active-voice label and reset/capped/fault indicator. Default XY; z can be inspected through XZ/YZ. A plotted trajectory is a real sample series; never fabricate geometry, time evolution, or connect samples as if continuous where gaps are dropped.
- Main right: three model selectors, Orbit/Tuned switch, Dynamics with actual rho/c/b, Rate with effective cap flag, Projection, Influence (disabled in Orbit and explanatory), Width.
- Bottom: ADSR sliders and envelope visualization, velocity, master output, seed, actual scope and L/R level meters, active voices, protection and solver-fault counters.
- Factory preset choices and accessible plain labels. No giant decorative animated background; the trajectory is the main graphic.

Live visualization: publish bounded sample records of one selected audible voice's actual raw x,y,z and identity from RT (most recent active voice, stable tie) at a fixed sample-timeline cadence, e.g. every 16 host frames, into a preallocated ring/channel with loss counter; GUI receives up to 2048 recent points, no dependency on redraw rate. Label sampled trajectory and clear series on voice/model changes or dropped discontinuity. UI may project/scale axes off RT; axes/units correct, no forcing coordinates to fit by modifying audio state. Scope uses bounded actual post-ceiling samples; meters use actual DSP measurements. When no active voice, show an optional **preview** traced using the same production dynamics integrator in non-RT with current patch, a fixed seed and explicitly labeled model-time window; cancel/rate-limit expensive previews. Never present idle preview as live signal. Cap render history and refresh ≤60 Hz. GUI open/close or telemetry pressure must not change produced audio.

Host UI tests exercise real click, drag, text and keyboard, edit gestures and undo interaction via host, preset load, note-latched selector while playing, real plot update, scale/resizing, hide/show/reopen, child reparent behavior allowed by format, teardown while callback pending, no display and offline render. Native Windows parent HWND and Ubuntu X11/XWayland supported where API allows. Do not advertise other window APIs. Use actual test screenshots at minimum and default sizes; inspect them for clipping. No UI dependency required for core tests.

## 9. State, presets and listening (AT-07, AT-11)

Canonical UTF-8 JSON schema (strict version 1, max 64 KiB bounded before parse):
```json
{
  "kind": "attractor-state",
  "version": 1,
  "params": {
    "model": 1, "mode": 1, "dynamics": 0.9142857142857143,
    "rate": 1.0, "projection": 0.0, "influence": 0.65,
    "width": 0.35, "attack_ms": 20, "decay_ms": 250,
    "sustain": 0.75, "release_ms": 800, "velocity": 0.8,
    "output_db": -6, "seed": 2026
  }
}
```
All fields required; reject duplicate keys, unknown keys, unsupported kind/version, incorrect types, nonfinite/out-of-range values, missing fields, trailing non-whitespace and oversized/truncated payloads. Discrete numeric fields must be integral. Persist exact canonical values, not knob display text. Presets wrap the same validated patch with a bounded UTF-8 name (≤128 bytes) and optional description (≤512 bytes); separate preset kind/version; no executable code, sample files or absolute paths. State includes seed but not transient voices, flow states, CC/bend, meters or UI window state. Host recall restores playable patch, not a sample-exact mid-note continuation. Keep UI prefs separate; safe atomic file write (temp file in same dir then rename/replace); errors preserve current patch and old file. Native save/load tests include both formats and cross-format payload/patch compatibility.

Ship ≥15 musically distinct **hand-curated** factory presets (at least 3 per model, ≥5 Orbit and ≥5 Tuned). Names/directions below are targets, not claims before listening:
- Lorenz: Butterfly Engine (Orbit), Edge of Order (Orbit), Double Scroll Choir (Tuned), Magnetic Growl (Tuned), Event Disturbance (Orbit).
- Rössler: Spiral Bass (Tuned), Folded Signal (Orbit), Period Doubling (Orbit; name only if measured behavior warrants it), Tidal Lead (Tuned), Slow Collapse (Tuned).
- Thomas: Cyclic Glass (Tuned), Labyrinth (Orbit), Symmetry Break (Orbit), Alien Reed (Tuned), Pendular Veil (Tuned).

Choose final u/rate/projection/ADSR/width/influence by listening and measurements, not arbitrary random values. Ensure default preset produces immediate identifiable tone with moderate gain; no default requires an effect to be audible. Orbit presets intended as playable sounds must not unintentionally converge to silence. Equilibrium demonstration may exist as explicitly named diagnostic fixture, not filler preset. Presets must not routinely hit protection or fault/cap on their documented demo notes; intentional caps disclose tradeoff. Name/metadata reflect verified behavior. For each render C2, A3, A4, high note, repeated same note, held chord, release, sustained drone, parameter sweeps and seeded replay as applicable. Use production engine for WAV renders (no host/GUI or audio device) with metadata JSON (preset, seed, rates, event timeline, commit/target, peak/RMS, faults/caps, WAV hash). CLI listening album contains dry sound first; optional owner-performed Event Horizon routing demonstrates complementarity, not an Attractor dependency. Do not assert human listening from numeric tests; maintain manual listening gate OWNER REVIEW / NOT RUN until heard and recorded. No invented perceptual quality.

## 10. Format adapters and host acceptance (AT-09, AT-10, AT-14)

Common instrument contract: no audio input bus, one stereo output, one note/event input, no MIDI output (CLAP lifecycle note-end messages excepted), 32-bit planar float host buffers required; reject unsupported sample format or arrangement (do not advertise f64 processing merely because internal math is f64). Audio overwrites every supplied output sample, flags accurate. Advertise instrument, not effect. Report fixed 16-frame latency and conservative finite tail of maximum release 20 s + residual fade/filter allowance (e.g. ceil(20.01*f_s)+33 frames; include fixed latency as needed per API). Held note => processing continues; CLAP sleeps only when engine, residuals and filter idle, and wakes for notes/params. Proper lifecycle and thread affinity; sanitize unsupported events. No panic crosses ABI.

- **CLAP:** real clap_entry/factory/descriptor, lifecycle, audio/note ports, supported native and MIDI note dialects, params with proper gesture/flush/rescan, state, latency, tail, GUI and timer as supported. Correct note IDs, wildcard off/choke and NOTE_END notifications. Do not advertise unsupported modulation/expression.
- **VST3:** real GetPluginFactory, one processor/controller pair with separate stable IDs, correct component/controller state exchange, setupProcessing/setBusArrangements/setActive/setProcessing, sample-offset parameter queues and note events, MIDI controller assignments for CC64/120/123 and pitch bend where supported by pinned API, accurate silence flags, latency/tail, embedded IPlugView; no fake buses or incorrect COM ownership. Test no-samples flush, isolated controller/processor, state-generation ordering and destruction.
- Use real dynamically loaded packaged binaries, not a test-only substitute or direct Rust function in place of entrypoint. Exercise both native ABI and independent external validator (clap-validator and official VST3 validator when available; record versions and exact commands). Compare real ABI audio with identical canonical core events, bit-for-bit where format value conversion yields identical physical values; otherwise compare short horizon with explicit tolerance and verify long-horizon statistical invariants, never hide parameter conversion drift behind chaos. Include fixed normalized values chosen to map exactly and note timing. Both adapters process under allocation/deallocation guard.

Reference host journey: use isolated rawDAWg settings/data/catalog, per-user temporary install folders and copies of projects, on both formats; record exact rawDAWg revision/build. Scan, verify instrument metadata and no quarantine, add track, open editor, trigger MIDI pattern, see nonidle audio, manipulate controls from GUI and host, save, close, reopen, verify patch and audio, route through Event Horizon insertion optionally if available. Check playback, note-off, polyphony, reset, host automation if supported, bend/sustain and offline export if supported. Mandelbrot's reference-host verification recorded older host restrictions (offline export omitted third-party audio; VST3 pitch bend/sustain path not delivered). These are historical findings, not assumed current facts. Recheck current host; if still broken, record minimal standard-plugin reproduction and independent ABI/host evidence, do not patch rawDAWg or special-case it. Do not write actual owner's Windows profile; use disposable account/isolated machine or mark NOT RUN. Use another approved format-capable host or independent validators where possible. Tests must distinguish screenshots/meters from audible listening.

## 11. Verification and acceptance matrix

Implement tests with production core and independent mathematical oracle (do not compare a function against itself). Keep evidence in docs/verification. PASS/FAIL/NOT RUN/BLOCKED, exact command/exit code, git SHA, CPU/OS/sample rate, artifact paths. Do not declare PASS from code inspection, a mock, an omitted test or stale data.

| Gate | Required tests and success criterion |
|---|---|
| AT-01 Dynamics | Analytic derivative fixtures for all models; RK4 hand/reference step fixtures; convergence against small-step RK4 or independent high-order offline solver over short finite horizon (e.g. ≤1 model-time unit starting at canonical warm states), measured error relative to state norm; max normalized trajectory error 1e−3 at chosen limits, norm error divided by max(1, norm(reference state)); step-halving convergence until roundoff; canonical trajectory vs known qualitative attractor geometry; Thomas cyclic symmetry; fixed-point fixtures; different starts diverge in known chaotic settings (finite-time evidence, not proof); no faults in admitted canonical/range-grid simulations. |
| AT-02 Sonification | With same events and seed, swapping model/dynamics/projection produces measurable changed signal (not just loudness); influence=0 Tuned behaves as pure carrier; raw Orbit has nonzero variance for canonical presets, no hidden carrier, settles for documented equilibrium case; scope equals production samples; output/DC bounds; stereo Width=0 channels identical. |
| AT-03 Pitch/audio | Tuned influence=0 A2/A3/A4/A5 at 44.1–192k: dominant frequency within 2 cents after attack, pitch bend endpoints within 3 cents after settling, semitone/octave tracking, steady phase; tuned presets with nonzero influence retain usable pitch reference by listening. Orbit effective rate increases with MIDI/rate until explicit cap, not falsely judged by pitch detector. Test harmonic taper, oversampling FIR response, exact 16-frame impulse delay, high-note sweeps, DC < −50 dBFS on sustained reference fixtures after settling (exclude slow signal/short-window mean bias, publish windows), pre/post-ceiling, no NaN/Inf and peak ≤.99. Compare aggressive alias behavior vs 8× offline reference and report folded-band residual with measured method; do not promise ideal bandlimiting. |
| AT-04 Voices | Polyphony 1–8+, deterministic steals/ties, same-key repeats and late offs for stolen/failed notes, velocity zero, sustain channel isolation, release during attack, note ID/wildcard off and choke, CC120/123, reset/panic, fault fade, ledger overflow, no stuck notes or leaked note IDs, exact idle after declared tail. |
| AT-05 Events | Sample-accurate notes/bends/automation/CC; randomized and adversarial partitions (1, 7, 64, 127, 256, 511, 1024, random) identical across all supported named rates for admitted timeline on same target; zero frame flush, block-size changes, same-offset order, boundary offsets, reactivation/reset and malformed/over-budget behavior. |
| AT-06 RT | Counting allocator tests for allocate AND free on core + actual ABI process/reset/flush paths under dense notes/automation, fault, steal, telemetry, oversized-but-valid buffers; zero allocations/frees; bounded operation counts, no locks/I/O/panic. Performance methodology in §13. |
| AT-07 State | Stable schema/ID golden fixtures; malformed, duplicate, oversized, unsupported and corrupt state rejected atomically; coherent concurrent queries; active load, save, reset/flush, stale-generation races; identical replay on restore/reset, portable preset and patch across CLAP/VST3 and OS; no playing-voice serialization. |
| AT-08 Editor | Real control input via egui test harness, live output and trajectory coherence, correct disabled/latched controls, presets, gestures, resize/DPI/scroll, no clipping, actual parent native window embedding lifecycle. Audio identical with editor closed/open under telemetry drops. |
| AT-09 CLAP | Dynamic library/factory metadata/lifecycle, actual events and offsets, parameter gestures/rescan/state, native/MIDI note lifecycles, sleep/wake, GUI/validator, core parity and no allocations. |
| AT-10 VST3 | Real component/controller/processor/GUI and metadata/lifecycle, stereo/f32 negotiation, parameter queues, MIDI mapping, zero frames, state/order, latency/silence/tail and dynamic ABI core parity. Validator run or honest open gate. |
| AT-11 Presets | ≥15 valid distinct presets, all requested model/mode coverage; WAVs/manifest, no fault/nonfinite, default produces audio, no excessive ceiling; automated measurements and owner dry audition. |
| AT-12 Resilience | Random seeds/models/patches, legal extremes, sweeps, repeated load/unload, malformed ABI inputs safely testable, injected nonfinite solver stage, 30-min full engine/adapters soak with max polyphony/automation, independent instance/cross-thread tests. |
| AT-13 Build/release | Clean pinned builds/tests on both OSes, exact payload, checksums and unpacked real ABI smoke, license audit, release negative tests, no publication without authorization; dry run verified. |
| AT-14 Host integration | rawDAWg journey both formats, isolated settings, independent standard host/validator evidence, honest host defects; no modification/integration dependency. |
| AT-15 Musical review | Owner listening on actual output: expressive dynamics, 3 engines discernible, Tuned useful in melody/chord, Orbit interesting at low rates, stereo, articulation, predictable gain, useful controls and accurate visualization. Explicit signed-off feedback required before public release. |

Add seeded property tests that exercise all params, extreme rates, repeated presses, patch restore and invalid data. Fixed-point test may bypass public seed initialization in an internal numerical unit test; production should not inject test-only behavior. Independent reference integrator and analysis may allocate off RT; do not use it in playback. Mutation tests must demonstrate failures when disabling an ODE term, replacing RK4 with Euler, ignoring a projection or note-off, moving automation to block boundary, skipping antialias/filter delay, bypassing ceiling, removing state validation, or weakening real ABI gate. Test inventory script checks all required targets executed; a skipped editor/validator is an open gate unless explicitly outside a required environment.

## 12. CLI, packaging, license and CI (AT-13)

Mirror Mandelbrot commands:
```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
AT_REQUIRE_DISPLAY=1 xvfb-run -a cargo test --workspace --locked --no-fail-fast
cargo build --workspace --release --locked
cargo xtask render --preset "Spiral Bass" --input chord --seconds 12 --out spiral.wav
cargo xtask listen --out artifacts/listening
cargo xtask bench --seconds 10 --out docs/verification/bench.md
cargo xtask soak --minutes 30
cargo xtask package
cargo xtask abi-smoke --package dist/attractor-0.1.0-linux-x86_64 --expect-version 0.1.0
cargo xtask install --from dist/attractor-0.1.0-linux-x86_64
```
Commands support help, structured failure exit codes, explicit output directories and no implicit install/publish. Render uses core, time-stamped event fixtures, optional sample rate/seed/preset, bounded duration/output validation. Bench distinguishes scenarios; soak asserts finite/peak/no unexpected faults and allocation bounds. Package conventional platform CLAP and VST3 bundle names/architecture layout, package license/notices/install instructions/checksums, verify archive after unpacking and run real ABI smoke; install verified payload into user plugin folder, refuse overwrite unless explicit --force and support isolated custom folders. No admin privileges. Same host installation paths as Mandelbrot (Linux ~/.clap and ~/.vst3; Windows per-user Common CLAP/VST3). No unverified third-party binaries shipped.

Pin toolchain/dependencies/actions and verify actual license terms and SDK/bindings. Cargo deny license/source check; notices regenerated (cargo about or verified equivalent). Record adapted infrastructure provenance and original mathematical references. Owner approves publisher identity/signing; unsigned archives clearly labeled. No remote download in playback.

CI: pull requests, main, optional workflow dispatch; native Ubuntu 22.04 + Windows 2022 runners, fmt/clippy, full locked tests, native embedded window tests (Xvfb required on Linux, real Windows GUI test environment), builds, package and real ABI smoke, schema/ID/pin/test inventory checks and license audit. On shared runners benchmarks informational; keep logs/artifacts per OS. Release workflow follows Mandelbrot: manual dispatch version bump/dry run or semver tag, resolve commit and green full CI for that exact SHA, isolated version stamping without external lock dependency graph change, build both archives and verify; no release after failed gate. Least privilege read by default, only authorized publish job contents:write, concurrency guard, dry run creates no tag or release. Negative test wrong version, failed CI, missing/malformed extra payload, checksum corruption and external lock graph change. No commits pushed by workflow. Owner explicitly authorizes publication after open gates resolved.

## 13. Performance budget and evidence (AT-06, AT-12)

At 48 kHz/256 frames deadline is 5.333 ms. Initial release target on disclosed representative x64 machine (physical dedicated CPU/normal power, not shared CI): eight voices, 2×, worst admitted models/timing, automation, stereo, telemetry on: p99 ≤ 1.6 ms, p99.9 ≤ 2.7 ms, zero missed 5.333 ms deadlines during measured 10-min steady run. Measure actual ABI and core, not a dummy loop. Also profile 48k/64, 96k/256, 192k/256 and 1/16 frames, with one voice, eight voices, fault/steal and dense messages (separate adversarial event-burst benchmarks; don't claim 4096 events meet ordinary desktop deadline without measurement). Record maximum, p50/p95/p99/p99.9, allocation counts, sample rate, block length, CPU/compiler/target, GUI state, effective rate caps and event scenario. Report deadlines at other rates and target real-time viability; 192k increases load materially and warrants measured hardware-specific disclosure. Shared CI numbers cannot certify real-time performance.

Hard work bound per active voice/internal tick is ≤4 RK4 steps (≤16 derivative evaluations); with 8 voices and 2×: ≤256 derivative evaluations/output sample plus fixed mixing/filter/telemetry and admitted event work. Optimize measured bottlenecks with cached invariants, bounded lookup tables, branch specialization or measured SIMD; no shortcut that alters the equations, disables voices/models, lowers oversampling, omits event offsets, changes rate cap, or substitutes math except where equivalent within documented error. No premature elaborate architecture. If target is not met, report real bottleneck and propose explicit scope/budget amendment rather than quietly degrade. The performance targets, nominal rate scales and numerical thresholds are design hypotheses, not measured results of this document.

## 14. Implementation order and review

Build both platform/format adapters from shared core in vertical slices and keep milestones reviewable:
1. AT-00 orient, inspect references/AGENTS, verify toolchain/APIs, initialize workspace, ADRs, CI skeleton, exact IDs, PROGRESS and test inventory. No remote writes.
2. AT-01 numerical core + independent oracle, canonical seeds, stability/range grid; small offline trajectory metrics.
3. AT-02/03 first full playable engine, Orbit and Tuned, resampling, ADSR, projection, safe output; add initial dry renders early. Tune via evidence, not random graphics.
4. AT-04/05/06 voice/event semantics, deterministic timeline, RT ownership, allocation tests and initial budget measurements.
5. AT-07 state and presets, round-trip/races; CLI render/listen. Every model has useful draft patches.
6. AT-09/10 real instrument adapters, ABI tests and package smoke; prove both can play before polishing graphics.
7. AT-08 shared editor + native embedding/gestures, true visualization and screenshots; complete preset listening set (AT-11).
8. AT-12/13 stress, mutation, cross-platform packaging, CI/release dry-run, docs and installation; AT-14 isolated host journey.
9. AT-15 owner dry listening, record issues, fix and rerun relevant gates; final review of contract and exact release artifacts.

For each slice: define scope, invariants, failure model, accepted limitations and verification; write failing tests first where feasible, implement against production, run relevant checks, update ADR if decision changed, user guide and evidence. Update PROGRESS truthfully with exact last passing/failing command, blockers/open gates and next step. Continue independent work if a single platform/host is blocked; never mark missing platform PASS, do not endlessly rewrite working code to fix hypothetical behavior outside the admitted contract. Do not silently amend the TDD to fit implementation; propose explicit change and owner approval for product compromises.

### Release definition of done

Source and lockfile committed locally/ready for review, complete functioning CLAP and VST3 on Windows and Ubuntu, production engine + editor + factory patch set, tests/bench/listening artifacts, package/install/CI release machinery, all mandatory gates passing or explicitly blocked and unambiguously marked not release-ready. No mockups, scaffold-only deliverables, fake validator/host evidence, invented listening feedback or implicit publication. Provide exact instructions to build, install, find Attractor in a host, play, route to Event Horizon, inspect verification and reproduce failures.

## 15. Owner decisions and known risks

Defaults proposed here rather than yet confirmed: three named models, eight voices, Orbit/Tuned architecture, fixed 2× oversampling/latency, platform scope, identity/license, parameter ranges, preset names, numerical and CPU targets. Validate with production prototypes; numerical integration and aliasing are genuine engineering risks. In particular, raw Lorenz/Rössler/Thomas trajectories are not oscillators with stable MIDI pitch, some regimes settle to equilibria, and high-pitch flow integration must be capped. Those limitations are part of the product and exposed in the UI. A technically correct attractor may sound uninteresting; the owner listening gate is not optional marketing polish. Prioritize sound and reliability over expanding the model list or adding effects.
