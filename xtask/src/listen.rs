//! The listening set: every factory preset on a single note, a chord and a
//! tour of the keyboard, plus drones, sweeps, bends, pedal, steals, a seeded
//! replay and an equilibrium diagnostic, rendered by the production engine
//! at 48 kHz, with a manifest of patches, timelines, levels, spectral
//! measures and hashes.
//!
//! The files are for people to listen to. The numbers in the manifest say
//! that the files are finite, bounded and different from each other; they
//! say nothing about whether the instrument sounds good.

use crate::scenario::{self, Scenario};
use crate::{write_wav, Args, Res};
use at_core::analysis::{db, features, hann, spectrum, Features, Stereo};
use at_core::params::{ParamId as P, ParamValues, DESCRIPTORS};
use at_core::presets::FACTORY;
use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

const RATE: f64 = 48_000.0;
/// Octave bands of the spectral profile: centre frequencies in hertz.
const BANDS: [f64; 10] = [31.5, 63.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0];
/// Time slices of the level profile.
const SLICES: usize = 8;

/// Measurements of one rendered file.
pub struct Measured {
    pub seconds: f64,
    pub peak_db: f64,
    pub rms_db: f64,
    /// Side energy relative to mid energy, in dB (-120 for mono).
    pub width_db: f64,
    /// Energy per octave band relative to the total, in dB (floored at -80).
    pub bands: [f64; 10],
    /// RMS per eighth of the file relative to the loudest eighth, in dB (floored at -80).
    pub slices: [f64; SLICES],
    /// Tone and motion of the part where keys are held (after its first quarter).
    pub held: Features,
}

pub fn measure(audio: &Stereo, released_at: usize) -> Measured {
    let mono = audio.mono();
    let n = 1 << 14;
    let window = hann(n);
    let mut power = vec![0.0f64; n / 2 + 1];
    let mut start = 0;
    while start + n <= mono.len() {
        for (p, v) in power.iter_mut().zip(spectrum(&mono[start..start + n], &window)) {
            *p += v * v;
        }
        start += n / 2;
    }
    let bin = RATE / n as f64;
    let total: f64 = power.iter().skip(1).sum::<f64>().max(1e-30);
    let mut bands = [-80.0; 10];
    for (b, centre) in BANDS.iter().enumerate() {
        let (lo, hi) = (centre / 2f64.sqrt(), centre * 2f64.sqrt());
        let e: f64 = power.iter().enumerate().filter(|(k, _)| (*k as f64 * bin) >= lo && (*k as f64 * bin) < hi).map(|(_, p)| *p).sum();
        bands[b] = (10.0 * (e / total).max(1e-8).log10()).max(-80.0);
    }
    let side: f64 = audio.l.iter().zip(audio.r.iter()).map(|(a, b)| ((a - b) as f64 * 0.5).powi(2)).sum();
    let mid: f64 = mono.iter().map(|v| v * v).sum::<f64>().max(1e-30);
    let mut slices = [-80.0; SLICES];
    let len = (mono.len() / SLICES).max(1);
    let rms: Vec<f64> = (0..SLICES)
        .map(|i| {
            let part = &mono[(i * len).min(mono.len())..((i + 1) * len).min(mono.len())];
            (part.iter().map(|v| v * v).sum::<f64>() / part.len().max(1) as f64).sqrt()
        })
        .collect();
    let loudest = rms.iter().cloned().fold(1e-30, f64::max);
    for i in 0..SLICES {
        slices[i] = db(rms[i] / loudest).max(-80.0);
    }
    let to = released_at.min(audio.len());
    let from = to / 4;
    let held = Stereo { l: audio.l[from..to].to_vec(), r: audio.r[from..to].to_vec() };
    Measured {
        seconds: audio.len() as f64 / RATE,
        peak_db: db(audio.peak() as f64),
        rms_db: db(audio.rms()),
        width_db: if side == 0.0 { -120.0 } else { (10.0 * (side / mid).log10()).max(-120.0) },
        bands,
        slices,
        held: features(&held, RATE, 8192),
    }
}

