//! The data behind the phase portrait and the scope.
//!
//! * [`Feed`] takes what the audio thread published into the
//!   [`Telemetry`] rings: the traced voice's raw states and the actual
//!   output frames. It keeps the newest [`MAX_POINTS`] records of one voice
//!   and the newest [`SCOPE_FRAMES`] frames, and throws a series away rather
//!   than bridge a gap.
//! * [`Preview`] is what the portrait shows when nothing sounds: a
//!   trajectory computed here, off the audio thread, by the production
//!   integrator. It is never mixed with live data and always labelled.

use at_core::dynamics::{Model, MODELS};
use at_core::engine::TrajectoryPoint;
use at_core::integrator::integrate;
use at_core::rt::{Telemetry, SCOPE_RING, TRAJECTORY_RING};
use at_core::seed::WarmTables;
use std::collections::VecDeque;
use std::sync::OnceLock;

/// Trajectory records kept for the portrait.
pub const MAX_POINTS: usize = 2048;
/// Output frames kept for the scope.
pub const SCOPE_FRAMES: usize = 1024;
/// More records than this in one frame mean the editor was not drawing for
/// a long time and the ring may have been full: the series starts again.
const TRAJECTORY_BURST: usize = TRAJECTORY_RING / 2;
const SCOPE_BURST: usize = SCOPE_RING * 3 / 4;

/// The live records of one voice, oldest first. Consecutive entries are
/// consecutive records of the same note with nothing lost between them, so
/// they may be joined by a line.
#[derive(Clone, Debug, Default)]
pub struct LiveSeries {
    points: VecDeque<TrajectoryPoint>,
}

impl LiveSeries {
    /// Adds a record. A record of another note or another model starts a new series.
    pub fn push(&mut self, p: TrajectoryPoint) {
        if self.points.back().is_some_and(|last| last.serial != p.serial || last.model != p.model) {
            self.points.clear();
        }
        if self.points.len() >= MAX_POINTS {
            self.points.pop_front();
        }
        self.points.push_back(p);
    }

    pub fn clear(&mut self) {
        self.points.clear();
    }

    pub fn len(&self) -> usize {
        self.points.len()
    }

    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &TrajectoryPoint> {
        self.points.iter()
    }

    /// The newest record.
    pub fn last(&self) -> Option<&TrajectoryPoint> {
        self.points.back()
    }
}

/// What the editor has taken from the telemetry rings.
#[derive(Debug, Default)]
pub struct Feed {
    series: LiveSeries,
    scope: VecDeque<[f32; 2]>,
    /// Drop counters at the last poll.
    seen_dropped: Option<(u32, u32)>,
    batch: Vec<TrajectoryPoint>,
    frames: Vec<[f32; 2]>,
    /// Times a series was thrown away because records were lost.
    gaps: u32,
}

impl Feed {
    /// Takes everything published since the last call. The first call turns
    /// publishing on and discards what an earlier editor left in the rings.
    pub fn poll(&mut self, telemetry: &Telemetry) {
        let Some(seen) = self.seen_dropped else {
            telemetry.set_enabled(true);
            telemetry.drain_trajectory(|_| {});
            telemetry.drain_scope(|_, _| {});
            self.seen_dropped = Some(telemetry.dropped());
            return;
        };
        // A ring only refuses records while it is full, that is before this
        // drain starts, so a changed counter means: what is in the ring now
        // does not continue what was drawn before.
        let dropped = telemetry.dropped();
        self.seen_dropped = Some(dropped);
        self.batch.clear();
        let batch = &mut self.batch;
        telemetry.drain_trajectory(|p| {
            if batch.len() < TRAJECTORY_RING {
                batch.push(p);
            }
        });
        if dropped.0 != seen.0 || self.batch.len() >= TRAJECTORY_BURST {
            self.series.clear();
            self.gaps = self.gaps.saturating_add(1);
        } else {
            for p in self.batch.drain(..) {
                self.series.push(p);
            }
        }
        self.frames.clear();
        let frames = &mut self.frames;
        telemetry.drain_scope(|l, r| {
            if frames.len() < SCOPE_RING {
                frames.push([l, r]);
            }
        });
        if dropped.1 != seen.1 || self.frames.len() >= SCOPE_BURST {
            self.scope.clear();
        } else {
            for f in self.frames.drain(..) {
                if self.scope.len() >= SCOPE_FRAMES {
                    self.scope.pop_front();
                }
                self.scope.push_back(f);
            }
        }
    }

