//! Processing-time measurements and the soak run.
//!
//! `bench` times `Engine::process` per block for the cases of TDD §13 and
//! writes a table. `soak` runs the engine for a wall-clock duration under
//! random admissible events and checks every block.
//!
//! These are software measurements on whatever machine runs them. They are
//! not a real-time audio device test: no audio callback, no xrun counter.

use crate::{Args, Res};
use at_core::analysis::Rng;
use at_core::dynamics::{Mode, Model};
use at_core::engine::{Engine, PrepareSpec, CEILING};
use at_core::midi::{EventBuffer, EventKind, NoteAddr, Origin, MAX_EVENTS};
use at_core::params::{ParamId as P, ParamValues, DESCRIPTORS};
use at_core::rt::Telemetry;
use std::fmt::Write as _;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq)]
enum Load {
    /// Notes held, nothing else.
    Steady,
    /// Eight automation points per block on every continuous flow control.
    Automation,
    /// A new note every block: every block steals a voice.
    Steals,
    /// 4096 events in every block (automation and notes): the admission limit.
    Burst,
}

struct Case {
    name: String,
    rate: f64,
    block: usize,
    voices: usize,
    patch: ParamValues,
    /// First key; voices play consecutive keys from here.
    key: u8,
    load: Load,
}

struct Stats {
    blocks: usize,
    mean: f64,
    p50: f64,
    p95: f64,
    p99: f64,
    p999: f64,
    max: f64,
    over: usize,
    /// Voices rate-limited at the end of the run.
    capped: u32,
    steals: u32,
}

/// The patch that makes `model` work hardest in `mode`: Orbit at Rate 4 on
/// high keys asks for more model time per tick than the step budget allows,
/// so every tick takes the full four RK4 steps.
fn patch(model: Model, mode: Mode, rate: f64) -> ParamValues {
    ParamValues::default()
        .with(P::Model, model.index() as f64)
        .with(P::Mode, mode.index() as f64)
        .with(P::Dynamics, model.canonical_u())
        .with(P::Rate, rate)
        .with(P::Width, 1.0)
        .with(P::Influence, 1.0)
        .with(P::Sustain, 1.0)
}

fn note_on(key: u8, id: i32) -> EventKind {
    EventKind::NoteOn { origin: Origin::Native, channel: 0, key, note_id: id, velocity: 1.0 }
}

