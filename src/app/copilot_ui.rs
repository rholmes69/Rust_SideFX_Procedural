//! The AI Copilot side panel: model picker, settings, chat with a per-command log,
//! picture attachments, and the glue that applies streamed commands to the network.

use super::App;
use crate::copilot::{self, AppAction, Batch, Level, LogLine};
use crate::llm::{self, ChatJob, ChatMsg, Event, LocalModel, Request};
use crate::openrouter::{self, ModelInfo};
use crate::settings::Settings;
use eframe::egui::{self, vec2, Color32, Id, Key, Modifiers, RichText};

pub const MAX_PICTURES: usize = 9;

#[derive(Clone, Copy, PartialEq)]
pub enum Role {
    User,
    Assistant,
    Note,
    Error,
}

pub struct ChatEntry {
    pub role: Role,
    pub text: String,
    pub log: Vec<LogLine>,
    pub meta: String,
}

pub struct Picture {
    pub name: String,
    pub b64: String,
    pub tex: egui::TextureHandle,
}

pub struct CopilotState {
    pub open: bool,
    pub settings: Settings,
    client: Option<llm::Client>,
    pub local: Vec<LocalModel>,
    pub models_status: String,
    catalog: Vec<ModelInfo>,
    catalog_status: String,
    catalog_open: bool,
    catalog_filter: String,
    key_status: Option<Result<String, String>>,
    show_settings: bool,
    pub input: String,
    pub entries: Vec<ChatEntry>,
    history: Vec<ChatMsg>,
    pub busy: bool,
    batch: Batch,
    /// 0 = first answer, 1 = the one correction round after a failed check.
    fix_round: u32,
    pub pictures: Vec<Picture>,
    /// `--copilot "<prompt>"`: sent once a model is known.
    pub pending_auto: Option<String>,
    scroll_to_end: bool,
}

impl CopilotState {
    pub fn new(ctx: &egui::Context) -> Self {
        let settings = Settings::load();
        openrouter::set_key(&settings.openrouter_key);
        let c = ctx.clone();
        let client = llm::Client::new(move || c.request_repaint());
        client.send(Request::ListModels(settings.ollama_host.clone()));
        Self {
            open: settings.copilot_open,
            settings,
            client: Some(client),
            local: vec![],
            models_status: "looking for Ollama models...".into(),
            catalog: vec![],
            catalog_status: String::new(),
            catalog_open: false,
            catalog_filter: String::new(),
            key_status: None,
            show_settings: false,
            input: String::new(),
            entries: vec![],
            history: vec![],
            busy: false,
            batch: Batch::default(),
            fix_round: 0,
            pictures: vec![],
            pending_auto: None,
            scroll_to_end: false,
        }
    }

    fn send(&self, r: Request) {
        if let Some(c) = &self.client {
            c.send(r);
        }
    }

    fn save_settings(&mut self) {
        if let Err(e) = self.settings.save() {
            self.note(Role::Error, e);
        }
    }

    fn note(&mut self, role: Role, text: impl Into<String>) {
        self.entries.push(ChatEntry { role, text: text.into(), log: vec![], meta: String::new() });
        self.scroll_to_end = true;
    }

    /// Builder choices: local builders (best first) then the user's cloud models.
    pub fn builder_choices(&self) -> Vec<String> {
        let mut v = llm::rank_builders(&self.local);
        v.extend(self.settings.remote_models.iter().cloned());
        v
    }

    /// The model to use: the saved choice if still available, else the best local one.
    pub fn current_model(&self) -> Option<String> {
        let choices = self.builder_choices();
        if !self.settings.model.is_empty() && (choices.contains(&self.settings.model) || openrouter::is_remote(&self.settings.model)) {
            return Some(self.settings.model.clone());
        }
        llm::rank_builders(&self.local).into_iter().next()
    }

    fn vision_model(&self) -> Option<String> {
        if !self.settings.vision_model.is_empty() {
            return Some(self.settings.vision_model.clone());
        }
        llm::pick_vision(&self.local)
    }
}

