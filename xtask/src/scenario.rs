//! The deterministic performances `render` and `listen` play: explicit
//! event timelines, no MIDI files, no randomness.

use crate::Res;
use at_core::analysis::{render_into, RenderLog, Stereo, Timeline};
use at_core::engine::{Engine, Meter, PrepareSpec};
use at_core::midi::{EventKind, NoteAddr, Origin};
use at_core::params::{ParamId as P, ParamValues};

/// A named performance.
pub struct Scenario {
    pub name: String,
    /// What is played, for the manifest.
    pub description: String,
    pub timeline: Timeline,
    /// Frames after which every key and pedal is up.
    pub released_at: u64,
    /// Nominal length in frames (rendering continues until the release has ended).
    pub frames: u64,
}

pub const NAMES: [&str; 16] = [
    "c2", "note", "a4", "high", "repeat", "tour", "chord", "drone", "middrone", "sweep", "octaves", "velocity", "bend", "pedal", "steal",
    "silence",
];

fn on(t: &mut Timeline, at: u64, channel: u8, key: u8, velocity: f32) {
    t.at(at, EventKind::NoteOn { origin: Origin::Midi, channel, key, note_id: -1, velocity });
}

/// Builds the scenario `name` for `seconds` at `rate`. Keys and pedals are
/// all released at 60 % of the duration (90 % for `drone`), so the rest is
/// the release.
pub fn build(name: &str, rate: f64, seconds: f64) -> Res<Scenario> {
    if !(seconds.is_finite() && (0.1..=600.0).contains(&seconds)) {
        return Err("--seconds must be between 0.1 and 600".into());
    }
    if !(at_core::engine::MIN_SAMPLE_RATE..=at_core::engine::MAX_SAMPLE_RATE).contains(&rate) {
        return Err("--rate must be between 32000 and 192000".into());
    }
    let s = |t: f64| (t * rate).round() as u64;
    let frames = s(seconds);
    let mut hold = s(seconds * 0.6);
    let mut t = Timeline::new();
    let description = match name {
        "c2" => {
            t.note(0, hold, 0, 36, 0.8);
            "C2 (key 36) at velocity 0.8, held for 60 % of the duration".to_owned()
        }
        "note" => {
            t.note(0, hold, 0, 57, 0.8);
            "A3 (key 57) at velocity 0.8, held for 60 % of the duration".to_owned()
        }
        "a4" => {
            t.note(0, hold, 0, 69, 0.8);
            "A4 (key 69) at velocity 0.8, held for 60 % of the duration".to_owned()
        }
        "high" => {
            t.note(0, hold, 0, 84, 0.8);
            "C6 (key 84) at velocity 0.8, held for 60 % of the duration".to_owned()
        }
        "repeat" => {
            let step = hold / 6;
            for i in 0..6u64 {
                t.note(i * step, step * 8 / 10, 0, 57, 0.8);
            }
            "A3 six times at velocity 0.8: each strike starts from a different warm state".to_owned()
        }
        "tour" => {
            let step = hold / 7;
            for (i, key) in [36u8, 57, 69, 84, 57, 57, 57].iter().enumerate() {
                t.note(i as u64 * step, step * 8 / 10, 0, *key, 0.8);
            }
            "C2, A3, A4, C6, then A3 three more times (keys 36 57 69 84 57 57 57) at velocity 0.8: a low, a middle and a high note, and the same note repeated".to_owned()
        }
        "chord" => {
            for (i, key) in [45u8, 52, 57, 60, 64].iter().enumerate() {
                let start = s(0.03 * i as f64);
                t.note(start, hold - start, 0, *key, 0.8);
            }
            "A minor seventh spread A2 E3 A3 C4 E4 (keys 45 52 57 60 64), strummed 30 ms apart at velocity 0.8, held for 60 % of the duration"
                .to_owned()
        }
        "drone" => {
            hold = s(seconds * 0.9);
            t.note(0, hold, 0, 33, 0.7);
            t.note(0, hold, 0, 40, 0.7);
            "A1 and E2 (keys 33 40) at velocity 0.7, held for 90 % of the duration".to_owned()
        }
        "middrone" => {
            hold = s(seconds * 0.9);
            t.note(0, hold, 0, 57, 0.7);
            t.note(0, hold, 0, 64, 0.7);
            "A3 and E4 (keys 57 64) at velocity 0.7, held for 90 % of the duration".to_owned()
        }
        "sweep" => {
            for key in [45u8, 57, 64] {
                t.note(0, hold, 0, key, 0.8);
            }
            let third = hold / 3;
            t.ramp(0, third, 64, P::Dynamics, 0.0, 1.0);
            t.ramp(third, third, 64, P::Rate, 0.25, 4.0);
            t.ramp(2 * third, third, 64, P::Projection, 0.0, 1.0);
            "A2 A3 E4 held while automation sweeps Dynamics 0→1, then Rate 0.25→4, then Projection 0→1 (the patch's other values stay)"
                .to_owned()
        }
        "octaves" => {
            let step = hold / 6;
            for (i, key) in [24u8, 36, 48, 60, 72, 84].iter().enumerate() {
                t.note(i as u64 * step, step * 9 / 10, 0, *key, 0.8);
            }
            "C1 C2 C3 C4 C5 C6 (keys 24 … 84) one after another at velocity 0.8".to_owned()
        }
        "velocity" => {
            let step = hold / 4;
            for (i, velocity) in [0.15f32, 0.4, 0.7, 1.0].iter().enumerate() {
                t.note(i as u64 * step, step * 9 / 10, 0, 57, *velocity);
            }
            "A3 four times at velocities 0.15, 0.4, 0.7, 1.0".to_owned()
        }
        "bend" => {
            t.note(0, hold, 0, 57, 0.8);
            t.note(0, hold, 0, 64, 0.8);
            // Up two semitones, back, down two, back: one wheel move every 2 ms.
            let quarter = hold / 5;
            for (seg, (from, to)) in [(0.0f32, 1.0f32), (1.0, 0.0), (0.0, -1.0), (-1.0, 0.0)].iter().enumerate() {
                let start = quarter / 2 + seg as u64 * quarter;
                let steps = (quarter / s(0.002).max(1)).max(1);
                for k in 0..=steps {
                    let value = from + (to - from) * k as f32 / steps as f32;
                    t.at(start + k * quarter / steps, EventKind::PitchBend { channel: 0, value });
                }
            }
            "A3 and E4 held; pitch wheel up two semitones, back, down two, back".to_owned()
        }
        "pedal" => {
            let step = hold / 8;
            t.at(0, EventKind::Sustain { channel: 0, down: true });
            for (i, key) in [45u8, 52, 57, 60, 64, 69].iter().enumerate() {
                t.note(i as u64 * step, step / 2, 0, *key, 0.7);
            }
            t.at(hold, EventKind::Sustain { channel: 0, down: false });
            "Arpeggio A2 E3 A3 C4 E4 A4 of short notes with the sustain pedal down; pedal up at 60 % of the duration".to_owned()
        }
        "steal" => {
            let step = (hold / 40).max(1);
            for i in 0..40u64 {
                let key = 40 + ((i * 7) % 36) as u8;
                on(&mut t, i * step, 0, key, 0.8);
            }
            t.at(hold, EventKind::NoteOff { origin: Origin::Midi, addr: NoteAddr::ALL });
            "Forty overlapping notes that are never released until the end: thirty-two of them steal a voice".to_owned()
        }
        "silence" => "no notes: the instrument idles".to_owned(),
        other => return Err(format!("unknown scenario `{other}` ({})", NAMES.join(", ")).into()),
    };
    Ok(Scenario { name: name.to_owned(), description, timeline: t, released_at: hold, frames })
}