/// How different two renders are: the RMS difference, in dB, of their
/// ten octave-band levels, their eight time-slice levels, their stereo
/// width and the share of power away from the strongest line (the measure
/// that tells one phase-modulated sine from another). Zero for identical
/// files.
pub fn distance(a: &Measured, b: &Measured) -> f64 {
    let spectral: f64 = a.bands.iter().zip(b.bands.iter()).map(|(x, y)| (x - y).powi(2)).sum();
    let temporal: f64 = a.slices.iter().zip(b.slices.iter()).map(|(x, y)| (x - y).powi(2)).sum();
    let width = (a.width_db.max(-60.0) - b.width_db.max(-60.0)).powi(2);
    let away = |m: &Measured| (10.0 * (1.0 - m.held.dominant_share).max(1e-6).log10()).max(-60.0);
    let sidebands = (away(a) - away(b)).powi(2);
    ((spectral + temporal + width + sidebands) / (a.bands.len() + a.slices.len() + 2) as f64).sqrt()
}

fn sha256(path: &Path) -> Res<String> {
    Ok(Sha256::digest(std::fs::read(path)?).iter().map(|b| format!("{b:02x}")).collect())
}

fn file_name(preset: &str, tag: &str) -> String {
    let slug: String = preset.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    format!("{}--{tag}.wav", slug.trim_matches('-').replace("--", "-"))
}

fn patch_text(v: &ParamValues) -> String {
    DESCRIPTORS.iter().map(|d| format!("{}={}", d.key, v.get(d.id))).collect::<Vec<_>>().join(" ")
}

/// The commit the tool was run from, with `-dirty` if the tree had changes.
fn commit() -> String {
    let run = |args: &[&str]| {
        std::process::Command::new("git").args(args).current_dir(crate::root()).output().ok().filter(|o| o.status.success())
    };
    let Some(head) = run(&["rev-parse", "HEAD"]) else { return "unknown".into() };
    let dirty = run(&["status", "--porcelain"]).is_some_and(|o| !o.stdout.is_empty());
    format!("{}{}", String::from_utf8_lossy(&head.stdout).trim(), if dirty { "-dirty" } else { "" })
}

struct Entry {
    file: String,
    preset: String,
    scenario: String,
    description: String,
    values: ParamValues,
    measured: Measured,
    hash: String,
    steals: u32,
    protection: u32,
    solver_faults: u32,
    capped_blocks: usize,
    blocks: usize,
    events: Vec<String>,
}

fn render_one(out: &Path, preset: &str, tag: &str, values: &ParamValues, scenario: &Scenario) -> Res<Entry> {
    let rendered = scenario::render(values, RATE, scenario)?;
    if !rendered.ended {
        return Err(format!("{preset} / {}: the release did not end", scenario.name).into());
    }
    if rendered.audio.peak() > at_core::engine::CEILING {
        return Err(format!("{preset} / {}: output above the ceiling", scenario.name).into());
    }
    if rendered.meter.solver_faults != 0 || rendered.meter.output_faults != 0 {
        return Err(format!("{preset} / {}: the engine reported a fault", scenario.name).into());
    }
    let file = file_name(preset, tag);
    let path = out.join(&file);
    write_wav(&path, &rendered.audio, RATE as u32)?;
    let mut timeline = scenario.timeline.clone();
    Ok(Entry {
        hash: sha256(&path)?,
        file,
        preset: preset.to_owned(),
        scenario: scenario.name.clone(),
        description: scenario.description.clone(),
        values: *values,
        measured: measure(&rendered.audio, scenario.released_at as usize),
        steals: rendered.meter.steals,
        protection: rendered.meter.protection,
        solver_faults: rendered.meter.solver_faults,
        capped_blocks: rendered.capped_blocks,
        blocks: rendered.blocks,
        events: timeline.events().iter().map(|(at, kind)| format!("{at}: {kind:?}")).collect(),
    })
}