fn label(m: &str, local: &[LocalModel]) -> String {
    if let Some(id) = m.strip_prefix(openrouter::PREFIX) {
        return format!("{id}  (cloud)");
    }
    match local.iter().find(|x| x.name == m) {
        Some(x) if x.size > 0 => format!("{m}  ({:.1} GB)", x.size as f64 / 1e9),
        _ => m.to_string(),
    }
}

impl App {
    /// Handles worker events (every frame, even with the panel closed).
    pub(super) fn poll_copilot(&mut self) {
        let events: Vec<Event> = match &self.copilot.client {
            Some(c) => c.rx.try_iter().collect(),
            None => return,
        };
        for ev in events {
            match ev {
                Event::Models(Ok(ms)) => {
                    let n = ms.iter().filter(|m| m.completion).count();
                    self.copilot.models_status = if n == 0 {
                        format!("Ollama has no chat models; run `ollama pull {}` or add a cloud model", llm::RECOMMENDED_MODEL)
                    } else {
                        format!("{n} local models")
                    };
                    self.copilot.local = ms;
                }
                Event::Models(Err(e)) => {
                    self.copilot.local.clear();
                    self.copilot.models_status = e;
                }
                Event::RemoteModels(r) => match r {
                    Ok(c) => {
                        self.copilot.catalog_status = format!("{} models", c.len());
                        self.copilot.catalog = c;
                    }
                    Err(e) => self.copilot.catalog_status = e,
                },
                Event::Key(r) => self.copilot.key_status = Some(r),
                Event::Note(n) => self.copilot.note(Role::Note, n),
                Event::Described { index, text } => match text {
                    Ok(t) => self.copilot.note(Role::Note, format!("Picture {}: {t}", index + 1)),
                    Err(e) => self.copilot.note(Role::Error, format!("Picture {}: {e}", index + 1)),
                },
                Event::Delta { reply, commands } => {
                    self.set_reply(reply);
                    self.apply_ai_commands(&commands);
                }
                Event::Done { reply, commands, secs, usage, model } => {
                    if !reply.is_empty() {
                        self.set_reply(reply);
                    }
                    self.apply_ai_commands(&commands);
                    let mut meta = format!("{} · {secs:.1} s", openrouter::model_id(&model));
                    if let Some(u) = usage {
                        meta += &format!(" · {} in / {} out tokens", u.prompt_tokens, u.completion_tokens);
                        if let Some(c) = u.cost {
                            meta += &format!(" · ${c:.4}");
                        }
                    }
                    if let Some(e) = self.copilot.entries.iter_mut().rev().find(|e| e.role == Role::Assistant) {
                        e.meta = meta;
                        // remember the exchange (compactly) for follow-up requests
                        let summary = format!("{} [{} commands]", e.text, e.log.len());
                        self.copilot.history.push(ChatMsg { role: "assistant".into(), content: summary });
                    }
                    self.finish_ai_answer();
                }
                Event::Error(e) => {
                    self.copilot.note(Role::Error, e);
                    self.copilot.busy = false;
                    self.end_ai_batch();
                }
            }
        }
    }

    fn set_reply(&mut self, reply: String) {
        if let Some(e) = self.copilot.entries.last_mut().filter(|e| e.role == Role::Assistant) {
            e.text = reply;
        }
        self.copilot.scroll_to_end = true;
    }

    fn apply_ai_commands(&mut self, cmds: &[copilot::Command]) {
        for c in cmds {
            let log = copilot::apply(&mut self.graph, &mut self.copilot.batch, c);
            if let Some(e) = self.copilot.entries.iter_mut().rev().find(|e| e.role == Role::Assistant) {
                e.log.extend(log);
            }
        }
        if !cmds.is_empty() {
            self.copilot.scroll_to_end = true;
        }
    }

