//! Parameter editor for the selected node. Any number parameter (or one component of a
//! vector) can hold an expression: right-click its label.

use super::App;
use crate::graph::{read_param, set_key, Interp, Key};
use crate::nodes::{Inputs, NodeKind};
use eframe::egui::{self, Color32, DragValue, RichText, Sense, Ui};
use std::collections::BTreeMap;

/// What the rows need besides the value itself.
struct P<'a> {
    exprs: &'a mut BTreeMap<String, String>,
    node: &'a str,
    /// Copied parameter reference (`ch("../node/key")`).
    clip: &'a mut Option<String>,
    /// Parameters with expressions evaluated, for showing the result.
    values: &'a serde_json::Value,
    keys: &'a mut BTreeMap<String, Vec<Key>>,
    frame: f32,
    /// Promoted parameters of the subnet we're inside (None at the root).
    promote: Option<&'a mut BTreeMap<String, f32>>,
    action: &'a mut Option<super::subnet::SubnetAction>,
}

const KEY_COLOR: Color32 = Color32::from_rgb(235, 170, 70);

const EXPR_BG: Color32 = Color32::from_rgb(38, 66, 48);

fn fmt_num(v: f32) -> String {
    let s = format!("{v:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-" {
        "0".into()
    } else {
        s.to_string()
    }
}

/// The row label, with a right-click menu to add / remove expressions and copy / paste
/// references for each of `keys` (one per component).
fn label_menu(ui: &mut Ui, p: &mut P, label: &str, keys: &[(String, &str)], current: &[f32]) {
    let has = keys.iter().any(|(k, _)| p.exprs.contains_key(k));
    let keyed = keys.iter().any(|(k, _)| p.keys.contains_key(k));
    let text = if has {
        RichText::new(label).color(Color32::from_rgb(150, 220, 160))
    } else if keyed {
        RichText::new(label).color(KEY_COLOR)
    } else {
        RichText::new(label)
    };
    let r = ui.add(egui::Label::new(text).sense(Sense::click())).on_hover_text("Right-click: keyframes, expressions and references");
    let frame = p.frame;
    r.context_menu(|ui| {
        for (i, (key, comp)) in keys.iter().enumerate() {
            let suffix = if comp.is_empty() { String::new() } else { format!(" ({comp})") };
            if ui.button(format!("Set key at frame {frame}{suffix}")).clicked() {
                let v = read_param(p.values, key).unwrap_or(current[i]);
                let interp = p.keys.get(key).and_then(|k| k.first()).map_or(Interp::Smooth, |k| k.interp);
                set_key(p.keys.entry(key.clone()).or_default(), frame, v, interp);
                ui.close_menu();
            }
            if let Some(ks) = p.keys.get_mut(key) {
                if ks.iter().any(|k| (k.frame - frame).abs() < 1e-3) && ui.button(format!("Delete key at frame {frame}{suffix}")).clicked() {
                    ks.retain(|k| (k.frame - frame).abs() >= 1e-3);
                    if ks.is_empty() {
                        p.keys.remove(key);
                    }
                    ui.close_menu();
                }
            }
            if let Some(ks) = p.keys.get_mut(key) {
                ui.menu_button(format!("Interpolation{suffix}"), |ui| {
                    for (name, it) in [("Smooth", Interp::Smooth), ("Linear", Interp::Linear), ("Constant", Interp::Constant)] {
                        if ui.button(name).clicked() {
                            ks.iter_mut().for_each(|k| k.interp = it);
                            ui.close_menu();
                        }
                    }
                });
                if ui.button(format!("Clear keys{suffix}")).clicked() {
                    p.keys.remove(key);
                    ui.close_menu();
                }
            }
            if p.exprs.contains_key(key) {
                if ui.button(format!("Remove expression{suffix}")).clicked() {
                    p.exprs.remove(key);
                    ui.close_menu();
                }
            } else if ui.button(format!("Add expression{suffix}")).clicked() {
                p.exprs.insert(key.clone(), fmt_num(current[i]));
                ui.close_menu();
            }
            if let Some(target) = p.promote.as_deref_mut() {
                if !p.exprs.contains_key(key) && ui.button(format!("Promote to subnet{suffix}")).on_hover_text("Adds a parameter on the subnet and links this one to it").clicked() {
                    let base = key.replace('.', "_");
                    let mut name = base.clone();
                    let mut n = 2;
                    while target.contains_key(&name) {
                        name = format!("{base}{n}");
                        n += 1;
                    }
                    target.insert(name.clone(), read_param(p.values, key).unwrap_or(current[i]));
                    p.exprs.insert(key.clone(), format!("ch(\"../{name}\")"));
                    ui.close_menu();
                }
            }
            if ui.button(format!("Copy reference{suffix}")).clicked() {
                let r = format!("ch(\"../{}/{key}\")", p.node);
                ui.ctx().copy_text(r.clone());
                *p.clip = Some(r);
                ui.close_menu();
            }
            if let Some(c) = p.clip.clone() {
                if ui.button(format!("Paste reference{suffix}")).on_hover_text(&c).clicked() {
                    p.exprs.insert(key.clone(), c);
                    ui.close_menu();
                }
            }
            if keys.len() > 1 && i + 1 < keys.len() {
                ui.separator();
            }
        }
    });
}

/// Shows the expression editor (or, for a keyed parameter, its animated value) for `key`;
/// returns false when the plain widget should be drawn instead.
fn expr_field(ui: &mut Ui, p: &mut P, key: &str, width: f32) -> bool {
    let shown = read_param(p.values, key);
    if !p.exprs.contains_key(key) {
        let frame = p.frame;
        if let Some(ks) = p.keys.get_mut(key) {
            // editing a keyed parameter keys it at the current frame
            let mut v = shown.unwrap_or(0.0);
            let on_key = ks.iter().any(|k| (k.frame - frame).abs() < 1e-3);
            let r = ui.add(DragValue::new(&mut v).speed(0.01).max_decimals(4)).on_hover_text(if on_key { "keyframe at this frame" } else { "animated: editing sets a key at this frame" });
            if r.changed() {
                let interp = ks.first().map_or(Interp::Smooth, |k| k.interp);
                set_key(ks, frame, v, interp);
            }
            ui.label(RichText::new(if on_key { "key" } else { "anim" }).small().color(KEY_COLOR));
            return true;
        }
    }
    let Some(src) = p.exprs.get_mut(key) else { return false };
    ui.add(egui::TextEdit::singleline(src).desired_width(width).font(egui::TextStyle::Monospace).background_color(EXPR_BG));
    if let Some(v) = shown {
        ui.label(RichText::new(format!("= {}", fmt_num(v))).small().weak());
    }
    true
}

fn f32_row(ui: &mut Ui, p: &mut P, key: &str, label: &str, v: &mut f32, speed: f64, range: std::ops::RangeInclusive<f32>) {
    label_menu(ui, p, label, &[(key.to_string(), "")], &[*v]);
    ui.horizontal(|ui| {
        if !expr_field(ui, p, key, 170.0) {
            ui.add(DragValue::new(v).speed(speed).range(range).max_decimals(4));
        }
    });
    ui.end_row();
}

fn u32_row(ui: &mut Ui, p: &mut P, key: &str, label: &str, v: &mut u32, range: std::ops::RangeInclusive<u32>) {
    label_menu(ui, p, label, &[(key.to_string(), "")], &[*v as f32]);
    ui.horizontal(|ui| {
        if !expr_field(ui, p, key, 170.0) {
            ui.add(DragValue::new(v).speed(0.1).range(range));
        }
    });
    ui.end_row();
}

fn vecn_row(ui: &mut Ui, p: &mut P, key: &str, label: &str, v: &mut [f32], axes: &[&str], speed: f64) {
    let keys: Vec<(String, &str)> = axes.iter().map(|a| (format!("{key}.{a}"), *a)).collect();
    label_menu(ui, p, label, &keys, v);
    ui.horizontal(|ui| {
        for ((c, axis), (k, _)) in v.iter_mut().zip(axes).zip(&keys) {
            if !expr_field(ui, p, k, 80.0) {
                ui.add(DragValue::new(c).speed(speed).max_decimals(3).prefix(format!("{axis} ")));
            }
        }
    });
    ui.end_row();
}

fn vec3_row(ui: &mut Ui, p: &mut P, key: &str, label: &str, v: &mut [f32; 3], speed: f64) {
    vecn_row(ui, p, key, label, v, &["x", "y", "z"], speed);
}

fn bool_row(ui: &mut Ui, label: &str, v: &mut bool) {
    ui.label(label);
    ui.checkbox(v, "");
    ui.end_row();
}

fn text_row(ui: &mut Ui, label: &str, v: &mut String, mono: bool) {
    ui.label(label);
    let mut te = egui::TextEdit::singleline(v).desired_width(240.0);
    if mono {
        te = te.font(egui::TextStyle::Monospace);
    }
    ui.add(te);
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
fn kind_ui(ui: &mut Ui, kind: &mut NodeKind, p: &mut P) {
    use NodeKind::*;
    match kind {
        Box { size, center, divisions } => {
            vec3_row(ui, p, "size", "Size", size, 0.01);
            vec3_row(ui, p, "center", "Center", center, 0.01);
            u32_row(ui, p, "divisions", "Divisions", divisions, 1..=64);
        }
        Sphere { radius, center, rows, cols } => {
            f32_row(ui, p, "radius", "Radius", radius, 0.01, 0.001..=1000.0);
            vec3_row(ui, p, "center", "Center", center, 0.01);
            u32_row(ui, p, "rows", "Rows", rows, 2..=512);
            u32_row(ui, p, "cols", "Columns", cols, 3..=1024);
        }
        Tube { radius_bottom, radius_top, height, center, cols, rows, caps } => {
            f32_row(ui, p, "radius_bottom", "Bottom radius", radius_bottom, 0.01, 0.0..=1000.0);
            f32_row(ui, p, "radius_top", "Top radius", radius_top, 0.01, 0.0..=1000.0);
            f32_row(ui, p, "height", "Height", height, 0.01, 0.001..=1000.0);
            vec3_row(ui, p, "center", "Center", center, 0.01);
            u32_row(ui, p, "cols", "Columns", cols, 3..=1024);
            u32_row(ui, p, "rows", "Rows", rows, 1..=512);
            bool_row(ui, "End caps", caps);
        }
        Torus { radius_major, radius_minor, center, rows, cols } => {
            f32_row(ui, p, "radius_major", "Ring radius", radius_major, 0.01, 0.001..=1000.0);
            f32_row(ui, p, "radius_minor", "Tube radius", radius_minor, 0.01, 0.001..=1000.0);
            vec3_row(ui, p, "center", "Center", center, 0.01);
            u32_row(ui, p, "rows", "Rows", rows, 3..=512);
            u32_row(ui, p, "cols", "Columns", cols, 3..=1024);
        }
        Grid { size, center, rows, cols } => {
            vecn_row(ui, p, "size", "Size", size, &["x", "y"], 0.01);
            vec3_row(ui, p, "center", "Center", center, 0.01);
            u32_row(ui, p, "rows", "Rows", rows, 1..=1024);
            u32_row(ui, p, "cols", "Columns", cols, 1..=1024);
        }
        Circle { radius, divisions, center } => {
            f32_row(ui, p, "radius", "Radius", radius, 0.01, 0.001..=1000.0);
            u32_row(ui, p, "divisions", "Divisions", divisions, 3..=1024);
            vec3_row(ui, p, "center", "Center", center, 0.01);
        }
        Line { origin, direction, length, points } => {
            vec3_row(ui, p, "origin", "Origin", origin, 0.01);
            vec3_row(ui, p, "direction", "Direction", direction, 0.01);
            f32_row(ui, p, "length", "Length", length, 0.01, 0.0..=10000.0);
            u32_row(ui, p, "points", "Points", points, 2..=100_000);
        }
        Curve { points, closed, smooth } => {
            let mut remove = None;
            let n = points.len();
            for (i, pt) in points.iter_mut().enumerate() {
                ui.label(format!("Point {}", i + 1));
                ui.horizontal(|ui| {
                    for (c, axis) in pt.iter_mut().zip(["x", "y", "z"]) {
                        ui.add(DragValue::new(c).speed(0.01).max_decimals(3).prefix(format!("{axis} ")));
                    }
                    if n > 2 && ui.small_button("x").on_hover_text("Remove this point").clicked() {
                        remove = Some(i);
                    }
                });
                ui.end_row();
            }
            if let Some(i) = remove {
                points.remove(i);
            }
            ui.label("");
            if ui.button("Add point").clicked() {
                let last = *points.last().unwrap_or(&[0.0; 3]);
                points.push([last[0], last[1] + 0.5, last[2]]);
            }
            ui.end_row();
            bool_row(ui, "Closed", closed);
            u32_row(ui, p, "smooth", "Smoothness", smooth, 1..=64);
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
            vec3_row(ui, p, "translate", "Translate", translate, 0.01);
            vec3_row(ui, p, "rotate", "Rotate", rotate, 0.5);
            vec3_row(ui, p, "scale", "Scale", scale, 0.01);
            f32_row(ui, p, "uniform", "Uniform scale", uniform, 0.01, -1000.0..=1000.0);
        }
        Mountain { height, frequency, offset, octaves, seed } => {
            f32_row(ui, p, "height", "Height", height, 0.005, -100.0..=100.0);
            f32_row(ui, p, "frequency", "Frequency", frequency, 0.01, 0.0..=1000.0);
            vec3_row(ui, p, "offset", "Offset", offset, 0.01);
            u32_row(ui, p, "octaves", "Octaves", octaves, 1..=8);
            u32_row(ui, p, "seed", "Seed", seed, 0..=u32::MAX);
        }
        Twist { angle } => f32_row(ui, p, "angle", "Angle", angle, 0.5, -3600.0..=3600.0),
        Subdivide { iterations } => u32_row(ui, p, "iterations", "Iterations", iterations, 0..=6),
        PolyExtrude { distance, inset, output_back } => {
            f32_row(ui, p, "distance", "Distance", distance, 0.005, -100.0..=100.0);
            f32_row(ui, p, "inset", "Inset", inset, 0.005, 0.0..=0.99);
            bool_row(ui, "Output back", output_back);
        }
        PolyBevel { distance, segments } => {
            f32_row(ui, p, "distance", "Distance", distance, 0.002, 0.0..=100.0);
            u32_row(ui, p, "segments", "Segments", segments, 1..=12);
        }
        VoronoiFracture { count, seed, inner_color } => {
            u32_row(ui, p, "count", "Pieces (no points input)", count, 1..=2000);
            u32_row(ui, p, "seed", "Seed", seed, 0..=100000);
            color_row(ui, "Inside colour", inner_color);
        }
        Sweep { radius, divisions, twist, end_scale, caps } => {
            f32_row(ui, p, "radius", "Radius (no profile)", radius, 0.005, 0.0..=100.0);
            u32_row(ui, p, "divisions", "Divisions (no profile)", divisions, 3..=256);
            f32_row(ui, p, "twist", "Twist", twist, 0.5, -36000.0..=36000.0);
            f32_row(ui, p, "end_scale", "End scale", end_scale, 0.01, 0.0..=100.0);
            bool_row(ui, "End caps", caps);
        }
        Revolve { axis, angle, divisions, caps } => {
            ui.label("Axis");
            ui.horizontal(|ui| {
                for (i, n) in ["X", "Y", "Z"].iter().enumerate() {
                    ui.radio_value(axis, i as u32, *n);
                }
            });
            ui.end_row();
            f32_row(ui, p, "angle", "Angle", angle, 0.5, -360.0..=360.0);
            u32_row(ui, p, "divisions", "Divisions", divisions, 3..=512);
            bool_row(ui, "End caps", caps);
        }
        Boolean { operation } => {
            ui.label("Operation");
            ui.horizontal(|ui| {
                for (i, n) in ["Union", "Subtract", "Intersect"].iter().enumerate() {
                    ui.radio_value(operation, i as u32, *n);
                }
            });
            ui.end_row();
        }
        Color { color, random, seed } => {
            bool_row(ui, "Random per polygon", random);
            if *random {
                u32_row(ui, p, "seed", "Seed", seed, 0..=u32::MAX);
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
        Fuse { distance } => f32_row(ui, p, "distance", "Distance", distance, 0.0005, 0.0..=100.0),
        AttribCreate { name, vector, value } => {
            text_row(ui, "Name", name, false);
            bool_row(ui, "Vector", vector);
            if *vector {
                vec3_row(ui, p, "value", "Value", value, 0.01);
            } else {
                f32_row(ui, p, "value.x", "Value", &mut value[0], 0.01, -1.0e6..=1.0e6);
            }
        }
        AttribRandomize { name, vector, min, max, seed } => {
            text_row(ui, "Name", name, false);
            bool_row(ui, "Vector", vector);
            if *vector {
                vec3_row(ui, p, "min", "Min", min, 0.01);
                vec3_row(ui, p, "max", "Max", max, 0.01);
            } else {
                f32_row(ui, p, "min.x", "Min", &mut min[0], 0.01, -1.0e6..=1.0e6);
                f32_row(ui, p, "max.x", "Max", &mut max[0], 0.01, -1.0e6..=1.0e6);
            }
            u32_row(ui, p, "seed", "Seed", seed, 0..=u32::MAX);
        }
        PointExpression { target, expr } => {
            text_row(ui, "Target", target, true);
            text_row(ui, "Expression", expr, true);
            ui.label("");
            ui.label(RichText::new("$PT point number, $NPT count, $TX/$TY/$TZ position, @name attribute, $F frame").small().weak());
            ui.end_row();
        }
        Subnet { asset, params, graph } => {
            ui.label("Contents");
            ui.label(format!("{} nodes", graph.nodes.len()));
            ui.end_row();
            ui.label("Asset");
            ui.horizontal(|ui| {
                match asset {
                    Some(a) => {
                        ui.label(RichText::new(a.as_str()).strong());
                        if ui.small_button("Detach").on_hover_text("Stop following the library asset").clicked() {
                            *p.action = Some(super::subnet::SubnetAction::Detach);
                        }
                    }
                    None => {
                        ui.label(RichText::new("none").weak());
                    }
                }
            });
            ui.end_row();
            let mut remove = None;
            for (name, v) in params.iter_mut() {
                ui.label(name.as_str());
                ui.horizontal(|ui| {
                    ui.add(DragValue::new(v).speed(0.01).max_decimals(4));
                    if ui.small_button("x").on_hover_text("Remove this promoted parameter").clicked() {
                        remove = Some(name.clone());
                    }
                });
                ui.end_row();
            }
            if let Some(n) = remove {
                params.remove(&n);
            }
            if params.is_empty() {
                ui.label("");
                ui.label(RichText::new("Inside, right-click a parameter > Promote to subnet").small().weak());
                ui.end_row();
            }
            ui.label("");
            ui.horizontal(|ui| {
                if ui.button("Go inside  (I)").clicked() {
                    *p.action = Some(super::subnet::SubnetAction::Dive);
                }
                if ui.button(if asset.is_some() { "Save asset" } else { "Save as asset" }).on_hover_text("Save to your asset library; every instance updates").clicked() {
                    *p.action = Some(super::subnet::SubnetAction::SaveAsset);
                }
            });
            ui.end_row();
        }
        SubnetInput { index } => u32_row(ui, p, "index", "Subnet input", index, 0..=16),
        Reverse | Merge | Null | Normal => {
            ui.label(RichText::new("No parameters").weak());
            ui.end_row();
        }
        Scatter { count, seed } => {
            u32_row(ui, p, "count", "Count", count, 0..=1_000_000);
            u32_row(ui, p, "seed", "Seed", seed, 0..=u32::MAX);
        }
        CopyToPoints { scale, scale_jitter, seed, align } => {
            f32_row(ui, p, "scale", "Scale", scale, 0.01, 0.0..=1000.0);
            f32_row(ui, p, "scale_jitter", "Scale jitter", scale_jitter, 0.01, 0.0..=1.0);
            u32_row(ui, p, "seed", "Seed", seed, 0..=u32::MAX);
            bool_row(ui, "Align to N", align);
        }
        CopyTransform { copies, translate, rotate, scale } => {
            u32_row(ui, p, "copies", "Copies", copies, 0..=10_000);
            vec3_row(ui, p, "translate", "Translate", translate, 0.01);
            vec3_row(ui, p, "rotate", "Rotate", rotate, 0.5);
            f32_row(ui, p, "scale", "Scale", scale, 0.005, 0.01..=100.0);
        }
        Switch { index } => u32_row(ui, p, "index", "Select input", index, 0..=64),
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
        let mut action: Option<super::subnet::SubnetAction> = None;
        // parameters with expressions evaluated (shown next to each expression)
        let evaluated = self.graph.effective_kind(id, self.cooker.frame, &std::cell::Cell::new(false));
        let values = evaluated.as_ref().ok().and_then(|k| serde_json::to_value(k).ok()).unwrap_or(serde_json::Value::Null);
        if let Err(e) = &evaluated {
            ui.colored_label(Color32::from_rgb(240, 110, 100), format!("Expression error: {e}"));
        }
        egui::ScrollArea::vertical().auto_shrink([false, true]).max_height((ui.available_height() - 48.0).max(60.0)).show(ui, |ui| {
            let node = self.graph.node_mut(id).unwrap();
            let crate::graph::Node { kind, exprs, name, keys, .. } = node;
            let promote = Self::promote_target(&mut self.levels);
            let mut p = P { exprs, node: name.as_str(), clip: &mut self.param_clip, values: &values, keys, frame: self.cooker.frame, promote, action: &mut action };
            egui::Grid::new(("params", id)).num_columns(2).spacing([12.0, 6.0]).striped(true).show(ui, |ui| {
                kind_ui(ui, kind, &mut p);
            });
        });
        if let Some(a) = action {
            self.subnet_action(id, a);
            return;
        }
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
