//! The 3D viewport: shows the display node's geometry.

use super::App;
use crate::camera::Camera;
use crate::graph::CookResult;
use crate::render::{FrameData, RenderMesh};
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Id, Key, PointerButton, Sense, Stroke};
use glam::Vec3;
use std::sync::Arc;

impl App {
    fn display_mesh(&mut self, display: &Option<CookResult>) -> Option<Arc<RenderMesh>> {
        let Some(Ok(geo)) = display else {
            self.render_cache = None;
            return None;
        };
        match &self.render_cache {
            Some((g, m)) if Arc::ptr_eq(g, geo) => Some(m.clone()),
            _ => {
                let m = Arc::new(RenderMesh::from_geo(geo));
                self.render_cache = Some((geo.clone(), m.clone()));
                Some(m)
            }
        }
    }

    fn frame_geometry(&mut self, display: &Option<CookResult>) {
        if let Some(Ok(g)) = display {
            if let Some((mn, mx)) = g.bounds() {
                self.cam.fit(mn, mx);
            }
        }
    }

    pub(super) fn viewport_ui(&mut self, ui: &mut egui::Ui, display: &Option<CookResult>) {
        // toolbar
        egui::Frame::NONE.inner_margin(egui::Margin::symmetric(8, 4)).fill(Color32::from_rgb(48, 50, 55)).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.toggle_value(&mut self.show_wire, "Wireframe").on_hover_text("W");
                ui.toggle_value(&mut self.show_points, "Points").on_hover_text("P");
                ui.toggle_value(&mut self.show_grid, "Grid").on_hover_text("G");
                ui.separator();
                if ui.button("Frame").on_hover_text("F").clicked() {
                    self.frame_pending = true;
                }
                if ui.button("Home").on_hover_text("H").clicked() {
                    self.cam = Camera::default();
                }
            });
        });

        let rect = ui.available_rect_before_wrap();
        self.viewport_rect = rect;
        let resp = ui.interact(rect, Id::new("viewport"), Sense::click_and_drag());

        if self.frame_pending && display.is_some() {
            self.frame_pending = false;
            self.frame_geometry(display);
        }

        // camera controls
        let shift = ui.input(|i| i.modifiers.shift);
        let d = resp.drag_delta();
        if resp.dragged_by(PointerButton::Primary) {
            if shift {
                self.cam.pan(d.x, d.y, rect.height());
            } else {
                self.cam.orbit(d.x, d.y);
            }
        }
        if resp.dragged_by(PointerButton::Middle) {
            self.cam.pan(d.x, d.y, rect.height());
        }
        if resp.dragged_by(PointerButton::Secondary) {
            self.cam.zoom(-d.y * 4.0);
        }
        if resp.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll != 0.0 {
                self.cam.zoom(scroll);
            }
            if !ui.ctx().wants_keyboard_input() {
                let (f, h, w, p, g) = ui.input(|i| {
                    (i.key_pressed(Key::F), i.key_pressed(Key::H), i.key_pressed(Key::W), i.key_pressed(Key::P), i.key_pressed(Key::G))
                });
                if f {
                    self.frame_geometry(display);
                }
                if h {
                    self.cam = Camera::default();
                }
                if w {
                    self.show_wire = !self.show_wire;
                }
                if p {
                    self.show_points = !self.show_points;
                }
                if g {
                    self.show_grid = !self.show_grid;
                }
            }
        }

        let mesh = self.display_mesh(display);
        let view = self.cam.view(rect);
        let frame = FrameData {
            vp: view.vp,
            eye: view.eye,
            mesh,
            show_wire: self.show_wire,
            show_points: self.show_points,
            show_grid: self.show_grid,
            grid_half: (self.cam.dist * 3.0).clamp(10.0, 2000.0),
        };
        let renderer = self.renderer.clone();
        let cb = eframe::egui_glow::CallbackFn::new(move |_info, painter| {
            if let Ok(mut r) = renderer.lock() {
                r.paint(painter.gl(), &frame);
            }
        });
        // clip to the viewport so the GL clear can't paint over the toolbar
        ui.painter_at(rect).add(egui::PaintCallback { rect, callback: Arc::new(cb) });

        // overlays (hidden while the flipbook records)
        if self.flip.is_some() {
            return;
        }
        let painter = ui.painter_at(rect);
        let name = self.graph.display.and_then(|d| self.graph.node(d)).map(|n| n.name.clone());
        let hud = match (&name, display) {
            (Some(n), Some(Ok(g))) => format!("{n}   {} points   {} polygons", g.points.len(), g.polygon_count()),
            (Some(n), _) => n.clone(),
            (None, _) => "No display node. Click a node's right strip to display it.".into(),
        };
        painter.text(rect.left_top() + vec2(10.0, 8.0), Align2::LEFT_TOP, hud, FontId::proportional(13.0), Color32::from_gray(215));
        if let Some(Err(e)) = display {
            painter.text(rect.center(), Align2::CENTER_CENTER, format!("Error: {e}"), FontId::proportional(15.0), Color32::from_rgb(240, 110, 100));
        }

        self.sheet_highlight(&painter, &view);

        // axis gizmo
        let c = pos2(rect.left() + 46.0, rect.bottom() - 46.0);
        for (axis, col, label) in [
            (Vec3::X, Color32::from_rgb(230, 80, 80), "X"),
            (Vec3::Y, Color32::from_rgb(110, 210, 110), "Y"),
            (Vec3::Z, Color32::from_rgb(90, 140, 250), "Z"),
        ] {
            let d = vec2(axis.dot(view.right), -axis.dot(view.up)) * 30.0;
            painter.line_segment([c, c + d], Stroke::new(2.0_f32, col));
            painter.text(c + d * 1.25, Align2::CENTER_CENTER, label, FontId::proportional(12.0), col);
        }
    }
}
