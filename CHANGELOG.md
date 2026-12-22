# Changelog

All notable changes to Attractor are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/); versions follow
[Semantic Versioning](https://semver.org/spec/v2.0.0.html). Release versions come from Git tags; the version in
`Cargo.toml` is the floor between releases.

Parameter IDs and keys, the CLAP ID, the VST3 class IDs and the state and preset formats are stable across releases
(ADR 0001). A change that alters how an existing session sounds is called out here.

## [Unreleased]

Nothing has been released. This section describes what the repository contains while it is being built; the
authoritative status is [PROGRESS.md](PROGRESS.md). Items are added here when their code and tests exist, not before.

### Added

- The dynamics core: the Lorenz, Rössler and Thomas vector fields, classical RK4 in double precision with a budget of
  one to four steps per internal sample and a fault envelope, warm-state tables generated at preparation, and a
  deterministic SplitMix64 seed mixer.
- The synthesis path at twice the host rate: coordinate readout and stereo projection, Orbit (the coordinates are the
  signal) and Tuned (a MIDI-tuned sine reshaped by the trajectory, with frequency masks), a per-voice DC blocker, a
  linear ADSR, a 65-tap half-band decimator with a fixed 16-frame latency, and an output ceiling at 0.99.
- Eight voices with residual fades for stolen and faulted voices, a 4096-entry note ledger, dialect-scoped note-offs,
  sustain pedal, pitch bend (±2 semitones), CC120/121/123, sample-accurate automation of all 14 parameters, and
  all-or-nothing admission of each processing call.
- The parameter schema (IDs 100–113), the strict `attractor-state` and `attractor-preset` version 1 documents, and
  fifteen draft factory patches (values still being tuned by measurement; not yet auditioned).
- Lock-free transport for parameters, editor edits, state restores, meters and trajectory/scope telemetry.
- Tools: `cargo xtask render` (offline WAV from the production engine).
- Repository baseline: agent and contributor instructions, ADRs 0001–0005, the implementation plan, a first user
  guide, CI and release workflows with their script logic (not yet run on GitHub).

### Not yet present

- The CLAP and VST3 adapters, the editor, packages, the listening set, benchmarks, validator and host evidence.
