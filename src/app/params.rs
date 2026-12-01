//! Parameter editor for the selected node.

use super::App;
use crate::nodes::{Inputs, NodeKind};
use eframe::egui::{self, Color32, DragValue, RichText, Ui};

fn f32_row(ui: &mut Ui, label: &str, v: &mut f32, speed: f64, range: std::ops::RangeInclusive<f32>) {
    ui.label(label);
    ui.add(DragValue::new(v).speed(speed).range(range).max_decimals(4));
    ui.end_row();
}

fn u32_row(ui: &mut Ui, label: &str, v: &mut u32, range: std::ops::RangeInclusive<u32>) {
    ui.label(label);
    ui.add(DragValue::new(v).speed(0.1).range(range));
    ui.end_row();
}

fn vec3_row(ui: &mut Ui, label: &str, v: &mut [f32; 3], speed: f64) {
    ui.label(label);
    ui.horizontal(|ui| {
        for (c, axis) in v.iter_mut().zip(["x", "y", "z"]) {
            ui.add(DragValue::new(c).speed(speed).max_decimals(3).prefix(format!("{axis} ")));
        }
    });
    ui.end_row();
}

fn bool_row(ui: &mut Ui, label: &str, v: &mut bool) {
    ui.label(label);
    ui.checkbox(v, "");
    ui.end_row();
}

fn color_row(ui: &mut Ui, label: &str, c: &mut [f32; 3]) {
    ui.label(label);
    // egui round-trips the colour through HSV every frame; only keep real edits
    // so merely showing the button doesn't mark the network as modified
    let mut tmp = *c;
    if ui.color_edit_button_rgb(&mut tmp).changed() {
        *c = tmp;
    }
    ui.end_row();
}

