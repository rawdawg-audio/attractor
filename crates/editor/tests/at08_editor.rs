//! AT-08: the shared editor, driven through real pointer, wheel, text and
//! keyboard input against a recording control port.
//!
//! The function under test is the one the embedded window runs every frame
//! (`EditorUi::draw`). Everything shown as live in these tests comes from a
//! real engine render published through the real telemetry rings, never from
//! invented numbers. Embedding in a native window is tested in the adapter
//! crates.

use at_core::dynamics::{Mode, Model};
use at_core::engine::{Engine, Meter, PrepareSpec, TrajectoryPoint};
use at_core::integrator::{self, admitted, advance, StepPlan};
use at_core::midi::{EventBuffer, EventKind, NoteAddr, Origin};
use at_core::params::{Mapping, ParamDesc, ParamId as P, ParamValues, DESCRIPTORS};
use at_core::presets::FACTORY;
use at_core::rt::{Telemetry, SCOPE_RING};
use at_core::seed::WarmTables;
use at_core::state::Preset;
use at_editor::port::well_formed;
use at_editor::trajectory::{preview_plan, MAX_POINTS, SCOPE_FRAMES};
use at_editor::ui::{matching_factory, ENVELOPE, FLOW, INFLUENCE_IN_ORBIT, LEVEL, NEXT_NOTE};
use at_editor::views::{self, Plane};
use at_editor::{EditorUi, HostPort, LoopbackPort, PortEvent};
use egui::accesskit::Role;

use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;

struct Fixture {
    ui: EditorUi,
    port: Arc<LoopbackPort>,
}

impl Fixture {
    fn new(with_meter: bool) -> Fixture {
        Fixture::with_values(&ParamValues::default(), with_meter)
    }

    fn with_values(values: &ParamValues, with_meter: bool) -> Fixture {
        let mut ui = EditorUi::new();
        ui.preset_dir = None;
        Fixture { ui, port: Arc::new(LoopbackPort::new(values, with_meter)) }
    }
}

fn harness_with(fx: Fixture, w: f32, h: f32, ppp: f32) -> Harness<'static, Fixture> {
    // 50 ms per frame, so two clicks a few frames apart are a double click.
    let mut h = Harness::builder()
        .with_size(egui::vec2(w, h))
        .with_pixels_per_point(ppp)
        .with_step_dt(0.05)
        .build_ui_state(|ui, fx: &mut Fixture| fx.ui.draw(ui, fx.port.as_ref()), fx);
    h.run();
    h
}

/// The initial size of the editor.
fn harness(fx: Fixture) -> Harness<'static, Fixture> {
    harness_with(fx, 1040.0, 660.0, 1.0)
}

/// Tall enough that the preset file section needs no scrolling.
fn tall(fx: Fixture) -> Harness<'static, Fixture> {
    harness_with(fx, 1100.0, 1100.0, 1.0)
}

fn value(h: &Harness<'_, Fixture>, id: P) -> f64 {
    h.state().port.param(id)
}

fn values(h: &Harness<'_, Fixture>) -> ParamValues {
    h.state().port.params.snapshot()
}

fn sets(events: &[PortEvent]) -> Vec<P> {
    let mut ids: Vec<P> = Vec::new();
    for e in events {
        if let PortEvent::Set(id, _) = e {
            if !ids.contains(id) {
                ids.push(*id);
            }
        }
    }
    ids
}

fn begins(events: &[PortEvent]) -> usize {
    events.iter().filter(|e| matches!(e, PortEvent::Begin(_))).count()
}

fn press(h: &mut Harness<'_, Fixture>, at: egui::Pos2) {
    h.hover_at(at);
    h.run();
    h.drag_at(at);
    h.run();
}

fn move_to(h: &mut Harness<'_, Fixture>, from: egui::Pos2, to: egui::Pos2) {
    for k in 1..=6 {
        h.hover_at(from + (to - from) * (k as f32 / 6.0));
        h.run();
    }
}

fn release(h: &mut Harness<'_, Fixture>, at: egui::Pos2) {
    h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
    h.run();
    h.remove_cursor();
    h.run();
}

/// Presses, moves and releases the primary button, running frames between.
fn drag(h: &mut Harness<'_, Fixture>, from: egui::Pos2, to: egui::Pos2) {
    press(h, from);
    move_to(h, from, to);
    release(h, to);
}

fn slider_points(h: &Harness<'_, Fixture>, label: &str, a: f32, b: f32) -> (egui::Pos2, egui::Pos2) {
    let rect = h.get_by_role_and_label(Role::Slider, label).rect();
    (egui::pos2(rect.left() + rect.width() * a, rect.center().y), egui::pos2(rect.left() + rect.width() * b, rect.center().y))
}

fn wheel(h: &mut Harness<'_, Fixture>, at: egui::Pos2, up: bool) {
    h.hover_at(at);
    h.run();
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: egui::vec2(0.0, if up { 1.0 } else { -1.0 }),
        phase: egui::TouchPhase::Move,
        modifiers: egui::Modifiers::NONE,
        source: egui::MouseWheelSource::Wheel,
    });
    h.run_steps(6);
    h.remove_cursor();
    h.run();
}

fn double_click(h: &mut Harness<'_, Fixture>, at: egui::Pos2) {
    h.hover_at(at);
    h.step();
    for _ in 0..2 {
        // Single frames (50 ms each): the two clicks are 100 ms apart.
        h.drag_at(at);
        h.step();
        h.event(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        });
        h.step();
    }
    h.remove_cursor();
    h.run();
}

/// Types `text` into the value field of the control called `label` and presses Enter.
fn type_value(h: &mut Harness<'_, Fixture>, label: &str, text: &str) {
    h.get_by_label_contains(&format!("{label} value")).click();
    h.run_steps(3);
    let field = h.get_by_role_and_label(Role::TextInput, label);
    assert!(field.is_focused(), "{label}: the value field takes the keyboard when it opens");
    field.type_text(text);
    h.run();
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
}

fn choose_preset(h: &mut Harness<'_, Fixture>, name: &str) {
    for _ in 0..3 {
        if h.query_by_label(name).is_some() {
            break;
        }
        h.get_by_role(Role::ComboBox).click();
        h.run();
    }
    h.get_by_label(name).click();
    h.run();
}

fn has_text(h: &Harness<'_, Fixture>, needle: &str) -> bool {
    h.query_all_by_label_contains(needle).next().is_some()
}

/// Every parameter that has a slider.
fn sliders() -> Vec<P> {
    FLOW.iter().chain(ENVELOPE.iter()).chain(LEVEL.iter()).copied().collect()
}

/// A real engine playing, published the way an adapter publishes it.
struct Rig {
    engine: Engine,
    events: EventBuffer,
    l: Vec<f32>,
    r: Vec<f32>,
}

const BLOCK: usize = 256;

impl Rig {
    fn new(patch: &ParamValues, rate: f64) -> Rig {
        Rig {
            engine: Engine::new(PrepareSpec { sample_rate: rate, max_block: BLOCK }, patch).unwrap(),
            events: EventBuffer::new(),
            l: vec![0.0; BLOCK],
            r: vec![0.0; BLOCK],
        }
    }

    fn note_on(&mut self, key: u8) {
        self.events.push(0, EventKind::NoteOn { origin: Origin::Midi, channel: 0, key, note_id: -1, velocity: 1.0 });
    }

    fn note_off(&mut self, key: u8) {
        self.events.push(0, EventKind::NoteOff { origin: Origin::Midi, addr: NoteAddr::key(0, key) });
    }

    /// One block: process, publish telemetry and meter. Returns what the
    /// engine itself recorded in that block.
    fn block(&mut self, port: &LoopbackPort) -> (Vec<TrajectoryPoint>, Vec<[f32; 2]>, Meter) {
        self.engine.process(&self.events, &mut self.l, &mut self.r);
        self.events.clear();
        port.telemetry.as_ref().unwrap().publish(&self.engine);
        let m = self.engine.take_meter();
        port.meter.as_ref().unwrap().publish(&m);
        // The scope staging is exactly what went to the host's buffers.
        let scope = self.engine.scope().to_vec();
        assert!(scope.iter().zip(self.l.iter().zip(self.r.iter())).all(|(s, (l, r))| s[0] == *l && s[1] == *r));
        (self.engine.trajectory().to_vec(), scope, m)
    }
}

fn raw(points: &[TrajectoryPoint]) -> Vec<[f32; 3]> {
    points.iter().map(|p| [p.x, p.y, p.z]).collect()
}

fn newest<T: Clone>(all: &[T], n: usize) -> Vec<T> {
    all[all.len().saturating_sub(n)..].to_vec()
}

#[test]
fn one_screen_shows_every_control_and_drawing_sends_nothing() {
    let h = harness(Fixture::new(true));
    for id in sliders() {
        h.get_by_role_and_label(Role::Slider, id.desc().label);
        h.get_by_label_contains(&format!("{} value", id.desc().label));
    }
    for name in ["Lorenz", "Rössler", "Thomas", "Orbit", "Tuned", "<", ">", "Save / Load", "Panic"] {
        h.get_by_label(name);
    }
    for plane in ["Plane XY", "Plane XZ", "Plane YZ"] {
        h.get_by_label(plane);
    }
    h.get_by_role_and_label(Role::ComboBox, "Preset: Custom patch");
    for picture in ["Phase portrait", "Envelope shape"] {
        h.get_by_role_and_label(Role::Image, picture);
    }
    // Every one of the 14 parameters has a control.
    assert_eq!(sliders().len() + 2, DESCRIPTORS.len(), "no parameter is left without a place");
    let ui = &h.state().ui;
    for d in DESCRIPTORS.iter() {
        assert!(ui.control_rect(d.id).is_some(), "{} has no control on screen", d.key);
    }
    assert!(Model::ALL.iter().all(|m| ui.model_button_rect(*m).is_some()) && Mode::ALL.iter().all(|m| ui.mode_button_rect(*m).is_some()));
    assert_eq!(ui.control_rect(P::Model), ui.model_button_rect(Model::Rossler), "the default patch is Rössler");
    assert_eq!(ui.control_rect(P::Mode), ui.mode_button_rect(Mode::Tuned));
    // The latched selectors say so, and the current choice is in the header.
    assert!(has_text(&h, NEXT_NOTE));
    assert!(has_text(&h, "Next note: Rössler · Tuned"));
    // The mapped coefficient of the default patch: Rössler's classical c.
    assert!(has_text(&h, "Rössler c = 5.7000"));
    // Nothing was sent to the host by drawing.
    assert!(h.state().port.take_events().is_empty());
    assert_eq!(h.state().port.panics.load(Ordering::Acquire), 0);
}

/// The rectangles of everything that takes input, by name.
fn control_rects(h: &Harness<'_, Fixture>) -> Vec<(String, egui::Rect)> {
    let ui = &h.state().ui;
    let mut rects: Vec<(String, egui::Rect)> = Vec::new();
    for id in sliders() {
        rects.push((id.desc().label.to_owned(), h.get_by_role_and_label(Role::Slider, id.desc().label).rect()));
        rects.push((format!("{} value", id.desc().label), h.get_by_label_contains(&format!("{} value", id.desc().label)).rect()));
        rects.push((format!("{} name", id.desc().label), h.get_by_role_and_label(Role::Label, id.desc().label).rect()));
    }
    for m in Model::ALL {
        rects.push((m.name().to_owned(), ui.model_button_rect(m).unwrap()));
    }
    for m in Mode::ALL {
        rects.push((m.name().to_owned(), ui.mode_button_rect(m).unwrap()));
    }
    for name in ["<", ">", "Save / Load", "Panic", "Plane XY", "Plane XZ", "Plane YZ"] {
        rects.push((name.to_owned(), h.get_by_label(name).rect()));
    }
    rects.push(("preset".to_owned(), h.get_by_role(Role::ComboBox).rect()));
    rects.push(("portrait".to_owned(), ui.portrait_rect().unwrap()));
    rects.push(("envelope".to_owned(), h.get_by_role_and_label(Role::Image, "Envelope shape").rect()));
    if let Some(scope) = ui.scope_rect() {
        rects.push(("scope".to_owned(), scope));
    }
    rects
}

#[test]
fn at_the_initial_size_nothing_is_clipped_or_overlapping_at_any_scale() {
    for ppp in [1.0, 1.5, 2.0] {
        let fx = Fixture::new(true);
        let mut h = harness_with(fx, 1040.0, 660.0, ppp);
        // With audio running, so that the scope and the meters take their room too.
        let mut rig = Rig::new(&ParamValues::default(), 48_000.0);
        rig.note_on(57);
        for _ in 0..6 {
            rig.block(&h.state().port.clone());
            h.run_steps(1);
        }
        assert!(h.state().ui.scope_rect().is_some(), "the scope is on screen");
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1040.0, 660.0)).shrink(4.0);
        let rects = control_rects(&h);
        for (name, r) in &rects {
            assert!(screen.contains_rect(*r), "scale {ppp}: {name} is clipped: {r:?}");
            assert!(r.width() >= 8.0 && r.height() >= 8.0, "scale {ppp}: {name} collapsed: {r:?}");
        }
        for (i, (a_name, a)) in rects.iter().enumerate() {
            for (b_name, b) in rects.iter().skip(i + 1) {
                assert!(!a.shrink(0.5).intersects(b.shrink(0.5)), "scale {ppp}: {a_name} {a:?} overlaps {b_name} {b:?}");
            }
        }
        // Large enough to hit: sliders and buttons.
        for id in sliders() {
            let r = h.get_by_role_and_label(Role::Slider, id.desc().label).rect();
            assert!(r.width() >= 90.0 && r.height() >= 14.0, "scale {ppp}: {} slider {r:?}", id.desc().label);
        }
        for m in Model::ALL {
            let r = h.state().ui.model_button_rect(m).unwrap();
            assert!(r.width() >= 60.0 && r.height() >= 24.0, "{r:?}");
        }
        // The pictures have real room.
        let portrait = h.state().ui.portrait_rect().unwrap();
        assert!(portrait.width() >= 500.0 && portrait.height() >= 250.0, "portrait {portrait:?}");
    }
}