    /// Checks the result; sends one correction round if something is broken.
    fn finish_ai_answer(&mut self) {
        copilot::finish_batch(&mut self.graph, &self.copilot.batch);
        let problems = self.check_network();
        if !problems.is_empty() && self.copilot.fix_round == 0 && self.copilot.current_model().is_some() {
            self.copilot.fix_round = 1;
            let text = format!(
                "The network you built has problems:\n- {}\nFix them with more commands (edit or rewire the existing nodes; don't rebuild everything).",
                problems.join("\n- ")
            );
            self.copilot.note(Role::Note, format!("Checking found {} problem(s); asking for a fix...", problems.len()));
            self.copilot.entries.push(ChatEntry { role: Role::Assistant, text: String::new(), log: vec![], meta: String::new() });
            self.start_job(text, vec![]);
            return;
        }
        if !problems.is_empty() {
            self.copilot.note(Role::Error, format!("Still broken: {}", problems.join("; ")));
        }
        self.copilot.busy = false;
        self.end_ai_batch();
    }

    /// Problems worth sending back: cook errors on the display chain and on touched nodes.
    pub(super) fn check_network(&mut self) -> Vec<String> {
        let mut out = vec![];
        let Some(d) = self.graph.display else {
            if !self.graph.nodes.is_empty() {
                out.push("no node has the display flag".into());
            }
            return out;
        };
        let _ = self.cooker.cook(&self.graph, d);
        let mut ids: Vec<u64> = self.copilot.batch.touched.clone();
        ids.push(d);
        ids.sort();
        ids.dedup();
        for id in ids {
            let Some(n) = self.graph.node(id) else { continue };
            if self.cooker.status(id).is_none() {
                let _ = self.cooker.cook(&self.graph, id);
            }
            if let Some(Err(e)) = self.cooker.status(id) {
                // report root causes, not "input has an error" echoes
                if !e.contains("has an error") {
                    out.push(format!("{} ({}): {e}", n.name, n.kind.type_name()));
                }
            }
        }
        if out.is_empty() {
            if let Some(Ok(g)) = self.cooker.status(d) {
                if g.points.is_empty() {
                    out.push("the displayed node produces no geometry".into());
                }
            }
        }
        out
    }

    /// Ends an AI batch: one undo step for everything, then app-level actions.
    fn end_ai_batch(&mut self) {
        self.cooker.prune(&self.graph);
        if self.selected.is_some_and(|s| self.graph.node(s).is_none()) {
            self.selected = self.graph.display;
        }
        let actions = std::mem::take(&mut self.copilot.batch.app);
        self.commit_undo_step();
        for a in actions {
            match a {
                AppAction::Frame => self.frame_pending = true,
                AppAction::Undo => self.undo(),
                AppAction::Redo => self.redo(),
            }
        }
        // a freshly built model: show all of it
        if self.copilot.batch.names.len() > 2 {
            self.frame_pending = true;
        }
    }

    pub(super) fn send_copilot(&mut self, prompt: String) {
        let prompt = prompt.trim().to_string();
        if prompt.is_empty() || self.copilot.busy {
            return;
        }
        self.copilot.entries.push(ChatEntry { role: Role::User, text: prompt.clone(), log: vec![], meta: String::new() });
        self.copilot.scroll_to_end = true;
        // instant rules for simple requests (no model, works offline)
        if self.copilot.pictures.is_empty() {
            if let Some(cmds) = copilot::parse_simple(&prompt) {
                self.copilot.batch = Batch { selected: self.selected, ..Default::default() };
                self.copilot.entries.push(ChatEntry { role: Role::Assistant, text: "Done.".into(), log: vec![], meta: "instant (no model)".into() });
                self.apply_ai_commands(&cmds);
                copilot::finish_batch(&mut self.graph, &self.copilot.batch);
                self.end_ai_batch();
                return;
            }
        }
        if self.copilot.current_model().is_none() {
            self.copilot.note(Role::Error, format!("No model available. Start Ollama and `ollama pull {}`, or add an OpenRouter key and a cloud model in the settings.", llm::RECOMMENDED_MODEL));
            return;
        }
        self.copilot.history.push(ChatMsg { role: "user".into(), content: prompt.clone() });
        self.copilot.batch = Batch { selected: self.selected, ..Default::default() };
        self.copilot.fix_round = 0;
        self.copilot.entries.push(ChatEntry { role: Role::Assistant, text: String::new(), log: vec![], meta: String::new() });
        let pictures: Vec<String> = self.copilot.pictures.drain(..).map(|p| p.b64).collect();
        self.start_job(prompt, pictures);
    }

