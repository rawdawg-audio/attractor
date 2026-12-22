# Attractor — progress

Facts only: state, exact commands with exit statuses, open gates, blockers, next action. **Read this first.**
The plugin is **not release-ready**: mandatory gates are open (see "Open gates").

Branch `impl/attractor-v0.1`, local commits only (nothing pushed, no tag, no release). Development machine: 12th Gen
Intel Core i7-12650H, WSL2 (Linux 5.15.167.4-microsoft-standard-WSL2) on Windows 11, Rust 1.99.0, WSLg display
(`DISPLAY=:0`, software OpenGL), no sound card, shared with other workloads.

## Reference revisions (read-only, unmodified)

| Repository | Revision |
|---|---|
| `rawdawg-audio/mandelbrot` | `039e02af8579c18e4e616513c8c4cdb680c20ad9` (branch `impl/mandelbrot-v0.1`) |
| `rawdawg-audio/event-horizon` | `f45c0a21eaa9ae2613f03777c1ddf92bba8ab62f` (`main`) |
| `rawdawg-audio/rawDAWg` | `ff30669a90f9cb73ea214b7038f91e564a6c8daa` (branch `feat/piano-roll-note-pointers`, owner edits in progress, untouched) |

## State by slice (TDD §14)

| # | Slice | State |
|---|---|---|
| 1 | Baseline, ADRs 0001–0005, plan, CI and release files, scripts | written; the workflows have never run (no push authorized) |
| 2 | AT-01 dynamics and oracle | done: 12 tests pass |
| 3 | AT-02/03 engine | done: 9 + 8 tests pass; engine equals the independent oracle to 2e-8 |
| 4 | AT-04/05/06 voices, events, real time | done: 15 + 8 + 6 tests pass |
| 5 | AT-07 state, presets, CLI | done: 10 tests; 15 presets balanced by measurement; `render`, `listen`, `survey`, `bench`, `soak` |
| 6 | AT-09/10 adapters | written, tests pass on Linux (CLAP 18 ABI + 15 editor-path + 1 GUI; VST3 2 + 18 ABI + 1 GUI). **Open:** the VST3 GUI test failed 2 of 6 runs ("the second press started no gesture"), under diagnosis |
| 7 | AT-08 editor, AT-11 presets | editor written: 10 unit + 26 `at08_editor` tests pass; six real screenshots; listening set of 64 files rendered |
| 8 | AT-12/13/14 | AT-12: 6 engine tests pass, 30-minute soak passed. Packaging / ABI smoke / release scripts, mutation check and the rawDAWg journey were **in progress in background agents when a usage limit stopped them** (2026-12-22, about 02:00 local); they were resumed at 04:40. Their partial files are in the tree, uncommitted (see below) |
| 9 | AT-15 owner listening | NOT RUN (owner) |

## Last gate runs (2026-12-22, this machine, commit `31660c5` or later)

| Command | Exit | Result |
|---|---:|---|
| `cargo fmt --all -- --check` | 0 | clean |
| `cargo clippy --workspace --all-targets -- -D warnings` | 0 | clean |
| `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings` | 0 | clean |
| `DISPLAY=:0 LIBGL_ALWAYS_SOFTWARE=1 AT_REQUIRE_DISPLAY=1 cargo test --workspace --no-fail-fast` | 101 | every target passed except `at10_vst3_gui` (the flaky gesture check above; it passed alone on the rerun) |
| `cargo test -p attractor-core --test at12_resilience` | 0 | 6 pass |
| `cargo test --release -p xtask` | 0 | 5 pass (AT-11 preset checks) |
| `cargo xtask listen --out artifacts/listening --manifest docs/verification/listening-manifest.md` | 0 | 64 files, 0 faults, 0 protection frames, 0 rate-limited blocks |
| `cargo xtask soak --minutes 30 --log docs/verification/logs/soak.txt` | 0 | 90 engine instances, 383 115 blocks, 606 019 938 frames, peak 0.9900, 0 faults, 0 rejected calls, resident-set growth 0 KiB |
| `AT_REQUIRE_DISPLAY=1 xvfb-run -a cargo test …` | not run | `xvfb-run` is not installed; the WSLg display was used instead |