#[test]
fn the_minimum_size_and_high_dpi_keep_every_control_reachable() {
    for (w, hgt, ppp) in [(760.0, 500.0, 1.0), (760.0, 500.0, 2.0), (2080.0, 1320.0, 1.0)] {
        let mut h = harness_with(Fixture::new(true), w, hgt, ppp);
        let rects = control_rects(&h);
        for (name, r) in &rects {
            assert!(r.width() >= 8.0 && r.height() >= 8.0, "{w}x{hgt}@{ppp}: {name} collapsed: {r:?}");
        }
        for (i, (a_name, a)) in rects.iter().enumerate() {
            for (b_name, b) in rects.iter().skip(i + 1) {
                assert!(!a.shrink(0.5).intersects(b.shrink(0.5)), "{w}x{hgt}@{ppp}: {a_name} {a:?} overlaps {b_name} {b:?}");
            }
        }
        // The upper part needs no scrolling even at the minimum size.
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w, hgt));
        for id in FLOW {
            assert!(screen.contains_rect(h.get_by_role_and_label(Role::Slider, id.desc().label).rect()), "{w}x{hgt}: {id:?}");
        }
        assert!(screen.contains_rect(h.state().ui.portrait_rect().unwrap()));
        // A control that is below the fold can be scrolled into view and used.
        for _ in 0..40 {
            let rect = h.get_by_role_and_label(Role::Slider, "Seed").rect();
            if rect.bottom() < hgt - 24.0 && rect.right() < w - 24.0 {
                break;
            }
            let delta = if rect.bottom() >= hgt - 24.0 { egui::vec2(0.0, -40.0) } else { egui::vec2(-40.0, 0.0) };
            // Over the portrait: the wheel scrolls the page there.
            h.hover_at(egui::pos2(w * 0.25, hgt * 0.4));
            h.event(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta,
                phase: egui::TouchPhase::Move,
                modifiers: egui::Modifiers::NONE,
                source: egui::MouseWheelSource::Wheel,
            });
            h.run_steps(8); // the scroll animates over a few frames
            h.remove_cursor();
            h.run_steps(2);
        }
        let rect = h.get_by_role_and_label(Role::Slider, "Seed").rect();
        assert!(rect.bottom() < hgt && rect.right() < w, "{w}x{hgt}@{ppp}: Seed cannot be reached: {rect:?}");
        let (from, to) = slider_points(&h, "Seed", 0.1, 0.9);
        drag(&mut h, from, to);
        let seed = value(&h, P::Seed);
        assert!(seed > 40_000.0 && seed.fract() == 0.0, "{w}x{hgt}@{ppp}: the scrolled-to slider did not respond: {seed}");
    }
}

#[test]
fn dragging_a_slider_is_exactly_one_gesture() {
    let mut h = harness(Fixture::new(true));
    let before = value(&h, P::Width);
    let (from, to) = slider_points(&h, "Stereo Width", 0.4, 0.9);
    drag(&mut h, from, to);
    let events = h.state().port.take_events();
    assert!(well_formed(&events), "{events:?}");
    assert_eq!(events.first(), Some(&PortEvent::Begin(P::Width)));
    assert_eq!(events.last(), Some(&PortEvent::End(P::Width)));
    assert_eq!(begins(&events), 1, "one gesture for the whole drag");
    assert!(events.iter().filter(|e| matches!(e, PortEvent::Set(..))).count() >= 3);
    assert_eq!(sets(&events), vec![P::Width], "no other parameter was touched");
    let after = value(&h, P::Width);
    assert!(after > before + 0.3 && after <= 1.0, "{before} -> {after}");
    assert!(h.state().ui.dragging().is_none());
    // The value text follows.
    assert!(has_text(&h, &P::Width.desc().format_plain(after)));
}

#[test]
fn every_slider_takes_drag_wheel_keys_text_and_reset_as_whole_gestures() {
    let mut h = harness(Fixture::new(true));
    for id in sliders() {
        let d = id.desc();
        let check = |h: &Harness<'_, Fixture>, what: &str, gestures: usize| {
            let events = h.state().port.take_events();
            assert!(well_formed(&events), "{} {what}: {events:?}", d.key);
            assert_eq!(begins(&events), gestures, "{} {what}: {events:?}", d.key);
            assert!(sets(&events).iter().all(|s| *s == id), "{} {what}: another parameter was touched", d.key);
            let v = value(h, id);
            assert!(d.is_valid_plain(v), "{} {what}: {v} is not a valid value", d.key);
            for e in &events {
                if let PortEvent::Set(_, v) = e {
                    assert!(d.is_valid_plain(*v), "{} {what}: sent {v}", d.key);
                }
            }
            v
        };
        // Drag to the left part, then to the right part.
        let (from, to) = slider_points(&h, d.label, 0.5, 0.2);
        drag(&mut h, from, to);
        let low = check(&h, "drag down", 1);
        let (from, to) = slider_points(&h, d.label, 0.2, 0.7);
        drag(&mut h, from, to);
        let high = check(&h, "drag up", 1);
        assert!(high > low, "{}: {low} -> {high}", d.key);
        // The wheel: one notch, one complete edit, and the page does not scroll.
        let at = h.get_by_role_and_label(Role::Slider, d.label).rect().center();
        wheel(&mut h, at, true);
        let up = check(&h, "wheel up", 1);
        assert!(up > high, "{}: wheel up {high} -> {up}", d.key);
        if d.is_stepped() {
            assert_eq!(up, high + 1.0, "{}: one notch is one step", d.key);
        }
        wheel(&mut h, at, false);
        let down = check(&h, "wheel down", 1);
        assert!(down < up);
        assert_eq!(h.get_by_role_and_label(Role::Slider, d.label).rect().center(), at, "{}: the wheel did not scroll the page", d.key);
        // Keyboard: focus the slider and step it with the arrow keys.
        h.get_by_role_and_label(Role::Slider, d.label).focus();
        h.run();
        h.key_press(egui::Key::ArrowRight);
        h.run();
        let right = check(&h, "arrow right", 1);
        assert!(right > down, "{}: arrow right {down} -> {right}", d.key);
        if d.is_stepped() {
            assert_eq!(right, down + 1.0, "{}: one key press is one step", d.key);
        }
        h.key_press(egui::Key::ArrowLeft);
        h.run();
        assert!(check(&h, "arrow left", 1) < right);
        // Text: the control's own text for a value parses back to it.
        let want = d.sanitize_plain(d.to_plain(0.31)).unwrap();
        type_value(&mut h, d.label, &d.format_plain(want));
        let typed = check(&h, "text", 1);
        let tolerance = if d.is_stepped() { 0.0 } else { 0.02 * (d.max - d.min).abs().max(want.abs()) };
        assert!((typed - want).abs() <= tolerance, "{}: typed {:?}, got {typed}", d.key, d.format_plain(want));
        // Double click on the name: back to the default, exactly.
        let at = h.get_by_role_and_label(Role::Label, d.label).rect().center();
        double_click(&mut h, at);
        let events = h.state().port.take_events();
        assert_eq!(events, vec![PortEvent::Begin(id), PortEvent::Set(id, d.default), PortEvent::End(id)], "{}", d.key);
        assert_eq!(value(&h, id), d.default);
        // A single click on the name does nothing.
        h.get_by_role_and_label(Role::Label, d.label).click();
        h.run();
        assert!(h.state().port.take_events().is_empty());
    }
    // Tab moves the focus to another control.
    h.get_by_role_and_label(Role::Slider, "Rate").focus();
    h.run();
    assert!(h.get_by_role_and_label(Role::Slider, "Rate").is_focused());
    h.key_press(egui::Key::Tab);
    h.run();
    assert!(!h.get_by_role_and_label(Role::Slider, "Rate").is_focused());
}

#[test]
fn typed_values_take_units_clamp_and_reject_nonsense() {
    let mut h = harness(Fixture::new(true));
    type_value(&mut h, "Attack", "1.5 s");
    assert_eq!(value(&h, P::Attack), 1500.0);
    type_value(&mut h, "Rate", "2x");
    assert_eq!(value(&h, P::Rate), 2.0);
    type_value(&mut h, "Output", "-12 dB");
    assert_eq!(value(&h, P::OutputDb), -12.0);
    type_value(&mut h, "Seed", "77.6");
    assert_eq!(value(&h, P::Seed), 78.0, "a seed is a whole number");
    type_value(&mut h, "Release", "90 s");
    assert_eq!(value(&h, P::Release), 20_000.0, "out of range is clamped to the end");
    let events = h.state().port.take_events();
    assert!(well_formed(&events) && begins(&events) == 5, "{events:?}");
    // Nonsense changes nothing and says so.
    let before = values(&h);
    type_value(&mut h, "Dynamics", "lots");
    assert_eq!(values(&h), before);
    assert!(h.state().port.take_events().is_empty());
    assert!(has_text(&h, "is not a value for Dynamics"), "status: {}", h.state().ui.status);
    // Escape, or an empty field, cancels.
    h.get_by_label_contains("Dynamics value").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::TextInput, "Dynamics").type_text("0.5");
    h.run();
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert_eq!(values(&h), before);
    assert!(h.query_by_role_and_label(Role::TextInput, "Dynamics").is_none(), "the field closed");
    assert!(h.state().port.take_events().is_empty());
}

#[test]
fn model_mode_and_seed_are_latched_selectors_that_work_while_a_note_plays() {
    let mut h = harness(Fixture::new(true));
    let port = h.state().port.clone();
    // A Rössler / Tuned note is sounding.
    let mut rig = Rig::new(&ParamValues::default(), 48_000.0);
    rig.note_on(57);
    for _ in 0..8 {
        rig.block(&port);
        h.run_steps(1);
    }
    assert!(h.state().ui.portrait().unwrap().live);
    port.take_events();
    // Choose another system and another mode for the next note.
    h.get_by_label("Lorenz").click();
    h.run();
    assert_eq!(port.take_events(), vec![PortEvent::Begin(P::Model), PortEvent::Set(P::Model, 0.0), PortEvent::End(P::Model)]);
    h.get_by_label("Orbit").click();
    h.run();
    assert_eq!(port.take_events(), vec![PortEvent::Begin(P::Mode), PortEvent::Set(P::Mode, 0.0), PortEvent::End(P::Mode)]);
    assert!(has_text(&h, "Next note: Lorenz · Orbit"));
    assert!(has_text(&h, NEXT_NOTE), "the selectors say when they apply");
    // The sounding note keeps its system: the engine was not told to change the voice, and
    // the portrait still shows the Rössler voice it is tracing.
    for _ in 0..4 {
        rig.block(&port);
        h.run_steps(1);
    }
    let view = h.state().ui.portrait().unwrap().clone();
    assert!(view.live && view.model == Model::Rossler && view.serial == Some(0));
    assert!(has_text(&h, "Rössler · live · voice 0"));
    // The coefficient read-out next to Dynamics is for the system the next note will use.
    assert!(has_text(&h, "Lorenz ρ = "));
    // Clicking the selected button again sends nothing.
    h.get_by_label("Lorenz").click();
    h.run();
    assert!(port.take_events().is_empty());
    // In Orbit, Influence says it does nothing, and still edits through the host.
    assert!(has_text(&h, INFLUENCE_IN_ORBIT));
    let (from, to) = slider_points(&h, "Influence", 0.2, 0.9);
    drag(&mut h, from, to);
    let events = port.take_events();
    assert!(well_formed(&events) && begins(&events) == 1 && sets(&events) == vec![P::Influence], "{events:?}");
    assert!(value(&h, P::Influence) > 0.8);
    h.get_by_label("Tuned").click();
    h.run();
    assert!(!has_text(&h, INFLUENCE_IN_ORBIT), "in Tuned the note is gone");
    // Seed: typed as a whole number, for the next note.
    port.take_events();
    type_value(&mut h, "Seed", "4242");
    assert_eq!(port.take_events(), vec![PortEvent::Begin(P::Seed), PortEvent::Set(P::Seed, 4242.0), PortEvent::End(P::Seed)]);
    assert!(has_text(&h, "next note"));
    // Double click on "Attractor": the default system again.
    let at = h.get_by_role_and_label(Role::Label, "Attractor").rect().center();
    double_click(&mut h, at);
    assert_eq!(value(&h, P::Model), 1.0);
    // Every third of the way: Thomas.
    h.get_by_label("Thomas").click();
    h.run();
    assert_eq!(value(&h, P::Model), 2.0);
    assert!(has_text(&h, "Thomas b = "));
}

#[test]
fn the_coefficient_readout_is_the_models_own_map() {
    let mut h = harness(Fixture::new(true));
    for model in Model::ALL {
        for u in [0.0, 0.25, model.canonical_u(), 1.0] {
            h.state().port.host_sets(P::Model, model.index() as f64);
            h.state().port.host_sets(P::Dynamics, u);
            h.run();
            let want = format!("{} {} = {:.4}", model.name(), model.coefficient_symbol(), model.coefficient(u));
            assert!(has_text(&h, &want), "missing {want:?}");
        }
    }
    assert!(has_text(&h, "Thomas b = 0.1800"));
}

#[test]
fn choosing_presets_reports_exactly_the_changed_parameters() {
    let mut h = harness(Fixture::new(true));
    for name in ["Butterfly Engine", "Cyclic Glass", "Spiral Bass"] {
        let before = values(&h);
        choose_preset(&mut h, name);
        let preset = FACTORY.iter().find(|p| p.name == name).unwrap().values();
        let events = h.state().port.take_events();
        assert!(well_formed(&events), "{events:?}");
        let changed: Vec<P> = P::ALL.iter().copied().filter(|id| before.get(*id) != preset.get(*id)).collect();
        assert_eq!(sets(&events), changed, "{name}: every changed parameter is reported once, nothing else");
        assert_eq!(begins(&events), changed.len());
        assert_eq!(values(&h), preset, "{name}: exact factory data");
        assert!(has_text(&h, &format!("Loaded {name}")));
        h.get_by_role_and_label(Role::ComboBox, &format!("Preset: {name}"));
    }
    // From a patch that shares no value with a preset, all fourteen are sent.
    let odd = ParamValues(std::array::from_fn(|i| {
        let d = &DESCRIPTORS[i];
        let v = d.sanitize_plain(d.to_plain(0.777)).unwrap();
        if v == FACTORY[0].values[i] {
            d.sanitize_plain(d.to_plain(0.123)).unwrap()
        } else {
            v
        }
    }));
    h.state().port.host_restores(&odd);
    h.run();
    h.state().port.take_events();
    choose_preset(&mut h, FACTORY[0].name);
    let events = h.state().port.take_events();
    assert_eq!(sets(&events), P::ALL.to_vec(), "all 14 values are applied as gestures");
    assert!(well_formed(&events) && begins(&events) == 14);
    assert_eq!(values(&h), FACTORY[0].values());
    // Previous / next walk the factory list and wrap.
    h.get_by_label("<").click();
    h.run();
    assert_eq!(values(&h), FACTORY[FACTORY.len() - 1].values(), "previous from the first preset wraps to the last");
    h.get_by_label(">").click();
    h.run();
    assert_eq!(values(&h), FACTORY[0].values());
    h.get_by_label(">").click();
    h.run();
    assert_eq!(values(&h), FACTORY[1].values());
    // Selecting the preset that is already loaded sends nothing.
    h.state().port.take_events();
    choose_preset(&mut h, FACTORY[1].name);
    assert!(h.state().port.take_events().is_empty());
    // An edit makes it a custom patch; the selector says so.
    let (from, to) = slider_points(&h, "Stereo Width", 0.2, 0.8);
    drag(&mut h, from, to);
    h.get_by_role_and_label(Role::ComboBox, "Preset: Custom patch");
    // Every factory preset is a valid patch the picker can show.
    for p in FACTORY.iter() {
        assert!(p.values().is_valid(), "{}", p.name);
    }
}

