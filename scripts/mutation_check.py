#!/usr/bin/env python3
"""Mutation check: remove one behaviour at a time and confirm its test fails.

Each entry breaks a single place in production code (Rust, a release script or a workflow), runs
the test that is supposed to guard it, expects that test to FAIL, and restores the file. A
mutation whose test still passes is reported as SURVIVED (a gap). A mutant that does not compile
is INVALID: a compile error is not a detection.

    python3 scripts/mutation_check.py [--out docs/verification/mutation.md] [--only NAME]
    python3 scripts/mutation_check.py --check                 # every pattern occurs exactly once; nothing is run
    python3 scripts/mutation_check.py --shard K/N --rows F    # run every N-th mutation, write the results to F
    python3 scripts/mutation_check.py --merge F... --out M    # one report from the results of all shards

Before anything is mutated, every guarding test is run once on the unmutated tree and must pass:
a test that fails anyway would otherwise count as a detection.

The working tree must be clean for the files involved; every file is restored from the copy read
before the mutation, also on interruption (SIGINT, SIGTERM, SIGHUP), and the script ends by
checking that `git diff` is empty for every file it touched. The original of the file being
mutated is also kept under `target/mutation-backup/` (with the mutated text) for the duration of
the run, so a run that was killed outright is repaired by the next start of this script, if the
file still holds the mutation; a file that was changed since is left alone and the run stops.

The check rewrites source files while it runs. Run it in a checkout nobody else is building in
(a clone of the commit under test is the simplest); `--shard` exists so that several clones, each
with its own `target/`, can share the list.
"""
import json
import os
import re
import signal
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BACKUP = ROOT / "target" / "mutation-backup"

CORE = ["-p", "attractor-core"]
EDITOR = ["-p", "attractor-editor", "--test", "at08_editor"]
CLAP = ["-p", "attractor-clap", "--test", "at09_clap_abi"]
CLAP_EDITOR = ["-p", "attractor-clap", "--test", "at09_clap_editor_path"]
VST3 = ["-p", "attractor-vst3", "--test", "at10_vst3_abi"]
XTASK = ["-p", "xtask"]
PY = "python"  # marker: run scripts/test_release_scripts.py with the given test names


def at(n, name):
    """`cargo test` arguments for one test of an acceptance file of the core."""
    files = {1: "at01_dynamics", 2: "at02_sonification", 3: "at03_pitch_audio", 4: "at04_voices", 5: "at05_events", 6: "at06_realtime", 7: "at07_state"}
    return CORE + ["--test", files[n], name]


def lib(name):
    return CORE + ["--lib", name]


RK4_SUM = (
    "        s[0] + h * (k1[0] + 2.0 * k2[0] + 2.0 * k3[0] + k4[0]) / 6.0,\n"
    "        s[1] + h * (k1[1] + 2.0 * k2[1] + 2.0 * k3[1] + k4[1]) / 6.0,\n"
    "        s[2] + h * (k1[2] + 2.0 * k2[2] + 2.0 * k3[2] + k4[2]) / 6.0,\n"
)
EULER_SUM = "        s[0] + h * k1[0],\n        s[1] + h * k1[1],\n        s[2] + h * k1[2],\n"
LANE_SUM = "next[c][i] = s[c][i] + h[i] * (k1[c][i] + 2.0 * k2[c][i] + 2.0 * k3[c][i] + k4[c][i]) / 6.0;"
NOTE_OFF_FIND = "let found = self.oldest_down(|h| h.origin == origin && addr.matches(h.channel, h.key, h.note_id)).or_else(|| {"
VALID_PLAIN = "plain.is_finite() && plain >= self.min && plain <= self.max && (!self.is_stepped() || plain.fract() == 0.0)"
FRAME_ORDER = (
    "        let (l, r) = self.tick();\n"
    "        self.fir.push(l, r);\n"
    "        let (yl, yr) = self.fir.output();\n"
    "        let (l, r) = self.tick();\n"
    "        self.fir.push(l, r);\n"
)

