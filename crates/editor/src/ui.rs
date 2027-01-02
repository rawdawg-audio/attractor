//! The editor's widgets and behaviour, independent of any window system.
//!
//! [`EditorUi::draw`] is a plain egui function: the embedded window calls it
//! every frame, and the tests drive the very same function with real pointer
//! and keyboard input.
//!
//! The editor keeps no copy of the patch. Every frame it reads the values
//! from the [`HostPort`], so host automation and state restores show up by
//! themselves and nothing can be echoed back. Everything it shows as live
//! (the trajectory, the scope, the meters) came from the audio thread
//! through the port; what it computes itself (the preview, the envelope
//! shape) is labelled as such. It changes the sound only through the port.

use crate::library::{self, LibraryError};
use crate::port::HostPort;
use crate::theme;
use crate::trajectory::{Feed, Preview};
use crate::views::{self, Plane};
use at_core::dynamics::{Mode, Model};
use at_core::engine::{Meter, CEILING_KNEE, TRAJECTORY_INTERVAL};
use at_core::params::{Mapping, ParamDesc, ParamId, ParamValues, DESCRIPTORS, PARAM_COUNT};
use at_core::presets::FACTORY;
use at_core::state::{Preset, MAX_NAME_BYTES};
use at_core::voice::MAX_VOICES;
use egui::{Rect, RichText, Sense, Vec2};
use std::path::PathBuf;

/// Frames without a new meter publish after which telemetry is shown as
/// "audio not running" instead of a stale value.
const STALE_FRAMES: u32 = 45;
/// Status text when the plugin refuses an edit.
const QUEUE_FULL: &str = "The plugin is not taking edits right now (its edit queue is full)";
/// Shortest time between two computations of the preview, in seconds.
pub const PREVIEW_INTERVAL: f64 = 0.12;
/// Share of a continuous control's travel one wheel notch moves it.
pub const WHEEL_STEP: f64 = 0.01;
/// The note under the latched selectors.
pub const NEXT_NOTE: &str = "Attractor, Mode and Seed apply to the next note; sounding notes keep theirs";
/// What the Influence control says in Orbit.
pub const INFLUENCE_IN_ORBIT: &str = "Tuned only: no effect in Orbit";

/// The flow controls, right of the portrait, in display order.
pub const FLOW: [ParamId; 5] = [ParamId::Dynamics, ParamId::Rate, ParamId::Projection, ParamId::Influence, ParamId::Width];
/// The envelope.
pub const ENVELOPE: [ParamId; 4] = [ParamId::Attack, ParamId::Decay, ParamId::Sustain, ParamId::Release];
/// Level and start.
pub const LEVEL: [ParamId; 3] = [ParamId::Velocity, ParamId::OutputDb, ParamId::Seed];

/// What the phase portrait of the last frame shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Portrait {
    /// `true`: records of a sounding voice, from the audio thread.
    /// `false`: the editor's own preview of the patch. Not audio.
    pub live: bool,
    pub model: Model,
    /// Raw states `(x, y, z)`, oldest first, exactly as received or computed.
    pub points: Vec<[f32; 3]>,
    /// Note-on serial of the traced voice (live only).
    pub serial: Option<u32>,
    /// The coefficient (ρ, c or b): of the traced voice when live, of the
    /// previewed patch otherwise.
    pub coefficient: f64,
    /// Model time the preview covers (preview only).
    pub window: Option<f64>,
    /// Consecutive points are drawn joined by lines (close neighbours of one
    /// unbroken series); otherwise as separate points.
    pub joined: bool,
}

/// Widths of one control row.
#[derive(Clone, Copy)]
struct Metrics {
    label: f32,
    slider: f32,
}

/// Editor view state. Holds nothing the plugin needs to persist.
#[derive(Debug)]
pub struct EditorUi {
    /// Parameter whose slider is being dragged inside a begun gesture.
    dragging: Option<ParamId>,
    /// A drag that a state restore interrupted: ignored until it ends.
    suppressed: Option<ParamId>,
    seen_restores: Option<u32>,
    /// Parameter whose value is being typed, and the text so far.
    editing: Option<ParamId>,
    edit_text: String,
    edit_focus: bool,
    /// Last user-visible message.
    pub status: String,
    /// The factory preset loaded completely or recognised most recently: where the
    /// arrows step from, also when the patch was edited since.
    last_factory: Option<usize>,
    /// Whether the list of factory presets is open.
    picker_open: bool,
    library_open: bool,
    save_name: String,
    import_path: String,
    confirm_overwrite: bool,
    /// When the "Overwrite" question was first shown, in the toolkit's time.
    question_since: Option<f64>,
    /// Whether the question can be answered, see [`EditorUi::question_too_new`].
    question_open: bool,
    /// Folder for user presets (`None`: unavailable).
    pub preset_dir: Option<PathBuf>,
    listing: Vec<(String, PathBuf)>,
    meter: Meter,
    meter_seq: u32,
    meter_stale: u32,
    meter_seen: bool,
    hold_l: f32,
    hold_r: f32,
    hold_pre: f32,
    plane: Plane,
    feed: Feed,
    preview: Option<Preview>,
    preview_time: f64,
    portrait: Option<Portrait>,
    scope: Vec<[f32; 2]>,
    rects: [Option<Rect>; PARAM_COUNT],
    model_rects: [Option<Rect>; 3],
    mode_rects: [Option<Rect>; 2],
    panic_rect: Option<Rect>,
    portrait_rect: Option<Rect>,
    scope_rect: Option<Rect>,
}

impl Default for EditorUi {
    fn default() -> Self {
        Self::new()
    }
}

fn snapshot_values(port: &dyn HostPort) -> ParamValues {
    ParamValues(std::array::from_fn(|i| port.param(DESCRIPTORS[i].id)))
}

/// The error of converting the plain value of a logarithmic parameter to
/// normalized form and back, in normalized units: at most 7 epsilon over 20
/// round trips of 200 000 values of each. Twice that leaves room for another
/// platform's `ln` and `powf`. With the other mappings the first trip gives a
/// number that every later trip returns unchanged, so they need none.
const LOG_CONVERSION_ERROR: f64 = 16.0 * f64::EPSILON;

/// `true` if `value` is the preset's value, or what is left of it after a
/// host has carried it in normalized form (VST3), in double or in single
/// precision. Nothing else near it counts, not even the next number, except
/// where the conversion itself is inexact: inside the range of a logarithmic
/// parameter.
fn same_setting(d: &ParamDesc, preset: f64, value: f64) -> bool {
    // Checked first: the conversion puts something valid in place of a value that is not.
    if !d.is_valid_plain(value) {
        return false;
    }
    let sent = d.to_normalized(preset);
    let carried = [sent, f64::from(sent as f32)];
    if value == preset || carried.iter().any(|n| d.sanitize_normalized(*n) == Some(value)) {
        return true;
    }
    let inexact = d.mapping == Mapping::Log && sent > 0.0 && sent < 1.0;
    let got = d.to_normalized(value);
    inexact && carried.iter().any(|n| (got - n).abs() <= LOG_CONVERSION_ERROR)
}