/// VST3 carries values in normalized form, and the round trip changes the
/// last bits of the logarithmic parameters. The preset is still that preset,
/// however often it makes the trip; any other value is not, however close.
#[test]
fn a_factory_preset_is_recognised_after_the_normalized_round_trip_and_nothing_else_is() {
    let mut inexact = 0;
    for (i, preset) in FACTORY.iter().enumerate() {
        let exact = preset.values();
        let mut double = exact;
        let mut single = exact;
        for d in DESCRIPTORS.iter() {
            let n = d.to_normalized(exact.get(d.id));
            double.set(d.id, d.sanitize_normalized(n).unwrap());
            single.set(d.id, d.sanitize_normalized(n as f32 as f64).unwrap());
        }
        inexact += usize::from(double != exact);
        for (what, mut v) in [("exact", exact), ("double", double), ("single", single)] {
            for trip in 0..10 {
                assert_eq!(matching_factory(&v), Some(i), "{} ({what}, {trip} more round trips)", preset.name);
                for d in DESCRIPTORS.iter() {
                    assert_eq!(d.format_plain(v.get(d.id)), d.format_plain(exact.get(d.id)), "{} ({what}): {}", preset.name, d.key);
                    v.set(d.id, d.sanitize_normalized(d.to_normalized(v.get(d.id))).unwrap());
                }
            }
        }
        // Anything else is another patch. The values are put in place as they are: what may not reach
        // the patch (a value that is not a number, or out of range) must not be taken for it either.
        let custom = |d: &ParamDesc, x: f64, what: &str| {
            let mut v = exact;
            v.0[d.id.index()] = x;
            assert_eq!(matching_factory(&v), None, "{} with {} = {x:?} ({what})", preset.name, d.key);
        };
        for d in DESCRIPTORS.iter() {
            for x in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, d.min - 1.0, d.max + 1.0, d.min.next_down(), d.max.next_up()] {
                custom(d, x, "invalid");
            }
            let v = exact.get(d.id);
            let n = d.to_normalized(v);
            let inexact = d.mapping == Mapping::Log && v != d.min && v != d.max;
            for (from, carried) in [(v, n), (d.to_plain(n as f32 as f64), n as f32 as f64)] {
                if d.is_stepped() || !inexact {
                    custom(d, from.next_up(), "the next number");
                    custom(d, from.next_down(), "the number before");
                }
                if !d.is_stepped() {
                    custom(d, d.to_plain(if carried < 0.5 { carried + 1.0e-9 } else { carried - 1.0e-9 }), "a billionth of the range away");
                }
                // Where an allowance is needed, nothing inside it may look different.
                if inexact {
                    for e in [-16.0 * f64::EPSILON, 16.0 * f64::EPSILON] {
                        assert_eq!(d.format_plain(d.to_plain(carried + e)), d.format_plain(v), "{}: {}", preset.name, d.key);
                    }
                }
            }
        }
        // One step of what the value text shows, or of a whole-number parameter, is another patch.
        for d in DESCRIPTORS.iter() {
            let v = exact.get(d.id);
            let step = if d.is_stepped() { 1.0 } else { 10f64.powi(-(d.decimals as i32)) };
            let moved = exact.with(d.id, if v + step <= d.max { v + step } else { v - step });
            assert_eq!(matching_factory(&moved), None, "{} with another {}", preset.name, d.key);
        }
    }
    assert!(inexact > 0, "the round trip is exact now: this test no longer shows anything");

    // The picker shows the name, and "next" goes on from there.
    let i = FACTORY.iter().position(|p| p.name == "Spiral Bass").unwrap();
    let mut reopened = FACTORY[i].values();
    for d in DESCRIPTORS.iter() {
        reopened.set(d.id, d.sanitize_normalized(d.to_normalized(reopened.get(d.id))).unwrap());
    }
    let mut h = harness(Fixture::with_values(&reopened, true));
    h.get_by_role_and_label(Role::ComboBox, "Preset: Spiral Bass");
    h.get_by_label(">").click();
    h.run();
    assert_eq!(values(&h), FACTORY[i + 1].values());
}

/// The arrows go to the neighbour of the preset that was loaded last, also
/// when a control was changed since: reloading the same preset left the
/// player with the sound they were moving away from.
#[test]
fn the_arrows_step_to_the_neighbour_also_after_an_edit() {
    let n = FACTORY.len();
    for i in 0..n {
        for (arrow, to) in [(">", (i + 1) % n), ("<", (i + n - 1) % n)] {
            let mut h = harness(Fixture::with_values(&FACTORY[i].values(), true));
            let (from, at) = slider_points(&h, "Dynamics", 0.2, 0.47);
            drag(&mut h, from, at);
            h.get_by_role_and_label(Role::ComboBox, "Preset: Custom patch");
            h.get_by_label(arrow).click();
            h.run();
            assert_eq!(values(&h), FACTORY[to].values(), "{arrow} from an edited {}", FACTORY[i].name);
            h.get_by_role_and_label(Role::ComboBox, &format!("Preset: {}", FACTORY[to].name));
        }
    }
    // Automation from the host is an edit like any other.
    let mut h = harness(Fixture::with_values(&FACTORY[3].values(), true));
    h.state().port.host_sets(P::Rate, 0.3);
    h.run();
    h.get_by_label(">").click();
    h.run();
    assert_eq!(values(&h), FACTORY[4].values());
    // An editor opened on a patch that is no preset starts at the ends of the list.
    let custom = FACTORY[7].values().with(P::Rate, 0.3);
    for (arrow, to) in [(">", 0), ("<", n - 1)] {
        let mut h = harness(Fixture::with_values(&custom, true));
        h.get_by_label(arrow).click();
        h.run();
        assert_eq!(values(&h), FACTORY[to].values(), "{arrow} from a patch that is no preset");
    }
}

/// A preset the plugin refused, or took only in part, was not loaded: the
/// next press of an arrow tries the same one again instead of skipping it.
#[test]
fn a_refused_preset_does_not_move_the_arrows_on() {
    let i = FACTORY.iter().position(|p| p.name == "Spiral Bass").unwrap();
    for (arrow, to) in [(">", i + 1), ("<", i - 1)] {
        for partly in [false, true] {
            let mut h = harness(Fixture::with_values(&FACTORY[i].values(), true));
            let (from, at) = slider_points(&h, "Dynamics", 0.2, 0.47);
            drag(&mut h, from, at);
            let edited = values(&h);
            h.get_by_role_and_label(Role::ComboBox, "Preset: Custom patch");
            let refuse = |h: &Harness<'_, Fixture>, on: bool| {
                let port = &h.state().port;
                if partly { &port.refuse_values } else { &port.refuse }.store(on, Ordering::Relaxed);
            };
            refuse(&h, true);
            // Twice by the arrow, then another one from the list.
            for _ in 0..2 {
                h.get_by_label(arrow).click();
                h.run();
                assert!(has_text(&h, "Not loaded completely"));
            }
            choose_preset(&mut h, "Labyrinth");
            assert_eq!(values(&h), edited, "nothing was taken");
            refuse(&h, false);
            h.get_by_label(arrow).click();
            h.run();
            assert_eq!(values(&h), FACTORY[to].values(), "{arrow}: the neighbour of Spiral Bass, not one further");
        }
    }
}

/// Presses near the left end of `rect`, moves to the right end and releases there.
fn moving_click(h: &mut Harness<'_, Fixture>, rect: egui::Rect) {
    let (from, to) = (rect.left_center() + egui::vec2(2.0, 0.0), rect.right_center() - egui::vec2(2.0, 0.0));
    assert!(from.distance(to) > 10.0, "further than the toolkit lets a click move: {rect:?}");
    drag(h, from, to);
}

/// A button acts when it is pressed and released on it, however far the
/// pointer moved on the button and however long the press was. Released
/// anywhere else, it does nothing.
#[test]
fn a_button_pressed_with_a_moving_or_resting_pointer_still_acts() {
    let mut h = tall(Fixture::with_values(&FACTORY[5].values(), true));
    let next = h.get_by_label(">").rect();
    let previous = h.get_by_label("<").rect();
    moving_click(&mut h, next);
    assert_eq!(values(&h), FACTORY[6].values(), "next, once");
    moving_click(&mut h, previous);
    moving_click(&mut h, previous);
    assert_eq!(values(&h), FACTORY[4].values(), "previous, once per press");
    // Held for more than a second (50 ms per frame).
    press(&mut h, next.center());
    h.run_steps(30);
    assert_eq!(values(&h), FACTORY[4].values(), "nothing happens before the release");
    release(&mut h, next.center());
    assert_eq!(values(&h), FACTORY[5].values(), "a long press");

    // The other mouse buttons do nothing.
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: next.center(),
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        h.run_steps(30);
    }
    assert_eq!(values(&h), FACTORY[5].values(), "the secondary button");

    // Taken back: released off the button. And a drag that began elsewhere does not press it.
    h.state().port.take_events();
    drag(&mut h, next.center(), next.center() + egui::vec2(0.0, 60.0));
    drag(&mut h, next.center(), previous.center());
    let (slider, _) = slider_points(&h, "Velocity", 0.5, 0.5);
    drag(&mut h, slider, next.center());
    assert!(sets(&h.state().port.take_events()).iter().all(|id| *id == P::Velocity), "no preset was loaded");

    // The other buttons follow the same rule.
    let thomas = h.state().ui.model_button_rect(Model::Thomas).unwrap();
    moving_click(&mut h, thomas);
    assert_eq!(value(&h, P::Model), Model::Thomas.index() as f64);
    let orbit = h.state().ui.mode_button_rect(Mode::Orbit).unwrap();
    moving_click(&mut h, orbit);
    assert_eq!(value(&h, P::Mode), Mode::Orbit.index() as f64);
    let panic = h.state().ui.panic_rect().unwrap();
    moving_click(&mut h, panic);
    assert_eq!(h.state().port.panics.load(Ordering::Acquire), 1);
    let plane = h.get_by_label("Plane YZ").rect();
    moving_click(&mut h, plane);
    assert_eq!(h.state().ui.plane(), Plane::YZ);
    let library = h.get_by_label("Save / Load").rect();
    moving_click(&mut h, library);
    h.get_by_label("No saved presets yet");
    let field = h.get_by_label_contains("Velocity value").rect();
    moving_click(&mut h, field);
    assert!(h.get_by_role_and_label(Role::TextInput, "Velocity").is_focused());
    h.key_press(egui::Key::Escape);
    h.run();
    // The picker opens, takes a choice and closes.
    let picker = h.get_by_role(Role::ComboBox).rect();
    moving_click(&mut h, picker);
    let item = h.get_by_label("Labyrinth").rect();
    moving_click(&mut h, item);
    h.get_by_role_and_label(Role::ComboBox, "Preset: Labyrinth");
    assert!(h.query_by_label("Alien Reed").is_none(), "the list closed");
    assert!(well_formed(&h.state().port.take_events()));
}

/// The name goes with the first edit, however small. 0.125 is the middle
/// between two value texts, so a step of a ten-millionth changes what the Rate
/// field shows; the next number after Width 0.1 shows the same and is still
/// neither the preset's value nor anything a host could have made of it.
#[test]
fn a_typed_edit_makes_a_custom_patch_however_small_it_is() {
    let cases = [
        ("Slow Collapse", P::Rate, "Rate", "0.1250001", ["0.12x", "0.13x"]),
        ("Spiral Bass", P::Width, "Stereo Width", "0.10000000000000002", ["0.100", "0.100"]),
    ];
    for (name, id, label, typed, texts) in cases {
        let preset = FACTORY.iter().find(|p| p.name == name).unwrap();
        let mut h = harness(Fixture::with_values(&preset.values(), true));
        h.get_by_role_and_label(Role::ComboBox, &format!("Preset: {name}"));
        assert_eq!(id.desc().format_plain(values(&h).get(id)), texts[0]);
        type_value(&mut h, label, typed);
        let now = values(&h).get(id);
        assert_eq!(now, typed.parse::<f64>().unwrap(), "{name}: the edit is stored as typed");
        assert_ne!(now, preset.values().get(id));
        assert_eq!(id.desc().format_plain(now), texts[1]);
        assert!(h.query_by_label(&format!("Preset: {name}")).is_none(), "the edited patch still carries the name {name}");
        h.get_by_role_and_label(Role::ComboBox, "Preset: Custom patch");
    }
}

/// Gives the editor `events` in one frame. (`Harness::event` gives every event a frame of its own.)
fn frame(h: &mut Harness<'_, Fixture>, events: &[egui::Event]) {
    h.input_mut().events.extend_from_slice(events);
    h.step();
}

/// Frames enough for a handful of presses that arrived together: each gets
/// its own, which is more than `Harness::run` allows for settling.
fn settle(h: &mut Harness<'_, Fixture>) {
    h.run_steps(12);
}

/// What a press does is decided by where it began and ended, and by nothing
/// else: not by the distance moved, and not by how the window system's events
/// fall into frames. Every gesture is played in every way of cutting it up.
#[test]
fn a_press_means_the_same_however_its_events_fall_into_frames() {
    use egui::Event::{PointerGone, PointerMoved};
    let mut h = harness(Fixture::new(true));
    let panic = h.state().ui.panic_rect().unwrap();
    let (left, right) = (panic.left_center() + egui::vec2(2.0, 0.0), panic.right_center() - egui::vec2(1.5, 0.0));
    // Closer to the press than the distance the toolkit lets a click move, but not on the button.
    let outside = panic.right_center() + egui::vec2(1.5, 0.0);
    let far = h.get_by_label("ATTRACTOR").rect().center();
    let button =
        |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    let (down, up) = (|at| button(at, true), |at| button(at, false));
    let gestures = [
        ("a plain click", vec![PointerMoved(left), down(left), up(left)], 1),
        ("moved on the button", vec![PointerMoved(left), down(left), PointerMoved(right), up(right)], 1),
        ("moved, released, moved away", vec![PointerMoved(left), down(left), PointerMoved(right), up(right), PointerMoved(far)], 1),
        ("released just outside", vec![PointerMoved(right), down(right), PointerMoved(outside), up(outside)], 0),
        ("released far away", vec![PointerMoved(left), down(left), PointerMoved(far), up(far)], 0),
        ("released outside, then back", vec![PointerMoved(right), down(right), PointerMoved(outside), up(outside), PointerMoved(right)], 0),
        ("left the button and came back", vec![down(left), PointerMoved(far), PointerMoved(right), up(right)], 1),
        ("left the window and came back", vec![down(left), PointerGone, PointerMoved(right), up(right)], 1),
        ("pressed just outside", vec![PointerMoved(outside), down(outside), PointerMoved(right), up(right)], 0),
        ("pressed elsewhere", vec![PointerMoved(far), down(far), PointerMoved(left), up(left)], 0),
        ("taken back, then meant", vec![down(left), up(far), down(right), up(right)], 1),
        ("clicked, then clicked elsewhere", vec![down(left), up(left), down(far), up(far)], 1),
        ("clicked twice", vec![down(left), up(left), down(left), up(left)], 2),
        ("clicked twice, moving", vec![down(left), PointerMoved(right), up(right), down(right), PointerMoved(left), up(left)], 2),
        ("clicked, taken back, clicked", vec![down(left), up(left), down(right), up(outside), down(left), up(left)], 2),
    ];
    for (what, events, times) in gestures {
        for cuts in 0..1u32 << (events.len() - 1) {
            frame(&mut h, &[PointerMoved(far)]);
            settle(&mut h);
            let before = h.state().port.panics.load(Ordering::Acquire);
            play_cut(&mut h, &events, cuts);
            let acted = h.state().port.panics.load(Ordering::Acquire) - before;
            assert_eq!(acted, times, "{what}, cut into frames as {cuts:#b}");
        }
    }
    assert!(h.state().port.take_events().is_empty(), "no control was touched");

    // The same at the edge of an arrow: no preset is loaded, no edit is lost. And with motion after the release.
    let (from, at) = slider_points(&h, "Dynamics", 0.2, 0.47);
    drag(&mut h, from, at);
    let edited = values(&h);
    let next = h.get_by_label(">").rect();
    let (inside, outside) = (next.right_center() - egui::vec2(1.5, 0.0), next.right_center() + egui::vec2(1.5, 0.0));
    frame(&mut h, &[PointerMoved(inside), down(inside)]);
    frame(&mut h, &[PointerMoved(outside), up(outside)]);
    settle(&mut h);
    assert_eq!(values(&h), edited, "released outside the arrow");
    let start = next.left_center() + egui::vec2(1.5, 0.0);
    frame(&mut h, &[PointerMoved(start), down(start), PointerMoved(inside), up(inside), PointerMoved(far)]);
    settle(&mut h);
    assert!(FACTORY.iter().any(|p| p.values() == values(&h)), "the arrow acted");
}