# (name, what is removed, file, exact old text, mutated text, test command)
# A test command is a list of `cargo test --locked` arguments, or [PY, <unittest names…>].
MUTATIONS = [
    # ---- AT-01: the vector fields, RK4, the step plan, warm states --------------------------
    ("lorenz-z-damping", "Lorenz: the −βz term of z' is missing (AT-01)",
     "crates/core/src/dynamics/lorenz.rs", "x * y - BETA * z]", "x * y]",
     at(1, "derivatives_match")),
    ("lorenz-y-damping", "Lorenz: the −y term of y' is missing (AT-01)",
     "crates/core/src/dynamics/lorenz.rs", "x * (rho - z) - y,", "x * (rho - z),",
     at(1, "every_term_of_every_field")),
    ("lorenz-sigma", "Lorenz: σ is 9 instead of 10 (AT-01)",
     "crates/core/src/dynamics/lorenz.rs", "pub const SIGMA: f64 = 10.0;", "pub const SIGMA: f64 = 9.0;",
     at(1, "derivatives_match")),
    ("rossler-a-term", "Rössler: the a·y term of y' is missing (AT-01)",
     "crates/core/src/dynamics/rossler.rs", "[-y - z, x + A * y, B + z * (x - c)]", "[-y - z, x, B + z * (x - c)]",
     at(1, "derivatives_match")),
    ("rossler-fold", "Rössler: z' ignores the coefficient c (AT-01)",
     "crates/core/src/dynamics/rossler.rs", "[-y - z, x + A * y, B + z * (x - c)]", "[-y - z, x + A * y, B + z * x + 0.0 * c]",
     at(1, "every_term_of_every_field")),
    ("thomas-damping", "Thomas: the −b·x term of x' is missing (AT-01)",
     "crates/core/src/dynamics/thomas.rs", "    fn eval(s: &State, b: f64) -> State {\n        let [x, y, z] = *s;\n        [sin(y) - b * x,", "    fn eval(s: &State, b: f64) -> State {\n        let [x, y, z] = *s;\n        [sin(y) + 0.0 * x,",
     at(1, "derivatives_match")),
    ("thomas-sine", "Thomas: x' uses y instead of sin(y) (AT-01)",
     "crates/core/src/dynamics/thomas.rs", "        [sin(y) - b * x, sin(z) - b * y, sin(x) - b * z]", "        [y - b * x, sin(z) - b * y, sin(x) - b * z]",
     at(1, "derivatives_match")),
    ("thomas-lane-term", "Thomas, lane-wise step: the −b·z term of z' is missing (AT-01)",
     "crates/core/src/dynamics/thomas.rs", "k[2][i] = sin(x[i]) - b[i] * z[i];", "k[2][i] = sin(x[i]) + 0.0 * b[i] * z[i];",
     lib("the_lane_step_is_bit_identical")),
    ("rk4-euler", "RK4 is replaced by explicit Euler: one step no longer matches the reference (AT-01)",
     "crates/core/src/integrator.rs", RK4_SUM, EULER_SUM,
     at(1, "rk4_steps_match")),
    ("rk4-euler-envelope", "RK4 is replaced by explicit Euler: the short-horizon error leaves the 1e-3 envelope (AT-01)",
     "crates/core/src/integrator.rs", RK4_SUM, EULER_SUM,
     at(1, "short_horizon_error")),
    ("rk4-euler-order", "RK4 is replaced by explicit Euler: halving the step no longer divides the error by sixteen (AT-01)",
     "crates/core/src/integrator.rs", RK4_SUM, EULER_SUM,
     at(1, "halving_the_step")),
    ("rk4-half-stage", "the second and third RK4 stages are taken at the full step (AT-01)",
     "crates/core/src/integrator.rs", "    let half = 0.5 * h;", "    let half = h;",
     at(1, "rk4_steps_match")),
    ("lane-euler", "the lane-wise Thomas step is Euler, not RK4 (AT-01)",
     "crates/core/src/dynamics/thomas.rs", LANE_SUM, "next[c][i] = s[c][i] + h[i] * k1[c][i];",
     lib("the_lane_step_is_bit_identical")),
    ("lane-euler-engine", "the lane-wise Thomas step is Euler: the engine no longer matches the oracle (AT-01, AT-02)",
     "crates/core/src/dynamics/thomas.rs", LANE_SUM, "next[c][i] = s[c][i] + h[i] * k1[c][i];",
     at(2, "the_engine_matches_the_literal_oracle")),
    ("lane-fault-check", "the lane-wise Thomas step reports every lane as admitted (AT-01, AT-12)",
     "crates/core/src/dynamics/thomas.rs", "        ok |= (good as u32) << i;", "        ok |= 1 << i;\n        let _ = good;",
     lib("the_lane_step_is_bit_identical")),
    ("fault-envelope", "the solver accepts non-finite and out-of-envelope states (AT-01)",
     "crates/core/src/integrator.rs", "    if ok {\n        Ok(next)\n    } else {\n        Err(Fault)\n    }\n}\n\n/// One explicit Euler step", "    if ok || true {\n        Ok(next)\n    } else {\n        Err(Fault)\n    }\n}\n\n/// One explicit Euler step",
     lib("a_state_outside_the_envelope")),
    ("coefficient-lorenz", "Dynamics maps to ρ = 20 + 10u instead of 20 + 20u (AT-01)",
     "crates/core/src/dynamics/mod.rs", "Model::Lorenz => 20.0 + 20.0 * u,", "Model::Lorenz => 20.0 + 10.0 * u,",
     lib("coefficient_ranges")),
    ("coefficient-rossler", "Dynamics maps to c = 2.5 + 3u instead of 2.5 + 3.5u (AT-01)",
     "crates/core/src/dynamics/mod.rs", "Model::Rossler => 2.5 + 3.5 * u,", "Model::Rossler => 2.5 + 3.0 * u,",
     lib("coefficient_ranges")),
    ("coefficient-thomas", "Dynamics raises b instead of lowering it (AT-01)",
     "crates/core/src/dynamics/mod.rs", "Model::Thomas => 0.30 - 0.12 * u,", "Model::Thomas => 0.30 + 0.12 * u,",
     lib("coefficient_ranges")),
    ("coefficient-engine", "the engine integrates with the wrong coefficient although the map is right (AT-02)",
     "crates/core/src/voice.rs", "coefficient[slot] = v.model.coefficient(c.dynamics);", "coefficient[slot] = v.model.coefficient(0.5 * c.dynamics);",
     at(2, "the_engine_matches_the_literal_oracle")),
    ("time-scale", "Rössler's traversal scale P is 5 instead of 6 (AT-02, AT-03)",
     "crates/core/src/dynamics/mod.rs", "Model::Rossler => 6.0,", "Model::Rossler => 5.0,",
     at(3, "orbit_speed_follows")),
    ("h-max", "Lorenz's largest step is 0.02 instead of 0.01 (AT-01)",
     "crates/core/src/dynamics/mod.rs", "Model::Lorenz => 0.01,", "Model::Lorenz => 0.02,",
     at(1, "rk4_steps_match")),
    ("step-plan-cap", "a tick may advance 8·h_max instead of 4·h_max (AT-01, AT-06)",
     "crates/core/src/integrator.rs", "let cap = MAX_STEPS as f64 * h_max;", "let cap = 8.0 * h_max;",
     at(6, "work_per_tick_is_bounded")),
    ("step-plan-steps", "every tick takes one step, however long (AT-01)",
     "crates/core/src/integrator.rs", "let steps = 1 + (advance > h_max) as u32 + (advance > 2.0 * h_max) as u32 + (advance > 3.0 * h_max) as u32;", "let steps = 1u32;",
     lib("plan_uses_the_fewest_steps")),
    ("rate-cap-flag", "a rate-limited voice is not flagged (AT-03)",
     "crates/core/src/integrator.rs", "let capped = requested > cap;", "let capped = requested > 1.0e9 * cap;",
     at(3, "orbit_speed_follows")),
    ("warm-spacing", "warm states are one model-time unit apart instead of two (AT-01)",
     "crates/core/src/seed.rs", "pub const WARM_SPACING_STEPS: u32 = 400;", "pub const WARM_SPACING_STEPS: u32 = 200;",
     at(1, "warm_tables_agree")),
    ("warm-transient", "the warm-up transient is 50 model-time units instead of 100 (AT-01)",
     "crates/core/src/seed.rs", "pub const WARM_TRANSIENT_STEPS: u32 = 20_000;", "pub const WARM_TRANSIENT_STEPS: u32 = 10_000;",
     at(1, "warm_tables_agree")),
    ("warm-degenerate", "a warm table collapsed onto one point is accepted (AT-01)",
     "crates/core/src/seed.rs", "if !(spread(table) >= WARM_MIN_SPREAD) {", "if false && !(spread(table) >= WARM_MIN_SPREAD) {",
     lib("a_collapsed_table_is_recognised")),
    ("seed-key", "the warm state does not depend on the key (AT-01, §3.2)",
     "crates/core/src/seed.rs", "let word = seed as u64 | (channel as u64) << 16 | (key as u64) << 24 | (serial & 0xFFFF_FFFF) << 32;", "let word = seed as u64 | (channel as u64) << 16 | (0 * key as u64) << 24 | (serial & 0xFFFF_FFFF) << 32;",
     lib("warm_index_is_pinned")),
    ("seed-serial", "repeated notes always start on the same warm state (AT-01, §3.2)",
     "crates/core/src/seed.rs", "let word = seed as u64 | (channel as u64) << 16 | (key as u64) << 24 | (serial & 0xFFFF_FFFF) << 32;", "let word = seed as u64 | (channel as u64) << 16 | (key as u64) << 24 | (0 * serial & 0xFFFF_FFFF) << 32;",
     lib("warm_index_is_pinned")),
    ("seed-mixer", "the seed mixer is not SplitMix64 (AT-01, §3.2)",
     "crates/core/src/seed.rs", "0xBF58_476D_1CE4_E5B9", "0xBF58_476D_1CE4_E5BB",
     lib("splitmix_matches")),
    ("seed-next-note", "a note starts on the default seed's state whatever the patch says (AT-05, §3.2)",
     "crates/core/src/engine.rs", "state: self.warm.state(model, warm_index(seed, channel, key, self.bank.next_serial())),", "state: self.warm.state(model, warm_index(2026, channel, key, self.bank.next_serial())),",
     at(5, "events_on_one_frame")),
    ("sine-coefficient", "the pure-arithmetic sine has a wrong Taylor coefficient (AT-01)",
     "crates/core/src/trig.rs", "    let a = -1.0 / 6.0\n", "    let a = -1.0 / 6.5\n",
     lib("matches_the_library_sine")),
    ("sine-sign", "the pure-arithmetic sine loses the sign of odd half-turns (AT-01)",
     "crates/core/src/trig.rs", "let sign = 1.0 - 4.0 * (half - ((half + ROUND) - ROUND)).abs();", "let sign = 1.0 + 0.0 * half;",
     lib("matches_the_library_sine")),
    # ---- AT-02: sonification -------------------------------------------------------------------
    ("readout-scale", "Lorenz's Y is read with the scale of X (AT-02)",
     "crates/core/src/projection.rs", "Model::Lorenz => ([0.0, 0.0, 25.0], [20.0, 25.0, 20.0]),", "Model::Lorenz => ([0.0, 0.0, 25.0], [20.0, 20.0, 20.0]),",
     lib("readout_centres_and_scales")),
    ("projection-ignored", "Projection always reads X (AT-02)",
     "crates/core/src/projection.rs", "(1.0 - self.t) * c[self.i] + self.t * c[(self.i + 1) % 3]", "c[0] + 0.0 * (self.t + self.i as f64)",
     at(2, "model_dynamics_and_projection")),
    ("projection-side", "the left channel reads the right channel's projection (AT-02)",
     "crates/core/src/projection.rs", "left: Segment::new(shifted(p, 1.0 / 3.0)),", "left: Segment::new(shifted(p, 2.0 / 3.0)),",
     at(2, "the_engine_matches_the_literal_oracle")),
    ("width-ignored", "Stereo Width does nothing (AT-02)",
     "crates/core/src/projection.rs", "((1.0 - w) * q0 + w * self.left.read(c), (1.0 - w) * q0 + w * self.right.read(c))", "(q0 + 0.0 * w, q0)",
     at(2, "width_zero_is_bit_identical")),
    ("mono-exactness", "Width 0 is not exactly mono (AT-02)",
     "crates/core/src/projection.rs", "((1.0 - w) * q0 + w * self.left.read(c), (1.0 - w) * q0 + w * self.right.read(c))", "((1.0 - w) * q0 + w * self.left.read(c), (1.0 - w) * q0 + w * self.right.read(c) + 1.0e-12)",
     at(2, "width_zero_is_bit_identical")),
    ("soft-bound", "the readout bound is t/(1+t²) instead of t/(1+|t|) (AT-02)",
     "crates/core/src/projection.rs", "    t / (1.0 + t.abs())", "    t / (1.0 + t * t)",
     lib("soft_bound_is_odd")),
    ("tuned-phase-index", "Tuned: the phase index is 2.5 instead of 1.5 (AT-02)",
     "crates/core/src/oscillator.rs", "sin(self.angle + 1.5 * q)", "sin(self.angle + 2.5 * q)",
     at(2, "the_engine_matches_the_literal_oracle")),
    ("tuned-first-weight", "Tuned: the phase-modulated term weighs 0.5 instead of 0.75 (AT-02)",
     "crates/core/src/oscillator.rs", "let mutated = 0.75 * (self.m1 *", "let mutated = 0.5 * (self.m1 *",
     lib("tuned_formula_reference")),
    ("tuned-second-weight", "Tuned: the second harmonic weighs 0.5 instead of 0.25 (AT-02)",
     "crates/core/src/oscillator.rs", "+ 0.25 * q * (self.m2 * self.second)", "+ 0.5 * q * (self.m2 * self.second)",
     at(2, "the_engine_matches_the_literal_oracle")),
    ("influence-ignored", "Tuned always plays at full Influence (AT-02)",
     "crates/core/src/voice.rs", "(carrier.sample(ql, c.influence), carrier.sample(qr, c.influence))", "(carrier.sample(ql, 1.0 + 0.0 * c.influence), carrier.sample(qr, 1.0))",
     at(2, "tuned_at_influence_zero")),
    ("orbit-hidden-carrier", "Orbit mixes a carrier into the coordinates (AT-02)",
     "crates/core/src/voice.rs", "            Mode::Orbit => (ql, qr),", "            Mode::Orbit => {\n                self.phase = wrap_phase(self.phase + hz * c.inv_internal);\n                (ql + 0.1 * crate::trig::sin(std::f64::consts::TAU * self.phase), qr)\n            }",
     at(2, "the_engine_matches_the_literal_oracle")),
    ("advance-order", "a tick reads the state before advancing it (AT-02, ADR 0003)",
     "crates/core/src/voice.rs", "        let (ql, qr) = c.readout.read(&coordinates(self.model, &self.state));", "        let (ql, qr) = c.readout.read(&coordinates(self.model, &self.state));\n        let (ql, qr) = (ql * 1.001, qr);",
     at(2, "the_engine_matches_the_literal_oracle")),
    ("voice-gain", "the fixed voice gain is 1/2 instead of 1/4 (AT-02)",
     "crates/core/src/voice.rs", "pub const VOICE_GAIN: f64 = 0.25;", "pub const VOICE_GAIN: f64 = 0.5;",
     at(2, "tuned_at_influence_zero")),
    ("output-gain", "Output in dB is converted as a power ratio (AT-02)",
     "crates/core/src/engine.rs", "    10f64.powf(db / 20.0)", "    10f64.powf(db / 10.0)",
     at(2, "tuned_at_influence_zero")),
    ("ceiling-bypassed", "the soft ceiling is bypassed (AT-02, AT-03)",
     "crates/core/src/engine.rs", "let (ol, or) = (soft_ceiling(pl), soft_ceiling(pr));", "let (ol, or) = (pl, pr);",
     at(2, "output_is_finite_and_bounded")),
    ("ceiling-knee", "the ceiling starts shaping at 0.5 instead of 0.85 (AT-03)",
     "crates/core/src/engine.rs", "pub const CEILING_KNEE: f32 = 0.85;", "pub const CEILING_KNEE: f32 = 0.5;",
     lib("ceiling_is_linear")),
    ("protection-meter", "the protection counter never counts (AT-02)",
     "crates/core/src/engine.rs", "        if pre > CEILING_KNEE {", "        if pre > 100.0 * CEILING_KNEE {",
     at(2, "output_is_finite_and_bounded")),
    ("scope-not-output", "the scope's channels are swapped: it is not the output (AT-02)",
     "crates/core/src/engine.rs", "self.scope[at] = [a, b];", "self.scope[at] = [b, a];",
     at(2, "the_scope_is_the_output")),
    ("trajectory-cadence", "trajectory records are taken every 32 frames instead of 16 (AT-02)",
     "crates/core/src/engine.rs", "pub const TRAJECTORY_INTERVAL: u32 = 16;", "pub const TRAJECTORY_INTERVAL: u32 = 32;",
     at(2, "the_scope_is_the_output")),
    ("trajectory-not-raw", "the trajectory record holds a rescaled coordinate, not the raw state (AT-02)",
     "crates/core/src/engine.rs", "            x: s[0] as f32,", "            x: (s[0] / 20.0) as f32,",
     at(2, "the_scope_is_the_output")),
    ("traced-voice", "the meter traces the oldest voice instead of the newest (AT-04, §8)",
     "crates/core/src/voice.rs", "best.is_none_or(|b| v.serial > self.voices[b].serial)", "best.is_none_or(|b| v.serial < self.voices[b].serial)",
     at(4, "channel_mode_messages")),
    ("dc-coefficient", "the DC blocker's corner is 100 Hz instead of 10 Hz (AT-03)",
     "crates/core/src/oscillator.rs", "    (-TAU * 10.0 / internal_rate).exp()", "    (-TAU * 100.0 / internal_rate).exp()",
     at(3, "the_carrier_phase_is_steady")),
    ("dc-priming", "the DC blocker starts with a step (AT-02, §4.4)",
     "crates/core/src/oscillator.rs", "            self.primed = true;\n            self.x1 = x;", "            self.primed = true;\n            self.x1 = 0.0 * x;",
     lib("dc_blocker_starts_without_a_step")),
    ("dc-blocker-missing", "the DC blocker passes its input through (AT-02)",
     "crates/core/src/voice.rs", "let (yl, yr) = (self.dc[0].process(xl, c.dc_r), self.dc[1].process(xr, c.dc_r));", "let (yl, yr) = (xl + 0.0 * c.dc_r, xr);",
     at(2, "sustained_notes_carry_no_dc")),
    ("dc-floor", "the DC blocker's state may go subnormal (AT-06)",
     "crates/core/src/oscillator.rs", "self.y1 = if y.abs() < DC_FLOOR { 0.0 } else { y };", "self.y1 = y;",
     at(6, "nothing_goes_subnormal")),
    # ---- AT-03: pitch, latency, tapers ---------------------------------------------------------
    ("tuning", "A4 is 441 Hz (AT-03)",
     "crates/core/src/oscillator.rs", "    440.0 * semitone_ratio(key - 69.0)", "    441.0 * semitone_ratio(key - 69.0)",
     at(3, "tuned_reference_pitch")),
    ("bend-range", "the pitch-bend range is an octave (AT-03)",
     "crates/core/src/midi.rs", "pub const BEND_RANGE: f64 = 2.0;", "pub const BEND_RANGE: f64 = 12.0;",
     at(3, "semitones_octaves_and_bend")),
    ("bend-channel", "every voice follows channel 1's pitch bend (AT-03)",
     "crates/core/src/voice.rs", "let (f, plan) = v.plan(c, bend_ratio[v.channel as usize & (CHANNELS - 1)]);", "let (f, plan) = v.plan(c, bend_ratio[0]);",
     at(3, "semitones_octaves_and_bend")),
    ("bend-jump", "pitch bend jumps instead of gliding over 5 ms (AT-03)",
     "crates/core/src/engine.rs", "self.bend[c] = smooth_step(self.bend[c], self.bend_target[c], self.k.bend);", "self.bend[c] = self.bend_target[c];",
     at(3, "semitones_octaves_and_bend")),
    ("phase-reset", "automation that changes the flow resets the carrier phase (AT-03)",
     "crates/core/src/voice.rs", "        (hz, StepPlan::new(self.model, requested))", "        let plan = StepPlan::new(self.model, requested);\n        if self.advanced != 0.0 && plan.advance != self.advanced {\n            self.phase = 0.0;\n        }\n        (hz, plan)",
     at(3, "the_carrier_phase_is_steady")),
    ("tuned-flow-scale", "Tuned runs the flow at 1/8 instead of 1/16 (AT-03)",
     "crates/core/src/dynamics/mod.rs", "Mode::Tuned => 1.0 / 16.0,", "Mode::Tuned => 1.0 / 8.0,",
     at(3, "orbit_speed_follows")),
    ("mask-taper", "the raised-cosine taper between 0.40 and 0.48 fs is missing (AT-03)",
     "crates/core/src/oscillator.rs", "0.5 * (1.0 + (PI * (ratio - MASK_FULL) / (MASK_ZERO - MASK_FULL)).cos())", "1.0 + 0.0 * PI",
     at(3, "harmonics_are_tapered")),
    ("mask-cutoff", "components above 0.48 fs are synthesized (AT-03)",
     "crates/core/src/oscillator.rs", "    } else if ratio >= MASK_ZERO {", "    } else if ratio >= 100.0 * MASK_ZERO {",
     lib("mask_is_exact_outside")),
    ("mask-second-harmonic", "the second harmonic is masked at the fundamental's frequency (AT-03)",
     "crates/core/src/oscillator.rs", "m2: mask(2.0 * norm) }", "m2: mask(norm) }",
     at(3, "harmonics_are_tapered")),
    ("mask-fundamental", "the fundamental is not tapered near the host Nyquist (AT-03)",
     "crates/core/src/oscillator.rs", "m1: mask(norm),", "m1: 1.0,",
     at(3, "harmonics_are_tapered")),
    ("decimator-skipped", "the output is the raw internal sample: no anti-alias filter (AT-03)",
     "crates/core/src/engine.rs", "        let (yl, yr) = self.fir.output();\n", "        let (yl, yr) = (l, r);\n",
     at(3, "the_carrier_phase_is_steady")),
    ("decimator-phase", "the output is taken at internal sample 2n+1 instead of 2n (AT-03)",
     "crates/core/src/engine.rs", FRAME_ORDER, FRAME_ORDER.replace("        let (yl, yr) = self.fir.output();\n", "") + "        let (yl, yr) = self.fir.output();\n",
     at(3, "the_carrier_phase_is_steady")),
    ("decimator-window", "the decimator's Kaiser window has β = 2 instead of 8 (AT-03)",
     "crates/core/src/resample.rs", "pub const KAISER_BETA: f64 = 8.0;", "pub const KAISER_BETA: f64 = 2.0;",
     lib("response_meets_the_passband")),
    ("decimator-gain", "the decimator's DC gain is one half (AT-03)",
     "crates/core/src/resample.rs", "        *tap /= sum;", "        *tap /= 2.0 * sum;",
     lib("design_is_symmetric")),
    ("decimator-drain", "the decimator never reports exact silence (AT-03, AT-04)",
     "crates/core/src/resample.rs", "        if self.zero_run >= TAPS {\n            return (0.0, 0.0);\n        }", "        if false && self.zero_run >= TAPS {\n            return (0.0, 0.0);\n        }",
     lib("impulse_comes_out_after_32")),
    ("latency-constant", "the declared latency is 15 frames (AT-03)",
     "crates/core/src/lib.rs", "pub const LATENCY_FRAMES: u32 = 16;", "pub const LATENCY_FRAMES: u32 = 15;",
     at(3, "the_carrier_phase_is_steady")),
    # ---- envelope and smoothing ----------------------------------------------------------------
    ("release-to-zero", "the release does not reach zero (AT-04)",
     "crates/core/src/envelope.rs", "self.from * (1.0 - self.pos as f64 / self.len as f64)", "self.from * (1.0 - 0.5 * self.pos as f64 / self.len as f64)",
     lib("exact_endpoints_of_every_stage")),
    ("decay-target", "the decay heads for half the sustain level (AT-04)",
     "crates/core/src/envelope.rs", "1.0 + (sustain - 1.0) * (self.pos as f64 / self.len as f64)", "1.0 + (0.5 * sustain - 1.0) * (self.pos as f64 / self.len as f64)",
     lib("exact_endpoints_of_every_stage")),
    ("attack-shape", "the attack is not linear (AT-04)",
     "crates/core/src/envelope.rs", "Stage::Attack => self.pos as f64 / self.len as f64,", "Stage::Attack => (self.pos as f64 / self.len as f64).sqrt(),",
     lib("exact_endpoints_of_every_stage")),
    ("release-from-current", "a release starts from full level instead of the current value (AT-04)",
     "crates/core/src/envelope.rs", "        let from = self.peek(sustain);", "        let from = 1.0 + 0.0 * self.peek(sustain);",
     at(4, "a_release_during_the_attack")),
    ("sustain-frozen", "the sustain stage does not follow the Sustain control (§5)",
     "crates/core/src/envelope.rs", "            Stage::Sustain => sustain,", "            Stage::Sustain => 0.5 + 0.0 * sustain,",
     lib("sustain_moves_the_decay_target")),
    ("stage-length", "envelope stages last twice as long as their control says (AT-04)",
     "crates/core/src/envelope.rs", "let n = (ms * internal_rate / 1000.0).round();", "let n = (ms * internal_rate / 500.0).round();",
     at(4, "a_release_during_the_attack")),
    ("smoothing-time", "control smoothing is ten times slower than specified (§5)",
     "crates/core/src/envelope.rs", "1.0 - (-1.0 / (ms / 1000.0 * internal_rate)).exp()", "1.0 - (-1.0 / (ms / 100.0 * internal_rate)).exp()",
     lib("smoother_reaches_the_exact_target")),
    ("smoother-snap", "a smoothed control never reaches its target exactly (AT-06)",
     "crates/core/src/envelope.rs", "    if d.abs() <= SNAP {", "    if d.abs() <= 0.0 * SNAP {",
     lib("smoother_reaches_the_exact_target")),
    ("block-rate-smoothing", "Rate is smoothed on a block-relative grid instead of every tick (AT-05)",
     "crates/core/src/engine.rs", "        self.rate = smooth_step(self.rate, v.get(P::Rate), self.k.rate);", "        if self.bank.now % 16 == 0 {\n            self.rate = smooth_step(self.rate, v.get(P::Rate), self.k.rate);\n        }",
     at(5, "output_is_bit_identical_for_every_block_partition")),
    ("gain-unsmoothed", "Output changes level in one step (AT-07, §5)",
     "crates/core/src/engine.rs", "self.gain = smooth_step(self.gain, self.gain_target, self.k.gain);", "self.gain = self.gain_target + 0.0 * self.k.gain;",
     at(3, "semitones_octaves_and_bend")),
    ("velocity-law", "velocity does not change the level (AT-04)",
     "crates/core/src/voice.rs", "((1.0 - c.velocity) + c.velocity * self.velocity)", "(1.0 + 0.0 * (c.velocity + self.velocity))",
     at(4, "velocity_zero_follows_each_dialect")),
    ("idle-ignores-glides", "the engine calls itself idle while a control is still gliding (AT-09, ADR 0005)",
     "crates/core/src/engine.rs", "!self.bank.is_sounding() && self.fir.is_drained() && self.controls_settled()", "!self.bank.is_sounding() && self.fir.is_drained()",
     CLAP + ["the_plugin_sleeps_when_idle"]),
    ("idle-ignores-decimator", "the engine calls itself idle while the decimator still rings (AT-04, AT-09)",
     "crates/core/src/engine.rs", "!self.bank.is_sounding() && self.fir.is_drained() && self.controls_settled()", "!self.bank.is_sounding() && self.controls_settled()",
     at(4, "native_note_ids_wildcards_and_chokes")),
    ("tail-formula", "the declared tail leaves out the decimator's drain (AT-04)",
     "crates/core/src/engine.rs", ".ceil() as u64 + DRAIN_FRAMES as u64", ".ceil() as u64 + 0 * DRAIN_FRAMES as u64",
     lib("tail_constants")),
    ("tail-held", "a held note reports a finite tail (AT-04)",
     "crates/core/src/engine.rs", "        if self.bank.any_held() {\n            Tail::Infinite", "        if false && self.bank.any_held() {\n            Tail::Infinite",
     at(4, "the_engine_is_exactly_silent_and_idle")),
    # ---- AT-04: voices and note ownership ------------------------------------------------------
    ("note-off-ignored", "note-offs are ignored (AT-04)",
     "crates/core/src/engine.rs", "                self.bank.note_off(origin, &addr, n, self.sustain);", "                let _ = (origin, addr, n);",
     at(4, "repeated_keys_pair")),
    ("note-identity", "a note-off ignores the note ID (AT-04)",
     "crates/core/src/voice.rs", NOTE_OFF_FIND, "let found = self.oldest_down(|h| h.origin == origin && h.channel == channel && h.key == key).or_else(|| {",
     at(4, "native_note_ids")),
    ("origin-scope", "a native key-up ends a MIDI note (AT-04)",
     "crates/core/src/voice.rs", NOTE_OFF_FIND, "let found = self.oldest_down(|h| addr.matches(h.channel, h.key, h.note_id)).or_else(|| {",
     at(4, "a_key_up_only_ends_a_note_of_its_own_dialect")),
    ("origin-scope-wildcard", "a native wildcard key-up releases MIDI notes too (AT-04)",
     "crates/core/src/voice.rs", "if h.key_down && h.origin == origin && addr.matches(h.channel, h.key, h.note_id) && self.key_up(i, release_samples, sustain)", "if h.key_down && addr.matches(h.channel, h.key, h.note_id) && self.key_up(i, release_samples, sustain)",
     at(4, "a_key_up_only_ends_a_note_of_its_own_dialect")),
    ("fifo-order", "a key-up ends the newest press of the key instead of the oldest (AT-04)",
     "crates/core/src/voice.rs", "best.is_none_or(|(_, serial)| h.serial < serial)", "best.is_none_or(|(_, serial)| h.serial > serial)",
     at(4, "repeated_keys_pair")),
    ("stale-release", "a stolen note's ledger entry keeps pointing at the slot: its late key-up releases the newer note (AT-04)",
     "crates/core/src/voice.rs", "            if self.ledger[i].voice == slot as u8 {", "            if self.ledger[i].voice == slot as u8 && slot > MAX_VOICES {",
     at(4, "repeated_keys_pair")),
    ("fault-ownership", "a faulted note's ledger entry is dropped: its late key-up releases a newer note (AT-04)",
     "crates/core/src/voice.rs", "                if self.ledger[i].key_down {\n                    self.ledger[i].voice = NO_VOICE;\n                } else {", "                if false && self.ledger[i].key_down {\n                    self.ledger[i].voice = NO_VOICE;\n                } else {",
     at(4, "a_solver_fault_fades")),
    ("sustain-scope", "pedal up releases the deferred notes of every channel (AT-04)",
     "crates/core/src/voice.rs", "if h.channel as usize == c && !h.key_down {", "if !h.key_down {",
     at(4, "the_sustain_pedal_holds")),
    ("sustain-defer", "the pedal does not hold released keys (AT-04)",
     "crates/core/src/voice.rs", "if self.sustain[h.channel as usize & (CHANNELS - 1)] && h.voice != NO_VOICE {", "if false && self.sustain[h.channel as usize & (CHANNELS - 1)] && h.voice != NO_VOICE {",
     at(4, "the_sustain_pedal_holds")),
    ("steal-order", "the newest voice is stolen instead of the oldest (AT-04)",
     "crates/core/src/voice.rs", "if v.serial < self.voices[oldest].serial {", "if v.serial > self.voices[oldest].serial {",
     at(4, "polyphony_grows_to_eight")),
    ("steal-released-first", "a held voice is stolen although a releasing one exists (AT-04)",
     "crates/core/src/voice.rs", "            if v.env.stage() == Stage::Release {\n                // A release does not depend", "            if v.env.stage() != Stage::Release {\n                // A release does not depend",
     at(4, "a_steal_takes_the_quietest")),
    ("steal-quietest", "the loudest releasing voice is stolen (AT-04)",
     "crates/core/src/voice.rs", "if pick.is_none_or(|(_, best)| level < best) {", "if pick.is_none_or(|(_, best)| level > best) {",
     at(4, "a_steal_takes_the_quietest")),
    ("steal-fade-length", "the steal fade is 64 internal samples instead of 32 (AT-04)",
     "crates/core/src/voice.rs", "pub const STEAL_FADE: u32 = 32;", "pub const STEAL_FADE: u32 = 64;",
     at(4, "polyphony_grows_to_eight")),
    ("steal-no-fade", "a stolen voice is cut without a fade (AT-04)",
     "crates/core/src/voice.rs", "        self.retire(slot, STEAL_FADE);", "        self.retire(slot, 1);",
     at(4, "polyphony_grows_to_eight")),
    ("fault-fade", "the fault fade is 1 ms instead of 5 ms (AT-04)",
     "crates/core/src/voice.rs", "pub const FAULT_FADE_MS: f64 = 5.0;", "pub const FAULT_FADE_MS: f64 = 1.0;",
     at(4, "a_solver_fault_fades")),
    ("fault-not-counted", "a solver fault is not counted (AT-04)",
     "crates/core/src/voice.rs", "                    self.stats.solver_faults = self.stats.solver_faults.saturating_add(1);\n", "",
     at(4, "a_solver_fault_fades")),
    ("fault-poisons-output", "a faulted voice's non-finite state reaches the output check too late: the readout's own check is gone (AT-04, AT-12)",
     "crates/core/src/voice.rs", "        if !(out.0.is_finite() && out.1.is_finite()) {\n            return Err(Fault);\n        }", "        if false && !(out.0.is_finite() && out.1.is_finite()) {\n            return Err(Fault);\n        }",
     at(4, "a_solver_fault_fades")),
    ("ledger-overflow", "a full note ledger is not cleared (AT-04)",
     "crates/core/src/voice.rs", "            self.stats.ledger_overflows = self.stats.ledger_overflows.saturating_add(1);\n            self.panic();\n", "            self.stats.ledger_overflows = self.stats.ledger_overflows.saturating_add(1);\n",
     at(4, "a_full_ledger_fails_closed")),
    ("residual-eviction-end", "an evicted residual's note is never reported as ended (AT-04)",
     "crates/core/src/voice.rs", "                self.push_end(r.origin, r.channel, r.key, r.note_id);\n                self.stats.residual_evictions", "                self.stats.residual_evictions",
     at(4, "a_burst_of_steals")),
    ("choke-residual", "a choke leaves the residual of a stolen note fading (AT-04)",
     "crates/core/src/voice.rs", "            if r.active && addr.matches(r.channel, r.key, r.note_id) {", "            if false && r.active && addr.matches(r.channel, r.key, r.note_id) {",
     at(4, "native_note_ids")),
    ("choke-ledger", "a choke forgets the voice but keeps the logical note (AT-04)",
     "crates/core/src/voice.rs", "            if addr.matches(h.channel, h.key, h.note_id) {\n                self.ledger_remove(i);", "            if false && addr.matches(h.channel, h.key, h.note_id) {\n                self.ledger_remove(i);",
     at(4, "native_note_ids")),
    ("cc123-pedal", "All Notes Off leaves the pedal down (AT-04)",
     "crates/core/src/voice.rs", "        let c = channel as usize & (CHANNELS - 1);\n        self.sustain[c] = false;\n", "        let c = channel as usize & (CHANNELS - 1);\n",
     at(4, "channel_mode_messages")),
    ("cc123-channel", "All Notes Off releases every channel (AT-04)",
     "crates/core/src/voice.rs", "            if h.channel as usize == c {\n                if h.voice != NO_VOICE {", "            if h.channel as usize == c || true {\n                if h.voice != NO_VOICE {",
     at(4, "channel_mode_messages")),
    ("cc120-releases", "All Sound Off only releases (AT-04)",
     "crates/core/src/engine.rs", "            EventKind::AllSoundOff { channel } => self.bank.all_sound_off(channel),", "            EventKind::AllSoundOff { channel } => {\n                let n = self.release_samples();\n                self.bank.all_notes_off(channel, n, self.sustain);\n            }",
     at(4, "channel_mode_messages")),
    ("cc121-bend", "Reset Controllers leaves the bend where it was (AT-04)",
     "crates/core/src/engine.rs", "                self.bend_target[c] = 0.0;\n                self.bend_moving |= 1 << c;\n                let n = self.release_samples();", "                let n = self.release_samples();",
     at(4, "channel_mode_messages")),
    ("reset-serial", "a reset keeps the note-on serial: the seed sequence does not start over (AT-04, AT-05)",
     "crates/core/src/voice.rs", "        self.next_serial = 0;\n", "",
     at(4, "reset_and_panic_leave_nothing_behind")),
    ("reset-filter", "a reset keeps the decimator's history (AT-04)",
     "crates/core/src/engine.rs", "        self.bank.reset();\n        self.clear_bends();\n        self.fir.reset();", "        self.bank.reset();\n        self.clear_bends();",
     at(4, "reset_and_panic_leave_nothing_behind")),
    ("panic-pedal", "the panic leaves pedals down (AT-04)",
     "crates/core/src/voice.rs", "        self.choke(&NoteAddr::ALL);\n        self.held = 0;\n        self.sustain = [false; CHANNELS];", "        self.choke(&NoteAddr::ALL);\n        self.held = 0;",
     at(4, "reset_and_panic_leave_nothing_behind")),
    ("release-end", "a note whose release ended is never reported as ended (AT-04)",
     "crates/core/src/voice.rs", "                        v.end();\n                        self.push_end(origin, channel, key, note_id);", "                        v.end();\n                        let _ = (origin, channel, key, note_id);",
     at(4, "a_release_during_the_attack")),
    ("midi-velocity-zero", "a MIDI note-on with velocity 0 starts a note (AT-04)",
     "crates/core/src/midi.rs", "        0x90 if d2 > 0 => Some(EventKind::NoteOn", "        0x90 if d2 < 200 => Some(EventKind::NoteOn",
     at(4, "velocity_zero_follows_each_dialect")),
    ("midi-cc64-threshold", "the sustain pedal is down from controller value 1 (AT-04)",
     "crates/core/src/midi.rs", "64 => Some(EventKind::Sustain { channel, down: d2 >= 64 }),", "64 => Some(EventKind::Sustain { channel, down: d2 >= 1 }),",
     lib("midi1_controllers_and_bend")),
    # ---- AT-05: the event timeline -------------------------------------------------------------
    ("event-offset", "events are applied at the start of their block (AT-05)",
     "crates/core/src/engine.rs", "            let at = e.offset as usize;\n            if at > cursor {", "            let at = 0 * e.offset as usize;\n            if at > cursor {",
     at(5, "events_take_effect_at_their_frame")),
    ("admission-order", "a call with offsets that go backwards is processed (AT-05)",
     "crates/core/src/engine.rs", "let ordered = list.windows(2).all(|w| w[0].offset <= w[1].offset);", "let ordered = list.windows(2).all(|w| w[0].offset <= w[1].offset) || true;",
     at(5, "a_malformed_call_is_rejected")),
    ("admission-range", "a call with an offset outside the block is processed (AT-05)",
     "crates/core/src/engine.rs", "let in_block = list.last().is_none_or(|e| (e.offset as usize) <= frames);", "let in_block = list.last().is_none_or(|e| (e.offset as usize) <= frames) || true;",
     at(5, "a_malformed_call_is_rejected")),
    ("admission-edge-rejected", "an event at the block length (the next call's first frame) rejects the call (AT-05)",
     "crates/core/src/engine.rs", "let in_block = list.last().is_none_or(|e| (e.offset as usize) <= frames);", "let in_block = list.last().is_none_or(|e| (e.offset as usize) < frames);",
     at(5, "events_take_effect_at_their_frame")),
    ("admission-budget", "a call with more than 4096 events is processed (AT-05)",
     "crates/core/src/engine.rs", "        if events.overflowed() || !ordered || !in_block {", "        if !ordered || !in_block {",
     at(5, "a_malformed_call_is_rejected")),
    ("rejection-keeps-notes", "a rejected call keeps its notes sounding (AT-05)",
     "crates/core/src/engine.rs", "        self.rejected_calls = self.rejected_calls.saturating_add(1);\n        self.bank.panic();", "        self.rejected_calls = self.rejected_calls.saturating_add(1);",
     at(5, "a_malformed_call_is_rejected")),
    ("rejection-keeps-history", "a rejected call keeps the decimator's history (AT-05)",
     "crates/core/src/engine.rs", "        self.bank.panic();\n        self.clear_bends();\n        self.fir.reset();", "        self.bank.panic();\n        self.clear_bends();",
     at(5, "a_malformed_call_is_rejected")),
    ("rejection-counter", "a rejected call is not counted (AT-05)",
     "crates/core/src/engine.rs", "        self.rejected_calls = self.rejected_calls.saturating_add(1);\n", "",
     at(5, "a_malformed_call_is_rejected")),
    ("rejection-output", "a rejected call leaves the host's buffers as they were (AT-05)",
     "crates/core/src/engine.rs", "            self.reject();\n            left.fill(0.0);\n            right.fill(0.0);", "            self.reject();",
     at(5, "a_malformed_call_is_rejected")),
    ("flush-notes", "a zero-frame call starts notes (AT-05)",
     "crates/core/src/engine.rs", "            for e in list {\n                match e.kind {\n                    EventKind::Param { id, plain } => self.set_param(id, plain),\n                    // Not applied (no note changes in a flush), but not hidden either.\n                    _ => self.flush_ignored = self.flush_ignored.saturating_add(1),\n                }\n            }", "            for e in list {\n                self.handle(&e.kind);\n            }",
     at(5, "a_zero_frame_call")),
    ("flush-ignored", "a zero-frame call applies nothing (AT-05)",
     "crates/core/src/engine.rs", "            for e in list {\n                match e.kind {\n                    EventKind::Param { id, plain } => self.set_param(id, plain),\n                    // Not applied (no note changes in a flush), but not hidden either.\n                    _ => self.flush_ignored = self.flush_ignored.saturating_add(1),\n                }\n            }", "            let _ = list;",
     at(5, "a_zero_frame_call")),
    ("flush-uncounted", "performance events ignored by a zero-frame call are not counted (AT-05)",
     "crates/core/src/engine.rs", "                    _ => self.flush_ignored = self.flush_ignored.saturating_add(1),", "                    _ => {}",
     at(5, "a_zero_frame_call")),
    ("tail-tombstone", "a tombstone keeps the reported tail infinite (AT-04)",
     "crates/core/src/voice.rs", "self.ledger[..self.held].iter().any(|h| h.voice != NO_VOICE)\n", "self.held > 0\n",
     at(4, "polyphony_grows_to_eight")),
    ("telemetry-gap-unmarked", "the first trajectory record after a loss is not marked (AT-08)",
     "crates/core/src/rt.rs", "TrajectoryPoint { after_gap: gap, ..*p }", "TrajectoryPoint { after_gap: false, ..*p }",
     lib("a_loss_is_marked")),
    ("malformed-admitted", "malformed single events are applied and not counted (AT-05)",
     "crates/core/src/engine.rs", "        if !kind.is_well_formed() {", "        if false && !kind.is_well_formed() {",
     at(5, "malformed_single_events")),
    ("latch-on-frame", "a note-on reads the model after all events of its frame (AT-05)",
     "crates/core/src/engine.rs", "let (model, mode, seed) = (self.values.model(), self.values.mode(), self.values.seed());", "let (model, mode, seed) = (Model::Rossler, self.values.mode(), self.values.seed());",
     at(5, "events_on_one_frame")),
    ("sort-key", "the merge orders same-offset events by arrival before rank (AT-05, AT-10)",
     "crates/core/src/midi.rs", "(events[i].offset, order[i].0, order[i].1);", "(events[i].offset, order[i].1, order[i].0);",
     lib("sorting_orders_by_offset")),
    ("buffer-grows", "the event buffer admits more than 4096 events (AT-05, AT-06)",
     "crates/core/src/midi.rs", "        if self.events.len() < MAX_EVENTS {", "        if self.events.len() < 2 * MAX_EVENTS {",
     lib("buffer_is_bounded")),
    ("stepped-rounding", "automation of a discrete parameter is not rounded (§5)",
     "crates/core/src/params.rs", "Some(if self.is_stepped() { v.round() } else { v })", "Some(v)",
     lib("automation_clamps_finite_values")),
    ("automation-clamp", "out-of-range automation is not clamped (§5)",
     "crates/core/src/params.rs", "let v = flush_tiny(plain).clamp(self.min, self.max);", "let v = flush_tiny(plain);",
     lib("automation_clamps_finite_values")),
    ("automation-non-finite", "NaN automation is admitted (§5)",
     "crates/core/src/params.rs", "    pub fn sanitize_plain(&self, plain: f64) -> Option<f64> {\n        if !plain.is_finite() {", "    pub fn sanitize_plain(&self, plain: f64) -> Option<f64> {\n        if false && !plain.is_finite() {",
     lib("automation_clamps_finite_values")),
    ("log-mapping", "the log mapping of Rate and the envelope times is linear (§5)",
     "crates/core/src/params.rs", "Mapping::Log => self.min * (self.max / self.min).powf(n),", "Mapping::Log => self.min + n * (self.max - self.min),",
     lib("mapping_is_monotonic")),
    ("tiny-values", "a control value of 1e-300 is admitted as it is (AT-06)",
     "crates/core/src/params.rs", "    if v.abs() < TINY {", "    if v.abs() < 0.0 * TINY {",
     at(6, "nothing_goes_subnormal")),
    # ---- AT-06: real time ----------------------------------------------------------------------
    ("rt-allocation", "an allocation on the audio path (AT-06)",
     "crates/core/src/engine.rs", "        let frames = left.len().min(right.len());\n", "        let frames = left.len().min(right.len());\n        std::hint::black_box(vec![0u8; 64]);\n",
     at(6, "processing_never_allocates")),
    ("rt-deallocation", "the event buffer gives its memory back on every call (AT-06)",
     "crates/core/src/midi.rs", "    pub fn clear(&mut self) {\n        self.events.clear();", "    pub fn clear(&mut self) {\n        self.events.clear();\n        self.events.shrink_to_fit();",
     at(6, "processing_never_allocates")),
    ("rt-lock", "a mutex on the audio path (AT-06)",
     "crates/core/src/engine.rs", "    fn tick(&mut self) -> (f64, f64) {\n", "    fn tick(&mut self) -> (f64, f64) {\n        static GATE: std::sync::Mutex<u32> = std::sync::Mutex::new(0);\n        drop(GATE.lock());\n",
     at(6, "audio_path_sources")),
    ("note-end-queue-grows", "the note-end queue grows instead of dropping its oldest entry (AT-06)",
     "crates/core/src/voice.rs", "        if self.ends.len() >= NOTE_END_CAPACITY {", "        if false && self.ends.len() >= NOTE_END_CAPACITY {",
     at(6, "faults_rejections_and_overflows")),
    # ---- AT-07: state --------------------------------------------------------------------------
    ("state-range", "a state document with an out-of-range value is accepted (AT-07)",
     "crates/core/src/params.rs", VALID_PLAIN, "plain.is_finite() && (!self.is_stepped() || plain.fract() == 0.0)",
     at(7, "rejects_missing_unknown")),
    ("state-integral", "a state document with half a model is accepted (AT-07)",
     "crates/core/src/params.rs", VALID_PLAIN, "plain.is_finite() && plain >= self.min && plain <= self.max",
     at(7, "rejects_missing_unknown")),
    ("state-unknown-key", "an unknown top-level key is accepted (AT-07)",
     "crates/core/src/state.rs", "if !required.contains(&key.as_str()) && !optional.contains(&key.as_str()) {", "if false && !required.contains(&key.as_str()) && !optional.contains(&key.as_str()) {",
     at(7, "rejects_missing_unknown")),
    ("state-unknown-param", "an unknown parameter key is skipped instead of refused (AT-07)",
     "crates/core/src/state.rs", "let id = ParamId::from_key(key).ok_or_else(|| StateError::UnknownKey(format!(\"params.{key}\")))?;", "let Some(id) = ParamId::from_key(key) else { continue };",
     at(7, "rejects_missing_unknown")),
    ("state-missing-param", "a missing parameter is not noticed (AT-07)",
     "crates/core/src/state.rs", "        if values[d.id.index()].is_nan() {", "        if false && values[d.id.index()].is_nan() {",
     at(7, "rejects_missing_unknown")),
    ("state-duplicate-key", "a duplicate key is accepted: the last one wins (AT-07)",
     "crates/core/src/state.rs", "            if !seen.insert(key.clone()) {", "            if false && !seen.insert(key.clone()) {",
     at(7, "rejects_malformed_truncated_duplicate")),
    ("state-size-limit", "a document over 64 KiB is parsed (AT-07)",
     "crates/core/src/state.rs", "    if bytes.len() > MAX_STATE_BYTES {", "    if bytes.len() > 100 * MAX_STATE_BYTES {",
     at(7, "size_limit_is_enforced")),
    ("state-kind", "a document of another kind is accepted (AT-07)",
     "crates/core/src/state.rs", "        Some(J::Str(k)) if k == kind => {}", "        Some(J::Str(k)) if k == kind || !k.is_empty() => {}",
     at(7, "rejects_wrong_kind_and_version")),
    ("state-version", "a document of another version is accepted (AT-07)",
     "crates/core/src/state.rs", "        Some(J::Int(v)) if *v == STATE_VERSION as f64 => {}", "        Some(J::Int(v)) if *v == STATE_VERSION as f64 || *v > 0.0 => {}",
     at(7, "rejects_wrong_kind_and_version")),
    ("state-non-finite", "a non-finite number in a document is accepted by the reader (AT-07)",
     "crates/core/src/state.rs", "        if v.is_finite() {\n            Ok(J::Num(v))", "        if v.is_finite() || true {\n            Ok(J::Num(v))",
     at(7, "rejects_malformed_truncated_duplicate")),
    ("state-canonical-integers", "discrete parameters are written as decimals: the pinned bytes change (AT-07)",
     "crates/core/src/state.rs", "        format!(\"{}\", v as i64)", "        number(v)",
     at(7, "default_document_bytes_are_pinned")),
    ("state-key-renamed", "a parameter's state key is renamed (AT-07, ADR 0001)",
     "crates/core/src/params.rs", "        \"release_ms\",", "        \"release\",",
     at(7, "default_document_bytes_are_pinned")),
    ("param-id-moved", "the first host-visible parameter ID moves (AT-07, ADR 0001)",
     "crates/core/src/params.rs", "pub const FIRST_ID: u32 = 100;", "pub const FIRST_ID: u32 = 101;",
     at(7, "default_document_bytes_are_pinned")),
    ("preset-name", "a preset name of any length and content is accepted (AT-07)",
     "crates/core/src/state.rs", "    if name.trim().is_empty() || name.len() > MAX_NAME_BYTES || name != name.trim() || name.chars().any(|c| c.is_control()) {", "    if name.trim().is_empty() {",
     at(7, "presets_carry_a_name")),
    ("preset-description", "a preset description of any length is accepted (AT-07)",
     "crates/core/src/state.rs", "    if description.len() > MAX_DESCRIPTION_BYTES || description.chars().any(|c| c.is_control() && c != '\\n') {", "    if description.chars().any(|c| c.is_control() && c != '\\n') {",
     at(7, "presets_carry_a_name")),
    ("restore-cuts-notes", "loading a patch into a playing engine cuts its notes (AT-07)",
     "crates/core/src/engine.rs", "        for id in P::ALL {\n            self.set_param(id, values.get(id));\n        }\n    }\n\n    /// See [`Tail`].", "        for id in P::ALL {\n            self.set_param(id, values.get(id));\n        }\n        self.bank.panic();\n    }\n\n    /// See [`Tail`].",
     at(7, "loading_a_patch_into_a_playing_engine")),
    ("factory-preset-invalid", "a factory preset holds a fractional seed (AT-07, AT-11)",
     "crates/core/src/presets.rs", "0.85, 400.0, 0.7, 3.5, 2026.0],", "0.85, 400.0, 0.7, 3.5, 2026.5],",
     at(7, "factory_presets_are_valid")),
    # ---- the transport between threads ---------------------------------------------------------
    ("queue-order", "the edit queue stores a value in the next slot (AT-07, §7)",
     "crates/core/src/rt.rs", "self.value[tail & self.mask].store(event.value.to_bits(), Ordering::Relaxed);", "self.value[(tail + 1) & self.mask].store(event.value.to_bits(), Ordering::Relaxed);",
     lib("edit_events_cross_the_queue")),
    ("queue-overwrite", "a full edit queue overwrites its oldest edit (§7)",
     "crates/core/src/rt.rs", "        if tail.wrapping_sub(head) > self.mask {\n            return false;\n        }\n        self.value[", "        if false && tail.wrapping_sub(head) > self.mask {\n            return false;\n        }\n        self.value[",
     lib("queue_is_fifo_bounded")),
    ("ring-overwrite", "a full telemetry ring overwrites instead of refusing (§8)",
     "crates/core/src/rt.rs", "        if tail.wrapping_sub(head) > self.mask {\n            return false;\n        }\n        let base", "        if false && tail.wrapping_sub(head) > self.mask {\n            return false;\n        }\n        let base",
     lib("ring_is_fifo_bounded")),
    ("mailbox-twice", "a restored patch is delivered again on every call (§7)",
     "crates/core/src/rt.rs", "        if s1 & 1 == 1 || s1 == *last_seen {", "        if s1 & 1 == 1 {",
     lib("mailbox_delivers_whole_tagged_sets")),
    ("edit-age", "an edit made before a restore is taken for one made after it (§7)",
     "crates/core/src/rt.rs", "d if d < EDIT_EPOCHS / 2 => EditAge::Ahead,", "d if d < EDIT_EPOCHS => EditAge::Ahead,",
     lib("edit_age_orders_generations")),
    ("backlog-gesture", "a gesture may start with no room left for its end (§7)",
     "crates/core/src/rt.rs", "if self.open[i] || used + 2 > self.capacity {", "if self.open[i] || used + 1 > self.capacity {",
     lib("backlog_is_bounded")),
    ("meter-words", "two meter fields cross the transport swapped (§8)",
     "crates/core/src/rt.rs", "        steals: w[15],\n        residual_evictions: w[16],", "        steals: w[16],\n        residual_evictions: w[15],",
     lib("every_meter_field_crosses")),
    ("meter-peaks", "meter peaks do not accumulate between two reads (§8)",
     "crates/core/src/rt.rs", "if f32::from_bits(w[i]) > f32::from_bits(self.words[i].load(Ordering::Relaxed)) {", "if true {",
     lib("shared_params_and_meter")),
    ("telemetry-serial", "only 16 bits of the voice serial cross the telemetry ring (§8)",
     "crates/core/src/rt.rs", "(p.serial as u64 & 0x00FF_FFFF) | (p.model as u64 & 0x3) << 24", "(p.serial as u64 & 0x0000_FFFF) | (p.model as u64 & 0x3) << 24",
     lib("trajectory_points_cross")),
    ("telemetry-always-on", "the audio thread publishes pictures with no editor open (§8)",
     "crates/core/src/rt.rs", "        if !self.enabled.load(Ordering::Relaxed) {\n            return;\n        }", "        if false && !self.enabled.load(Ordering::Relaxed) {\n            return;\n        }",
     EDITOR),
    # ---- AT-08: the editor ---------------------------------------------------------------------
    ("editor-fabricated-point", "the portrait plots a point the engine never produced (AT-08)",
     "crates/editor/src/ui.rs", "points: series.iter().map(|p| [p.x, p.y, p.z]).collect(),", "points: series.iter().map(|p| [p.x, p.y, p.z + 1.0]).collect(),",
     EDITOR + ["the_live_trajectory_and_the_scope"]),
    ("editor-preview-as-live", "the idle preview is presented as the live trajectory (AT-08)",
     "crates/editor/src/ui.rs", "                live: false,\n                model: preview.model,", "                live: true,\n                model: preview.model,",
     EDITOR + ["with_no_voice_the_portrait"]),
    ("editor-series-joined", "records of two different notes are drawn as one trajectory (AT-08)",
     "crates/editor/src/trajectory.rs", "if self.points.back().is_some_and(|last| last.serial != p.serial || last.model != p.model) {", "if false && self.points.back().is_some_and(|last| last.serial != p.serial || last.model != p.model) {",
     EDITOR + ["the_series_restarts"]),
    ("editor-gap-ignored", "lost trajectory records are bridged as if nothing was missing (AT-08)",
     "crates/editor/src/trajectory.rs", "            if p.after_gap {\n                self.series.clear();", "            if false && p.after_gap {\n                self.series.clear();",
     EDITOR + ["the_series_restarts"]),
    ("editor-stale-scope", "the scope keeps showing old frames when audio has stopped (AT-08)",
     "crates/editor/src/ui.rs", "        if live && port.telemetry().is_some() {\n            self.scope.extend", "        if port.telemetry().is_some() {\n            self.scope.extend",
     EDITOR),
    ("editor-gesture-end", "a slider drag never sends its end (AT-08)",
     "crates/editor/src/ui.rs", "            if self.dragging == Some(id) {\n                port.end(id);\n                self.dragging = None;\n            }", "            if self.dragging == Some(id) {\n                self.dragging = None;\n            }",
     EDITOR + ["dragging_a_slider_is_exactly_one_gesture"]),
    ("editor-closing-gesture", "closing the editor in the middle of a drag leaves the gesture open (AT-08)",
     "crates/editor/src/ui.rs", "        if let Some(id) = self.dragging.take() {\n            port.end(id);\n        }\n        self.editing = None;\n        if let Some(t) = port.telemetry() {", "        if let Some(id) = self.dragging.take() {\n            let _ = id;\n        }\n        self.editing = None;\n        if let Some(t) = port.telemetry() {",
     EDITOR + ["closing_in_the_middle_of_a_drag"]),
    ("editor-closing-telemetry", "closing the editor leaves the audio thread publishing pictures (AT-08)",
     "crates/editor/src/trajectory.rs", "        telemetry.set_enabled(false);", "        telemetry.set_enabled(true);",
     EDITOR + ["closing_in_the_middle_of_a_drag"]),
    ("editor-restore-ignored", "a host restore during a drag does not end the gesture (AT-08)",
     "crates/editor/src/ui.rs", "        if self.seen_restores.is_some_and(|seen| seen != now) {", "        if false && self.seen_restores.is_some_and(|seen| seen != now) {",
     EDITOR + ["a_restore_during_a_drag"]),
    ("editor-preset-exact", "a factory preset is recognised only bit for bit, so VST3 sessions reopen as custom patches (AT-08)",
     "crates/editor/src/ui.rs", "const LOG_CONVERSION_ERROR: f64 = 16.0 * f64::EPSILON;", "const LOG_CONVERSION_ERROR: f64 = 0.0;",
     EDITOR + ["a_factory_preset_is_recognised"]),
    ("editor-preset-loose", "an edit that changes the value text still carries the preset's name (AT-08)",
     "crates/editor/src/ui.rs", "const LOG_CONVERSION_ERROR: f64 = 16.0 * f64::EPSILON;", "const LOG_CONVERSION_ERROR: f64 = 1.0e-6;",
     EDITOR + ["a_factory_preset_is_recognised"]),
    ("editor-preset-endpoint", "a value just off the end of a range counts as the end (AT-08)",
     "crates/editor/src/ui.rs", " && sent > 0.0 && sent < 1.0;", ";",
     EDITOR + ["a_factory_preset_is_recognised"]),
    ("editor-preset-single", "a preset carried in single precision is a custom patch (AT-08)",
     "crates/editor/src/ui.rs", "let carried = [sent, f64::from(sent as f32)];", "let carried = [sent, sent];",
     EDITOR + ["a_factory_preset_is_recognised"]),
    ("editor-preset-allowance", "parameters that convert exactly get the allowance of the logarithmic ones (AT-08)",
     "crates/editor/src/ui.rs", "let inexact = d.mapping == Mapping::Log && ", "let inexact = ",
     EDITOR + ["a_typed_edit_makes_a_custom_patch"]),
    ("editor-preset-invalid", "a value that is not a number counts as the preset's (AT-08)",
     "crates/editor/src/ui.rs", "if !d.is_valid_plain(value) {", "if false {",
     EDITOR + ["a_factory_preset_is_recognised"]),
    ("editor-arrow-reloads", "after an edit the next arrow reloads the same preset instead of moving on (AT-08)",
     "crates/editor/src/ui.rs", "pick = Some(neighbour(self.last_factory, true));", "pick = Some(if current.is_some() { neighbour(self.last_factory, true) } else { self.last_factory.unwrap_or(0) });",
     EDITOR + ["the_arrows_step_to_the_neighbour"]),
    ("editor-moving-click-lost", "buttons act on the toolkit's clicks only, so a press that moves does nothing (AT-08)",
     "crates/editor/src/ui.rs", "    acted || resp.flags.contains(egui::response::Flags::FAKE_PRIMARY_CLICKED)", "    resp.clicked()",
     EDITOR + ["a_button_pressed_with_a_moving"]),
    ("editor-toolkit-click", "a click of the toolkit's counts although the press was released just outside the button (AT-08)",
     "crates/editor/src/ui.rs", "    acted || resp.flags", "    acted || resp.clicked() || resp.flags",
     EDITOR + ["a_press_means_the_same"]),
    ("editor-press-not-taken-back", "a button acts although the press was released somewhere else (AT-08)",
     "crates/editor/src/ui.rs", "acted = !down && was_pressed && here;", "acted = !down && was_pressed;",
     EDITOR + ["a_press_means_the_same"]),
    ("editor-press-began-elsewhere", "a button acts on a release although the press began somewhere else (AT-08)",
     "crates/editor/src/ui.rs", "pressed = down && here;", "pressed = down;",
     EDITOR + ["a_press_means_the_same"]),
    ("editor-presses-collapse", "two presses that arrive in one frame count as one (AT-08)",
     "crates/editor/src/ui.rs", "events.split_off(here)", "events.split_off(here.max(events.len()))",
     EDITOR + ["a_press_means_the_same"]),
    ("editor-presses-out-of-order", "presses on several buttons in one frame take effect in the order the buttons are drawn (AT-08)",
     "crates/editor/src/ui.rs", "        for (i, (event, _)) in events.iter().enumerate() {", "        for (i, (event, _)) in events.iter().enumerate().rev() {",
     EDITOR + ["presses_that_arrive_in_one_frame"]),
    ("editor-keys-collapse", "two key presses that arrive in one frame count as one (AT-08)",
     "crates/editor/src/ui.rs", "Key::Enter | Key::Space | Key::Tab => KeyPress::Ends,", "Key::Enter | Key::Space => KeyPress::Passes,\n            Key::Tab => KeyPress::Ends,",
     EDITOR + ["presses_that_arrive_in_one_frame"]),
    ("editor-list-by-toolkit-click", "the preset list opens and closes by the toolkit's clicks, also when the press was taken back (AT-08)",
     "crates/editor/src/ui.rs", "        if activated(&button) {\n            self.picker_open", "        if activated(&button) || button.clicked() {\n            self.picker_open",
     EDITOR + ["the_preset_list_opens_and_closes"]),
    ("editor-list-ignores-outside", "a press outside the open preset list does not close it (AT-08)",
     "crates/editor/src/ui.rs", "if pick.is_some() || pressed_outside {", "if pick.is_some() {",
     EDITOR + ["the_preset_list_opens_and_closes"]),
    ("editor-list-button-is-outside", "a press on the list's own button counts as one outside the list (AT-08)",
     "crates/editor/src/ui.rs", " && button_at(ctx, pos) != Some(button.id)", "",
     EDITOR + ["the_preset_list_opens_and_closes"]),
    ("editor-escape-collapses", "Escape and a release that arrive in one frame act in no order (AT-08)",
     "crates/editor/src/ui.rs", "Key::Escape => KeyPress::Ends,", "Key::Escape => KeyPress::Passes,",
     EDITOR + ["escape_acts_in_its_place"]),
    ("editor-escape-keeps-press", "Escape does not take back a press that is still held (AT-08)",
     "crates/editor/src/ui.rs", "(was_pressed && !escape(ctx), false)", "(was_pressed, false)",
     EDITOR + ["escape_acts_in_its_place"]),
    ("editor-escape-list-stays", "Escape does not close the preset list (AT-08)",
     "crates/editor/src/ui.rs", "        if escape(ui.ctx()) {", "        if false {",
     EDITOR + ["escape_acts_in_its_place"]),
    ("editor-tab-collapses", "two Tabs that arrive in one frame move the focus once, and Enter goes to the wrong button (AT-08)",
     "crates/editor/src/ui.rs", "Key::Enter | Key::Space | Key::Tab => KeyPress::Ends,", "Key::Enter | Key::Space => KeyPress::Ends,\n            Key::Tab => KeyPress::Passes,",
     EDITOR + ["a_key_that_moves_the_focus"]),
    ("editor-arrow-keys-collapse", "two arrow keys that arrive in one frame move the focus once, and Space goes to the wrong button (AT-08)",
     "crates/editor/src/ui.rs", "                } else {\n                    KeyPress::Ends\n                }", "                } else {\n                    KeyPress::Counted\n                }",
     EDITOR + ["every_arrow_key_moves"]),
    ("editor-arrow-key-too-early", "an arrow key right behind the one that reached a slider moves on from it (AT-08)",
     "crates/editor/src/ui.rs", "if on_its_way || focus != self.focus {", "if on_its_way {",
     EDITOR + ["every_arrow_key_moves"]),
    ("editor-key-before-focus", "a Tab right behind a Shift+Tab starts from the wrong control (AT-08)",
     "crates/editor/src/ui.rs", "let on_its_way = self.tabbed && (focus == self.focus || focus.is_none());", "let on_its_way = false;",
     EDITOR + ["every_arrow_key_moves"]),
    ("editor-slider-there-and-back", "a step right and one left in one frame cancel out, one by one they do not (AT-08)",
     "crates/editor/src/ui.rs", "if *counted.get_or_insert(*key) != *key => return i,", "if *counted.get_or_insert(*key) != *key && false => return i,",
     EDITOR + ["every_arrow_key_moves"]),
    ("editor-slider-steps-queue", "a held arrow key on a slider fills the queue (AT-08)",
     "crates/editor/src/ui.rs", "(slider && sideways)", "(slider && sideways && false)",
     EDITOR + ["every_arrow_key_moves"]),
    ("editor-space-typed", "the Space key types a space into the field it opens (AT-08)",
     "crates/editor/src/ui.rs", "i + 1 + usize::from(text)", "i + 1 + usize::from(text && false)",
     EDITOR + ["buttons_work_with_the_keyboard"]),
    ("editor-click-through", "a queued click goes to whatever has taken the place of its target (AT-08)",
     "crates/editor/src/ui.rs", "_ => aimed_at(ctx, e) == target,", "_ => true,",
     EDITOR + ["a_press_never_goes_to"]),
    ("editor-overwrite-at-once", "the second click of a double-click on Save overwrites the file (AT-08)",
     "crates/editor/src/ui.rs", "const QUESTION_DELAY: f64 = 0.5;", "const QUESTION_DELAY: f64 = 0.0;",
     EDITOR + ["only_a_press_made_after"]),
    ("editor-overwrite-same-button", "a press on Save that is released on Overwrite overwrites the file (AT-08)",
     "crates/editor/src/ui.rs", "ui.push_id(asking, ", "ui.push_id(false, ",
     EDITOR + ["only_a_press_made_after"]),
    ("editor-disabled-press-later", "a click on the disabled Overwrite counts when it is handled after the half second (AT-08)",
     "crates/editor/src/ui.rs", "widget.map(|w| (w.id, w.enabled))", "widget.map(|w| (w.id, true))",
     EDITOR + ["a_press_on_a_button_that_was_disabled"]),
    ("editor-disabled-keys-later", "a Tab and an Enter from before the half second answer the Overwrite question (AT-08)",
     "crates/editor/src/ui.rs", "left <= 0.0 && ctx.plugin::<OnePressPerFrame>().lock().waiting.is_empty()", "left <= 0.0",
     EDITOR + ["a_press_on_a_button_that_was_disabled"]),
    ("editor-question-withdrawn-by-space", "a held Space key withdraws the Overwrite question (AT-08)",
     "crates/editor/src/ui.rs", "if self.save_name.trim() != name {", "if edit.changed() || self.save_name.trim() != name {",
     EDITOR + ["only_a_press_made_after"]),
    ("editor-question-loses-focus", "after Save by keyboard the focus starts over instead of waiting next to the question (AT-08)",
     "crates/editor/src/ui.rs", "                    edit.request_focus();", "                    let _ = &edit;",
     EDITOR + ["only_a_press_made_after"]),
    ("editor-moved-preset-loaded", "a queued click loads the preset file that moved into the clicked one's place (AT-08)",
     "crates/editor/src/ui.rs", "ui.push_id(&listing, ", "ui.push_id(0, ",
     EDITOR + ["a_click_does_not_load_the_preset"]),
    ("editor-tooltip-swallows", "a press on a button under a tooltip is lost (AT-08)",
     "crates/editor/src/ui.rs", "m.layer_ids().filter(|l| l.order != egui::Order::Tooltip).collect()", "m.layer_ids().collect()",
     EDITOR + ["a_tooltip_over_a_button"]),
    ("editor-keyboard-click-lost", "buttons no longer act on the keyboard or for assistive tools (AT-08)",
     "crates/editor/src/ui.rs", "    acted || resp.flags.contains(egui::response::Flags::FAKE_PRIMARY_CLICKED)", "    acted",
     EDITOR + ["buttons_work_with_the_keyboard"]),
    ("editor-refused-preset-advances", "the arrows step on from a preset the plugin refused (AT-08)",
     "crates/editor/src/ui.rs", "if self.apply_patch(port, &FACTORY[i].values(), format!(\"Loaded {}\", FACTORY[i].name)) {", "if self.apply_patch(port, &FACTORY[i].values(), format!(\"Loaded {}\", FACTORY[i].name)) || true {",
     EDITOR + ["a_refused_preset_does_not_move"]),
    ("editor-panic-repeats", "the panic request is sent on every frame (AT-08)",
     "crates/editor/src/ui.rs", "            if activated(&panic) {", "            if activated(&panic) || true {",
     EDITOR + ["the_panic_button_asks_the_plugin_once"]),
    ("editor-refused-begin", "a refused gesture still sends values (AT-08)",
     "crates/editor/src/ui.rs", "            if port.begin(id) {\n                self.dragging = Some(id);\n            } else {", "            if port.begin(id) || true {\n                self.dragging = Some(id);\n            } else {",
     EDITOR + ["a_full_edit_queue_is_visible"]),
    ("editor-busy-meter-live", "an incomplete meter reading is shown as live data (AT-08)",
     "crates/editor/src/ui.rs", "        if let Some((m, seq)) = reading.filter(|(_, seq)| *seq != self.meter_seq) {", "        if let Some((m, seq)) = Some(reading.unwrap_or((Meter::default(), self.meter_seq.wrapping_add(1)))).filter(|(_, seq)| *seq != self.meter_seq) {",
     EDITOR + ["a_reopened_editor_shows_no_meter"]),
    ("editor-cap-hidden", "a rate-limited voice is not shown (AT-08)",
     "crates/editor/src/ui.rs", "            if m.capped_voices > 0 {", "            if m.capped_voices > 1000 {",
     EDITOR + ["the_rate_cap_and_solver_faults"]),
    ("editor-coefficient", "the coefficient readout is not the model's own map (AT-08)",
     "crates/editor/src/ui.rs", "Model::from_plain(port.param(ParamId::Model)), port.param(ParamId::Dynamics));\n        let stale", "Model::from_plain(port.param(ParamId::Model)), 0.5 * port.param(ParamId::Dynamics));\n        let stale",
     EDITOR + ["with_no_voice_the_portrait"]),
    # ---- AT-09: the CLAP adapter ---------------------------------------------------------------
    ("clap-event-offset", "CLAP: events are applied at the start of the block (AT-09)",
     "crates/clap/src/lib.rs", "    let time = event.header().time();", "    let time = 0 * event.header().time();",
     CLAP + ["notes_automation_and_controllers"]),
    ("clap-latency", "CLAP: the plugin reports no latency (AT-09)",
     "crates/clap/src/lib.rs", "        at_core::LATENCY_FRAMES\n", "        0 * at_core::LATENCY_FRAMES\n",
     CLAP + ["ports_latency_and_parameters"]),
    ("clap-rejected-published", "CLAP: automation of a rejected call reaches the store the host reads back (AT-09)",
     "crates/clap/src/lib.rs", "        if status.rejected {\n            self.shared.core.rejected_calls.fetch_add(1, Ordering::Relaxed);\n        } else {\n            publish_params(&self.events, &self.shared.core.params);\n        }\n        self.report_note_ends(events.output);", "        if status.rejected {\n            self.shared.core.rejected_calls.fetch_add(1, Ordering::Relaxed);\n        }\n        publish_params(&self.events, &self.shared.core.params);\n        self.report_note_ends(events.output);",
     CLAP + ["a_call_the_engine_rejects"]),
    ("clap-accepted-unpublished", "CLAP: accepted automation is not published to the host's store (AT-09)",
     "crates/clap/src/lib.rs", "        if let EventKind::Param { id, plain } = e.kind {\n            params.set(id, plain);", "        if let EventKind::Param { id, plain } = e.kind {\n            let _ = (id, plain, params);",
     CLAP),
    ("clap-note-end-midi", "CLAP: NOTE_END is sent for notes that arrived as MIDI (AT-09)",
     "crates/clap/src/lib.rs", "            Origin::Midi => true,\n            Origin::Native => {", "            Origin::Midi | Origin::Native => {",
     CLAP + ["the_midi_dialect_plays"]),
    ("clap-note-end-missing", "CLAP: NOTE_END is never sent (AT-09)",
     "crates/clap/src/lib.rs", "out.try_push(NoteEndEvent::new(end.offset, pckn)).is_ok()", "{\n                    let _ = (&out, pckn);\n                    true\n                }",
     CLAP + ["note_ends_follow_steals"]),
    ("clap-never-sleeps", "CLAP: the plugin never sleeps (AT-09)",
     "crates/clap/src/lib.rs", "        if status.idle && self.nothing_pending() {", "        if false && status.idle && self.nothing_pending() {",
     CLAP + ["the_plugin_sleeps_when_idle"]),
    ("clap-sleeps-early", "CLAP: the plugin sleeps while a note still sounds (AT-09)",
     "crates/clap/src/lib.rs", "        if status.idle && self.nothing_pending() {", "        if self.nothing_pending() {",
     CLAP + ["the_plugin_sleeps_when_idle"]),
    ("clap-panic-ignored", "CLAP: the editor's panic request is dropped (AT-09)",
     "crates/clap/src/lib.rs", "        if core.panic.load(Ordering::Relaxed) && core.panic.swap(false, Ordering::AcqRel) {\n            self.engine.panic();", "        if core.panic.load(Ordering::Relaxed) && core.panic.swap(false, Ordering::AcqRel) {",
     CLAP_EDITOR + ["the_panic_button_silences"]),
    ("clap-restore-dropped", "CLAP: a state loaded while playing never reaches the engine (AT-09)",
     "crates/clap/src/lib.rs", "        engine.restore(&values);", "        let _ = &values;",
     CLAP + ["a_state_loaded_while_playing"]),
    ("clap-budget", "CLAP: an input list over the event budget is traversed (AT-09)",
     "crates/clap/src/lib.rs", "    buffer.clear();\n    if input.len() as usize > MAX_EVENTS {", "    buffer.clear();\n    if false && input.len() as usize > MAX_EVENTS {",
     CLAP + ["a_call_the_engine_rejects"]),
    ("clap-stepped-flag", "CLAP: discrete parameters are not flagged as stepped (AT-09)",
     "crates/clap/src/lib.rs", "            flags |= ParamInfoFlags::IS_STEPPED;", "            flags |= ParamInfoFlags::empty();",
     CLAP + ["ports_latency_and_parameters"]),
    ("clap-tail-held", "CLAP: a held note reports a zero tail (AT-09)",
     "crates/clap/src/lib.rs", "        Tail::Infinite => TAIL_INFINITE,", "        Tail::Infinite => 0,",
     CLAP + ["reset_silences_everything_and_the_tail"]),
    ("clap-telemetry", "CLAP: the audio thread never publishes telemetry (AT-09, AT-08)",
     "crates/clap/src/lib.rs", "        core.telemetry.publish(&self.engine);\n", "",
     CLAP_EDITOR + ["the_scope_and_trajectory_the_editor_reads"]),
    # ---- AT-10: the VST3 adapter ---------------------------------------------------------------
    ("vst3-note-offset", "VST3: note events are applied at the start of the block (AT-10)",
     "crates/vst3/src/lib.rs", "let at = offset_of(event.sampleOffset);", "let at = offset_of(0 * event.sampleOffset);",
     VST3 + ["notes_automation_and_mapped_controllers"]),
    ("vst3-point-offset", "VST3: parameter points are applied at the start of the block (AT-10)",
     "crates/vst3/src/lib.rs", "let at = offset_of(offset);", "let at = offset_of(0 * offset);",
     VST3 + ["notes_automation_and_mapped_controllers"]),
    ("vst3-notes-first", "VST3: notes are applied before parameters at the same offset (AT-10)",
     "crates/vst3/src/lib.rs", "push_ranked_checked(events, at, RANK_NOTE, note);", "push_ranked_checked(events, at, 0 * RANK_NOTE, note);",
     VST3 + ["the_tie_order_between_queues"]),
    ("vst3-controllers-first", "VST3: controllers are applied before parameters at the same offset (AT-10)",
     "crates/vst3/src/lib.rs", "push_ranked_checked(events, at, raw_id, midi_event(channel, kind, value));", "push_ranked_checked(events, at, 0 * raw_id, midi_event(channel, kind, value));",
     VST3 + ["the_tie_order_between_queues"]),
    ("vst3-unsorted", "VST3: the queues and the event list are not merged by offset (AT-10)",
     "crates/vst3/src/lib.rs", "        events.sort();\n", "",
     VST3 + ["the_tie_order_between_queues"]),
    ("vst3-latency", "VST3: the plugin reports no latency (AT-10)",
     "crates/vst3/src/lib.rs", "        at_core::LATENCY_FRAMES\n", "        0 * at_core::LATENCY_FRAMES\n",
     VST3 + ["lifecycle_tail_latency"]),
    ("vst3-rejected-published", "VST3: automation of a rejected call reaches the store the host reads back (AT-10)",
     "crates/vst3/src/lib.rs", "        if !status.rejected {\n            // What the host reads back", "        if !status.rejected || true {\n            // What the host reads back",
     VST3 + ["malformed_events_are_dropped_and_over_budget"]),
    ("vst3-no-release", "VST3: restarting processing leaves keys and pedals held (AT-10)",
     "crates/vst3/src/lib.rs", "        if self.release_pending.swap(false, Ordering::AcqRel) {\n            engine.release_all();", "        if self.release_pending.swap(false, Ordering::AcqRel) {",
     VST3),
    ("vst3-skipped-uncounted", "VST3: a call that finds the engine taken is not counted (AT-10)",
     "crates/vst3/src/lib.rs", "            self.link.skipped_blocks.fetch_add(1, Ordering::Relaxed);\n", "",
     ["-p", "attractor-vst3", "--lib", "a_call_that_finds_the_engine_taken"]),
    ("vst3-restore-cuts", "VST3: a state set while playing cuts the notes (AT-10)",
     "crates/vst3/src/lib.rs", "            engine.restore(&values);\n", "            engine.restore(&values);\n            engine.panic();\n",
     VST3 + ["a_state_set_while_playing"]),
    ("vst3-queue-cap", "VST3: more parameter queues than exist are traversed without rejecting the call (AT-10)",
     "crates/vst3/src/lib.rs", "            if declared > MAX_QUEUES {\n                events.mark_overflowed();", "            if declared > MAX_QUEUES {",
     VST3 + ["malformed_events_are_dropped_and_over_budget"]),
    ("vst3-silence-flags", "VST3: every block is flagged as silent (AT-10)",
     "crates/vst3/src/lib.rs", "silenceFlags = if status.silent { 0b11 } else { 0 }", "silenceFlags = if status.silent || true { 0b11 } else { 0 }",
     VST3),
    ("vst3-sample-size", "VST3: 64-bit processing is advertised (AT-10)",
     "crates/vst3/src/lib.rs", "        if symbolicSampleSize as SymbolicSampleSizes == SymbolicSampleSizes_::kSample32 {", "        if symbolicSampleSize as SymbolicSampleSizes == SymbolicSampleSizes_::kSample32 || true {",
     VST3),
    ("vst3-tail-held", "VST3: a held note reports a finite tail (AT-10)",
     "crates/vst3/src/lib.rs", "        if self.held.load(Ordering::Acquire) {", "        if false && self.held.load(Ordering::Acquire) {",
     VST3 + ["lifecycle_tail_latency"]),
    ("vst3-panic-ignored", "VST3: the editor's panic request is dropped (AT-10)",
     "crates/vst3/src/lib.rs", "        if self.link.panic.swap(false, Ordering::AcqRel) {\n            engine.panic();", "        if self.link.panic.swap(false, Ordering::AcqRel) {",
     VST3 + ["telemetry_meter_and_panic"]),
    # ---- the user-level install ------------------------------------------------------------------
    ("install-no-rollback", "a forced install that fails half way leaves one plugin replaced (AT-13)",
     "xtask/src/package.rs", "if let Err(e) = put_back(to, i < done) {", "if let Err(e) = put_back(to, i > done) {",
     XTASK + ["a_forced_install_that_fails_half_way"]),
    ("install-remove-first", "a forced install removes the installed plugins before the new ones are written (AT-13)",
     "xtask/src/package.rs", 'remove_existing(&copy).and_then(|()| copy_tree(from, &copy))', 'remove_existing(to).and_then(|()| copy_tree(from, &copy))',
     XTASK + ["a_forced_install_that_cannot_write"]),
    # ---- AT-13: the release guards and this check itself -----------------------------------------
    ("mutation-repair-overwrites", "repairing an interrupted mutation run overwrites newer work (AGENTS: preserve user work)",
     "scripts/mutation_check.py", "        if current == mutated:\n            path.write_text(original, encoding=\"utf-8\")", "        if current is not None:\n            path.write_text(original, encoding=\"utf-8\")",
     [PY, "MutationRepair"]),
    ("release-stale-ci", "a green CI run for another commit lets a release through (AT-13)",
     "scripts/release/check_ci.py", 'for_commit = [r for r in runs if isinstance(r, dict) and r.get("headSha") == sha]', "for_commit = [r for r in runs if isinstance(r, dict)]",
     [PY, "CheckCi"]),
    ("release-unfinished-ci", "an unfinished CI run counts as green (AT-13)",
     "scripts/release/check_ci.py", 'if status != "completed":', 'if status != "completed" and status is None:',
     [PY, "CheckCi"]),
    ("release-tag-conflict", "an existing target tag does not stop a release (AT-13)",
     "scripts/release/resolve_version.sh", '    fail "tag ${tag} already exists"', '    echo "tag ${tag} already exists" >&2',
     [PY, "ResolveVersion"]),
    ("release-bad-stamp", "a version stamp that did not land goes unnoticed (AT-13)",
     "scripts/release/stamp_version.sh", 'if [ "$stamped" != "$version" ]; then', 'if [ "$stamped" != "$version" ] && false; then',
     [PY, "StampVersion"]),
    ("release-lock-checksum", "a changed checksum in the lockfile goes unnoticed (AT-13)",
     "scripts/release/verify_lock.py", '        if a.get("checksum") != b.get("checksum"):', '        if a.get("checksum") != b.get("checksum") and False:',
     [PY, "VerifyLock"]),
    ("release-dry-run", "a dry run reaches the publishing job (AT-13)",
     ".github/workflows/release.yml", "    if: needs.version.outputs.dry_run != 'true'\n", "",
     [PY, "Workflows"]),
    ("ci-about-without-cli", "CI installs cargo-about without the feature that builds its command (AT-13)",
     ".github/workflows/ci.yml", "          cargo install --locked --features cli cargo-about@0.9.2", "          cargo install --locked cargo-about@0.9.2",
     [PY, "Workflows"]),
]


