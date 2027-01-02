# Attractor — progress

Facts only: state, exact commands with exit statuses, open gates, blockers, next action. **Read this first.**
The plugin is **not release-ready**: mandatory gates are open (see "Open gates").

The work of branch `impl/attractor-v0.1` is on `main`: pull request
<https://github.com/rawdawg-audio/attractor/pull/1> was merged by the owner on 2026-12-22 (merge commit `09c5635`) and
the branch is deleted. No tag, no release. CI: the last run on the pull request (51116776593 at `e4e4596`) passed
all three jobs, every step (see "CI on the pull request"); the run the merge started on `main` (51134935899) had not
finished when this was written and **its result has not been read**. Development machine: 12th Gen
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
| 1 | Baseline, ADRs 0001–0005, plan, CI and release files, scripts | done; CI passes on Ubuntu, Windows (MSVC) and the audit (below); the Release workflow has never run |
| 2 | AT-01 dynamics and oracle | done |
| 3 | AT-02/03 engine | done; engine equals the independent oracle to 2e-8 |
| 4 | AT-04/05/06 voices, events, real time | done |
| 5 | AT-07 state, presets, CLI | done; 15 presets chosen from a measured map and balanced by measurement |
| 6 | AT-09/10 adapters | done on Linux and Windows (gnu build here, MSVC in CI); validators not run |
| 7 | AT-08 editor, AT-11 presets | done; six real screenshots; 64-file listening set |
| 8 | AT-12/13/14 | resilience tests, 30-minute soak, mutation check, packages, ABI smoke, licence audit, Windows (gnu) run, a local release replay and the rawDAWg journey (both formats, Linux) done |
| 9 | AT-15 owner listening | NOT RUN (owner) |

The gate table is `docs/verification/README.md`; measured numbers are in `docs/verification/acceptance.md`.

## Last gate runs (2026-12-22, this machine; format, clippy, tests, release build, packages, ABI smoke, release-script tests and licence audit on the tree of the CI-fix commit; the listening set at `180efde`, benchmark and soak at `1146f5d`)