fn primary(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE }
}

/// A key press as the window layer reports it: a key that writes something is followed by its text.
fn key_press(key: egui::Key) -> Vec<egui::Event> {
    let event = |pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
    let text = (key == egui::Key::Space).then(|| egui::Event::Text(" ".into()));
    [Some(event(true)), text, Some(event(false))].into_iter().flatten().collect()
}

/// Plays `events`, ending a frame after event `k` if bit `k` of `cuts` is set.
fn play_cut(h: &mut Harness<'_, Fixture>, events: &[egui::Event], cuts: u32) {
    let mut from = 0;
    for to in 1..=events.len() {
        if to == events.len() || cuts & (1 << (to - 1)) != 0 {
            frame(h, &events[from..to]);
            from = to;
        }
    }
    settle(h);
}

fn click(pos: egui::Pos2) -> [egui::Event; 3] {
    [egui::Event::PointerMoved(pos), primary(pos, true), primary(pos, false)]
}

/// Presses that arrive together all count, and take effect in the order they
/// were made, exactly as if each had had a frame of its own.
#[test]
fn presses_that_arrive_in_one_frame_act_one_after_the_other() {
    let at = |name: &str| FACTORY.iter().position(|p| p.name == name).unwrap();
    let spiral = || harness(Fixture::with_values(&FACTORY[at("Spiral Bass")].values(), true));
    let h = spiral();
    let (next, previous) = (h.get_by_label(">").rect().center(), h.get_by_label("<").rect().center());
    let model = |m| h.state().ui.model_button_rect(m).unwrap().center();
    let (lorenz, rossler, thomas) = (model(Model::Lorenz), model(Model::Rossler), model(Model::Thomas));
    // Plays the presses together, and one by one; both must send the host the same edits.
    let play = |presses: &[Vec<egui::Event>], focus: Option<&str>| {
        let mut ends = Vec::new();
        for together in [true, false] {
            let mut h = spiral();
            if let Some(label) = focus {
                h.get_by_label(label).focus();
                settle(&mut h);
            }
            if together {
                frame(&mut h, &presses.concat());
            } else {
                for p in presses {
                    for e in p {
                        frame(&mut h, std::slice::from_ref(e));
                    }
                    settle(&mut h);
                }
            }
            settle(&mut h);
            ends.push((values(&h), h.state().port.take_events()));
        }
        assert!(well_formed(&ends[0].1));
        assert_eq!(ends[0], ends[1], "together, and one by one");
        ends.swap_remove(0)
    };
    let c = |pos| click(pos).to_vec();

    let (patch, events) = play(&[c(next), c(next)], None);
    assert_eq!(patch, FACTORY[at("Period Doubling")].values(), "two steps from Spiral Bass");
    let seeds: Vec<f64> = events.iter().filter_map(|e| if let PortEvent::Set(P::Seed, v) = e { Some(*v) } else { None }).collect();
    let seed = |name| FACTORY[at(name)].values().get(P::Seed);
    assert_eq!(seeds, [seed("Folded Signal"), seed("Period Doubling")], "both presets were loaded");
    assert_eq!(play(&[c(next), c(next), c(previous)], None).0, FACTORY[at("Folded Signal")].values());

    // The last of several different buttons wins, whichever the editor draws first.
    assert_eq!(play(&[c(thomas), c(lorenz)], None).0.model(), Model::Lorenz);
    assert_eq!(play(&[c(lorenz), c(thomas)], None).0.model(), Model::Thomas);
    let other = [(lorenz, Model::Lorenz), (rossler, Model::Rossler), (thomas, Model::Thomas)];
    let folded = FACTORY[at("Folded Signal")].values();
    let (pos, model) = *other.iter().find(|(_, m)| *m != folded.model()).unwrap();
    assert_eq!(play(&[c(next), c(pos)], None).0, folded.with(P::Model, model.index() as f64), "the preset, then the model");
    assert_eq!(play(&[c(pos), c(next)], None).0, folded, "the model, then the preset");

    // The keyboard too, also mixed with the pointer.
    let enter = || key_press(egui::Key::Enter);
    assert_eq!(play(&[enter(), enter()], Some(">")).0, FACTORY[at("Period Doubling")].values());
    assert_eq!(play(&[enter(), key_press(egui::Key::Space), c(next)], Some(">")).0, FACTORY[at("Spiral Bass") + 3].values());
}

/// Only the editor opens and closes the preset list: with a press and release
/// on its button, by a choice, by a press outside, and with Escape. A press
/// that was taken back changes nothing, whichever state the list is in.
#[test]
fn the_preset_list_opens_and_closes_by_the_editors_presses_only() {
    use egui::Event::PointerMoved;
    let mut h = harness(Fixture::with_values(&FACTORY[5].values(), true));
    let picker = h.get_by_role(Role::ComboBox).rect();
    let far = h.get_by_label("ATTRACTOR").rect().center();
    let (left, right) = (picker.left_center() + egui::vec2(2.0, 0.0), picker.right_center() - egui::vec2(1.5, 0.0));
    let outside = picker.right_center() + egui::vec2(1.5, 0.0);
    let open = |h: &Harness<'_, Fixture>| h.query_by_label("Alien Reed").is_some();
    let toggles: [(&str, Vec<egui::Event>); 4] = [
        ("a click", click(left).to_vec()),
        ("a moving press", vec![PointerMoved(left), primary(left, true), PointerMoved(right), primary(right, false)]),
        ("moved away after the release", vec![PointerMoved(left), primary(left, true), primary(right, false), PointerMoved(far)]),
        ("three clicks", [click(left), click(left), click(left)].concat()),
    ];
    let edge = vec![PointerMoved(right), primary(right, true), PointerMoved(outside), primary(outside, false)];
    let cancelled = [
        ("released just outside", edge),
        ("released far away", vec![PointerMoved(left), primary(left, true), PointerMoved(far), primary(far, false)]),
        ("two clicks", [click(left), click(left)].concat()),
    ];
    for split in [false, true] {
        let play = |h: &mut Harness<'_, Fixture>, events: &[egui::Event], steady: Option<bool>| {
            for part in events.chunks(if split { 1 } else { events.len() }) {
                frame(h, part);
                if let Some(state) = steady {
                    assert_eq!(open(h), state, "the list does not even flicker");
                }
            }
            settle(h);
        };
        for (what, events) in &toggles {
            for state in [false, true] {
                assert_eq!(open(&h), state, "before {what}");
                play(&mut h, events, None);
                assert_eq!(open(&h), !state, "{what}, split: {split}");
            }
        }
        for state in [false, true] {
            for (what, events) in &cancelled {
                assert_eq!(open(&h), state);
                play(&mut h, events, (*what != "two clicks").then_some(state));
                assert_eq!(open(&h), state, "{what}, open before: {state}, split: {split}");
            }
            // Leaves the list open for the second round, closed after it.
            play(&mut h, &click(left), None);
        }

        // An open list: a press inside that chooses nothing keeps it, one outside closes it, Escape too.
        play(&mut h, &click(left), None);
        let (first, second) = (h.get_by_label("Alien Reed").rect(), h.get_by_label("Labyrinth").rect());
        play(
            &mut h,
            &[PointerMoved(first.center()), primary(first.center(), true), PointerMoved(second.center()), primary(second.center(), false)],
            None,
        );
        assert!(open(&h), "pressed on one preset, released on another: nothing was chosen");
        play(&mut h, &click(far), None);
        assert!(!open(&h), "pressed elsewhere");
        play(&mut h, &click(left), None);
        h.key_press(egui::Key::Escape);
        settle(&mut h);
        assert!(!open(&h), "Escape");
        assert!(h.state().port.take_events().is_empty(), "no preset was loaded so far");

        // A choice loads the preset, closes the list, and goes to nothing below it.
        play(&mut h, &click(left), None);
        let item = h.get_by_label("Labyrinth").rect().center();
        play(&mut h, &click(item), None);
        assert!(!open(&h), "chosen");
        h.get_by_role_and_label(Role::ComboBox, "Preset: Labyrinth");
        assert_eq!(values(&h), FACTORY.iter().find(|p| p.name == "Labyrinth").unwrap().values());
        h.state().port.host_restores(&FACTORY[5].values());
        settle(&mut h);
        let _ = h.state().port.take_events();
    }
    // With the list open, a button outside acts and closes it.
    frame(&mut h, &click(left));
    settle(&mut h);
    assert!(open(&h));
    let next = h.get_by_label(">").rect().center();
    frame(&mut h, &click(next));
    settle(&mut h);
    assert!(!open(&h));
    assert_eq!(values(&h), FACTORY[6].values());
}

/// Escape has its place among the presses too. It closes the list, and it takes
/// back a press that is still held, on the list's button as on any other.
#[test]
fn escape_acts_in_its_place_among_the_presses() {
    use egui::Event::PointerMoved;
    let mut h = harness(Fixture::with_values(&FACTORY[5].values(), true));
    let at = h.get_by_role(Role::ComboBox).rect().center();
    let (panic, far) = (h.state().ui.panic_rect().unwrap().center(), h.get_by_label("ATTRACTOR").rect().center());
    let open = |h: &Harness<'_, Fixture>| h.query_by_label("Alien Reed").is_some();
    let escape = key_press(egui::Key::Escape);
    let (down, up) = (vec![PointerMoved(at), primary(at, true)], vec![primary(at, false)]);
    let click = click(at).to_vec();
    // What happens, and whether the list is open at the end if it was closed, or open, before.
    let sequences = [
        ("Escape while the button is held", vec![&down, &escape, &up], [false, false]),
        ("Escape after the release", vec![&down, &up, &escape], [false, false]),
        ("Escape before the press", vec![&escape, &down, &up], [true, true]),
        ("taken back, then meant", vec![&down, &escape, &up, &click], [true, true]),
        ("click, Escape, click", vec![&click, &escape, &click], [true, true]),
    ];
    let play = |what: &str, events: &[egui::Event], before: bool, end: bool| {
        let mut h = harness(Fixture::with_values(&FACTORY[5].values(), true));
        for cuts in 0..1u32 << (events.len() - 1) {
            if open(&h) != before {
                frame(&mut h, &click);
                settle(&mut h);
            }
            assert_eq!(open(&h), before);
            play_cut(&mut h, events, cuts);
            assert_eq!(open(&h), end, "{what}, open before: {before}, cut into frames as {cuts:#b}");
        }
    };
    std::thread::scope(|s| {
        for (what, parts, ends) in sequences {
            let events: Vec<egui::Event> = parts.into_iter().flatten().cloned().collect();
            for before in [false, true] {
                let (play, events) = (&play, events.clone());
                s.spawn(move || play(what, &events, before, ends[usize::from(before)]));
            }
        }
    });
    // Any other button: the press is taken back, and the next one counts.
    let held = [&[PointerMoved(panic), primary(panic, true)][..], &escape, &[primary(panic, false), PointerMoved(far)]].concat();
    for cuts in 0..1u32 << (held.len() - 1) {
        play_cut(&mut h, &held, cuts);
        assert_eq!(h.state().port.panics.load(Ordering::Acquire), 0, "cut into frames as {cuts:#b}");
    }
    frame(&mut h, &self::click(panic));
    settle(&mut h);
    assert_eq!(h.state().port.panics.load(Ordering::Acquire), 1);
}

/// The keys that move the focus have their place as well: Enter goes to the
/// button that has the focus when it is pressed.
#[test]
fn a_key_that_moves_the_focus_acts_before_the_next_press() {
    use egui::Key;
    let mut ends = Vec::new();
    let cases: [&[Key]; 4] =
        [&[Key::Tab, Key::Enter], &[Key::Tab, Key::Tab, Key::Enter], &[Key::ArrowRight, Key::Enter], &[Key::ArrowLeft, Key::Space]];
    for (n, keys) in cases.into_iter().enumerate() {
        let events: Vec<egui::Event> = keys.iter().flat_map(|k| key_press(*k)).collect();
        for together in [false, true] {
            let mut h = harness(Fixture::with_values(&FACTORY[5].values(), true));
            h.get_by_label(if n == 3 { "Panic" } else { "<" }).focus();
            settle(&mut h);
            if together {
                frame(&mut h, &events);
            } else {
                events.iter().for_each(|e| frame(&mut h, std::slice::from_ref(e)));
            }
            settle(&mut h);
            let shown = (h.query_by_label("Alien Reed").is_some(), h.query_by_label("Preset files").is_some());
            ends.push((values(&h), shown, h.state().port.panics.load(Ordering::Acquire)));
        }
        let (split, batch) = (&ends[ends.len() - 2], &ends[ends.len() - 1]);
        assert_eq!(batch, split, "{keys:?}");
    }
    assert!(ends[0].1 .0, "Tab went from the arrow to the preset list: {:?}", ends[0]);
    assert_eq!(ends[2].0, FACTORY[6].values(), "two Tabs went to the other arrow");
    assert!(ends[6].1 .1, "the left arrow key went from Panic to Save / Load: {:?}", ends[6]);
}