    fn start_job(&mut self, prompt: String, images: Vec<String>) {
        let Some(model) = self.copilot.current_model() else { return };
        // describe the network as it is now, with cook results
        let d = self.graph.display;
        if let Some(d) = d {
            let _ = self.cooker.cook(&self.graph, d);
        }
        let cooker = &self.cooker;
        let scene = copilot::scene_summary(&self.graph, &|id| {
            cooker.status(id).map(|r| match r {
                Ok(g) => {
                    let b = g.bounds().map(|(a, b)| format!(", bounds min {:.2?} max {:.2?}", a.to_array(), b.to_array())).unwrap_or_default();
                    Ok(format!("{} points, {} polygons{b}", g.points.len(), g.polygon_count()))
                }
                Err(e) => Err(e.clone()),
            })
        });
        let history: Vec<ChatMsg> = self.copilot.history.iter().rev().skip(1).take(8).rev().cloned().collect();
        let fallbacks = llm::smaller_builders(&self.copilot.local, &model);
        let job = ChatJob {
            host: self.copilot.settings.ollama_host.clone(),
            model,
            history,
            scene,
            prompt,
            vision_model: if images.is_empty() { None } else { self.copilot.vision_model() },
            images,
            fallbacks,
        };
        self.copilot.busy = true;
        self.copilot.send(Request::Chat(Box::new(job)));
    }

    fn add_picture(&mut self, ctx: &egui::Context, name: String, bytes: &[u8]) {
        if self.copilot.pictures.len() >= MAX_PICTURES {
            self.copilot.note(Role::Error, format!("At most {MAX_PICTURES} pictures per request."));
            return;
        }
        let b64 = match llm::prepare_image(bytes) {
            Ok(b) => b,
            Err(e) => {
                self.copilot.note(Role::Error, format!("{name}: {e}"));
                return;
            }
        };
        let Ok(img) = image::load_from_memory(bytes) else { return };
        let thumb = img.thumbnail(96, 96).to_rgba8();
        let ci = egui::ColorImage::from_rgba_unmultiplied([thumb.width() as usize, thumb.height() as usize], thumb.as_raw());
        let tex = ctx.load_texture(format!("pic-{name}-{}", self.copilot.pictures.len()), ci, Default::default());
        self.copilot.pictures.push(Picture { name, b64, tex });
    }

    /// Accepts pictures dropped anywhere on the window while the Copilot is open.
    pub(super) fn copilot_drops(&mut self, ctx: &egui::Context) {
        if !self.copilot.open {
            return;
        }
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        for f in dropped {
            let is_picture = f.path.as_ref().and_then(|p| p.extension()).map(|e| e.to_string_lossy().to_ascii_lowercase()).is_none_or(|e| matches!(e.as_str(), "png" | "jpg" | "jpeg"));
            if !is_picture {
                continue; // networks and other files are handled elsewhere
            }
            let bytes = match (&f.bytes, &f.path) {
                (Some(b), _) => b.to_vec(),
                (None, Some(p)) => match std::fs::read(p) {
                    Ok(b) => b,
                    Err(e) => {
                        self.copilot.note(Role::Error, format!("{}: {e}", p.display()));
                        continue;
                    }
                },
                _ => continue,
            };
            let name = f.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or(f.name.clone());
            self.add_picture(ctx, name, &bytes);
        }
    }

