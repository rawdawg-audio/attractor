# Meter concurrency unit test (#30)

2027-01-01; upstream base `6740850823bc6a9c5607f641fdd0eb43f754bd0f`.
Debian 13, Linux 6.18.64 x86-64, AMD EPYC 7763 shared cloud host with
CPU affinity 0–8, Rust 1.99.0 and Cargo 1.99.0. The test executable was
built with the repository's locked dependencies and pinned toolchain.

Reproduction and verification use the same test on the unmodified base and
after the test-only patch:

```sh
cargo test --locked -p attractor-core --lib --no-run
# Set TEST to the test executable printed by Cargo; here CPU 0 was allowed.
taskset -c 0 "$TEST" rt::tests::a_meter_reading_never_mixes_two_blocks --exact --nocapture
"$TEST" rt::tests::a_meter_reading_never_mixes_two_blocks --exact --nocapture
```

| CPU affinity | Unmodified base | Patched |
| --- | --- | --- |
| One CPU (20 repetitions) | 0 passed, 20 exit 101: overlap assertion | 20 passed, 0 failed (0.408–0.453 s per invocation) |
| Unrestricted (5 repetitions) | 5 passed, 0 failed | 5 passed, 0 failed (0.404–0.420 s per invocation) |

No baseline failure reported a mixed reading. The patched test retains the
original 400 ms minimum observation window, the requirement for more than
100 distinct observations, and the zero mixed-reading assertion. It yields
when a new reading is unavailable and allows up to 10 s to achieve overlap;
the writer still runs independently, with no synchronization added to
production code or the simulated publishing loop.

Additional local checks:

| Command | Exit | Result |
| --- | --- | --- |
| `cargo fmt --all -- --check` | 0 | Clean |
| `cargo test --locked -p attractor-core --lib` | 0 | 60 passed, 0 failed |
| `cargo clippy --locked -p attractor-core --all-targets -- -D warnings` | 0 | Clean |

The full workspace suite, GUI/host tests, Windows checks, release builds,
packaging, ABI smoke, license audit and listening were not run in this
focused test-only verification. No production DSP or release gate was
changed or claimed as newly passed.