/// Keys that move the focus, and then a key that acts on what has it: the same
/// whether they come one by one, in consecutive frames or all in one frame.
/// On a slider the arrows along it step it, and the others move on.
#[test]
fn every_arrow_key_moves_the_focus_before_the_next_key_acts() {
    use egui::{Key, Modifiers};
    let pressed = |key, modifiers| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
    let moves = [
        ("Left", pressed(Key::ArrowLeft, Modifiers::NONE)),
        ("Right", pressed(Key::ArrowRight, Modifiers::NONE)),
        ("Up", pressed(Key::ArrowUp, Modifiers::NONE)),
        ("Down", pressed(Key::ArrowDown, Modifiers::NONE)),
        ("Tab", pressed(Key::Tab, Modifiers::NONE)),
        ("Shift+Tab", pressed(Key::Tab, Modifiers::SHIFT)),
    ];
    let play = |start: &str, events: &[egui::Event], together: bool, idle: usize| {
        let mut h = harness(Fixture::with_values(&FACTORY[5].values(), true));
        if start == "Dynamics" {
            h.get_by_role_and_label(Role::Slider, start).focus();
        } else {
            h.query_by_label(start).unwrap_or_else(|| h.get_by_label_contains(start)).focus();
        }
        settle(&mut h);
        if together {
            frame(&mut h, events);
        } else {
            for e in events {
                frame(&mut h, std::slice::from_ref(e));
                h.run_steps(idle);
            }
        }
        h.run_steps(18);
        // Several steps of a slider may be one edit or several; the sums differ in the last digits.
        let rounded = values(&h).0.map(|v| format!("{v:.6}"));
        let fields = h.query_all_by_role(Role::TextInput).count();
        let focused = h.ctx.memory(|m| m.focused());
        let shown = (h.query_by_label("Alien Reed").is_some(), h.query_by_label("Preset files").is_some(), h.state().ui.plane(), fields);
        (rounded, focused, shown, h.state().port.panics.load(Ordering::Acquire))
    };
    std::thread::scope(|s| {
        // "Seed value" is the last control: Tab goes from there to the first.
        for start in ["Panic", "<", "Dynamics", "Seed value"] {
            for first in &moves {
                let (moves, play) = (&moves, &play);
                s.spawn(move || {
                    for second in moves {
                        let events = [vec![first.1.clone(), second.1.clone()], key_press(Key::Space)].concat();
                        let what = format!("{start}: {}, {}, Space", first.0, second.0);
                        let apart = play(start, &events, false, 4);
                        assert_eq!(play(start, &events, false, 0), apart, "{what}: consecutive frames");
                        assert_eq!(play(start, &events, true, 0), apart, "{what}: one frame");
                    }
                });
            }
        }
    });

    // The reviewed case by name: from Panic over "Save / Load" to ">".
    let mut h = harness(Fixture::with_values(&FACTORY[5].values(), true));
    h.get_by_label("Panic").focus();
    settle(&mut h);
    frame(&mut h, &[key_press(Key::ArrowLeft), key_press(Key::ArrowLeft), key_press(Key::Space)].concat());
    settle(&mut h);
    assert_eq!(values(&h), FACTORY[6].values(), "the next preset");
    assert!(h.query_by_label("Preset files").is_none(), "Save / Load was only passed");

    // Steps of a slider stay together: a held key is one edit per frame, however many repeats came.
    h.get_by_role_and_label(Role::Slider, "Dynamics").focus();
    settle(&mut h);
    h.state().port.take_events();
    frame(&mut h, &vec![key_press(Key::ArrowRight); 5].concat());
    assert_eq!(sets(&h.state().port.take_events()), [P::Dynamics], "all five in this frame");
    settle(&mut h);
    assert!(h.state().port.take_events().is_empty(), "and nothing left over");
}

/// A press goes to what was on the screen when it was made. What an earlier
/// press of the same moment put in its place, or uncovered, does not get it.
#[test]
fn a_press_never_goes_to_something_that_was_not_shown_yet() {
    let mut h = harness(Fixture::with_values(&FACTORY[5].values(), true));
    let picker = h.get_by_role(Role::ComboBox).rect().center();
    let open = |h: &Harness<'_, Fixture>| h.query_by_label("Alien Reed").is_some();
    frame(&mut h, &click(picker));
    settle(&mut h);
    // A preset of the open list that lies over the button of a plane that is not chosen.
    let before = h.state().ui.plane();
    let covered = ["Plane XY", "Plane XZ", "Plane YZ"].map(|p| h.get_by_label(p).rect());
    let items = FACTORY.iter().enumerate().filter(|(i, _)| *i != 5).filter_map(|(i, p)| Some((i, h.query_by_label(p.name)?.rect())));
    let pairs: Vec<_> = items.flat_map(|(i, r)| covered.map(|c| (i, c.intersect(r)))).filter(|(_, r)| r.is_positive()).collect();
    let (chosen, at) =
        pairs.last().map(|(i, r)| (*i, r.center())).expect("no preset in the list lies over a plane button: find another pair");
    // Three clicks: the toolkit's record of the closing list still covers the place for the second.
    frame(&mut h, &[click(at), click(at), click(at)].concat());
    settle(&mut h);
    assert!(!open(&h), "chosen");
    assert_eq!(values(&h), FACTORY[chosen].values(), "the preset that was clicked");
    assert_eq!(h.state().ui.plane(), before, "the other clicks did not go to the button below the list");

    // The other way round: the list opens over the place of the second click.
    h.state().port.take_events();
    frame(&mut h, &[click(picker), click(at), click(at)].concat());
    settle(&mut h);
    assert!(h.state().port.take_events().is_empty(), "the other clicks did not go to the preset that came over the button");
    assert_eq!(h.state().ui.plane(), before, "nor to the button, which was covered by then");
}

/// Every pair of clicks that arrives in one frame does what the two do one by
/// one, as long as the first leaves the second's target where it was.
#[test]
fn any_two_clicks_in_one_frame_do_what_they_do_apart() {
    let dir = temp_dir("pairs");
    std::fs::create_dir_all(&dir).unwrap();
    for (name, n) in [("First", 2), ("Second", 9)] {
        let p = Preset { name: name.into(), description: String::new(), params: FACTORY[n].values() };
        std::fs::write(dir.join(format!("{name}.attractorpreset")), p.to_bytes()).unwrap();
    }
    let start = || {
        let mut fx = Fixture::with_values(&FACTORY[5].values(), true);
        fx.ui.preset_dir = Some(dir.clone());
        let mut h = tall(fx);
        h.get_by_label("Save / Load").click();
        settle(&mut h);
        h
    };
    let names = [
        "<",
        ">",
        "Save / Load",
        "Panic",
        "Plane YZ",
        "Lorenz",
        "Thomas",
        "Orbit",
        "Rate value",
        "Seed value",
        "Save",
        "Load First",
        "Load Second",
    ];
    let find = |h: &Harness<'_, Fixture>, name: &str| {
        let exact = h.query_by_label(name).map(|n| n.rect());
        exact.or_else(|| h.query_all_by_label_contains(name).next().map(|n| n.rect()))
    };
    let outcome = |h: &Harness<'_, Fixture>| {
        let ui = &h.state().ui;
        let shown =
            (ui.plane(), ui.status.clone(), h.query_by_label("Preset files").is_some(), h.query_all_by_role(Role::TextInput).count());
        (values(h), h.state().port.panics.load(Ordering::Acquire), shown)
    };
    let pairs_with = |first: &'static str| {
        let (mut checked, mut moved) = (0, Vec::new());
        let mut apart = start();
        let before = names.map(|n| find(&apart, n).unwrap_or_else(|| panic!("no {n}")));
        let a = before[names.iter().position(|n| *n == first).unwrap()].center();
        frame(&mut apart, &click(a));
        apart.run_steps(5);
        let after = names.map(|n| find(&apart, n));
        for (k, second) in names.into_iter().enumerate() {
            if after[k] != Some(before[k]) {
                moved.push((first, second));
                continue;
            }
            let (mut apart, mut together) = (start(), start());
            for c in [click(a), click(before[k].center())] {
                frame(&mut apart, &c);
                apart.run_steps(5);
            }
            frame(&mut together, &[click(a), click(before[k].center())].concat());
            together.run_steps(5);
            assert_eq!(outcome(&together), outcome(&apart), "{first}, then {second}");
            checked += 1;
        }
        (checked, moved)
    };
    let (mut checked, mut moved) = (0, Vec::new());
    std::thread::scope(|s| {
        let pairs_with = &pairs_with;
        let all = names.map(|first| s.spawn(move || pairs_with(first)));
        for one in all {
            let (n, m) = one.join().unwrap();
            checked += n;
            moved.extend(m);
        }
    });
    assert!(checked > 100, "{checked} pairs; the first click moved the second's target in {moved:?}");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A tooltip that is still up over a button does not keep a press from it.
#[test]
fn a_tooltip_over_a_button_does_not_swallow_the_press() {
    let mut h = harness(Fixture::new(true));
    let (panic, thomas) = (h.state().ui.panic_rect().unwrap().center(), h.state().ui.model_button_rect(Model::Thomas).unwrap().center());
    h.hover_at(panic);
    h.run_steps(30);
    let covered = h.ctx.memory(|m| {
        let tips: Vec<_> = m.layer_ids().filter(|l| l.order == egui::Order::Tooltip).collect();
        tips.iter().any(|l| m.area_rect(l.id).is_some_and(|r| r.contains(thomas)))
    });
    assert!(covered, "the tooltip of Panic no longer lies over the Thomas button: find another pair");
    let button = |pressed| egui::Event::PointerButton {
        pos: thomas,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(&mut h, &[egui::Event::PointerMoved(thomas), button(true), button(false)]);
    h.run();
    assert_eq!(value(&h, P::Model), Model::Thomas.index() as f64);
}

/// Without a pointer: the keyboard and assistive tools press buttons too.
#[test]
fn buttons_work_with_the_keyboard_and_with_assistive_tools() {
    let mut h = harness(Fixture::with_values(&FACTORY[5].values(), true));
    for (k, key) in [egui::Key::Enter, egui::Key::Space].into_iter().enumerate() {
        h.get_by_label(">").focus();
        h.run();
        h.key_press(key);
        h.run();
        assert_eq!(values(&h), FACTORY[6 + k].values(), "{key:?}, once");
    }
    // The character that comes with the Space key is not typed into the field the key opens.
    h.get_by_label_contains("Rate value").focus();
    settle(&mut h);
    frame(&mut h, &key_press(egui::Key::Space));
    settle(&mut h);
    let field = h.get_by_role_and_label(Role::TextInput, "Rate");
    assert!(field.is_focused());
    assert_eq!(field.value().unwrap_or_default(), "", "the field opens empty");
    h.key_press(egui::Key::Escape);
    settle(&mut h);
    h.get_by_label("<").click_accesskit();
    h.run();
    assert_eq!(values(&h), FACTORY[6].values(), "an assistive tool, once");
    h.get_by_role(Role::ComboBox).click_accesskit();
    h.run();
    h.get_by_label("Labyrinth").click_accesskit();
    h.run();
    h.get_by_role_and_label(Role::ComboBox, "Preset: Labyrinth");
}

#[test]
fn host_automation_and_restores_show_up_and_are_never_echoed() {
    let mut h = harness(Fixture::new(true));
    h.state().port.host_sets(P::Rate, 2.75);
    h.state().port.host_sets(P::Attack, 1500.0);
    h.state().port.host_sets(P::Model, 0.0);
    h.run_steps(5);
    assert!(h.state().port.take_events().is_empty(), "a host change must not come back as an edit");
    assert!(has_text(&h, "2.75x"), "the read-out follows the host");
    assert!(has_text(&h, "1.50 s"));
    assert!(has_text(&h, "Next note: Lorenz · Tuned"));
    h.get_by_role_and_label(Role::ComboBox, "Preset: Custom patch");
    assert_eq!(h.state().ui.portrait().unwrap().model, Model::Lorenz, "and so does the preview");
    // A whole-state restore.
    let restored = FACTORY[12].values();
    h.state().port.host_restores(&restored);
    h.run_steps(5);
    assert!(h.state().port.take_events().is_empty());
    assert!(has_text(&h, "The host restored a state"));
    let view = h.state().ui.portrait().unwrap();
    assert_eq!(view.model, Model::Thomas);
    assert_eq!(view.coefficient, Model::Thomas.coefficient(restored.get(P::Dynamics)));
}

#[test]
fn a_restore_during_a_drag_ends_the_gesture_and_wins() {
    let mut h = harness(Fixture::new(true));
    let (from, to) = slider_points(&h, "Projection", 0.2, 0.9);
    press(&mut h, from);
    let mid = from + (to - from) * 0.5;
    move_to(&mut h, from, mid);
    assert_eq!(h.state().ui.dragging(), Some(P::Projection));
    // The host restores a state while the button is still down.
    let restored = ParamValues::default().with(P::Projection, 0.123);
    h.state().port.host_restores(&restored);
    h.run();
    let so_far = h.state().port.take_events();
    assert_eq!(so_far.last(), Some(&PortEvent::End(P::Projection)), "the open gesture is ended at once");
    assert!(well_formed(&so_far));
    // The user keeps moving and then lets go: the abandoned drag sends nothing more.
    move_to(&mut h, mid, to);
    release(&mut h, to);
    assert!(h.state().port.take_events().is_empty(), "the rest of an interrupted drag is ignored");
    assert_eq!(value(&h, P::Projection), 0.123, "the restored value stands");
    // A new drag works normally again.
    let (from, to) = slider_points(&h, "Projection", 0.2, 0.9);
    drag(&mut h, from, to);
    let events = h.state().port.take_events();
    assert!(well_formed(&events) && begins(&events) == 1);
    assert!(value(&h, P::Projection) > 0.5);
    // A restore also closes an open value field.
    h.get_by_label_contains("Rate value").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::TextInput, "Rate");
    h.state().port.host_restores(&restored);
    h.run_steps(2);
    assert!(h.query_by_role_and_label(Role::TextInput, "Rate").is_none());
}

#[test]
fn a_full_edit_queue_is_visible_and_breaks_nothing() {
    let mut h = harness(Fixture::new(true));
    h.state().port.refuse.store(true, Ordering::Relaxed);
    let before = values(&h);
    let (from, to) = slider_points(&h, "Rate", 0.2, 0.9);
    drag(&mut h, from, to);
    h.get_by_label("Thomas").click();
    h.run();
    let at = h.get_by_role_and_label(Role::Slider, "Dynamics").rect().center();
    wheel(&mut h, at, true);
    type_value(&mut h, "Seed", "7");
    assert!(h.state().port.take_events().is_empty(), "a refused gesture sends no values and no end");
    assert_eq!(values(&h), before);
    assert!(has_text(&h, "not taking edits"), "the user is told");
    assert!(has_text(&h, "edit(s) rejected"), "and the count stays visible");
    // The queue may have room for a gesture's begin and end but not its value:
    // that preset is not loaded either.
    h.state().port.refuse.store(false, Ordering::Relaxed);
    h.state().port.refuse_values.store(true, Ordering::Relaxed);
    choose_preset(&mut h, "Labyrinth");
    assert_eq!(values(&h), before);
    assert!(!has_text(&h, "Loaded Labyrinth"), "a patch whose values were refused must not be reported as loaded");
    assert!(has_text(&h, "Not loaded completely"));
    h.state().port.refuse_values.store(false, Ordering::Relaxed);
    let _ = h.state().port.take_events();
    h.state().port.refuse.store(true, Ordering::Relaxed);
    choose_preset(&mut h, "Tidal Lead");
    assert_eq!(values(&h), before);
    assert!(!has_text(&h, "Loaded Tidal Lead"));
    // When the plugin takes edits again, the editor works again.
    h.state().port.refuse.store(false, Ordering::Relaxed);
    let (from, to) = slider_points(&h, "Rate", 0.2, 0.9);
    drag(&mut h, from, to);
    let events = h.state().port.take_events();
    assert!(well_formed(&events) && begins(&events) == 1, "{events:?}");
}