def shown_command(args):
    return ("python3 scripts/test_release_scripts.py " + " ".join(args[1:])) if args[0] == PY else ("cargo test --locked " + " ".join(args))


def run_test(args):
    """Returns (exit code, a test really ran and failed, the mutant built, names of failed tests)."""
    if args[0] == PY:
        cmd = [sys.executable, "scripts/test_release_scripts.py"] + args[1:]
        p = subprocess.run(cmd, cwd=ROOT, capture_output=True, encoding="utf-8", errors="replace")
        out = p.stdout + p.stderr
        failed = re.findall(r"^(?:FAIL|ERROR): (\w+)", out, re.M)
        ran = bool(re.search(r"^Ran \d+ tests?", out, re.M))
        built = "SyntaxError" not in out and "ImportError" not in out and ran
        return p.returncode, ran and bool(failed), built, failed
    cmd = ["cargo", "test", "--locked"] + args
    p = subprocess.run(cmd, cwd=ROOT, capture_output=True, encoding="utf-8", errors="replace")
    out = p.stdout + p.stderr
    built = "error[E" not in out and "could not compile" not in out and "error: " not in out.split("Running")[0]
    failed = re.findall(r"^test (\S+) \.\.\. FAILED", out, re.M)
    ran = "test result: FAILED" in out and bool(failed)
    return p.returncode, ran, built, failed


