# Benchmark (TDD §13, AT-06 / AT-12)

`cargo xtask bench --seconds 10 --target-minutes 10`, Attractor 0.1.0.

* CPU: 12th Gen Intel(R) Core(TM) i7-12650H (16 logical cores)
* OS: linux 5.15.167.4-microsoft-standard-WSL2
* CPUs this run was allowed on: 0-15
* Compiler: Rust 1.99.0 (b940084d7 2026-09-28) (release profile: opt-level 3, thin LTO), target `x86_64-unknown-linux-gnu`
* Measured: wall-clock time of each `Engine::process` call plus the telemetry publish, on one thread at normal
  priority, with telemetry on (as with an open editor). "Capped" cases play Orbit at Rate 4 on keys from C5: every
  tick asks for more model time than the step budget allows and takes the full four RK4 steps, the hard per-tick
  work bound. Thomas is the costliest model (three sines per derivative evaluation).
* Blocks are processed back to back, faster than real time: the lengths are lengths of audio, not of the run, and
  the caches stay warmer than they would between the callbacks of an audio device.

This is a software measurement on a shared, virtualized development machine, not a real-time device test and not
the dedicated-hardware acceptance measurement TDD §13 asks for. A block that took longer than its deadline here
was usually pre-empted by the operating system; with an audio device it would be an xrun.