#[test]
fn closing_in_the_middle_of_a_drag_ends_the_gesture_and_stops_the_pictures() {
    let mut h = harness(Fixture::new(true));
    let port = h.state().port.clone();
    assert!(port.telemetry.as_ref().unwrap().is_enabled(), "an open editor asks for telemetry");
    let (from, to) = slider_points(&h, "Stereo Width", 0.2, 0.9);
    press(&mut h, from);
    move_to(&mut h, from, to);
    h.state_mut().ui.closing(port.as_ref());
    let events = port.take_events();
    assert!(well_formed(&events), "the host is not left with an open gesture: {events:?}");
    assert_eq!(events.last(), Some(&PortEvent::End(P::Width)));
    assert!(!port.telemetry.as_ref().unwrap().is_enabled(), "a closed editor asks for none");
    // Closing with nothing open sends nothing.
    h.state_mut().ui.closing(port.as_ref());
    assert!(port.take_events().is_empty());
    // A port without telemetry is fine too.
    let mut ui = EditorUi::new();
    ui.closing(&LoopbackPort::new(&ParamValues::default(), false));
}

#[test]
fn the_panic_button_asks_the_plugin_once_and_changes_no_value() {
    let mut h = harness(Fixture::new(true));
    let before = values(&h);
    h.get_by_label("Panic").click();
    h.run();
    let port = h.state().port.clone();
    assert_eq!(port.panics.load(Ordering::Acquire), 1, "one press, one request");
    assert!(port.take_events().is_empty(), "panic is not a parameter edit");
    assert_eq!(values(&h), before);
    assert!(has_text(&h, "Panic: every note was silenced"));
    h.run_steps(10);
    assert_eq!(port.panics.load(Ordering::Acquire), 1, "it is not repeated by later frames");
    assert_eq!(h.state().ui.panic_rect(), Some(h.get_by_label("Panic").rect()));
}

/// The portrait and the scope are the engine's own records, exactly.
#[test]
fn the_live_trajectory_and_the_scope_are_the_engines_own_data() {
    for (model, mode, key) in [(Model::Lorenz, Mode::Orbit, 45u8), (Model::Rossler, Mode::Tuned, 57), (Model::Thomas, Mode::Orbit, 60)] {
        let patch = ParamValues::default()
            .with(P::Model, model.index() as f64)
            .with(P::Mode, mode.index() as f64)
            .with(P::Dynamics, model.canonical_u())
            .with(P::Width, 1.0)
            .with(P::OutputDb, 0.0);
        let mut h = harness(Fixture::with_values(&patch, true));
        let port = h.state().port.clone();
        let mut rig = Rig::new(&patch, 48_000.0);
        rig.note_on(key);
        let (mut records, mut frames) = (Vec::new(), Vec::new());
        let mut meter = Meter::default();
        for _ in 0..200 {
            let (t, s, m) = rig.block(&port);
            records.extend(t);
            frames.extend(s);
            meter = m;
            h.run_steps(1);
        }
        assert_eq!(records.len(), 200 * BLOCK / 16, "one record every 16 frames");
        let view = h.state().ui.portrait().expect("a portrait").clone();
        assert!(view.live, "{model:?}");
        assert_eq!(view.model, model);
        assert_eq!(view.serial, Some(0));
        assert_eq!(view.window, None);
        assert_eq!(view.points, newest(&raw(&records), MAX_POINTS), "{model:?}: the plotted points are the engine's raw states");
        assert_eq!(view.points.len(), MAX_POINTS, "the history is capped");
        assert_eq!(view.coefficient, meter.coefficient as f64);
        assert!((view.coefficient - model.canonical_coefficient()).abs() < 1e-5);
        // They are states of the system itself, not something scaled to the picture.
        let last = view.points.last().unwrap();
        let state = rig.engine.bank().voices[0].state();
        assert_eq!(*last, [records.last().unwrap().x, records.last().unwrap().y, records.last().unwrap().z]);
        assert!(admitted(state));
        // The scope is the newest output, sample for sample.
        assert_eq!(h.state().ui.scope(), &newest(&frames, SCOPE_FRAMES)[..], "{model:?}: the scope is the output");
        assert!(h.state().ui.scope().iter().any(|f| f[0] != 0.0), "and the output is not silence");
        assert_eq!(h.state().ui.telemetry_gaps(), 0);
        // What is on screen says what it is.
        assert!(has_text(&h, &format!("{} · live · voice 0", model.name())));
        assert!(!has_text(&h, "Preview"), "live data is never called a preview");
        assert!(h.state().ui.scope_rect().is_some());
        h.get_by_role_and_label(Role::Image, "Output scope");
        // Every plotted point lands inside the fixed frame, in every plane, where the projection says.
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(300.0, 200.0));
        for plane in Plane::ALL {
            for p in &view.points {
                let pos =
                    views::project(p, plane, model, rect).unwrap_or_else(|| panic!("{model:?} {plane:?}: {p:?} is outside the frame"));
                let (a, b) = plane.axes();
                let ((a0, a1), (b0, b1)) = (views::axis_range(model, a), views::axis_range(model, b));
                assert!(
                    (pos.x - 300.0 * (p[a] - a0) / (a1 - a0)).abs() < 1e-3
                        && (pos.y - (200.0 - 200.0 * (p[b] - b0) / (b1 - b0))).abs() < 1e-3
                );
            }
        }
        // Tuned flows at a sixteenth of the speed: its records are neighbours and are joined;
        // Thomas in Orbit at middle C is too fast for that and is shown as points.
        match (model, mode) {
            (Model::Rossler, Mode::Tuned) => assert!(view.joined),
            (Model::Thomas, Mode::Orbit) => assert!(!view.joined && has_text(&h, "shown as points")),
            _ => {}
        }
    }
}

#[test]
fn the_plane_tabs_choose_the_coordinates_and_nothing_else() {
    let mut h = harness(Fixture::new(true));
    assert_eq!(h.state().ui.plane(), Plane::XY, "XY is the default");
    let before = h.state().ui.portrait().unwrap().clone();
    for (label, plane) in [("Plane XZ", Plane::XZ), ("Plane YZ", Plane::YZ), ("Plane XY", Plane::XY)] {
        h.get_by_label(label).click();
        h.run();
        assert_eq!(h.state().ui.plane(), plane);
        assert_eq!(h.state().ui.portrait().unwrap(), &before, "the data does not depend on the view");
    }
    assert!(h.state().port.take_events().is_empty(), "choosing a plane is not an edit");
}

#[test]
fn the_series_restarts_on_a_new_voice_a_new_model_and_on_lost_records() {
    let patch = ParamValues::default().with(P::Mode, 0.0).with(P::Release, 5.0);
    let mut h = harness(Fixture::with_values(&patch, true));
    let port = h.state().port.clone();
    let mut rig = Rig::new(&patch, 48_000.0);
    rig.note_on(50);
    for _ in 0..20 {
        rig.block(&port);
        h.run_steps(1);
    }
    assert_eq!(h.state().ui.portrait().unwrap().serial, Some(0));
    let had = h.state().ui.portrait().unwrap().points.len();
    assert_eq!(had, 20 * BLOCK / 16);

    // A second note: the traced voice changes, the series starts again with that voice only.
    rig.note_on(62);
    let mut second = Vec::new();
    for _ in 0..10 {
        second.extend(rig.block(&port).0);
        h.run_steps(1);
    }
    assert!(second.iter().all(|p| p.serial == 1), "the engine traces the newest voice");
    let view = h.state().ui.portrait().unwrap().clone();
    assert_eq!(view.serial, Some(1));
    assert_eq!(view.points, raw(&second), "no point of the other voice is left in the series");

    // The next note uses another system: again a new series, of that model.
    rig.events.push(0, EventKind::Param { id: P::Model, plain: 2.0 });
    rig.note_on(64);
    let mut third = Vec::new();
    for _ in 0..10 {
        third.extend(rig.block(&port).0);
        h.run_steps(1);
    }
    let view = h.state().ui.portrait().unwrap().clone();
    assert_eq!((view.model, view.serial), (Model::Thomas, Some(2)));
    assert_eq!(view.points, raw(&third));
    assert!(has_text(&h, "Thomas · live · voice 2"));

    // The editor does not draw for a long time: the rings fill and records are lost.
    let telemetry = port.telemetry.as_ref().unwrap();
    let mut blocks = 0;
    while telemetry.dropped().0 == 0 {
        rig.block(&port);
        blocks += 1;
        assert!(blocks < 2000, "the trajectory ring never filled");
    }
    assert!(telemetry.dropped().1 > 0 && blocks * BLOCK > SCOPE_RING);
    h.run_steps(1);
    let view = h.state().ui.portrait().unwrap().clone();
    assert!(view.live && !view.points.is_empty(), "what was in the ring is one unbroken run that continues the series: it is drawn");
    assert!(!h.state().ui.scope().is_empty());
    assert_eq!(h.state().ui.telemetry_gaps(), 0, "the loss lies after everything drained so far");
    // The next records are the first after the loss: the picture starts over exactly there, and says so.
    let mut after = Vec::new();
    for _ in 0..10 {
        after.extend(rig.block(&port).0);
        h.run_steps(1);
    }
    assert_eq!(h.state().ui.portrait().unwrap().points, raw(&after), "nothing is joined across the gap");
    assert_eq!(h.state().ui.telemetry_gaps(), 1);
    assert!(has_text(&h, "1 gap(s) in the live trajectory"), "the gap is shown, not hidden");
    // Sustained loss (a host that renders faster than real time): every frame still shows the
    // newest unbroken run instead of an empty picture.
    for round in 0..3 {
        let lost = telemetry.dropped();
        let mut blocks = 0;
        while telemetry.dropped().0 == lost.0 || telemetry.dropped().1 == lost.1 {
            rig.block(&port);
            blocks += 1;
            assert!(blocks < 2000);
        }
        h.run_steps(1);
        let view = h.state().ui.portrait().unwrap().clone();
        assert!(
            view.live && view.points.len() > 100 && h.state().ui.scope().len() > 100,
            "round {round}: the picture went blank under sustained loss"
        );
    }
    assert!(h.state().ui.telemetry_gaps() >= 3);

    // A reopened editor does not show what an earlier one left in the rings.
    for _ in 0..5 {
        rig.block(&port);
    }
    let mut ui = EditorUi::new();
    ui.preset_dir = None;
    let mut h2 = harness(Fixture { ui, port: port.clone() });
    assert!(h2.state().ui.portrait().unwrap().points.is_empty() || !h2.state().ui.portrait().unwrap().live);
    let mut fresh = Vec::new();
    for _ in 0..5 {
        fresh.extend(rig.block(&port).0);
        h2.run_steps(1);
    }
    assert_eq!(h2.state().ui.portrait().unwrap().points, raw(&fresh));
}

#[test]
fn with_no_voice_the_portrait_is_the_labelled_preview_of_the_production_integrator() {
    let warm = WarmTables::generate().unwrap();
    let mut h = harness(Fixture::new(true));
    for model in Model::ALL {
        for u in [0.0, model.canonical_u(), 1.0] {
            h.state().port.host_sets(P::Model, model.index() as f64);
            h.state().port.host_sets(P::Dynamics, u);
            h.run_steps(5);
            let view = h.state().ui.portrait().unwrap().clone();
            assert!(!view.live && view.serial.is_none());
            assert_eq!(view.model, model);
            assert_eq!(view.coefficient, model.coefficient(u));
            let (window, step, stride) = preview_plan(model);
            assert_eq!(view.window, Some(window));
            assert!(step <= model.h_max() / 2.0);
            // The same points, from the production RK4 step, one by one.
            let mut s = warm.state(model, 0);
            let mut want = vec![[s[0] as f32, s[1] as f32, s[2] as f32]];
            for n in 1..=(window / step).round() as usize {
                s = integrator::step(model, &s, model.coefficient(u), step).unwrap();
                if n % stride == 0 {
                    want.push([s[0] as f32, s[1] as f32, s[2] as f32]);
                }
            }
            assert_eq!(view.points, want, "{model:?} u={u}: the preview is the production integrator's trajectory");
            assert!(view.points.len() <= 2001 && view.joined);
            // And it says what it is.
            let label = format!(
                "{} · Preview (not audio): {window:.0} model-time units from a fixed start · {} = {:.4}",
                model.name(),
                model.coefficient_symbol(),
                model.coefficient(u)
            );
            assert!(has_text(&h, &label), "missing {label:?}");
            assert!(has_text(&h, "audio is not running"));
            assert!(!has_text(&h, "· live ·"), "a preview is never called live");
            // Every preview point is inside the fixed frame of its model.
            let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(100.0, 100.0));
            for plane in Plane::ALL {
                assert!(view.points.iter().all(|p| views::project(p, plane, model, rect).is_some()), "{model:?} u={u} {plane:?}");
            }
        }
    }
    // A voice starts: the picture becomes live. It ends: the preview returns, labelled.
    let port = h.state().port.clone();
    let patch = values(&h).with(P::Release, 2.0).with(P::Mode, 0.0);
    port.host_restores(&patch);
    let mut rig = Rig::new(&patch, 48_000.0);
    rig.note_on(57);
    for _ in 0..6 {
        rig.block(&port);
        h.run_steps(1);
    }
    assert!(h.state().ui.portrait().unwrap().live);
    rig.note_off(57);
    for _ in 0..8 {
        rig.block(&port);
        h.run_steps(1);
    }
    assert_eq!(rig.engine.active_voices(), 0);
    let view = h.state().ui.portrait().unwrap().clone();
    assert!(!view.live, "no voice sounds: this is the preview again");
    assert!(has_text(&h, "Preview (not audio)") && has_text(&h, "no note is sounding"));
    // The preview is not recomputed on every frame of a drag: at most once per interval.
    let before = view.coefficient;
    port.host_sets(P::Dynamics, 0.5);
    h.run_steps(1);
    port.host_sets(P::Dynamics, 0.51);
    h.run_steps(1);
    let mid = h.state().ui.portrait().unwrap().coefficient;
    assert!(mid == before || mid == Model::Thomas.coefficient(0.5), "at most one recomputation in two frames: {mid}");
    h.run_steps(5);
    assert_eq!(h.state().ui.portrait().unwrap().coefficient, Model::Thomas.coefficient(0.51), "and it catches up");
}