fn run_case(case: &Case, seconds: f64) -> Res<Stats> {
    let mut engine = Engine::new(PrepareSpec { sample_rate: case.rate, max_block: case.block }, &case.patch)?;
    // Telemetry is on, as with an open editor; a reader drains it so the rings never fill.
    let telemetry = Telemetry::default();
    telemetry.set_enabled(true);
    let mut events = EventBuffer::new();
    for k in 0..case.voices {
        events.push(0, note_on(case.key + k as u8, k as i32));
    }
    let (mut l, mut r) = (vec![0.0f32; case.block], vec![0.0f32; case.block]);
    engine.process(&events, &mut l, &mut r);
    let blocks = ((case.rate * seconds) as usize / case.block).max(10);
    let mut times = Vec::with_capacity(blocks);
    let mut rng = Rng(1);
    let moving = [P::Dynamics, P::Rate, P::Projection, P::Influence, P::Width, P::Sustain, P::OutputDb];
    let mut next_id = case.voices as i32;
    for b in 0..blocks {
        events.clear();
        match case.load {
            Load::Steady => {}
            Load::Automation => {
                for i in 0..8 {
                    let at = (i * case.block / 8) as u32;
                    for id in moving {
                        // Rate stays at the patch's value so the step count is the case's; the rest move over their range.
                        let plain = if id == P::Rate { case.patch.get(P::Rate) } else { id.desc().to_plain(rng.unit()) };
                        events.push(at, EventKind::Param { id, plain });
                    }
                }
            }
            Load::Steals => {
                events.push(0, note_on(case.key + (b % 12) as u8, next_id));
                next_id = next_id.wrapping_add(1) & 0x7fff_ffff;
            }
            Load::Burst => {
                for i in 0..MAX_EVENTS {
                    let at = (i * case.block / MAX_EVENTS) as u32;
                    let kind = match i % 4 {
                        0 => note_on(case.key + (i % 24) as u8, i as i32),
                        1 => EventKind::NoteOff {
                            origin: Origin::Native,
                            addr: NoteAddr { channel: 0, key: (case.key + (i % 24) as u8) as i16, note_id: -1 },
                        },
                        _ => EventKind::Param { id: moving[i % moving.len()], plain: moving[i % moving.len()].desc().to_plain(rng.unit()) },
                    };
                    events.push(at, kind);
                }
            }
        }
        let start = Instant::now();
        let status = engine.process(&events, &mut l, &mut r);
        telemetry.publish(&engine);
        times.push(start.elapsed().as_secs_f64());
        if status.rejected {
            return Err(format!("{}: a benchmark block was rejected", case.name).into());
        }
        engine.drain_note_ends(|_| true);
        telemetry.drain_trajectory(|_| {});
        telemetry.drain_scope(|_, _| {});
    }
    let meter = engine.take_meter();
    if meter.solver_faults != 0 || meter.output_faults != 0 || l.iter().chain(r.iter()).any(|v| !v.is_finite() || v.abs() > CEILING) {
        return Err(format!("{}: invariant violated during the benchmark", case.name).into());
    }
    let budget = case.block as f64 / case.rate;
    let over = times.iter().filter(|t| **t > budget).count();
    let mean = times.iter().sum::<f64>() / times.len() as f64;
    times.sort_by(f64::total_cmp);
    let q = |f: f64| times[((times.len() - 1) as f64 * f) as usize];
    Ok(Stats {
        blocks,
        mean,
        p50: q(0.50),
        p95: q(0.95),
        p99: q(0.99),
        p999: q(0.999),
        max: *times.last().unwrap(),
        over,
        capped: meter.capped_voices,
        steals: meter.steals,
    })
}

pub fn cpu_model() -> String {
    std::fs::read_to_string("/proc/cpuinfo")
        .ok()
        .and_then(|s| s.lines().find(|l| l.starts_with("model name")).and_then(|l| l.split(':').nth(1)).map(|m| m.trim().to_owned()))
        .or_else(|| std::env::var("PROCESSOR_IDENTIFIER").ok())
        .unwrap_or_else(|| "unknown CPU".into())
}

/// The machine's load average as the kernel reports it (Linux), or a note that it is not available.
fn load_average() -> String {
    std::fs::read_to_string("/proc/loadavg")
        .map(|s| s.split_whitespace().take(3).collect::<Vec<_>>().join(" "))
        .unwrap_or_else(|_| "not available".into())
}

/// The CPUs the scheduler may run this process on (Linux), as the kernel prints the list.
fn cpu_affinity() -> Option<String> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    status.lines().find_map(|l| l.strip_prefix("Cpus_allowed_list:")).map(|l| l.trim().to_owned())
}

pub fn os_description() -> String {
    let kernel = std::fs::read_to_string("/proc/sys/kernel/osrelease").map(|s| s.trim().to_owned()).unwrap_or_default();
    if kernel.is_empty() {
        std::env::consts::OS.to_owned()
    } else {
        format!("{} {kernel}", std::env::consts::OS)
    }
}

/// The worst admitted steady case: eight Thomas voices in Orbit, every tick
/// at the four-step cap (twelve sines per derivative evaluation... per step).
fn worst(rate: f64, block: usize, voices: usize, load: Load) -> Case {
    let what = match load {
        Load::Steady => "",
        Load::Automation => ", dense automation",
        Load::Steals => ", a steal every block",
        Load::Burst => ", 4096 events per block",
    };
    // C7 and up at Rate 4 is over Thomas's cap at every supported sample rate.
    Case { name: format!("Thomas Orbit, capped{what}"), rate, block, voices, patch: patch(Model::Thomas, Mode::Orbit, 4.0), key: 96, load }
}

