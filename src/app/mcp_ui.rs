//! The MCP server inside the app: answers requests against the live network, shows each
//! call in the Copilot chat, and has its settings in the Copilot panel.

use super::copilot_ui::Role;
use super::App;
use crate::graph::{Cooker, Graph};
use crate::mcp;
use eframe::egui::{self, Color32, RichText};
use serde_json::{json, Value};
use std::sync::mpsc::Sender;

/// The app as an MCP host.
struct GuiHost<'a> {
    app: &'a mut App,
}

impl mcp::Host for GuiHost<'_> {
    fn graph(&mut self) -> &mut Graph {
        &mut self.app.graph
    }
    fn cooker(&mut self) -> &mut Cooker {
        &mut self.app.cooker
    }
    fn log(&mut self, text: &str) {
        self.app.copilot.entries.push(super::copilot_ui::ChatEntry { role: Role::Note, text: text.to_string(), log: vec![], meta: String::new() });
    }
    fn save(&mut self, path: Option<&str>) -> Result<String, String> {
        let p = match (path, &self.app.path) {
            (Some(p), _) => std::path::PathBuf::from(p),
            (None, Some(p)) => p.clone(),
            (None, None) => return Err("the network has no file yet: pass `path`".into()),
        };
        let root = self.app.root_graph();
        crate::document::save(&p, &root)?;
        self.app.saved_snapshot = crate::document::to_json(&root);
        self.app.path = Some(p.clone());
        Ok(format!("saved {}", p.display()))
    }
    fn can_screenshot(&self) -> bool {
        true
    }
    fn app_actions(&mut self, actions: Vec<crate::copilot::AppAction>) {
        use crate::copilot::AppAction;
        for a in actions {
            match a {
                AppAction::Frame => self.app.frame_pending = true,
                AppAction::Undo => self.app.undo(),
                AppAction::Redo => self.app.redo(),
                AppAction::SetFrame(f) => self.app.set_frame(f),
                AppAction::Play => self.app.play.playing = true,
                AppAction::Stop => self.app.play.playing = false,
            }
        }
    }
}

/// A screenshot request waiting for the next captured frame.
pub struct PendingShot {
    pub id: Value,
    pub reply: Sender<Option<String>>,
}

impl App {
    pub(super) fn start_mcp(&mut self, ctx: &egui::Context) {
        self.mcp = None;
        let s = &mut self.copilot.settings;
        if s.mcp_token.is_empty() {
            s.mcp_token = crate::mcp_http::new_token();
            let _ = s.save();
        }
        let c = ctx.clone();
        match crate::mcp_http::start(s.mcp_port, s.mcp_token.clone(), move || c.request_repaint()) {
            Ok(srv) => {
                self.mcp_status = format!("Listening on http://127.0.0.1:{}/mcp", srv.port);
                self.mcp = Some(srv);
            }
            Err(e) => self.mcp_status = e,
        }
    }

    /// Answers queued MCP requests (each tool call is applied like a Copilot answer).
    pub(super) fn poll_mcp(&mut self, ctx: &egui::Context) {
        let jobs: Vec<crate::mcp_http::Job> = match &self.mcp {
            Some(s) => s.jobs.try_iter().collect(),
            None => return,
        };
        for job in jobs {
            let msg: Option<Value> = serde_json::from_str(&job.body).ok();
            let is_shot = msg.as_ref().is_some_and(|m| m["method"] == "tools/call" && m["params"]["name"] == "screenshot");
            if is_shot {
                let id = msg.as_ref().and_then(|m| m.get("id").cloned()).unwrap_or(Value::Null);
                if self.flip.is_some() {
                    let _ = job.reply.send(Some(json!({"jsonrpc": "2.0", "id": id, "result": {"content": [{"type": "text", "text": "busy recording a flipbook"}], "isError": true}}).to_string()));
                } else {
                    self.mcp_shots.push(PendingShot { id, reply: job.reply });
                    ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
                }
                continue;
            }
            let reply = mcp::handle_text(&mut GuiHost { app: self }, &job.body);
            let _ = job.reply.send(reply);
        }
        // finish screenshot requests from the captured frame
        if !self.mcp_shots.is_empty() && self.flip.is_none() {
            let shot = ctx.input(|i| {
                i.events.iter().find_map(|e| match e {
                    egui::Event::Screenshot { image, .. } => Some(image.clone()),
                    _ => None,
                })
            });
            if let Some(img) = shot {
                let ppp = ctx.pixels_per_point();
                let r = self.viewport_rect;
                let crop = super::timeline::crop(&img, (r.left() * ppp) as usize, (r.top() * ppp) as usize, (r.width() * ppp) as usize, (r.height() * ppp) as usize);
                let mut png = std::io::Cursor::new(Vec::new());
                let result = match crop.write_to(&mut png, image::ImageFormat::Png) {
                    Ok(()) => {
                        use base64::Engine;
                        let data = base64::engine::general_purpose::STANDARD.encode(png.into_inner());
                        json!({"content": [{"type": "image", "data": data, "mimeType": "image/png"}]})
                    }
                    Err(e) => json!({"content": [{"type": "text", "text": format!("could not encode the image: {e}")}], "isError": true}),
                };
                for p in self.mcp_shots.drain(..) {
                    let _ = p.reply.send(Some(json!({"jsonrpc": "2.0", "id": p.id, "result": result.clone()}).to_string()));
                }
                self.copilot.note(Role::Note, "MCP: sent a screenshot of the viewport");
            } else {
                ctx.request_repaint();
            }
        }
    }

    pub(super) fn mcp_settings_ui(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("MCP server (let other agents use ProcForge)").strong());
        let mut enabled = self.copilot.settings.mcp_enabled;
        let mut restart = false;
        ui.horizontal(|ui| {
            if ui.checkbox(&mut enabled, "Enabled").on_hover_text("Listens on 127.0.0.1 only; every request needs the token").changed() {
                restart = true;
            }
            ui.label("port");
            let mut port = self.copilot.settings.mcp_port;
            if ui.add(egui::DragValue::new(&mut port).range(1024..=65535)).changed() {
                self.copilot.settings.mcp_port = port;
                restart = enabled;
            }
        });
        if restart {
            self.copilot.settings.mcp_enabled = enabled;
            let _ = self.copilot.settings.save();
            if enabled {
                self.start_mcp(ui.ctx());
            } else {
                self.mcp = None;
                self.mcp_status = "Off".into();
            }
        }
        if self.copilot.settings.mcp_enabled {
            let col = if self.mcp.is_some() { Color32::from_rgb(120, 200, 120) } else { Color32::from_rgb(240, 110, 100) };
            ui.colored_label(col, &self.mcp_status);
            let port = self.mcp.as_ref().map_or(self.copilot.settings.mcp_port, |s| s.port);
            let token = self.copilot.settings.mcp_token.clone();
            ui.horizontal(|ui| {
                if ui.button("Copy Claude Code command").on_hover_text("claude mcp add ... (includes the token)").clicked() {
                    ui.ctx().copy_text(format!("claude mcp add --transport http procforge http://127.0.0.1:{port}/mcp --header \"Authorization: Bearer {token}\""));
                    self.status = "Copied the command to add ProcForge to Claude Code".into();
                }
                if ui.button("New token").on_hover_text("Clients using the old token stop working").clicked() {
                    self.copilot.settings.mcp_token = crate::mcp_http::new_token();
                    let _ = self.copilot.settings.save();
                    self.start_mcp(ui.ctx());
                }
            });
        }
        ui.label(RichText::new("Headless: procforge --mcp-stdio <network.procforge>").small().weak());
    }
}