/// Index of the factory preset that `values` is, see [`same_setting`].
pub fn matching_factory(values: &ParamValues) -> Option<usize> {
    FACTORY.iter().position(|p| {
        let preset = p.values();
        DESCRIPTORS.iter().all(|d| same_setting(d, preset.get(d.id), values.get(d.id)))
    })
}

/// The factory preset the arrows go to from `last`, the one loaded or
/// recognised most recently. Always its neighbour, whatever has been edited
/// since; with no preset to start from, the first or the last of the list.
fn neighbour(last: Option<usize>, forward: bool) -> usize {
    let n = FACTORY.len();
    match (last, forward) {
        (Some(i), true) => (i + 1) % n,
        (Some(i), false) => (i + n - 1) % n,
        (None, true) => 0,
        (None, false) => n - 1,
    }
}

/// How long the "Overwrite" question is shown before it can be answered, in
/// seconds: the longest double-click of the systems' usual settings.
const QUESTION_DELAY: f64 = 0.5;

/// Gives every press a frame of its own: a pointer button, Enter, Space,
/// Escape or Tab, an assistive tool's action. The events behind it wait for
/// the next frame, which is asked for at once.
///
/// The window system delivers whatever happened since the last frame, which
/// can be two clicks, or clicks on two buttons, or Escape and a release. The
/// editor and the toolkit ask "was this pressed in this frame", and know
/// neither how often nor in which order. With one such event per frame every
/// press takes effect, in the order it was made.
///
/// A pointer is aimed at what is on the screen. If a press had to wait, and an
/// earlier one has put something else in its place by then (a question, an
/// open list, what a closed list had covered), it is dropped: it was not meant
/// for that. The same if its target was shown, but could not be pressed yet.
///
/// A key acts on what has the focus, so it waits until the focus is where the
/// key before it has sent it. An arrow key that moves the focus has a frame of
/// its own too. Repeats of one that steps a slider or moves a text cursor stay
/// together: these widgets count them, and a held key must not fill the queue
/// when frames are slow.
#[derive(Default)]
struct OnePressPerFrame {
    /// The events that wait, and what each was aimed at when it arrived.
    waiting: Vec<(egui::Event, Option<Target>)>,
    /// The sliders drawn so far.
    sliders: std::collections::HashSet<egui::Id>,
    /// What had the focus at the start of the last frame.
    focus: Option<egui::Id>,
    /// Whether the last frame had a Tab.
    tabbed: bool,
}

/// The widget an event is aimed at, and whether it was enabled.
type Target = (egui::Id, bool);

/// What a key press does to the frame it is in.
#[derive(Clone, Copy, PartialEq)]
enum KeyPress {
    /// It acts, or moves the focus: nothing behind it belongs to this frame.
    Ends,
    /// The widget with the focus counts it, or nothing has the focus.
    Counted,
    /// The focus is still on its way, or the widget that got it has not claimed its arrow keys yet.
    TooEarly,
    /// Nothing that matters here.
    Passes,
}

impl OnePressPerFrame {
    /// How many of `events` belong to one frame.
    fn one_frame(events: &[(egui::Event, Option<Target>)], key_press: impl Fn(egui::Key) -> KeyPress) -> usize {
        use egui::Event;
        let mut counted = None;
        for (i, (event, _)) in events.iter().enumerate() {
            let press = match event {
                Event::PointerButton { .. } | Event::AccessKitActionRequest(_) => KeyPress::Ends,
                Event::Key { key, pressed: true, .. } => key_press(*key),
                _ => KeyPress::Passes,
            };
            match (press, event) {
                (KeyPress::TooEarly, _) => return i,
                (KeyPress::Ends, _) if counted.is_some() => return i,
                (KeyPress::Ends, _) => {
                    // The Space key is followed by its character, which belongs to what has the focus now.
                    let text = matches!(events.get(i + 1), Some((Event::Text(_), _)));
                    return i + 1 + usize::from(text);
                }
                // There and back is not nothing: a slider rounds every step.
                (KeyPress::Counted, Event::Key { key, .. }) if *counted.get_or_insert(*key) != *key => return i,
                _ => {}
            }
        }
        events.len()
    }

    /// What `key` does in the next frame, with the focus at `focus`.
    fn key_press(&self, key: egui::Key, focus: Option<egui::Id>, text: bool) -> KeyPress {
        use egui::Key;
        // Backwards, and from the last widget to the first, a Tab takes the toolkit one more frame.
        let on_its_way = self.tabbed && (focus == self.focus || focus.is_none());
        let sideways = matches!(key, Key::ArrowLeft | Key::ArrowRight);
        match key {
            Key::Escape => KeyPress::Ends,
            Key::Enter | Key::Space | Key::Tab if on_its_way => KeyPress::TooEarly,
            Key::Enter | Key::Space | Key::Tab => KeyPress::Ends,
            Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown => {
                let slider = focus.is_some_and(|id| self.sliders.contains(&id));
                if on_its_way || focus != self.focus {
                    KeyPress::TooEarly
                } else if focus.is_none() || text || (slider && sideways) {
                    KeyPress::Counted
                } else {
                    KeyPress::Ends
                }
            }
            _ => KeyPress::Passes,
        }
    }
}

impl egui::Plugin for OnePressPerFrame {
    fn debug_name(&self) -> &'static str {
        "attractor: one press per frame"
    }

    fn input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        let mut events = std::mem::take(&mut self.waiting);
        events.extend(input.events.drain(..).map(|e| {
            let target = aimed_at(ctx, &e);
            (e, target)
        }));

        let (focus, text) = (ctx.memory(|m| m.focused()), ctx.text_edit_focused());
        let here = Self::one_frame(&events, |key| self.key_press(key, focus, text));
        self.waiting = events.split_off(here);
        self.focus = focus;
        self.tabbed = events.iter().any(|(e, _)| matches!(e, egui::Event::Key { key: egui::Key::Tab, pressed: true, .. }));

        let meant = |e: &egui::Event, target: Option<Target>| match e {
            // An assistive tool names its target, so only what that was like matters.
            egui::Event::AccessKitActionRequest(r) if r.action == egui::accesskit::Action::Click => {
                target.is_none_or(|(_, enabled)| enabled)
            }
            _ => aimed_at(ctx, e) == target,
        };
        input.events = events.into_iter().filter(|(e, target)| meant(e, *target)).map(|(e, _)| e).collect();
    }

    fn on_begin_pass(&mut self, ui: &mut egui::Ui) {
        if !self.waiting.is_empty() {
            ui.ctx().request_repaint();
        }
    }
}

/// The widget on the screen that `event` is aimed at, if it is a press.
fn aimed_at(ctx: &egui::Context, event: &egui::Event) -> Option<Target> {
    let widget = match event {
        egui::Event::PointerButton { pos, pressed: true, .. } => widget_at(ctx, *pos),
        egui::Event::AccessKitActionRequest(r) if r.action == egui::accesskit::Action::Click => ctx.viewport(|v| {
            let mut widgets = v.prev_pass.widgets.layers().flat_map(|(_, widgets)| widgets);
            widgets.find(|w| w.id.accesskit_id() == r.target_node).copied()
        }),
        _ => None,
    };
    widget.map(|w| (w.id, w.enabled))
}

