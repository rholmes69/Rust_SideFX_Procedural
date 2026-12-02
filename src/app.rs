//! Main window: menu bar, viewport (centre), parameters + network editor (right),
//! status bar, undo/redo and file handling.

mod copilot_ui;
mod mcp_ui;
mod multiview_ui;
mod network;
mod params;
mod sheet;
mod subnet;
mod timeline;
mod viewport;

use crate::autosave;
use crate::camera::Camera;
use crate::document;
use crate::examples;
use crate::geo::Geo;
use crate::graph::{Cooker, CookResult, Graph, NodeId};
use crate::io;
use crate::render::{RenderMesh, Renderer};
use eframe::egui::{self, Key, KeyboardShortcut, Modifiers};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

pub use network::{NetView, TabMenu};

const MAX_UNDO: usize = 200;

pub struct App {
    pub(crate) graph: Graph,
    cooker: Cooker,
    path: Option<PathBuf>,
    /// Graph JSON at the last save / load / new.
    saved_snapshot: String,
    undo: Vec<String>,
    redo: Vec<String>,
    /// Graph JSON at the end of the last settled frame.
    snapshot: String,
    selected: Option<NodeId>,
    name_edit: (Option<NodeId>, String),

    cam: Camera,
    renderer: Arc<Mutex<Renderer>>,
    render_cache: Option<(Arc<Geo>, Arc<RenderMesh>)>,
    show_wire: bool,
    show_points: bool,
    show_grid: bool,
    frame_pending: bool,

    net: NetView,
    sheet: sheet::SheetState,
    /// Copied parameter reference for Paste reference.
    param_clip: Option<String>,
    play: timeline::Playback,
    flip: Option<timeline::Flipbook>,
    /// Where the 3D view was drawn last frame (for flipbook captures).
    viewport_rect: egui::Rect,
    quit_after_flip: bool,
    /// Networks above the subnet being edited (empty at the root).
    levels: Vec<subnet::Level>,
    mcp: Option<crate::mcp_http::Server>,
    mcp_status: String,
    mcp_shots: Vec<mcp_ui::PendingShot>,
    mv: multiview_ui::MultiView,
    /// Size of the network editor last frame.
    net_size: egui::Vec2,
    wire_from: Option<NodeId>,
    tab_menu: Option<TabMenu>,

    status: String,
    last_cook_ms: f32,
    title: String,

    copilot: copilot_ui::CopilotState,