fn cases() -> Vec<Case> {
    let mut v = Vec::new();
    // Every model and mode at the primary configuration, one and eight voices.
    for model in Model::ALL {
        for voices in [1usize, 8] {
            v.push(Case {
                name: format!("{} Orbit, capped (4 steps/tick)", model.name()),
                rate: 48_000.0,
                block: 256,
                voices,
                patch: patch(model, Mode::Orbit, 4.0),
                // Lorenz reaches its cap only from E7 up at Rate 4 (P·f·Rate > 3840).
                key: if model == Model::Lorenz { 100 } else { 72 },
                load: Load::Steady,
            });
            v.push(Case {
                name: format!("{} Orbit, low keys (1 step/tick)", model.name()),
                rate: 48_000.0,
                block: 256,
                voices,
                patch: patch(model, Mode::Orbit, 1.0),
                key: 24,
                load: Load::Steady,
            });
            v.push(Case {
                name: format!("{} Tuned", model.name()),
                rate: 48_000.0,
                block: 256,
                voices,
                patch: patch(model, Mode::Tuned, 1.0),
                key: 57,
                load: Load::Steady,
            });
        }
    }
    // The worst case across rates and block sizes.
    for (rate, block) in [(48_000.0, 1usize), (48_000.0, 16), (48_000.0, 64), (96_000.0, 256), (192_000.0, 256)] {
        for voices in [1usize, 8] {
            v.push(worst(rate, block, voices, Load::Steady));
        }
    }
    v.push(worst(48_000.0, 256, 8, Load::Automation));
    v.push(worst(48_000.0, 256, 8, Load::Steals));
    v.push(worst(48_000.0, 64, 8, Load::Steals));
    v
}

fn row(out: &mut String, case: &Case, s: &Stats) {
    let budget = case.block as f64 / case.rate;
    let pct = |t: f64| 100.0 * t / budget;
    let _ = writeln!(
        out,
        "| {} | {} | {} | {} | {} | {:.1} | {:.1} | {:.1} | {:.1} | {:.1} | {:.1} | {:.1} % | {:.1} % | {} of {} |",
        case.name,
        case.rate as u32 / 1000,
        case.block,
        case.voices,
        s.capped,
        s.mean * 1e6,
        s.p50 * 1e6,
        s.p95 * 1e6,
        s.p99 * 1e6,
        s.p999 * 1e6,
        s.max * 1e6,
        pct(s.p99),
        pct(s.max),
        s.over,
        s.blocks
    );
}

const HEADER: &str = "| Case | kHz | Block | Voices | Rate-limited voices | Mean µs | p50 µs | p95 µs | p99 µs | p99.9 µs | Max µs | p99 of deadline | Max of deadline | Blocks over deadline |\n|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|\n";

/// TDD §13 targets for the 48 kHz / 256-frame case, in seconds.
const TARGET_P99: f64 = 1.6e-3;
const TARGET_P999: f64 = 2.7e-3;