| Case | kHz | Block | Voices | Rate-limited voices | Mean µs | p50 µs | p95 µs | p99 µs | p99.9 µs | Max µs | p99 of deadline | Max of deadline | Blocks over deadline |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Lorenz Orbit, capped (4 steps/tick) | 48 | 256 | 1 | 1 | 90.1 | 91.1 | 100.2 | 164.3 | 297.7 | 341.6 | 3.1 % | 6.4 % | 0 of 1875 |
| Lorenz Orbit, low keys (1 step/tick) | 48 | 256 | 1 | 0 | 48.3 | 48.5 | 53.0 | 99.6 | 160.9 | 372.6 | 1.9 % | 7.0 % | 0 of 1875 |
| Lorenz Tuned | 48 | 256 | 1 | 0 | 60.2 | 58.7 | 66.9 | 81.8 | 165.8 | 415.2 | 1.5 % | 7.8 % | 0 of 1875 |
| Lorenz Orbit, capped (4 steps/tick) | 48 | 256 | 8 | 8 | 384.5 | 367.7 | 443.6 | 615.6 | 964.4 | 2232.9 | 11.5 % | 41.9 % | 0 of 1875 |
| Lorenz Orbit, low keys (1 step/tick) | 48 | 256 | 8 | 0 | 154.6 | 147.9 | 177.2 | 273.8 | 426.1 | 449.0 | 5.1 % | 8.4 % | 0 of 1875 |
| Lorenz Tuned | 48 | 256 | 8 | 0 | 259.1 | 263.0 | 284.3 | 407.1 | 627.4 | 745.6 | 7.6 % | 14.0 % | 0 of 1875 |
| Rössler Orbit, capped (4 steps/tick) | 48 | 256 | 1 | 1 | 88.1 | 88.0 | 94.9 | 123.9 | 198.8 | 291.3 | 2.3 % | 5.5 % | 0 of 1875 |
| Rössler Orbit, low keys (1 step/tick) | 48 | 256 | 1 | 0 | 49.9 | 49.8 | 52.9 | 71.6 | 118.8 | 282.6 | 1.3 % | 5.3 % | 0 of 1875 |
| Rössler Tuned | 48 | 256 | 1 | 0 | 61.6 | 62.6 | 67.7 | 78.6 | 223.6 | 342.2 | 1.5 % | 6.4 % | 0 of 1875 |
| Rössler Orbit, capped (4 steps/tick) | 48 | 256 | 8 | 8 | 375.1 | 376.5 | 428.4 | 546.4 | 733.6 | 923.3 | 10.2 % | 17.3 % | 0 of 1875 |
| Rössler Orbit, low keys (1 step/tick) | 48 | 256 | 8 | 0 | 164.9 | 162.6 | 190.1 | 329.8 | 468.7 | 544.9 | 6.2 % | 10.2 % | 0 of 1875 |
| Rössler Tuned | 48 | 256 | 8 | 0 | 257.7 | 259.4 | 285.3 | 385.5 | 646.4 | 884.7 | 7.2 % | 16.6 % | 0 of 1875 |
| Thomas Orbit, capped (4 steps/tick) | 48 | 256 | 1 | 1 | 252.7 | 251.7 | 271.6 | 448.3 | 712.6 | 771.9 | 8.4 % | 14.5 % | 0 of 1875 |
| Thomas Orbit, low keys (1 step/tick) | 48 | 256 | 1 | 0 | 88.2 | 89.3 | 97.0 | 137.1 | 250.2 | 456.3 | 2.6 % | 8.6 % | 0 of 1875 |
| Thomas Tuned | 48 | 256 | 1 | 0 | 100.7 | 103.2 | 112.3 | 176.4 | 260.4 | 325.5 | 3.3 % | 6.1 % | 0 of 1875 |
| Thomas Orbit, capped (4 steps/tick) | 48 | 256 | 8 | 8 | 844.9 | 743.6 | 1471.2 | 1859.5 | 2345.5 | 2661.4 | 34.9 % | 49.9 % | 0 of 1875 |
| Thomas Orbit, low keys (1 step/tick) | 48 | 256 | 8 | 0 | 245.2 | 224.4 | 302.7 | 562.4 | 1717.5 | 1756.7 | 10.5 % | 32.9 % | 0 of 1875 |
| Thomas Tuned | 48 | 256 | 8 | 0 | 352.0 | 340.6 | 411.7 | 629.7 | 1834.9 | 1963.9 | 11.8 % | 36.8 % | 0 of 1875 |
| Thomas Orbit, capped | 48 | 1 | 1 | 1 | 1.0 | 1.0 | 1.1 | 1.5 | 6.6 | 1691.1 | 7.2 % | 8117.2 % | 108 of 480000 |
| Thomas Orbit, capped | 48 | 1 | 8 | 8 | 2.7 | 2.6 | 3.1 | 5.2 | 13.6 | 1831.3 | 24.8 % | 8790.4 % | 296 of 480000 |
| Thomas Orbit, capped | 48 | 16 | 1 | 1 | 16.7 | 16.5 | 20.1 | 32.3 | 70.4 | 361.2 | 9.7 % | 108.3 % | 1 of 30000 |
| Thomas Orbit, capped | 48 | 16 | 8 | 8 | 45.3 | 42.6 | 53.2 | 85.3 | 193.5 | 1820.6 | 25.6 % | 546.2 % | 12 of 30000 |
| Thomas Orbit, capped | 48 | 64 | 1 | 1 | 65.1 | 64.5 | 73.4 | 103.7 | 262.2 | 1736.2 | 7.8 % | 130.2 % | 3 of 7500 |
| Thomas Orbit, capped | 48 | 64 | 8 | 8 | 179.6 | 179.1 | 206.8 | 334.5 | 413.4 | 1950.1 | 25.1 % | 146.3 % | 4 of 7500 |
| Thomas Orbit, capped | 96 | 256 | 1 | 1 | 271.4 | 264.1 | 335.6 | 447.1 | 1418.1 | 2113.2 | 16.8 % | 79.2 % | 0 of 3750 |
| Thomas Orbit, capped | 96 | 256 | 8 | 8 | 725.2 | 716.1 | 871.9 | 1364.2 | 2475.9 | 2918.4 | 51.2 % | 109.4 % | 2 of 3750 |
| Thomas Orbit, capped | 192 | 256 | 1 | 1 | 271.0 | 263.9 | 347.4 | 457.8 | 1286.4 | 2573.7 | 34.3 % | 193.0 % | 7 of 7500 |
| Thomas Orbit, capped | 192 | 256 | 8 | 8 | 720.4 | 722.5 | 836.1 | 1063.5 | 1469.4 | 1991.8 | 79.8 % | 149.4 % | 19 of 7500 |
| Thomas Orbit, capped, dense automation | 48 | 256 | 8 | 8 | 754.6 | 743.1 | 920.4 | 1103.8 | 1713.8 | 1807.5 | 20.7 % | 33.9 % | 0 of 1875 |
| Thomas Orbit, capped, a steal every block | 48 | 256 | 8 | 8 | 743.6 | 749.5 | 877.8 | 1083.8 | 1461.9 | 2174.1 | 20.3 % | 40.8 % | 0 of 1875 |
| Thomas Orbit, capped, a steal every block | 48 | 64 | 8 | 8 | 175.9 | 164.4 | 209.0 | 336.0 | 1488.1 | 1861.6 | 25.2 % | 139.6 % | 12 of 7500 |

