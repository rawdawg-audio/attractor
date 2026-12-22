//! The pictures: the phase portrait, the envelope shape, the scope and the
//! level bars.
//!
//! Geometry is computed by plain functions ([`project`],
//! [`envelope_points`], [`scope_points`]) that the tests check; the painters
//! only draw what those return. The portrait's axes are fixed per model and
//! in the units of the raw state: a point is drawn where it is, or not at
//! all if it lies outside the frame. Nothing is rescaled to fit.

use crate::theme;
use at_core::dynamics::Model;
use egui::{Align2, Color32, FontId, Pos2, Rect, Stroke};

/// Which two coordinates the portrait shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Plane {
    XY,
    XZ,
    YZ,
}

impl Plane {
    pub const ALL: [Plane; 3] = [Plane::XY, Plane::XZ, Plane::YZ];

    /// Indices of the horizontal and the vertical coordinate.
    pub const fn axes(self) -> (usize, usize) {
        match self {
            Plane::XY => (0, 1),
            Plane::XZ => (0, 2),
            Plane::YZ => (1, 2),
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Plane::XY => "XY",
            Plane::XZ => "XZ",
            Plane::YZ => "YZ",
        }
    }
}

/// Name of coordinate `axis` (0, 1, 2).
pub const fn axis_name(axis: usize) -> &'static str {
    match axis {
        0 => "x",
        1 => "y",
        _ => "z",
    }
}

/// The fixed range of coordinate `axis` of `model` on the portrait, in the
/// units of the raw state. Each covers the whole admitted Dynamics range
/// with room to spare (checked by `at08_editor` against the production
/// integrator; measured extents: Lorenz x ±24.6, y ±37.2, z 0.8…68.9;
/// Rössler x −9.6…12.0, y −11.3…8.2, z 0…48.3; Thomas ±4.23, bounded by 1/b ≤ 5.6).
pub const fn axis_range(model: Model, axis: usize) -> (f32, f32) {
    match (model, axis) {
        (Model::Lorenz, 0) => (-30.0, 30.0),
        (Model::Lorenz, 1) => (-45.0, 45.0),
        (Model::Lorenz, _) => (0.0, 75.0),
        (Model::Rossler, 0) => (-15.0, 15.0),
        (Model::Rossler, 1) => (-15.0, 15.0),
        (Model::Rossler, _) => (0.0, 55.0),
        (Model::Thomas, _) => (-6.0, 6.0),
    }
}

/// Where the raw state `p` is drawn in `rect` for `plane`: the first
/// coordinate grows to the right, the second upwards. `None` if the state is
/// not finite or outside the fixed frame (it is then not drawn; it is never
/// moved to the edge).
pub fn project(p: &[f32; 3], plane: Plane, model: Model, rect: Rect) -> Option<Pos2> {
    let (h, v) = plane.axes();
    let ((h0, h1), (v0, v1)) = (axis_range(model, h), axis_range(model, v));
    let (a, b) = (p[h], p[v]);
    if !(a >= h0 && a <= h1 && b >= v0 && b <= v1) {
        return None;
    }
    Some(Pos2::new(rect.left() + rect.width() * (a - h0) / (h1 - h0), rect.bottom() - rect.height() * (b - v0) / (v1 - v0)))
}

