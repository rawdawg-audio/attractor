# ADR 0004 — Anti-aliasing, output staging and the work budget

Status: accepted (design); CPU targets not yet measured · 2026-12-22
Contract: TDD §4.3, §4.4, §13. Code: `crates/core/src/{resample,oscillator,engine,voice}.rs`.

## Fixed 2× internal rate

The whole voice path (flow, readout, carrier, DC blocker, envelope, residual fades, control smoothing, output gain)
runs at `f_i = 2·f_s`. There are no quality modes, no adaptive oversampling and no latency options: 2× and the
latency below are part of the contract, not performance knobs. Smoothing coefficients are `1 − exp(−1/(τ·f_i))`
from the time constants of TDD §5, so no time constant depends on the host's block size.

## The decimator

`resample::design` builds, once at preparation, a 65-tap symmetric windowed-sinc half-band low-pass:

* ideal response `sinc` at a cutoff of 0.25 cycles per internal sample: centre tap 0.5, taps at an even distance
  from the centre exactly 0, the others `sin(πm/2)/(πm)`;
* Kaiser window, `β = 8` (`I0` by its power series);
* scaled so the taps sum to 1 (unity gain at DC).

`Decimator` keeps each channel's last 65 inputs in a doubled buffer (a window is one contiguous slice) and computes
a plain 65-term sum in a fixed order. **Host frame `n` is the filter's output at internal sample `2n`:** for each
frame the engine applies the frame's events, computes internal sample `2n`, pushes it, takes the output, then
computes and pushes internal sample `2n + 1`. Both internal samples of a frame are computed with that frame's events
already applied.

* **Latency:** the group delay is 32 internal samples = **16 host frames**, for every patch, mode and activation.
  Both adapters report 16 (`at_core::LATENCY_FRAMES`).
* **Drain:** after 65 consecutive exactly-zero internal samples the history is all zeros and the output is returned
  as exact `(0, 0)` without convolving. That is at most **33 host frames** after the last non-zero input
  (`resample::DRAIN_FRAMES`). Further zero pushes are skipped, so an idle engine does no filter work.
* **Measured response** (asserted by `resample::tests`, evaluated on 2001 points per band): passband ripple below
  0.01 dB through 0.20 cycles per internal sample (contract: ≤ 1 dB); stopband below −75 dB from 0.30 cycles per
  internal sample (contract: ≥ 60 dB); −6.02 dB ± 0.05 dB at the half-band point 0.25; an impulse comes out as the
  tap sequence itself with its peak at internal sample 32.

A finite filter with a transition band from 0.20 to 0.30 cycles per internal sample (`0.4·f_s` to `0.6·f_s`)
cannot remove every component that folds back: content between `0.5·f_s` and `0.6·f_s` is only partly attenuated
before it folds into `0.4·f_s … 0.5·f_s`, and aggressive chaotic modulation has no band limit of its own. The folded-band residual against an 8× offline reference is to be measured by
`at03_pitch_audio` and published in `docs/verification/acceptance.md`; **NOT YET MEASURED.** No claim of ideal
band-limiting is made.

## Tuned masks

The Tuned carrier's two components are tapered against the **host** rate with a raised cosine, exactly 1 through
0.40 and exactly 0 from 0.48 (`oscillator::mask`): the fundamental at `f/f_s` (applied to both first-harmonic terms)
and the second harmonic at `2f/f_s`. A removed component is never boosted back. The placement inside the formula is
ADR 0003. The phase-modulation sidebands themselves are not band-limited; that is part of the alias measurement
above.

## DC blocker

Per voice and per channel, in both modes: `y[n] = x[n] − x[n−1] + R·y[n−1]` with `R = exp(−2π·10 / f_i)` (a 10 Hz
corner at the internal rate).

* **Onset:** the first sample primes `x[−1]` with itself and `y[−1]` with 0, so a note that starts on a non-zero
  coordinate does not start with a step. The blocker is cleared when the voice ends.
* **Denormal guard:** a blocker fed a constant (a system resting on an equilibrium) decays geometrically and would
  spend seconds in the subnormal range. Its state is set to exactly 0 when its magnitude falls below `1e-30`
  (`oscillator::DC_FLOOR`), 600 dB below full scale: no admitted output sample changes. A unit test runs a constant
  input for four million samples and checks the state every sample. Together with zeroing parameter values below
  `1e-30` at admission and smoothers that land exactly on their targets, this is the whole denormal strategy; the
  plugin never changes the host's floating-point environment (no FTZ/DAZ).

## Gain staging and the ceiling

* Per voice: envelope × velocity factor `(1 − v) + v·velocity` × fixed gain **1/4**. The voice gain does not change
  with the number of voices. Eight full-level voices sum to at most 2 before the output gain.
* Output gain: `10^(dB/20)`, default −6 dB, smoothed in linear amplitude (20 ms), applied to the mix at the
  internal rate, before the decimator.
