# ADR 0001 — Scope, boundaries, identities, dependencies and licence

Status: accepted for implementation; identities and licence await owner confirmation · 2026-12-22
Contract: [Attractor-TDD.md](../../Attractor-TDD.md) §1, §2, §12

## Scope

Attractor is an independent polyphonic instrument for Windows x64 and Ubuntu x86_64, to be shipped as CLAP and VST3.
Its one distinctive feature is that the sound is produced by integrating three dynamical systems in real time
(Lorenz, Rössler, Thomas; ADR 0003), played by eight voices in two modes: **Orbit** (the projected coordinates are
the signal) and **Tuned** (a MIDI-tuned sine carrier reshaped by the same trajectory).

Not in 0.1, and not to be added behind flags (TDD §1): effects (reverb, delay, distortion) and filters, generic
oscillator banks or FM matrices, spectral mutation, cellular automata, gravitational sequencers, evolutionary patch
breeding, arbitrary ODE scripting, further models, audio inputs, microtonal tuning, MPE and per-note expression,
tempo sync, MIDI output, unison, sample assets, a standalone application, AU/AAX/VST2/LV2, macOS, native Wayland,
network access, telemetry, paid features.

## Boundaries with the reference repositories

| Repository | Role here | State when read (2026-12-22, `git rev-parse HEAD` in the local checkout) |
|---|---|---|
| Mandelbrot, `rawdawg-audio/mandelbrot` | **Primary template**: repository structure, core boundaries, transport, adapters, editor embedding, tools, scripts, CI and release | `039e02af8579c18e4e616513c8c4cdb680c20ad9`, branch `impl/mandelbrot-v0.1`, clean working tree |
| Event Horizon, `rawdawg-audio/event-horizon` | Sibling effect: convention and routing reference only | `f45c0a21eaa9ae2613f03777c1ddf92bba8ab62f`, branch `main`, clean working tree |
| rawDAWg, `rawdawg-audio/rawDAWg` | Reference **host** only | `ff30669a90f9cb73ea214b7038f91e564a6c8daa`, branch `feat/piano-roll-note-pointers`, with uncommitted owner edits in progress (read and left alone) |

None was modified, committed to or built into Attractor. Nothing in this repository links to, vendors or depends on
any of them; no rawDAWg ID, project format or private protocol is used; the plugin has no host-specific code path.
The rawDAWg revision that is actually run for the host journey is recorded with that evidence
(`docs/verification/rawdawg.md`), because the checkout moves while this work is in progress.

**No rawDAWg code was copied.** **Adapted from Mandelbrot** at the commit above (same owner, same licence,
authorized by the task). The list is kept current as files are adapted:

| Here | From Mandelbrot | What was kept, what changed |
|---|---|---|
| `rust-toolchain.toml`, `rustfmt.toml`, `deny.toml`, `about.toml`, `about.hbs`, `.gitattributes`, `.cargo/config.toml`, workspace lints and profiles in `Cargo.toml` | same files | verbatim policy (product name in `about.hbs`) |
| `test-support/alloc_guard.rs`, `test-support/host_window.rs` | same files | the counting allocator and the native test window; environment variable renamed to `AT_REQUIRE_DISPLAY` |
| `crates/core/src/rt.rs` | `rt.rs` | `SharedParams`, `EditQueue`, `EditBacklog`, `RestoreMailbox` and the generation rules kept; the meter generalized to a word array under the same sequence lock; `SpscRing` and `Telemetry` (trajectory and scope rings) are new |
| `crates/core/src/state.rs` | `state.rs` | the duplicate-key-refusing JSON reader; the schema (`kind`, integral discrete fields, optional preset description) is new |
| `crates/core/src/midi.rs` | `midi.rs` | the event model, MIDI 1.0 decoding and the bounded buffer; extended with `Origin` (MIDI or native) and a ranked, allocation-free sort; overflow no longer keeps final automation values |
| `crates/core/src/envelope.rs`, `analysis.rs`, the ledger and note-end patterns in `voice.rs`, the call timeline and soft ceiling in `engine.rs` | `envelope.rs`, `analysis.rs`, `voice.rs`, `engine.rs` | patterns and helper code (smoother with exact arrival, timeline rendering, FFT measurement, FIFO note ownership); the envelope law, residual pool, 4096-entry ledger with tombstones, admission and everything about the signal are new |
| `xtask/` (`main.rs`, `scenario.rs`, `build.rs`) | same files | command structure, argument reader, WAV writer, scenario builder; scenarios and reports rewritten |
| `scripts/check_pins.py`, `check_test_inventory.py`, `test_release_scripts.py`, `windows_gnu_tests.sh`, `scripts/release/*` | same files | logic verbatim; names, test-target lists and expectations for this workspace |
| `.github/` (workflows, Dependabot, issue and pull-request templates), `CONTRIBUTING.md`, `CODE_OF_CONDUCT.md`, `SECURITY.md`, `CODEOWNERS`, `AGENTS.md`, `CLAUDE.md`, the layout of `docs/` | same files | structure and policy text, rewritten for this product |
| *to be extended* | `crates/editor`, `crates/clap`, `crates/vst3`, the rest of `xtask`, `scripts/mutation_check.py`, `scripts/rawdawg_*.py` | recorded here when each is adapted |