/// The topmost layer that has something at `pos` on the screen, which is the
/// last complete frame. An open list covers what is below it; a tooltip covers
/// nothing.
fn layer_at(ctx: &egui::Context, pos: egui::Pos2) -> Option<egui::LayerId> {
    let layers: Vec<egui::LayerId> = ctx.memory(|m| m.layer_ids().filter(|l| l.order != egui::Order::Tooltip).collect());
    ctx.viewport(|v| {
        let something = |l: &egui::LayerId| v.prev_pass.widgets.get_layer(*l).any(|w| w.interact_rect.contains(pos));
        layers.into_iter().rev().find(something)
    })
}

/// The topmost widget at `pos` on the screen that takes clicks or drags.
fn widget_at(ctx: &egui::Context, pos: egui::Pos2) -> Option<egui::WidgetRect> {
    let layer = layer_at(ctx, pos)?;
    let takes = |w: &&egui::WidgetRect| w.interact_rect.contains(pos) && w.sense.interactive();
    ctx.viewport(|v| v.prev_pass.widgets.get_layer(layer).filter(takes).last().copied())
}

/// The button a press or a release at `pos` is on.
fn button_at(ctx: &egui::Context, pos: egui::Pos2) -> Option<egui::Id> {
    widget_at(ctx, pos).filter(|w| w.enabled && w.sense.senses_click()).map(|w| w.id)
}

/// The press (`true`) or release of a pointer button in this frame, and where
/// it was. There is at most one, see [`OnePressPerFrame`].
fn pointer_button(ctx: &egui::Context) -> Option<(egui::Pos2, egui::PointerButton, bool)> {
    ctx.input(|i| {
        i.events.iter().find_map(|e| match e {
            egui::Event::PointerButton { pos, button, pressed, .. } => Some((*pos, *button, *pressed)),
            _ => None,
        })
    })
}

/// Whether Escape was pressed in this frame; then nothing else was.
fn escape(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.key_pressed(egui::Key::Escape))
}

/// `true` when a button is pressed and released on it, or activated with the
/// keyboard or by an assistive tool.
///
/// The toolkit's own click is not used for the pointer, because its rule is
/// another one: no click if the pointer moved more than a few points or the
/// press was a long one (then nothing would happen, without a word), but a
/// click if the release was just outside the button, which takes a press back.
/// Escape takes back a press that is still held, as it ends a drag.
fn activated(resp: &egui::Response) -> bool {
    // Sensing the drag too keeps a moving press on this button (and off the scroll area).
    let held = resp.interact(Sense::drag());
    let ctx = &held.ctx;
    let key = held.id.with("pressed in frame");
    let frame = ctx.cumulative_frame_nr();
    // Only the previous frame counts: a button that was hidden meanwhile is not pressed any more.
    let was_pressed = ctx.data(|d| d.get_temp::<u64>(key)).is_some_and(|last| frame.saturating_sub(last) <= 1);
    let (mut pressed, mut acted) = (was_pressed && !escape(ctx), false);
    if let Some((pos, egui::PointerButton::Primary, down)) = pointer_button(ctx) {
        let here = held.enabled() && button_at(ctx, pos) == Some(held.id);
        acted = !down && was_pressed && here;
        pressed = down && here;
    }
    if pressed {
        ctx.data_mut(|d| d.insert_temp(key, frame));
    } else if was_pressed {
        ctx.data_mut(|d| d.remove::<u64>(key));
    }
    acted || resp.flags.contains(egui::response::Flags::FAKE_PRIMARY_CLICKED)
}

/// `true` if records `per_record` model-time units apart are close enough
/// on `model`'s attractor to be joined by straight lines without drawing a
/// shape the trajectory does not have: a twentieth of the model's reference
/// scale (Lorenz 0.04, Rössler 0.3, Thomas 0.5 model-time units).
pub fn close_enough_to_join(model: Model, per_record: f64) -> bool {
    per_record.is_finite() && per_record <= 0.05 * model.time_scale()
}

impl EditorUi {
    pub fn new() -> Self {
        EditorUi {
            dragging: None,
            suppressed: None,
            seen_restores: None,
            editing: None,
            edit_text: String::new(),
            edit_focus: false,
            status: String::new(),
            last_factory: None,
            picker_open: false,
            library_open: false,
            save_name: String::new(),
            import_path: String::new(),
            confirm_overwrite: false,
            question_since: None,
            question_open: false,
            preset_dir: library::user_preset_dir(),
            listing: Vec::new(),
            meter: Meter::default(),
            meter_seq: 0,
            meter_stale: 0,
            meter_seen: false,
            hold_l: 0.0,
            hold_r: 0.0,
            hold_pre: 0.0,
            plane: Plane::XY,
            feed: Feed::default(),
            preview: None,
            preview_time: f64::NEG_INFINITY,
            portrait: None,
            scope: Vec::new(),
            rects: [None; PARAM_COUNT],
            model_rects: [None; 3],
            mode_rects: [None; 2],
            panic_rect: None,
            portrait_rect: None,
            scope_rect: None,
        }
    }

    /// What the phase portrait of the last frame was drawn from.
    pub fn portrait(&self) -> Option<&Portrait> {
        self.portrait.as_ref()
    }

    /// The plane the portrait shows.
    pub fn plane(&self) -> Plane {
        self.plane
    }

    /// The output frames the scope of the last frame was drawn from, oldest
    /// first (empty while audio is not running).
    pub fn scope(&self) -> &[[f32; 2]] {
        &self.scope
    }

    /// Times the live trajectory was restarted because records were lost.
    pub fn telemetry_gaps(&self) -> u32 {
        self.feed.gaps()
    }

    /// The parameter currently being dragged, if any.
    pub fn dragging(&self) -> Option<ParamId> {
        self.dragging
    }

    /// Where the main control of `id` was drawn in the last frame: its
    /// slider, or for Attractor and Mode the button of the current value.
    pub fn control_rect(&self, id: ParamId) -> Option<Rect> {
        self.rects[id.index()]
    }

    /// Where the button of `model` was drawn in the last frame.
    pub fn model_button_rect(&self, model: Model) -> Option<Rect> {
        self.model_rects[model.index()]
    }

    /// Where the button of `mode` was drawn in the last frame.
    pub fn mode_button_rect(&self, mode: Mode) -> Option<Rect> {
        self.mode_rects[mode.index()]
    }

    /// Where the Panic button was drawn in the last frame.
    pub fn panic_rect(&self) -> Option<Rect> {
        self.panic_rect
    }

    /// Where the phase portrait was drawn in the last frame.
    pub fn portrait_rect(&self) -> Option<Rect> {
        self.portrait_rect
    }

