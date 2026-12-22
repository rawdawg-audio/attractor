# Attractor — progress

Facts only: state, exact commands with exit statuses, open gates, blockers, next action. **Read this first.**
The plugin is **not release-ready**: no adapter, editor or package exists yet.

Branch `impl/attractor-v0.1` (local only; nothing pushed, no tag, no release). Development machine: 12th Gen Intel
Core i7-12650H, WSL2 (Linux 5.15.167.4-microsoft-standard-WSL2), Rust 1.99.0, shared with other workloads.

## Reference revisions (read-only, unmodified)

| Repository | Revision |
|---|---|
| `rawdawg-audio/mandelbrot` | `039e02af8579c18e4e616513c8c4cdb680c20ad9` (branch `impl/mandelbrot-v0.1`) |
| `rawdawg-audio/event-horizon` | `f45c0a21eaa9ae2613f03777c1ddf92bba8ab62f` (`main`) |
| `rawdawg-audio/rawDAWg` | `ff30669a90f9cb73ea214b7038f91e564a6c8daa` (branch `feat/piano-roll-note-pointers`, owner edits in progress, untouched) |

## Slices (TDD §14)

| # | Slice | State |
|---|---|---|
| 1 | Baseline: workspace, AGENTS/CLAUDE, ADRs 0001–0005, plan, CI and release files, scripts | written; CI and release workflows have never run (no push authorized) |
| 2 | AT-01 dynamics core and oracle | **done**, 12 tests pass |
| 3 | AT-02/03 engine: Orbit, Tuned, 2× path, envelope, ceiling, early dry renders | engine implemented; acceptance tests not written yet |
| 4 | AT-04/05/06 voices, events, RT | implemented in the engine; acceptance tests not written yet |
| 5 | AT-07 state, presets, CLI | state and draft presets implemented; `render`, `survey`, `bench`, `soak` exist; `listen` not yet |
| 6 | AT-09/10 adapters | not started |
| 7 | AT-08 editor, AT-11 presets | not started |
| 8 | AT-12/13/14 stress, packaging, host journey | not started |
| 9 | AT-15 owner listening | not started (owner) |

## Last gate run (2026-12-22, this machine)

| Command | Exit | Result |
|---|---:|---|
| `cargo fmt --all -- --check` | 0 | clean |
| `cargo clippy --workspace --all-targets -- -D warnings` | 0 | clean (core, xtask) |
| `cargo test -p attractor-core` | 0 | 58 unit tests + 12 `at01_dynamics` tests pass |
| `cargo xtask render --preset "Spiral Bass" --input chord --seconds 12 --out artifacts/spiral.wav` | 0 | 12.00 s, peak 0.3555, RMS 0.0816, ends in silence, 0 faults, 0 protection frames |
| `python3 scripts/test_release_scripts.py` (minus the test that calls `cargo metadata`) | 1 | 33 of 41 pass; the 8 failures wait on code that does not exist yet (mutation script, five workspace members, at02–at10 test files) |

Not run yet: everything that needs the adapters, the editor, a display, Windows, packaging or a host.

## Measured so far

* **AT-01 numerical envelope** (`cargo test -p attractor-core --test at01_dynamics -- --nocapture`): largest
  normalized error against the independent reference flow after one model-time unit, over all 64 warm states, at
  the engine's step limits: Lorenz 5.7e-4 (ρ = 40), 3.9e-5 (ρ = 28); Rössler 2.6e-5; Thomas 2.1e-8. Limit 1e-3: the
  TDD's `h_max` values and caps are accepted as specified, no amendment needed. RK4 error ratio per halving ≈ 16;
  Euler ≈ 2 (the test tells them apart).
* **Decimator** (`resample::tests`): passband ripple below 0.01 dB through 0.20 cycles per internal sample,
  stopband below −75 dB from 0.30 (contract: 1 dB, −60 dB). Impulse peak at 32 internal samples.
* **CPU, first measurements** (`cargo xtask bench --seconds 4`, machine under other load, noisy): eight voices at
  48 kHz / 256 frames, every tick at the four-step cap: Lorenz and Rössler p99 ≈ 0.45–0.6 ms. Thomas was 1.79 ms
  mean / 3.1 ms p99 with the library sine, above the 1.6 ms hypothesis of TDD §13; with the pure-arithmetic sine
  (`trig.rs`) and the lane-wise RK4 step (bit-identical to the scalar step, tested) a quiet run gave 0.71 ms mean /
  1.2 ms p99. The official table (`docs/verification/bench.md`) is not written yet.
* **Tuned timbre** (`cargo xtask survey`): with the TDD's exact Tuned formula at Influence 1, 88–99 % of the signal
  power stays within 1.5 % of the carrier at A3 for every model, rate and projection tried. See "Owner decisions".
* **Levels**: draft Orbit presets are about 10 dB quieter than Tuned ones at the same Output setting; preset Output
  values still to be balanced.

## Open defects and risks

* No acceptance tests yet for AT-02 … AT-07; the engine's event, voice and state behaviour is covered only by unit
  tests of its parts.
* Benchmarks on this machine are noisy (shared, virtualized). A dedicated-hardware measurement is an owner task.
* `xvfb-run`, `clap-validator`, `pluginval` and the Steinberg validator are not installed here; a WSLg display
  (`DISPLAY=:0`) is available.

## Owner decisions needed

1. **Tuned timbre depth.** The contract formula (phase index 1.5, second harmonic weight 0.25, flow at 1/16) gives
   a stable but subtle tone: mostly the carrier, with slow phase wander. It is implemented exactly. If more timbre
   is wanted, the options are a larger phase index, a stronger second harmonic, or a faster Tuned flow; each is a
   TDD amendment (ADR 0003 has the measurements). Decide after listening to the dry renders.
2. Vendor `leo-aa88`, CLAP ID `com.leo-aa88.attractor`, the two VST3 class IDs (ADR 0001), licence expression
   `AGPL-3.0-or-later`, signing and publisher identity.

## Next action

Write `at02_sonification` … `at07_state` against the production engine (with the independent single-note oracle in
`crates/core/tests/common`), balance preset levels by measurement, then the adapters.
