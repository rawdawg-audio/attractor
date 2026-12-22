# Attractor

A nonlinear dynamical-system synthesizer. Each voice integrates one of three systems of
differential equations in real time (Lorenz, Rössler or Thomas) and turns the trajectory into
sound. A few controls change the system itself, how fast it runs and which of its coordinates you
hear.

Attractor is an ordinary third-party **instrument** plugin, to be distributed as **CLAP** and
**VST3** for **Windows x64** and **Ubuntu x86_64**. It follows the structure of its sibling
[Mandelbrot](https://github.com/rawdawg-audio/mandelbrot) and is developed against
[rawDAWg](https://github.com/rawdawg-audio/rawDAWg) as a reference host, but it does not depend
on either, is not part of them, and is meant to work in any CLAP or VST3 host. It makes sound;
[Event Horizon](https://github.com/rawdawg-audio/event-horizon) is an effect you can put after
it like after any instrument. Neither needs the other.

> **Status: in development. Not released, and not release-ready.** The engine, both plugin
> adapters and the editor exist and pass their automated tests on Linux; packaging, the mutation
> check and the host journey are being finished, and several gates cannot be run on the
> development machine (Windows MSVC, CI, validators, a sound card). Nobody has listened to
> Attractor yet: every statement about its sound in this repository is a measurement or a
> hypothesis, not a judgement. What exists, what was run and what is still open is in
> [PROGRESS.md](PROGRESS.md) and [docs/verification/](docs/verification/README.md).

## Two ways of playing the same systems

- **Orbit.** The projected coordinates of the trajectory *are* the signal. The key and the Rate
  control set how fast the system runs, not a pitch: a chaotic trajectory has no guaranteed
  fundamental, a periodic one has whatever period the system has, and some settings spiral into
  an equilibrium and fall nearly silent. Above a speed limit the flow is capped, and the plugin
  says so. These are properties of the systems, shown to the player, not hidden.
- **Tuned.** A phase-continuous sine at the key's pitch is the reference. The same integrated
  trajectory bends its phase and adds a moving second harmonic, by an amount set with
  Influence; at Influence 0 it is a pure sine. Pitch bend and chords behave as on any
  instrument. Strong modulation adds sidebands; a single perceived pitch is not promised at
  every setting.

Model, Mode and Seed are read when a note starts; a sounding note keeps its own. Everything else
moves sounding notes smoothly.

## What it is made of

- **Three models, exactly as published**, integrated in double precision with classical RK4, at
  twice the host sample rate, with a bounded number of steps per sample. No random forcing, no
  clipping inside the equations, no lookalike LFO. Dynamics moves the coefficient of the chosen
  system (Lorenz ρ 20…40, Rössler c 2.5…6, Thomas b 0.30…0.18) and shows its actual value.
- **Eight voices**, each with its own trajectory. Every note starts from a point on the
  attractor chosen deterministically from the patch Seed, the key and the order of notes: the
  same seed and the same performance render the same audio on the same build.
- **A fixed signal path:** per-voice DC blocker, ADSR and velocity, 2× oversampling with a
  65-tap decimator, a protective output ceiling at 0.99, exact silence when nothing sounds. The
  plugin reports a fixed latency of 16 frames.
- **A strict, versioned patch format** (`attractor-state` version 1, preset files
  `.attractorpreset`) shared by both plugin formats.

Not in 0.1, on purpose: effects and filters, further models, user equations, unison, MPE,
microtonal tuning, tempo sync, a sequencer, MIDI output, macOS, other plugin formats. The
[design contract](Attractor-TDD.md) lists the scope and every acceptance gate.

## Build and try it

Requirements: Rust (the toolchain pinned in `rust-toolchain.toml` is installed automatically by
`rustup`). The editor and the plugin adapters will additionally need, on Ubuntu 22.04 or later:

```bash
sudo apt install build-essential pkg-config libx11-dev libx11-xcb-dev libxcb1-dev libxcursor-dev libgl1-mesa-dev libegl1-mesa-dev
```

and on Windows the MSVC Build Tools with a Windows SDK.

Render a factory patch with the production engine (writes a 32-bit float WAV; no audio device is
opened, nothing is normalized):

```bash
cargo xtask render --preset "Spiral Bass" --input chord --seconds 12 --out artifacts/spiral.wav
```

Packaging (`cargo xtask package`), installation into the user plugin folders
(`cargo xtask install --from dist/<package>`), the listening set (`cargo xtask listen`) and the
benchmarks are part of the plan and are documented here as they land; see
[docs/IMPLEMENTATION_PLAN.md](docs/IMPLEMENTATION_PLAN.md).

## Test

```bash
cargo fmt --all -- --check
```

```bash
cargo clippy --workspace --all-targets --locked -- -D warnings
```

```bash
cargo test --workspace --locked --no-fail-fast
```

The editor embedding tests (once they exist) need a display; on a headless Ubuntu machine use
`AT_REQUIRE_DISPLAY=1 xvfb-run -a cargo test --workspace --locked --no-fail-fast`. More:
[CONTRIBUTING.md](CONTRIBUTING.md).

## Layout

| Path | What it holds |
|---|---|
| `Attractor-TDD.md` | The design and acceptance contract (AT-01 … AT-15) |
| `crates/core` | Equations, integrator, synthesis, voices and events, parameters, state, real-time transport. No `unsafe`, no host or UI dependency |
| `crates/editor`, `crates/clap`, `crates/vst3` | The shared native editor (real trajectory, scope and meters) and the two thin format adapters |
| `xtask` | Developer tools: render, listen, survey, bench, soak, package, install, abi-smoke |
| `test-support/`, `scripts/` | Test helpers; CI and release logic with its own tests |
| `docs/adr/`, `docs/verification/` | Decisions; evidence for every gate |

## Documentation

- [User guide](docs/USER_GUIDE.md): the controls, the modes, MIDI support, limits.
- [Design contract](Attractor-TDD.md) and decisions:
  [scope and identities](docs/adr/0001-scope-identities-license.md),
  [invariants and failure model](docs/adr/0002-invariants-failure-model.md),
  [dynamics and pitch](docs/adr/0003-dynamics-and-pitch.md),
  [anti-aliasing and budget](docs/adr/0004-antialiasing-and-budget.md),
  [state, events and threads](docs/adr/0005-state-event-and-thread-contract.md).
- [Implementation plan](docs/IMPLEMENTATION_PLAN.md), [progress and open gates](PROGRESS.md),
  [verification evidence](docs/verification/README.md).
- [Changelog](CHANGELOG.md), [contributing](CONTRIBUTING.md), [security policy](SECURITY.md),
  [code of conduct](CODE_OF_CONDUCT.md).

## References

The Lorenz and Rössler systems and their classical parameters are as tabulated by J. C. Sprott,
[Common Chaotic Systems](https://sprott.physics.wisc.edu/chaos/comchaos.htm) (after Lorenz 1963
and Rössler 1976). Thomas' cyclically symmetric system and the example `b = 0.208186` are as
described in
[Machine learning for detection of equivariant finite symmetry groups in dynamical systems](https://iopscience.iop.org/article/10.1088/2632-2153/ade04d/meta),
§5.1. The sonification, the control ranges and the time scales are this project's own design
choices, not results of those references.

## Licence

GNU Affero General Public License v3 or later; see [LICENSE](LICENSE). Third-party software in
the plugin binaries will be listed in `THIRD-PARTY-NOTICES.md` (generated with `cargo about`
when the plugin crates exist).
