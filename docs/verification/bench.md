# Benchmark (TDD §13, AT-06 / AT-12)

`cargo xtask bench --seconds 10 --target-minutes 10`, Attractor 0.1.0.

* CPU: 12th Gen Intel(R) Core(TM) i7-12650H (16 logical cores)
* OS: linux 5.15.167.4-microsoft-standard-WSL2
* CPUs this run was allowed on: 0-15
* Load average of the machine when the run started (1, 5, 15 minutes): 11.40 10.94 12.26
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
| Lorenz Orbit, capped (4 steps/tick) | 48 | 256 | 1 | 1 | 172.4 | 132.1 | 253.7 | 302.9 | 1040.6 | 2188.8 | 5.7 % | 41.0 % | 0 of 1875 |
| Lorenz Orbit, low keys (1 step/tick) | 48 | 256 | 1 | 0 | 109.9 | 79.3 | 156.1 | 222.1 | 1745.4 | 2275.4 | 4.2 % | 42.7 % | 0 of 1875 |
| Lorenz Tuned | 48 | 256 | 1 | 0 | 141.7 | 95.5 | 193.5 | 449.0 | 3747.6 | 6224.2 | 8.4 % | 116.7 % | 1 of 1875 |
| Lorenz Orbit, capped (4 steps/tick) | 48 | 256 | 8 | 8 | 806.8 | 629.0 | 1232.4 | 2038.2 | 4134.5 | 5446.7 | 38.2 % | 102.1 % | 1 of 1875 |
| Lorenz Orbit, low keys (1 step/tick) | 48 | 256 | 8 | 0 | 350.3 | 253.9 | 507.5 | 948.4 | 2376.6 | 7218.0 | 17.8 % | 135.3 % | 2 of 1875 |
| Lorenz Tuned | 48 | 256 | 8 | 0 | 485.2 | 391.6 | 758.7 | 1121.9 | 2516.0 | 9002.5 | 21.0 % | 168.8 % | 1 of 1875 |
| Rössler Orbit, capped (4 steps/tick) | 48 | 256 | 1 | 1 | 205.5 | 196.6 | 292.1 | 600.1 | 1675.4 | 3712.7 | 11.3 % | 69.6 % | 0 of 1875 |
| Rössler Orbit, low keys (1 step/tick) | 48 | 256 | 1 | 0 | 120.0 | 120.7 | 182.6 | 369.8 | 1700.0 | 2287.3 | 6.9 % | 42.9 % | 0 of 1875 |
| Rössler Tuned | 48 | 256 | 1 | 0 | 132.5 | 98.8 | 192.6 | 332.0 | 1116.6 | 2153.6 | 6.2 % | 40.4 % | 0 of 1875 |
| Rössler Orbit, capped (4 steps/tick) | 48 | 256 | 8 | 8 | 794.9 | 598.0 | 1195.6 | 1908.8 | 5046.3 | 6119.3 | 35.8 % | 114.7 % | 2 of 1875 |
| Rössler Orbit, low keys (1 step/tick) | 48 | 256 | 8 | 0 | 314.5 | 232.6 | 488.7 | 694.8 | 1479.3 | 1899.9 | 13.0 % | 35.6 % | 0 of 1875 |
| Rössler Tuned | 48 | 256 | 8 | 0 | 554.2 | 433.2 | 779.7 | 1311.0 | 3763.7 | 8984.9 | 24.6 % | 168.5 % | 2 of 1875 |
| Thomas Orbit, capped (4 steps/tick) | 48 | 256 | 1 | 1 | 512.2 | 506.8 | 678.5 | 1270.9 | 3641.6 | 8652.0 | 23.8 % | 162.2 % | 2 of 1875 |
| Thomas Orbit, low keys (1 step/tick) | 48 | 256 | 1 | 0 | 207.8 | 225.6 | 261.1 | 364.9 | 1551.5 | 3769.9 | 6.8 % | 70.7 % | 0 of 1875 |
| Thomas Tuned | 48 | 256 | 1 | 0 | 251.6 | 255.6 | 326.5 | 1019.7 | 2182.1 | 2849.4 | 19.1 % | 53.4 % | 0 of 1875 |
| Thomas Orbit, capped (4 steps/tick) | 48 | 256 | 8 | 8 | 1760.9 | 1864.6 | 2540.6 | 3815.4 | 6837.2 | 8065.1 | 71.5 % | 151.2 % | 7 of 1875 |
| Thomas Orbit, low keys (1 step/tick) | 48 | 256 | 8 | 0 | 616.4 | 668.3 | 838.3 | 1493.8 | 2224.1 | 4729.5 | 28.0 % | 88.7 % | 0 of 1875 |
| Thomas Tuned | 48 | 256 | 8 | 0 | 840.9 | 887.9 | 1094.0 | 1731.4 | 3102.6 | 4370.6 | 32.5 % | 81.9 % | 0 of 1875 |
| Thomas Orbit, capped | 48 | 1 | 1 | 1 | 2.3 | 2.3 | 2.7 | 2.9 | 20.9 | 3559.6 | 13.8 % | 17086.2 % | 481 of 480000 |
| Thomas Orbit, capped | 48 | 1 | 8 | 8 | 6.8 | 7.3 | 8.7 | 9.6 | 54.8 | 2473.3 | 46.1 % | 11872.0 % | 2475 of 480000 |
| Thomas Orbit, capped | 48 | 16 | 1 | 1 | 35.8 | 36.2 | 44.8 | 66.0 | 505.3 | 5114.9 | 19.8 % | 1534.5 % | 49 of 30000 |
| Thomas Orbit, capped | 48 | 16 | 8 | 8 | 102.1 | 89.3 | 143.7 | 227.5 | 1705.5 | 8011.0 | 68.2 % | 2403.3 % | 203 of 30000 |
| Thomas Orbit, capped | 48 | 64 | 1 | 1 | 143.3 | 126.9 | 169.6 | 557.4 | 3325.1 | 8894.7 | 41.8 % | 667.1 % | 34 of 7500 |
| Thomas Orbit, capped | 48 | 64 | 8 | 8 | 362.5 | 270.3 | 552.1 | 885.3 | 2017.9 | 5855.7 | 66.4 % | 439.2 % | 36 of 7500 |
| Thomas Orbit, capped | 96 | 256 | 1 | 1 | 522.2 | 507.3 | 717.1 | 1262.5 | 2856.6 | 5572.0 | 47.3 % | 209.0 % | 5 of 3750 |
| Thomas Orbit, capped | 96 | 256 | 8 | 8 | 1743.9 | 1778.5 | 2494.5 | 3800.1 | 6990.1 | 14685.4 | 142.5 % | 550.7 % | 135 of 3750 |
| Thomas Orbit, capped | 192 | 256 | 1 | 1 | 558.9 | 582.6 | 716.8 | 1339.7 | 2821.9 | 6863.3 | 100.5 % | 514.8 % | 77 of 7500 |
| Thomas Orbit, capped | 192 | 256 | 8 | 8 | 1460.0 | 1105.7 | 2315.6 | 3742.7 | 6546.9 | 11556.3 | 280.7 % | 866.7 % | 3134 of 7500 |
| Thomas Orbit, capped, dense automation | 48 | 256 | 8 | 8 | 1434.2 | 1097.3 | 2233.2 | 3276.8 | 5335.5 | 8681.4 | 61.4 % | 162.8 % | 3 of 1875 |
| Thomas Orbit, capped, a steal every block | 48 | 256 | 8 | 8 | 1277.6 | 1023.3 | 2195.7 | 2932.6 | 4359.0 | 7166.1 | 55.0 % | 134.4 % | 2 of 1875 |
| Thomas Orbit, capped, a steal every block | 48 | 64 | 8 | 8 | 187.2 | 186.3 | 218.9 | 285.5 | 399.6 | 1543.9 | 21.4 % | 115.8 % | 1 of 7500 |

