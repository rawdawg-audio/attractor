//! AT-07 — the state and preset documents, and what loading one does to a
//! running engine.

mod common;

use at_core::analysis::{render_into, Timeline};
use at_core::dynamics::{Mode, Model};
use at_core::envelope::Stage;
use at_core::midi::{EventBuffer, EventKind, Origin};
use at_core::params::{ParamId, ParamValues, DESCRIPTORS, PARAM_COUNT};
use at_core::presets::{find, FACTORY, FACTORY_COUNT};
use at_core::state::{
    PluginState, Preset, StateError, MAX_DESCRIPTION_BYTES, MAX_STATE_BYTES, PRESET_EXTENSION, PRESET_KIND, STATE_KIND, STATE_VERSION,
};
use common::{engine, held, patch};

fn sample() -> PluginState {
    let mut p = ParamValues::default();
    for (i, d) in DESCRIPTORS.iter().enumerate() {
        // Awkward values on purpose: thirds and irrationals must survive exactly.
        p.0[i] = d.to_plain(((i as f64 + 1.0) / 3.0).fract() * 0.987_654_321 + 0.001);
    }
    p.0[ParamId::Rate.index()] = std::f64::consts::GOLDEN_RATIO;
    assert!(p.is_valid());
    PluginState { params: p }
}

fn number(v: f64) -> String {
    serde_json::to_string(&v).unwrap()
}

fn text_of(d: &at_core::params::ParamDesc, v: f64) -> String {
    if d.is_stepped() {
        format!("{}", v as i64)
    } else {
        number(v)
    }
}

fn doc_with(params: &str) -> Vec<u8> {
    format!(r#"{{"kind":"{STATE_KIND}","version":1,"params":{params}}}"#).into_bytes()
}

fn default_params_json() -> String {
    let body: Vec<String> = DESCRIPTORS.iter().map(|d| format!("\"{}\":{}", d.key, text_of(d, d.default))).collect();
    format!("{{{}}}", body.join(","))
}

/// The exact bytes of the default state. Changing them is a schema change:
/// saved sessions hold these documents.
#[test]
fn default_document_bytes_are_pinned() {
    let expected = "{\n  \"kind\": \"attractor-state\",\n  \"version\": 1,\n  \"params\": {\n    \"model\": 1,\n    \"mode\": 1,\n    \"dynamics\": 0.9142857142857144,\n    \"rate\": 1.0,\n    \"projection\": 0.0,\n    \"influence\": 0.65,\n    \"width\": 0.35,\n    \"attack_ms\": 20.0,\n    \"decay_ms\": 250.0,\n    \"sustain\": 0.75,\n    \"release_ms\": 800.0,\n    \"velocity\": 0.8,\n    \"output_db\": -6.0,\n    \"seed\": 2026\n  }\n}\n";
    assert_eq!(String::from_utf8(PluginState::default().to_bytes()).unwrap(), expected);
    assert_eq!((STATE_KIND, PRESET_KIND, STATE_VERSION, PRESET_EXTENSION), ("attractor-state", "attractor-preset", 1, "attractorpreset"));
    // The identities of every parameter, in order: ID, key.
    let ids: Vec<(u32, &str)> = DESCRIPTORS.iter().map(|d| (d.id.id(), d.key)).collect();
    assert_eq!(
        ids,
        vec![
            (100, "model"),
            (101, "mode"),
            (102, "dynamics"),
            (103, "rate"),
            (104, "projection"),
            (105, "influence"),
            (106, "width"),
            (107, "attack_ms"),
            (108, "decay_ms"),
            (109, "sustain"),
            (110, "release_ms"),
            (111, "velocity"),
            (112, "output_db"),
            (113, "seed"),
        ]
    );
    // The document of the TDD (§9), written the way a person would: whole numbers for whole values.
    let tdd = br#"{
      "kind": "attractor-state",
      "version": 1,
      "params": {
        "model": 1, "mode": 1, "dynamics": 0.9142857142857143,
        "rate": 1.0, "projection": 0.0, "influence": 0.65,
        "width": 0.35, "attack_ms": 20, "decay_ms": 250,
        "sustain": 0.75, "release_ms": 800, "velocity": 0.8,
        "output_db": -6, "seed": 2026
      }
    }"#;
    let parsed = PluginState::from_bytes(tdd).unwrap();
    for id in ParamId::ALL {
        let (got, want) = (parsed.params.get(id), ParamValues::default().get(id));
        assert!((got - want).abs() < 2e-16, "{id:?}: {got} vs {want}");
    }
}