/// Draws the frame, the axis labels and the points of a trajectory.
/// `joined`: consecutive points are close neighbours of one unbroken series
/// and are connected; otherwise each point is drawn alone. `live` only picks
/// the brightness (a preview is drawn dimmer).
pub fn paint_portrait(painter: &egui::Painter, rect: Rect, model: Model, plane: Plane, points: &[[f32; 3]], joined: bool, live: bool) {
    painter.rect_filled(rect, 4.0, theme::PANEL);
    let inner = rect.shrink2(egui::vec2(30.0, 16.0));
    let (h, v) = plane.axes();
    let ((h0, h1), (v0, v1)) = (axis_range(model, h), axis_range(model, v));
    let grid = Stroke::new(1.0, theme::RAISED);
    painter.rect_stroke(inner, 0.0, grid, egui::StrokeKind::Inside);
    // The zero lines, where the range contains zero.
    if h0 < 0.0 && h1 > 0.0 {
        let x = inner.left() + inner.width() * (-h0) / (h1 - h0);
        painter.line_segment([Pos2::new(x, inner.top()), Pos2::new(x, inner.bottom())], grid);
    }
    if v0 < 0.0 && v1 > 0.0 {
        let y = inner.bottom() - inner.height() * (-v0) / (v1 - v0);
        painter.line_segment([Pos2::new(inner.left(), y), Pos2::new(inner.right(), y)], grid);
    }
    let font = FontId::monospace(10.0);
    let text = |pos: Pos2, anchor: Align2, s: String| {
        painter.text(pos, anchor, s, font.clone(), theme::DIM);
    };
    text(Pos2::new(inner.left(), inner.bottom() + 2.0), Align2::LEFT_TOP, format!("{h0:.0}"));
    text(Pos2::new(inner.right(), inner.bottom() + 2.0), Align2::RIGHT_TOP, format!("{h1:.0}"));
    text(Pos2::new(inner.center().x, inner.bottom() + 2.0), Align2::CENTER_TOP, axis_name(h).to_owned());
    text(Pos2::new(inner.left() - 3.0, inner.bottom()), Align2::RIGHT_BOTTOM, format!("{v0:.0}"));
    text(Pos2::new(inner.left() - 3.0, inner.top()), Align2::RIGHT_TOP, format!("{v1:.0}"));
    text(Pos2::new(inner.left() - 3.0, inner.center().y), Align2::RIGHT_CENTER, axis_name(v).to_owned());

    let colour = theme::accent(model);
    let colour = if live { colour } else { colour.gamma_multiply(0.55) };
    let clipped = painter.with_clip_rect(inner);
    if joined {
        // A run of drawable points is one polyline; a point outside the frame ends the run.
        let mut run: Vec<Pos2> = Vec::new();
        let flush = |run: &mut Vec<Pos2>| {
            if run.len() > 1 {
                clipped.add(egui::Shape::line(std::mem::take(run), Stroke::new(1.0, colour)));
            } else {
                run.clear();
            }
        };
        for p in points {
            match project(p, plane, model, inner) {
                Some(pos) => run.push(pos),
                None => flush(&mut run),
            }
        }
        flush(&mut run);
    } else {
        for p in points {
            if let Some(pos) = project(p, plane, model, inner) {
                clipped.circle_filled(pos, 1.2, colour);
            }
        }
    }
    // The newest point of a live series.
    if live {
        if let Some(pos) = points.last().and_then(|p| project(p, plane, model, inner)) {
            clipped.circle_filled(pos, 3.0, Color32::WHITE);
        }
    }
}

/// Share of the envelope picture's width given to the held sustain level.
pub const ENVELOPE_HOLD: f32 = 0.2;

/// The envelope as five points in `rect`: start (0), end of attack (1), end
/// of decay (sustain level), end of the hold, end of release (0). Attack,
/// decay and release share the width that the fixed hold leaves, in
/// proportion to their times.
pub fn envelope_points(attack_ms: f64, decay_ms: f64, sustain: f64, release_ms: f64, rect: Rect) -> [Pos2; 5] {
    let total = (attack_ms + decay_ms + release_ms).max(1.0e-9);
    let span = rect.width() * (1.0 - ENVELOPE_HOLD);
    let x = |ms: f64| span * (ms / total) as f32;
    let y = |level: f64| rect.bottom() - rect.height() * level.clamp(0.0, 1.0) as f32;
    let a = rect.left() + x(attack_ms);
    let d = a + x(decay_ms);
    let hold = d + rect.width() * ENVELOPE_HOLD;
    [
        Pos2::new(rect.left(), y(0.0)),
        Pos2::new(a, y(1.0)),
        Pos2::new(d, y(sustain)),
        Pos2::new(hold, y(sustain)),
        Pos2::new(rect.right(), y(0.0)),
    ]
}

/// Draws the envelope shape.
pub fn paint_envelope(painter: &egui::Painter, rect: Rect, points: &[Pos2; 5]) {
    painter.rect_filled(rect, 4.0, theme::PANEL);
    painter.add(egui::Shape::line(points.to_vec(), Stroke::new(1.5, theme::COLD)));
}

/// The vertical range the scope is drawn at for these frames: the smallest
/// of 1, 1/2, 1/4 … 1/64 of full scale that holds their peak. A display
/// zoom only, always written next to the picture.
pub fn scope_range(frames: &[[f32; 2]]) -> f32 {
    let peak = frames.iter().fold(0.0f32, |p, f| p.max(f[0].abs()).max(f[1].abs()));
    let mut range = 1.0f32;
    while range > 1.0 / 64.0 && peak <= range * 0.5 {
        range *= 0.5;
    }
    range
}

/// One channel of the scope as a polyline in `rect`: `±range` of full scale
/// is the full height, the oldest frame is on the left.
pub fn scope_points(frames: &[[f32; 2]], channel: usize, range: f32, rect: Rect) -> Vec<Pos2> {
    let n = frames.len().max(2);
    frames
        .iter()
        .enumerate()
        .map(|(i, f)| {
            Pos2::new(
                rect.left() + rect.width() * i as f32 / (n - 1) as f32,
                rect.center().y - (f[channel] / range).clamp(-1.0, 1.0) * rect.height() * 0.5,
            )
        })
        .collect()
}

