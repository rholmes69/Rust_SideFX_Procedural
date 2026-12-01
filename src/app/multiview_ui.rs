//! "Pictures to model" window: tagged views -> descriptions -> editable parts table ->
//! one Subnet per part, merged into OUT. Each step can use a different model.

use super::copilot_ui::{Picture, Role};
use super::App;
use crate::copilot::{self, Batch};
use crate::graph::Graph;
use crate::llm::{ChatJob, DescribeJob, Event, PlanJob, Request};
use crate::multiview::{self, Part, VIEWS};
use crate::openrouter;
use eframe::egui::{self, vec2, Color32, DragValue, RichText};

pub struct MvPic {
    pub pic: Picture,
    pub view: usize,
}

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub enum Stage {
    #[default]
    Idle,
    Describing,
    Planning,
    Building,
}

struct BuildState {
    idx: usize,
    graph: Graph,
    batch: Batch,
    built: Vec<(String, Graph)>,
    failed: Vec<String>,
}

#[derive(Default)]
pub struct MultiView {
    pub open: bool,
    pub pics: Vec<MvPic>,
    pub scale: String,
    pub request: String,
    pub vision: String,
    pub planner: String,
    pub builder: String,
    pub descriptions: Vec<(String, String)>,
    pub parts: Vec<Part>,
    pub stage: Stage,
    pub status: String,
    pub cost: f64,
    build: Option<BuildState>,
}

fn load_picture(ctx: &egui::Context, name: String, bytes: &[u8], n: usize) -> Result<Picture, String> {
    let b64 = crate::llm::prepare_image(bytes)?;
    let img = image::load_from_memory(bytes).map_err(|e| e.to_string())?;
    let thumb = img.thumbnail(96, 96).to_rgba8();
    let ci = egui::ColorImage::from_rgba_unmultiplied([thumb.width() as usize, thumb.height() as usize], thumb.as_raw());
    let tex = ctx.load_texture(format!("mv-{name}-{n}"), ci, Default::default());
    Ok(Picture { name, b64, tex })
}

/// A sensible first view tag for the n-th picture.
fn default_view(n: usize) -> usize {
    [0, 3, 4, 6].get(n).copied().unwrap_or(7)
}

impl App {
    pub(super) fn mv_add_picture(&mut self, ctx: &egui::Context, name: String, bytes: &[u8]) {
        if self.mv.pics.len() >= multiview::MAX_PICTURES {
            self.mv.status = format!("At most {} pictures.", multiview::MAX_PICTURES);
            return;
        }
        match load_picture(ctx, name.clone(), bytes, self.mv.pics.len()) {
            Ok(pic) => {
                let view = default_view(self.mv.pics.len());
                self.mv.pics.push(MvPic { pic, view });
            }
            Err(e) => self.mv.status = format!("{name}: {e}"),
        }
    }

    fn mv_charge(&mut self, usage: &Option<openrouter::Usage>) {
        if let Some(c) = usage.as_ref().and_then(|u| u.cost) {
            self.copilot.session_cost += c;
            self.mv.cost += c;
        }
    }