Mandelbrot's own ADR 0001 records which of these it had adapted from Event Horizon; that provenance carries over.
The dynamics, the integrator, the readout, both synthesis modes, the decimator, the voice and residual logic, the
parameter schema and every acceptance test are new.

## Workspace

| Crate | Role | May depend on |
|---|---|---|
| `crates/core` (`at_core`) | equations, RK4, synthesis, voices, note ownership, parameter schema, state/preset format, lock-free transport, analysis | `serde`, `serde_json` — no host SDK, UI or platform code; `#![forbid(unsafe_code)]` |
| `crates/editor` (`at_editor`) | the one editor: egui UI, `HostPort`, preset files, trajectory and scope views, child-window embedding | core, `egui`, `egui-baseview`, `baseview`, `raw-window-handle` |
| `crates/clap` | CLAP entry/factory and extensions | core, editor, `clack-plugin`, `clack-extensions` |
| `crates/vst3` | VST3 factory, processor, controller, view | core, editor, `vst3` |
| `xtask` | render, listening set, bench, soak, package, install, ABI smoke | core, the vst3 crate (for class IDs), `clack-host`, `vst3`, `libloading`, `hound`, `sha2` |

One core, one editor, two thin adapters. No plugin framework is written or adopted. Today the workspace holds
`crates/core` and `xtask`; the other members are added in their slices (`docs/IMPLEMENTATION_PLAN.md`).

## Stable identities (immutable once released)

| Item | Value |
|---|---|
| Product name | `Attractor` |
| Vendor | `leo-aa88` |
| CLAP ID | `com.leo-aa88.attractor` |
| CLAP features | `instrument`, `synthesizer`, `stereo` (not `audio-effect`) |
| VST3 processor class ID | `1CD9111E93BB470FB82722B8B3ABC044` |
| VST3 controller class ID | `2697D44AE54047DB9B1E3E6BE6DAB6FA` |
| VST3 sub-categories | `Instrument\|Synth` |
| Parameter IDs / keys | 100–113, see `crates/core/src/params.rs` (append-only; pinned by `stable_schema_snapshot`) |
| VST3 MIDI-controller parameter IDs | `1000 + 5·channel + k`, channel 0–15, k: 0 pitch bend, 1 sustain (CC64), 2 all sound off (CC120), 3 reset controllers (CC121), 4 all notes off (CC123); 1000…1079. Hidden, not automatable, never serialized |
| State document | kind `attractor-state`, version 1, the same bytes for CLAP and both VST3 streams |
| Preset document | kind `attractor-preset`, version 1, extension `.attractorpreset` |
| Bundles and packages | `Attractor.clap`, `Attractor.vst3`, `attractor-<version>-<linux\|windows>-x86_64` |
| Fixed latency | 16 frames in both formats (ADR 0004) |

The parameter table (ID, key, label, range, default, mapping, behaviour) is TDD §5 and is implemented once, in
`crates/core/src/params.rs`:

| ID | Key | ID | Key |
|---:|---|---:|---|
| 100 | `model` | 107 | `attack_ms` |
| 101 | `mode` | 108 | `decay_ms` |
| 102 | `dynamics` | 109 | `sustain` |
| 103 | `rate` | 110 | `release_ms` |
| 104 | `projection` | 111 | `velocity` |
| 105 | `influence` | 112 | `output_db` |
| 106 | `width` | 113 | `seed` |

**VST3 class IDs.** Both were generated with a random (version 4) UUID generator on 2026-12-22. The canonical form
is the 32 hexadecimal digits above, read as four big-endian 32-bit words, exactly as Steinberg's `INLINE_UID` takes
them:

* processor `uid(0x1CD9111E, 0x93BB470F, 0xB82722B8, 0xB3ABC044)`
* controller `uid(0x2697D44A, 0xE54047DB, 0x9B1E3E6B, 0xE6DAB6FA)`

The 16 bytes of each `TUID` in memory are

| | Linux (the digits in order) | Windows (COM-compatible GUID layout) |
|---|---|---|
| processor | `1C D9 11 1E 93 BB 47 0F B8 27 22 B8 B3 AB C0 44` | `1E 11 D9 1C BB 93 0F 47 B8 27 22 B8 B3 AB C0 44` |
| controller | `26 97 D4 4A E5 40 47 DB 9B 1E 3E 6B E6 DA B6 FA` | `4A D4 97 26 40 E5 DB 47 9B 1E 3E 6B E6 DA B6 FA` |

Hosts display and store the canonical form on both systems. The VST3 ABI tests are to pin both layouts.

**Uniqueness.** On 2026-12-22 a case-insensitive `grep -r` over the local checkouts of Mandelbrot, Event Horizon and
rawDAWg (build and `.git` directories excluded) found **no** occurrence of either 32-digit class ID, of any of their
eight 32-bit words, of `com.leo-aa88.attractor`, or of `attractor-state`. The siblings' own class IDs are different
values (Mandelbrot `7F68D91F…` / `27C5C640…`, Event Horizon `00414361…` / `637F70B6…`). Parameter IDs 100–113 and
controller IDs 1000–1079 are in the same numeric ranges Mandelbrot uses; parameter IDs are scoped to a plugin, so
this is not a collision.

