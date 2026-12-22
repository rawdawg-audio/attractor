# Attractor — progress

Facts only: state, exact commands with exit statuses, open gates, blockers, next action. **Read this first.**
The plugin is **not release-ready**: mandatory gates are open (see "Open gates").

Branch `impl/attractor-v0.1`, pushed on the owner's instruction (2026-12-22) and open as pull request
<https://github.com/rawdawg-audio/attractor/pull/1> against `main`. No tag, no release; CI has not passed yet (see
"CI on the pull request"). Development machine: 12th Gen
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
| 1 | Baseline, ADRs 0001–0005, plan, CI and release files, scripts | done; CI has run once on the pull request and failed (below); the Release workflow has never run |
| 2 | AT-01 dynamics and oracle | done |
| 3 | AT-02/03 engine | done; engine equals the independent oracle to 2e-8 |
| 4 | AT-04/05/06 voices, events, real time | done |
| 5 | AT-07 state, presets, CLI | done; 15 presets chosen from a measured map and balanced by measurement |
| 6 | AT-09/10 adapters | done on Linux and as Windows (gnu build) executables; validators not run |
| 7 | AT-08 editor, AT-11 presets | done; six real screenshots; 64-file listening set |
| 8 | AT-12/13/14 | resilience tests, 30-minute soak, mutation check, packages, ABI smoke, licence audit, Windows (gnu) run, a local release replay and the rawDAWg journey (both formats, Linux) done |
| 9 | AT-15 owner listening | NOT RUN (owner) |

The gate table is `docs/verification/README.md`; measured numbers are in `docs/verification/acceptance.md`.

## Last gate runs (2026-12-22, this machine; tests and packages at `7ac7732`, the listening set at `180efde`, benchmark and soak at `1146f5d`)

| Command | Exit | Result |
|---|---:|---|
| `cargo fmt --all -- --check` | 0 | clean |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` (and `--target x86_64-pc-windows-gnu`) | 0 | clean |
| `AT_REQUIRE_DISPLAY=1 DISPLAY=:0 LIBGL_ALWAYS_SOFTWARE=1 cargo test --workspace --locked --no-fail-fast` | 0 | **235 passed, 0 failed** in 18 targets (`docs/verification/logs/cargo-test-linux.txt`) |
| `AT_REQUIRE_DISPLAY=1 xvfb-run -a cargo test …` | not run | `xvfb-run` is not installed; the WSLg display was used |
| `scripts/windows_gnu_tests.sh` | 0 | 235 passed in 19 Windows (gnu build) executables, re-run with the embedding tests' watchdog in place |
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

Built from commit `7ac7732` (after the code-review fixes; these replace the earlier packages):

```
dist/attractor-0.1.0-linux-x86_64
355ad4375dfde272c86fef63344e756b730c042fda230cf09bdee01099621d4d  Attractor.clap
80a7acde15c6b0bcec3677c60d914524782209e063fe7f2de870cfc7de8f3f79  Attractor.vst3/Contents/x86_64-linux/Attractor.so
abca748ce176cae5c104d07567b64d15912d8ef7bfc84f8ea1ff6699d463c233  INSTALL.txt
8486a10c4393cee1c25392769ddd3b2d6c242d6ec7928e1414efff7dfb2f07ef  LICENSE
7d61efc21d05f360ce0216af477c7a9e8c38cd2af468d1d0bb28ca127c7f4cf8  THIRD-PARTY-NOTICES.md