    /// Worker events while a multi-view step runs.
    pub(super) fn mv_event(&mut self, ev: Event) {
        match ev {
            Event::Note(n) => self.mv.status = n,
            Event::DescribedAll { results, usage } => {
                self.mv_charge(&usage);
                let ok = results.iter().filter(|r| r.1.is_ok()).count();
                let errors: Vec<String> = results.iter().filter_map(|(v, r)| r.as_ref().err().map(|e| format!("{v}: {e}"))).collect();
                self.mv.descriptions = results.into_iter().filter_map(|(v, r)| r.ok().map(|t| (v, t))).collect();
                self.mv.status = if errors.is_empty() { format!("Read {ok} picture(s). Check the descriptions, then plan the parts.") } else { format!("Read {ok} picture(s); problems: {}", errors.join("; ")) };
                self.mv.stage = Stage::Idle;
                self.copilot.busy = false;
            }
            Event::Planned { text, usage, model } => {
                self.mv_charge(&usage);
                match text.and_then(|t| multiview::parse_parts(&t)) {
                    Ok(parts) => {
                        self.mv.status = format!("{} planned {} parts. Edit the table, then build.", openrouter::model_id(&model), parts.len());
                        self.mv.parts = parts;
                    }
                    Err(e) => self.mv.status = format!("Planning failed: {e}"),
                }
                self.mv.stage = Stage::Idle;
                self.copilot.busy = false;
            }
            Event::Delta { commands, .. } => {
                if let Some(b) = &mut self.mv.build {
                    for c in &commands {
                        copilot::apply(&mut b.graph, &mut b.batch, c);
                    }
                }
            }
            Event::Done { commands, usage, .. } => {
                self.mv_charge(&usage);
                let Some(b) = &mut self.mv.build else { return };
                for c in &commands {
                    copilot::apply(&mut b.graph, &mut b.batch, c);
                }
                copilot::finish_batch(&mut b.graph, &b.batch);
                let name = self.mv.parts[b.idx].name.clone();
                let score = copilot::score(&b.graph);
                if score.ok {
                    b.built.push((name, std::mem::take(&mut b.graph)));
                } else {
                    b.failed.push(format!("{name} ({})", score.error.unwrap_or_default()));
                }
                b.idx += 1;
                self.mv_next_part();
            }
            Event::Error(e) => {
                if let Some(b) = &mut self.mv.build {
                    let name = self.mv.parts.get(b.idx).map(|p| p.name.clone()).unwrap_or_default();
                    b.failed.push(format!("{name} ({e})"));
                    b.idx += 1;
                    if e == "cancelled" {
                        b.idx = self.mv.parts.len();
                    }
                    self.mv_next_part();
                } else {
                    self.mv.status = format!("Stopped: {e}");
                    self.mv.stage = Stage::Idle;
                    self.copilot.busy = false;
                }
            }
            _ => {}
        }
    }

    fn mv_start_describe(&mut self) {
        let model = self.mv.vision.clone();
        if let Err(e) = self.copilot.budget_ok(&model) {
            self.mv.status = e;
            return;
        }
        let job = DescribeJob {
            host: self.copilot.settings.ollama_host.clone(),
            model,
            pictures: self.mv.pics.iter().map(|p| (p.pic.b64.clone(), VIEWS[p.view].to_string())).collect(),
            scale: self.mv.scale.clone(),
            request: self.mv.request.clone(),
        };
        self.mv.stage = Stage::Describing;
        self.copilot.busy = true;
        self.copilot.send_request(Request::Describe(Box::new(job)));
    }

    fn mv_start_plan(&mut self) {
        let model = self.mv.planner.clone();
        if let Err(e) = self.copilot.budget_ok(&model) {
            self.mv.status = e;
            return;
        }
        let job = PlanJob {
            host: self.copilot.settings.ollama_host.clone(),
            model,
            system: multiview::plan_system_prompt(),
            user: multiview::plan_user_prompt(&self.mv.descriptions, &self.mv.scale, &self.mv.request),
        };
        self.mv.stage = Stage::Planning;
        self.mv.status = "Planning the parts...".into();
        self.copilot.busy = true;
        self.copilot.send_request(Request::Plan(Box::new(job)));
    }

    fn mv_start_build(&mut self) {
        self.mv.build = Some(BuildState { idx: 0, graph: Graph::default(), batch: Batch::default(), built: vec![], failed: vec![] });
        self.mv.stage = Stage::Building;
        self.copilot.busy = true;
        self.mv_next_part();
    }

    /// Asks the builder for the next part, or assembles everything when done.
    fn mv_next_part(&mut self) {
        let Some(b) = &mut self.mv.build else { return };
        if b.idx >= self.mv.parts.len() {
            let b = self.mv.build.take().unwrap();
            let total = self.mv.parts.len();
            let ok = b.built.len();
            match multiview::assemble(&mut self.graph, b.built) {
                Ok(out) => {
                    self.selected = Some(out);
                    self.frame_pending = true;
                    self.net.pending_frame = true;
                    self.mv.status = format!("Built {ok} of {total} parts as subnets merged into OUT.");
                }
                Err(e) => self.mv.status = format!("Nothing to assemble: {e}"),
            }
            if !b.failed.is_empty() {
                self.mv.status += &format!(" Failed: {}", b.failed.join("; "));
            }
            self.copilot.note(Role::Note, format!("Pictures to model: {}", self.mv.status));
            self.mv.stage = Stage::Idle;
            self.copilot.busy = false;
            self.commit_undo_step();
            return;
        }
        b.graph = Graph::default();
        b.batch = Batch::default();
        let part = self.mv.parts[b.idx].clone();
        let idx = b.idx;
        let model = self.mv.builder.clone();
        if let Err(e) = self.copilot.budget_ok(&model) {
            self.mv.status = e;
            if let Some(b) = &mut self.mv.build {
                b.idx = self.mv.parts.len();
            }
            self.mv_next_part();
            return;
        }
        self.mv.status = format!("Building part {} of {}: {}...", idx + 1, self.mv.parts.len(), part.name);
        let job = ChatJob {
            host: self.copilot.settings.ollama_host.clone(),
            compact: self.copilot.compact_for(&model),
            model,
            history: vec![],
            scene: copilot::scene_summary(&Graph::default(), &|_| None),
            prompt: multiview::part_prompt(&part, &self.mv.parts),
            images: vec![],
            vision_model: None,
            fallbacks: vec![],
        };
        self.copilot.send_request(Request::Chat(Box::new(job)));
    }