**Owner confirmation needed before the first public release** (all implemented exactly as the TDD proposes):

1. Vendor `leo-aa88` and CLAP ID `com.leo-aa88.attractor` (the precedent of Mandelbrot and Event Horizon, which kept
   `leo-aa88` under the `rawdawg-audio` organization).
2. The two VST3 class IDs above.
3. The licence expression (below).
4. Signing and the legal publisher identity. Packages are unsigned and say so.

## Dependencies (pinned in `Cargo.toml`, locked in `Cargo.lock`; all from crates.io, no Git dependencies)

The pins are Mandelbrot's, so both instruments are tested with the same bindings. A crate enters `Cargo.toml` when
the crate that uses it is added to the workspace.

| Crate | Version | Why | Licence | In the workspace now |
|---|---|---|---|---|
| `serde`, `serde_json` (`float_roundtrip`) | 1.0.230 / 1.0.157 | state and preset documents | MIT OR Apache-2.0 | yes |
| `hound` | 3.5.1 | WAV files (tools only) | Apache-2.0 | yes |
| `clack-plugin`, `clack-extensions` (+ `clack-common`, `clap-sys`) | 0.2.0 | safe CLAP bindings (`audio-ports`, `note-ports`, `params`, `state`, `latency`, `tail`, `gui`, `timer`) | MIT OR Apache-2.0 | with `crates/clap` |
| `vst3` (+ `com-scrape-types`) | 0.3.0 | VST3 bindings generated from the MIT-licensed VST 3.8 SDK | MIT OR Apache-2.0 | with `crates/vst3` |
| `baseview` | 0.4.2 | child window in a host parent (Win32, X11), GL context | MIT OR Apache-2.0 | with `crates/editor` |
| `egui`, `egui-baseview`, `egui_glow`, `raw-window-handle` | 0.37.0 / 0.9.0 / — / 0.6.2 | immediate-mode UI and its baseview backend | MIT OR Apache-2.0 | with `crates/editor` |
| `egui_kittest`, `x11rb`, `windows-sys`, `libloading`, `clack-host`, `sha2` | 0.37.0 / 0.14.0 / 0.101.0 / 0.9.1 / 0.2.0 / 0.11.3 | tests and tools only (editor input, native test windows, loading the built plugins, checksums) | `libloading` ISC, `clack-host` and `sha2` MIT OR Apache-2.0 (Mandelbrot's ADR); the others are confirmed by `cargo deny` when they are added | with the crates that use them |

No FFT crate: the tests use a small radix-2 FFT in `at_core::analysis`. Toolchain: Rust 1.99.0
(`rust-toolchain.toml`), verified installed (`rustc 1.99.0 (b940084d7 2026-09-28)`), with the
`x86_64-pc-windows-gnu` and `x86_64-pc-windows-msvc` targets. The licences in the table are as recorded by
Mandelbrot for the same pins; they are verified for this workspace by `cargo deny check licenses sources` against
`deny.toml` and by generating `THIRD-PARTY-NOTICES.md` with `cargo about` once the plugin crates exist (an open item
in `PROGRESS.md` until then). API facts are taken from the pinned crate sources, not from memory.

## Licence

`LICENSE` is the GNU AGPL v3 text, byte-identical to Mandelbrot's and Event Horizon's (`cmp` verified on
2026-12-22). The crates declare `AGPL-3.0-or-later`, as the TDD proposes. All dependencies above are permissive and
compatible with distributing the plugin under the AGPL. **Owner decision still open:** "or later" versus "only"
(rawDAWg uses `AGPL-3.0-only`).

## Mathematical references

The Lorenz system with `σ = 10`, `β = 8/3`, `ρ = 28` and the Rössler system with `a = b = 0.2`, `c = 5.7` are as
tabulated by J. C. Sprott, [Common Chaotic Systems](https://sprott.physics.wisc.edu/chaos/comchaos.htm) (after
Lorenz 1963 and Rössler 1976). Thomas' cyclically symmetric system and the example `b = 0.208186` are as described
in [Machine learning for detection of equivariant finite symmetry groups in dynamical systems](https://iopscience.iop.org/article/10.1088/2632-2153/ade04d/meta),
§5.1. SplitMix64 is the mixer of Steele, Lea and Flood (2014). The sonification, the user ranges, the time scales
and the step limits are this project's design choices (ADR 0003), not results claimed by those references.

## Threads

* Audio thread: owns the `Engine`. No allocation, deallocation, locks, I/O, logging or panics on its path.
* Host main/UI thread: parameter queries, state, editor window ownership.
* Editor UI thread: the host UI thread on Windows; on X11 `baseview` services the child window's own X connection
  on a plugin-owned thread. Host callbacks the editor needs are marshalled back to the host main thread.

Transport between them is `crates/core/src/rt.rs`; the contract is ADR 0005.
