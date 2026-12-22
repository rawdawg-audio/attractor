# Acceptance evidence, gate by gate (AT-01 … AT-12)

What each automated gate measures, the numbers it printed on the development machine, and what it does not show.
The status of every gate is in [README.md](README.md); builds, packages, validators and hosts are in
[hosts-and-validators.md](hosts-and-validators.md); the benchmark in [bench.md](bench.md); mutation results in
[mutation.md](mutation.md); the listening set in [listening-manifest.md](listening-manifest.md).

Machine: 12th Gen Intel Core i7-12650H, WSL2 (Linux 5.15.167.4-microsoft-standard-WSL2) on Windows 11, Rust 1.99.0,
target `x86_64-unknown-linux-gnu`, test profile (`opt-level = 2`). Numbers were read from
`cargo test -p attractor-core --test <target> -- --nocapture` on 2026-12-22. They are measurements of this build on
this machine, not guarantees for other platforms: chaotic trajectories can differ between platforms after a short
horizon (TDD §3.2), which is why no test compares long renders across machines.

The **oracle** in `crates/core/tests/common/mod.rs` is an independent model written from the TDD's equations: its own
vector fields, a different fourth-order Runge–Kutta tableau (Kutta's 3/8 rule) with Richardson extrapolation as the
reference flow, its own filter design, and a literal single-note signal path. It calls nothing in the engine's
`dynamics`, `integrator`, `projection`, `oscillator`, `resample` or `envelope` modules. Fixture values come from
`scripts/at01_reference.py` (60-digit decimal arithmetic with its own sine).

## AT-01 Dynamics — `at01_dynamics` (12 tests)

| What | Result |
|---|---|
| Derivatives of all three fields at two points each | equal to hand-calculated and decimal values within 1e-15 |
| Dependence of each derivative on each variable and on the coefficient | exactly the pattern the equations name |
| One and ten RK4 steps at `h_max` from two states per model | equal to the decimal reference within 2e-15 / 2e-14; a capped tick is exactly four steps of `h_max` |
| Reference flow of the oracle against 40-digit decimal RK4 at t = 1 | within 5e-10 |
| **Numerical envelope**: normalized error `‖s − ref‖ / max(1, ‖ref‖)` after one model-time unit, maximum over all 64 warm states, five coefficients per model, three tick sizes (limit 1e-3) | Lorenz 3.3e-5 (ρ = 20) … 3.9e-5 (ρ = 28) … **5.7e-4 (ρ = 40)**; Rössler 4.5e-6 … 2.6e-5; Thomas 1.0e-8 … 2.1e-8 |
| Step halving (errors at h = T/16 … T/256, T = 0.5) | RK4: 5.1e-5, 2.4e-6, 1.3e-7, 7.0e-9, 4.1e-10 for Lorenz (ratio ≈ 16–21); Euler: ratio ≈ 2. The test tells a fourth-order method from a first-order one |
| Warm tables: each entry against two units of reference flow from the previous one | Lorenz 2.8e-6, Rössler 1.4e-8, Thomas 5.6e-12; first entries of Rössler and Thomas against 100 units of reference flow from the fixed starts: 6.1e-8, 1.3e-10 (Lorenz cannot be compared pointwise over 100 units) |
| Geometry of long canonical runs | Lorenz: both lobes, more than 100 switches in 400 units, mean z ≈ 23.55; Rössler: spiral with z near the plane more than 75 % of the time; Thomas: bounded by 1/b, the three coordinates share their statistics |
| Thomas cyclic symmetry | exact (bit for bit) through field and integrator; Lorenz mirror symmetry exact |
| Fixed points | zero derivative at the analytic points of all three systems; a trajectory at Lorenz ρ = 20 settles on C± with no fault |
| Sensitive dependence (finite-time evidence, not a proof) | two starts 1e-9 apart are 6.5 (Lorenz, 40 units), 3.1 (Rössler, 600), 4.2 (Thomas, 1500) apart; at Rössler c = 2.5 (a limit cycle) they stay within 1e-6 |
| Admitted range grid: 21 coefficients × 64 warm states × 300 units at the coarsest step | no fault; largest coordinate 68.8 (Lorenz), 47.4 (Rössler), 4.2 (Thomas); fault envelope 1000 |

**Conclusion.** The TDD's `h_max` values (0.01, 0.025, 0.04), the four-step cap and the ranges are accepted as
specified; the tightest case uses 57 % of the error budget. No amendment is proposed.

## AT-02 Sonification — `at02_sonification` (9 tests)

| What | Result |
|---|---|
| **Engine against the literal oracle**, 4000 frames at 48 kHz, 3 models × 2 modes × 3 keys/rates, with stereo, projection 0.27, envelope, decimator and ceiling | largest difference 4.7e-9 … 1.8e-8 at signal peaks of 0.08 … 0.28: the resolution of the 32-bit output |
| Same events and seed, twice | bit-identical |
| Shape distance (unit-energy spectra) to the Rössler reference | a 6 dB level change alone: 5.7e-9. Orbit: model 1.13 / 1.09, dynamics 0.50, projection Y 0.18, Z 0.84. Tuned (Rate 4, Influence 1): model 0.37 / 0.38, dynamics 0.13, projection Y 0.09, Z 0.37 |
| Tuned at Influence 0 | bit-identical whatever model, dynamics, rate, projection, width or seed is; after subtracting the fitted 440 Hz sine the residual is 144.5 dB down; amplitude 0.1253 as computed |
| Orbit at Lorenz ρ = 20 (Dynamics 0), key held for a minute | RMS −51.2 dBFS in the first second, exactly 0 in the last five; the voice is still held, state on C±, zero faults |
| Canonical systems in Orbit, second 2 against second 60 | Lorenz −32.4 / −32.5 dBFS, Rössler −31.6 / −31.4, Thomas −36.0 / −35.8: they do not rest |
| No hidden oscillator in Orbit | carrier phase stays 0; Influence does not change a sample; halving Rate halves the strongest line (451.2 → 225.6 Hz) |
| Width 0 | channels bit-identical in all six model/mode combinations; a Width step opens the image gradually and never before its frame |
| Scope and trajectory staging | the staged scope frames are bit-identical to the output buffers; one trajectory record per 16 frames with the voice's raw state |
| Eight voices at +6 dB, full velocity | peak ≤ 0.99 in every case (pre-ceiling peaks up to 2.76); the protection counter is non-zero exactly when the knee was passed |
| Three notes at the default level, 10 s after 1 s of settling | DC −91 … −114 dBFS (limit −50), peak ≤ 0.32, protection 0 |

## AT-03 Pitch and audio — `at03_pitch_audio` (8 tests)

| What | Result |
|---|---|
| Tuned, Influence 0, A2/A3/A4/A5 at 32, 44.1, 48, 88.2, 96, 176.4, 192 kHz | pitch error 0.0000 cents in all 28 cases (limit 2) |
| Every semitone C3–C5 and A0, A1, C7, C8 | within 0.05 cents |
| Pitch bend +1, −1, +0.5, −0.25, 0 on A3 and A5 | within 0.00001 cents of ±2 semitones scaled (limit 3); per channel; glides without a step |
| Latency | the carrier's fitted phase is a 16-frame delay to −6.5e-10 rad (0.00000 frames), with the blocker's phase lead accounted for; the first non-zero output frame of a note at frame N is N+1 … N+3 at every rate, model and mode |
| Phase continuity | 2000 automation points on Rate, Dynamics, Projection, Width, Seed, Model and Mode leave the Influence-0 output bit-identical; Influence up and down again returns to the reference within 1e-6 |
| Fundamental taper at 32 kHz | key 127 (0.392·fs) full; bent to 14 080 Hz (0.440·fs): ratio 0.4947 = mask 0.5 × decimator droop −0.093 dB |
| Second-harmonic band relative to the fundamental at 32 kHz | A4 −19.8 dB; key 114 (2f = 0.37·fs) −18.8 dB; key 118 (0.466·fs) −43.0 dB; key 119 (0.494·fs): −68.9 dB at the place it would fold to |
| Orbit flow speed against `P·f·Rate`, 27 cases | equal below the cap, equal to `4·h_max·f_i` above it with the cap flag set (cap at 48 kHz: 3840 / 9600 / 15 360 model-time units per second) |
| Tuned carrier when the flow is capped (Thomas, key 120, Rate 4) | at the key within 0.05 cents |
| Top two octaves with full-range bends and moving Rate/Dynamics at 32, 44.1, 192 kHz | finite, ≤ 0.99, no faults |
| **Alias measurement**: power share per tenth of the host rate, engine (2×) against the same signal computed at 8× and decimated with a 1025-tap filter | agreement within 0.3 dB in every band down to −100 dB; in the top band (0.4–0.5·fs) the engine carries 0.0–2.0 dB more than the reference (e.g. Rössler Orbit A5 at Rate 1.5: −60.6 against −62.4 dB) |

Decimator alone (`resample::tests`): passband ripple below 0.01 dB through 0.20 cycles per internal sample, stopband
below −75 dB from 0.30, half-band point −6.02 dB, impulse peak at internal sample 32, exact zero after 65 zeros.

**Not shown:** perfect band-limiting (not claimed: TDD §4.4); what strong settings sound like.

## AT-04 Voices — `at04_voices` (15 tests)

Polyphony 1–8 in slot order; the ninth note steals the oldest, whose residual ends at frame 15 after the steal (32
internal samples) with its own note address; quietest-releasing-first steal order with lowest-slot ties, repeated
identically; FIFO pairing of repeated keys; a late note-off for a stolen or faulted press consumes its tombstone and
never releases the newer press; MIDI velocity 0 is a note-off, native velocity 0 is a note at the level Velocity
leaves; sustain pedal per channel; release during the attack starts from the envelope's value and ends at the exact
frame (2400 + 2400); native IDs, ID-only offs, ID fallback only to ID-less notes, wildcard off = release, choke by key
and of everything (exact zero 33 frames later), choke of a residual; dialect scoping of key-ups; CC123, CC120, CC121;
panic (everything reported once) and reset (silent, serial restarted, identical replay); a solver fault through the
production solver: one count, a 5 ms residual ending at frame 239, no step in the output, ownership kept; a full
ledger (4096 entries) fails closed and the next note plays; 40 notes on one frame evict 16 residuals and still end
every note exactly once; twelve random performances: starts and ends pair up exactly, nothing hangs, engine idle;
after the longest release the last non-zero frame is 20 s + 31 frames after the key-up, inside the declared tail
(`ceil(20.01·fs) + 33`) at 44.1, 48 and 96 kHz.

## AT-05 Events — `at05_events` (8 tests)

A dense random performance (MIDI and native notes on three channels, steals, bends, pedals, channel mode messages,
chokes, automation of all fourteen parameters) rendered at **32, 44.1, 48, 88.2, 96, 176.4 and 192 kHz** in partitions
of 1, 7, 64, 127, 256, 511, 1024, a mixed pattern and 97 random sizes: audio bit-identical to the one-block render and
note ends at identical absolute frames, every time (size 1 is skipped above 96 kHz for run time). Shifting a
timeline by 1, 37, 511 or 512 frames is a pure delay. Each kind of event first changes the output after its own
frame and within 40 frames. Same-frame order decides what a note latches. A zero-frame call applies automation in
order, ignores notes and pedals, passes no time, and equals the same automation on the next frame bit for bit. Four
kinds of malformed call (offsets backwards, offset at the block length, offset far outside, 4097 events) are rejected:
silence, patch unchanged, notes dropped and reported, one count, next call normal; an over-budget zero-frame call
too. Ten malformed single events are dropped and counted without rejecting the call. Reset and a new engine replay
a timeline identically; another seed does not.

## AT-06 Real time — `at06_realtime` (6 tests)

Zero allocations **and zero frees** (counting allocator, both counted on the calling thread) over 600 calls per rate
at 44.1, 48 and 192 kHz: up to 300 events per call, block sizes 0 … 16 384 on an engine prepared for 256, steals,
telemetry published with nobody reading (rings full, drops counted), meter publishing, note-end draining, `reset`,
`panic`, `restore`; and over a solver fault, residual-pool exhaustion, two rejected calls, a ledger overflow and an
undrained note-end queue. The step plan never exceeds four steps of at most `h_max` for 600 000 random requests; at
32 kHz with the top keys bent up at Rate 4 all eight voices report the cap and advance exactly `4·h_max`. Eight
Lorenz voices coming to rest for 700 blocks: no subnormal number in any blocker or output sample, output exactly
zero at the end. A scan of the audio path's sources finds no lock, I/O, formatting, explicit panic, `unwrap`,
reference count or allocation outside preparation.

The adapters repeat the allocation check on their own `process`, flush and reset paths (`at09_clap_abi`,
`at10_vst3_abi`).

**Timing** ([bench.md](bench.md), `cargo xtask bench --seconds 10 --package … --target-minutes 10`). The machine is
shared and virtualized and was never idle (load average 4 to 15 from other programs), so these are indications, not
the dedicated-hardware measurement TDD §13 asks for:

* The TDD's target case (48 kHz, 256 frames, eight Thomas voices in Orbit at the four-step cap, dense automation,
  telemetry on, ten minutes of audio = 112 500 blocks): in the recorded run **p99 0.956 ms, p99.9 1.287 ms, no block
  over the 5.333 ms deadline** (targets 1.6 ms, 2.7 ms, none). An earlier run of the same case while the load
  average rose to 15 gave p99 3.46 ms, p99.9 6.93 ms and 246 blocks over the deadline: on this machine the result
  depends on what else is running, which is why it is not offered as acceptance evidence.