    /// The editor is closing: publishing stops.
    pub fn close(&mut self, telemetry: &Telemetry) {
        telemetry.set_enabled(false);
        self.seen_dropped = None;
        self.series.clear();
        self.scope.clear();
    }

    pub fn series(&self) -> &LiveSeries {
        &self.series
    }

    /// The newest output frames, oldest first.
    pub fn scope(&self) -> &VecDeque<[f32; 2]> {
        &self.scope
    }

    /// Times the live series was restarted because records were lost.
    pub fn gaps(&self) -> u32 {
        self.gaps
    }
}

/// How the preview of a model is computed: `(model-time window, RK4 step,
/// steps between kept points)`. At most 2000 points each.
pub const fn preview_plan(model: Model) -> (f64, f64, usize) {
    match model {
        Model::Lorenz => (60.0, 0.005, 6),
        Model::Rossler => (120.0, 0.0125, 5),
        Model::Thomas => (400.0, 0.02, 10),
    }
}

/// A trajectory computed in the editor for the current patch. Not audio.
#[derive(Clone, Debug, PartialEq)]
pub struct Preview {
    pub model: Model,
    /// The Dynamics value it was computed for.
    pub dynamics: f64,
    /// The coefficient that value maps to.
    pub coefficient: f64,
    /// Model time covered.
    pub window: f64,
    /// Raw states `(x, y, z)`, in time order, evenly spaced in model time.
    pub points: Vec<[f32; 3]>,
    /// `false` if the run left the admitted domain before the window ended.
    pub complete: bool,
}

fn warm() -> Option<&'static WarmTables> {
    static TABLES: OnceLock<Option<WarmTables>> = OnceLock::new();
    TABLES.get_or_init(|| WarmTables::generate().ok()).as_ref()
}

impl Preview {
    /// Integrates the model from warm state 0 (where the engine could start
    /// a note) with the coefficient of `dynamics`, using the production RK4
    /// at half the engine's largest step. Bounded: at most 20,000 steps.
    pub fn compute(model: Model, dynamics: f64) -> Preview {
        let (window, h, stride) = preview_plan(model);
        debug_assert!(h <= model.h_max() / 2.0 + 1e-12 && MODELS == 3);
        let coefficient = model.coefficient(dynamics);
        let mut points = Vec::with_capacity((window / h) as usize / stride + 2);
        let mut complete = false;
        if let Some(tables) = warm() {
            let start = tables.state(model, 0);
            points.push([start[0] as f32, start[1] as f32, start[2] as f32]);
            let mut n = 0usize;
            complete = integrate(model, &start, coefficient, window, h, |_, s| {
                n += 1;
                if n % stride == 0 {
                    points.push([s[0] as f32, s[1] as f32, s[2] as f32]);
                }
            })
            .is_ok();
        }
        Preview { model, dynamics, coefficient, window, points, complete }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(serial: u32, model: u8, x: f32) -> TrajectoryPoint {
        TrajectoryPoint { x, y: 0.0, z: 0.0, serial, model, capped: false }
    }

    #[test]
    fn a_series_is_one_voice_and_bounded() {
        let mut s = LiveSeries::default();
        for k in 0..MAX_POINTS + 500 {
            s.push(point(7, 0, k as f32));
        }
        assert_eq!(s.len(), MAX_POINTS);
        assert_eq!(s.iter().next().unwrap().x, 500.0, "the oldest records make room");
        assert_eq!(s.last().unwrap().x, (MAX_POINTS + 499) as f32);
        s.push(point(8, 0, -1.0));
        assert_eq!(s.len(), 1, "another note starts a new series");
        s.push(point(8, 2, -2.0));
        assert_eq!((s.len(), s.last().unwrap().x), (1, -2.0), "so does another model");
    }

    #[test]
    fn previews_are_bounded_deterministic_and_inside_the_plan() {
        for m in Model::ALL {
            let (window, h, stride) = preview_plan(m);
            assert!(h <= m.h_max() / 2.0);
            let p = Preview::compute(m, m.canonical_u());
            assert!(p.complete && p.window == window);
            assert_eq!(p.points.len(), (window / h).round() as usize / stride + 1);
            assert!(p.points.len() <= 2001);
            assert_eq!(p, Preview::compute(m, m.canonical_u()));
            assert_ne!(p.points, Preview::compute(m, 0.1).points, "the coefficient matters");
            assert_eq!(p.coefficient, m.coefficient(m.canonical_u()));
        }
    }
}
