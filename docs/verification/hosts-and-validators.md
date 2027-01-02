# ABI tests, embedding, packages, validators and hosts (AT-08, AT-09, AT-10, AT-13, AT-14)

What was run, where, and with which build. The distinctions are kept throughout:

* **Linux** means the development machine: WSL2 (Ubuntu 22.04) on Windows 11, i7-12650H, X11 through WSLg with
  **software OpenGL** (`LIBGL_ALWAYS_SOFTWARE=1`). Not bare-metal Ubuntu, not a GPU driver, no sound card, and a
  desktop shared with other programs.
* **Windows (gnu build)** means executables cross-built for `x86_64-pc-windows-gnu` and run on that machine's
  Windows 11 through WSL interop. **It is not the MSVC build** that CI makes and a release would ship.
* **Windows (MSVC)** and **Ubuntu on GitHub's runners** mean the CI workflow's jobs (Windows 2022, Ubuntu 22.04 under
  Xvfb), no GPU: the embedding tests run on software OpenGL there (Mesa llvmpipe on Windows). Nothing from those
  jobs was loaded in a host or a validator. The Release workflow has never run.

## Automated ABI tests (run with every `cargo test`)

Both adapters are tested through their real exported entry points, loaded from the built library, and again
statically linked into the test so that the counting allocator can see the audio callback (a dynamically loaded
library has its own allocator).