pub struct Rendered {
    pub audio: Stereo,
    /// The engine's meter at the end (cumulative counters).
    pub meter: Meter,
    /// Largest number of voices whose flow was rate-limited in any block.
    pub capped_voices: u32,
    /// Blocks (of 512 frames) in which at least one voice was rate-limited.
    pub capped_blocks: usize,
    pub blocks: usize,
    /// `true` if the render ran until the engine was idle.
    pub ended: bool,
}

fn fold(log: &RenderLog, into: &mut Rendered) {
    for m in &log.meters {
        into.capped_voices = into.capped_voices.max(m.capped_voices);
        into.capped_blocks += usize::from(m.capped_voices > 0);
        into.blocks += 1;
    }
    into.meter = log.last;
}

/// Renders a scenario with the production engine: the nominal length, then
/// on until the engine is idle (at most the longest release after the
/// nominal end), so the file ends in silence.
pub fn render(values: &ParamValues, rate: f64, scenario: &Scenario) -> Res<Rendered> {
    let mut engine = Engine::new(PrepareSpec { sample_rate: rate, max_block: 512 }, values)?;
    let mut timeline = scenario.timeline.clone();
    let (audio, log) = render_into(&mut engine, &mut timeline, scenario.frames as usize, &[512]);
    let mut out = Rendered { audio, meter: Meter::default(), capped_voices: 0, capped_blocks: 0, blocks: 0, ended: false };
    fold(&log, &mut out);
    let limit = at_core::engine::release_tail_frames(rate) as usize;
    let mut extra = 0usize;
    let mut empty = Timeline::new();
    while !engine.is_idle() && extra < limit {
        let (more, more_log) = render_into(&mut engine, &mut empty, 512, &[512]);
        out.audio.l.extend_from_slice(&more.l);
        out.audio.r.extend_from_slice(&more.r);
        fold(&more_log, &mut out);
        extra += 512;
    }
    out.ended = engine.is_idle();
    if !out.audio.is_finite() {
        return Err("the engine produced a non-finite sample during an offline render".into());
    }
    Ok(out)
}
