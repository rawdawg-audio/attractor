# Contributing to Attractor

Thanks for your interest. Attractor is a nonlinear dynamical-system synthesizer, an instrument
to be distributed as CLAP and VST3 for Windows x64 and Ubuntu x86_64. Stable sessions, a calm
real-time thread and honest evidence matter more than feature count. Please read this page before
opening an issue or a pull request.

## Ground rules

- **The design document is the contract.** `Attractor-TDD.md` defines what Attractor is
  and the acceptance tests AT-01 … AT-15. Do not silently weaken or remove a requirement to fit
  the code: propose an amendment, or record a decision in `docs/adr/` with evidence, alternatives
  and compatibility impact. That includes the mathematics: the equations, coefficients, time
  scales, step limits and the Tuned formula are not tuned by taste in a pull request.
- **Compatibility is a promise.** Parameter IDs, keys, ranges and defaults, the CLAP ID, the VST3
  class IDs and the state and preset formats are stable (ADR 0001). A change that would alter how
  an existing session or automation lane sounds needs a version, a migration and an ADR.
- **One implementation.** CLAP and VST3 share the same parameters, state and DSP in
  `crates/core`; the adapters only translate. No behaviour that exists in one format only.
- **An ordinary plugin.** No host-specific code and no special case for any host. rawDAWg is a
  reference host only: Attractor does not depend on it, share code or IDs with it, or change
  it. A host defect is recorded with a minimal reproduction (see
  `docs/verification/rawdawg-host-findings.md`), not worked around.
- **Stack.** Native Rust; libraries for infrastructure only (plugin ABIs, windowing, OS
  bindings). The musical processing is implemented in this repository; no external synthesizer, DSP
  engine or plugin framework.
- **Real-time safety.** On the audio path: no allocation or deallocation, no locks, no blocking,
  no file or network I/O, no formatting or logging, no thread creation, no panics. Prepare
  everything off-thread. No NaN propagation, no output above the ceiling, no hidden quality reduction: the systems are
  integrated with RK4 at twice the host rate with the documented step budget, a solver fault is
  reported and never clamped away, and output never depends on how a host cuts blocks.
- **`unsafe` is documented.** Every `unsafe` block states its invariants in a `SAFETY:` comment
  (`undocumented_unsafe_blocks` is denied). `crates/core` forbids `unsafe` altogether.
- **Tests exercise real behaviour.** Acceptance tests run the production engine and the real
  plugin entry points. No hard-coded success, fake buffers, skipped assertions or mocks presented
  as working features. A test that needs a display reports `NOT RUN` when there is none (and
  fails when `AT_REQUIRE_DISPLAY` is set), never `PASS`.
- **Never fabricate evidence.** Report what passed, what failed and what was not run. Platform,
  hardware, listening and real-host gates stay open until they have really been checked. A
  spectrum is not a listening result.
- **Numerical tests need an independent reference.** Compare the engine with the separate
  reference in `crates/core/tests/common`, over short horizons with explicit tolerances; chaotic
  trajectories are never compared bit for bit across platforms or over long horizons.
- **Dependencies.** crates.io only, pinned exactly in `Cargo.toml` and `Cargo.lock`, checked by
  `cargo deny check licenses sources` against `deny.toml`. Copyleft or commercially restricted
  licences need the maintainer's review first.
- Be respectful. This project follows the [Code of Conduct](CODE_OF_CONDUCT.md).

## Reporting issues

Use the issue forms: **Bug report**, **Host compatibility**, **Feature request** or **Question**.
Security problems go through private reporting, not public issues (see
[SECURITY.md](SECURITY.md)). Please do not attach copyrighted material you do not own (commercial
sample libraries, other people's projects or recordings).

## Development setup

The repository is being built slice by slice (`docs/IMPLEMENTATION_PLAN.md`); `PROGRESS.md` says
which of the commands below already exist. A command for a part that is not there yet fails; it
does not pass.

Requirements: the toolchain pinned in `rust-toolchain.toml` (installed automatically by
`rustup`). On Ubuntu 22.04 or later:

```bash
sudo apt install build-essential pkg-config libx11-dev libx11-xcb-dev libxcb1-dev libxcursor-dev \
  libgl1-mesa-dev libegl1-mesa-dev xvfb
```

On Windows: the MSVC Build Tools with a Windows SDK. Nothing else is needed.

The checks CI runs on Ubuntu and Windows, in order:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo build --workspace --release --locked
cargo xtask package
cargo xtask abi-smoke --package "dist/attractor-<version>-linux-x86_64" --expect-version <version>
python3 scripts/test_release_scripts.py
```

The two editor embedding tests (`at09_clap_gui`, `at10_vst3_gui`) open a real window and need a
display and an OpenGL driver. On a headless Ubuntu machine:

```bash
AT_REQUIRE_DISPLAY=1 xvfb-run -a cargo test --workspace --locked
```

Platform code should also be checked for the other OS. From Linux, with a MinGW-w64 linker
installed:

```bash
rustup target add x86_64-pc-windows-gnu
cargo clippy --workspace --all-targets --locked --target x86_64-pc-windows-gnu -- -D warnings
```

Under WSL the whole suite can also be run as Windows executables (a MinGW build, not the MSVC
build that CI makes):

```bash
scripts/windows_gnu_tests.sh
```

Longer runs, when your change touches them: `cargo xtask bench` (performance),
`cargo xtask soak --minutes 30` (stability), `cargo xtask listen --out artifacts/listening`
(the listening set), `python3 scripts/mutation_check.py` (do the tests notice a broken engine?),
`python3 scripts/test_release_scripts.py` (the release logic and its negative cases),
and the validators (`clap-validator`, `pluginval`) described in
`docs/verification/hosts-and-validators.md`.

## Pull requests

- Keep a pull request to one vertical slice: the behaviour, its tests, its place in the editor,
  and the user-facing documentation (`docs/USER_GUIDE.md`) together.
- Fill in the pull request template, including the commands you ran and their actual output.
- CI must be green on Ubuntu and Windows.
- Update `PROGRESS.md` and `docs/verification/` with the evidence for what you touched; add an
  ADR under `docs/adr/` for decisions.
- Commit messages say what changed and why, in the imperative or as a summary of the change.

## Releases

Releases are cut by the maintainer with the **Release** workflow (Actions → Release → Run
workflow, choosing a semver bump) or by pushing a `vX.Y.Z` tag. The workflow only releases a
commit that passed CI, stamps the version, builds the Ubuntu and Windows archives, unpacks and
smoke-tests each one, and only then publishes them with checksums and creates the tag. It never
commits to `main`.
Its "dry run" option builds and tests the archives without tagging or publishing. The first
patch dispatch from the committed version 0.1.0 produces 0.1.1; to release 0.1.0 itself, push the
tag `v0.1.0` on a commit whose CI is green. The logic is in `scripts/release/`.

## License

The project is distributed under the terms in [LICENSE](LICENSE). Contributions are accepted under
the same terms.