dist/attractor-0.1.0-windows-x86_64   (Windows gnu build, not MSVC)
7ac268b98e6cccf596b90c0f04c2097af614cb6df9304e5c8b7558d5a6b65fcc  Attractor.clap
478f7f07d61abc1224845b19afbac518ae445e754724de26db6b064b613fd7a8  Attractor.vst3/Contents/x86_64-win/Attractor.vst3
(INSTALL.txt, LICENSE, THIRD-PARTY-NOTICES.md as above)
```

Both were smoke-tested with `abi-smoke` after this build (exit 0).

## CI on the pull request

Run 51036508363 (commit `5d5493c`), the first execution of the CI workflow anywhere:

| Job | Result |
|---|---|
| Licence audit | PASS |
| Ubuntu 22.04 | FAIL in one test, `at09_clap_editor_path::editor_threads_and_restores_running_concurrently_stay_consistent` ("the editor thread really ran (64 gestures)"). Every other test target passed, the embedding tests under Xvfb included. The steps after the tests (release build, package, ABI smoke, release-script tests) did not run. |
| Windows 2022 (MSVC) | Format, clippy and the test build passed. The same concurrency test failed. Then `at09_clap_gui` **did not return** ("has been running for over 60 seconds") on Mesa llvmpipe until the run was cancelled after about 28 minutes; `at10_vst3_gui` and everything after it did not run. |

* The concurrency test was a test defect: it ran a fixed 3 000 audio blocks, which on a runner with few cores can
  finish before the editor thread is scheduled. Reproduced here with `taskset -c 0`, fixed in `8210792` (the test
  now runs until the editor thread has made 500 gestures, bounded at 2 000 000 blocks).
* The Windows hang is **not diagnosed**. It does not occur in the MinGW build on this machine's GPU driver
  (`scripts/windows_gnu_tests.sh`, exit 0). Mandelbrot's CI passes on the same runner image with the identical Mesa
  step; the embedding test, the test host window and `crates/editor/src/window.rs` differ from Mandelbrot's only
  in sizes and names, so the cause is in what differs (the editor's content, the adapter, or the build). Both
  embedding tests now carry a watchdog (`test-support/host_window.rs`, `Watchdog`): when a stage does not finish
  in 90 s (CLAP) or 120 s (VST3) the process prints the stages it went through on the real standard error, on
  Windows asks the SDK's console debugger (`cdb.exe`, if installed) for every thread's stack, and exits 101. The
  watchdog was checked by giving it a 20 ms limit: exit 101 with the stage list. The next CI run will therefore
  fail within minutes and name the call that blocks; it will not be green on Windows until that call is fixed.
* Seen in the MSVC log of `at09_clap_abi` (tests passed): `[CLAP_PLUGIN_ERROR] an error occurred when formatting
  an argument` where Linux prints the plugin's message. Not investigated.
* A run on `8210792` was started by the push; its result is not known here.

## Open gates (the plugin is not release-ready while any of these is open)

| Gate | Status |
|---|---|
| AT-15 listening; the listening parts of AT-03 and AT-11 | OPEN: the owner's remarks so far (2026-12-22): "they seem fine", then "edge of order is unadible" (fixed), then "Both audible" for the redesigned Edge of Order and Labyrinth; `docs/verification/listening-review.md`. The checklist and an explicit sign-off are outstanding; nothing was heard in a host |
| AT-06 timing on dedicated hardware | NOT RUN: only shared-machine indications exist |
| AT-09 / AT-10 validators | NOT RUN: `clap-validator`, `pluginval`, Steinberg `validator` are not on the machine; running downloaded binaries needs the owner's approval. Commands in `docs/verification/hosts-and-validators.md` |
| AT-13 Windows MSVC, Ubuntu under Xvfb, CI and Release workflows, signing | OPEN: CI ran once and failed (see "CI on the pull request"): Ubuntu passed everything but one test whose defect is fixed; Windows MSVC hangs in `at09_clap_gui` on software OpenGL, undiagnosed. Release workflow and signing NOT RUN |
| AT-14 | PARTIAL: rawDAWg `15e35b3` (unmodified, isolated, built in a scratch clone) ran the journey in both formats, 16 machine-checked results PASS each (`docs/verification/rawdawg.md`). BLOCKED there: the live trajectory and scope (the null audio device runs faster than real time). NOT RUN: hearing, bend/sustain, live MIDI, automation clips, Windows, any other host |
| AT-12 adapters under a 30-minute soak | NOT RUN: the soak drives the engine; the adapters have ABI tests, not a long run |

## Known defects and risks

* **Preset audibility, found by the owner's listening.** "Edge of Order" was inaudible: its level had been balanced
  on RMS, and nearly all of its energy was below 40 Hz ("Labyrinth" too). Both were redesigned, every level is now set
  and tested on the A-weighted level (`xtask` test `every_preset_is_audible_and_levels_are_balanced_as_heard`), and
  the listening set was regenerated. The owner then confirmed both audible. Orbit at low Rate on low keys remains
  largely infrasonic by the TDD's time scales; the user guide says so.
* **Windows MSVC on software OpenGL: `at09_clap_gui` does not return** on GitHub's runner (see "CI on the pull
  request"). Whether this is the test, Mesa, or the editor is not known yet.
* No test fails on this machine. The earlier flake in `at10_vst3_gui` was a test defect (a covered window on the shared
  desktop) and is fixed.
* The benchmark depends on what else runs on this machine (see acceptance.md, AT-06).
* The CLAP `NOTE_END` rule was decided from memory of the upstream header (ADR 0005).
* The Release workflow has never executed anywhere.
* **Code review of 2026-12-22 (six findings, all fixed):** VST3 calls that find the engine taken are now counted
  (`ProcLink::skipped_blocks`); the editor keeps the newest unbroken run when telemetry is lost (a gap marker in
  the transport) instead of going blank; VST3 `setProcessing(true)` releases instead of resetting; a tombstone no
  longer keeps the tail infinite; performance events ignored by a zero-frame call are counted
  (`Meter::flush_ignored`); an event at offset == block length is admitted as the next call's first frame. The
  rawDAWg journey has **not** been re-run since, so the live picture inside the host is still unconfirmed there.
* rawDAWg (host findings, not worked around): its offline export still renders no third-party instrument; it has no
  VST3 `IMidiMapping` (no bend or sustain for a VST3 instrument); controllers reach CLAP plugins only as MIDI; it
  does not read plugin output events (`NOTE_END`). It does read and compensate the 16-frame latency.

## Owner decisions needed

1. ~~Tuned timbre depth~~ **Decided 2026-12-22: keep the contract's phase index 1.5** (the owner compared renders
   at 1.5, 3 and 6; ADR 0003, `docs/verification/listening-review.md`). No amendment.
2. **Orbit pitch is nominal** and differs by model (Rössler about +0.7 semitone, Thomas 4–12 semitones below the key,
   Lorenz not pitched; `docs/verification/acceptance.md`). Accept, or amend the time scales `P`.
3. Vendor `leo-aa88`, CLAP ID `com.leo-aa88.attractor`, the two VST3 class IDs (ADR 0001), licence expression
   `AGPL-3.0-or-later`, signing and publisher identity.
4. Whether validators may be downloaded and run. (The push was authorized on 2026-12-22.) Whether the pinned Mesa
   build CI uses may be downloaded and run on this machine to reproduce the Windows hang locally.
5. The CLAP `NOTE_END` rule (sent for CLAP-dialect notes only; ADR 0005) rests on the upstream header's wording as
   remembered; confirm against `clap/events.h`.

## Next action

1. Owner: listen to `artifacts/listening/` (`cargo xtask listen --out artifacts/listening`) and decide the items
   above; approve or refuse validators and a push.
2. Read the next CI run on the pull request: the Windows job's watchdog output names the stage (and, with `cdb`,
   the stacks) where `at09_clap_gui` blocks. Fix that, get both jobs green, then the Release workflow as a dry
   run if the owner asks for it.
3. Re-run the rawDAWg journey (`python3 scripts/rawdawg_journey.py`) on the fixed editor and the full mutation
   check on the final commit.
4. A dedicated-hardware benchmark and, if a sound card is available, a real-time device run.