#[test]
fn the_portrait_axes_cover_the_whole_admitted_range() {
    // Every admitted coefficient, a spread of warm states, the engine's coarsest and finest ticks.
    let warm = WarmTables::generate().unwrap();
    for model in Model::ALL {
        let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for k in 0..=10 {
            let c = model.coefficient(k as f64 / 10.0);
            for per_tick in [model.h_max(), 4.0 * model.h_max()] {
                let plan = StepPlan::new(model, per_tick);
                for s0 in warm.table(model).iter().step_by(8) {
                    let mut s = *s0;
                    for _ in 0..(200.0 / plan.advance) as usize {
                        s = advance(model, &s, c, &plan).unwrap();
                        for i in 0..3 {
                            lo[i] = lo[i].min(s[i]);
                            hi[i] = hi[i].max(s[i]);
                        }
                    }
                }
            }
        }
        for axis in 0..3 {
            let (a, b) = views::axis_range(model, axis);
            assert!(
                (a as f64) < lo[axis] && (b as f64) > hi[axis],
                "{model:?} {}: {lo:?} … {hi:?} against {a} … {b}",
                views::axis_name(axis)
            );
            // And not so wide that the attractor is a speck: it uses at least a third of the axis.
            assert!((hi[axis] - lo[axis]) > (b - a) as f64 / 3.0, "{model:?} {}", views::axis_name(axis));
        }
    }
}

/// One performance, rendered with the telemetry in a given state.
fn performance(telemetry: Option<&Telemetry>, mut each_block: impl FnMut(&Engine)) -> (Vec<f32>, Vec<f32>) {
    let patch = FACTORY[0].values();
    let mut engine = Engine::new(PrepareSpec { sample_rate: 48_000.0, max_block: BLOCK }, &patch).unwrap();
    let mut events = EventBuffer::new();
    let (mut l, mut r) = (vec![0.0f32; BLOCK], vec![0.0f32; BLOCK]);
    let (mut out_l, mut out_r) = (Vec::new(), Vec::new());
    for block in 0..400usize {
        events.clear();
        if block % 40 == 0 {
            let key = 40 + (block / 40 * 5) as u8;
            events.push(3, EventKind::NoteOn { origin: Origin::Midi, channel: 0, key, note_id: -1, velocity: 0.9 });
        }
        if block % 40 == 25 {
            let key = 40 + (block / 40 * 5) as u8;
            events.push(100, EventKind::NoteOff { origin: Origin::Midi, addr: NoteAddr::key(0, key) });
        }
        if block % 7 == 0 {
            events.push(17, EventKind::Param { id: P::Dynamics, plain: (block % 100) as f64 / 100.0 });
            events.push(200, EventKind::Param { id: P::Projection, plain: (block % 30) as f64 / 30.0 });
        }
        if block == 150 {
            events.push(0, EventKind::Param { id: P::Model, plain: 2.0 });
        }
        engine.process(&events, &mut l, &mut r);
        if let Some(t) = telemetry {
            t.publish(&engine);
        }
        each_block(&engine);
        out_l.extend_from_slice(&l);
        out_r.extend_from_slice(&r);
    }
    (out_l, out_r)
}

#[test]
fn the_audio_is_bit_identical_whatever_the_editor_does() {
    let bits = |v: &[f32]| v.iter().map(|x| x.to_bits()).collect::<Vec<u32>>();
    // No editor: telemetry off.
    let off = Telemetry::default();
    let reference = performance(Some(&off), |_| {});
    assert_eq!(off.dropped(), (0, 0));
    assert!(reference.0.iter().any(|v| *v != 0.0), "the performance is not silence");
    // No telemetry object at all.
    let none = performance(None, |_| {});
    assert_eq!((bits(&none.0), bits(&none.1)), (bits(&reference.0), bits(&reference.1)));
    // A real editor, open and drawing every block.
    let mut h = harness(Fixture::with_values(&FACTORY[0].values(), true));
    let port = h.state().port.clone();
    let telemetry = port.telemetry.as_ref().unwrap();
    assert!(telemetry.is_enabled());
    let mut live_frames = 0;
    let open = performance(Some(telemetry), |engine| {
        // The meter the editor reads; taking it is what an adapter does every block.
        let mut m = Meter { voices: engine.active_voices() as u32, sample_rate: 48_000.0, ..Meter::default() };
        m.traced_model = 1;
        port.meter.as_ref().unwrap().publish(&m);
        h.run_steps(1);
        live_frames += usize::from(h.state().ui.portrait().is_some_and(|p| p.live && !p.points.is_empty()));
    });
    assert!(live_frames > 200, "the editor really was showing the performance: {live_frames} frames");
    assert_eq!(telemetry.dropped(), (0, 0), "an editor that draws loses nothing");
    assert_eq!((bits(&open.0), bits(&open.1)), (bits(&reference.0), bits(&reference.1)), "an open editor changes no sample");
    // Telemetry on and nobody reading: the rings fill, records are dropped and counted.
    let stuck = Telemetry::default();
    stuck.set_enabled(true);
    let full = performance(Some(&stuck), |_| {});
    let (lost_points, lost_frames) = stuck.dropped();
    assert!(lost_points > 0 && lost_frames > 0, "the rings did fill: {lost_points} {lost_frames}");
    assert_eq!((bits(&full.0), bits(&full.1)), (bits(&reference.0), bits(&reference.1)), "telemetry pressure changes no sample");
}

#[test]
fn meters_show_real_engine_telemetry_or_say_there_is_none() {
    let mut h = harness(Fixture::new(true));
    // No audio has run yet: the editor says so instead of guessing.
    h.get_by_label("Meters: audio not running");
    h.get_by_label("Scope: audio not running");
    assert!(!h.state().ui.meter_live() && h.state().ui.scope_rect().is_none() && h.state().ui.scope().is_empty());

    // Drive a real engine hard enough to reach the ceiling: eight loud Tuned voices in unison.
    let patch = values(&h).with(P::OutputDb, 6.0).with(P::Velocity, 0.0).with(P::Influence, 0.0).with(P::Sustain, 1.0);
    h.state().port.host_restores(&patch);
    let port = h.state().port.clone();
    let mut rig = Rig::new(&patch, 96_000.0);
    for _ in 0..8 {
        rig.note_on(57);
    }
    let mut m = Meter::default();
    for _ in 0..80 {
        m = rig.block(&port).2;
        h.run_steps(1);
    }
    assert!(h.state().ui.meter_live());
    assert!(m.pre_peak > 0.85 && m.voices == 8 && m.protection > 0, "the fixture really drives the ceiling: {m:?}");
    assert!(has_text(&h, "Voices 8/8"));
    assert!(has_text(&h, "Ceiling active"), "the protection indicator reflects the real pre-ceiling level");
    assert!(has_text(&h, &format!("Protection {}", m.protection)), "the protection count is the engine's");
    assert!(has_text(&h, "Solver faults 0"));
    assert!(h.query_by_label("Meters: audio not running").is_none());

    // The audio thread stops publishing: after a while the editor says so, and the pictures return to the preview.
    h.run_steps(60);
    assert!(!h.state().ui.meter_live());
    h.get_by_label("Meters: audio not running");
    assert!(!h.state().ui.portrait().unwrap().live && h.state().ui.scope().is_empty());
    assert!(!has_text(&h, "Voices 8/8"), "a stale reading is not shown as current");

    // An instance without a telemetry path says that, and shows no meter and no live picture.
    let h2 = harness(Fixture::new(false));
    h2.get_by_label("Meters unavailable in this host");
    assert!(h2.query_by_label_contains("Voices").is_none());
    assert!(has_text(&h2, "no live trajectory in this host"));
    assert!(!h2.state().ui.portrait().unwrap().live);
}

#[test]
fn the_rate_cap_and_solver_faults_are_shown_from_real_engine_states() {
    // Thomas in Orbit at Rate 4 on a high key asks for more than the step budget.
    let patch = ParamValues::default().with(P::Model, 2.0).with(P::Mode, 0.0).with(P::Rate, 4.0);
    let mut h = harness(Fixture::with_values(&patch, true));
    let port = h.state().port.clone();
    let mut rig = Rig::new(&patch, 48_000.0);
    rig.note_on(96);
    let mut m = Meter::default();
    for _ in 0..6 {
        m = rig.block(&port).2;
        h.run_steps(1);
    }
    assert_eq!(m.capped_voices, 1, "{m:?}");
    assert!(has_text(&h, &format!("Rate limited: 1 voice(s), flow {:.0} units/s", m.speed)), "the cap and the effective speed are shown");
    assert!(has_text(&h, "capped: 1 voice(s) at the speed limit"), "next to Rate too");
    assert!(m.speed > 0.0 && (m.speed as f64 - 4.0 * Model::Thomas.h_max() * 96_000.0).abs() < 1.0, "the speed is the cap: {}", m.speed);
    // The system leaves the admitted range (injected): the fault is counted and shown.
    rig.engine.bank_mut().poison(0);
    for _ in 0..3 {
        m = rig.block(&port).2;
        h.run_steps(1);
    }
    assert_eq!(m.solver_faults, 1);
    assert!(has_text(&h, "Solver faults 1"));
    // A low key is not capped and the indicator goes away.
    rig.note_on(36);
    rig.events.push(0, EventKind::Param { id: P::Rate, plain: 1.0 });
    for _ in 0..200 {
        m = rig.block(&port).2;
        h.run_steps(1);
    }
    assert_eq!(m.capped_voices, 0);
    assert!(!has_text(&h, "Rate limited"));
    assert!(has_text(&h, &format!("Flow {:.0} units/s", m.speed)));
}

#[test]
fn diagnostics_from_the_engine_are_shown_not_hidden() {
    let mut h = harness(Fixture::new(true));
    let mut engine = Engine::new(PrepareSpec { sample_rate: 48_000.0, max_block: 64 }, &ParamValues::default()).unwrap();
    let mut events = EventBuffer::new();
    for key in 0..20u8 {
        events.push(0, EventKind::NoteOn { origin: Origin::Midi, channel: 0, key: 40 + key, note_id: -1, velocity: 1.0 });
    }
    events.push_checked(0, EventKind::note_on(99, 60, -1, 1.0)); // malformed
    let (mut l, mut r) = (vec![0.0f32; 64], vec![0.0f32; 64]);
    engine.process(&events, &mut l, &mut r);
    h.state().port.meter.as_ref().unwrap().publish(&engine.take_meter());
    h.run();
    assert!(has_text(&h, "12 voice(s) stolen"));
    assert!(has_text(&h, "1 malformed event(s) ignored"));
    // Every counter of the engine has a line (ADR 0002: no silent degradation).
    let all =
        Meter { output_faults: 2, rejected_calls: 3, ledger_overflows: 4, note_ends_dropped: 5, residual_evictions: 6, ..Meter::default() };
    h.state().port.meter.as_ref().unwrap().publish(&all);
    h.run();
    for line in [
        "2 internal fault(s)",
        "3 block(s) with malformed or too many events",
        "4 note overflow(s)",
        "5 note end(s) were not collected",
        "6 fade(s) cut short",
    ] {
        assert!(has_text(&h, line), "missing: {line}");
    }
    // And the reports of editor edits a host kept refusing (a port that counts them).
    struct Refusing(LoopbackPort);
    impl HostPort for Refusing {
        fn param(&self, id: P) -> f64 {
            self.0.param(id)
        }
        fn begin(&self, id: P) -> bool {
            self.0.begin(id)
        }
        fn set(&self, id: P, plain: f64) {
            self.0.set(id, plain)
        }
        fn end(&self, id: P) {
            self.0.end(id)
        }
        fn meter(&self) -> Option<Option<(Meter, u32)>> {
            self.0.meter()
        }
        fn restore_generation(&self) -> u32 {
            self.0.restore_generation()
        }
        fn rejected_edits(&self) -> u64 {
            self.0.rejected_edits()
        }
        fn refused_reports(&self) -> u64 {
            7
        }
    }
    let port = Refusing(LoopbackPort::new(&ParamValues::default(), true));
    let mut ui = EditorUi::new();
    ui.preset_dir = None;
    let mut h = Harness::builder().with_size(egui::vec2(1040.0, 660.0)).build_ui_state(|ui, ed: &mut EditorUi| ed.draw(ui, &port), ui);
    h.run();
    assert!(h.query_all_by_label_contains("7 gesture report(s) dropped").next().is_some(), "the refused reports are shown");
}

#[test]
fn a_reopened_editor_shows_no_meter_until_it_has_a_complete_reading() {
    // The meter outlives the editor window. An editor opened later, whose
    // first reading finds the audio thread in the middle of a publish, must
    // not show an empty set of numbers as live data.
    let h = harness(Fixture::new(true));
    let port = h.state().port.clone();
    let m = Meter { voices: 5, hz: 220.0, sample_rate: 48_000.0, traced_model: 2, ..Meter::default() };
    for _ in 0..3 {
        port.meter.as_ref().unwrap().publish(&m);
    }
    drop(h);
    port.meter_busy.store(true, Ordering::Relaxed);
    let mut ui = EditorUi::new();
    ui.preset_dir = None;
    let mut h = harness(Fixture { ui, port: port.clone() });
    h.run_steps(3);
    assert!(!h.state().ui.meter_live(), "no complete reading yet");
    h.get_by_label("Meters: audio not running");
    assert!(!has_text(&h, "Voices 0/8"));
    // Once a complete reading arrives, it is shown.
    port.meter_busy.store(false, Ordering::Relaxed);
    port.meter.as_ref().unwrap().publish(&m);
    h.run_steps(1);
    assert!(h.state().ui.meter_live());
    assert!(has_text(&h, "Voices 5/8"));
}

#[test]
fn a_steady_level_is_shown_as_itself_and_the_ceiling_indicator_follows_the_knee() {
    let mut h = harness(Fixture::new(true));
    let steady = Meter { peak_l: 0.5, peak_r: 0.25, pre_peak: 0.90, voices: 3, sample_rate: 48_000.0, ..Meter::default() };
    for _ in 0..12 {
        h.state().port.meter.as_ref().unwrap().publish(&steady);
        h.run_steps(1);
    }
    assert!(has_text(&h, "L  -6.0 dB"), "0.5 of full scale is -6.0 dB");
    assert!(has_text(&h, "R -12.0 dB"), "0.25 of full scale is -12.0 dB");
    assert!(has_text(&h, "Ceiling active"), "0.90 is above the knee");
    // Just below the knee it is idle.
    let below = Meter { pre_peak: 0.84, ..steady };
    for _ in 0..80 {
        h.state().port.meter.as_ref().unwrap().publish(&below);
        h.run_steps(1);
    }
    assert!(has_text(&h, "Ceiling idle"));
}

