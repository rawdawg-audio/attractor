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
| 8 | AT-12/13/14 | resilience tests, 30-minute soak, mutation check, packages, ABI smoke, licence audit, Windows (gnu) run, a local release replay and the rawDAWg journey (both formats, Linux) done |
| 9 | AT-15 owner listening | NOT RUN (owner) |

The gate table is `docs/verification/README.md`; measured numbers are in `docs/verification/acceptance.md`.

## Last gate runs (2026-12-22, this machine; tests, packages and listening set at `2f07d95`, the rest at `1146f5d`)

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
| `python3 scripts/mutation_check.py --shard K/6` in six private clones of `f4f9178`, merged | 1 | 221 mutants, **218 killed**, 3 survive and are analysed as equivalent or unreachable (`docs/verification/mutation.md`); the first run had found six real test gaps, all closed |
| `cargo deny check licenses sources` | 0 | `docs/verification/logs/license-audit.txt` |

## Local packages (unsigned, not released; `dist/` is not committed)

Built from commit `2f07d95` (the presets changed after the first packages, so these replace them):

```
dist/attractor-0.1.0-linux-x86_64
be53b61cfb5dba636c4959477a21445ab9e32228f47748e8e524337c00bd5985  Attractor.clap
3f8de336ce7a50cff1f29f53a6374e3ad5b4e6f05cc71cfcc9c9ab25ce92a1d9  Attractor.vst3/Contents/x86_64-linux/Attractor.so
abca748ce176cae5c104d07567b64d15912d8ef7bfc84f8ea1ff6699d463c233  INSTALL.txt
8486a10c4393cee1c25392769ddd3b2d6c242d6ec7928e1414efff7dfb2f07ef  LICENSE
7d61efc21d05f360ce0216af477c7a9e8c38cd2af468d1d0bb28ca127c7f4cf8  THIRD-PARTY-NOTICES.md

dist/attractor-0.1.0-windows-x86_64   (Windows gnu build, not MSVC)
d9fb927ac61001a4a18d4ca3e12e4686f528e981fe83ca34b091d3273b01c0fa  Attractor.clap
969707fbca2b3e4e07b061f41dfba834f05656d20da2617ddb84e45b9ae9178b  Attractor.vst3/Contents/x86_64-win/Attractor.vst3
(INSTALL.txt, LICENSE, THIRD-PARTY-NOTICES.md as above)
```

Both were smoke-tested with `abi-smoke` after this build (exit 0).

## Open gates (the plugin is not release-ready while any of these is open)

| Gate | Status |
|---|---|
| AT-15 listening; the listening parts of AT-03 and AT-11 | OPEN: the owner's remarks so far (2026-12-22): "they seem fine", then "edge of order is unadible" (fixed), then "Both audible" for the redesigned Edge of Order and Labyrinth; `docs/verification/listening-review.md`. The checklist and an explicit sign-off are outstanding; nothing was heard in a host |
| AT-06 timing on dedicated hardware | NOT RUN: only shared-machine indications exist |
| AT-09 / AT-10 validators | NOT RUN: `clap-validator`, `pluginval`, Steinberg `validator` are not on the machine; running downloaded binaries needs the owner's approval. Commands in `docs/verification/hosts-and-validators.md` |
| AT-13 Windows MSVC, Ubuntu under Xvfb, CI and Release workflows, signing | NOT RUN: no push authorized, no MSVC toolchain here |
| AT-14 | PARTIAL: rawDAWg `15e35b3` (unmodified, isolated, built in a scratch clone) ran the journey in both formats, 16 machine-checked results PASS each (`docs/verification/rawdawg.md`). BLOCKED there: the live trajectory and scope (the null audio device runs faster than real time). NOT RUN: hearing, bend/sustain, live MIDI, automation clips, Windows, any other host |
| AT-12 adapters under a 30-minute soak | NOT RUN: the soak drives the engine; the adapters have ABI tests, not a long run |

## Known defects and risks

* **Preset audibility, found by the owner's listening.** "Edge of Order" was inaudible: its level had been balanced
  on RMS, and nearly all of its energy was below 40 Hz ("Labyrinth" too). Both were redesigned, every level is now set
  and tested on the A-weighted level (`xtask` test `every_preset_is_audible_and_levels_are_balanced_as_heard`), and
  the listening set was regenerated. The owner then confirmed both audible. Orbit at low Rate on low keys remains
  largely infrasonic by the TDD's time scales; the user guide says so.
* No known failing test. The earlier flake in `at10_vst3_gui` was a test defect (a covered window on the shared
  desktop) and is fixed.
* The benchmark depends on what else runs on this machine (see acceptance.md, AT-06).
* The CLAP `NOTE_END` rule was decided from memory of the upstream header (ADR 0005).
* The CI and Release workflows have never executed anywhere.
* **Editor under sustained telemetry loss.** When a host processes faster than real time with the editor open
  (rawDAWg on the null audio device; presumably any offline bounce), the telemetry rings overflow on every editor
  frame; the editor then restarts its picture every frame and shows an empty portrait, an empty scope and a growing
  gap counter. Meters stay live and the sound is unaffected. This follows the TDD literally (clear on a dropped
  discontinuity) but is a poor experience. Proposed fix, not implemented: have `Telemetry::publish` mark the first
  record after a loss (a spare bit of the trajectory record, a sentinel in the scope ring) so the editor can keep
  the newest contiguous run instead of discarding the whole batch; one `at08_editor` test asserts today's behaviour
  and would change with it.
* rawDAWg (host findings, not worked around): its offline export still renders no third-party instrument; it has no
  VST3 `IMidiMapping` (no bend or sustain for a VST3 instrument); controllers reach CLAP plugins only as MIDI; it
  does not read plugin output events (`NOTE_END`). It does read and compensate the 16-frame latency.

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

1. Owner: listen to `artifacts/listening/` (`cargo xtask listen --out artifacts/listening`) and decide the items
   above; approve or refuse validators and a push.
2. After a push is authorized: let CI run on Ubuntu 22.04 and Windows 2022 (MSVC), then the Release workflow as a
   dry run.
3. Implement the telemetry gap marker (see "Known defects and risks"), then re-run `at08_editor`, the journey
   and `python3 scripts/mutation_check.py`.
4. A dedicated-hardware benchmark and, if a sound card is available, a real-time device run.
