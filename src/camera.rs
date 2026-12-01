//! Orbit camera (Y-up) and projection helpers.

use eframe::egui::{pos2, Pos2, Rect};
use glam::{Mat4, Vec3};

pub const FOV: f32 = 0.785_398_2; // 45 degrees

pub struct Camera {
    pub target: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub dist: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Self { target: Vec3::new(0.0, 0.5, 0.0), yaw: 40f32.to_radians(), pitch: 28f32.to_radians(), dist: 8.0 }
    }
}

impl Camera {
    pub fn eye(&self) -> Vec3 {
        self.target
            + self.dist * Vec3::new(self.pitch.cos() * self.yaw.sin(), self.pitch.sin(), self.pitch.cos() * self.yaw.cos())
    }

    pub fn view(&self, rect: Rect) -> View {
        let aspect = (rect.width() / rect.height().max(1.0)).max(0.01);
        let eye = self.eye();
        let v = Mat4::look_at_rh(eye, self.target, Vec3::Y);
        let p = Mat4::perspective_rh_gl(FOV, aspect, (self.dist * 0.01).max(0.005), self.dist * 50.0 + 100.0);
        let fwd = (self.target - eye).normalize();
        let right = fwd.cross(Vec3::Y).normalize_or(Vec3::X);
        let up = right.cross(fwd);
        View { vp: p * v, rect, eye, right, up }
    }

    pub fn orbit(&mut self, dx: f32, dy: f32) {
        self.yaw -= dx * 0.008;
        self.pitch = (self.pitch + dy * 0.008).clamp(-1.55, 1.55);
    }

    pub fn pan(&mut self, dx: f32, dy: f32, height_px: f32) {
        let scale = 2.0 * self.dist * (FOV * 0.5).tan() / height_px.max(1.0);
        let fwd = (self.target - self.eye()).normalize();
        let right = fwd.cross(Vec3::Y).normalize_or(Vec3::X);
        let up = right.cross(fwd);
        self.target += (-right * dx + up * dy) * scale;
    }

    pub fn zoom(&mut self, amount: f32) {
        self.dist = (self.dist * (-amount * 0.0015).exp()).clamp(0.05, 5000.0);
    }

    pub fn fit(&mut self, mn: Vec3, mx: Vec3) {
        self.target = (mn + mx) * 0.5;
        let r = ((mx - mn).length() * 0.5).max(0.1);
        self.dist = r / (FOV * 0.5).sin() * 1.1;
    }
}

#[derive(Clone, Copy)]
#[allow(dead_code)] // `rect`/`project` are for overlays and tests
pub struct View {
    pub vp: Mat4,
    pub rect: Rect,
    pub eye: Vec3,
    pub right: Vec3,
    pub up: Vec3,
}

impl View {
    #[allow(dead_code)] // used by tests and the scripting / copilot layer
    pub fn project(&self, p: Vec3) -> Option<Pos2> {
        let c = self.vp * p.extend(1.0);
        if c.w <= 1e-6 {
            return None;
        }
        let n = c.truncate() / c.w;
        Some(pos2(
            self.rect.left() + (n.x * 0.5 + 0.5) * self.rect.width(),
            self.rect.top() + (0.5 - n.y * 0.5) * self.rect.height(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::vec2;

    #[test]
    fn target_projects_to_the_viewport_centre() {
        let cam = Camera::default();
        let rect = Rect::from_min_size(pos2(10.0, 20.0), vec2(800.0, 600.0));
        let p = cam.view(rect).project(cam.target).unwrap();
        assert!((p - rect.center()).length() < 0.01);
    }

    #[test]
    fn fit_keeps_the_box_in_view() {
        let mut cam = Camera::default();
        cam.fit(Vec3::splat(-2.0), Vec3::splat(2.0));
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0));
        let v = cam.view(rect);
        for x in [-2.0, 2.0] {
            for y in [-2.0, 2.0] {
                for z in [-2.0, 2.0] {
                    assert!(rect.contains(v.project(Vec3::new(x, y, z)).unwrap()));
                }
            }
        }
    }
}