fn temp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("at-editor-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

/// An editor whose "Save as" names a preset file that exists, with another
/// sound in the editor than in the file. Returns the file, and where the button is.
fn about_to_overwrite(tag: &str) -> (Harness<'static, Fixture>, PathBuf, egui::Pos2) {
    let dir = temp_dir(tag);
    let mut fx = Fixture::new(true);
    fx.ui.preset_dir = Some(dir.clone());
    let mut h = tall(fx);
    h.get_by_label("Save / Load").click();
    h.run();
    h.get_by_role_and_label(Role::TextInput, "Save as").click();
    h.run();
    h.get_by_role_and_label(Role::TextInput, "Save as").type_text("Mine");
    h.run();
    h.get_by_label("Save").click();
    settle(&mut h);
    let file = dir.join("Mine.attractorpreset");
    assert!(file.is_file());
    h.get_by_label("Thomas").click();
    settle(&mut h);
    let at = h.get_by_label("Save").rect().center();
    (h, file, at)
}

/// Replacing a file takes an answer to a question that was on the screen.
/// However the presses on "Save" arrive, they only ever ask it.
#[test]
fn only_a_press_made_after_the_question_overwrites_a_preset() {
    let (mut h, file, at) = about_to_overwrite("question");
    let old = std::fs::read(&file).unwrap();
    let asked = |h: &mut Harness<'_, Fixture>, what: &str| {
        settle(h);
        assert_eq!(std::fs::read(&file).unwrap(), old, "{what}: the file changed without an answer");
        assert!(has_text(h, "already exists") && h.query_by_label("Overwrite").is_some(), "{what}: the question stands");
    };
    // Another name and back withdraws the question for the next round.
    let withdraw = |h: &mut Harness<'_, Fixture>| {
        for name in ["Other", "Mine"] {
            h.get_by_role_and_label(Role::TextInput, "Save as").click();
            h.run();
            h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
            h.run();
            h.get_by_role_and_label(Role::TextInput, "Save as").type_text(name);
            settle(h);
        }
        assert_eq!(h.get_by_label("Save").rect().center(), at);
    };

    // All in one frame: a double-click, and so many clicks that the last are handled long after the question appeared.
    for n in [2, 12] {
        frame(&mut h, &vec![click(at); n].concat());
        h.run_steps(3 * n);
        asked(&mut h, &format!("{n} clicks in one frame"));
        withdraw(&mut h);
    }
    // A double-click as it usually arrives, each event in a frame of its own, 50 to 150 ms apart.
    for idle in 0..3 {
        for e in &vec![click(at); 2].concat() {
            frame(&mut h, std::slice::from_ref(e));
            h.run_steps(idle);
        }
        asked(&mut h, &format!("a double-click with {idle} idle frames between events"));
        withdraw(&mut h);
    }
    // Pressed too early and released late: still no answer.
    frame(&mut h, &[click(at).to_vec(), vec![primary(at, true)]].concat());
    settle(&mut h);
    frame(&mut h, &[primary(at, false)]);
    asked(&mut h, "pressed before the question, released after it");
    withdraw(&mut h);
    // Pressed on "Save", which the keyboard turns into the question before the release.
    frame(&mut h, &click(at)[..2]);
    h.get_by_label("Save").focus();
    settle(&mut h);
    frame(&mut h, &key_press(egui::Key::Enter));
    settle(&mut h);
    assert!(h.query_by_label("Overwrite").is_some(), "the key asked");
    frame(&mut h, &[primary(at, false)]);
    asked(&mut h, "pressed on Save, released on Overwrite");
    withdraw(&mut h);
    // The keyboard: pressed twice at once, and held down. (X11 repeats a held key as releases and presses.)
    for key in [egui::Key::Enter, egui::Key::Space] {
        for pause in [0, 12] {
            h.get_by_label("Save").focus();
            settle(&mut h);
            frame(&mut h, &vec![key_press(key); if pause == 0 { 2 } else { 1 }].concat());
            h.run_steps(pause);
            for _ in 0..30 {
                frame(&mut h, &key_press(key));
            }
            asked(&mut h, &format!("{key:?}, held after {pause} frames"));
            withdraw(&mut h);
        }
    }

    // A press of its own, after the question was there, is the answer.
    frame(&mut h, &click(at));
    asked(&mut h, "one click");
    frame(&mut h, &click(at));
    settle(&mut h);
    let replaced = Preset::from_bytes(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(replaced.params, values(&h), "the explicit answer replaces the file");
    h.get_by_label("Save");

    // The same from the keyboard: the focus waits in the name field, next to the answer.
    h.get_by_label("Lorenz").click();
    settle(&mut h);
    h.get_by_label("Save").focus();
    settle(&mut h);
    for key in [egui::Key::Enter, egui::Key::Tab, egui::Key::Enter] {
        frame(&mut h, &key_press(key));
        settle(&mut h);
    }
    assert_eq!(Preset::from_bytes(&std::fs::read(&file).unwrap()).unwrap().params.model(), Model::Lorenz);
    std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
}

/// "Overwrite" cannot be pressed for its first half second. Whatever was
/// pressed while it was shown like that is no answer, also if it is handled
/// later, when the button can be pressed.
#[test]
fn a_press_on_a_button_that_was_disabled_is_not_an_answer_later() {
    use egui::Key;
    let (tap, one) = (|key| key_press(key), |at| click(at).to_vec());
    let assistive = |h: &Harness<'_, Fixture>| {
        let (target_node, target_tree) = h.get_by_label("Overwrite").accesskit_node().locate();
        let action = egui::accesskit::Action::Click;
        vec![egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest { action, target_tree, target_node, data: None })]
    };
    std::thread::scope(|s| {
        for case in 0..6 {
            s.spawn(move || {
                let (mut early, mut answered) = (0, 0);
                for idle in 0..14 {
                    let (mut h, file, at) = about_to_overwrite(&format!("disabled-{case}"));
                    let old = std::fs::read(&file).unwrap();
                    frame(&mut h, &one(at));
                    h.run_steps(2 + idle);
                    h.get_by_role_and_label(Role::TextInput, "Save as").focus();
                    h.step();
                    let (what, events) = match case {
                        0 => ("Escape, then a click", [tap(Key::Escape), one(at)].concat()),
                        1 => ("four clicks", vec![one(at); 4].concat()),
                        2 => ("Tab, Enter", [tap(Key::Tab), tap(Key::Enter)].concat()),
                        3 => ("Space, Tab, Enter", [tap(Key::Space), tap(Key::Tab), tap(Key::Enter)].concat()),
                        4 => ("an assistive tool", assistive(&h)),
                        _ => ("Escape, then an assistive tool", [tap(Key::Escape), assistive(&h)].concat()),
                    };
                    let shown_disabled = h.get_by_label("Overwrite").accesskit_node().is_disabled();
                    frame(&mut h, &events);
                    settle(&mut h);
                    let changed = std::fs::read(&file).unwrap() != old;
                    assert_eq!(changed, !shown_disabled, "{what}, {idle} idle frames after the question");
                    if shown_disabled {
                        early += 1;
                        // The question still stands, and can be answered now.
                        let at = h.get_by_label("Overwrite").rect().center();
                        frame(&mut h, &one(at));
                        settle(&mut h);
                        assert_ne!(std::fs::read(&file).unwrap(), old, "{what}, then a press of its own");
                    } else {
                        answered += 1;
                    }
                    std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
                }
                assert!(early > 3 && answered > 2, "both sides of the half second: {early}, {answered}");
            });
        }
    });
}

/// The buttons of the saved presets move when a file is added. A click that
/// was made before does not go to the preset that took the place.
#[test]
fn a_click_does_not_load_the_preset_that_moved_into_its_place() {
    let (mut h, file, save) = about_to_overwrite("moved");
    // "Mime" is listed before "Mine"; the sound in the editor is saved as that.
    h.get_by_role_and_label(Role::TextInput, "Save as").click();
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run();
    h.get_by_role_and_label(Role::TextInput, "Save as").type_text("Mime");
    settle(&mut h);
    let mine = h.get_by_label("Load Mine").rect().center();
    h.state().port.take_events();
    frame(&mut h, &[click(save), click(mine)].concat());
    settle(&mut h);
    assert!(h.get_by_label("Load Mime").rect().contains(mine), "the new file took the place");
    assert!(h.state().ui.status.starts_with("Saved"), "nothing was loaded: {}", h.state().ui.status);
    assert!(h.state().port.take_events().is_empty());
    std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
}

#[test]
fn presets_save_load_and_never_overwrite_silently() {
    let dir = temp_dir("presets");
    let mut fx = Fixture::new(true);
    fx.ui.preset_dir = Some(dir.clone());
    let mut h = tall(fx);
    h.get_by_label("Save / Load").click();
    h.run();
    h.get_by_label("No saved presets yet");

    // Shape a sound, name it, save it.
    h.get_by_label("Thomas").click();
    h.run();
    type_value(&mut h, "Rate", "3");
    let saved = values(&h);
    h.get_by_role_and_label(Role::TextInput, "Save as").click();
    h.run();
    h.get_by_role_and_label(Role::TextInput, "Save as").type_text("Bright Thing");
    h.run();
    h.get_by_label("Save").click();
    h.run();
    let file = dir.join("Bright Thing.attractorpreset");
    assert!(file.is_file(), "the preset file was written");
    assert_eq!(
        Preset::from_bytes(&std::fs::read(&file).unwrap()).unwrap(),
        Preset { name: "Bright Thing".into(), description: String::new(), params: saved }
    );
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "no temporary file is left behind");

    // Change the sound; saving under the same name asks first and changes nothing.
    h.get_by_label("Lorenz").click();
    h.run();
    h.get_by_label("Save").click();
    h.run();
    assert!(has_text(&h, "already exists"));
    assert_eq!(Preset::from_bytes(&std::fs::read(&file).unwrap()).unwrap().params, saved, "the existing preset is untouched");
    // The listed preset loads back: the model returns to Thomas, through gestures.
    h.state().port.take_events();
    h.get_by_label("Load Bright Thing").click();
    h.run();
    assert_eq!(values(&h), saved);
    let events = h.state().port.take_events();
    assert!(well_formed(&events) && sets(&events) == vec![P::Model], "{events:?}");
    // Saving again asks again; the explicit second click overwrites.
    h.get_by_label("Orbit").click();
    h.run();
    h.get_by_label("Save").click();
    h.run();
    assert!(has_text(&h, "already exists"));
    settle(&mut h);
    h.get_by_label("Overwrite").click();
    h.run();
    assert_eq!(Preset::from_bytes(&std::fs::read(&file).unwrap()).unwrap().params.get(P::Mode), 0.0);

    // Loading a file by path; a broken file changes nothing and says why.
    let bad = dir.join("broken.attractorpreset");
    std::fs::write(&bad, b"{ not a preset").unwrap();
    // So does a state document under a preset's name, and a preset with a value out of range.
    let state = dir.join("state.attractorpreset");
    std::fs::write(&state, at_core::state::PluginState::default().to_bytes()).unwrap();
    let out_of_range = dir.join("range.attractorpreset");
    let text = String::from_utf8(Preset { name: "X".into(), description: String::new(), params: saved }.to_bytes()).unwrap();
    std::fs::write(&out_of_range, text.replace("\"rate\": 3.0", "\"rate\": 30.0")).unwrap();
    for file in [&bad, &state, &out_of_range] {
        let before = values(&h);
        h.state_mut().ui.status.clear();
        let field = h.get_by_role_and_label(Role::TextInput, "Load file");
        field.click();
        h.run();
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.run();
        h.get_by_role_and_label(Role::TextInput, "Load file").type_text(file.to_str().unwrap());
        h.run();
        h.state().port.take_events();
        h.get_by_label("Load").click();
        h.run();
        assert_eq!(values(&h), before, "{}: a rejected file leaves the patch alone", file.display());
        assert!(h.state().port.take_events().is_empty());
        assert!(h.state().ui.status.contains(file.file_name().unwrap().to_str().unwrap()), "status: {}", h.state().ui.status);
        assert!(!h.state().ui.status.contains("Loaded"), "status: {}", h.state().ui.status);
    }
    // An empty name is refused before anything is written.
    let mut fx = Fixture::new(true);
    fx.ui.preset_dir = Some(dir.clone());
    let mut h = tall(fx);
    h.get_by_label("Save / Load").click();
    h.run();
    h.get_by_label("Save").click();
    h.run();
    assert!(has_text(&h, "give the preset a name"));
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 4);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// "Overwrite" is the answer to a question about one sound. Whatever replaces
/// that sound as a whole withdraws the question; turning a knob does not.
#[test]
fn a_pending_overwrite_question_does_not_outlive_the_sound_it_was_about() {
    let dir = temp_dir("overwrite-question");
    let mut fx = Fixture::new(true);
    fx.ui.preset_dir = Some(dir.clone());
    let mut h = tall(fx);
    h.get_by_label("Save / Load").click();
    h.run();
    h.get_by_role_and_label(Role::TextInput, "Save as").click();
    h.run();
    h.get_by_role_and_label(Role::TextInput, "Save as").type_text("Mine");
    h.run();
    h.get_by_label("Save").click();
    h.run();
    let file = dir.join("Mine.attractorpreset");
    let original = std::fs::read(&file).unwrap();
    let ask = |h: &mut Harness<'_, Fixture>| {
        h.get_by_label("Save").click();
        // Long enough for the question to take an answer.
        settle(h);
        assert!(!h.get_by_label("Overwrite").accesskit_node().is_disabled());
    };
    type Replace = fn(&mut Harness<'_, Fixture>);
    let replacements: [(&str, Replace); 4] = [
        ("the preset picker", |h| choose_preset(h, "Spiral Bass")),
        ("the next button", |h| h.get_by_label(">").click()),
        ("a preset file", |h| h.get_by_label("Load Mine").click()),
        ("a state restored by the host", |h| h.state().port.host_restores(&FACTORY[3].values())),
    ];
    for (what, replace) in replacements {
        ask(&mut h);
        replace(&mut h);
        h.run();
        assert!(h.query_by_label("Overwrite").is_none(), "{what} replaced the sound: the question is withdrawn");
        assert_eq!(std::fs::read(&file).unwrap(), original, "{what}: nothing was written");
    }
    // The answer arrives together with what replaces the sound: it was about the sound before.
    for host in [false, true] {
        ask(&mut h);
        let mut events = click(h.get_by_label("Overwrite").rect().center()).to_vec();
        if host {
            h.state().port.host_restores(&FACTORY[7].values());
        } else {
            events = [click(h.get_by_label(">").rect().center()).to_vec(), events].concat();
        }
        frame(&mut h, &events);
        settle(&mut h);
        assert_eq!(std::fs::read(&file).unwrap(), original, "replaced by the host: {host}");
        h.get_by_label("Save");
    }
    // The next press asks again and still writes nothing.
    ask(&mut h);
    assert_eq!(std::fs::read(&file).unwrap(), original);
    // An edit of the same sound leaves the question open, and the answer saves what is heard.
    type_value(&mut h, "Rate", "3");
    h.get_by_label("Overwrite").click();
    settle(&mut h);
    assert_eq!(Preset::from_bytes(&std::fs::read(&file).unwrap()).unwrap().params, values(&h));
    std::fs::remove_dir_all(&dir).unwrap();
}