* Through the packaged CLAP binary's real entry point, same case without and with automation: mean 0.74 / 0.77 ms,
  p99 1.02 / 1.02 ms, no block over the deadline in 1875. The VST3 entry point was not timed.
* The same table has rows taken while the machine was busiest (the first minutes of the run) that are several
  times slower than the same cases measured minutes later; quiet repetitions of the worst case gave a mean of
  0.70–0.75 ms. Lorenz and Rössler at the cap: about 0.4 ms mean for eight voices.
* How the Thomas case got there: with the library sine it measured 1.79 ms mean; the pure-arithmetic sine
  (`trig.rs`, within one unit in the last place of the library's) and the lane-wise RK4 step (bit-identical to the
  scalar step) brought it to about 0.7 ms. The equations, the step limits, the voice count and the oversampling are
  unchanged (ADR 0004).
* The adversarial burst (4096 events in every block) costs about 4 ms per 256-frame block and is not a real-time
  claim.

## AT-07 State — `at07_state` (10 tests)

The default document's bytes and the fourteen IDs and keys are pinned; the TDD's example document parses to the
default patch. Round trips are bit-exact and canonical. Wrong kind or version, malformed, truncated (every prefix),
duplicate-key, non-finite, trailing-content, oversized (64 KiB + 1), missing-key, unknown-key (both levels),
out-of-range and **fractional discrete** values are rejected, nothing clamped. Presets carry a name (≤ 128 bytes) and
an optional description (≤ 512 bytes) under their own kind and are not states. Loading a patch into a playing
engine keeps the sounding note's model, mode, trajectory, phase, pedal and envelope; Output glides with no step; the
next note uses the new model, mode and seed. A state saved in the middle of a performance equals the patch's state;
restoring it replays the performance bit for bit.