/// The scenarios rendered for every factory preset, and their nominal lengths in seconds.
const PER_PRESET: [(&str, f64); 3] = [("note", 6.0), ("chord", 10.0), ("tour", 14.0)];
/// Extra cases: scenario, preset, seconds.
const EXTRA: [(&str, &str, f64); 13] = [
    ("middrone", "Edge of Order", 40.0),
    ("drone", "Slow Collapse", 40.0),
    ("drone", "Pendular Veil", 30.0),
    ("sweep", "Folded Signal", 15.0),
    ("sweep", "Butterfly Engine", 15.0),
    ("sweep", "Symmetry Break", 15.0),
    ("sweep", "Spiral Bass", 15.0),
    ("bend", "Tidal Lead", 8.0),
    ("pedal", "Cyclic Glass", 10.0),
    ("steal", "Period Doubling", 6.0),
    ("velocity", "Alien Reed", 8.0),
    ("octaves", "Folded Signal", 12.0),
    ("octaves", "Magnetic Growl", 12.0),
];

/// Not a factory preset: Lorenz in Orbit at Dynamics 0 (ρ = 20), where the
/// system comes to rest. Rendered so the documented "a held note can fall
/// silent" behaviour can be heard and measured.
pub fn equilibrium_diagnostic() -> ParamValues {
    ParamValues::default().with(P::Model, 0.0).with(P::Mode, 0.0).with(P::Dynamics, 0.0).with(P::Sustain, 1.0).with(P::OutputDb, 6.0)
}

/// Smallest accepted distance between two factory presets on the tour scenario.
pub const MIN_PRESET_DISTANCE_DB: f64 = 2.0;

