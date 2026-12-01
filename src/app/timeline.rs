//! Timeline bar (frame slider with the selected node's keys, playback controls, frame range)
//! and the flipbook, which saves the viewport for every frame as PNGs (plus an MP4 if ffmpeg
//! is installed).

use super::App;
use crate::graph::FPS;
use eframe::egui::{self, pos2, vec2, Align2, Color32, ColorImage, DragValue, FontId, Rect, RichText, Sense, Stroke};
use std::path::PathBuf;
use std::time::Instant;

pub struct Flipbook {
    pub dir: PathBuf,
    pub next: f32,
    pub end: f32,
    /// 0 = set the frame, 1 = ask for a screenshot, 2 = waiting for it
    stage: u8,
    pub saved: usize,
}

#[derive(Default)]
pub struct Playback {
    pub playing: bool,
    last: Option<Instant>,
    acc: f32,
}

/// Cuts `rect` (in physical pixels) out of a window screenshot.
pub fn crop(img: &ColorImage, x0: usize, y0: usize, w: usize, h: usize) -> image::RgbaImage {
    let [iw, ih] = img.size;
    let (x0, y0) = (x0.min(iw), y0.min(ih));
    let (w, h) = (w.min(iw - x0), h.min(ih - y0));
    let mut out = image::RgbaImage::new(w as u32, h as u32);
    for y in 0..h {
        for x in 0..w {
            let c = img.pixels[(y0 + y) * iw + x0 + x];
            out.put_pixel(x as u32, y as u32, image::Rgba([c.r(), c.g(), c.b(), 255]));
        }
    }
    out
}

/// The (whole) frame under x on a scrub bar from `left` to `left + width` showing `s..e`.
pub fn scrub_frame(x: f32, left: f32, width: f32, s: f32, e: f32) -> f32 {
    let span = (e - s).max(1.0);
    (s + ((x - left) / width.max(1.0)).clamp(0.0, 1.0) * span).round()
}

/// A "nice" frame step (1, 2, 5, 10, 20, 50...) that keeps tick labels ~30 px apart.
pub fn tick_step(span: f32, width_px: f32) -> f32 {
    let min_step = span * 30.0 / width_px.max(1.0);
    let mut base = 1.0;
    loop {
        for m in [1.0, 2.0, 5.0] {
            if base * m >= min_step {
                return base * m;
            }
        }
        base *= 10.0;
    }
}

/// ffmpeg arguments that turn `frame_0001.png...` into an MP4 (even dimensions for H.264).
pub fn ffmpeg_args(dir: &std::path::Path) -> Vec<String> {
    vec![
        "-y".into(),
        "-loglevel".into(),
        "error".into(),
        "-framerate".into(),
        format!("{FPS}"),
        "-i".into(),
        dir.join("frame_%04d.png").display().to_string(),
        "-vf".into(),
        "pad=ceil(iw/2)*2:ceil(ih/2)*2".into(),
        "-pix_fmt".into(),
        "yuv420p".into(),
        dir.join("flipbook.mp4").display().to_string(),
    ]
}

impl App {
    /// Jumps to a (whole) frame; frames outside the range are allowed.
    pub(super) fn set_frame(&mut self, f: f32) {
        self.cooker.frame = f.round();
    }

    /// Advances the frame in real time while playing (looping over the range).
    pub(super) fn tick_playback(&mut self, ctx: &egui::Context) {
        if !self.play.playing || self.flip.is_some() {
            self.play.last = None;
            return;
        }
        let now = Instant::now();
        if let Some(last) = self.play.last {
            self.play.acc += (now - last).as_secs_f32() * FPS;
        }
        self.play.last = Some(now);
        let (s, e) = self.graph.frame_range();
        while self.play.acc >= 1.0 {
            self.play.acc -= 1.0;
            let mut f = self.cooker.frame + 1.0;
            if f > e || f < s {
                f = s;
            }
            self.cooker.frame = f;
        }
        ctx.request_repaint();
    }