Measured numbers per gate: `docs/verification/acceptance.md`.

## Uncommitted work in the tree (from the interrupted agents; unreviewed)

| Files | What | State |
|---|---|---|
| `xtask/src/package.rs`, `xtask/src/abi.rs`, `xtask/src/main.rs`, `xtask/Cargo.toml`, `Cargo.lock`, `scripts/test_release_scripts.py`, `THIRD-PARTY-NOTICES.md`, `dist/attractor-0.1.0-linux-x86_64/` | `package`, `install`, `abi-smoke`, release scripts | a Linux package was built; nothing verified by the lead yet |
| `scripts/mutation_check.py` | mutation list | incomplete, never run |
| `scripts/rawdawg_drive.py` | host journey input driver | journey not run, no documents |
| `crates/vst3/tests/at10_vst3_gui.rs` | diagnostic prints for the flake | to be replaced by the fix |

## Open gates

| Gate | Status |
|---|---|
| AT-06 performance part | NOT RUN officially: `cargo xtask bench --seconds 10 --out docs/verification/bench.md` must run on a quiet machine. Development measurement (noisy): eight Thomas voices at the step cap, 48 kHz / 256 frames: 0.71 ms mean, 1.2 ms p99 (target p99 ≤ 1.6 ms); Lorenz and Rössler p99 ≈ 0.5–0.6 ms. No measurement through the ABI yet; no dedicated-hardware run |
| AT-09 / AT-10 validators | NOT RUN: `clap-validator`, `pluginval`, Steinberg `validator` are not on the machine; running downloaded binaries needs the owner's approval |
| AT-10 GUI | flaky test, see above |
| AT-12 mutation check | IN PROGRESS |
| AT-13 packages, ABI smoke, licence audit, release dry-run, Windows (gnu) run | IN PROGRESS; Windows MSVC and the GitHub workflows NOT RUN (no push authorized) |
| AT-14 rawDAWg journey | IN PROGRESS; no other host installed |
| AT-15 listening | NOT RUN: nobody has heard the instrument; the machine has no sound card |

## Owner decisions needed

1. **Tuned timbre depth.** The contract's formula is implemented exactly and leaves about four fifths of the power on
   the carrier at full Influence (ADR 0003, with a measured table of what other constants would do). Listen to the
   dry Tuned renders and decide whether to amend the phase index.
2. **Orbit pitch is nominal** and differs by model (Rössler about +0.7 semitone, Thomas 4–12 semitones below the key,
   Lorenz not pitched; `docs/verification/acceptance.md`). Accept, or amend the time scales `P`.
3. Vendor `leo-aa88`, CLAP ID `com.leo-aa88.attractor`, the two VST3 class IDs (ADR 0001), licence expression
   `AGPL-3.0-or-later`, signing and publisher identity.
4. Whether validators may be downloaded and run, and whether the branch may be pushed so CI can run.
5. The CLAP `NOTE_END` rule (sent for CLAP-dialect notes only; ADR 0005) rests on the upstream header's wording as
   remembered; confirm against `clap/events.h`.

## Next action

When the resumed agents report: review and verify their work in the main build directory (`cargo test --workspace`,
`cargo xtask package`, `cargo xtask abi-smoke --package dist/attractor-0.1.0-linux-x86_64 --expect-version 0.1.0`),
commit it, run the benchmark on a quiet machine, then write `docs/verification/README.md` (gate table),
`hosts-and-validators.md` and `bench.md`, and update README, the user guide's "Installing" section and the
implementation plan's statuses. If an agent was cut off again, finish its task from the files listed above.