## Adversarial event burst (not a real-time claim)

4096 events in every block is the admission limit. This row shows what such a block costs; nothing here claims
that a block like this meets an ordinary desktop deadline.

| Case | kHz | Block | Voices | Rate-limited voices | Mean µs | p50 µs | p95 µs | p99 µs | p99.9 µs | Max µs | p99 of deadline | Max of deadline | Blocks over deadline |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Thomas Orbit, capped, 4096 events per block | 48 | 256 | 8 | 8 | 3819.2 | 3583.9 | 6421.2 | 6747.5 | 6946.0 | 7258.3 | 126.5 % | 136.1 % | 187 of 937 |
<!-- steals in the burst run: 957382 -->
| Thomas Orbit, capped, 4096 events per block | 48 | 4096 | 8 | 8 | 14514.0 | 14280.1 | 18663.0 | 18787.3 | 18787.3 | 19327.6 | 22.0 % | 22.6 % | 0 of 58 |
<!-- steals in the burst run: 59266 -->

## Through the real CLAP entry point of the packaged binary

`dist/attractor-0.1.0-linux-x86_64/Attractor.clap` loaded with `dlopen` and driven through `clap_entry` → factory → `process` (clack-host), 48 kHz, 256-frame
blocks: the adapter's event translation, parameter publishing, meter and note-end handling are inside the timed
call. The editor is closed, so telemetry is off. The VST3 entry point was **not** timed (NOT RUN): its processing path
is the same engine call behind a different event translation, and `abi-smoke` checks that its audio is bit-identical.