## Adversarial event burst (not a real-time claim)

4096 events in every block is the admission limit. This row shows what such a block costs; nothing here claims
that a block like this meets an ordinary desktop deadline.

| Case | kHz | Block | Voices | Rate-limited voices | Mean µs | p50 µs | p95 µs | p99 µs | p99.9 µs | Max µs | p99 of deadline | Max of deadline | Blocks over deadline |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Thomas Orbit, capped, 4096 events per block | 48 | 256 | 8 | 8 | 3786.9 | 3760.5 | 6334.8 | 7179.7 | 8266.7 | 10406.1 | 134.6 % | 195.1 % | 182 of 937 |
<!-- steals in the burst run: 957382 -->
| Thomas Orbit, capped, 4096 events per block | 48 | 4096 | 8 | 8 | 14391.2 | 14540.0 | 17188.0 | 17857.4 | 17857.4 | 19271.0 | 20.9 % | 22.6 % | 0 of 58 |
<!-- steals in the burst run: 59266 -->

## Through the real CLAP entry point of the packaged binary

`dist/attractor-0.1.0-linux-x86_64/Attractor.clap` loaded with `dlopen` and driven through `clap_entry` → factory → `process` (clack-host), 48 kHz, 256-frame
blocks: the adapter's event translation, parameter publishing, meter and note-end handling are inside the timed
call. The editor is closed, so telemetry is off. The VST3 entry point was **not** timed (NOT RUN): its processing path
is the same engine call behind a different event translation, and `abi-smoke` checks that its audio is bit-identical.

| Case | kHz | Block | Voices | Rate-limited voices | Mean µs | p50 µs | p95 µs | p99 µs | p99.9 µs | Max µs | p99 of deadline | Max of deadline | Blocks over deadline |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| CLAP ABI: Thomas Orbit | 48 | 256 | 8 | 0 | 749.7 | 753.1 | 858.5 | 1386.2 | 2352.6 | 2466.5 | 26.0 % | 46.2 % | 0 of 1875 |
| CLAP ABI: Thomas Orbit, dense automation | 48 | 256 | 8 | 0 | 733.2 | 723.9 | 824.0 | 1659.6 | 2529.0 | 3185.0 | 31.1 % | 59.7 % | 0 of 1875 |
| CLAP ABI: Lorenz Orbit | 48 | 256 | 8 | 0 | 452.0 | 438.2 | 541.1 | 783.1 | 1788.5 | 2000.9 | 14.7 % | 37.5 % | 0 of 1875 |
| CLAP ABI: Rössler Tuned | 48 | 256 | 8 | 0 | 268.1 | 265.0 | 320.5 | 489.5 | 1458.6 | 1738.6 | 9.2 % | 32.6 % | 0 of 1875 |

(The rate-limited column is not read through the ABI and shows 0 in this table.)

## TDD §13 target case, 10 minutes of audio

Target (a design hypothesis of the TDD, for a dedicated machine): 48 kHz, 256-frame blocks (deadline 5.333 ms),
eight voices, worst admitted model and timing, automation, stereo, telemetry on: p99 ≤ 1.6 ms, p99.9 ≤ 2.7 ms,
no block over the deadline.

| Case | kHz | Block | Voices | Rate-limited voices | Mean µs | p50 µs | p95 µs | p99 µs | p99.9 µs | Max µs | p99 of deadline | Max of deadline | Blocks over deadline |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Thomas Orbit, capped, dense automation | 48 | 256 | 8 | 8 | 1696.8 | 1737.4 | 2419.7 | 3457.8 | 6929.0 | 31791.3 | 64.8 % | 596.1 % | 246 of 112500 |

p99 is 3.458 ms (ABOVE the target on this machine); p99.9 is 6.929 ms (ABOVE the target on this machine); 246 of 112500 blocks exceeded the 5.333 ms deadline (ABOVE the target on this machine).