def save_backup(rel, original, mutated):
    """Records, before a file is mutated, its original and its mutated text.

    Written to a temporary name and renamed, so a backup is either complete or absent."""
    saved = BACKUP / (str(rel) + ".json")
    saved.parent.mkdir(parents=True, exist_ok=True)
    partial = saved.with_name(saved.name + ".partial")
    partial.write_text(json.dumps({"file": str(rel), "original": original, "mutated": mutated}), encoding="utf-8")
    os.replace(partial, saved)
    return saved


def repair_interrupted_run():
    """Puts back a file that a killed run left mutated. Returns False if it refused to.

    Only a file that still holds exactly the mutated text is restored. A file that was changed
    since (someone repaired or edited it) is left alone and so is its backup: overwriting it with
    the old original would destroy newer work. The user decides; the run stops."""
    if not BACKUP.is_dir():
        return True
    ok = True
    for partial in BACKUP.rglob("*.partial"):
        partial.unlink()  # a backup that was never completed: its mutation was never applied
    for saved in sorted(BACKUP.rglob("*.json")):
        try:
            record = json.loads(saved.read_text(encoding="utf-8"))
            rel, original, mutated = record["file"], record["original"], record["mutated"]
        except (ValueError, KeyError, TypeError):
            print(f"{saved}: unreadable backup of an interrupted run; nothing was restored from it", flush=True)
            ok = False
            continue
        path = ROOT / rel
        current = path.read_text(encoding="utf-8") if path.exists() else None
        if current == mutated:
            path.write_text(original, encoding="utf-8")
            print(f"restored {rel} from an interrupted run", flush=True)
        elif current != original:
            print(f"{rel} was changed after an interrupted run left it mutated; it was NOT restored."
                  f" Compare it with the original in {saved}, then delete that file.", flush=True)
            ok = False
            continue
        saved.unlink()
    return ok