| Command | Exit | Result |
|---|---:|---|
| `cargo fmt --all -- --check` | 0 | clean |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` (and `--target x86_64-pc-windows-gnu`) | 0 | clean |
| `AT_REQUIRE_DISPLAY=1 DISPLAY=:0 LIBGL_ALWAYS_SOFTWARE=1 cargo test --workspace --locked --no-fail-fast` | 0 | **235 passed, 0 failed** in 18 targets (`docs/verification/logs/cargo-test-linux.txt`) |
| `AT_REQUIRE_DISPLAY=1 xvfb-run -a cargo test …` | not run | `xvfb-run` is not installed; the WSLg display was used |
| `scripts/windows_gnu_tests.sh` | 0 | 235 passed in 19 Windows (gnu build) executables, with the paint-flood fix and the clipped-editor stage |
| `taskset -c 0 <at10_vst3_gui>` ×16 and `taskset -c 0 <at09_clap_gui>` ×4 (the embedding tests on one CPU core) | 0 | all pass; before the fix 4 of 8 runs of `at10_vst3_gui` failed this way |
| `cargo build --workspace --release --locked` | 0 | |
| `cargo xtask render --preset "Spiral Bass" --input chord --seconds 12 --out artifacts/spiral.wav` | 0 | |
| `cargo xtask listen --out artifacts/listening --manifest docs/verification/listening-manifest.md` | 0 | 64 files, 0 faults, 0 protection frames, 0 rate-limited blocks |
| `cargo xtask bench --seconds 10 --package dist/attractor-0.1.0-linux-x86_64 --target-minutes 10 --out docs/verification/bench.md` | 0 | target case p99 0.956 ms, p99.9 1.287 ms, 0 of 112 500 blocks over the deadline, on a shared machine with load 4–11; an earlier run under load 15 failed the target (see acceptance.md) |
| `cargo xtask soak --minutes 30 --log docs/verification/logs/soak.txt` | 0 | 606 019 938 frames, 0 faults, 0 rejected calls, 0 KiB growth |
| `cargo xtask package` (and `--target x86_64-pc-windows-gnu`) | 0 | packages below |
| `cargo xtask abi-smoke --package dist/attractor-0.1.0-linux-x86_64 --expect-version 0.1.0` | 0 | passed; with `--expect-version 9.9.9`: exit 3 |
| `xtask.exe abi-smoke --package dist/attractor-0.1.0-windows-x86_64 --expect-version 0.1.0` (on Windows, gnu build) | 0 | passed |
| `python3 scripts/test_release_scripts.py --package` | 0 | 48 tests; also under an ASCII-only locale (`LC_ALL=C PYTHONUTF8=0 PYTHONCOERCECLOCALE=0`), with the inventory check and the pin check |
| `python3 scripts/mutation_check.py --shard K/6` in six private clones of `f4f9178`, merged | 1 | 221 mutants, **218 killed**, 3 survive and are analysed as equivalent or unreachable (`docs/verification/mutation.md`); the first run had found six real test gaps, all closed |
| `cargo deny check licenses sources` | 0 | `docs/verification/logs/license-audit.txt` |

## Local packages (unsigned, not released; `dist/` is not committed)

Built on 2026-12-22 from the tree of the CI-fix commit (these replace the earlier packages; the editor and the VST3
adapter changed):

```
dist/attractor-0.1.0-linux-x86_64
c3710a689f2022da19f28b908e943cc97f4756582de7545322ca5560d220adff  Attractor.clap
03e666ff63472b2a12869cdde5a4ba1d7768a067bcb68785fe5fc521b8db6faa  Attractor.vst3/Contents/x86_64-linux/Attractor.so
8486a10c4393cee1c25392769ddd3b2d6c242d6ec7928e1414efff7dfb2f07ef  LICENSE
7d61efc21d05f360ce0216af477c7a9e8c38cd2af468d1d0bb28ca127c7f4cf8  THIRD-PARTY-NOTICES.md