pub fn bench(args: &Args) -> Res<()> {
    let seconds: f64 = args.num("--seconds", 10.0)?;
    let target_minutes: f64 = args.num("--target-minutes", 0.0)?;
    // The target is defined over 10 minutes of audio (TDD §13): checked before anything runs.
    if args.flag("--enforce-target") && (target_minutes.is_nan() || target_minutes < 10.0) {
        return Err("--enforce-target needs --target-minutes 10 or more: the TDD §13 target is defined over 10 minutes".into());
    }
    let mut out = String::new();
    let _ = writeln!(out, "# Benchmark (TDD §13, AT-06 / AT-12)\n");
    let _ = writeln!(
        out,
        "`cargo xtask bench --seconds {seconds}{}`, Attractor {}.\n",
        if target_minutes > 0.0 { format!(" --target-minutes {target_minutes}") } else { String::new() },
        at_core::VERSION
    );
    let _ = writeln!(out, "* CPU: {} ({} logical cores)", cpu_model(), std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0));
    let _ = writeln!(out, "* OS: {}", os_description());
    if let Some(cpus) = cpu_affinity() {
        let _ = writeln!(out, "* CPUs this run was allowed on: {cpus}");
    }
    let load_at_start = load_average();
    let _ = writeln!(out, "* Load average of the machine when the run started (1, 5, 15 minutes): {load_at_start}");
    let _ = writeln!(
        out,
        "* Compiler: Rust {} (release profile: opt-level 3, thin LTO), target `{}`",
        env!("XTASK_RUSTC"),
        env!("XTASK_TARGET")
    );
    let _ = writeln!(
        out,
        "* Measured: wall-clock time of each `Engine::process` call plus the telemetry publish, on one thread at normal\n  priority, with telemetry on (as with an open editor). \"Capped\" cases play Orbit at Rate 4 on keys from C5: every\n  tick asks for more model time than the step budget allows and takes the full four RK4 steps, the hard per-tick\n  work bound. Thomas is the costliest model (three sines per derivative evaluation).\n* Blocks are processed back to back, faster than real time: the lengths are lengths of audio, not of the run, and\n  the caches stay warmer than they would between the callbacks of an audio device.\n"
    );
    let _ = writeln!(
        out,
        "This is a software measurement on a shared, virtualized development machine, not a real-time device test and not\nthe dedicated-hardware acceptance measurement TDD §13 asks for. A block that took longer than its deadline here\nwas usually pre-empted by the operating system; with an audio device it would be an xrun.\n"
    );
    out.push_str(HEADER);
    for case in cases() {
        let stats = run_case(&case, seconds)?;
        row(&mut out, &case, &stats);
        eprintln!(
            "{:44} {:3} kHz block {:4} voices {}: p99 {:7.1} µs",
            case.name,
            case.rate as u32 / 1000,
            case.block,
            case.voices,
            stats.p99 * 1e6
        );
    }
    let _ = writeln!(out, "\n## Adversarial event burst (not a real-time claim)\n");
    let _ = writeln!(
        out,
        "4096 events in every block is the admission limit. This row shows what such a block costs; nothing here claims\nthat a block like this meets an ordinary desktop deadline.\n"
    );
    out.push_str(HEADER);
    for block in [256usize, 4096] {
        let case = worst(48_000.0, block, 8, Load::Burst);
        let stats = run_case(&case, seconds.min(5.0))?;
        row(&mut out, &case, &stats);
        let _ = writeln!(out, "<!-- steals in the burst run: {} -->", stats.steals);
    }
    if let Some(package) = args.get("--package") {
        let clap = std::path::Path::new(package).join("Attractor.clap");
        let _ = writeln!(out, "\n## Through the real CLAP entry point of the packaged binary\n");
        let _ = writeln!(
            out,
            "`{}` loaded with `dlopen` and driven through `clap_entry` → factory → `process` (clack-host), 48 kHz, 256-frame\nblocks: the adapter's event translation, parameter publishing, meter and note-end handling are inside the timed\ncall. The editor is closed, so telemetry is off. The VST3 entry point was **not** timed (NOT RUN): its processing path\nis the same engine call behind a different event translation, and `abi-smoke` checks that its audio is bit-identical.\n",
            clap.display()
        );
        out.push_str(HEADER);
        for (model, mode, rate_param, key, load) in [
            (Model::Thomas, Mode::Orbit, 4.0, 72u8, Load::Steady),
            (Model::Thomas, Mode::Orbit, 4.0, 72, Load::Automation),
            (Model::Lorenz, Mode::Orbit, 4.0, 100, Load::Steady),
            (Model::Rossler, Mode::Tuned, 1.0, 57, Load::Steady),
        ] {
            let p = patch(model, mode, rate_param);
            let blocks = ((48_000.0 * seconds) as usize / 256).max(10);
            let mut times = crate::abi::time_clap(&clap, &p, key, 8, 48_000.0, 256, blocks, load == Load::Automation)?;
            let budget = 256.0 / 48_000.0;
            let over = times.iter().filter(|t| **t > budget).count();
            let mean = times.iter().sum::<f64>() / times.len() as f64;
            times.sort_by(f64::total_cmp);
            let q = |f: f64| times[((times.len() - 1) as f64 * f) as usize];
            let stats = Stats {
                blocks,
                mean,
                p50: q(0.50),
                p95: q(0.95),
                p99: q(0.99),
                p999: q(0.999),
                max: *times.last().unwrap(),
                over,
                capped: 0,
                steals: 0,
            };
            let name =
                format!("CLAP ABI: {} {}{}", model.name(), mode.name(), if load == Load::Automation { ", dense automation" } else { "" });
            let case = Case { name, rate: 48_000.0, block: 256, voices: 8, patch: p, key, load };
            row(&mut out, &case, &stats);
            eprintln!("{:44}  48 kHz block  256 voices 8: p99 {:7.1} µs", case.name, stats.p99 * 1e6);
        }
        let _ = writeln!(out, "\n(The rate-limited column is not read through the ABI and shows 0 in this table.)");
    }
    let mut target_met = None;
    if target_minutes > 0.0 {
        let case = worst(48_000.0, 256, 8, Load::Automation);
        let stats = run_case(&case, target_minutes * 60.0)?;
        let _ = writeln!(out, "\n## TDD §13 target case, {target_minutes} minutes of audio\n");
        let _ = writeln!(
            out,
            "Target (a design hypothesis of the TDD, for a dedicated machine): 48 kHz, 256-frame blocks (deadline 5.333 ms),\neight voices, worst admitted model and timing, automation, stereo, telemetry on: p99 ≤ 1.6 ms, p99.9 ≤ 2.7 ms,\nno block over the deadline.\n"
        );
        out.push_str(HEADER);
        row(&mut out, &case, &stats);
        let ok = stats.p99 <= TARGET_P99 && stats.p999 <= TARGET_P999 && stats.over == 0;
        target_met = Some(ok);
        let verdict = |good: bool| if good { "within the target" } else { "ABOVE the target on this machine" };
        let _ = writeln!(
            out,
            "\np99 is {:.3} ms ({}); p99.9 is {:.3} ms ({}); {} of {} blocks exceeded the 5.333 ms deadline ({}).",
            stats.p99 * 1e3,
            verdict(stats.p99 <= TARGET_P99),
            stats.p999 * 1e3,
            verdict(stats.p999 <= TARGET_P999),
            stats.over,
            stats.blocks,
            verdict(stats.over == 0)
        );
    }
    let _ = writeln!(
        out,
        "\nLoad average when the run ended: {}. Other work on the machine during a run shows up in the upper percentiles and in\nthe count of blocks over the deadline; a run with a load average well above 1 is not a measurement of the plugin alone.",
        load_average()
    );
    match args.get("--out") {
        Some(path) => {
            std::fs::write(path, &out)?;
            println!("wrote {path}");
        }
        None => print!("{out}"),
    }
    if args.flag("--enforce-target") {
        match target_met {
            Some(true) => {}
            Some(false) => return Err("the TDD §13 target was not met in this run (see the report)".into()),
            None => return Err("--enforce-target needs --target-minutes".into()),
        }
    }
    Ok(())
}