    /// Where the scope was drawn in the last frame (`None` while it says
    /// that audio is not running).
    pub fn scope_rect(&self) -> Option<Rect> {
        self.scope_rect
    }

    /// The editor is going away, possibly in the middle of a drag: ends the
    /// open gesture so the host is not left waiting for it, and stops the
    /// audio thread publishing pictures nobody looks at.
    pub fn closing(&mut self, port: &dyn HostPort) {
        if let Some(id) = self.dragging.take() {
            port.end(id);
        }
        self.editing = None;
        if let Some(t) = port.telemetry() {
            self.feed.close(t);
        }
    }

    fn poll_meter(&mut self, port: &dyn HostPort) -> bool {
        let Some(reading) = port.meter() else { return false };
        // The counter only moves when the audio thread publishes, so "live"
        // means a publish happened since the last frame that saw one.
        // Visual ballistics only: a held value falls, and is never below
        // the newest real measurement.
        self.hold_l *= 0.93;
        self.hold_r *= 0.93;
        self.hold_pre *= 0.93;
        // No complete reading this time counts as nothing new.
        if let Some((m, seq)) = reading.filter(|(_, seq)| *seq != self.meter_seq) {
            self.meter_seen = true;
            self.meter_seq = seq;
            self.meter_stale = 0;
            self.meter = m;
            self.hold_l = self.hold_l.max(m.peak_l);
            self.hold_r = self.hold_r.max(m.peak_r);
            self.hold_pre = self.hold_pre.max(m.pre_peak);
        } else {
            self.meter_stale = self.meter_stale.saturating_add(1);
        }
        true
    }

    /// Whether real, current audio telemetry is available.
    pub fn meter_live(&self) -> bool {
        self.meter_seen && self.meter_stale < STALE_FRAMES
    }

    /// A state restore replaced the patch: an open drag is over (the host
    /// gets its end), and the rest of that drag is ignored.
    fn follow_restores(&mut self, port: &dyn HostPort) {
        let now = port.restore_generation();
        if self.seen_restores.is_some_and(|seen| seen != now) {
            if let Some(id) = self.dragging.take() {
                port.end(id);
                self.suppressed = Some(id);
            }
            self.editing = None;
            self.withdraw_overwrite();
            self.status = "The host restored a state".into();
        }
        self.seen_restores = Some(now);
    }

    /// A pending "Overwrite" question belongs to the sound it was asked
    /// about. When that sound is replaced as a whole, the next press of the
    /// button must ask again, not put another sound into the file.
    fn withdraw_overwrite(&mut self) {
        self.confirm_overwrite = false;
    }

    /// One complete gesture: begin, value, end. `false` (and a status
    /// line) if the plugin refused it.
    fn set_once(&mut self, port: &dyn HostPort, id: ParamId, plain: f64) -> bool {
        // The queue can have room for a gesture's begin and end but not for
        // its value: that counts as refused too.
        let rejected = port.rejected_edits();
        let taken = port.begin(id) && {
            port.set(id, plain);
            port.end(id);
            port.rejected_edits() == rejected
        };
        if !taken {
            self.status = QUEUE_FULL.into();
        }
        taken
    }

    /// Applies a whole patch from the editor: one gesture per parameter
    /// that actually changes. Says what happened in the status line:
    /// `loaded` if every change was taken, otherwise that the patch was
    /// not (or only partly) applied. Returns whether every change was taken.
    fn apply_patch(&mut self, port: &dyn HostPort, values: &ParamValues, loaded: String) -> bool {
        self.withdraw_overwrite();
        let mut refused = 0;
        for d in DESCRIPTORS.iter() {
            if port.param(d.id) != values.get(d.id) && !self.set_once(port, d.id, values.get(d.id)) {
                refused += 1;
            }
        }
        self.status = if refused == 0 { loaded } else { format!("Not loaded completely: {refused} control(s) were refused. {QUEUE_FULL}") };
        refused == 0
    }

    /// Decides what the portrait and the scope show this frame.
    fn rebuild_pictures(&mut self, port: &dyn HostPort, time: f64) {
        let live = self.meter_live();
        self.scope.clear();
        if live && port.telemetry().is_some() {
            self.scope.extend(self.feed.scope().iter().copied());
        }
        let playing = live && self.meter.voices > 0 && port.telemetry().is_some();
        if playing {
            let series = self.feed.series();
            let last = series.last();
            let model = last
                .and_then(|p| Model::ALL.get(p.model as usize).copied())
                .or(self.meter.model())
                .unwrap_or_else(|| Model::from_plain(port.param(ParamId::Model)));
            let per_record = self.meter.speed as f64 * TRAJECTORY_INTERVAL as f64 / (self.meter.sample_rate as f64).max(1.0);
            self.portrait = Some(Portrait {
                live: true,
                model,
                points: series.iter().map(|p| [p.x, p.y, p.z]).collect(),
                serial: last.map(|p| p.serial),
                coefficient: self.meter.coefficient as f64,
                window: None,
                joined: self.meter.sample_rate > 0.0 && close_enough_to_join(model, per_record),
            });
            return;
        }
        // Nothing sounds: the editor's own preview of the patch.
        let (model, dynamics) = (Model::from_plain(port.param(ParamId::Model)), port.param(ParamId::Dynamics));
        let stale = match &self.preview {
            None => true,
            Some(p) => p.model != model || (p.dynamics != dynamics && time - self.preview_time >= PREVIEW_INTERVAL),
        };
        if stale {
            self.preview = Some(Preview::compute(model, dynamics));
            self.preview_time = time;
        }
        let preview = self.preview.as_ref().expect("computed above");
        let current = self.portrait.as_ref().is_some_and(|p| !p.live && p.model == preview.model && p.coefficient == preview.coefficient);
        if !current {
            self.portrait = Some(Portrait {
                live: false,
                model: preview.model,
                points: preview.points.clone(),
                serial: None,
                coefficient: preview.coefficient,
                window: Some(preview.window),
                joined: true,
            });
        }
    }