Format-level state exchange, generation ordering against automation and editor edits, and concurrent queries are in
the adapters' tests (`at09_clap_abi`, `at09_clap_editor_path`, `at10_vst3_abi`) and `rt::tests`.

## AT-08 Editor — `at08_editor` (26 tests) and the embedding tests

See [hosts-and-validators.md](hosts-and-validators.md) for the embedding runs and the screenshots.

## AT-11 Presets — `xtask` tests (5) and `cargo xtask listen`

Fifteen factory patches, five per model, seven Orbit and eight Tuned; all valid, all distinct by name and by at
least two shaping controls or model/mode (`at07_state`). On a tour of the keyboard and on a chord every patch is
finite, ends in exact silence, has zero faults, **zero protection frames and zero rate-limited blocks**. Levels are
compared **A-weighted**: the loudest second of one A3 at velocity 0.8 is between −35.5 and −40.8 dB(A) for all
fifteen (−29.8 … −35.5 on A4), with at least 68 % of the power above 40 Hz. The closest pair on the tour is 3.8 dB
apart (Folded Signal / Period Doubling; minimum accepted 2). Every sustained Orbit patch still sounds after 90 s of
a held A2; the equilibrium diagnostic is exactly silent after 60 s. "Period Doubling" has a line an octave below
its turn rate, and none with Dynamics at 0. The default patch is audible within 50 ms at a peak between 0.05 and
0.3.