dist/attractor-0.1.0-windows-x86_64   (Windows gnu build, not MSVC)
0dd30fb71f7f387325718973a866acac89b2632ddad70e6d71d9ed39980fcda1  Attractor.clap
97bc64f2f3446b0f9e3b32ab37441301e3601865aa25484ca822ce71cd4d4e39  Attractor.vst3/Contents/x86_64-win/Attractor.vst3
(INSTALL.txt, LICENSE, THIRD-PARTY-NOTICES.md alongside)
```

## CI on the pull request

| Run | Commit | Licence audit | Ubuntu 22.04 | Windows 2022 (MSVC) |
|---|---|---|---|---|
| 51036508363 | `5d5493c` | PASS | FAIL: one test, `at09_clap_editor_path::editor_threads_and_restores_running_concurrently_stay_consistent`; later steps did not run | the same test failed; then `at09_clap_gui` did not return and the run was cancelled after about 28 minutes |
| 51042066935 | `8210792` | | cancelled by the next push | cancelled by the next push |
| 51043961495 | `fbd9c3a` | PASS | FAIL: 234 of 235 tests passed; `at10_vst3_gui`: "the host's handler was called from another thread … `end 102 OFF-THREAD`"; later steps did not run | FAIL: every target passed except `at09_clap_gui` and `at10_vst3_gui`, both ended by the watchdog in "wait for the child window"; later steps did not run |
| 51112943846 | `dde955c` | PASS | **PASS, every step**: format, clippy, 235 tests under Xvfb, inventory, the embedding tests again on one core, release build, package, ABI smoke, checksums, 45 release-script tests on the real package, benchmark, artifact | FAIL after the tests: **235 passed, 0 failed** in 23 result lines, both embedding tests on Mesa llvmpipe included; then `scripts/check_test_inventory.py` died with a `UnicodeDecodeError` (cp1252); release build, package, ABI smoke and the later steps were skipped |
| 51116776593 | `e4e4596` | PASS | **PASS, every step** (235 tests, inventory "all 18 test targets ran and passed", the one-core embedding run, release build, package, ABI smoke, checksums, 48 release-script tests on the real package, benchmark, artifact) | **PASS, every step**, the first time the job got past its tests: 235 tests in 23 result lines (embedding tests on Mesa llvmpipe), inventory "all 18 test targets ran and passed (235 tests in them)", release build, package, `xtask.exe abi-smoke --package dist/attractor-0.1.0-windows-x86_64 --expect-version 0.1.0` "ABI smoke test passed", checksums, 48 release-script tests on the real package, benchmark, artifact |

The pull request was merged after that run. Five causes, all five confirmed fixed by run 51116776593:

1. **Concurrency test (test defect).** It ran a fixed 3 000 audio blocks, which on a runner with few cores can
   finish before the editor thread is scheduled. Reproduced with `taskset -c 0`, fixed in `8210792`; it passed on
   both systems in the third run.
2. **Windows: a clipped editor floods the host's message loop (product defect, in how the editor uses baseview).**
   The runner's screen is 1024 px wide, the test's host window 1056, so the editor was clipped by its parent. The
   debugger stacks the watchdog printed showed the test thread cycling through `PeekMessage`/`DispatchMessage`
   with no drawing. Cause and measurement in ADR 0002 (failure model): baseview validates only the visible
   rectangle, the clipped rest stays invalid, Windows sends paint requests without pause and the frame timer
   starves. In a real host: a frozen editor and a spinning message loop whenever the host's window is smaller
   than the editor. Fixed in `crates/editor/src/window.rs` (the whole window is validated in every frame);
   reproduced on this machine without Mesa, and both embedding tests now clip the editor on purpose.
3. **X11: a held gesture ended from the editor's thread (product defect, in the VST3 adapter's assumption about
   baseview).** Closing the window does not always wait for the editor's thread (ADR 0002). Fixed in
   `EditorWindow::close` (waits until the editor is gone, at most 2 s) and in the VST3 port (who calls the host is
   fixed per editor). Reproduced with `taskset -c 0`; CI now runs the embedding tests a second time on one core.
4. **A test host pump that could not time out (test defect).** `HostWindow::pump_os` drained the Windows message
   queue until empty, so a flood kept every "bounded" wait from ending. It now dispatches at most 2 000 messages
   per call and counts them.

5. **Scripts that left the text encoding to the locale (script defect).** `check_test_inventory.py` read the
   Rust sources with Python's default encoding, which on a Windows runner is the ANSI code page. Every read,
   write and subprocess of every script now names UTF-8, JSON on standard input is read as bytes, both workflows
   set `PYTHONUTF8=1` for what the scripts print, and three tests (`LocaleIndependence`) keep it so: one of them
   runs the inventory check under an ASCII-only locale and fails with CI's traceback when one encoding is
   removed.

Also: the line `[CLAP_PLUGIN_ERROR] an error occurred when formatting an argument` (14 times in `at09_clap_abi`, on
every platform, here too) is clack logging `std::fmt::Error`, the only refusal its `value_to_text` signature allows;
the test asks for unknown parameters and non-finite values on purpose. Not a defect. An earlier note here said it
was specific to MSVC; that was wrong.

Mandelbrot uses the same baseview version and the same window code, so both product defects are latent there too
(its test window fits the runner's screen, and its CI has not lost the X11 race). Its repository was not touched;
this is for the owner to know. Neither defect has been reported to baseview's authors.

The session could not bind the pull request in the app (`bind_pr` could not read it), so CI was not watched from
here: results reached this file when the owner relayed them, and the last run was read after the merge.

After the merge: the push to `main` started CI run 51134935899 at `09c5635` (not finished when this was written,
result not read), and Dependabot opened pull request 2 (`softprops/action-gh-release` 3.0.5 → 3.1.0, the action the
Release workflow uses; its CI run 51135165830 likewise not read). Neither has been reviewed.

## Open gates (the plugin is not release-ready while any of these is open)

| Gate | Status |
|---|---|
| AT-15 listening; the listening parts of AT-03 and AT-11 | OPEN: the owner's remarks so far (2026-12-22): "they seem fine", then "edge of order is unadible" (fixed), then "Both audible" for the redesigned Edge of Order and Labyrinth; `docs/verification/listening-review.md`. The checklist and an explicit sign-off are outstanding; nothing was heard in a host |
| AT-06 timing on dedicated hardware | NOT RUN: only shared-machine indications exist |
| AT-09 / AT-10 validators | NOT RUN: `clap-validator`, `pluginval`, Steinberg `validator` are not on the machine; running downloaded binaries needs the owner's approval. Commands in `docs/verification/hosts-and-validators.md` |
| AT-13 Windows MSVC, Ubuntu under Xvfb, CI and Release workflows, signing | OPEN. CI workflow: PASS at `e4e4596` (run 51116776593), every step of the Ubuntu 22.04 (Xvfb) and Windows 2022 (MSVC) jobs: tests, release build, package, ABI smoke of the packaged binaries, checksums. The embedding tests ran on software OpenGL on both, so this is not a GPU run, and the CI packages were not loaded in any host. Release workflow and signing NOT RUN |
| AT-14 | PARTIAL: rawDAWg `15e35b3` (unmodified, isolated, built in a scratch clone) ran the journey in both formats, 16 machine-checked results PASS each (`docs/verification/rawdawg.md`). BLOCKED there: the live trajectory and scope (the null audio device runs faster than real time). NOT RUN: hearing, bend/sustain, live MIDI, automation clips, Windows, any other host |
| AT-12 adapters under a 30-minute soak | NOT RUN: the soak drives the engine; the adapters have ABI tests, not a long run |

## Known defects and risks

* **Preset audibility, found by the owner's listening.** "Edge of Order" was inaudible: its level had been balanced
  on RMS, and nearly all of its energy was below 40 Hz ("Labyrinth" too). Both were redesigned, every level is now set
  and tested on the A-weighted level (`xtask` test `every_preset_is_audible_and_levels_are_balanced_as_heard`), and
  the listening set was regenerated. The owner then confirmed both audible. Orbit at low Rate on low keys remains
  largely infrasonic by the TDD's time scales; the user guide says so.
* **Two defects at the boundary with the window toolkit**, found by CI and fixed (see "CI on the pull request" and
  ADR 0002): the paint flood of a clipped editor on Windows, and the editor outliving its window's close on X11.
  One consequence is not curable in the plugin and is an accepted limitation (ADR 0002, 18): when baseview skips
  its join, the editor's thread is still releasing its window for a moment after the close returns.
* **Issue 6, fixed (2026-12-25):** in VST3 a factory preset was shown as "Custom patch" after a save and reopen,
  because the normalized round trip changes the last bits of the logarithmic parameters and the editor compared
  exactly. It now accepts the value and its double- and single-precision round trips (`ui::same_setting`), with an
  allowance only inside the range of a logarithmic parameter, where the conversion is inexact (measured: at most
  7 epsilon; allowed: 16). Two reviews of pull request 24 found earlier versions too generous: Rate 0.125 to 0.1250001,
  Width 0.1 to the next number, and a value that is not a number. Gates on that branch: 238 tests in 18 targets,
  0 failed; `at08_editor` and `at10_vst3_abi` also pass as Windows (gnu) executables; the six `editor-preset-*`
  mutations KILLED. The first version was checked in rawDAWg `9c4b8a0`'s build of 2026-12-28 on 2026-12-30: a VST3
  project saved on "Magnetic Growl" reopened as "Custom patch" before, under its name after. The final version was not
  checked in a real host.
* **Preset arrows, fixed (2026-12-30):** after any edit ">" reloaded the preset the player was on, so the sound seemed
  not to change (reported by the owner; reproduced in rawDAWg in both formats). The arrows now always go to the
  neighbour of the last preset (`ui::neighbour`). Separately, a button press was lost when the pointer moved more than
  6 points or the press lasted over 0.8 s (the toolkit's definition of a click); buttons now act when they are pressed
  and released on (`ui::activated`). In rawDAWg, software OpenGL, with pointer events sent to the editor's window: 32 of
  32 arrow presses acted, 16 per format, 24 of them moving or long. That was the first version. Two reviews of pull
  request 29 (2027-01-01) found that it still took the toolkit's click when the release was just outside the button, lost
  a press when the pointer moved away in the frame of the release, moved the arrows on from a preset the plugin had
  refused, counted two clicks that arrived in one frame as one, and let a cancelled press close the open preset list.
  Now a frame's input ends after the first press (`ui::OnePressPerFrame`), each press and release is judged where it
  happened (`ui::button_at`), and only the editor opens and closes the list (`EditorUi::preset_list`; drawn as before).
  A third review found that a double-click on "Save" could overwrite the file, and that Escape and a release in one
  frame acted in no order. Now a press that waited is dropped if something else has taken its target's place,
  "Overwrite" cannot be pressed for its first half second (`ui::QUESTION_DELAY`), Escape and Tab have their place among
  the presses, and Escape takes back a press that is held. A fourth review found that a click made on the disabled
  "Overwrite" could overwrite when it was handled later, and that two arrow keys in one frame moved the focus once. Now
  a press that waited must also have been on an enabled target, "Overwrite" stays disabled while earlier presses wait,
  and every key waits until the focus is where the key before it has sent it; repeats of an arrow key that steps a
  slider still count in one frame. Tested with fifteen gestures in every way their events can fall into frames, with
  every pair of thirteen buttons, and with every pair of six focus keys from four controls. Gates on that branch:
  254 tests in 18 targets, 0 failed; `at08_editor` and `at10_vst3_abi` also pass as Windows (gnu) executables; the
  33 mutations of the arrows, the buttons, the keys, the list and the question KILLED. Not run: the final version in a
  real host, listening.
* No test fails on this machine. The earlier flake in `at10_vst3_gui` was a test defect (a covered window on the shared
  desktop) and is fixed.
* **Issue 10, fixed (2026-12-25):** a pending "Overwrite" question survived the factory preset picker and a state
  restored by the host, so one click could put another sound into the file. Every replacement of the whole patch now
  withdraws it, also when the answer arrives in the same frame. Gates on that branch, with `main` (pull request 29)
  merged: 255 tests in 18 targets, 0 failed; `at08_editor` and `at10_vst3_abi` also pass as Windows (gnu) executables;
  mutations `editor-overwrite-after-preset` and `editor-overwrite-after-restore` KILLED.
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
4. Whether validators may be downloaded and run. (The push was authorized on 2026-12-22. Running Mesa locally
   turned out not to be needed: the owner said to wait for CI, and its watchdog output was enough.)
5. The CLAP `NOTE_END` rule (sent for CLAP-dialect notes only; ADR 0005) rests on the upstream header's wording as
   remembered; confirm against `clap/events.h`.
6. Whether to report the two baseview defects upstream (the `WM_PAINT` handler that validates only the visible
   rectangle; the X11 close that skips its join), and whether Mandelbrot should get the same two fixes.

## Next action

1. Owner: listen to `artifacts/listening/` (`cargo xtask listen --out artifacts/listening`) and decide the items
   above; approve or refuse validators.
2. Read CI run 51134935899 on `main` and review Dependabot's pull request 2. The Release workflow as a dry run
   only if the owner asks for it.
3. Re-run the rawDAWg journey (`python3 scripts/rawdawg_journey.py`) on the fixed editor and the full mutation
   check on the final commit.
4. A dedicated-hardware benchmark and, if a sound card is available, a real-time device run.