| Case | kHz | Block | Voices | Rate-limited voices | Mean µs | p50 µs | p95 µs | p99 µs | p99.9 µs | Max µs | p99 of deadline | Max of deadline | Blocks over deadline |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| CLAP ABI: Thomas Orbit | 48 | 256 | 8 | 0 | 742.9 | 737.0 | 861.2 | 1020.0 | 1322.4 | 1794.6 | 19.1 % | 33.6 % | 0 of 1875 |
| CLAP ABI: Thomas Orbit, dense automation | 48 | 256 | 8 | 0 | 769.9 | 786.6 | 893.4 | 1017.4 | 1184.2 | 1235.5 | 19.1 % | 23.2 % | 0 of 1875 |
| CLAP ABI: Lorenz Orbit | 48 | 256 | 8 | 0 | 436.1 | 445.3 | 493.7 | 565.0 | 779.9 | 811.6 | 10.6 % | 15.2 % | 0 of 1875 |
| CLAP ABI: Rössler Tuned | 48 | 256 | 8 | 0 | 283.2 | 287.4 | 335.4 | 431.5 | 555.3 | 702.4 | 8.1 % | 13.2 % | 0 of 1875 |

(The rate-limited column is not read through the ABI and shows 0 in this table.)

## TDD §13 target case, 10 minutes of audio

Target (a design hypothesis of the TDD, for a dedicated machine): 48 kHz, 256-frame blocks (deadline 5.333 ms),
eight voices, worst admitted model and timing, automation, stereo, telemetry on: p99 ≤ 1.6 ms, p99.9 ≤ 2.7 ms,
no block over the deadline.

| Case | kHz | Block | Voices | Rate-limited voices | Mean µs | p50 µs | p95 µs | p99 µs | p99.9 µs | Max µs | p99 of deadline | Max of deadline | Blocks over deadline |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Thomas Orbit, capped, dense automation | 48 | 256 | 8 | 8 | 721.1 | 725.8 | 835.2 | 955.6 | 1287.4 | 4815.2 | 17.9 % | 90.3 % | 0 of 112500 |

p99 is 0.956 ms (within the target); p99.9 is 1.287 ms (within the target); 0 of 112500 blocks exceeded the 5.333 ms deadline (within the target).

Load average when the run ended: 4.13 9.07 11.44. Other work on the machine during a run shows up in the upper percentiles and in
the count of blocks over the deadline; a run with a load average well above 1 is not a measurement of the plugin alone.