**A defect the owner's listening found (2026-12-22).** The first balance used plain RMS (every patch at −26 dBFS).
"Edge of Order" (then Lorenz along X at Rate 0.25) was reported inaudible: its RMS was right, but only 2 % of its
power was above 40 Hz on C2 and its A-weighted level on A3 was 16 dB under the Tuned patches; "Labyrinth" had the
same problem (15 dB under). Both were redesigned (Edge of Order: Rate 0.75, between Y and Z; Labyrinth: Rate 1.4),
"Symmetry Break" was sped up to Rate 1.4, all levels were re-set by A-weighted level, and the xtask test
`every_preset_is_audible_and_levels_are_balanced_as_heard` now fails on the old values. RMS is not loudness; the
earlier claim that the levels were "balanced" was a claim about RMS only.

**Not shown, and not claimed:** that any of this is musical. Nobody has listened to these files (AT-15).

## Measured findings that are product questions

1. **Tuned is subtle.** With the TDD's exact formula at Influence 1, 88–99 % of the power stays within 1.5 % of the
   carrier at A3 for every model, Rate 0.5–4 and projection; level motion is at most 0.03 dB. Tuned is a sine with
   slow phase wander and a second-harmonic band about 19 dB down. Implemented as specified; a deeper Tuned mode is an
   owner decision (ADR 0003).
2. **Orbit pitch is nominal, by model.** At A3 (220 Hz): Rössler's strongest line is about 228 Hz for every Dynamics
   value (two thirds of a semitone sharp of the key); Thomas on its closed orbits (Dynamics 0 … 0.6) sits between
   176 Hz and 111 Hz (4 to 12 semitones below the key, falling as Dynamics rises); Lorenz has no stable line along X
   or Y and a broad one along Z between 211 and 287 Hz. The time scales `P` are the TDD's and are not tuned to these.
3. **Lorenz below Dynamics ≈ 0.24 comes to rest** (ρ < 24.74, after a transient that can last many seconds near the
   threshold). Documented in the user guide; "Edge of Order" sits just above it.
4. **Orbit is about 10 dB quieter than Tuned** at equal Output, and much of what the slower Orbit settings produce is
   below the range of hearing, so the Orbit presets sit at +1.5 … +6 dB and the Tuned ones at −2 … −8 dB. Orbit at low
   Rate on low keys is largely infrasonic: that follows from the TDD's time scales and is stated in the user guide.