/// Draws the widgets for one node's parameters.
fn kind_ui(ui: &mut Ui, kind: &mut NodeKind) {
    use NodeKind::*;
    match kind {
        Box { size, center, divisions } => {
            vec3_row(ui, "Size", size, 0.01);
            vec3_row(ui, "Center", center, 0.01);
            u32_row(ui, "Divisions", divisions, 1..=64);
        }
        Sphere { radius, center, rows, cols } => {
            f32_row(ui, "Radius", radius, 0.01, 0.001..=1000.0);
            vec3_row(ui, "Center", center, 0.01);
            u32_row(ui, "Rows", rows, 2..=512);
            u32_row(ui, "Columns", cols, 3..=1024);
        }
        Tube { radius_bottom, radius_top, height, center, cols, rows, caps } => {
            f32_row(ui, "Bottom radius", radius_bottom, 0.01, 0.0..=1000.0);
            f32_row(ui, "Top radius", radius_top, 0.01, 0.0..=1000.0);
            f32_row(ui, "Height", height, 0.01, 0.001..=1000.0);
            vec3_row(ui, "Center", center, 0.01);
            u32_row(ui, "Columns", cols, 3..=1024);
            u32_row(ui, "Rows", rows, 1..=512);
            bool_row(ui, "End caps", caps);
        }
        Torus { radius_major, radius_minor, center, rows, cols } => {
            f32_row(ui, "Ring radius", radius_major, 0.01, 0.001..=1000.0);
            f32_row(ui, "Tube radius", radius_minor, 0.01, 0.001..=1000.0);
            vec3_row(ui, "Center", center, 0.01);
            u32_row(ui, "Rows", rows, 3..=512);
            u32_row(ui, "Columns", cols, 3..=1024);
        }
        Grid { size, center, rows, cols } => {
            ui.label("Size");
            ui.horizontal(|ui| {
                ui.add(DragValue::new(&mut size[0]).speed(0.01).range(0.001..=10000.0).prefix("x "));
                ui.add(DragValue::new(&mut size[1]).speed(0.01).range(0.001..=10000.0).prefix("z "));
            });
            ui.end_row();
            vec3_row(ui, "Center", center, 0.01);
            u32_row(ui, "Rows", rows, 1..=1024);
            u32_row(ui, "Columns", cols, 1..=1024);
        }
        Circle { radius, divisions, center } => {
            f32_row(ui, "Radius", radius, 0.01, 0.001..=1000.0);
            u32_row(ui, "Divisions", divisions, 3..=1024);
            vec3_row(ui, "Center", center, 0.01);
        }
        Line { origin, direction, length, points } => {
            vec3_row(ui, "Origin", origin, 0.01);
            vec3_row(ui, "Direction", direction, 0.01);
            f32_row(ui, "Length", length, 0.01, 0.0..=10000.0);
            u32_row(ui, "Points", points, 2..=100_000);
        }
        File { path, reload } => {
            ui.label("File");
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(path).desired_width(200.0));
                if ui.button("...").on_hover_text("Browse for an OBJ or STL file").clicked() {
                    if let Some(p) = rfd::FileDialog::new().add_filter("Geometry", &["obj", "stl"]).pick_file() {
                        *path = p.display().to_string();
                    }
                }
            });
            ui.end_row();
            ui.label("");
            if ui.button("Reload").clicked() {
                *reload = reload.wrapping_add(1);
            }
            ui.end_row();
        }
        Transform { translate, rotate, scale, uniform } => {
            vec3_row(ui, "Translate", translate, 0.01);
            vec3_row(ui, "Rotate", rotate, 0.5);
            vec3_row(ui, "Scale", scale, 0.01);
            f32_row(ui, "Uniform scale", uniform, 0.01, -1000.0..=1000.0);
        }
        Mountain { height, frequency, offset, octaves, seed } => {
            f32_row(ui, "Height", height, 0.005, -100.0..=100.0);
            f32_row(ui, "Frequency", frequency, 0.01, 0.0..=1000.0);
            vec3_row(ui, "Offset", offset, 0.01);
            u32_row(ui, "Octaves", octaves, 1..=8);
            u32_row(ui, "Seed", seed, 0..=u32::MAX);
        }
        Twist { angle } => f32_row(ui, "Angle", angle, 0.5, -3600.0..=3600.0),
        Subdivide { iterations } => u32_row(ui, "Iterations", iterations, 0..=6),
        PolyExtrude { distance, inset, output_back } => {
            f32_row(ui, "Distance", distance, 0.005, -100.0..=100.0);
            f32_row(ui, "Inset", inset, 0.005, 0.0..=0.99);
            bool_row(ui, "Output back", output_back);
        }
        Color { color, random, seed } => {
            bool_row(ui, "Random per polygon", random);
            if *random {
                u32_row(ui, "Seed", seed, 0..=u32::MAX);
            } else {
                color_row(ui, "Color", color);
            }
        }
        Mirror { axis, keep_original } => {
            ui.label("Mirror axis");
            ui.horizontal(|ui| {
                for (i, n) in ["X", "Y", "Z"].iter().enumerate() {
                    ui.radio_value(axis, i as u32, *n);
                }
            });
            ui.end_row();
            bool_row(ui, "Keep original", keep_original);
        }
        Fuse { distance } => f32_row(ui, "Distance", distance, 0.0005, 0.0..=100.0),
        AttribCreate { name, vector, value } => {
            ui.label("Name");
            ui.text_edit_singleline(name);
            ui.end_row();
            bool_row(ui, "Vector", vector);
            if *vector {
                vec3_row(ui, "Value", value, 0.01);
            } else {
                f32_row(ui, "Value", &mut value[0], 0.01, -1.0e6..=1.0e6);
            }
        }
        AttribRandomize { name, vector, min, max, seed } => {
            ui.label("Name");
            ui.text_edit_singleline(name);
            ui.end_row();
            bool_row(ui, "Vector", vector);
            if *vector {
                vec3_row(ui, "Min", min, 0.01);
                vec3_row(ui, "Max", max, 0.01);
            } else {
                f32_row(ui, "Min", &mut min[0], 0.01, -1.0e6..=1.0e6);
                f32_row(ui, "Max", &mut max[0], 0.01, -1.0e6..=1.0e6);
            }
            u32_row(ui, "Seed", seed, 0..=u32::MAX);
        }
        Reverse | Merge | Null | Normal => {
            ui.label(RichText::new("No parameters").weak());
            ui.end_row();
        }
        Scatter { count, seed } => {
            u32_row(ui, "Count", count, 0..=1_000_000);
            u32_row(ui, "Seed", seed, 0..=u32::MAX);
        }
        CopyToPoints { scale, scale_jitter, seed, align } => {
            f32_row(ui, "Scale", scale, 0.01, 0.0..=1000.0);
            f32_row(ui, "Scale jitter", scale_jitter, 0.01, 0.0..=1.0);
            u32_row(ui, "Seed", seed, 0..=u32::MAX);
            bool_row(ui, "Align to N", align);
        }
        CopyTransform { copies, translate, rotate, scale } => {
            u32_row(ui, "Copies", copies, 0..=10_000);
            vec3_row(ui, "Translate", translate, 0.01);
            vec3_row(ui, "Rotate", rotate, 0.5);
            f32_row(ui, "Scale", scale, 0.005, 0.01..=100.0);
        }
        Switch { index } => u32_row(ui, "Select input", index, 0..=64),
    }
}