fn rss_kib() -> Option<u64> {
    let statm = std::fs::read_to_string("/proc/self/statm").ok()?;
    let pages: u64 = statm.split_whitespace().nth(1)?.parse().ok()?;
    Some(pages * 4)
}

fn random_event(rng: &mut Rng) -> EventKind {
    let channel = rng.below(16) as u8;
    let key = 20 + rng.below(90) as u8;
    let origin = if rng.below(2) == 0 { Origin::Midi } else { Origin::Native };
    match rng.below(20) {
        0..=7 => EventKind::NoteOn {
            origin,
            channel,
            key,
            note_id: if origin == Origin::Midi || rng.below(2) == 0 { -1 } else { rng.below(256) as i32 },
            velocity: rng.unit() as f32,
        },
        8..=12 => EventKind::NoteOff { origin, addr: NoteAddr { channel: channel as i16, key: key as i16, note_id: -1 } },
        13 => EventKind::Sustain { channel, down: rng.below(2) == 0 },
        14 => EventKind::PitchBend { channel, value: rng.range(-1.0, 1.0) as f32 },
        15 => match rng.below(4) {
            0 => EventKind::AllNotesOff { channel },
            1 => EventKind::AllSoundOff { channel },
            2 => EventKind::ResetControllers { channel },
            _ => EventKind::NoteChoke { addr: NoteAddr { channel: -1, key: key as i16, note_id: -1 } },
        },
        _ => {
            let d = &DESCRIPTORS[rng.below(DESCRIPTORS.len() as u64) as usize];
            EventKind::Param { id: d.id, plain: d.to_plain(rng.unit()) }
        }
    }
}