| Target | Tests | What they do |
|---|---:|---|
| `at09_clap_abi` | 18 | `clap_entry`, factory, descriptor; ports and dialects; all 14 parameters with flags and text; lifecycle; audio **bit-identical to the engine** at 44.1, 48 and 96 kHz over several block partitions, single frames and blocks longer than announced; latency 16; tail; `NOTE_END` including steals, chokes and IDs; sleep and wake; zero-frame flush; state round trip and rejection; a load into a playing instance; rejected calls (order, range, 4097 events) publish nothing; malformed and unknown events; no allocation or free in process, flush and reset; two instances |
| `at09_clap_editor_path` | 15 | editor gestures reach the engine and the host exactly once; edits against restore generations; a full or refusing host queue; the panic request through the real callback |
| `at09_clap_gui` | 1 | the editor embedded in a real X11 (or Win32) parent: create, show, hide, resize, a host window smaller than the editor (the editor keeps its size and the host's loop is not flooded), destroy, reopen, a late main-thread callback after destroy |
| `at10_vst3_abi` | 18 | `GetPluginFactory`, both class IDs in both byte layouts; bus layout and rejected arrangements; 32-bit only; parameters and the 80 hidden controller parameters; `IMidiMapping`; lifecycle; audio **bit-identical to the engine** at 44.1, 48 and 96 kHz over 13 partitions and single samples; the tie order (parameters, controllers, notes); zero-sample flush; component and controller state, generation order; latency 16, tail, silence flags; rejected calls; no allocation in process; two instances |
| `at10_vst3_gui` | 1 | `IPlugView` in a real parent with a host run loop: attach, resize, three rounds, a control held with **real pointer input** (XTEST) while the view is removed: one begin, performs, one end, all on the host's UI thread; a host window smaller than the view; teardown with a timer pending |

| Run | Result | Log |
|---|---|---|
| Linux, whole workspace, `AT_REQUIRE_DISPLAY=1` | **232 passed, 0 failed** in 18 test targets (logged run; tests added later pass too) | [logs/gates-linux.txt](logs/gates-linux.txt) |
| Windows (gnu build), whole workspace, after the two fixes above | **235 passed, 0 failed** in 19 executables (`scripts/windows_gnu_tests.sh`, exit 0; not logged to a file) | |
| Windows (gnu build), whole workspace, earlier logged run | **232 passed, 0 failed** in 19 executables, inventory complete, both Win32 embedding tests included | [logs/cargo-test-windows-gnu.txt](logs/cargo-test-windows-gnu.txt) |
| Windows (MSVC, Mesa llvmpipe for the embedding tests), CI run 51112943846 at `dde955c` | **235 passed, 0 failed**, both embedding tests included. The job itself failed afterwards in `scripts/check_test_inventory.py` (a text encoding left to the locale; fixed), so the inventory was not confirmed there and the later steps did not run | the CI workflow's Windows job |
| Ubuntu 22.04 under Xvfb, same CI run | **235 passed, 0 failed**, inventory complete; the two embedding tests passed again pinned to one CPU core; every later step of the job passed | the CI workflow's Ubuntu job |
| Windows (MSVC, Mesa llvmpipe for the embedding tests), CI run 51116776593 at `e4e4596` (the last on the pull request) | **235 passed, 0 failed**, inventory complete ("all 18 test targets ran and passed (235 tests in them)"); then release build, package, `abi-smoke` of the packaged `Attractor.clap` and `Attractor.vst3` ("ABI smoke test passed"), checksums and the 48 release-script tests all passed | the CI workflow's Windows job |
| Ubuntu 22.04 under Xvfb, same CI run | **235 passed, 0 failed**, inventory complete, the one-core embedding run and every later step passed | the CI workflow's Ubuntu job |
| The CI run before, 51043961495 at `fbd9c3a` | FAILED on the two defects described below (Windows: `at09_clap_gui` and `at10_vst3_gui` ended by the watchdog; Ubuntu: `at10_vst3_gui`) | |

**Two defects found by the first CI runs (2026-12-22), both in how the editor meets its window toolkit, both
fixed and reproduced on this machine** (ADR 0002, failure model):

* Windows: a host window smaller than the editor sent the message loop into an endless stream of paint requests
  (`at09_clap_gui` and `at10_vst3_gui` never returned on the runner, whose screen is narrower than the test
  window). Reproduced here by making the test's host window 200 px narrower, and in a standalone Win32 program
  ([repro/win32_paint_loop.rs](repro/win32_paint_loop.rs)). Mutation: with the fix removed both Windows embedding
  tests fail; with it they pass.
* X11: the end of a gesture held while the view was removed reached the host from the editor's thread
  (`at10_vst3_gui` under Xvfb). Reproduced here with `taskset -c 0`: 4 failures in 8 runs before the fix, 16 passes
  in 16 after it, 9 failures in 10 with the fix's wait removed. CI now runs the embedding tests a second time on
  one core.

Both embedding tests run under a watchdog (`test-support/host_window.rs`): a stage that does not finish in 90 s
(CLAP) or 120 s (VST3) prints the stages reached and, on Windows with the SDK debugger installed, every thread's
stack, and fails the process. Checked with a 20 ms limit.

**A flaky test, found and fixed.** `at10_vst3_gui` failed twice in six runs before 2026-12-22 05:00. The cause was
in the test: its search for a control gave up when another program's window covered the editor for a moment on
the shared desktop. It now retries a covered point and passes over it; ten consecutive passes followed, and the
failure was reproduced on purpose with a covering window before the fix and not after it.

## Editor screenshots (real captures of the real editor in an X11 host window, software OpenGL)

| File | What is visible |
|---|---|
| `screenshots/editor-1040x660-lorenz-orbit-live.png` | default size, a held Lorenz note: the butterfly drawn from 2048 live records, scope, meters, 2 of 8 voices; nothing clipped |
| `screenshots/editor-1040x660-rossler-tuned-live.png`, `…-thomas-preview.png` | the other two models; the Thomas one is the labelled preview with no note sounding |
| `screenshots/editor-760x500-lorenz-orbit-live.png` | minimum size: the layout reflows, the scope and meters are below the fold (the content scrolls) |
| `screenshots/editor-1040x660-at-150-percent.png` | 150 % scale: nothing clipped |
| `screenshots/editor-1040x660-at-200-percent-cropped-by-1920x1080-screen.png` | 200 % scale: cut off by the screen, not by the editor; the 200 % layout is otherwise checked by rectangle tests only |

## Packages

| Step | Linux | Windows (gnu build) |
|---|---|---|
| `cargo xtask package` | `dist/attractor-0.1.0-linux-x86_64`: `Attractor.clap`, `Attractor.vst3/Contents/x86_64-linux/Attractor.so`, `LICENSE`, `THIRD-PARTY-NOTICES.md`, `INSTALL.txt`, `SHA256SUMS` | `dist/attractor-0.1.0-windows-x86_64`: the same with `Attractor.vst3/Contents/x86_64-win/Attractor.vst3` |
| `sha256sum -c SHA256SUMS` | all OK | checked by `abi-smoke` |
| `cargo xtask abi-smoke --package … --expect-version 0.1.0` | **passed**: exact payload, checksums, both binaries through their entry points, version, instrument shape, latency 16, a performance with notes, automation, pedal and bend **bit-identical to the engine**, canonical state, a rejected state | **passed**, by `xtask.exe` running on Windows ([log](logs/package-abi-smoke-windows-gnu.txt)) |
| Wrong expectations fail | wrong version exits 3; `scripts/test_release_scripts.py --package`: corrupted, missing, extra file and renamed folder all fail | not run |
| `cargo xtask install` into a scratch folder | installed, refused a second time, replaced with `--force`; with the VST3 folder read-only `--force` fails and both installed plugins are unchanged | NOT RUN (it would write to the owner's live profile) |
| Release steps replayed locally in a clean clone | version 0.1.1 resolved, stamped, packaged, archived, unpacked, smoke-tested; no tag, no push ([log](logs/release-dry-run-local.txt)). **Not the workflow.** | NOT RUN |
| Licence audit | `cargo deny check licenses sources` exit 0; notices regenerated with `cargo about`; dependency pins hold ([log](logs/license-audit.txt)) | same lockfile |

Packages are rebuilt by every `cargo xtask package`, so their checksums belong to the commit they were built
from; the ones of the last local build are in `PROGRESS.md`. They are unsigned.

## Workflows

`.github/workflows/ci.yml` and `release.yml` have **never run**: pushing is not authorized. Their logic lives in
`scripts/` and is tested with negative cases by `scripts/test_release_scripts.py` (42 tests pass). The release
workflow's CI check needs GitHub's API and was not exercised beyond its own unit tests.

## Validators

| Validator | Result | How to run |
|---|---|---|
| clap-validator | **NOT RUN**: not on the machine; downloading and running a third-party binary needs the owner's approval | `clap-validator validate dist/attractor-0.1.0-linux-x86_64/Attractor.clap` |
| pluginval | **NOT RUN**: same reason | `LIBGL_ALWAYS_SOFTWARE=1 pluginval --strictness-level 10 --validate-in-process --validate dist/attractor-0.1.0-linux-x86_64/Attractor.vst3` |
| Steinberg `validator` (VST3 SDK) | **NOT RUN**: needs the SDK built from source | `git clone --recursive https://github.com/steinbergmedia/vst3sdk && cmake -B build vst3sdk && cmake --build build --target validator`, then `validator dist/…/Attractor.vst3` |

A validator is not a host. Neither replaces the other.

## Hosts

| Host | System | Result |
|---|---|---|
| rawDAWg 0.1.0 (`15e35b3`), unmodified, built in a scratch clone, isolated | Linux | **Journey run for CLAP and VST3**: 16 machine-checked results pass per format, the live picture in the editor is blocked by the faster-than-real-time null audio device: [rawdawg.md](rawdawg.md). Host limitations found (none worked around): [rawdawg-host-findings.md](rawdawg-host-findings.md). Nothing was heard |
| rawDAWg | Windows | NOT RUN |
| Any other host (REAPER, Bitwig, Ardour, …) | both | NOT RUN: none is installed; installing one needs the owner's approval |