impl App {
    /// Editor for a selected sticky note or network box.
    fn item_ui(&mut self, ui: &mut Ui, item: super::network::Item) {
        use super::network::{Item, SWATCHES};
        ui.add_space(4.0);
        match item {
            Item::Note(id) => {
                ui.label(RichText::new("Sticky note").heading().strong());
                if let Some(n) = self.graph.notes.iter_mut().find(|n| n.id == id) {
                    ui.add(egui::TextEdit::multiline(&mut n.text).desired_rows(6).desired_width(f32::INFINITY));
                }
            }
            Item::Box(id) => {
                ui.label(RichText::new("Network box").heading().strong());
                if let Some(b) = self.graph.boxes.iter_mut().find(|b| b.id == id) {
                    ui.horizontal(|ui| {
                        ui.label("Title");
                        ui.text_edit_singleline(&mut b.title);
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Colour");
                        for (name, c) in SWATCHES {
                            let col = Color32::from_rgb(c[0], c[1], c[2]);
                            if ui.add(egui::Button::new(RichText::new(*name).color(Color32::WHITE)).fill(col)).clicked() {
                                b.color = *c;
                            }
                        }
                    });
                    ui.label(RichText::new("Drag the title bar to move the box and everything inside it.").weak());
                }
            }
        }
        ui.label(RichText::new("Del deletes it.").weak());
    }

    pub(super) fn params_ui(&mut self, ui: &mut Ui) {
        if let Some(item) = self.net.item {
            self.item_ui(ui, item);
            return;
        }
        let Some(id) = self.selected.filter(|id| self.graph.node(*id).is_some()) else {
            ui.add_space(8.0);
            ui.label(RichText::new("Parameters").heading());
            ui.label("Select a node in the network below to edit its parameters.");
            return;
        };
        if self.name_edit.0 != Some(id) {
            self.name_edit = (Some(id), self.graph.node(id).unwrap().name.clone());
        }
        let node = self.graph.node(id).unwrap();
        let (type_name, desc, inputs) = (node.kind.type_name(), node.kind.description(), node.kind.inputs());

        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(type_name).heading().strong());
            let r = ui.add(egui::TextEdit::singleline(&mut self.name_edit.1).desired_width(160.0));
            if r.lost_focus() {
                self.graph.rename(id, &self.name_edit.1.clone());
                self.name_edit.1 = self.graph.node(id).unwrap().name.clone();
            }
        });
        ui.label(RichText::new(desc).weak());
        ui.horizontal(|ui| {
            let mut display = self.graph.display == Some(id);
            if ui.checkbox(&mut display, "Display").changed() && display {
                self.graph.display = Some(id);
            }
            let node = self.graph.node_mut(id).unwrap();
            ui.checkbox(&mut node.bypass, "Bypass");
            if let Inputs::Fixed(labels) = inputs {
                if !labels.is_empty() {
                    ui.label(RichText::new(format!("inputs: {}", labels.join(", "))).small().weak());
                }
            }
        });
        ui.separator();
        egui::ScrollArea::vertical().auto_shrink([false, true]).max_height((ui.available_height() - 48.0).max(60.0)).show(ui, |ui| {
            let node = self.graph.node_mut(id).unwrap();
            egui::Grid::new(("params", id)).num_columns(2).spacing([12.0, 6.0]).striped(true).show(ui, |ui| {
                kind_ui(ui, &mut node.kind);
            });
        });
        ui.separator();
        // cooked info for this node
        if self.selected != self.graph.display {
            let _ = self.cooker.cook(&self.graph, id);
        }
        match self.cooker.status(id) {
            Some(Ok(g)) => {
                let b = g.bounds().map(|(a, b)| b - a).unwrap_or_default();
                ui.label(format!(
                    "{} points, {} polygons, {} other prims   size {:.3} x {:.3} x {:.3}",
                    g.points.len(),
                    g.polygon_count(),
                    g.prims.len() - g.polygon_count(),
                    b.x,
                    b.y,
                    b.z
                ));
                if !g.attrs.is_empty() {
                    let list: Vec<String> = g.attrs.iter().map(|(n, a)| format!("{n} ({})", if a.is_vector() { "vector" } else { "float" })).collect();
                    ui.label(format!("Point attributes: {}", list.join(", ")));
                }
                if g.polygon_count() > 0 {
                    if g.is_closed_manifold() {
                        ui.label(format!("Watertight solid   volume {:.4}   area {:.4}", g.volume(), g.area()));
                    } else {
                        ui.label(RichText::new(format!("Open surface   area {:.4}", g.area())).weak());
                    }
                }
            }
            Some(Err(e)) => {
                ui.colored_label(Color32::from_rgb(240, 110, 100), format!("Error: {e}"));
            }
            None => {
                ui.label(RichText::new("not cooked yet").weak());
            }
        }
    }
}