    autosave: Option<autosave::Session>,
    /// Autosaves left by sessions that crashed, offered at startup.
    recovery: Vec<autosave::Recovery>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, path: Option<PathBuf>, copilot_prompt: Option<String>, copilot_model: Option<String>, flipbook: Option<PathBuf>) -> Self {
        let gl = cc.gl.as_ref().expect("ProcForge requires the glow (OpenGL) renderer");
        cc.egui_ctx.set_visuals(egui::Visuals::dark());
        let renderer = Arc::new(Mutex::new(Renderer::new(gl)));
        let graph = examples::scattered_spheres();
        let snap = document::to_json(&graph);
        let mut app = Self {
            graph,
            cooker: Cooker::default(),
            path: None,
            saved_snapshot: snap.clone(),
            undo: Vec::new(),
            redo: Vec::new(),
            snapshot: snap,
            selected: None,
            name_edit: (None, String::new()),
            cam: Camera::default(),
            renderer,
            render_cache: None,
            show_wire: false,
            show_points: false,
            show_grid: true,
            frame_pending: true,
            net: NetView::default(),
            sheet: sheet::SheetState::default(),
            param_clip: None,
            play: timeline::Playback::default(),
            flip: None,
            viewport_rect: egui::Rect::NOTHING,
            quit_after_flip: false,
            levels: Vec::new(),
            mcp: None,
            mcp_status: "Off".into(),
            mcp_shots: Vec::new(),
            mv: multiview_ui::MultiView::default(),
            net_size: egui::vec2(500.0, 400.0),
            wire_from: None,
            tab_menu: None,
            status: "Welcome to ProcForge. Press Tab over the network to add nodes.".into(),
            last_cook_ms: 0.0,
            title: String::new(),
            copilot: copilot_ui::CopilotState::new(&cc.egui_ctx),
            autosave: None,
            recovery: Vec::new(),
        };
        if app.copilot.settings.mcp_enabled {
            app.start_mcp(&cc.egui_ctx);
        }
        let dir = autosave::default_dir();
        app.recovery = autosave::find_recoverable(&dir, std::process::id());
        app.autosave = autosave::Session::start(dir).ok();
        if let Some(m) = copilot_model {
            app.copilot.settings.model = m;
        }
        app.copilot.pending_auto = copilot_prompt;
        app.selected = app.graph.display;
        if let Some(p) = path {
            app.open_path(p);
        }
        // --flipbook <dir>: record the frame range, then quit
        if let Some(dir) = flipbook {
            let _ = std::fs::create_dir_all(&dir);
            app.start_flipbook(dir);
            app.quit_after_flip = true;
        }
        app
    }

    // ---------- document ----------

    fn is_dirty(&self) -> bool {
        if self.levels.is_empty() {
            self.snapshot != self.saved_snapshot
        } else {
            document::to_json(&self.root_graph()) != self.saved_snapshot
        }
    }

    fn confirm_discard(&self) -> bool {
        if !self.is_dirty() {
            return true;
        }
        rfd::MessageDialog::new()
            .set_title("ProcForge")
            .set_description("The network has unsaved changes. Discard them?")
            .set_buttons(rfd::MessageButtons::YesNo)
            .show()
            == rfd::MessageDialogResult::Yes
    }

    fn replace_graph(&mut self, g: Graph, path: Option<PathBuf>) {
        if self.is_dirty() {
            self.autosave_now();
        }
        self.levels.clear();
        self.cooker.subnet_inputs.clear();
        self.graph = g;
        self.cooker.clear();
        self.path = path;
        self.snapshot = document::to_json(&self.graph);
        self.saved_snapshot = self.snapshot.clone();
        self.undo.clear();
        self.redo.clear();
        self.selected = self.graph.display;
        self.name_edit = (None, String::new());
        self.wire_from = None;
        self.tab_menu = None;
        self.frame_pending = true;
        self.net = NetView::default();
    }

    fn new_doc(&mut self) {
        if self.confirm_discard() {
            self.replace_graph(Graph::default(), None);
            self.status = "New network. Press Tab over the network editor to add a node.".into();
        }
    }

    fn open_path(&mut self, p: PathBuf) {
        match document::load(&p) {
            Ok(g) => {
                self.status = format!("Opened {}", p.display());
                self.remember_recent(&p);
                self.replace_graph(g, Some(p));
            }
            Err(e) => self.status = e,
        }
    }

    fn open_dialog(&mut self) {
        if !self.confirm_discard() {
            return;
        }
        if let Some(p) = rfd::FileDialog::new().add_filter("ProcForge network", &[document::EXTENSION]).pick_file() {
            self.open_path(p);
        }
    }

    fn save(&mut self, save_as: bool) {
        let path = match (&self.path, save_as) {
            (Some(p), false) => Some(p.clone()),
            _ => rfd::FileDialog::new()
                .add_filter("ProcForge network", &[document::EXTENSION])
                .set_file_name(format!("untitled.{}", document::EXTENSION))
                .save_file(),
        };
        let Some(p) = path else { return };
        if let Err(e) = autosave::rotate_backups(&p, autosave::BACKUPS) {
            self.status = format!("Could not make a backup of {}: {e}", p.display());
            return;
        }
        let root = self.root_graph();
        match document::save(&p, &root) {
            Ok(()) => {
                self.saved_snapshot = document::to_json(&root);
                self.status = format!("Saved {}", p.display());
                self.remember_recent(&p);
                self.path = Some(p);
            }
            Err(e) => self.status = e,
        }
    }

    fn export(&mut self, stl: bool) {
        let Some(Ok(geo)) = self.cook_display() else {
            self.status = "Nothing to export: the display node has no geometry.".into();
            return;
        };
        let (name, ext) = if stl { ("STL mesh", "stl") } else { ("Wavefront OBJ", "obj") };
        let Some(p) = rfd::FileDialog::new().add_filter(name, &[ext]).set_file_name(format!("procforge.{ext}")).save_file() else {
            return;
        };
        let done = if stl { io::write_atomic(&p, &io::export_stl(&geo)).map_err(|e| e.to_string()) } else { io::write_obj(&p, &geo) };
        self.status = match done {
            Ok(()) if stl => format!("Exported {} polygons to {}", geo.polygon_count(), p.display()),
            Ok(()) => format!("Exported {} polygons to {} (colours in {})", geo.polygon_count(), p.display(), p.with_extension("mtl").display()),
            Err(e) => format!("Export failed: {e}"),
        };
    }

    /// The display node on the current frame as glTF binary.
    fn export_glb(&mut self) {
        let Some(Ok(geo)) = self.cook_display() else {
            self.status = "Nothing to export: the display node has no geometry.".into();
            return;
        };
        let (bytes, s) = match crate::gltf::export_glb(&geo) {
            Ok(r) => r,
            Err(e) => {
                self.status = format!("Export failed: {e}");
                return;
            }
        };
        let name = self.path.as_ref().and_then(|p| p.file_stem()).and_then(|s| s.to_str()).unwrap_or("procforge").to_string();
        let Some(p) = rfd::FileDialog::new().add_filter("glTF binary", &["glb"]).set_file_name(format!("{name}.glb")).save_file() else {
            return;
        };
        let lines = if s.skipped_lines > 0 { format!(" ({} open curves skipped)", s.skipped_lines) } else { String::new() };
        self.status = match io::write_atomic(&p, &bytes) {
            Ok(()) => format!("Exported {} objects, {} materials, {} triangles to {}{lines}", s.nodes, s.materials, s.triangles, p.display()),
            Err(e) => format!("Export failed: {e}"),
        };
    }

    /// One OBJ per frame of the frame range for the display node, plus one shared .mtl.
    fn export_sequence(&mut self) {
        let Some(id) = self.graph.display else {
            self.status = "Nothing to export: no node has the display flag.".into();
            return;
        };
        let Some(dir) = rfd::FileDialog::new().set_title("Folder for the OBJ sequence").pick_folder() else {
            return;
        };
        let base = self.path.as_ref().and_then(|p| p.file_stem()).and_then(|s| s.to_str()).unwrap_or("procforge").to_string();
        let (a, b) = self.graph.frame_range();
        let range = (a.round() as i32, b.round() as i32);
        self.status = match io::export_obj_sequence(&self.graph, &mut self.cooker, id, range, &dir, &base, |_| {}) {
            Ok(n) => format!("Exported {n} frames ({}.{:04}.obj to {}.{:04}.obj) to {}", base, range.0, base, range.1, dir.display()),
            Err(e) => format!("Sequence export failed: {e}"),
        };
    }

    fn import_file(&mut self) {
        let Some(p) = rfd::FileDialog::new().add_filter("Geometry", &["obj", "stl"]).pick_file() else { return };
        let pos = self.free_spot();
        let id = self.graph.add(crate::nodes::NodeKind::File { path: p.display().to_string(), reload: 0 }, pos);
        self.graph.display = Some(id);
        self.selected = Some(id);
        self.frame_pending = true;
        self.status = format!("Added a File node for {}", p.display());
    }

    fn remember_recent(&mut self, p: &std::path::Path) {
        autosave::push_recent(&mut self.copilot.settings.recent_files, &p.display().to_string());
        let _ = self.copilot.settings.save();
    }

    fn autosave_now(&mut self) {
        let json = document::to_json(&self.root_graph());
        if let Some(s) = &mut self.autosave {
            match s.save(&json, self.path.as_deref()) {
                Ok(true) => self.status = "Autosaved".into(),
                Ok(false) => {}
                Err(e) => self.status = e,
            }
        }
    }

    /// Opens `.procforge` files dropped on the window.
    fn network_drops(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
        if let Some(p) = dropped.into_iter().find(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case(document::EXTENSION))) {
            if self.confirm_discard() {
                self.open_path(p);
            }
        }
    }

    fn recovery_ui(&mut self, ctx: &egui::Context) {
        if self.recovery.is_empty() {
            return;
        }
        let mut action: Option<(usize, bool)> = None;
        let mut ignore = false;
        egui::Window::new("Recover unsaved work")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ctx, |ui| {
                ui.label("ProcForge did not close normally last time. These autosaves can be recovered:");
                ui.add_space(6.0);
                egui::Grid::new("recovery").num_columns(3).spacing([12.0, 6.0]).show(ui, |ui| {
                    for (i, r) in self.recovery.iter().enumerate() {
                        ui.label(format!("{}   {} nodes   saved {}", r.title(), r.nodes, r.age_text()));
                        if ui.button("Recover").clicked() {
                            action = Some((i, true));
                        }
                        if ui.button("Discard").clicked() {
                            action = Some((i, false));
                        }
                        ui.end_row();
                    }
                });
                ui.add_space(6.0);
                if ui.button("Decide later").on_hover_text("Keep the autosaves and ask again next time").clicked() {
                    ignore = true;
                }
            });
        if let Some((i, recover)) = action {
            let r = self.recovery.remove(i);
            if recover {
                match document::load(&r.network) {
                    Ok(g) => {
                        self.replace_graph(g, r.original.clone());
                        // recovered work is unsaved until the user saves it
                        self.saved_snapshot.clear();
                        self.status = format!("Recovered {} ({} nodes). Save it to keep it.", r.title(), r.nodes);
                    }
                    Err(e) => self.status = e,
                }
            }
            r.discard();
        }
        if ignore {
            self.recovery.clear();
        }
    }

    /// An empty spot to the right of the existing nodes.
    pub(crate) fn free_spot(&self) -> [f32; 2] {
        let x = self.graph.nodes.iter().map(|n| n.pos[0]).fold(f32::MIN, f32::max);
        if x == f32::MIN {
            [0.0, 0.0]
        } else {
            [x + 180.0, 0.0]
        }
    }

    // ---------- undo ----------

    fn undo(&mut self) {
        if let Some(prev) = self.undo.pop() {
            self.redo.push(std::mem::replace(&mut self.snapshot, prev.clone()));
            self.restore(&prev);
            self.status = "Undo".into();
        }
    }

    fn redo(&mut self) {
        if let Some(next) = self.redo.pop() {
            self.undo.push(std::mem::replace(&mut self.snapshot, next.clone()));
            self.restore(&next);
            self.status = "Redo".into();
        }
    }

    fn restore(&mut self, json: &str) {
        if let Ok(g) = document::from_json(json) {
            self.graph = g;
            if self.selected.is_some_and(|s| self.graph.node(s).is_none()) {
                self.selected = None;
            }
            self.wire_from = None;
        }
    }

    /// Records an undo step whenever the graph changed and the mouse is up
    /// (so a whole drag becomes one step).
    fn track_changes(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.pointer.any_down()) || self.copilot.busy {
            return; // still dragging (or the Copilot is answering): wait until it finishes
        }
        self.commit_undo_step();
    }

    /// Pushes the pre-change state as one undo step if the graph changed.
    pub(crate) fn commit_undo_step(&mut self) {
        let now = document::to_json(&self.graph);
        if now != self.snapshot {
            self.undo.push(std::mem::replace(&mut self.snapshot, now));
            if self.undo.len() > MAX_UNDO {
                self.undo.remove(0);
            }
            self.redo.clear();
        }
    }

    // ---------- cooking ----------

    pub(crate) fn cook_display(&mut self) -> Option<CookResult> {
        let d = self.graph.display?;
        let r = self.cooker.cook(&self.graph, d);
        if self.cooker.last_cooked > 0 {
            self.last_cook_ms = self.cooker.last_ms;
        }
        Some(r)
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        let sc = |m: Modifiers, k: Key| KeyboardShortcut::new(m, k);
        if ctx.input_mut(|i| i.consume_shortcut(&sc(Modifiers::COMMAND, Key::Space))) {
            self.copilot.open = !self.copilot.open;
        }
        let (undo, redo, redo2, save, save_as, open, new) = ctx.input_mut(|i| {
            (
                i.consume_shortcut(&sc(Modifiers::COMMAND, Key::Z)),
                i.consume_shortcut(&sc(Modifiers::COMMAND, Key::Y)),
                i.consume_shortcut(&sc(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z)),
                i.consume_shortcut(&sc(Modifiers::COMMAND, Key::S)),
                i.consume_shortcut(&sc(Modifiers::COMMAND | Modifiers::SHIFT, Key::S)),
                i.consume_shortcut(&sc(Modifiers::COMMAND, Key::O)),
                i.consume_shortcut(&sc(Modifiers::COMMAND, Key::N)),
            )
        });
        if undo {
            self.undo();
        }
        if redo || redo2 {
            self.redo();
        }
        if save_as {
            self.save(true);
        } else if save {
            self.save(false);
        }
        if open {
            self.open_dialog();
        }
        if new {
            self.new_doc();
        }
    }

    fn menu_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("menu").show(ctx, |ui| {
            egui::menu::bar(ui, |ui| {
                ui.menu_button("File", |ui| {
                    if ui.button("New            Ctrl+N").clicked() {
                        ui.close_menu();
                        self.new_doc();
                    }
                    if ui.button("Open...        Ctrl+O").clicked() {
                        ui.close_menu();
                        self.open_dialog();
                    }
                    let recent = self.copilot.settings.recent_files.clone();
                    ui.add_enabled_ui(!recent.is_empty(), |ui| {
                        ui.menu_button("Open Recent", |ui| {
                            for r in &recent {
                                if ui.button(r).clicked() {
                                    ui.close_menu();
                                    if self.confirm_discard() {
                                        self.open_path(PathBuf::from(r));
                                    }
                                }
                            }
                            ui.separator();
                            if ui.button("Clear list").clicked() {
                                ui.close_menu();
                                self.copilot.settings.recent_files.clear();
                                let _ = self.copilot.settings.save();
                            }
                        });
                    });
                    if ui.button("Save           Ctrl+S").clicked() {
                        ui.close_menu();
                        self.save(false);
                    }
                    if ui.button("Save As...     Ctrl+Shift+S").clicked() {
                        ui.close_menu();
                        self.save(true);
                    }
                    ui.separator();
                    if ui.button("Import OBJ / STL...").clicked() {
                        ui.close_menu();
                        self.import_file();
                    }
                    if ui.button("Export OBJ...").clicked() {
                        ui.close_menu();
                        self.export(false);
                    }
                    if ui.button("Export OBJ sequence...").on_hover_text("One OBJ per frame of the frame range, with colours and one object per Voronoi piece").clicked() {
                        ui.close_menu();
                        self.export_sequence();
                    }
                    if ui.button("Export glTF (.glb)...").on_hover_text("The current frame for Blender, Rust Blender, Unreal, Godot: colours as materials, one object per Voronoi piece").clicked() {
                        ui.close_menu();
                        self.export_glb();
                    }
                    if ui.button("Export STL...").clicked() {
                        ui.close_menu();
                        self.export(true);
                    }
                    ui.separator();
                    if ui.button("Quit").clicked() {
                        ui.close_menu();
                        if self.confirm_discard() {
                            self.saved_snapshot = self.snapshot.clone();
                            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    }
                });
                ui.menu_button("Edit", |ui| {
                    if ui.add_enabled(!self.undo.is_empty(), egui::Button::new("Undo   Ctrl+Z")).clicked() {
                        ui.close_menu();
                        self.undo();
                    }
                    if ui.add_enabled(!self.redo.is_empty(), egui::Button::new("Redo   Ctrl+Y")).clicked() {
                        ui.close_menu();
                        self.redo();
                    }
                    ui.separator();
                    let has_sel = !self.selection().is_empty();
                    if ui.add_enabled(has_sel, egui::Button::new("Copy   Ctrl+C")).clicked() {
                        ui.close_menu();
                        self.copy_selection(ui.ctx());
                    }
                    if ui.add_enabled(self.net.clip.is_some(), egui::Button::new("Paste   Ctrl+V")).clicked() {
                        ui.close_menu();
                        if let Some(t) = self.net.clip.clone() {
                            self.paste_text(&t, None);
                        }
                    }
                    if ui.add_enabled(has_sel, egui::Button::new("Duplicate   Ctrl+D")).clicked() {
                        ui.close_menu();
                        self.duplicate_selection();
                    }
                    if ui.button("Select all   Ctrl+A").clicked() {
                        ui.close_menu();
                        self.select_all();
                    }
                    if ui.add_enabled(has_sel || self.net.item.is_some(), egui::Button::new("Delete   Del")).clicked() {
                        ui.close_menu();
                        self.delete_selected();
                    }
                    ui.separator();
                    if ui.button("Find node...   Ctrl+F").clicked() {
                        ui.close_menu();
                        self.net.find = Some(network::FindState { query: String::new(), focus: true });
                    }
                    if ui.add_enabled(!self.selection().is_empty(), egui::Button::new("Collapse into subnet   Shift+C")).clicked() {
                        ui.close_menu();
                        self.collapse_selection();
                    }
                    if ui.add_enabled(!self.levels.is_empty(), egui::Button::new("Up out of the subnet   U")).clicked() {
                        ui.close_menu();
                        self.climb();
                    }
                    if ui.button("Layout   L").clicked() {
                        ui.close_menu();
                        self.layout_selection();
                    }
                    if ui.button("Sticky note   N").clicked() {
                        ui.close_menu();
                        let p = self.free_spot();
                        self.add_note(p);
                    }
                    if ui.button("Network box around selection   B").clicked() {
                        ui.close_menu();
                        let p = self.free_spot();
                        self.add_box(p);
                    }
                    if ui.add_enabled(self.selected.is_some(), egui::Button::new("Set display flag")).clicked() {
                        ui.close_menu();
                        self.graph.display = self.selected;
                    }
                });
                ui.menu_button("View", |ui| {
                    ui.checkbox(&mut self.show_wire, "Wireframe overlay   W");
                    ui.checkbox(&mut self.show_points, "Show points   P");
                    ui.checkbox(&mut self.show_grid, "Ground grid   G");
                    ui.separator();
                    if ui.button("Frame geometry   F").clicked() {
                        ui.close_menu();
                        self.frame_pending = true;
                    }
                    if ui.button("Home view   H").clicked() {
                        ui.close_menu();
                        self.cam = Camera::default();
                    }
                    if ui.button("Frame network").clicked() {
                        ui.close_menu();
                        self.net.pending_frame = true;
                    }
                });
                ui.menu_button("Examples", |ui| {
                    for (name, make) in examples::EXAMPLES {
                        if ui.button(*name).clicked() {
                            ui.close_menu();
                            if self.confirm_discard() {
                                self.replace_graph(make(), None);
                                self.status = format!("Loaded example: {name}");
                            }
                        }
                    }
                });
                ui.separator();
                if ui.toggle_value(&mut self.copilot.open, "AI Copilot").on_hover_text("Build and edit the network by chatting (Ctrl+Space)").changed() {
                    self.copilot.settings.copilot_open = self.copilot.open;
                    let _ = self.copilot.settings.save();
                }
                ui.menu_button("Help", |ui| {
                    ui.label(egui::RichText::new("ProcForge").strong());
                    ui.label("Node-based procedural modeling in Rust.");
                    ui.separator();
                    ui.label("Network: Tab or right-click to add nodes");
                    ui.label("Drag from a node's bottom port to an input to wire");
                    ui.label("Drag on empty space to box-select; Alt or middle drag to pan");
                    ui.label("Drop an unwired node on a wire to insert it");
                    ui.label("Left strip = bypass, right strip = display flag");
                    ui.label("Viewport: drag orbit, Shift/middle drag pan, wheel zoom");
                });
            });
        });
    }

    /// Deletes every selected node, or the selected sticky note / network box.
    pub(crate) fn delete_selected(&mut self) {
        match self.net.item.take() {
            Some(network::Item::Note(id)) => {
                self.graph.notes.retain(|n| n.id != id);
                self.status = "Deleted the note".into();
                return;
            }
            Some(network::Item::Box(id)) => {
                self.graph.boxes.retain(|b| b.id != id);
                self.status = "Deleted the network box (its nodes stay)".into();
                return;
            }
            None => {}
        }
        let ids = self.selection();
        if ids.is_empty() {
            return;
        }
        self.status = match ids.as_slice() {
            [one] => format!("Deleted {}", self.graph.node(*one).map(|n| n.name.clone()).unwrap_or_default()),
            many => format!("Deleted {} nodes", many.len()),
        };
        for id in ids {
            self.graph.remove(id);
        }
        self.selected = None;
        self.net.multi.clear();
        self.cooker.prune(&self.graph);
    }

    fn status_bar(&mut self, ctx: &egui::Context, display: &Option<CookResult>) {
        egui::TopBottomPanel::bottom("status").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(&self.status);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(format!("cook {:.1} ms", self.last_cook_ms));
                    ui.separator();
                    match display {
                        Some(Ok(g)) => {
                            ui.label(format!("{} points  {} prims", g.points.len(), g.prims.len()));
                        }
                        Some(Err(e)) => {
                            ui.colored_label(egui::Color32::from_rgb(240, 110, 100), format!("error: {e}"));
                        }
                        None => {
                            ui.label("no display node");
                        }
                    }
                    ui.separator();
                    let name = self.graph.display.and_then(|d| self.graph.node(d)).map(|n| n.name.clone()).unwrap_or_default();
                    ui.label(format!("display: {name}"));
                });
            });
        });
    }

    fn update_title(&mut self, ctx: &egui::Context) {
        let name = self.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "untitled".into());
        let inside = if self.levels.is_empty() { String::new() } else { format!(" - {}", self.path_names().join(" / ")) };
        let title = format!("ProcForge - {name}{}{inside}", if self.is_dirty() { " *" } else { "" });
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if ctx.input(|i| i.viewport().close_requested()) && self.is_dirty() && !self.confirm_discard() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        self.shortcuts(ctx);
        self.timeline_keys(ctx);
        self.flipbook_step(ctx);
        if self.quit_after_flip && self.flip.is_none() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        self.tick_playback(ctx);
        self.network_drops(ctx);
        self.refresh_subnet_context();
        self.poll_mcp(ctx);
        self.poll_copilot();
        self.copilot_drops(ctx);
        self.run_pending_copilot();
        let display = self.cook_display();

        self.menu_bar(ctx);
        self.status_bar(ctx, &display);
        egui::SidePanel::right("right")
            .resizable(true)
            .default_width(560.0)
            .min_width(360.0)
            .show(ctx, |ui| {
                egui::TopBottomPanel::top("params")
                    .resizable(true)
                    .default_height(330.0)
                    .min_height(120.0)
                    .show_inside(ui, |ui| {
                        self.right_top_ui(ui);
                        // keep the panel's height fixed so the network doesn't jump around
                        ui.allocate_space(ui.available_size());
                    });
                egui::CentralPanel::default().frame(egui::Frame::NONE).show_inside(ui, |ui| self.network_ui(ui));
            });
        self.copilot_panel(ctx);
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| {
            egui::TopBottomPanel::bottom("timeline").show_inside(ui, |ui| self.timeline_ui(ui));
            egui::CentralPanel::default().frame(egui::Frame::NONE).show_inside(ui, |ui| self.viewport_ui(ui, &display));
        });
        self.tab_menu_ui(ctx);
        self.recovery_ui(ctx);
        self.bench_window(ctx);
        self.multiview_window(ctx);

        self.track_changes(ctx);
        if self.is_dirty() && self.autosave.as_ref().is_some_and(|s| s.due()) {
            self.autosave_now();
        }
        // wake up periodically so autosave runs even when idle
        ctx.request_repaint_after(std::time::Duration::from_secs(30));
        self.update_title(ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // a clean exit: nothing to recover next time
        if let Some(s) = self.autosave.take() {
            s.finish();
        }
    }
}
