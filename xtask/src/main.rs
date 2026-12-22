//! Attractor developer tools.
//!
//! ```text
//! cargo xtask render   --preset "Spiral Bass" --input chord --seconds 12 --out spiral.wav
//!                      [--rate 48000] [--seed N] [--param key=value ...]
//! cargo xtask listen   --out artifacts/listening [--manifest docs/verification/listening-manifest.md]
//! cargo xtask survey   [--preset NAME] [--input note,chord] [--param key=value ...]   (measurements only)
//! cargo xtask bench    [--seconds 10] [--package dist/<package>] [--target-minutes 10 [--enforce-target]] [--out docs/verification/bench.md]
//! cargo xtask soak     --minutes 30 [--log docs/verification/logs/soak.txt]
//! cargo xtask package  [--target x86_64-pc-windows-gnu] [--out dist]
//! cargo xtask install  --from dist/<package> [--clap-dir DIR] [--vst3-dir DIR] [--force]
//! cargo xtask abi-smoke --package dist/<package> [--expect-version X.Y.Z]
//!                      (or --clap <file> and/or --vst3 <bundle-or-file>; exit codes in xtask/src/abi.rs)
//! ```
//!
//! Everything here renders the production engine or loads the real plugin
//! binaries; nothing is simulated and nothing opens an audio device.

mod abi;
mod bench;
mod listen;
mod package;
mod scenario;

use at_core::analysis::Stereo;
use at_core::params::{ParamId, ParamValues};
use at_core::presets;
use std::path::{Path, PathBuf};

pub type Res<T> = Result<T, Box<dyn std::error::Error>>;

/// Minimal `--key value` argument reader.
pub struct Args(Vec<String>);

impl Args {
    pub fn get(&self, key: &str) -> Option<&str> {
        self.0.iter().position(|a| a == key).and_then(|i| self.0.get(i + 1)).map(|s| s.as_str())
    }
    pub fn all(&self, key: &str) -> Vec<&str> {
        self.0.iter().enumerate().filter(|(_, a)| *a == key).filter_map(|(i, _)| self.0.get(i + 1)).map(|s| s.as_str()).collect()
    }
    pub fn flag(&self, key: &str) -> bool {
        self.0.iter().any(|a| a == key)
    }
    pub fn num<T: std::str::FromStr>(&self, key: &str, default: T) -> Res<T> {
        match self.get(key) {
            Some(v) => v.parse().map_err(|_| format!("{key}: `{v}` is not a valid number").into()),
            None => Ok(default),
        }
    }
}

/// Repository root (the directory that holds the workspace manifest).
pub fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("xtask lives in the workspace").to_path_buf()
}