    /// Draws the whole editor.
    pub fn draw(&mut self, ui: &mut egui::Ui, port: &dyn HostPort) {
        theme::apply(ui.ctx());
        ui.ctx().plugin_or_default::<OnePressPerFrame>();
        self.follow_restores(port);
        let telemetry = self.poll_meter(port);
        if let Some(t) = port.telemetry() {
            self.feed.poll(t);
        }
        let time = ui.input(|i| i.time);
        self.rebuild_pictures(port, time);
        self.rects = [None; PARAM_COUNT];
        self.scope_rect = None;
        egui::Frame::new().fill(theme::BG).inner_margin(8.0).show(ui, |ui| {
            egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
                self.header(ui, port);
                ui.separator();
                let width = ui.available_width().max(700.0);
                let narrow = width < 900.0;
                let metrics = if narrow { Metrics { label: 80.0, slider: 96.0 } } else { Metrics { label: 100.0, slider: 130.0 } };
                let portrait_width = (width * 0.55).floor();
                let portrait_height = (ui.available_height() - 232.0).clamp(170.0, 700.0);
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| self.portrait_panel(ui, port, portrait_width, portrait_height));
                    ui.add_space(6.0);
                    ui.vertical(|ui| self.flow_panel(ui, port, metrics));
                });
                ui.separator();
                self.bottom(ui, port, metrics, narrow, telemetry);
                if self.library_open {
                    ui.separator();
                    self.library(ui, port);
                }
                self.status_line(ui, port, telemetry);
                // Keeps the last row clear of the scroll bar that floats over the bottom edge.
                ui.add_space(12.0);
            });
        });
    }

    fn header(&mut self, ui: &mut egui::Ui, port: &dyn HostPort) {
        let values = snapshot_values(port);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("ATTRACTOR").strong().color(theme::accent(values.model())));

            // Preset selector: previous, chooser, next.
            let current = matching_factory(&values);
            if current.is_some() {
                self.last_factory = current;
            }
            let mut pick: Option<usize> = None;
            if activated(&ui.button("<").on_hover_text("Previous factory preset")) {
                pick = Some(neighbour(self.last_factory, false));
            }
            let shown = match current {
                Some(i) => FACTORY[i].name.to_owned(),
                None => "Custom patch".to_owned(),
            };
            ui.label("Preset");
            if let Some(i) = self.preset_list(ui, current, &shown) {
                pick = Some(i);
            }
            if activated(&ui.button(">").on_hover_text("Next factory preset")) {
                pick = Some(neighbour(self.last_factory, true));
            }
            if let Some(i) = pick {
                // A preset the plugin did not take is not where the arrows step from.
                if self.apply_patch(port, &FACTORY[i].values(), format!("Loaded {}", FACTORY[i].name)) {
                    self.last_factory = Some(i);
                }
            }
            if activated(&ui.selectable_label(self.library_open, "Save / Load").on_hover_text("Your own preset files")) {
                self.library_open = !self.library_open;
                if self.library_open {
                    self.refresh_listing();
                }
            }
            ui.label(RichText::new(format!("Next note: {} · {}", values.model().name(), values.mode().name())).color(theme::DIM))
                .on_hover_text(NEXT_NOTE);
            let panic = ui
                .add(egui::Button::new(RichText::new("Panic").color(theme::HOT)).min_size(Vec2::new(56.0, 20.0)))
                .on_hover_text("Silence every note now (all sound off). The patch is not changed.");
            self.panic_rect = Some(panic.rect);
            if activated(&panic) {
                port.panic();
                self.status = "Panic: every note was silenced".into();
            }
        });
    }

    /// The preset chooser: a button and the list it opens. The toolkit's own
    /// combo box opens and closes by the toolkit's clicks, which are not the
    /// editor's (see [`activated`]), so `picker_open` decides here. It changes
    /// with Escape, when the button is pressed, when a preset is chosen, and
    /// when something outside the list and its button is pressed: here and
    /// nowhere else, and never two of these in one frame.
    fn preset_list(&mut self, ui: &mut egui::Ui, current: Option<usize>, shown: &str) -> Option<usize> {
        use egui::{class::HasClasses as _, AtomExt as _};
        let arrow = egui::Atom::paint(Vec2::splat(ui.spacing().icon_width), |ui, args| {
            let size = Vec2::new(args.rect.width() * 0.7, args.rect.height() * 0.45);
            let rect = Rect::from_center_size(args.rect.center(), size);
            ui.painter().add(egui::Shape::rotated_triangle(rect, 0.0, ui.visuals().text_color()));
        });
        let arrow = arrow.atom_grow(true).atom_align(egui::Align2::RIGHT_CENTER);
        let mut face = egui::Button::new((shown, arrow)).min_size(Vec2::new(170.0, 0.0));
        face.classes_mut().add_class_if(egui::ComboBox::CLASS_OPEN, self.picker_open);
        let button = ui.add(face);
        // The accessible name carries what is selected, so assistive tools (and tests) read it.
        button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, format!("Preset: {shown}")));
        if escape(ui.ctx()) {
            self.picker_open = false;
        }
        if activated(&button) {
            self.picker_open = !self.picker_open;
        }
        let mut pick = None;
        let list = egui::Popup::from_response(&button)
            .kind(egui::PopupKind::Menu)
            .layout(egui::Layout::top_down_justified(egui::Align::Min))
            .gap(0.0)
            .width(button.rect.width())
            .close_behavior(egui::PopupCloseBehavior::IgnoreClicks)
            .open(self.picker_open)
            .show(|ui| {
                ui.set_min_width(ui.available_width());
                egui::ScrollArea::vertical().max_height(460.0).show(ui, |ui| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                    for (i, p) in FACTORY.iter().enumerate() {
                        if activated(&ui.selectable_label(current == Some(i), p.name).on_hover_text(p.description)) {
                            pick = Some(i);
                        }
                    }
                });
            });
        if let Some(list) = list {
            let ctx = ui.ctx();
            ctx.accesskit_node_builder(list.response.id, |node| node.set_role(egui::accesskit::Role::ListBox));
            let pressed_outside = pointer_button(ctx).is_some_and(|(pos, _, down)| {
                down && layer_at(ctx, pos) != Some(list.response.layer_id) && button_at(ctx, pos) != Some(button.id)
            });
            if pick.is_some() || pressed_outside {
                self.picker_open = false;
            }
        }
        pick
    }

    fn portrait_panel(&mut self, ui: &mut egui::Ui, port: &dyn HostPort, width: f32, height: f32) {
        let Some(view) = self.portrait.clone() else { return };
        ui.set_width(width);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Phase portrait").color(theme::accent(view.model)).strong());
            for plane in Plane::ALL {
                let on = self.plane == plane;
                let resp = ui.selectable_label(on, plane.name()).on_hover_text(format!(
                    "{} against {}",
                    views::axis_name(plane.axes().1),
                    views::axis_name(plane.axes().0)
                ));
                resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, format!("Plane {}", plane.name())));
                if activated(&resp) {
                    self.plane = plane;
                }
            }
        });
        let symbol = view.model.coefficient_symbol();
        let source = if view.live {
            let voice = view.serial.map_or_else(|| "waiting for the first record".to_owned(), |s| format!("voice {s}"));
            format!(
                "{} · live · {voice} · {symbol} = {:.4} · {} records{}",
                view.model.name(),
                view.coefficient,
                view.points.len(),
                if view.joined { "" } else { " (shown as points: too far apart to join)" }
            )
        } else {
            let why = if port.telemetry().is_none() {
                "no live trajectory in this host"
            } else if self.meter_live() {
                "no note is sounding"
            } else {
                "audio is not running"
            };
            format!(
                "{} · Preview (not audio): {:.0} model-time units from a fixed start · {symbol} = {:.4} · {why}",
                view.model.name(),
                view.window.unwrap_or(0.0),
                view.coefficient
            )
        };
        ui.add(egui::Label::new(RichText::new(source).color(if view.live { theme::TEXT } else { theme::DIM }).small()).truncate());
        let (resp, painter) = ui.allocate_painter(Vec2::new(width, height), Sense::hover());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, "Phase portrait"));
        self.portrait_rect = Some(resp.rect);
        views::paint_portrait(&painter, resp.rect, view.model, self.plane, &view.points, view.joined, view.live);

        // What the audio thread reports about the flow and its safety nets.
        ui.horizontal_wrapped(|ui| {
            if !self.meter_live() {
                return;
            }
            let m = &self.meter;
            if m.capped_voices > 0 {
                ui.label(
                    RichText::new(format!("Rate limited: {} voice(s), flow {:.0} units/s", m.capped_voices, m.speed)).color(theme::WARN).small(),
                )
                .on_hover_text(
                    "The key and Rate ask for more model time per sample than the solver's step budget allows; the flow runs at its top speed instead.",
                );
            } else if m.voices > 0 {
                ui.label(RichText::new(format!("Flow {:.0} units/s", m.speed)).color(theme::DIM).small());
            }
            if m.solver_faults > 0 {
                ui.label(RichText::new(format!("Solver faults {}", m.solver_faults)).color(theme::HOT).small())
                    .on_hover_text("A voice left the admitted range and was faded out. This should not happen: please report it.");
            }
        });
    }

    fn flow_panel(&mut self, ui: &mut egui::Ui, port: &dyn HostPort, metrics: Metrics) {
        let model = Model::from_plain(port.param(ParamId::Model));
        let mode = Mode::from_plain(port.param(ParamId::Mode));
        // The three systems.
        ui.horizontal(|ui| {
            self.name_label(ui, port, ParamId::Model, metrics.label);
            for m in Model::ALL {
                let on = m == model;
                let colour = theme::accent(m);
                let button = egui::Button::new(RichText::new(m.name()).color(if on { theme::BG } else { colour }).strong())
                    .fill(if on { colour } else { theme::RAISED })
                    .min_size(Vec2::new(66.0, 26.0));
                let resp = ui.add(button).on_hover_text(ParamId::Model.desc().tooltip);
                resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, m.name()));
                self.model_rects[m.index()] = Some(resp.rect);
                if on {
                    self.rects[ParamId::Model.index()] = Some(resp.rect);
                }
                if activated(&resp) && !on {
                    let _ = self.set_once(port, ParamId::Model, m.index() as f64);
                }
            }
        });
        // The two ways of playing them.
        ui.horizontal(|ui| {
            self.name_label(ui, port, ParamId::Mode, metrics.label);
            for m in Mode::ALL {
                let on = m == mode;
                let button = egui::Button::new(RichText::new(m.name()).color(if on { theme::BG } else { theme::TEXT }).strong())
                    .fill(if on { theme::TEXT } else { theme::RAISED })
                    .min_size(Vec2::new(66.0, 26.0));
                let resp = ui.add(button).on_hover_text(ParamId::Mode.desc().tooltip);
                resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, m.name()));
                self.mode_rects[m.index()] = Some(resp.rect);
                if on {
                    self.rects[ParamId::Mode.index()] = Some(resp.rect);
                }
                if activated(&resp) && !on {
                    let _ = self.set_once(port, ParamId::Mode, m.index() as f64);
                }
            }
        });
        ui.label(RichText::new(NEXT_NOTE).color(theme::DIM).small());
        ui.add_space(4.0);
        for id in FLOW {
            ui.horizontal(|ui| self.param_slider(ui, port, id, metrics));
            match id {
                ParamId::Dynamics => {
                    // The number the control really moves, for the system the next note will use.
                    let text = format!(
                        "{} {} = {:.4}",
                        model.name(),
                        model.coefficient_symbol(),
                        model.coefficient(port.param(ParamId::Dynamics))
                    );
                    ui.horizontal(|ui| {
                        ui.add_space(metrics.label + 6.0);
                        ui.label(RichText::new(text).color(theme::accent(model)).small());
                    });
                }
                ParamId::Rate if self.meter_live() && self.meter.capped_voices > 0 => {
                    ui.horizontal(|ui| {
                        ui.add_space(metrics.label + 6.0);
                        ui.label(
                            RichText::new(format!("capped: {} voice(s) at the speed limit", self.meter.capped_voices))
                                .color(theme::WARN)
                                .small(),
                        );
                    });
                }
                ParamId::Influence if mode == Mode::Orbit => {
                    ui.horizontal(|ui| {
                        ui.add_space(metrics.label + 6.0);
                        ui.label(RichText::new(INFLUENCE_IN_ORBIT).color(theme::DIM).small());
                    });
                }
                _ => {}
            }
        }
    }

    /// The name of a control. Double-click: back to the default.
    fn name_label(&mut self, ui: &mut egui::Ui, port: &dyn HostPort, id: ParamId, width: f32) -> egui::Response {
        let d = id.desc();
        let tip = format!(
            "{} ({} to {}; double-click the name for the default, {})",
            d.tooltip,
            d.format_plain(d.min),
            d.format_plain(d.max),
            d.format_plain(d.default)
        );
        // Influence does nothing in Orbit: its name is dimmed, the control still works.
        let idle = id == ParamId::Influence && Mode::from_plain(port.param(ParamId::Mode)) == Mode::Orbit;
        let text = RichText::new(d.label).color(if idle { theme::DIM } else { theme::TEXT });
        let name = ui.add_sized([width, 18.0], egui::Label::new(text).truncate().sense(Sense::click())).on_hover_text(tip);
        if name.double_clicked() {
            let _ = self.set_once(port, id, d.default);
        }
        name
    }

    /// One slider with its name, its value field and its gesture handling.
    fn param_slider(&mut self, ui: &mut egui::Ui, port: &dyn HostPort, id: ParamId, metrics: Metrics) {
        let d = id.desc();
        let plain = port.param(id);
        let name = self.name_label(ui, port, id, metrics.label);
        ui.spacing_mut().slider_width = metrics.slider;
        // Whole-number controls slide in their own units, one step per key press.
        let (resp, value) = if d.is_stepped() {
            let mut v = plain;
            let resp = ui.add(egui::Slider::new(&mut v, d.min..=d.max).step_by(1.0).show_value(false));
            (resp, v.round())
        } else {
            let mut n = d.to_normalized(plain);
            let resp = ui.add(egui::Slider::new(&mut n, 0.0..=1.0).show_value(false));
            (resp, d.to_plain(n))
        };
        ui.ctx().plugin::<OnePressPerFrame>().lock().sliders.insert(resp.id);
        let resp = resp.on_hover_text(d.tooltip);
        resp.widget_info(|| egui::WidgetInfo::slider(true, d.to_normalized(plain), d.label));
        self.rects[id.index()] = Some(resp.rect);

        if resp.drag_started() && self.suppressed != Some(id) {
            if port.begin(id) {
                self.dragging = Some(id);
            } else {
                self.suppressed = Some(id);
                self.status = QUEUE_FULL.into();
            }
        }
        if resp.changed() && self.suppressed != Some(id) {
            if self.dragging == Some(id) {
                port.set(id, value);
            } else {
                // A click on the track or a keyboard step: a complete edit.
                let _ = self.set_once(port, id, value);
            }
        }
        if resp.drag_stopped() {
            if self.dragging == Some(id) {
                port.end(id);
                self.dragging = None;
            }
            if self.suppressed == Some(id) {
                self.suppressed = None;
            }
        }
        // The wheel over a slider moves it (one complete edit per notch) and does not scroll the page.
        if resp.hovered() && self.dragging.is_none() {
            let notches: i32 = ui.input(|i| {
                i.events
                    .iter()
                    .map(|e| match e {
                        egui::Event::MouseWheel { delta, .. } if delta.y > 0.0 => 1,
                        egui::Event::MouseWheel { delta, .. } if delta.y < 0.0 => -1,
                        _ => 0,
                    })
                    .sum()
            });
            ui.ctx().input_mut(|i| i.smooth_scroll_delta = Vec2::ZERO);
            if notches != 0 && self.suppressed != Some(id) {
                let now = port.param(id);
                let next = if d.is_stepped() {
                    now + notches as f64
                } else {
                    d.to_plain((d.to_normalized(now) + notches as f64 * WHEEL_STEP).clamp(0.0, 1.0))
                };
                if let Some(next) = d.sanitize_plain(next).filter(|v| *v != now) {
                    let _ = self.set_once(port, id, next);
                }
            }
        }

        // The value: click it to type one.
        let text = d.format_plain(port.param(id));
        if self.editing == Some(id) {
            let edit = ui
                .add(egui::TextEdit::singleline(&mut self.edit_text).desired_width(68.0).char_limit(24).hint_text(text))
                .labelled_by(name.id);
            if std::mem::take(&mut self.edit_focus) {
                edit.request_focus();
            } else if edit.lost_focus() {
                if ui.input(|i| i.key_pressed(egui::Key::Enter)) && !self.edit_text.trim().is_empty() {
                    match d.parse_plain(&self.edit_text) {
                        Some(v) => {
                            let _ = self.set_once(port, id, v);
                        }
                        None => self.status = format!("\"{}\" is not a value for {}", self.edit_text.trim(), d.label),
                    }
                }
                self.editing = None;
            }
        } else {
            let field = ui
                .add(egui::Label::new(RichText::new(&text).color(theme::COLD).monospace()).sense(Sense::click()))
                .on_hover_text("Click to type a value, then press Enter");
            field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{} value {text}", d.label)));
            if activated(&field) {
                self.editing = Some(id);
                self.edit_text.clear();
                self.edit_focus = true;
            }
        }
    }

    fn bottom(&mut self, ui: &mut egui::Ui, port: &dyn HostPort, metrics: Metrics, narrow: bool, telemetry: bool) {
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new("Envelope").color(theme::ACCENT).strong());
                for id in ENVELOPE {
                    ui.horizontal(|ui| self.param_slider(ui, port, id, metrics));
                }
            });
            ui.vertical(|ui| {
                ui.label(RichText::new("Shape (from the four values)").color(theme::DIM).small());
                let (resp, painter) = ui.allocate_painter(Vec2::new(if narrow { 96.0 } else { 120.0 }, 78.0), Sense::hover());
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, "Envelope shape"));
                let v = snapshot_values(port);
                let points = views::envelope_points(
                    v.get(ParamId::Attack),
                    v.get(ParamId::Decay),
                    v.get(ParamId::Sustain),
                    v.get(ParamId::Release),
                    resp.rect.shrink(5.0),
                );
                views::paint_envelope(&painter, resp.rect, &points);
            });
            ui.add_space(4.0);
            ui.vertical(|ui| {
                ui.label(RichText::new("Level and start").color(theme::ACCENT).strong());
                for id in LEVEL {
                    ui.horizontal(|ui| self.param_slider(ui, port, id, metrics));
                }
                ui.label(RichText::new("Seed: where on the attractor each note starts (next note)").color(theme::DIM).small());
            });
            if !narrow {
                ui.add_space(4.0);
                ui.vertical(|ui| self.output_panel(ui, port, telemetry));
            }
        });
        if narrow {
            ui.separator();
            self.output_panel(ui, port, telemetry);
        }
    }

    /// The scope and the meters: real output, or a plain statement that there is none.
    fn output_panel(&mut self, ui: &mut egui::Ui, port: &dyn HostPort, telemetry: bool) {
        ui.label(RichText::new("Scope and meters").color(theme::ACCENT).strong());
        if !telemetry {
            ui.label(RichText::new("Meters unavailable in this host").color(theme::DIM));
            return;
        }
        if !self.meter_live() {
            ui.label(RichText::new("Meters: audio not running").color(theme::DIM));
            ui.label(RichText::new("Scope: audio not running").color(theme::DIM));
            return;
        }
        if port.telemetry().is_some() {
            let range = views::scope_range(&self.scope);
            ui.label(
                RichText::new(format!(
                    "Scope: the output, newest {} frames, ±{} of full scale",
                    self.scope.len(),
                    if range >= 1.0 { "1".to_owned() } else { format!("1/{:.0}", 1.0 / range) }
                ))
                .color(theme::DIM)
                .small(),
            );
            let width = ui.available_width().clamp(160.0, 420.0);
            let (resp, painter) = ui.allocate_painter(Vec2::new(width, 54.0), Sense::hover());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, "Output scope"));
            self.scope_rect = Some(resp.rect);
            views::paint_scope(&painter, resp.rect, &self.scope, range);
        } else {
            ui.label(RichText::new("Scope unavailable in this host").color(theme::DIM));
        }
        ui.horizontal_wrapped(|ui| {
            for (name, value) in [("L", self.hold_l), ("R", self.hold_r)] {
                let (rect, _) = ui.allocate_exact_size(Vec2::new(56.0, 10.0), Sense::hover());
                ui.painter().rect_filled(rect, 2.0, theme::RAISED);
                let mut fill = rect;
                fill.set_width(rect.width() * views::bar_fraction(value));
                ui.painter().rect_filled(fill, 2.0, if value >= CEILING_KNEE { theme::HOT } else { theme::COLD });
                ui.label(RichText::new(format!("{name} {:5.1} dB", views::db(value))).monospace().small());
            }
        });
        ui.horizontal_wrapped(|ui| {
            let shaping = self.hold_pre > CEILING_KNEE;
            let text = if shaping { format!("Ceiling active ({:+.1} dB in)", views::db(self.hold_pre)) } else { "Ceiling idle".to_owned() };
            ui.label(RichText::new(text).color(if shaping { theme::WARN } else { theme::DIM }).small()).on_hover_text(
                "Output above 0.85 of full scale is rounded off so it never passes 0.99. Lower Output if this is active most of the time.",
            );
            let m = &self.meter;
            ui.label(RichText::new(format!("Voices {}/{MAX_VOICES}", m.voices)).color(theme::DIM).small());
            ui.label(
                RichText::new(format!("Protection {}", m.protection))
                    .color(if m.protection > 0 { theme::WARN } else { theme::DIM })
                    .small(),
            )
            .on_hover_text("Output frames so far whose level was above the ceiling's knee.");
            ui.label(
                RichText::new(format!("Solver faults {}", m.solver_faults))
                    .color(if m.solver_faults > 0 { theme::HOT } else { theme::DIM })
                    .small(),
            )
            .on_hover_text("Voices that left the admitted range and were faded out. Stays 0.");
        });
    }

    fn status_line(&mut self, ui: &mut egui::Ui, port: &dyn HostPort, telemetry: bool) {
        let mut notes: Vec<String> = Vec::new();
        if telemetry && self.meter_seen {
            let m = &self.meter;
            if m.output_faults > 0 {
                notes.push(format!("{} internal fault(s): please report this", m.output_faults));
            }
            if m.rejected_calls > 0 {
                notes.push(format!("{} block(s) with malformed or too many events were refused and silenced", m.rejected_calls));
            }
            if m.ledger_overflows > 0 {
                notes.push(format!("{} note overflow(s): more than 4096 keys were held", m.ledger_overflows));
            }
            if m.malformed_events > 0 {
                notes.push(format!("{} malformed event(s) ignored", m.malformed_events));
            }
            if m.note_ends_dropped > 0 {
                notes.push(format!("{} note end(s) were not collected by the host and were dropped", m.note_ends_dropped));
            }
            if m.steals > 0 {
                notes.push(format!("{} voice(s) stolen ({MAX_VOICES} voices)", m.steals));
            }
            if m.residual_evictions > 0 {
                notes.push(format!("{} fade(s) cut short", m.residual_evictions));
            }
        }
        if self.feed.gaps() > 0 {
            notes.push(format!("{} gap(s) in the live trajectory (the picture was restarted, the sound is unaffected)", self.feed.gaps()));
        }
        let rejected = port.rejected_edits();
        if rejected > 0 {
            notes.push(format!("{rejected} edit(s) rejected: the edit queue was full"));
        }
        let refused = port.refused_reports();
        if refused > 0 {
            notes.push(format!("{refused} gesture report(s) dropped: the host kept refusing them (the edits were applied)"));
        }
        if !self.status.is_empty() || !notes.is_empty() {
            ui.separator();
        }
        if !self.status.is_empty() {
            ui.colored_label(theme::WARN, &self.status);
        }
        if !notes.is_empty() {
            ui.label(RichText::new(notes.join("   ·   ")).color(theme::DIM).small());
        }
    }

    fn refresh_listing(&mut self) {
        self.listing = self.preset_dir.as_deref().map(library::list).unwrap_or_default();
    }

    fn library(&mut self, ui: &mut egui::Ui, port: &dyn HostPort) {
        ui.label(RichText::new("Preset files").color(theme::ACCENT).strong());
        match &self.preset_dir {
            Some(d) => ui.label(RichText::new(format!("Folder: {}", d.display())).color(theme::DIM).small()),
            None => ui.label(RichText::new("No preset folder is available on this system").color(theme::WARN)),
        };
        ui.horizontal(|ui| {
            let label = ui.label("Save as");
            let name = self.save_name.trim().to_owned();
            let edit = ui
                .add(
                    egui::TextEdit::singleline(&mut self.save_name)
                        .char_limit(MAX_NAME_BYTES / 4)
                        .desired_width(160.0)
                        .hint_text("preset name"),
                )
                .labelled_by(label.id);
            // Spaces at the ends are not part of the name; a held Space key adds some.
            if self.save_name.trim() != name {
                self.confirm_overwrite = false;
            }
            let asking = self.confirm_overwrite;
            let label = if asking { "Overwrite" } else { "Save" };
            let wait = self.question_too_new(ui.ctx());
            // An id of its own: what was aimed at "Save" is not an answer.
            let button = ui.push_id(asking, |ui| ui.add_enabled(!wait, egui::Button::new(label))).inner;
            if activated(&button) {
                self.save(port);
                if self.confirm_overwrite && !asking && button.has_focus() {
                    // A held key must not answer. The name field is next to the answer, and does nothing on Enter.
                    edit.request_focus();
                }
            }
        });
        ui.horizontal(|ui| {
            let label = ui.label("Load file");
            ui.add(egui::TextEdit::singleline(&mut self.import_path).desired_width(300.0).hint_text("path to a .attractorpreset file"))
                .labelled_by(label.id);
            if activated(&ui.button("Load")) {
                let path = PathBuf::from(self.import_path.trim());
                self.import(&path, port);
            }
        });
        let listing = self.listing.clone();
        if listing.is_empty() {
            ui.label(RichText::new("No saved presets yet").color(theme::DIM));
        }
        // Another list, other buttons: a press aimed at one preset does not go to the one that took its place.
        ui.push_id(&listing, |ui| {
            ui.horizontal_wrapped(|ui| {
                for (name, path) in &listing {
                    if activated(&ui.button(format!("Load {name}"))) {
                        self.import(path, port);
                    }
                }
            });
        });
    }

    /// Whether "Overwrite" has only just appeared. It cannot be pressed for
    /// [`QUESTION_DELAY`], so that the second click of a double-click on
    /// "Save", at the same place, is no answer to a question nobody has read.
    /// Nor while presses wait that were made before that: a Tab among them
    /// would reach the button, and an Enter behind it would press it.
    fn question_too_new(&mut self, ctx: &egui::Context) -> bool {
        if !self.confirm_overwrite {
            self.question_since = None;
            self.question_open = false;
            return false;
        }
        if self.question_open {
            return false;
        }
        let now = ctx.input(|i| i.time);
        let left = QUESTION_DELAY - (now - *self.question_since.get_or_insert(now));
        if left > 0.0 {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(left));
        }
        self.question_open = left <= 0.0 && ctx.plugin::<OnePressPerFrame>().lock().waiting.is_empty();
        !self.question_open
    }

    fn save(&mut self, port: &dyn HostPort) {
        let Some(dir) = self.preset_dir.clone() else {
            self.status = LibraryError::NoDirectory.to_string();
            return;
        };
        let preset = Preset { name: self.save_name.trim().to_owned(), description: String::new(), params: snapshot_values(port) };
        if at_core::state::validate_name(&preset.name).is_err() {
            self.status = LibraryError::BadName.to_string();
            return;
        }
        match library::save(&dir, &preset, self.confirm_overwrite) {
            Ok(path) => {
                self.status = format!("Saved {}", path.display());
                self.confirm_overwrite = false;
                self.refresh_listing();
            }
            Err(LibraryError::Exists(path)) => {
                self.status = format!("{} already exists. Press Overwrite to replace it.", path.display());
                self.confirm_overwrite = true;
            }
            Err(e) => self.status = e.to_string(),
        }
    }

    /// Loads a preset file. On any error the current patch is untouched.
    fn import(&mut self, path: &std::path::Path, port: &dyn HostPort) {
        match library::load(path) {
            Ok(preset) => {
                self.apply_patch(port, &preset.params, format!("Loaded {}", preset.name));
            }
            Err(e) => self.status = format!("{}: {e}", path.display()),
        }
    }
}
