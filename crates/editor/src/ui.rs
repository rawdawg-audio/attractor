//! The editor's content.
//!
//! First functional version: every parameter of the schema as a labelled
//! control that edits through host gestures. The instrument layout of TDD §8
//! (phase portrait, scope, meters, presets) replaces this panel in slice 7.

use crate::port::HostPort;
use at_core::params::{ParamId, DESCRIPTORS};

/// The editor's state between frames.
#[derive(Debug, Default)]
pub struct EditorUi {
    dragging: Option<ParamId>,
}

impl EditorUi {
    pub fn new() -> Self {
        EditorUi::default()
    }

    /// The parameter currently being dragged, if any.
    pub fn dragging(&self) -> Option<ParamId> {
        self.dragging
    }

    /// The editor is going away, possibly in the middle of a drag: ends the
    /// open gesture so the host is not left waiting for it.
    pub fn closing(&mut self, port: &dyn HostPort) {
        if let Some(id) = self.dragging.take() {
            port.end(id);
        }
    }

    /// Draws one frame.
    pub fn draw(&mut self, ui: &mut egui::Ui, port: &dyn HostPort) {
        ui.heading(at_core::PRODUCT_NAME);
        for d in DESCRIPTORS.iter() {
            let mut n = d.to_normalized(port.param(d.id));
            ui.horizontal(|ui| {
                ui.label(d.label);
                let response = ui.add(egui::Slider::new(&mut n, 0.0..=1.0).show_value(false)).on_hover_text(d.tooltip);
                ui.label(d.format_plain(port.param(d.id)));
                if response.drag_started() && self.dragging.is_none() && port.begin(d.id) {
                    self.dragging = Some(d.id);
                }
                if response.changed() && self.dragging == Some(d.id) {
                    port.set(d.id, d.to_plain(n));
                }
                if response.drag_stopped() && self.dragging == Some(d.id) {
                    port.end(d.id);
                    self.dragging = None;
                }
            });
        }
    }
}