/// Writes a 32-bit float stereo WAV exactly as rendered (no normalization,
/// no dither, no gain).
pub fn write_wav(path: &Path, audio: &Stereo, sample_rate: u32) -> Res<()> {
    if let Some(dir) = path.parent() {
        if !dir.as_os_str().is_empty() {
            std::fs::create_dir_all(dir)?;
        }
    }
    let spec = hound::WavSpec { channels: 2, sample_rate, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
    let mut w = hound::WavWriter::create(path, spec)?;
    for (l, r) in audio.l.iter().zip(audio.r.iter()) {
        w.write_sample(*l)?;
        w.write_sample(*r)?;
    }
    w.finalize()?;
    Ok(())
}

/// The patch a command line asks for: a factory preset (default: the
/// default patch) with `--param key=value` overrides in plain units and an
/// optional `--seed`.
pub fn values_from(args: &Args) -> Res<ParamValues> {
    let v = match args.get("--preset") {
        Some(name) => {
            presets::find(name).ok_or_else(|| format!("unknown preset `{name}` (see `cargo xtask listen` for the list)"))?.values()
        }
        None => ParamValues::default(),
    };
    with_overrides(v, args)
}

/// Applies `--param key=value` and `--seed` to a patch.
pub fn with_overrides(mut v: ParamValues, args: &Args) -> Res<ParamValues> {
    let mut pairs: Vec<(String, String)> = Vec::new();
    for kv in args.all("--param") {
        let (k, val) = kv.split_once('=').ok_or("--param expects key=value (plain units)")?;
        pairs.push((k.to_owned(), val.to_owned()));
    }
    if let Some(seed) = args.get("--seed") {
        pairs.push(("seed".to_owned(), seed.to_owned()));
    }
    for (k, val) in pairs {
        let id = ParamId::from_key(&k).ok_or_else(|| format!("unknown parameter key `{k}`"))?;
        let plain: f64 = val.parse().map_err(|_| format!("--param {k}: `{val}` is not a number"))?;
        if !id.desc().is_valid_plain(plain) {
            return Err(format!("--param {k}={val} is not a valid value ({} … {})", id.desc().min, id.desc().max).into());
        }
        v.set(id, plain);
    }
    Ok(v)
}

fn render(args: &Args) -> Res<()> {
    let rate: f64 = args.num("--rate", 48_000.0)?;
    let seconds: f64 = args.num("--seconds", 10.0)?;
    let values = values_from(args)?;
    let name = args.get("--input").unwrap_or("chord");
    let scenario = scenario::build(name, rate, seconds)?;
    let rendered = scenario::render(&values, rate, &scenario)?;
    let out = PathBuf::from(args.get("--out").unwrap_or("render.wav"));
    write_wav(&out, &rendered.audio, rate as u32)?;
    let m = &rendered.meter;
    println!(
        "wrote {} ({:.2} s at {} Hz, scenario `{name}`: {}; keys up at {:.2} s; peak {:.4}, rms {:.4}, ends in silence: {}; solver faults {}, protection frames {}, rate-limited blocks {}/{})",
        out.display(),
        rendered.audio.len() as f64 / rate,
        rate,
        scenario.description,
        scenario.released_at as f64 / rate,
        rendered.audio.peak(),
        rendered.audio.rms(),
        rendered.ended,
        m.solver_faults,
        m.protection,
        rendered.capped_blocks,
        rendered.blocks,
    );
    if m.solver_faults != 0 || m.output_faults != 0 {
        return Err("the engine reported a fault during an offline render".into());
    }
    Ok(())
}

/// Development aid: measures every factory preset on a few scenarios and
/// prints one line each. `cargo xtask listen` writes the same numbers into
/// the listening manifest.
fn survey(args: &Args) -> Res<()> {
    let rate: f64 = args.num("--rate", 48_000.0)?;
    let seconds: f64 = args.num("--seconds", 6.0)?;
    let inputs: Vec<&str> = match args.get("--input") {
        Some(list) => list.split(',').collect(),
        None => vec!["c2", "note", "a4", "high", "chord"],
    };
    println!(
        "{:<20} {:<6} {:>7} {:>7} {:>6} {:>6} {:>8} {:>8} {:>6} {:>6} {:>6} {:>6} {:>6} {:>5} {:>5} {:>5}",
        "preset",
        "input",
        "rms dB",
        "dB(A)",
        ">40Hz",
        "peak",
        "dom Hz",
        "cent Hz",
        "share",
        "flat",
        "cMove",
        "lMove",
        "corr",
        "prot",
        "cap%",
        "flt"
    );
    for preset in presets::FACTORY.iter().filter(|p| args.get("--preset").is_none_or(|n| n == p.name)) {
        for input in &inputs {
            let scenario = scenario::build(input, rate, seconds)?;
            let r = scenario::render(&with_overrides(preset.values(), args)?, rate, &scenario)?;
            // Measure the held part only, after the attack.
            let (from, to) = ((0.25 * scenario.released_at as f64) as usize, scenario.released_at as usize);
            let held = Stereo { l: r.audio.l[from..to].to_vec(), r: r.audio.r[from..to].to_vec() };
            let f = at_core::analysis::features(&held, rate, 8192);
            println!(
                "{:<20} {:<6} {:>7.1} {:>7.1} {:>6.2} {:>6.3} {:>8.1} {:>8.1} {:>6.3} {:>6.3} {:>6.3} {:>6.2} {:>6.3} {:>5} {:>5.0} {:>5}",
                preset.name,
                input,
                f.rms_db,
                f.a_weighted_db,
                f.audible_share,
                r.audio.peak(),
                f.dominant_hz,
                f.centroid_hz,
                f.dominant_share,
                f.flatness,
                f.centroid_motion,
                f.level_motion_db,
                f.correlation,
                r.meter.protection,
                100.0 * r.capped_blocks as f64 / r.blocks.max(1) as f64,
                r.meter.solver_faults,
            );
        }
    }
    Ok(())
}

fn usage() {
    eprintln!("usage: cargo xtask <render|listen|survey|bench|soak|package|install|abi-smoke> [options]\nsee xtask/src/main.rs for the options of each command");
}

fn main() {
    let mut argv: Vec<String> = std::env::args().skip(1).collect();
    if argv.is_empty() {
        usage();
        std::process::exit(2);
    }
    let cmd = argv.remove(0);
    let args = Args(argv);
    let result = match cmd.as_str() {
        "render" => render(&args),
        "survey" => survey(&args),
        "listen" => listen::run(&args),
        "bench" => bench::bench(&args),
        "soak" => bench::soak(&args),
        "package" => package::package(&args),
        "install" => package::install(&args),
        "abi-smoke" => abi::run(&args),
        _ => {
            usage();
            std::process::exit(2);
        }
    };
    if let Err(e) = result {
        eprintln!("xtask {cmd}: {e}");
        std::process::exit(1);
    }
}
