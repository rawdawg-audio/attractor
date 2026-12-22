# Verification: the gate table

One row per gate of `Attractor-TDD.md` §11. **PASS** means the gate was exercised here and passed; **PARTIAL** means
the parts named passed and the parts named are open; **NOT RUN** and **BLOCKED** say why and how to run it. Nothing
is marked from code inspection. While any mandatory gate is open **the plugin is not release-ready**.

Where and when: the development machine (12th Gen Intel Core i7-12650H, WSL2 with Ubuntu 22.04 on Windows 11, Linux
5.15.167.4-microsoft-standard-WSL2, Rust 1.99.0, WSLg display with software OpenGL, no sound card, shared with other
workloads), 2026-12-22, branch `impl/attractor-v0.1` (merged into `main` that day as `09c5635`). "Windows (gnu
build)" means executables cross-built for `x86_64-pc-windows-gnu` and run on that machine's Windows through WSL
interop; it is **not** the MSVC build a release ships. The MSVC build was built, tested and packaged only by the CI
workflow on GitHub's runners (software OpenGL), where a row says so.

| Gate | Status | Evidence | Open |
|---|---|---|---|
| AT-01 Dynamics | **PASS** | `at01_dynamics` (12 tests); [acceptance.md](acceptance.md); fixtures from `scripts/at01_reference.py` | |
| AT-02 Sonification | **PASS** | `at02_sonification` (9); engine equals the independent oracle within 2e-8 | |
| AT-03 Pitch/audio | **PARTIAL** | `at03_pitch_audio` (8): pitch, bend, latency, tapers, cap, alias measurement | "tuned presets retain a usable pitch reference **by listening**": NOT RUN (AT-15) |
| AT-04 Voices | **PASS** | `at04_voices` (15) | |
| AT-05 Events | **PASS** | `at05_events` (8): bit-identical across partitions at all seven named rates | |
| AT-06 RT | **PARTIAL** | `at06_realtime` (6) and the adapters' allocation tests: zero allocations and frees; [bench.md](bench.md) | The TDD §13 timing target is for a dedicated machine: NOT RUN (this machine is shared and virtualized; see bench.md for what was measured here) |
| AT-07 State | **PASS** | `at07_state` (10), `rt::tests`, state tests in `at09_clap_abi`, `at09_clap_editor_path`, `at10_vst3_abi` | cross-OS portability of a preset file is exercised only by the Windows (gnu build) test run |
| AT-08 Editor | **PASS** on Linux | `at08_editor` (26, real pointer, wheel, text and keyboard input through `egui_kittest`), embedding tests `at09_clap_gui`, `at10_vst3_gui`; six screenshots in [screenshots/](screenshots/) | The 200 % capture is cropped by the 1920×1080 screen (layout at 200 % is checked by rectangle tests only); no GPU driver was used |
| AT-09 CLAP | **PARTIAL** | `at09_clap_abi` (18), `at09_clap_editor_path` (15), `at09_clap_gui` (1), `cargo xtask abi-smoke` on the packaged binary | `clap-validator`: NOT RUN (not installed; needs the owner's approval to download and run) |
| AT-10 VST3 | **PARTIAL** | `at10_vst3_abi` (18), `at10_vst3_gui` (1), `cargo xtask abi-smoke` | Steinberg `validator`, `pluginval`: NOT RUN (same reason) |
| AT-11 Presets | **PARTIAL** | 15 patches; `xtask` tests (5); [listening-manifest.md](listening-manifest.md): 64 files, 0 faults, 0 protection frames, 0 rate-limited blocks | "owner dry audition": NOT RUN |
| AT-12 Resilience | **PASS** (engine) / **PARTIAL** (adapters) | `at12_resilience` (6); 30-minute soak ([logs/soak.txt](logs/soak.txt)): 606 019 938 frames, 0 faults, 0 growth; [mutation.md](mutation.md): 221 mutants in the last full run, 218 killed, 3 equivalent or unreachable; 226 after the code review, the ten changed or new ones re-run and killed | The 30-minute soak drives the engine, not the adapters; the adapters are covered by their ABI tests (repeated lifecycles, malformed input, two instances), not by a long run |
| AT-13 Build/release | **PARTIAL** | [logs/gates-linux.txt](logs/gates-linux.txt), [logs/abi-smoke-linux.txt](logs/abi-smoke-linux.txt), [logs/license-audit.txt](logs/license-audit.txt), [logs/cargo-test-windows-gnu.txt](logs/cargo-test-windows-gnu.txt), [logs/package-abi-smoke-windows-gnu.txt](logs/package-abi-smoke-windows-gnu.txt), [logs/release-dry-run-local.txt](logs/release-dry-run-local.txt); `scripts/test_release_scripts.py --package` 48 tests; CI run 51116776593 at `e4e4596`: the Ubuntu 22.04 (Xvfb) and Windows 2022 (MSVC) jobs and the licence audit passed every step: 235 tests, the test inventory, release build, package, ABI smoke of the packaged binaries, checksums, 48 release-script tests on the real package (`PROGRESS.md`, "CI on the pull request") | the Release workflow has never run; signing; the CI run on `main` after the merge has not been read |
| AT-14 Host integration | **PARTIAL** | [rawdawg.md](rawdawg.md): unmodified rawDAWg `15e35b3`, isolated, CLAP and VST3: scan, instrument metadata, load, embedded editor, edits both ways, play (meters), stop, save, reopen, Event Horizon insert: 16 machine-checked results PASS per format; [rawdawg-host-findings.md](rawdawg-host-findings.md); [logs/rawdawg-journey.txt](logs/rawdawg-journey.txt) | The live trajectory and scope inside the host: BLOCKED (the host's only audio device here, ALSA `null`, runs faster than real time, so the telemetry rings overflow every editor frame and the editor shows gaps instead of a picture). Nothing was heard. Bend, sustain, live MIDI, automation clips: NOT RUN. Host offline export still omits third-party instruments and VST3 `IMidiMapping` is still missing in the host (host findings, not worked around). Independent hosts and validators: NOT RUN (none installed) |
| AT-15 Musical review | **OPEN** (first impression only) | [listening-review.md](listening-review.md): the owner's first remark on the dry renders, 2026-12-22: "they seem fine". Not a sign-off | The owner has to listen: `artifacts/listening/` (regenerate with `cargo xtask listen --out artifacts/listening`), checklist at the end of the listening manifest. Nothing in this repository is a listening result |

## Commands (this machine)

```bash
cargo fmt --all -- --check
```
```bash
cargo clippy --workspace --all-targets --locked -- -D warnings
```
```bash
AT_REQUIRE_DISPLAY=1 DISPLAY=:0 LIBGL_ALWAYS_SOFTWARE=1 cargo test --workspace --locked --no-fail-fast
```

The last one is the TDD's `AT_REQUIRE_DISPLAY=1 xvfb-run -a cargo test …` with the WSLg display in place of Xvfb,
which is not installed here. Result of the logged run: 18 test targets, 235 tests, 0 failed. The same suite as Windows (gnu build) executables:
19 executables, 232 tests, 0 failed.

```bash
cargo build --workspace --release --locked
cargo xtask render --preset "Spiral Bass" --input chord --seconds 12 --out artifacts/spiral.wav
cargo xtask listen --out artifacts/listening --manifest docs/verification/listening-manifest.md
cargo xtask bench --seconds 10 --package dist/attractor-0.1.0-linux-x86_64 --target-minutes 10 --out docs/verification/bench.md
cargo xtask soak --minutes 30 --log docs/verification/logs/soak.txt
cargo xtask package
cargo xtask abi-smoke --package dist/attractor-0.1.0-linux-x86_64 --expect-version 0.1.0
python3 scripts/test_release_scripts.py
python3 scripts/mutation_check.py
```

## What no gate here shows

* How Attractor sounds, beyond the owner's first remark in listening-review.md. The development machine has no sound card; nothing was heard in a host.
* Real-time behaviour with an audio device (xruns), or on dedicated hardware.
* Behaviour of the MSVC build beyond CI's tests and ABI smoke (it was never loaded in a host or a validator), or with a GPU OpenGL driver.
* Behaviour in any host other than rawDAWg, or under any external validator.