    pub(super) fn timeline_ui(&mut self, ui: &mut egui::Ui) {
        let (mut s, mut e) = self.graph.frame_range();
        let frame = self.cooker.frame;
        ui.horizontal(|ui| {
            if ui.small_button("|<").on_hover_text("First frame").clicked() {
                self.cooker.frame = s;
            }
            if ui.small_button("<").on_hover_text("Previous frame (Left arrow)").clicked() {
                self.cooker.frame = (frame - 1.0).max(s);
            }
            let label = if self.play.playing { "Stop" } else { "Play" };
            if ui.button(label).on_hover_text("Space").clicked() {
                self.play.playing = !self.play.playing;
            }
            if ui.small_button(">").on_hover_text("Next frame (Right arrow)").clicked() {
                self.cooker.frame = (frame + 1.0).min(e);
            }
            if ui.small_button(">|").on_hover_text("Last frame").clicked() {
                self.cooker.frame = e;
            }
            let mut f = self.cooker.frame;
            if ui.add(DragValue::new(&mut f).speed(0.5).range(-100_000.0..=100_000.0).max_decimals(0).prefix("frame ")).changed() {
                self.set_frame(f);
            }

            // the scrub bar
            let width = (ui.available_width() - 250.0).max(120.0);
            let (rect, resp) = ui.allocate_exact_size(vec2(width, 22.0), Sense::click_and_drag());
            let painter = ui.painter_at(rect);
            painter.rect_filled(rect, 3, Color32::from_gray(32));
            let span = (e - s).max(1.0);
            let x_of = |fr: f32| rect.left() + (fr - s) / span * rect.width();
            let step = tick_step(span, rect.width());
            let mut t = (s / step).ceil() * step;
            while t <= e {
                let x = x_of(t);
                painter.line_segment([pos2(x, rect.bottom() - 6.0), pos2(x, rect.bottom())], Stroke::new(1.0_f32, Color32::from_gray(90)));
                painter.text(pos2(x + 2.0, rect.top() + 1.0), Align2::LEFT_TOP, format!("{t}"), FontId::proportional(9.5), Color32::from_gray(120));
                t += step;
            }
            // keys of the selected node
            if let Some(n) = self.selected.and_then(|id| self.graph.node(id)) {
                for keys in n.keys.values() {
                    for k in keys {
                        if k.frame >= s && k.frame <= e {
                            let c = pos2(x_of(k.frame), rect.center().y + 3.0);
                            painter.add(egui::Shape::convex_polygon(
                                vec![c + vec2(0.0, -5.0), c + vec2(4.0, 0.0), c + vec2(0.0, 5.0), c + vec2(-4.0, 0.0)],
                                Color32::from_rgb(235, 170, 70),
                                Stroke::NONE,
                            ));
                        }
                    }
                }
            }
            let x = x_of(self.cooker.frame);
            painter.line_segment([pos2(x, rect.top()), pos2(x, rect.bottom())], Stroke::new(2.0_f32, Color32::from_rgb(90, 160, 255)));
            if resp.clicked() || resp.dragged() {
                if let Some(p) = resp.interact_pointer_pos() {
                    self.cooker.frame = scrub_frame(p.x, rect.left(), rect.width(), s, e);
                }
            }

            ui.add(DragValue::new(&mut s).speed(0.5).max_decimals(0).prefix("start "));
            ui.add(DragValue::new(&mut e).speed(0.5).max_decimals(0).prefix("end "));
            if [s, e] != [self.graph.frame_range().0, self.graph.frame_range().1] && e > s {
                self.graph.range = [s, e];
            }
            if ui.add_enabled(self.flip.is_none(), egui::Button::new("Flipbook...")).on_hover_text("Save every frame of the range as PNG (and MP4 if ffmpeg is installed)").clicked() {
                if let Some(dir) = rfd::FileDialog::new().set_title("Folder for the flipbook frames").pick_folder() {
                    self.start_flipbook(dir);
                }
            }
        });
        if let Some(f) = &self.flip {
            ui.label(RichText::new(format!("Flipbook: frame {} of {}...", f.next, f.end)).color(Color32::from_rgb(235, 200, 110)));
        }
    }

    pub(super) fn start_flipbook(&mut self, dir: PathBuf) {
        self.play.playing = false;
        let (s, e) = self.graph.frame_range();
        // the first frames let the window settle before capturing
        self.flip = Some(Flipbook { dir, next: s, end: e, stage: 0, saved: 0 });
    }

