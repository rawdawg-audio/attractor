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
| 1 | Baseline, ADRs 0001–0005, plan, CI and release files, scripts | done; the workflows have never run (no push authorized) |
| 2 | AT-01 dynamics and oracle | done |
| 3 | AT-02/03 engine | done; engine equals the independent oracle to 2e-8 |
| 4 | AT-04/05/06 voices, events, real time | done |
| 5 | AT-07 state, presets, CLI | done; 15 presets chosen from a measured map and balanced by measurement |
| 6 | AT-09/10 adapters | done on Linux and as Windows (gnu build) executables; validators not run |
| 7 | AT-08 editor, AT-11 presets | done; six real screenshots; 64-file listening set |
| 8 | AT-12/13/14 | resilience tests, 30-minute soak, mutation check, packages, ABI smoke, licence audit, Windows (gnu) run and a local release replay done; **rawDAWg journey in progress** (background agent, files `scripts/rawdawg_*.py` uncommitted) |
| 9 | AT-15 owner listening | NOT RUN (owner) |

The gate table is `docs/verification/README.md`; measured numbers are in `docs/verification/acceptance.md`.

## Last gate runs (2026-12-22, this machine, commit `1146f5d`)

| Command | Exit | Result |
|---|---:|---|
| `cargo fmt --all -- --check` | 0 | clean |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` (and `--target x86_64-pc-windows-gnu`) | 0 | clean |
| `AT_REQUIRE_DISPLAY=1 DISPLAY=:0 LIBGL_ALWAYS_SOFTWARE=1 cargo test --workspace --locked --no-fail-fast` | 0 | **233 passed, 0 failed** in 18 targets (`docs/verification/logs/cargo-test-linux.txt`) |
| `AT_REQUIRE_DISPLAY=1 xvfb-run -a cargo test …` | not run | `xvfb-run` is not installed; the WSLg display was used |
| `scripts/windows_gnu_tests.sh` | 0 | 232 passed in 19 Windows (gnu build) executables (run before six tests were extended; same targets) |
| `cargo build --workspace --release --locked` | 0 | |
| `cargo xtask render --preset "Spiral Bass" --input chord --seconds 12 --out artifacts/spiral.wav` | 0 | |
| `cargo xtask listen --out artifacts/listening --manifest docs/verification/listening-manifest.md` | 0 | 64 files, 0 faults, 0 protection frames, 0 rate-limited blocks |
| `cargo xtask bench --seconds 10 --package dist/attractor-0.1.0-linux-x86_64 --target-minutes 10 --out docs/verification/bench.md` | 0 | target case p99 0.956 ms, p99.9 1.287 ms, 0 of 112 500 blocks over the deadline, on a shared machine with load 4–11; an earlier run under load 15 failed the target (see acceptance.md) |
| `cargo xtask soak --minutes 30 --log docs/verification/logs/soak.txt` | 0 | 606 019 938 frames, 0 faults, 0 rejected calls, 0 KiB growth |
| `cargo xtask package` (and `--target x86_64-pc-windows-gnu`) | 0 | packages below |
| `cargo xtask abi-smoke --package dist/attractor-0.1.0-linux-x86_64 --expect-version 0.1.0` | 0 | passed; with `--expect-version 9.9.9`: exit 3 |
| `xtask.exe abi-smoke --package dist/attractor-0.1.0-windows-x86_64 --expect-version 0.1.0` (on Windows, gnu build) | 0 | passed |
| `python3 scripts/test_release_scripts.py` | 0 | 42 tests |
| `python3 scripts/mutation_check.py` (six shards, private clones of `3304878`) | 1 | 221 mutants, 212 killed, 9 survived; six gaps closed afterwards and re-run killed; 3 analysed as equivalent or unreachable (`docs/verification/mutation.md`). A full re-run on the final commit is not done |
| `cargo deny check licenses sources` | 0 | `docs/verification/logs/license-audit.txt` |

## Local packages (unsigned, not released; `dist/` is not committed)

Built from commit `1146f5d`:

```
dist/attractor-0.1.0-linux-x86_64
57fb24e121eeba249bcabbc53a93c3ee7d98eb7d62e4f314d3cb79e9cee66bd6  Attractor.clap
00bfe162b039d9a6666adaa9636e765277b882f6d86cb1d986c726545a0d08e1  Attractor.vst3/Contents/x86_64-linux/Attractor.so
abca748ce176cae5c104d07567b64d15912d8ef7bfc84f8ea1ff6699d463c233  INSTALL.txt
8486a10c4393cee1c25392769ddd3b2d6c242d6ec7928e1414efff7dfb2f07ef  LICENSE
7d61efc21d05f360ce0216af477c7a9e8c38cd2af468d1d0bb28ca127c7f4cf8  THIRD-PARTY-NOTICES.md

dist/attractor-0.1.0-windows-x86_64   (Windows gnu build, not MSVC)
c79d09daae23273e2d390d052f1c010012ff941c8902f511f82dd6a61ee2f926  Attractor.clap
916b4b677af033752e73e69b500db59674dec868e1e3723ea6e430ee685938aa  Attractor.vst3/Contents/x86_64-win/Attractor.vst3
(INSTALL.txt, LICENSE, THIRD-PARTY-NOTICES.md as above)
```

## Open gates (the plugin is not release-ready while any of these is open)

| Gate | Status |
|---|---|
| AT-15 listening; the listening parts of AT-03 and AT-11 | NOT RUN: nobody has heard the instrument; the machine has no sound card |
| AT-06 timing on dedicated hardware | NOT RUN: only shared-machine indications exist |
| AT-09 / AT-10 validators | NOT RUN: `clap-validator`, `pluginval`, Steinberg `validator` are not on the machine; running downloaded binaries needs the owner's approval. Commands in `docs/verification/hosts-and-validators.md` |
| AT-13 Windows MSVC, Ubuntu under Xvfb, CI and Release workflows, signing | NOT RUN: no push authorized, no MSVC toolchain here |
| AT-14 rawDAWg journey | IN PROGRESS; any other host: NOT RUN (none installed) |
| AT-12 adapters under a 30-minute soak | NOT RUN: the soak drives the engine; the adapters have ABI tests, not a long run |

## Known defects and risks

* No known failing test. The earlier flake in `at10_vst3_gui` was a test defect (a covered window on the shared
  desktop) and is fixed.
* The benchmark depends on what else runs on this machine (see acceptance.md, AT-06).
* The CLAP `NOTE_END` rule was decided from memory of the upstream header (ADR 0005).
* The CI and Release workflows have never executed anywhere.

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

1. When the host-journey agent reports: review `scripts/rawdawg_journey.py`, `scripts/rawdawg_drive.py`,
   `docs/verification/rawdawg.md` and `rawdawg-host-findings.md`, fill the AT-14 row of
   `docs/verification/README.md`, commit. If it was cut off, finish the journey from those files (Mandelbrot's
   `docs/verification/rawdawg.md` shows the method).
2. Owner: listen to `artifacts/listening/` (`cargo xtask listen --out artifacts/listening`) and decide items 1 and 2
   above; approve or refuse validators and a push.
3. After a push is authorized: let CI run on Ubuntu 22.04 and Windows 2022 (MSVC), then the Release workflow as a
   dry run.