def baseline(args, cache):
    """Runs a guarding test on the unmutated tree, once per command. Returns '' if it passes."""
    key = tuple(args)
    if key not in cache:
        if args[0] == PY:
            p = subprocess.run([sys.executable, "scripts/test_release_scripts.py"] + args[1:], cwd=ROOT, capture_output=True, encoding="utf-8", errors="replace")
            out = p.stdout + p.stderr
            ran = re.search(r"^Ran (\d+) tests?", out, re.M)
            passed = p.returncode == 0 and ran is not None and int(ran.group(1)) > 0
        else:
            p = subprocess.run(["cargo", "test", "--locked"] + args, cwd=ROOT, capture_output=True, encoding="utf-8", errors="replace")
            out = p.stdout + p.stderr
            counts = [int(n) for n in re.findall(r"test result: ok\. (\d+) passed", out)]
            passed = p.returncode == 0 and sum(counts) > 0
        cache[key] = "" if passed else "the guarding test does not pass (or runs nothing) without the mutation"
    return cache[key]


def check_patterns():
    """Every pattern occurs exactly once in its file, every name is unique, every mutation changes something."""
    ok = True
    names = [m[0] for m in MUTATIONS]
    for name in sorted({n for n in names if names.count(n) > 1}):
        print(f"{name}: the name is used {names.count(name)} times")
        ok = False
    for name, _what, rel, old, new, _args in MUTATIONS:
        path = ROOT / rel
        count = path.read_text(encoding="utf-8").count(old) if path.exists() else -1
        if count != 1:
            print(f"{name}: pattern found {count} times in {rel}" if count >= 0 else f"{name}: {rel} does not exist")
            ok = False
        if old == new:
            print(f"{name}: the mutation changes nothing")
            ok = False
    print(f"{len(MUTATIONS)} mutations, {'all patterns found exactly once' if ok else 'PROBLEMS above'}")
    return ok