/// Runs the engine for `--minutes` of wall-clock time under random
/// admissible input, in blocks of varying size at varying sample rates,
/// and checks every block: finite, at or below the ceiling, no faults, no
/// rejected calls, bounded voices, and (Linux) no growth of the resident
/// set after warm-up.
pub fn soak(args: &Args) -> Res<()> {
    let minutes: f64 = args.num("--minutes", 30.0)?;
    let mut log = String::new();
    let result = run_soak(minutes, &mut log);
    if let Err(e) = &result {
        // A failed run replaces an earlier log too: a stale pass must not stay behind.
        let line = format!("SOAK FAILED: {e}");
        println!("{line}");
        log.push_str(&line);
        log.push('\n');
    }
    if let Some(path) = args.get("--log") {
        std::fs::write(path, &log)?;
    }
    result
}

fn run_soak(minutes: f64, log: &mut String) -> Res<()> {
    if !(minutes.is_finite() && minutes > 0.0) {
        return Err("--minutes must be a positive number: nothing would be run".into());
    }
    let deadline = Instant::now() + Duration::from_secs_f64(minutes * 60.0);
    let mut say = |line: String| {
        println!("{line}");
        log.push_str(&line);
        log.push('\n');
    };
    say(format!("soak: {minutes} minutes, Attractor {}, {} on {}", at_core::VERSION, cpu_model(), os_description()));
    let mut rng = Rng(2026);
    let rates = [32_000.0, 44_100.0, 48_000.0, 88_200.0, 96_000.0, 176_400.0, 192_000.0];
    let sizes = [1usize, 7, 64, 127, 256, 511, 1024, 4096, 8192];
    let (mut blocks, mut frames, mut peak, mut pre_peak) = (0u64, 0u64, 0.0f32, 0.0f32);
    let (mut steals, mut protection, mut capped_blocks, mut most_voices, mut rounds) = (0u64, 0u64, 0u64, 0u32, 0u32);
    let mut warm_rss = None;
    let mut next_report = Instant::now() + Duration::from_secs(300);
    let telemetry = Telemetry::default();
    telemetry.set_enabled(true);
    while Instant::now() < deadline {
        let rate = rates[rounds as usize % rates.len()];
        // A random patch from the whole admitted range, then random events on top.
        let mut patch = ParamValues::default();
        for d in DESCRIPTORS.iter() {
            patch.set(d.id, d.to_plain(rng.unit()));
        }
        // Every third round plays at full polyphony from the start.
        let mut engine = Engine::new(PrepareSpec { sample_rate: rate, max_block: 8192 }, &patch)?;
        let mut events = EventBuffer::new();
        let (mut l, mut r) = (vec![0.0f32; 8192], vec![0.0f32; 8192]);
        let round_end = (Instant::now() + Duration::from_secs(20)).min(deadline);
        let mut first = true;
        while Instant::now() < round_end {
            let n = sizes[rng.below(sizes.len() as u64) as usize];
            events.clear();
            if std::mem::take(&mut first) && rounds % 3 == 0 {
                for k in 0..8 {
                    events.push(0, note_on(30 + 9 * k, k as i32));
                }
            }
            let count = rng.below(48) as usize;
            let mut offsets: Vec<u32> = (0..count).map(|_| rng.below(n as u64) as u32).collect();
            offsets.sort();
            for at in offsets {
                events.push(at, random_event(&mut rng));
            }
            let status = engine.process(&events, &mut l[..n], &mut r[..n]);
            telemetry.publish(&engine);
            for i in 0..n {
                if !(l[i].is_finite() && r[i].is_finite()) || l[i].abs() > CEILING || r[i].abs() > CEILING {
                    return Err(format!("soak: block {blocks}: sample {} / {} violates the output bound", l[i], r[i]).into());
                }
            }
            let m = engine.take_meter();
            if status.rejected
                || m.solver_faults != 0
                || m.output_faults != 0
                || m.rejected_calls != 0
                || m.malformed_events != 0
                || m.ledger_overflows != 0
                || m.voices > 8
                || m.residuals > 16
            {
                return Err(format!("soak: block {blocks}: invariant violated: {m:?}").into());
            }
            engine.drain_note_ends(|_| true);
            telemetry.drain_trajectory(|_| {});
            telemetry.drain_scope(|_, _| {});
            peak = peak.max(m.peak_l).max(m.peak_r);
            pre_peak = pre_peak.max(m.pre_peak);
            capped_blocks += u64::from(m.capped_voices > 0);
            most_voices = most_voices.max(m.voices);
            blocks += 1;
            frames += n as u64;
        }
        let m = engine.take_meter();
        steals += m.steals as u64;
        protection += m.protection as u64;
        rounds += 1;
        if rounds == 3 {
            warm_rss = rss_kib();
        }
        if Instant::now() >= next_report {
            next_report += Duration::from_secs(300);
            say(format!(
                "  {rounds} rounds, {blocks} blocks, {:.1} hours of audio, peak {peak:.4}, resident set {}",
                frames as f64 / 48_000.0 / 3600.0,
                rss_kib().map_or_else(|| "not available".to_owned(), |kib| format!("{kib} KiB"))
            ));
        }
    }
    // Growth is measured from the end of round 3 to the end of the run: only
    // when at least one round ran after warm-up.
    let growth = match (warm_rss, rss_kib()) {
        (Some(a), Some(b)) if rounds > 3 => Some(b as i64 - a as i64),
        _ => None,
    };
    say(format!(
        "soak finished: {rounds} engine instances, {blocks} blocks, {frames} frames, largest output peak {peak:.4} (ceiling {CEILING}), largest pre-ceiling peak {pre_peak:.3}, {protection} frames above the ceiling's knee, {steals} steals, {capped_blocks} blocks with a rate-limited voice, up to {most_voices} voices"
    ));
    if blocks == 0 {
        return Err("no block was processed: nothing was checked".into());
    }
    say(match growth {
        Some(g) => format!("resident set growth after warm-up: {g} KiB"),
        None if rounds <= 3 => "resident set growth: NOT CHECKED, no round ran after the three 20-second rounds of warm-up".to_owned(),
        None => "resident set growth: NOT CHECKED, the resident set size is not available on this system".to_owned(),
    });
    if let Some(g) = growth {
        if g > 16 * 1024 {
            return Err(format!("the resident set grew by {g} KiB after warm-up").into());
        }
    }
    say("no invariant violation: every sample finite and at or below the ceiling, solver faults 0, rejected calls 0, no overflow counters"
        .to_owned());
    Ok(())
}