    pub(super) fn copilot_panel(&mut self, ctx: &egui::Context) {
        if !self.copilot.open {
            return;
        }
        egui::SidePanel::left("copilot").resizable(true).default_width(360.0).min_width(280.0).show(ctx, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("AI Copilot").heading().strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.toggle_value(&mut self.copilot.show_settings, "Settings");
                });
            });
            self.model_picker(ui);
            if self.copilot.show_settings {
                ui.separator();
                self.settings_ui(ui);
            }
            ui.separator();
            egui::TopBottomPanel::bottom("copilot_input").show_separator_line(false).show_inside(ui, |ui| self.input_ui(ui));
            egui::CentralPanel::default().frame(egui::Frame::NONE).show_inside(ui, |ui| self.chat_ui(ui));
        });
    }

    fn model_picker(&mut self, ui: &mut egui::Ui) {
        let choices = self.copilot.builder_choices();
        let current = self.copilot.current_model();
        let mut picked: Option<String> = None;
        ui.horizontal(|ui| {
            ui.label("Model");
            let text = current.as_deref().map(|m| label(m, &self.copilot.local)).unwrap_or_else(|| "(none available)".into());
            egui::ComboBox::from_id_salt("copilot_model").width(220.0).selected_text(text).show_ui(ui, |ui| {
                for m in &choices {
                    if ui.selectable_label(current.as_deref() == Some(m), label(m, &self.copilot.local)).clicked() {
                        picked = Some(m.clone());
                    }
                }
                if choices.is_empty() {
                    ui.label("No models yet");
                }
            });
            if ui.small_button("Refresh").on_hover_text("Ask Ollama for its models again").clicked() {
                self.copilot.send(Request::ListModels(self.copilot.settings.ollama_host.clone()));
                self.copilot.models_status = "looking for Ollama models...".into();
            }
        });
        if let Some(m) = picked {
            self.copilot.settings.model = m;
            self.copilot.save_settings();
        }
        ui.label(RichText::new(&self.copilot.models_status).small().weak());
    }

    fn settings_ui(&mut self, ui: &mut egui::Ui) {
        let s = &mut self.copilot.settings;
        egui::Grid::new("copilot_settings").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
            ui.label("Ollama host");
            ui.add(egui::TextEdit::singleline(&mut s.ollama_host).desired_width(200.0));
            ui.end_row();
            ui.label("Vision model");
            let vis_text = if s.vision_model.is_empty() { "automatic".to_string() } else { s.vision_model.clone() };
            let mut vchoices: Vec<String> = self.copilot.local.iter().filter(|m| m.vision).map(|m| m.name.clone()).collect();
            vchoices.extend(s.remote_models.iter().filter(|m| self.copilot.catalog.iter().any(|c| c.vision && format!("{}{}", openrouter::PREFIX, c.id) == **m)).cloned());
            egui::ComboBox::from_id_salt("vision_model").width(200.0).selected_text(vis_text).show_ui(ui, |ui| {
                ui.selectable_value(&mut s.vision_model, String::new(), "automatic");
                for m in vchoices {
                    ui.selectable_value(&mut s.vision_model, m.clone(), m);
                }
            });
            ui.end_row();
            ui.label("OpenRouter key");
            ui.add(egui::TextEdit::singleline(&mut s.openrouter_key).password(true).desired_width(200.0).hint_text("sk-or-..."));
            ui.end_row();
        });
        ui.horizontal(|ui| {
            if ui.button("Save").clicked() {
                openrouter::set_key(&self.copilot.settings.openrouter_key);
                self.copilot.save_settings();
                self.copilot.send(Request::ListModels(self.copilot.settings.ollama_host.clone()));
                self.status = "Copilot settings saved".into();
            }
            if ui.button("Test key").clicked() {
                openrouter::set_key(&self.copilot.settings.openrouter_key);
                self.copilot.key_status = None;
                self.copilot.send(Request::CheckKey);
            }
            if ui.button(if self.copilot.catalog_open { "Hide cloud models" } else { "Browse cloud models" }).clicked() {
                self.copilot.catalog_open = !self.copilot.catalog_open;
                if self.copilot.catalog.is_empty() {
                    self.copilot.catalog_status = "loading...".into();
                    self.copilot.send(Request::RemoteModels);
                }
            }
        });
        match &self.copilot.key_status {
            Some(Ok(t)) => {
                ui.colored_label(Color32::from_rgb(120, 200, 120), t);
            }
            Some(Err(e)) => {
                ui.colored_label(Color32::from_rgb(240, 110, 100), e);
            }
            None => {}
        }
        ui.label(RichText::new(format!("Get a key at {}. It is stored only in {}.", openrouter::KEYS_URL, crate::settings::path().display())).small().weak());
        if self.copilot.catalog_open {
            ui.horizontal(|ui| {
                ui.label("Filter");
                ui.text_edit_singleline(&mut self.copilot.catalog_filter);
            });
            ui.label(RichText::new(&self.copilot.catalog_status).small().weak());
            let f = self.copilot.catalog_filter.to_ascii_lowercase();
            let mut toggle: Option<String> = None;
            egui::ScrollArea::vertical().id_salt("catalog").max_height(200.0).show(ui, |ui| {
                let mut list: Vec<&ModelInfo> = self.copilot.catalog.iter().filter(|m| f.is_empty() || m.id.to_ascii_lowercase().contains(&f) || m.name.to_ascii_lowercase().contains(&f)).collect();
                // suggested models first
                list.sort_by_key(|m| !openrouter::SUGGESTED.contains(&m.id.as_str()));
                for m in list.into_iter().take(200) {
                    let full = format!("{}{}", openrouter::PREFIX, m.id);
                    let have = self.copilot.settings.remote_models.contains(&full);
                    ui.horizontal(|ui| {
                        if ui.small_button(if have { "Remove" } else { "Add" }).clicked() {
                            toggle = Some(full.clone());
                        }
                        let price = if m.price_in == 0.0 && m.price_out == 0.0 { "free".to_string() } else { format!("${:.2}/${:.2} per M", m.price_in, m.price_out) };
                        ui.label(RichText::new(format!("{}  {price}{}", m.id, if m.vision { "  [vision]" } else { "" })).small());
                    });
                }
            });
            if let Some(t) = toggle {
                let rm = &mut self.copilot.settings.remote_models;
                if let Some(i) = rm.iter().position(|x| *x == t) {
                    rm.remove(i);
                } else {
                    rm.push(t);
                }
                self.copilot.save_settings();
            }
        }
    }

    fn chat_ui(&mut self, ui: &mut egui::Ui) {
        let scroll = std::mem::take(&mut self.copilot.scroll_to_end);
        egui::ScrollArea::vertical().id_salt("copilot_chat").auto_shrink([false, false]).stick_to_bottom(true).show(ui, |ui| {
            if self.copilot.entries.is_empty() {
                ui.label(RichText::new("Describe what to build or change, for example:").weak());
                for ex in ["a table with four legs and a red top", "scatter 50 small rocks on a bumpy terrain", "make the tower twist more", "make it blue"] {
                    if ui.link(ex).clicked() {
                        self.copilot.input = ex.to_string();
                    }
                }
                ui.add_space(6.0);
                ui.label(RichText::new("Drop up to 9 pictures here to build from them.").weak().small());
            }
            for e in &self.copilot.entries {
                let (who, col) = match e.role {
                    Role::User => ("You", Color32::from_rgb(150, 190, 255)),
                    Role::Assistant => ("Copilot", Color32::from_rgb(140, 220, 160)),
                    Role::Note => ("", Color32::from_gray(150)),
                    Role::Error => ("Error", Color32::from_rgb(240, 110, 100)),
                };
                ui.add_space(4.0);
                if !who.is_empty() {
                    ui.label(RichText::new(who).strong().color(col));
                }
                let text = if e.role == Role::Assistant && e.text.is_empty() && e.log.is_empty() { "thinking..." } else { e.text.as_str() };
                match e.role {
                    Role::Note => {
                        ui.label(RichText::new(text).italics().color(col));
                    }
                    Role::Error => {
                        ui.colored_label(col, text);
                    }
                    _ => {
                        ui.label(text);
                    }
                }
                for l in &e.log {
                    let (tag, c) = match l.level {
                        Level::Ok => ("ok", Color32::from_rgb(120, 200, 120)),
                        Level::Warn => ("warning", Color32::from_rgb(230, 190, 90)),
                        Level::Error => ("error", Color32::from_rgb(240, 110, 100)),
                    };
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(tag).small().color(c));
                        ui.label(RichText::new(&l.text).small());
                    });
                }
                if !e.meta.is_empty() {
                    ui.label(RichText::new(&e.meta).small().weak());
                }
            }
            if scroll {
                ui.scroll_to_cursor(Some(egui::Align::BOTTOM));
            }
        });
    }

    fn input_ui(&mut self, ui: &mut egui::Ui) {
        // picture strip
        if !self.copilot.pictures.is_empty() {
            let mut remove = None;
            ui.horizontal_wrapped(|ui| {
                for (i, p) in self.copilot.pictures.iter().enumerate() {
                    ui.vertical(|ui| {
                        ui.add(egui::Image::new(&p.tex).fit_to_exact_size(vec2(56.0, 56.0))).on_hover_text(&p.name);
                        if ui.small_button("remove").clicked() {
                            remove = Some(i);
                        }
                    });
                }
            });
            if let Some(i) = remove {
                self.copilot.pictures.remove(i);
            }
        }
        let id = Id::new("copilot_input_text");
        let focused = ui.memory(|m| m.has_focus(id));
        let enter = focused && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
        ui.add(
            egui::TextEdit::multiline(&mut self.copilot.input)
                .id(id)
                .desired_rows(3)
                .desired_width(f32::INFINITY)
                .hint_text("Ask the Copilot... (Enter sends, Shift+Enter new line)"),
        );
        ui.horizontal(|ui| {
            let busy = self.copilot.busy;
            if busy {
                ui.spinner();
                if ui.button("Stop").clicked() {
                    if let Some(c) = &self.copilot.client {
                        c.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                }
            } else if ui.add_enabled(!self.copilot.input.trim().is_empty(), egui::Button::new("Send")).clicked() || enter {
                let p = std::mem::take(&mut self.copilot.input);
                self.send_copilot(p);
            }
            if ui.add_enabled(!busy && self.copilot.pictures.len() < MAX_PICTURES, egui::Button::new("Pictures...")).on_hover_text("Attach 1-9 pictures (or drop them on the window)").clicked() {
                if let Some(files) = rfd::FileDialog::new().add_filter("Pictures", &["png", "jpg", "jpeg"]).pick_files() {
                    let ctx = ui.ctx().clone();
                    for f in files {
                        match std::fs::read(&f) {
                            Ok(b) => self.add_picture(&ctx, f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(), &b),
                            Err(e) => self.copilot.note(Role::Error, format!("{}: {e}", f.display())),
                        }
                    }
                }
            }
            if ui.add_enabled(!busy && !self.copilot.entries.is_empty(), egui::Button::new("Clear chat")).clicked() {
                self.copilot.entries.clear();
                self.copilot.history.clear();
            }
        });
        ui.add_space(4.0);
    }

    /// Sends the `--copilot` prompt once a model is known.
    pub(super) fn run_pending_copilot(&mut self) {
        if self.copilot.busy || self.copilot.pending_auto.is_none() {
            return;
        }
        let model_known = self.copilot.current_model().is_some();
        let gave_up = !self.copilot.models_status.starts_with("looking");
        if model_known || gave_up {
            let p = self.copilot.pending_auto.take().unwrap();
            self.copilot.open = true;
            self.send_copilot(p);
        }
    }
}