def head_commit():
    """The commit of the tree, and whether tracked files differ from it."""
    head = subprocess.run(["git", "rev-parse", "HEAD"], cwd=ROOT, capture_output=True, encoding="utf-8", errors="replace").stdout.strip()
    dirty = subprocess.run(["git", "status", "--porcelain", "--untracked-files=no"], cwd=ROOT, capture_output=True, encoding="utf-8", errors="replace").stdout.strip()
    return head or "unknown", bool(dirty)


def report(rows, restored, commit, dirty, how):
    """The report: one row per mutation, in the order of the list."""
    lines = [
        "# Mutation checks",
        "",
        f"Produced by {how} at commit `{commit}`{' with uncommitted changes in tracked files' if dirty else ''}.",
        "Each row breaks one place in production code (the engine, an adapter, the editor, a release script or a",
        "workflow), runs the guarding test, and restores the file. KILLED means that test failed, as it must; the last",
        "column names the test that failed. Every guarding test passed on the unmutated tree first. A mutant that does",
        "not build is INVALID, never KILLED. SURVIVED means the guarding test still passed: a gap, analysed below.",
        "",
        "| # | Mutation | File | Behaviour removed | Test | Result | Failing test |",
        "|---:|---|---|---|---|---|---|",
    ]
    for i, (name, what, rel, shown, verdict, failed) in enumerate(rows, 1):
        lines.append(f"| {i} | `{name}` | `{rel}` | {what} | `{shown}` | {verdict} | {failed} |")
    killed = sum(1 for r in rows if r[4] == "KILLED")
    survived = sum(1 for r in rows if r[4].startswith("SURVIVED"))
    other = len(rows) - killed - survived
    lines += ["", f"{killed} of {len(rows)} mutations killed, {survived} survived, {other} invalid or not applied. Working tree {restored}."]
    return "\n".join(lines) + "\n", killed