/// Draws the scope at `±range` of full scale: left channel cold, right
/// channel warm, with the zero line.
pub fn paint_scope(painter: &egui::Painter, rect: Rect, frames: &[[f32; 2]], range: f32) {
    painter.rect_filled(rect, 4.0, theme::PANEL);
    let inner = rect.shrink(4.0);
    painter.line_segment(
        [Pos2::new(inner.left(), inner.center().y), Pos2::new(inner.right(), inner.center().y)],
        Stroke::new(1.0, theme::RAISED),
    );
    if frames.len() > 1 {
        painter.add(egui::Shape::line(scope_points(frames, 1, range, inner), Stroke::new(1.0, theme::WARN.gamma_multiply(0.8))));
        painter.add(egui::Shape::line(scope_points(frames, 0, range, inner), Stroke::new(1.0, theme::COLD)));
    }
}

/// Decibels for a linear level, floored at -90.
pub fn db(x: f32) -> f32 {
    (20.0 * x.max(1.0e-9).log10()).max(-90.0)
}

/// Fill of a level bar for `level`: 0 at -60 dBFS, 1 at full scale.
pub fn bar_fraction(level: f32) -> f32 {
    ((db(level) + 60.0) / 60.0).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projection_is_fixed_linear_and_never_moves_a_point() {
        let rect = Rect::from_min_size(Pos2::new(10.0, 20.0), egui::vec2(400.0, 200.0));
        // Lorenz XZ: x −30…30 to the right, z 0…75 upwards.
        assert_eq!(project(&[-30.0, 0.0, 0.0], Plane::XZ, Model::Lorenz, rect), Some(Pos2::new(10.0, 220.0)));
        assert_eq!(project(&[30.0, 0.0, 75.0], Plane::XZ, Model::Lorenz, rect), Some(Pos2::new(410.0, 20.0)));
        assert_eq!(project(&[0.0, 0.0, 37.5], Plane::XZ, Model::Lorenz, rect), Some(Pos2::new(210.0, 120.0)));
        // The plane picks the coordinates.
        assert_eq!(project(&[0.0, 45.0, 99.0], Plane::XY, Model::Lorenz, rect), Some(Pos2::new(210.0, 20.0)));
        assert_eq!(project(&[99.0, 0.0, 3.0], Plane::YZ, Model::Thomas, rect), Some(Pos2::new(210.0, 70.0)));
        // Outside the frame or not a number: not drawn, not clamped.
        assert_eq!(project(&[31.0, 0.0, 10.0], Plane::XZ, Model::Lorenz, rect), None);
        assert_eq!(project(&[0.0, 0.0, -0.1], Plane::XZ, Model::Lorenz, rect), None);
        assert_eq!(project(&[f32::NAN, 0.0, 1.0], Plane::XZ, Model::Lorenz, rect), None);
        for m in Model::ALL {
            for axis in 0..3 {
                let (lo, hi) = axis_range(m, axis);
                assert!(hi > lo);
            }
        }
        assert_eq!((Plane::XY.axes(), Plane::XZ.axes(), Plane::YZ.axes()), ((0, 1), (0, 2), (1, 2)));
    }

    #[test]
    fn envelope_and_scope_geometry() {
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(100.0, 50.0));
        let p = envelope_points(100.0, 100.0, 0.5, 200.0, rect);
        assert_eq!(p[0], Pos2::new(0.0, 50.0));
        assert_eq!(p[1], Pos2::new(20.0, 0.0));
        assert_eq!(p[2], Pos2::new(40.0, 25.0));
        assert_eq!(p[3], Pos2::new(60.0, 25.0));
        assert_eq!(p[4], Pos2::new(100.0, 50.0));
        let frames = [[0.0, 1.0], [1.0, -1.0], [-1.0, 0.0]];
        let s = scope_points(&frames, 0, 1.0, rect);
        assert_eq!(s, vec![Pos2::new(0.0, 25.0), Pos2::new(50.0, 0.0), Pos2::new(100.0, 50.0)]);
        assert_eq!(scope_points(&frames, 1, 1.0, rect)[1], Pos2::new(50.0, 50.0));
        // The range is a power of two that holds the peak, and the picture is drawn at it.
        assert_eq!(scope_range(&frames), 1.0);
        assert_eq!(scope_range(&[[0.5, -0.2]]), 0.5);
        assert_eq!(scope_range(&[[0.51, 0.0]]), 1.0);
        assert_eq!(scope_range(&[[0.06, -0.1]]), 0.125);
        assert_eq!(scope_range(&[[0.0, 0.0]]), 1.0 / 64.0);
        assert_eq!(scope_range(&[]), 1.0 / 64.0);
        assert_eq!(scope_points(&[[0.125, 0.0], [-0.0625, 0.0]], 0, 0.125, rect), vec![Pos2::new(0.0, 0.0), Pos2::new(100.0, 37.5)]);
        assert_eq!(bar_fraction(1.0), 1.0);
        assert_eq!(bar_fraction(0.0), 0.0);
        assert!((bar_fraction(0.031_622_776) - 0.5).abs() < 1e-4, "-30 dBFS is half the bar");
    }
}