pub fn run(args: &Args) -> Res<()> {
    let out = PathBuf::from(args.get("--out").unwrap_or("artifacts/listening"));
    std::fs::create_dir_all(&out)?;
    let mut entries = Vec::new();
    for preset in FACTORY.iter() {
        for (name, seconds) in PER_PRESET {
            entries.push(render_one(&out, preset.name, name, &preset.values(), &scenario::build(name, RATE, seconds)?)?);
        }
    }
    for (name, preset, seconds) in EXTRA {
        let p = at_core::presets::find(preset).ok_or("unknown preset in the extra cases")?;
        entries.push(render_one(&out, p.name, name, &p.values(), &scenario::build(name, RATE, seconds)?)?);
    }
    // The schema's default patch: what a new instance plays.
    for (name, seconds) in [("note", 6.0), ("chord", 10.0)] {
        entries.push(render_one(&out, "Default patch", name, &ParamValues::default(), &scenario::build(name, RATE, seconds)?)?);
    }
    entries.push(render_one(&out, "Equilibrium (diagnostic)", "note", &equilibrium_diagnostic(), &scenario::build("note", RATE, 20.0)?)?);
    // Seeded replay: the same patch and events twice, then with another seed.
    let strikes = at_core::presets::find("Event Disturbance").ok_or("Event Disturbance is a factory preset")?.values();
    let repeat = scenario::build("repeat", RATE, 8.0)?;
    let first = render_one(&out, "Event Disturbance", "repeat-seed-404", &strikes, &repeat)?;
    let again = render_one(&out, "Event Disturbance", "repeat-seed-404-again", &strikes, &repeat)?;
    let other = render_one(&out, "Event Disturbance", "repeat-seed-405", &strikes.with(P::Seed, 405.0), &repeat)?;
    let replay = (first.hash == again.hash, first.hash != other.hash);
    if !replay.0 {
        return Err("the same seed and events gave two different files".into());
    }
    entries.extend([first, again, other]);

    // How different the presets are from each other, on the same tour of the keyboard.
    let tours: Vec<&Entry> = entries.iter().filter(|e| e.scenario == "tour").collect();
    let mut closest = (f64::MAX, "", "");
    let mut matrix = String::new();
    for a in tours.iter() {
        let mut nearest = (f64::MAX, "");
        for b in tours.iter() {
            if a.preset != b.preset {
                let d = distance(&a.measured, &b.measured);
                if d < nearest.0 {
                    nearest = (d, &b.preset);
                }
                if d < closest.0 {
                    closest = (d, &a.preset, &b.preset);
                }
            }
        }
        let _ = writeln!(matrix, "| {} | {} | {:.1} |", a.preset, nearest.1, nearest.0);
    }

    let commit = commit();
    let mut m = String::new();
    let _ = writeln!(m, "# Listening set\n");
    let _ = writeln!(
        m,
        "Generated by `cargo xtask listen --out {}` with the production engine (Attractor {}, commit `{commit}`, target `{}`),\n{} Hz, 32-bit float stereo, dry, no normalization. Every file runs until the engine is idle, so it ends in exact silence.\n`manifest.json` next to the files holds the same data with every event of every timeline.\n",
        out.display(),
        at_core::VERSION,
        env!("XTASK_TARGET"),
        RATE
    );
    let _ = writeln!(
        m,
        "**These numbers are not a listening result.** They show that each file is finite, below the ceiling and measurably\ndifferent from the others. Nobody has auditioned these files yet: whether the instrument is musical is for a person to\njudge (gate AT-15, the checklist at the end). The preset descriptions state design intent and measured behaviour,\nnot a listening impression.\n"
    );
    let _ = writeln!(m, "## Files\n");
    let _ = writeln!(
        m,
        "Held part: from a quarter of the way to the key-up until the key-up. *Held dB(A)* is its level with the spectrum\nA-weighted and *above 40 Hz* the share of its power there: plain RMS counts energy below the range of hearing, these\ndo not. *Strongest line* is the frequency of the strongest\nspectral line there and *share* the part of the power within 1.5 % of it; *tone motion* is the standard deviation of the\nshort-time spectral centroid over its mean. *Protection* counts output frames above the ceiling's knee; *capped* is the\nshare of 512-frame blocks in which a voice's flow was rate-limited.\n"
    );
    let _ = writeln!(
        m,
        "| File | Preset | Scenario | Length | Peak | RMS | Held RMS | Held dB(A) | Above 40 Hz | Strongest line | Share | Centroid | Tone motion | Width | Protection | Capped | Steals | SHA-256 |"
    );
    let _ = writeln!(m, "|---|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|");
    for e in entries.iter() {
        let h = &e.measured.held;
        let _ = writeln!(
            m,
            "| `{}` | {} | {} | {:.2} s | {:.1} dBFS | {:.1} dBFS | {:.1} dBFS | {:.1} | {:.0} % | {:.1} Hz | {:.2} | {:.0} Hz | {:.3} | {} | {} | {:.0} % | {} | `{}` |",
            e.file,
            e.preset,
            e.scenario,
            e.measured.seconds,
            e.measured.peak_db,
            e.measured.rms_db,
            h.rms_db,
            h.a_weighted_db,
            100.0 * h.audible_share,
            h.dominant_hz,
            h.dominant_share,
            h.centroid_hz,
            h.centroid_motion,
            if e.measured.width_db <= -119.0 { "mono".to_owned() } else { format!("{:.1} dB", e.measured.width_db) },
            e.protection,
            100.0 * e.capped_blocks as f64 / e.blocks.max(1) as f64,
            e.steals,
            e.hash
        );
    }
    let _ = writeln!(m, "\n## Scenarios (event timelines)\n");
    let mut seen = Vec::new();
    for e in entries.iter() {
        if !seen.contains(&e.scenario) {
            seen.push(e.scenario.clone());
            let _ = writeln!(
                m,
                "* **{}** ({} events): {}. Keys and pedals are up at 60 % of the nominal length (90 % for the drones); the rest is the patch's release.",
                e.scenario,
                e.events.len(),
                e.description
            );
        }
    }
    let _ = writeln!(m, "\n## Patches (plain values, schema order)\n");
    for p in FACTORY.iter() {
        let _ = writeln!(m, "* **{}**: {}\n  `{}`", p.name, p.description, patch_text(&p.values()));
    }
    let _ =
        writeln!(m, "* **Default patch**: the schema's defaults, what a new instance plays.\n  `{}`", patch_text(&ParamValues::default()));
    let _ = writeln!(
        m,
        "* **Equilibrium (diagnostic)**: not a factory preset. Lorenz, Orbit, Dynamics 0 (ρ = 20): the system spirals into a fixed\n  point and the held note falls silent. This is the documented behaviour, not a fault.\n  `{}`",
        patch_text(&equilibrium_diagnostic())
    );
    let _ = writeln!(m, "\n## Seeded replay\n");
    let _ = writeln!(
        m,
        "`event-disturbance--repeat-seed-404.wav` and `…-again.wav` are the same patch and events rendered twice: identical\nSHA-256 ({}). `…-seed-405.wav` is the same with Seed 405: a different file ({}). Within one file the six strikes of\nthe same key differ from each other: each note starts on its own warm state.",
        if replay.0 { "verified" } else { "FAILED" },
        if replay.1 { "verified" } else { "NOT different" }
    );
    let _ = writeln!(m, "\n## How different the presets are\n");
    let _ = writeln!(
        m,
        "Distance between two presets playing the same tour of the keyboard: the RMS difference, in dB, of their ten\noctave-band levels, eight time-slice levels, stereo width and the share of power away from the strongest line. 0 would\nbe identical files.\n"
    );
    let _ = writeln!(m, "| Preset | Nearest other preset | Distance (dB) |\n|---|---|---:|");
    m.push_str(&matrix);
    let _ = writeln!(
        m,
        "\nClosest pair overall: **{}** and **{}**, {:.1} dB apart (minimum accepted: {MIN_PRESET_DISTANCE_DB} dB).",
        closest.1, closest.2, closest.0
    );
    let _ = writeln!(m, "\n## What a person has to judge (gate AT-15, not done by this tool)\n");
    for line in [
        "Are the three systems discernible by ear (compare the three Orbit files of one scenario, then the Tuned ones)?",
        "Is Tuned useful for melody and chords, and is its timbre change with Influence enough? (Measured: most of the power stays at the carrier. See ADR 0003.)",
        "Is Orbit interesting at low rates (`edge-of-order--middrone.wav`) and playable where its descriptions say it is?",
        "Do the sweep, bend and velocity files change smoothly, with no clicks or zipper noise?",
        "Does the steal file thump more than is acceptable? Are levels predictable from preset to preset?",
        "Is the stereo image of the wide patches pleasant, and mono-compatible enough?",
        "Routed into Event Horizon in a host, does the pair make musical sense?",
    ] {
        let _ = writeln!(m, "- [ ] {line}");
    }
    std::fs::write(out.join("manifest.md"), &m)?;
    let json: Vec<serde_json::Value> = entries
        .iter()
        .map(|e| {
            serde_json::json!({
                "file": e.file,
                "preset": e.preset,
                "scenario": e.scenario,
                "description": e.description,
                "attractor_version": at_core::VERSION,
                "commit": commit,
                "target": env!("XTASK_TARGET"),
                "sample_rate": RATE,
                "internal_rate": 2.0 * RATE,
                "seed": e.values.seed(),
                "params": DESCRIPTORS.iter().map(|d| (d.key.to_owned(), serde_json::json!(e.values.get(d.id)))).collect::<serde_json::Map<_, _>>(),
                "events": e.events,
                "seconds": e.measured.seconds,
                "peak_dbfs": e.measured.peak_db,
                "rms_dbfs": e.measured.rms_db,
                "solver_faults": e.solver_faults,
                "protection_frames": e.protection,
                "rate_limited_blocks": e.capped_blocks,
                "blocks": e.blocks,
                "steals": e.steals,
                "sha256": e.hash,
            })
        })
        .collect();
    std::fs::write(out.join("manifest.json"), serde_json::to_string_pretty(&json)?)?;
    if let Some(path) = args.get("--manifest") {
        std::fs::write(path, &m)?;
        println!("wrote {path}");
    }
    println!("rendered {} files to {} (closest pair: {} / {}, {:.1} dB)", entries.len(), out.display(), closest.1, closest.2, closest.0);
    // Two presets that measure the same are one preset too many.
    if closest.0 < MIN_PRESET_DISTANCE_DB {
        return Err(format!(
            "presets {} and {} are only {:.2} dB apart (minimum {MIN_PRESET_DISTANCE_DB})",
            closest.1, closest.2, closest.0
        )
        .into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use at_core::analysis::{blackman_harris, Timeline};
    use at_core::dynamics::Mode;
    use at_core::midi::{EventKind, Origin};

    /// AT-11: every factory patch renders, stays inside the rules and is
    /// measurably different from every other.
    #[test]
    fn every_factory_preset_renders_finite_bounded_and_distinct() {
        let tour = scenario::build("tour", RATE, 7.0).unwrap();
        let chord = scenario::build("chord", RATE, 4.0).unwrap();
        let measured: Vec<(&str, Measured)> = FACTORY
            .iter()
            .map(|p| {
                for s in [&tour, &chord] {
                    let r = scenario::render(&p.values(), RATE, s).unwrap();
                    assert!(r.ended, "{}: the release did not end", p.name);
                    assert!(r.audio.is_finite() && r.audio.peak() <= at_core::engine::CEILING, "{}", p.name);
                    assert!(r.audio.peak() > 0.02, "{}: nearly silent (peak {})", p.name, r.audio.peak());
                    assert_eq!(
                        (*r.audio.l.last().unwrap(), *r.audio.r.last().unwrap()),
                        (0.0, 0.0),
                        "{}: the file does not end in silence",
                        p.name
                    );
                    assert_eq!((r.meter.solver_faults, r.meter.output_faults, r.meter.rejected_calls), (0, 0, 0), "{}", p.name);
                    assert_eq!(r.meter.protection, 0, "{} / {}: a factory patch reaches the ceiling's knee on its demo", p.name, s.name);
                    assert_eq!(r.capped_blocks, 0, "{} / {}: rate-limited on its demo notes", p.name, s.name);
                }
                let r = scenario::render(&p.values(), RATE, &tour).unwrap();
                (p.name, measure(&r.audio, tour.released_at as usize))
            })
            .collect();
        for (i, a) in measured.iter().enumerate() {
            for b in measured.iter().skip(i + 1) {
                let d = distance(&a.1, &b.1);
                if d < 2.0 * MIN_PRESET_DISTANCE_DB {
                    println!("close pair: {} / {}: {d:.2} dB", a.0, b.0);
                }
                assert!(d >= MIN_PRESET_DISTANCE_DB, "{} and {} are only {d:.2} dB apart", a.0, b.0);
            }
            assert_eq!(distance(&a.1, &a.1), 0.0);
        }
        // Spot checks of the measures themselves.
        let width = |name: &str| measured.iter().find(|m| m.0 == name).unwrap().1.width_db;
        assert_eq!(width("Magnetic Growl"), -120.0, "Width 0 is exact mono");
        println!(
            "width: Symmetry Break {:.1} dB, Pendular Veil {:.1} dB, Folded Signal {:.1} dB",
            width("Symmetry Break"),
            width("Pendular Veil"),
            width("Folded Signal")
        );
        assert!(
            width("Symmetry Break") > -119.0 && width("Pendular Veil") > -119.0 && width("Folded Signal") > -20.0,
            "the wide patches are not mono"
        );
    }

    /// No factory patch is inaudible, and none is much quieter than the rest
    /// **as heard**: levels are compared A-weighted, so energy below the
    /// range of hearing does not count. (Plain RMS was the first criterion
    /// and let through two Orbit patches with most of their energy below
    /// 40 Hz; the owner found one of them inaudible.)
    #[test]
    fn every_preset_is_audible_and_levels_are_balanced_as_heard() {
        for (name, key_note) in [("note", "A3"), ("a4", "A4")] {
            let s = scenario::build(name, RATE, 6.0).unwrap();
            for p in FACTORY.iter() {
                let r = scenario::render(&p.values(), RATE, &s).unwrap();
                // The loudest second, so decaying patches are judged where they sound.
                let window = RATE as usize;
                let best = (0..r.audio.len().saturating_sub(window))
                    .step_by(4800)
                    .map(|k| features(&Stereo { l: r.audio.l[k..k + window].to_vec(), r: r.audio.r[k..k + window].to_vec() }, RATE, 8192))
                    .max_by(|a, b| a.a_weighted_db.total_cmp(&b.a_weighted_db))
                    .unwrap();
                println!(
                    "{:<20} {key_note}: {:6.1} dB(A), {:6.1} dBFS RMS, {:3.0} % above 40 Hz, peak {:.3}",
                    p.name,
                    best.a_weighted_db,
                    best.rms_db,
                    100.0 * best.audible_share,
                    r.audio.peak()
                );
                assert!(
                    best.audible_share > 0.6,
                    "{} on {key_note}: only {:.0} % of its power is above 40 Hz",
                    p.name,
                    100.0 * best.audible_share
                );
                assert!(r.audio.peak() < 0.3, "{} on {key_note}: a single note peaks at {}", p.name, r.audio.peak());
                if name == "note" {
                    assert!(
                        (-44.0..=-33.0).contains(&best.a_weighted_db),
                        "{} on A3: {:.1} dB(A) is outside the common range",
                        p.name,
                        best.a_weighted_db
                    );
                } else {
                    assert!(
                        (-38.0..=-27.0).contains(&best.a_weighted_db),
                        "{} on A4: {:.1} dB(A) is outside the common range",
                        p.name,
                        best.a_weighted_db
                    );
                }
            }
        }
    }

    /// An Orbit patch meant to be played must not fall silent by itself, and
    /// the diagnostic that is meant to, does.
    #[test]
    fn orbit_presets_keep_sounding_and_the_equilibrium_diagnostic_rests() {
        let hold = |values: &ParamValues, seconds: f64| -> (f64, f64) {
            let mut e = at_core::engine::Engine::new(at_core::engine::PrepareSpec { sample_rate: RATE, max_block: 4096 }, values).unwrap();
            let mut t = Timeline::new();
            t.at(0, EventKind::NoteOn { origin: Origin::Midi, channel: 0, key: 45, note_id: -1, velocity: 0.8 });
            let frames = (RATE * seconds) as usize;
            let (a, log) = at_core::analysis::render_into(&mut e, &mut t, frames, &[4096]);
            assert_eq!(log.last.solver_faults, 0);
            let second = |from: usize| Stereo { l: a.l[from..from + 48_000].to_vec(), r: a.r[from..from + 48_000].to_vec() }.rms();
            (second(96_000), second(frames - 48_000))
        };
        for p in FACTORY.iter().filter(|p| p.values().mode() == Mode::Orbit && p.values().get(P::Sustain) > 0.0) {
            let (early, late) = hold(&p.values(), 90.0);
            println!("{:<20} A2 held: RMS {:.1} dBFS in second 3, {:.1} dBFS in second 90", p.name, db(early), db(late));
            assert!(late > 0.25 * early && db(late) > -45.0, "{} fades away while the key is held", p.name);
        }
        let (early, late) = hold(&equilibrium_diagnostic(), 60.0);
        println!("Equilibrium (diagnostic): RMS {:.1} dBFS in second 3, {:.1} dBFS in second 60", db(early), db(late));
        assert!(late < 1e-6, "the diagnostic comes to rest");
    }

    /// "Period Doubling" is named for a measured property: its orbit closes
    /// after two turns, so the spectrum has a line an octave below the
    /// strongest one. With Dynamics at 0 (a one-turn orbit) there is none.
    #[test]
    fn period_doubling_has_the_octave_below_that_its_name_claims() {
        let p = at_core::presets::find("Period Doubling").unwrap().values().with(P::Width, 0.0);
        let below = |values: &ParamValues| -> (f64, f64) {
            let s = scenario::build("note", RATE, 6.0).unwrap();
            let r = scenario::render(values, RATE, &s).unwrap();
            let n = 65_536;
            let mid = r.audio.mono();
            let spec = spectrum(&mid[48_000..48_000 + n], &blackman_harris(n));
            let bin = |hz: f64| (hz * n as f64 / RATE).round() as usize;
            let near = |hz: f64| spec[bin(hz) - 6..=bin(hz) + 6].iter().cloned().fold(0.0, f64::max);
            // The turn rate of the spiral is a little above the key: find it, then look an octave below.
            let turn = (bin(200.0)..bin(260.0)).max_by(|a, b| spec[*a].total_cmp(&spec[*b])).unwrap() as f64 * RATE / n as f64;
            (turn, near(turn / 2.0) / near(turn))
        };
        let (turn, ratio) = below(&p);
        let (turn_one, ratio_one) = below(&p.with(P::Dynamics, 0.0));
        println!(
            "Period Doubling at A3: turn rate {turn:.1} Hz, line an octave below at {:.1} dB; at Dynamics 0: {turn_one:.1} Hz, {:.1} dB",
            db(ratio),
            db(ratio_one)
        );
        assert!(ratio > 0.1, "no octave below: {ratio}");
        assert!(ratio_one < 0.001, "the one-turn orbit has no line there: {ratio_one}");
        assert!((turn / 220.0 - 1.0).abs() < 0.08, "the tone is near the key: {turn} Hz");
    }

    #[test]
    fn every_scenario_builds_renders_and_is_deterministic() {
        let patch = at_core::presets::find("Folded Signal").unwrap().values();
        for name in scenario::NAMES {
            let s = scenario::build(name, RATE, 2.0).unwrap();
            let a = scenario::render(&patch, RATE, &s).unwrap();
            let b = scenario::render(&patch, RATE, &s).unwrap();
            assert!(a.audio.bit_equal(&b.audio), "{name}: two renders differ");
            assert!(a.ended && a.audio.is_finite(), "{name}");
            if name == "silence" {
                assert_eq!(a.audio.peak(), 0.0);
            } else {
                assert!(a.audio.peak() > 0.001, "{name} is silent");
                assert!(s.released_at < s.frames);
            }
            if name == "steal" {
                assert_eq!(a.meter.steals, 32, "forty notes on eight voices");
            }
        }
        assert!(scenario::build("nonsense", RATE, 2.0).is_err());
        assert!(scenario::build("note", RATE, 0.0).is_err());
        assert!(scenario::build("note", 1_000.0, 2.0).is_err());
        // The default patch makes sound at once, at a moderate level, without anything else.
        let r = scenario::render(&ParamValues::default(), RATE, &scenario::build("note", RATE, 2.0).unwrap()).unwrap();
        assert!(r.audio.peak() > 0.05 && r.audio.peak() < 0.3 && r.meter.protection == 0);
        assert!(r.audio.l[..2400].iter().any(|x| x.abs() > 0.01), "audible within 50 ms");
    }
}