    pub(super) fn multiview_window(&mut self, ctx: &egui::Context) {
        if !self.mv.open {
            return;
        }
        // default models: what the Copilot already uses
        if self.mv.builder.is_empty() {
            self.mv.builder = self.copilot.current_model().unwrap_or_default();
        }
        if self.mv.planner.is_empty() {
            self.mv.planner = self.mv.builder.clone();
        }
        if self.mv.vision.is_empty() {
            self.mv.vision = self.copilot.vision_model_name().unwrap_or_default();
        }
        let builders = self.copilot.builder_choices();
        let mut visions: Vec<String> = self.copilot.local.iter().filter(|m| m.vision).map(|m| m.name.clone()).collect();
        visions.extend(self.copilot.settings.remote_models.iter().cloned());
        let busy = self.mv.stage != Stage::Idle;
        let mut open = true;
        let (mut describe, mut plan, mut build, mut stop, mut add) = (false, false, false, false, false);
        egui::Window::new("Pictures to model").open(&mut open).default_width(720.0).default_height(620.0).show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.label(RichText::new("1. Pictures").strong());
                ui.label(RichText::new("Add 1-9 views of the same object (or drop them on the window) and tag each view.").small().weak());
                let mut remove = None;
                ui.horizontal_wrapped(|ui| {
                    for (i, p) in self.mv.pics.iter_mut().enumerate() {
                        ui.vertical(|ui| {
                            ui.add(egui::Image::new(&p.pic.tex).fit_to_exact_size(vec2(84.0, 84.0))).on_hover_text(&p.pic.name);
                            egui::ComboBox::from_id_salt(("mv_view", i)).width(84.0).selected_text(VIEWS[p.view]).show_ui(ui, |ui| {
                                for (k, v) in VIEWS.iter().enumerate() {
                                    ui.selectable_value(&mut p.view, k, *v);
                                }
                            });
                            if ui.small_button("remove").clicked() {
                                remove = Some(i);
                            }
                        });
                    }
                });
                if let Some(i) = remove {
                    self.mv.pics.remove(i);
                }
                ui.horizontal(|ui| {
                    if ui.add_enabled(!busy && self.mv.pics.len() < multiview::MAX_PICTURES, egui::Button::new("Add pictures...")).clicked() {
                        add = true;
                    }
                    ui.label("Scale");
                    ui.add(egui::TextEdit::singleline(&mut self.mv.scale).hint_text("e.g. the base is 40 cm wide").desired_width(220.0));
                });
                ui.horizontal(|ui| {
                    ui.label("What is it?");
                    ui.add(egui::TextEdit::singleline(&mut self.mv.request).hint_text("e.g. a desk lamp; keep the cable out").desired_width(420.0));
                });
                ui.separator();
                ui.label(RichText::new("Models for each step").strong());
                egui::Grid::new("mv_models").num_columns(2).show(ui, |ui| {
                    for (label, list, val) in [("Read pictures (vision)", &visions, &mut self.mv.vision), ("Plan parts", &builders, &mut self.mv.planner), ("Build parts", &builders, &mut self.mv.builder)] {
                        ui.label(label);
                        egui::ComboBox::from_id_salt(label).width(300.0).selected_text(if val.is_empty() { "(none)".to_string() } else { val.clone() }).show_ui(ui, |ui| {
                            for m in list {
                                ui.selectable_value(val, m.clone(), m);
                            }
                        });
                        ui.end_row();
                    }
                });
                let cloud = [&self.mv.vision, &self.mv.planner, &self.mv.builder].iter().any(|m| openrouter::is_remote(m));
                if cloud {
                    ui.label(RichText::new(format!("Cloud models cost money: about {} requests (one per picture, one plan, one per part); session budget ${:.2}.", self.mv.pics.len() + 1 + self.mv.parts.len().max(1), self.copilot.settings.budget_usd)).small().color(Color32::from_rgb(230, 190, 90)));
                }
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.add_enabled(!busy && !self.mv.pics.is_empty() && !self.mv.vision.is_empty(), egui::Button::new("1. Read the pictures")).clicked() {
                        describe = true;
                    }
                    if ui.add_enabled(!busy && !self.mv.descriptions.is_empty() && !self.mv.planner.is_empty(), egui::Button::new("2. Plan the parts")).clicked() {
                        plan = true;
                    }
                    if ui.add_enabled(!busy && !self.mv.parts.is_empty() && !self.mv.builder.is_empty(), egui::Button::new("3. Build")).clicked() {
                        build = true;
                    }
                    if busy {
                        ui.spinner();
                        if ui.button("Stop").clicked() {
                            stop = true;
                        }
                    }
                });
                if !self.mv.status.is_empty() {
                    ui.label(&self.mv.status);
                }
                if self.mv.cost > 0.0 {
                    ui.label(RichText::new(format!("Cost so far: ${:.4}", self.mv.cost)).small());
                }
                if !self.mv.descriptions.is_empty() {
                    ui.separator();
                    ui.label(RichText::new("Descriptions (edit before planning)").strong());
                    for (view, text) in self.mv.descriptions.iter_mut() {
                        ui.label(RichText::new(view.as_str()).small().strong());
                        ui.add(egui::TextEdit::multiline(text).desired_rows(3).desired_width(f32::INFINITY));
                    }
                }
                if !self.mv.parts.is_empty() {
                    ui.separator();
                    ui.label(RichText::new("Parts (edit before building)").strong());
                    let mut del = None;
                    egui::Grid::new("mv_parts").striped(true).num_columns(7).show(ui, |ui| {
                        for h in ["Name", "How", "Size x y z (m)", "Centre x y z (m)", "Copies", "Colour", ""] {
                            ui.label(RichText::new(h).small().strong());
                        }
                        ui.end_row();
                        for (i, p) in self.mv.parts.iter_mut().enumerate() {
                            ui.add(egui::TextEdit::singleline(&mut p.name).desired_width(80.0));
                            ui.add(egui::TextEdit::singleline(&mut p.approach).desired_width(170.0));
                            ui.horizontal(|ui| {
                                for c in p.size.iter_mut() {
                                    ui.add(DragValue::new(c).speed(0.01).max_decimals(3));
                                }
                            });
                            ui.horizontal(|ui| {
                                for c in p.position.iter_mut() {
                                    ui.add(DragValue::new(c).speed(0.01).max_decimals(3));
                                }
                            });
                            ui.add(DragValue::new(&mut p.repeat).range(1..=500));
                            ui.add(egui::TextEdit::singleline(&mut p.color).desired_width(60.0));
                            if ui.small_button("x").clicked() {
                                del = Some(i);
                            }
                            ui.end_row();
                        }
                    });
                    if let Some(i) = del {
                        self.mv.parts.remove(i);
                    }
                    if ui.small_button("Add part").clicked() {
                        self.mv.parts.push(Part { name: format!("part{}", self.mv.parts.len() + 1), ..Default::default() });
                    }
                }
            });
        });
        if add {
            if let Some(files) = rfd::FileDialog::new().add_filter("Pictures", &["png", "jpg", "jpeg"]).pick_files() {
                for f in files {
                    match std::fs::read(&f) {
                        Ok(b) => self.mv_add_picture(ctx, f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(), &b),
                        Err(e) => self.mv.status = format!("{}: {e}", f.display()),
                    }
                }
            }
        }
        if describe {
            self.mv_start_describe();
        }
        if plan {
            self.mv_start_plan();
        }
        if build {
            self.mv_start_build();
        }
        if stop {
            self.copilot.cancel();
        }
        if !open {
            self.mv.open = false;
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn first_views_follow_a_useful_order() {
        let names: Vec<&str> = (0..5).map(|i| super::VIEWS[super::default_view(i)]).collect();
        assert_eq!(names, ["Front", "Right", "Top", "Iso", "Detail"]);
    }
}