#[test]
fn roundtrip_is_bit_exact_and_canonical() {
    for s in [sample(), PluginState::default()] {
        let bytes = s.to_bytes();
        assert!(bytes.len() < 2048);
        let back = PluginState::from_bytes(&bytes).unwrap();
        for id in ParamId::ALL {
            assert_eq!(back.params.get(id).to_bits(), s.params.get(id).to_bits(), "{id:?}");
        }
        assert_eq!(back.to_bytes(), bytes, "serializing again gives identical bytes");
    }
    // Range ends survive exactly too.
    for pick_max in [false, true] {
        let p = ParamValues(std::array::from_fn(|i| if pick_max { DESCRIPTORS[i].max } else { DESCRIPTORS[i].min }));
        assert_eq!(PluginState::from_bytes(&PluginState::new(p).to_bytes()).unwrap().params, p);
    }
    // Key order does not matter.
    let mut keys: Vec<String> = DESCRIPTORS.iter().rev().map(|d| format!("\"{}\":{}", d.key, text_of(d, d.default))).collect();
    keys[0] = "\"seed\":2026.0".into();
    let reordered = format!(r#"{{"params":{{{}}},"version":1,"kind":"{STATE_KIND}"}}"#, keys.join(","));
    assert_eq!(PluginState::from_bytes(reordered.as_bytes()).unwrap(), PluginState::default(), "a whole value may be written 2026.0");
}

#[test]
fn rejects_wrong_kind_and_version() {
    let text = String::from_utf8(PluginState::default().to_bytes()).unwrap();
    let cases = [
        (text.replace(STATE_KIND, PRESET_KIND), StateError::WrongKind),
        (text.replace(STATE_KIND, "mandelbrot-state"), StateError::WrongKind),
        (text.replace("\"kind\": \"attractor-state\"", "\"kind\": 7"), StateError::WrongKind),
        (text.replace("  \"kind\": \"attractor-state\",\n", ""), StateError::WrongKind),
        (text.replace("\"version\": 1", "\"version\": 2"), StateError::UnsupportedVersion),
        (text.replace("\"version\": 1", "\"version\": 0"), StateError::UnsupportedVersion),
        (text.replace("\"version\": 1", "\"version\": \"1\""), StateError::UnsupportedVersion),
        (text.replace("\"version\": 1", "\"version\": 1.0"), StateError::UnsupportedVersion),
        (text.replace("  \"version\": 1,\n", ""), StateError::UnsupportedVersion),
    ];
    for (t, want) in cases {
        assert_eq!(PluginState::from_bytes(t.as_bytes()).unwrap_err(), want, "{t}");
    }
}

#[test]
fn rejects_malformed_truncated_duplicate_and_trailing_content() {
    let good = PluginState::default().to_bytes();
    let dynamics = format!("\"dynamics\":{}", number(DESCRIPTORS[2].default));
    let mut malformed: Vec<Vec<u8>> = vec![
        b"".to_vec(),
        b"null".to_vec(),
        b"[]".to_vec(),
        b"42".to_vec(),
        b"{".to_vec(),
        b"\xff\xfe\x00".to_vec(),
        doc_with(&default_params_json().replace(&dynamics, "\"dynamics\":0.5,\"dynamics\":0.6")),
        doc_with(&default_params_json().replace(&dynamics, "\"dynamics\":1e999")),
        doc_with(&default_params_json().replace(&dynamics, "\"dynamics\":NaN")),
        doc_with(&default_params_json().replace(&dynamics, "\"dynamics\":Infinity")),
        format!(r#"{{"kind":"{STATE_KIND}","kind":"{STATE_KIND}","version":1,"params":{}}}"#, default_params_json()).into_bytes(),
        // Trailing content after a complete document.
        [good.as_slice(), b"{}"].concat(),
        [good.as_slice(), b"x"].concat(),
    ];
    // Every proper prefix of a valid document is rejected (truncation).
    for cut in (0..good.len() - 1).step_by(5) {
        malformed.push(good[..cut].to_vec());
    }
    for m in malformed {
        assert!(
            matches!(PluginState::from_bytes(&m), Err(StateError::Malformed(_))),
            "{:?} -> {:?}",
            String::from_utf8_lossy(&m),
            PluginState::from_bytes(&m)
        );
    }
    // Trailing whitespace is not content.
    assert!(PluginState::from_bytes(&[good.as_slice(), b" \n\t "].concat()).is_ok());
    // Deep nesting is refused by the parser's recursion limit, not by a stack overflow.
    let deep = format!("{}{}", "[".repeat(20_000), "]".repeat(20_000));
    assert!(PluginState::from_bytes(format!(r#"{{"kind":"{STATE_KIND}","x":{deep}}}"#).as_bytes()).is_err());
}

#[test]
fn rejects_missing_unknown_out_of_range_and_fractional_values_without_clamping() {
    let all = default_params_json();
    for d in DESCRIPTORS.iter() {
        let without: Vec<String> =
            DESCRIPTORS.iter().filter(|o| o.key != d.key).map(|o| format!("\"{}\":{}", o.key, text_of(o, o.default))).collect();
        let doc = doc_with(&format!("{{{}}}", without.join(",")));
        assert_eq!(PluginState::from_bytes(&doc).unwrap_err(), StateError::MissingKey(format!("params.{}", d.key)));
    }
    let extra = all.replacen('{', "{\"cutoff\":0.5,", 1);
    assert_eq!(PluginState::from_bytes(&doc_with(&extra)).unwrap_err(), StateError::UnknownKey("params.cutoff".into()));
    let top = format!(r#"{{"kind":"{STATE_KIND}","version":1,"params":{all},"ui":{{}}}}"#);
    assert_eq!(PluginState::from_bytes(top.as_bytes()).unwrap_err(), StateError::UnknownKey("ui".into()));
    // A preset's extra keys are not state keys.
    let named = format!(r#"{{"kind":"{STATE_KIND}","version":1,"name":"x","params":{all}}}"#);
    assert_eq!(PluginState::from_bytes(named.as_bytes()).unwrap_err(), StateError::UnknownKey("name".into()));
    let no_params = format!(r#"{{"kind":"{STATE_KIND}","version":1}}"#);
    assert_eq!(PluginState::from_bytes(no_params.as_bytes()).unwrap_err(), StateError::MissingKey("params".into()));
    for d in DESCRIPTORS.iter() {
        let key = format!("\"{}\":{}", d.key, text_of(d, d.default));
        assert!(all.contains(&key));
        let mut bad: Vec<String> =
            vec![number(d.max + 1.0), number(d.min - 1.0), "\"1\"".into(), "null".into(), "true".into(), "[1]".into(), "{}".into()];
        if d.is_stepped() {
            // Discrete fields must be whole numbers.
            bad.push(number(d.min + 0.5));
            bad.push(number(d.max - 1.0e-9));
        } else {
            bad.push(number(d.max + 1.0e-6));
            bad.push(number(d.min - 1.0e-6));
        }
        for b in bad {
            let doc = doc_with(&all.replace(&key, &format!("\"{}\":{b}", d.key)));
            assert_eq!(PluginState::from_bytes(&doc).unwrap_err(), StateError::BadValue(format!("params.{}", d.key)), "{} = {b}", d.key);
        }
    }
    for bad in ["[]", "3", "null", "\"x\""] {
        assert_eq!(PluginState::from_bytes(&doc_with(bad)).unwrap_err(), StateError::BadValue("params".into()));
    }
}

#[test]
fn size_limit_is_enforced_before_parsing() {
    let mut big = doc_with(&default_params_json());
    big.resize(MAX_STATE_BYTES + 1, b' ');
    assert_eq!(PluginState::from_bytes(&big).unwrap_err(), StateError::TooLarge(MAX_STATE_BYTES + 1));
    big.truncate(MAX_STATE_BYTES);
    assert_eq!(PluginState::from_bytes(&big).unwrap(), PluginState::default());
    assert_eq!(MAX_STATE_BYTES, 65_536);
}

#[test]
fn presets_carry_a_name_and_an_optional_description_and_are_not_states() {
    let p =
        Preset { name: "Glass “Cathédrale” 光".into(), description: "Hold a chord.\nThen let go.".into(), params: sample().params };
    let bytes = p.to_bytes();
    let back = Preset::from_bytes(&bytes).unwrap();
    assert_eq!(back, p);
    assert_eq!(back.to_bytes(), bytes);
    // No description: the key is not written, and reads back as empty.
    let bare = Preset { name: "A".into(), description: String::new(), params: ParamValues::default() };
    let text = String::from_utf8(bare.to_bytes()).unwrap();
    assert!(!text.contains("description"));
    assert_eq!(Preset::from_bytes(text.as_bytes()).unwrap(), bare);
    // A state is not a preset and a preset is not a state.
    assert_eq!(Preset::from_bytes(&PluginState::default().to_bytes()).unwrap_err(), StateError::WrongKind);
    assert_eq!(PluginState::from_bytes(&bytes).unwrap_err(), StateError::WrongKind);
    let with_name = |json_name: &str| text.replace("\"name\": \"A\"", &format!("\"name\": {json_name}"));
    assert!(Preset::from_bytes(with_name(&format!("\"{}\"", "x".repeat(128))).as_bytes()).is_ok());
    assert!(Preset::from_bytes(with_name(&format!("\"{}\"", "光".repeat(42))).as_bytes()).is_ok());
    for bad in [
        format!("\"{}\"", "x".repeat(129)),
        format!("\"{}\"", "光".repeat(43)),
        "\"\"".into(),
        "\"   \"".into(),
        "\" padded \"".into(),
        "\"tab\\tname\"".into(),
        "\"line\\nbreak\"".into(),
        "7".into(),
        "null".into(),
    ] {
        assert_eq!(Preset::from_bytes(with_name(&bad).as_bytes()).unwrap_err(), StateError::BadValue("name".into()), "{bad}");
    }
    let with_description = |json: &str| text.replace("\"name\": \"A\",", &format!("\"name\": \"A\", \"description\": {json},"));
    assert!(Preset::from_bytes(with_description(&format!("\"{}\"", "d".repeat(MAX_DESCRIPTION_BYTES))).as_bytes()).is_ok());
    for bad in [format!("\"{}\"", "d".repeat(MAX_DESCRIPTION_BYTES + 1)), "5".into(), "null".into(), "\"bell\\u0007\"".into()] {
        assert_eq!(Preset::from_bytes(with_description(&bad).as_bytes()).unwrap_err(), StateError::BadValue("description".into()), "{bad}");
    }
    assert_eq!(Preset::from_bytes(text.replace("  \"name\": \"A\",\n", "").as_bytes()).unwrap_err(), StateError::MissingKey("name".into()));
    assert_eq!(
        Preset::from_bytes(text.replace("\"name\": \"A\",", "\"name\": \"A\", \"author\": \"x\",").as_bytes()).unwrap_err(),
        StateError::UnknownKey("author".into())
    );
    // No paths, no code: a preset is these keys and nothing else.
    assert_eq!(text.matches('"').count(), 2 * (4 + PARAM_COUNT) + 2 * 2, "four top-level keys, fourteen parameter keys, two string values");
}

#[test]
fn factory_presets_are_valid_distinct_and_cover_every_model_and_mode() {
    const _: () = assert!(FACTORY_COUNT >= 15);
    let mut per = [[0usize; 2]; 3];
    for (i, p) in FACTORY.iter().enumerate() {
        let v = p.values();
        assert!(v.is_valid(), "{}: a value is out of range or fractional", p.name);
        at_core::state::validate_name(p.name).unwrap();
        at_core::state::validate_description(p.description).unwrap();
        assert!(p.description.len() > 20, "{}: says what it is and how to play it", p.name);
        per[v.model().index()][v.mode().index()] += 1;
        // The preset document of each survives a round trip exactly.
        let doc = p.to_preset();
        assert_eq!(Preset::from_bytes(&doc.to_bytes()).unwrap(), doc);
        assert_eq!(find(p.name).unwrap().name, p.name);
        for q in FACTORY.iter().skip(i + 1) {
            assert_ne!(p.name, q.name);
            // No two patches are the same sound with another label: they differ in model or mode,
            // or by a clear margin in at least two of the controls that shape the sound.
            let apart = [
                ParamId::Dynamics,
                ParamId::Rate,
                ParamId::Projection,
                ParamId::Influence,
                ParamId::Width,
                ParamId::Attack,
                ParamId::Decay,
                ParamId::Sustain,
                ParamId::Release,
            ]
            .iter()
            .filter(|id| (v.normalized(**id) - q.values().normalized(**id)).abs() > 0.08)
            .count();
            assert!(
                v.model() != q.values().model() || v.mode() != q.values().mode() || apart >= 2,
                "{} and {} are near-duplicates",
                p.name,
                q.name
            );
        }
    }
    println!("factory presets per model [Orbit, Tuned]: Lorenz {:?}, Rössler {:?}, Thomas {:?}", per[0], per[1], per[2]);
    for (m, counts) in per.iter().enumerate() {
        assert!(counts[0] + counts[1] >= 3, "{:?} has at least three patches", Model::ALL[m]);
        assert!(counts[0] >= 1 && counts[1] >= 1, "{:?} has both modes", Model::ALL[m]);
    }
    assert!(
        per.iter().map(|c| c[0]).sum::<usize>() >= 5 && per.iter().map(|c| c[1]).sum::<usize>() >= 5,
        "at least five Orbit and five Tuned"
    );
    assert!(find("No Such Patch").is_none());
}

#[test]
fn loading_a_patch_into_a_playing_engine_keeps_the_notes_and_glides_the_controls() {
    let fs = 48_000.0;
    let first = patch(Model::Rossler, Mode::Tuned).with(ParamId::Influence, 0.0).with(ParamId::Sustain, 1.0);
    let loaded = patch(Model::Lorenz, Mode::Orbit)
        .with(ParamId::OutputDb, 0.0)
        .with(ParamId::Influence, 0.0)
        .with(ParamId::Sustain, 1.0)
        .with(ParamId::Seed, 9.0);
    let mut e = engine(fs, &first);
    let mut events = EventBuffer::new();
    events.push(0, EventKind::NoteOn { origin: Origin::Midi, channel: 0, key: 69, note_id: -1, velocity: 1.0 });
    events.push(0, EventKind::Sustain { channel: 0, down: true });
    events.push(0, EventKind::PitchBend { channel: 0, value: 0.5 });
    let (mut l, mut r) = (vec![0.0f32; 24_000], vec![0.0f32; 24_000]);
    e.process(&events, &mut l, &mut r);
    events.clear();
    let (state_before, phase_before, serial_before) = (*e.bank().voices[0].state(), e.bank().voices[0].phase(), e.bank().voices[0].serial);
    // The load, at a call boundary.
    e.restore(&PluginState::from_bytes(&PluginState::new(loaded).to_bytes()).unwrap().params);
    assert_eq!(*e.values(), loaded, "the whole patch is in place as one generation");
    let v = &e.bank().voices[0];
    assert_eq!((v.model, v.mode, v.serial), (Model::Rossler, Mode::Tuned, serial_before), "the sounding note keeps its model and mode");
    assert_eq!((*v.state(), v.phase()), (state_before, phase_before), "no trajectory and no phase was reset");
    assert!(
        e.bank().sustain_down(0) && e.active_voices() == 1 && v.env.stage() == Stage::Sustain,
        "notes, pedals and envelopes are untouched"
    );
    let (mut l2, mut r2) = (vec![0.0f32; 24_000], vec![0.0f32; 24_000]);
    e.process(&events, &mut l2, &mut r2);
    // Output glides from −6 dB to 0 dB over about 20 ms: no step at the boundary, twice the level later.
    let jump = (l2[0] - l[23_999]).abs();
    let usual = (1..200).map(|i| (l[23_999 - i + 1] - l[23_999 - i]).abs()).fold(0.0f32, f32::max);
    assert!(jump < 1.2 * usual, "a step of {jump} at the load (usual sample-to-sample step {usual})");
    let peak = |x: &[f32]| x.iter().fold(0.0f32, |a, b| a.max(b.abs()));
    assert!((peak(&l2[12_000..]) / peak(&l[12_000..]) - 2.0).abs() < 0.02, "the new Output is in effect");
    // The next note is the new patch's: Lorenz, Orbit, the new seed.
    events.push(0, EventKind::NoteOn { origin: Origin::Midi, channel: 1, key: 60, note_id: -1, velocity: 1.0 });
    e.process(&events, &mut l2, &mut r2);
    let n = &e.bank().voices[1];
    assert_eq!((n.model, n.mode), (Model::Lorenz, Mode::Orbit));
    assert_eq!(e.active_voices(), 2);
}

#[test]
fn a_state_never_holds_anything_but_the_patch_and_restoring_it_replays_identically() {
    let fs = 48_000.0;
    let v = find("Spiral Bass").unwrap().values();
    // The state of an engine in the middle of a performance is its patch: no voices, flows, bends or pedals.
    let mut e = engine(fs, &v);
    let mut timeline = Timeline::new();
    timeline.note(0, 30_000, 0, 57, 0.9);
    timeline.note(100, 30_000, 2, 64, 0.7);
    timeline.at(50, EventKind::PitchBend { channel: 0, value: -1.0 });
    timeline.at(60, EventKind::Sustain { channel: 2, down: true });
    let (played, _) = render_into(&mut e, &mut timeline.clone(), 20_000, &[512]);
    let saved = PluginState::new(*e.values()).to_bytes();
    assert_eq!(saved, PluginState::new(v).to_bytes(), "playing does not change what is saved");
    assert!(saved.len() < 600);
    // A new instance with that state plays the same timeline to the same bits.
    let restored = PluginState::from_bytes(&saved).unwrap().params;
    let (replayed, _) = render_into(&mut engine(fs, &restored), &mut timeline, 20_000, &[512]);
    assert!(replayed.bit_equal(&played));
    // A rejected document changes nothing: the patch in hand is still the one before the attempt.
    let mut current = v;
    let broken = String::from_utf8(saved.clone()).unwrap().replace("\"seed\": 2026", "\"seed\": 2026.5");
    match PluginState::from_bytes(broken.as_bytes()) {
        Ok(s) => current = s.params,
        Err(e) => assert_eq!(e, StateError::BadValue("params.seed".into())),
    }
    assert_eq!(current, v);
    // Every factory patch plays through a save and a load unchanged.
    for p in FACTORY.iter() {
        let direct = render_into(&mut engine(fs, &p.values()), &mut held(57, 0.8), 4000, &[512]).0;
        let through = PluginState::from_bytes(&PluginState::new(p.values()).to_bytes()).unwrap().params;
        let again = render_into(&mut engine(fs, &through), &mut held(57, 0.8), 4000, &[512]).0;
        assert!(direct.bit_equal(&again), "{}", p.name);
    }
}