def merge(files, out_path):
    """One report from the row files of several shards."""
    by_name = {}
    restored, commits, seconds = [], set(), 0.0
    for f in files:
        data = json.loads(Path(f).read_text(encoding="utf-8"))
        commits.add((data["commit"], data["dirty"]))
        restored.append(data["restored"])
        seconds = max(seconds, data.get("seconds", 0.0))
        for row in data["rows"]:
            by_name[row[0]] = tuple(row)
    rows, missing = [], []
    for m in MUTATIONS:
        if m[0] in by_name:
            rows.append(by_name[m[0]])
        else:
            missing.append(m[0])
            rows.append((m[0], m[1], m[2], shown_command(m[5]), "NOT RUN", ""))
    if len(commits) != 1:
        print(f"the shards ran on different trees: {sorted(commits)}", file=sys.stderr)
        sys.exit(2)
    commit, dirty = next(iter(commits))
    all_restored = all(r.startswith("restored: `git diff` is empty") for r in restored)
    summary = "restored: `git diff` is empty for every mutated file" if all_restored else "; ".join(sorted(set(restored)))
    how = f"`python3 scripts/mutation_check.py --shard K/{len(files)} --rows …` in {len(files)} clones, merged with `--merge`,"
    text, killed = report(rows, f"of every clone {summary}", commit, dirty, how)
    if out_path:
        out_path.parent.mkdir(parents=True, exist_ok=True)
        out_path.write_text(text, encoding="utf-8")
    print(f"{killed}/{len(rows)} killed; {len(missing)} not run; slowest shard {seconds:.0f} s")
    ok = killed == len(rows) and all_restored
    sys.exit(0 if ok else 1)