* After decimation, in `f32`: the **soft ceiling** `soft_ceiling(a)`, exactly linear for `|a| ≤ 0.85`, then
  `sign(a)·(0.85 + 0.14·(1 − exp(−(|a| − 0.85)/0.14)))`, bounded by 0.99. Odd, monotonic, continuous in value and
  slope, no latency. It is protection, not a colour: the meter publishes the pre-ceiling peak, the post-ceiling
  peaks and a count of frames above the knee, and factory patches are not to engage it on their demo notes.
* A non-finite output frame (never expected) is replaced by silence and counted (ADR 0002).

## Work bound

Per active voice and internal tick: at most 4 RK4 steps = **16 derivative evaluations** (48 sines for Thomas), one
readout (three divisions), in Tuned four sines, two DC blocker updates, one envelope step. With 8 voices and two
ticks per frame: at most **256 derivative evaluations per output frame**, plus up to 16 residual fades, eight control
smoothers, bend smoothing for moving channels, 130 filter multiply-adds, the ceiling, and the meter and telemetry
bookkeeping. Per event: one bounded ledger scan (at most 4096 entries, normally a handful). Per call: at most 4096
events, one admission pass over them.

**The sine.** The Thomas field (twelve sines per RK4 step, up to 48 per voice per tick) and the Tuned carrier use
one function, `at_core::trig::sin`, instead of the standard library's `f64::sin`. It is pure IEEE-754 double
arithmetic with no table, library call or branch: the argument is reduced to `r = x − k·π`, `k = round(x/π)`, with π
split into three parts so the product is subtracted exactly, then `sin x = (−1)^k · sin r` by the degree-21 Taylor
polynomial on `|r| ≤ π/2` (truncation error below 2e-18), evaluated as two interleaved chains.

* *Equivalence (TDD §13: "math equivalent within documented error").* A unit test in `trig.rs` scans `|x| ≤ 1000`
  (the solver's fault envelope) and a finer grid over `|x| ≤ 8` and asserts `|trig::sin − f64::sin| ≤ 2.3e-16`, one
  unit in the last place of 1.0; it is odd, bounded by 1, exact for tiny arguments, and NaN for non-finite input.
  The function computed is the contract's `sin`; no equation changed.
* *Why.* As recorded in the module's documentation from the lead's measurement of the Thomas RK4 step with eight
  voices stepped in turn: 38 ns per step with this form against 81 ns with the library sine, because the
  evaluations of independent voices overlap in the processor instead of waiting on a call. It also yields the same
  bits on every platform, which a platform's library sine does not promise. The measurement is to be reproduced in
  `docs/verification/bench.md` by `cargo xtask bench`; until that report exists this figure is a development
  measurement, not gate evidence.
* *What is still not allowed* (TDD §13): replacing the equations, dropping voices, lowering the oversampling,
  relaxing the step limits, or a cheaper sine without a measured error bound recorded here.

Whether the whole path meets the budget at the worst admitted setting (eight Thomas voices in Orbit at the rate cap:
four steps per tick) is what the benchmark has to show. The raised-cosine mask uses the library `cos`, on the rare
ticks where a component sits inside the 0.40–0.48 taper.

## CPU targets (TDD §13) and what was measured

The TDD's initial targets, on a disclosed representative x64 machine at normal power, **not** a shared CI runner:
at 48 kHz with 256-frame blocks (deadline 5.333 ms), eight voices, 2×, the worst admitted model and timing,
automation, stereo and telemetry on: **p99 ≤ 1.6 ms, p99.9 ≤ 2.7 ms, zero missed deadlines in a 10-minute steady
run**, measured through the real ABI as well as the core.

Measured on the development machine (shared, virtualized, never idle), `docs/verification/bench.md`: the target case
gave p99 0.956 ms, p99.9 1.287 ms and no missed deadline in 112 500 blocks in the recorded run, and failed all three
in an earlier run during which other programs raised the load average to 15. Through the packaged CLAP binary: p99
1.02 ms. So the budget is met here when the machine is not busy; a dedicated-hardware run is still owed, and until
it exists the performance part of AT-06 is open. No amendment to the targets is proposed.

**The lane-wise Thomas step.** Eight Thomas voices at the cap with the library sine measured 1.79 ms mean per
256-frame block, above the target. Two changes brought it to about 0.7 ms without changing any equation: the sine
above, and `dynamics::thomas::rk4_step_lanes`, which advances the Thomas voices of a tick together, one lane per
voice slot (2, 4 or 8 lanes by the highest slot in use), written so the compiler evaluates two lanes per
instruction. Each lane performs exactly the operations of the scalar `rk4_step` in the same order; a unit test
compares the two bit for bit over 2000 random states, including non-finite and out-of-envelope ones, and a lane
with `h = 0` keeps its state exactly. Lorenz and Rössler voices take their steps in turn through the scalar step.