    /// Drives the flipbook: set a frame, let it draw, screenshot it, save the viewport part.
    pub(super) fn flipbook_step(&mut self, ctx: &egui::Context) {
        let Some(f) = &mut self.flip else { return };
        match f.stage {
            0 => {
                self.cooker.frame = f.next;
                f.stage = 1;
            }
            1 => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
                f.stage = 2;
            }
            _ => {
                let shot = ctx.input(|i| {
                    i.events.iter().find_map(|e| match e {
                        egui::Event::Screenshot { image, .. } => Some(image.clone()),
                        _ => None,
                    })
                });
                let Some(img) = shot else {
                    ctx.request_repaint();
                    return;
                };
                let ppp = ctx.pixels_per_point();
                let r: Rect = self.viewport_rect;
                let out = crop(&img, (r.left() * ppp) as usize, (r.top() * ppp) as usize, (r.width() * ppp) as usize, (r.height() * ppp) as usize);
                let path = f.dir.join(format!("frame_{:04}.png", f.saved + 1));
                if let Err(e) = out.save(&path) {
                    self.status = format!("Flipbook stopped: could not save {}: {e}", path.display());
                    self.flip = None;
                    return;
                }
                f.saved += 1;
                f.next += 1.0;
                f.stage = 0;
                if f.next > f.end {
                    let done = self.flip.take().unwrap();
                    self.finish_flipbook(done);
                    return;
                }
            }
        }
        ctx.request_repaint();
    }

    fn finish_flipbook(&mut self, f: Flipbook) {
        let mut cmd = std::process::Command::new("ffmpeg");
        cmd.args(ffmpeg_args(&f.dir));
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // no console window
        }
        let mp4 = match cmd.output() {
            Ok(o) if o.status.success() => " and flipbook.mp4".to_string(),
            Ok(o) => format!(" (ffmpeg failed: {})", String::from_utf8_lossy(&o.stderr).lines().next().unwrap_or("")),
            Err(_) => " (install ffmpeg to also get an MP4)".to_string(),
        };
        self.status = format!("Flipbook: saved {} frames to {}{mp4}", f.saved, f.dir.display());
    }

    /// Space plays / stops, Left / Right step a frame (when not typing).
    pub(super) fn timeline_keys(&mut self, ctx: &egui::Context) {
        if ctx.wants_keyboard_input() || self.tab_menu.is_some() {
            return;
        }
        let (space, left, right) = ctx.input(|i| (i.key_pressed(egui::Key::Space) && i.modifiers.is_none(), i.key_pressed(egui::Key::ArrowLeft), i.key_pressed(egui::Key::ArrowRight)));
        if space {
            self.play.playing = !self.play.playing;
        }
        let (s, e) = self.graph.frame_range();
        if left {
            self.cooker.frame = (self.cooker.frame - 1.0).max(s);
        }
        if right {
            self.cooker.frame = (self.cooker.frame + 1.0).min(e);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crop_takes_the_right_pixels_and_clamps() {
        let mut img = ColorImage::new([4, 3], Color32::BLACK);
        img.pixels[1 * 4 + 2] = Color32::from_rgb(10, 20, 30);
        let c = crop(&img, 2, 1, 2, 2);
        assert_eq!(c.dimensions(), (2, 2));
        assert_eq!(c.get_pixel(0, 0).0, [10, 20, 30, 255]);
        let clamped = crop(&img, 3, 2, 10, 10);
        assert_eq!(clamped.dimensions(), (1, 1));
    }

    #[test]
    fn scrubbing_maps_x_to_whole_frames() {
        assert_eq!(scrub_frame(100.0, 100.0, 230.0, 1.0, 24.0), 1.0);
        assert_eq!(scrub_frame(330.0, 100.0, 230.0, 1.0, 24.0), 24.0);
        assert_eq!(scrub_frame(215.0, 100.0, 230.0, 1.0, 24.0), 13.0, "middle of 1..24 rounds to 13");
        assert_eq!(scrub_frame(-50.0, 100.0, 230.0, 1.0, 24.0), 1.0, "clamped to the range");
        assert_eq!(scrub_frame(999.0, 100.0, 230.0, 10.0, 50.0), 50.0);
    }

    #[test]
    fn tick_labels_stay_apart() {
        assert_eq!(tick_step(119.0, 120.0), 50.0, "a narrow bar shows few labels");
        assert_eq!(tick_step(119.0, 600.0), 10.0);
        assert_eq!(tick_step(23.0, 600.0), 2.0);
        assert_eq!(tick_step(5.0, 2000.0), 1.0);
        for (span, w) in [(119.0, 120.0), (1000.0, 300.0), (24.0, 120.0)] {
            assert!(tick_step(span, w) / span * w >= 30.0);
        }
    }

    #[test]
    fn ffmpeg_reads_the_numbered_frames() {
        let a = ffmpeg_args(std::path::Path::new("C:/out"));
        assert!(a.iter().any(|x| x.ends_with("frame_%04d.png")));
        assert!(a.last().unwrap().ends_with("flipbook.mp4"));
        assert!(a.contains(&"24".to_string()));
    }
}