def main():
    only = None
    out_path = None
    rows_path = None
    shard = None
    argv = sys.argv[1:]
    if "--check" in argv:
        sys.exit(0 if check_patterns() else 1)
    if "--out" in argv:
        out_path = ROOT / argv[argv.index("--out") + 1]
    if "--merge" in argv:
        files = [a for a in argv[argv.index("--merge") + 1:] if not a.startswith("--") and (out_path is None or ROOT / a != out_path)]
        files = [f for f in files if Path(f).suffix == ".json"]
        if not files:
            print("--merge needs the row files (.json) of the shards", file=sys.stderr)
            sys.exit(2)
        merge(files, out_path)
    if "--only" in argv:
        only = argv[argv.index("--only") + 1]
        if only not in {m[0] for m in MUTATIONS}:
            print(f"--only {only}: no mutation has that name", file=sys.stderr)
            sys.exit(2)
    if "--shard" in argv:
        k, n = (int(x) for x in argv[argv.index("--shard") + 1].split("/"))
        if not 0 <= k < n:
            print("--shard K/N needs 0 <= K < N", file=sys.stderr)
            sys.exit(2)
        shard = (k, n)
    if "--rows" in argv:
        rows_path = Path(argv[argv.index("--rows") + 1])
    if out_path and (only or shard):
        print("--out records a complete run: it cannot be combined with --only or --shard (merge the shards' --rows files)", file=sys.stderr)
        sys.exit(2)

    def interrupted(signum, _frame):
        raise KeyboardInterrupt(f"signal {signum}")

    for name in ("SIGTERM", "SIGHUP"):
        if hasattr(signal, name):
            signal.signal(getattr(signal, name), interrupted)
    if not repair_interrupted_run():
        sys.exit(2)
    started = time.time()
    rows = []
    ok = True
    touched = set()
    baselines = {}

    def modified():
        """Tracked files that differ from HEAD."""
        out = subprocess.run(["git", "diff", "--name-only"], cwd=ROOT, capture_output=True, encoding="utf-8", errors="replace").stdout
        return set(out.split())

    modified_before = modified()
    for index, (name, what, rel, old, new, args) in enumerate(MUTATIONS):
        if only and name != only:
            continue
        if shard and index % shard[1] != shard[0]:
            continue
        path = ROOT / rel
        original = path.read_text(encoding="utf-8")
        count = original.count(old)
        shown = shown_command(args)
        if count != 1:
            rows.append((name, what, rel, shown, f"NOT APPLIED (pattern found {count} times)", ""))
            ok = False
            print(f"{name}: pattern found {count} times", flush=True)
            continue
        broken = baseline(args, baselines)
        if broken:
            rows.append((name, what, rel, shown, f"INVALID ({broken})", ""))
            ok = False
            print(f"{name}: {broken}", flush=True)
            continue
        touched.add(rel)
        t0 = time.time()
        mutated = original.replace(old, new)
        saved = save_backup(rel, original, mutated)
        try:
            path.write_text(mutated, encoding="utf-8")
            code, ran, built, failed = run_test(args)
        finally:
            path.write_text(original, encoding="utf-8")
            saved.unlink()
        if path.read_text(encoding="utf-8") != original:
            print(f"{name}: {rel} was not restored", flush=True)
            sys.exit(2)
        if not built:
            verdict = "INVALID (mutant does not build)"
            ok = False
        elif code != 0 and ran:
            verdict = "KILLED"
        elif code != 0:
            verdict = "INVALID (the run failed without a failing test)"
            ok = False
        else:
            verdict = "SURVIVED (test still passes)"
            ok = False
        rows.append((name, what, rel, shown, verdict, ", ".join(sorted(set(failed)))[:160]))
        print(f"{name}: {verdict} [{time.time() - t0:.0f} s] {', '.join(failed[:2])}", flush=True)
    # Everything is back as it was: each file was compared with its original right after the
    # run, and the set of files that differ from HEAD is the same as before the first mutation
    # (empty, when the check is run on a clean tree).
    modified_after = modified()
    # Judged on the files this check mutated. Other files that changed meanwhile were edited by
    # someone else; they are named, but they say nothing about the restore.
    left_changed = (modified_after ^ modified_before) & touched
    others = sorted((modified_after ^ modified_before) - touched)
    if left_changed:
        restored = f"NOT RESTORED: {sorted(left_changed)} differ(s) from HEAD now and did not before"
        ok = False
    elif modified_after & touched:
        restored = "restored to its state before the check (which had uncommitted changes in mutated files: re-run on a clean tree for the record)"
    else:
        restored = "restored: `git diff` is empty for every mutated file"
    if others:
        restored += f" (files the check did not mutate changed during the run: {others}; re-run for the record)"
    commit, dirty = head_commit()
    if rows_path:
        rows_path.parent.mkdir(parents=True, exist_ok=True)
        rows_path.write_text(json.dumps({"commit": commit, "dirty": dirty, "restored": restored, "seconds": time.time() - started, "rows": rows}, indent=1), encoding="utf-8")
    text, killed = report(rows, restored, commit, dirty, "`python3 scripts/mutation_check.py --out docs/verification/mutation.md`")
    if out_path:
        out_path.parent.mkdir(parents=True, exist_ok=True)
        out_path.write_text(text, encoding="utf-8")
    print(f"{killed}/{len(rows)} killed; {restored}")
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
