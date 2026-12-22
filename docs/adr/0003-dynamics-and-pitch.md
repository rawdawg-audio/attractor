# ADR 0003 — Dynamics and pitch

Status: accepted (the formulas are the contract's); one amendment proposed to the owner, not implemented · 2026-12-22
Contract: TDD §3, §4.1–§4.3, §5. Code: `crates/core/src/{dynamics/,integrator,seed,projection,oscillator,trig,voice}.rs`.
Reference model: `crates/core/tests/common/mod.rs` (independent derivative code and a fine-step integrator).

Everything below is what the code computes. Where the TDD gives a formula, the code is that formula; where the TDD
leaves an order of operations open, the choice is stated here.

## The systems

The state is `s = (x, y, z)`, dimensionless, in `f64`, evolving in model time `τ`. One coefficient `c` per model is
moved by the Dynamics control `u ∈ [0, 1]` (clamped):

| Model | `s' = F(s, c)` | Fixed | Coefficient | Canonical |
|---|---|---|---|---|
| Lorenz | `x' = σ(y − x)`, `y' = x(ρ − z) − y`, `z' = xy − βz` | `σ = 10`, `β = 8/3` | `ρ = 20 + 20u` | `ρ = 28` at `u = 0.4` |
| Rössler | `x' = −y − z`, `y' = x + ay`, `z' = b + z(x − c)` | `a = b = 0.2` | `c = 2.5 + 3.5u` | `c = 5.7` at `u = 3.2/3.5` |
| Thomas | `x' = sin(y) − bx`, `y' = sin(z) − by`, `z' = sin(x) − bz` | — | `b = 0.30 − 0.12u` | `b = 0.208186` at `u = (0.30 − 0.208186)/0.12` |

Each is one `Field` implementation (`lorenz.rs`, `rossler.rs`, `thomas.rs`). There is no wrap of the state, no
clipping inside a field and no forcing term. `sin` is `at_core::trig::sin`, a pure-arithmetic evaluation of the sine
that agrees with `f64::sin` to the last place over the solver's envelope (ADR 0004). `u` is smoothed with a 30 ms
one-pole and the coefficient `model.coefficient(u)` is held constant within a tick; a held voice uses the
coefficient of the model it latched at note-on. The ranges are exploration ranges: bifurcations are not monotone in
`u`, and some settings are periodic or converge to a fixed point. The control is called Dynamics, and the editor
shows the coefficient itself.

## Integration

Classical RK4 (`integrator::rk4_step`), monomorphized per model:

```
k1 = F(s)            k2 = F(s + h·k1/2)
k3 = F(s + h·k2/2)   k4 = F(s + h·k3)
s_next = s + h·(k1 + 2·k2 + 2·k3 + k4)/6
```

The voices run at the internal rate `f_i = 2·f_s`. For a voice on key frequency `f = 440·2^((key − 69 + bend)/12)`
with Rate `r` (0.125…4, smoothed, 20 ms):

| | Lorenz | Rössler | Thomas |
|---|---|---|---|
| time scale `P` (model time per cycle of `f` at Rate 1, Orbit) | 0.8 | 6.0 | 10.0 |
| largest step `h_max` | 0.01 | 0.025 | 0.04 |
| largest advance per tick `4·h_max` | 0.04 | 0.1 | 0.16 |
| Orbit speed cap, `f·r` at 48 kHz (`4·h_max·f_i / P`) | 4800 Hz | 1600 Hz | 1536 Hz |

* requested advance per tick `Δτ = P·f·r / f_i` in Orbit, `P·f·r / (16·f_i)` in Tuned;
* **step plan** (`StepPlan::new`): if `Δτ` is not greater than zero, nothing is integrated. Otherwise
  `advance = min(Δτ, 4·h_max)`, `capped = Δτ > 4·h_max`, and `steps` is the smallest `n ∈ 1..=4` with
  `n·h_max ≥ advance`, written as `1 + (advance > h_max) + (advance > 2·h_max) + (advance > 3·h_max)` so the audio
  path needs no rounding call. This is `ceil(Δτ/h_max)` clamped to `1..=4`. Each step has length `advance/steps`.
  Exactly that advance is used for the tick, whatever the host's block size;
* `capped` and the advance are kept per voice and published (rate-limit flag, effective speed in model time per
  second). `P` is a reference traversal scale, not a measured period: Orbit makes no pitch claim.

**Fault envelope.** A step is admitted only if the starting state, the three intermediate stage states and the
completed state are all within `|coordinate| ≤ 1000`, and all four derivatives are finite (the comparisons are
written so that NaN fails). Otherwise the step is a `Fault` and nothing is clamped. The starting state is checked
too, so the rule "a state outside the envelope faults" has no exception for systems whose stages happen to move
back inside. What a fault does to the voice is ADR 0002.

## Warm states and seeds

`WarmTables::generate` runs at preparation (`Engine::new`), never on the audio thread. For each model, with the
production RK4, `h = 0.005` and the canonical coefficient, starting from Lorenz `(1, 1, 1)`, Rössler `(1, 0, 0)`,
Thomas `(1, 0, 0)`:

* **20 000 steps** of transient (100 model-time units), then the first state is kept;
* **400 steps** (2 units) before each further state, 64 states in all (`τ = 100, 102, … 226`).

Step counts are integers, so the tables are a fixed sequence of operations. A table is refused
(`PrepareError::Warm`) if the run faults or if its 64 states spread less than `1e-3` in every coordinate.

A note's start state is `table[model][index]` with

```
word  = seed | channel << 16 | key << 24 | (serial & 0xFFFF_FFFF) << 32
index = splitmix64(word) >> 58                       // the top six bits
splitmix64(z): z += 0x9E3779B97F4A7C15
               z = (z ^ (z >> 30)) * 0xBF58476D1CE4E5B9
               z = (z ^ (z >> 27)) * 0x94D049BB133111EB
               return z ^ (z >> 31)                  // wrapping 64-bit arithmetic
```

`seed` is the patch Seed (0…65535) read at note-on, `serial` the engine's count of admitted note-ons, reset only by
a full engine reset. Two notes may land on the same table point; uniqueness is not promised. Repeating a key generally
gives a different start (one of 64), and the same event sequence gives the same starts. Warm states lie on the *canonical*
attractor: after Dynamics has been moved there is a transient, which is intended.

## Readout

`g(t) = t / (1 + |t|)` bounds each coordinate for the output only:

| Model | `C[0]` | `C[1]` | `C[2]` |
|---|---|---|---|
| Lorenz | `g(x/20)` | `g(y/25)` | `g((z − 25)/20)` |
| Rössler | `g(x/10)` | `g(y/10)` | `g((z − 4)/20)` |
| Thomas | `g(x/4)` | `g(y/4)` | `g(z/4)` |

Projection `p ∈ [0, 1]` (smoothed, 15 ms, in the linear parameter domain): `q = 3p`, `i = floor(q) mod 3`,
`t = fract(q)`, `Q(p) = (1 − t)·C[i] + t·C[(i + 1) mod 3]`; `Q(1) = Q(0)`. With Width `w` (smoothed, 20 ms):

```
Q0 = Q(p)   Q1 = Q(fract(p + 1/3))   Q2 = Q(fract(p + 2/3))
left = (1 − w)·Q0 + w·Q1             right = (1 − w)·Q0 + w·Q2
```

At `w = 0` both channels are the same expression on the same numbers and are bit-equal. There is no peak
normalization anywhere.

## One tick of a voice

In this order (`Voice::render`):

1. `hz = key_hz · bend_ratio[channel]`; the step plan for `Δτ`; **advance the system first**, then read it. The
   first tick of a note therefore outputs the state one tick after its warm state. If the advance faults, the voice
   contributes nothing on this tick and the residual carries the previous tick's contribution.
2. `(ql, qr)` from the readout above.
3. **Orbit:** the raw signal is `(ql, qr)`. No carrier, noise, sample or fallback tone exists in this path.
   **Tuned:** with carrier phase `φ ∈ [0, 1)` (zero at note-on), Influence `d` (smoothed, 20 ms) and, per channel,
   its projected coordinate `q`:

   ```
   carrier = sin(2πφ)
   mutated = 0.75·sin(2πφ + 1.5·q) + 0.25·q·sin(4πφ)
   s = (1 − d)·carrier + d·mutated
   ```

   with the frequency masks placed exactly so (`oscillator::Carrier`):

   ```
   m1 = mask(hz / f_s)        m2 = mask(2·hz / f_s)
   mask(ρ) = 1 for ρ ≤ 0.40;  0 for ρ ≥ 0.48;  0.5·(1 + cos(π·(ρ − 0.40)/0.08)) between
   s = (1 − d)·(m1·carrier) + d·(0.75·(m1·sin(2πφ + 1.5·q)) + 0.25·q·(m2·sin(4πφ)))
   ```

   The fundamental's mask is on both first-harmonic terms, the second harmonic's mask on the last term, both
   against the *host* rate. With both masks at 1 this is the unmasked formula bit for bit. At `d = 0` exactly, the
   result is `m1·carrier` whatever `q` is. The phase is **read before it is advanced**: the tick uses `φ`, then
   `φ ← φ + hz/f_i`, wrapped into `[0, 1)`. Nothing else ever writes `φ`: not bend, not automation, not a state
   load. The system keeps being integrated at every Influence, so raising Influence on a held note reveals a
   trajectory that has been running all along.
4. Per-channel DC blocker (ADR 0004), then the level `envelope · ((1 − v) + v·velocity) · 1/4`, where `v` is the
   smoothed Velocity sensitivity. A contribution that is not finite is a fault.

Pitch bend is ±2 semitones per channel, smoothed in semitones with a 5 ms one-pole; `bend_ratio = 2^(bend/12)`.

## Measured so far

Development measurements on the production engine (`cargo xtask survey`, 48 kHz, held part of a note, 8192-point
Blackman–Harris windows, bins of 5.9 Hz). They are measurements, not listening results; the acceptance tests and
the listening manifest will replace them as evidence.

* **Tuned keeps most of its power at the carrier.** With the formula above at Influence 1, on A3, for all three
  models, Rates 0.5, 1, 2 and 4 and Projections X, Y and Z (36 combinations), 88 % to 99 % of the signal power
  stayed within ±1.5 % (plus two bins) of the carrier frequency, and the level moved by at most 0.03 dB over the
  held note. The least concentrated cases were Rössler at Rate 2 and 4 along X (about 88 %) and Lorenz at Rate 4
  along Z (about 90 %); at Rate 0.5 every combination was at 98 % or more. The phase term `1.5·q` with `|q|`
  around 0.5 is a modulation index of roughly 0.75 rad, and at the 1/16 Tuned flow scale that modulation is slow
  unless Rate is high; the second harmonic's weight `0.25·q` is at most about −18 dB below the carrier.
* **Orbit is quieter than Tuned at the same Output.** The draft Orbit presets measured about −35 dBFS RMS for a
  single held note at Output −5 to −6 dB, the draft Tuned presets about −25 to −28 dBFS: roughly 10 dB apart. That
  follows from the fixed gains (readout of about ±0.5, voice gain 1/4) and is to be balanced per preset with
  Output, within the protection limits.
* **Orbit pitch depends on the model and the coordinate.** In the same survey the Rössler Orbit preset had its
  strongest line near the key's frequency on A3; the Lorenz preset read along X had its strongest line far below
  it (the lobe switching), and the Thomas preset well below it. Consistent with "nominal rate, no pitch claim".

## Tuned depth: decided, no amendment (2026-12-22)

**Decision (owner): the phase index stays at 1.5, as the TDD specifies.** The owner compared the same phrase and
chord rendered at phase index 1.5, 3 and 6 for four Tuned presets (Tidal Lead, Alien Reed, Magnetic Growl, Spiral
Bass; twelve files in `artifacts/tuned-compare/`, made by a tool outside the plugin whose index-1.5 output was
checked against the production engine to within 3e-8) and answered "Keep 1.5". Nothing in the engine changed. The
analysis that led to the question is kept below as the record.

## The question as it was put (kept for the record)

The contract's Tuned formula is implemented exactly. The measurement above suggests that, as specified, the timbral
change Influence can produce is subtle: a phase index of 1.5 and a second-harmonic weight of 0.25, driven by a flow
that runs at 1/16 of the Orbit speed, leave about nine tenths of the power on the carrier even at full Influence.
Whether that is "useful evolving timbre" or "too close to a sine" is a listening judgement, and it is the owner's
(AT-15). Options to weigh **after** the owner has heard the dry renders, each a change to a TDD constant and
therefore not something the implementation may pick on its own:

1. a larger phase index than 1.5 (more sideband energy at the same flow speed; costs alias margin at high keys);
2. a Tuned flow scale faster than 1/16 (modulation moves into the audible range at Rate 1; trades stability of the
   pitch percept);
3. a larger weight than 0.25 on the second-harmonic term (brighter, still masked);
4. leave the formula as it is and rely on Rate, Projection and Width in the presets.

Until the owner decides, option 4 is what the code does, and the factory presets are tuned within it.

**What the options would do, measured.** Computed outside the engine (NumPy, the Rössler system at c = 5.7 by RK4,
the Tuned formula at Influence 1 along X on A3 at 96 kHz, four seconds, 0.25 Hz bins): the share of the signal's
power that stays on the carrier line (within 1.5 %), for other values of the three constants.

| Phase index | Share on the carrier | Reading |
|---:|---:|---|
| 1.5 (the contract) | 0.77 – 0.80 | most of the signal is the carrier |
| 3.0 | 0.36 – 0.38 | about a third stays; the sidebands dominate |
| 6.0 | 0.02 | the carrier line is nearly gone; pitch rests on the sideband pattern |

The share depends on the index and hardly at all on the other two constants: the Tuned flow scale (1/16, 1/4 or 1,
at Rate 1 or 4) only moves **where** the sidebands sit (slow wander against audible, rougher sidebands), and doubling
the second-harmonic weight from 0.25 to 0.5 lowers the share by about 0.02. (This table uses finer bins than the
engine survey above, which counted slow sidebands within ±15 Hz as carrier; hence 0.79 here against 0.88–0.99
there for the same formula.) So if the owner wants a deeper Tuned mode, the phase index is the constant to raise,
and an index of about 3 is where the modulation stops being a detail; whether a pitch is still heard there is a
listening question.
