//! The network editor: nodes as boxes, wires flowing top to bottom, Tab menu to add
//! nodes, flags for bypass (left strip) and display (right strip), multi-selection,
//! copy/paste, sticky notes, network boxes, layout and find.

use super::App;
use crate::graph::{Clip, NetBox, NodeId, Note, CLIP_FORMAT};
use crate::nodes::{NodeKind, CATEGORIES};
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CornerRadius, FontId, Id, Key, Modifiers, PointerButton, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2,
};

pub const NODE_W: f32 = 120.0;
pub const NODE_H: f32 = 30.0;
const FLAG_W: f32 = 14.0;
const PORT_R: f32 = 5.0;
const HEADER_H: f32 = 22.0;

/// Node colour swatches offered in the context menu.
pub const SWATCHES: &[(&str, [u8; 3])] = &[
    ("Red", [170, 60, 55]),
    ("Orange", [190, 110, 40]),
    ("Yellow", [170, 150, 45]),
    ("Green", [60, 130, 70]),
    ("Teal", [45, 130, 130]),
    ("Blue", [55, 95, 170]),
    ("Purple", [120, 75, 160]),
    ("Grey", [95, 95, 100]),
];

/// A selected sticky note or network box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Item {
    Note(u64),
    Box(u64),
}

pub struct FindState {
    pub query: String,
    pub focus: bool,
}

pub struct NetView {
    pub offset: Vec2,
    pub zoom: f32,
    pub pending_frame: bool,
    /// Top-left of the editor on screen (last frame).
    pub origin: Pos2,
    /// All selected nodes (the primary one is `App::selected`).
    pub multi: Vec<NodeId>,
    pub item: Option<Item>,
    box_start: Option<Pos2>,
    pub find: Option<FindState>,
    /// Last copied nodes (JSON), for the Edit menu's Paste.
    pub clip: Option<String>,
}

impl Default for NetView {
    fn default() -> Self {
        Self { offset: vec2(40.0, 40.0), zoom: 1.0, pending_frame: true, origin: Pos2::ZERO, multi: vec![], item: None, box_start: None, find: None, clip: None }
    }
}

pub struct TabMenu {
    /// Asset names in the library (read when the menu opens).
    pub assets: Vec<String>,
    pub screen: Pos2,
    pub graph_pos: [f32; 2],
    pub filter: String,
    pub focus: bool,
    /// Wire the new node's first input to this node.
    pub connect_from: Option<NodeId>,
    /// Hand the new node the display flag.
    pub take_display: bool,
}

fn category_color(cat: &str) -> Color32 {
    match cat {
        "Generate" => Color32::from_rgb(70, 110, 160),
        "Modify" => Color32::from_rgb(95, 125, 85),
        "Copy" => Color32::from_rgb(150, 105, 60),
        "Attribute" => Color32::from_rgb(55, 125, 125),
        _ => Color32::from_rgb(105, 95, 135),
    }
}

impl NetView {
    fn to_screen(&self, origin: Pos2, p: [f32; 2]) -> Pos2 {
        origin + self.offset + vec2(p[0], p[1]) * self.zoom
    }

    fn to_graph(&self, origin: Pos2, s: Pos2) -> [f32; 2] {
        let v = (s - origin - self.offset) / self.zoom;
        [v.x, v.y]
    }

    fn node_rect(&self, origin: Pos2, p: [f32; 2]) -> Rect {
        Rect::from_min_size(self.to_screen(origin, p), vec2(NODE_W, NODE_H) * self.zoom)
    }

    fn item_rect(&self, origin: Pos2, pos: [f32; 2], size: [f32; 2]) -> Rect {
        Rect::from_min_size(self.to_screen(origin, pos), vec2(size[0], size[1]) * self.zoom)
    }
}

fn input_pos(r: Rect, i: usize, count: usize) -> Pos2 {
    pos2(r.left() + r.width() * (i as f32 + 1.0) / (count as f32 + 1.0), r.top())
}

fn output_pos(r: Rect) -> Pos2 {
    pos2(r.center().x, r.bottom())
}

fn bezier(a: Pos2, b: Pos2) -> [Pos2; 4] {
    let dy = ((b.y - a.y).abs() * 0.5).max(30.0);
    [a, a + vec2(0.0, dy), b - vec2(0.0, dy), b]
}

fn wire(painter: &egui::Painter, a: Pos2, b: Pos2, color: Color32, width: f32) {
    let shape = egui::epaint::CubicBezierShape::from_points_stroke(bezier(a, b), false, Color32::TRANSPARENT, Stroke::new(width, color));
    painter.add(shape);
}

/// Distance from `p` to a cubic bezier, by sampling.
fn bezier_distance(pts: [Pos2; 4], p: Pos2) -> f32 {
    let at = |t: f32| {
        let u = 1.0 - t;
        let v = pts[0].to_vec2() * (u * u * u) + pts[1].to_vec2() * (3.0 * u * u * t) + pts[2].to_vec2() * (3.0 * u * t * t) + pts[3].to_vec2() * (t * t * t);
        v.to_pos2()
    };
    (0..=24).map(|i| at(i as f32 / 24.0).distance(p)).fold(f32::MAX, f32::min)
}

impl App {
    fn is_sel(&self, id: NodeId) -> bool {
        self.selected == Some(id) || self.net.multi.contains(&id)
    }

    pub(super) fn select_only(&mut self, id: NodeId) {
        self.selected = Some(id);
        self.net.multi = vec![id];
        self.net.item = None;
    }

    fn toggle_sel(&mut self, id: NodeId) {
        if let Some(i) = self.net.multi.iter().position(|x| *x == id) {
            self.net.multi.remove(i);
            if self.selected == Some(id) {
                self.selected = self.net.multi.last().copied();
            }
        } else {
            self.net.multi.push(id);
            self.selected = Some(id);
        }
        self.net.item = None;
    }

    fn clear_sel(&mut self) {
        self.selected = None;
        self.net.multi.clear();
        self.net.item = None;
    }

    /// Keeps the multi-selection consistent with `selected` (which other code also sets).
    fn sync_selection(&mut self) {
        let g = &self.graph;
        self.net.multi.retain(|id| g.node(*id).is_some());
        match self.selected {
            Some(s) if g.node(s).is_none() => self.selected = None,
            Some(s) if !self.net.multi.contains(&s) => self.net.multi = vec![s],
            None => self.net.multi.clear(),
            _ => {}
        }
        if let Some(it) = self.net.item {
            let exists = match it {
                Item::Note(id) => g.notes.iter().any(|n| n.id == id),
                Item::Box(id) => g.boxes.iter().any(|b| b.id == id),
            };
            if !exists {
                self.net.item = None;
            }
        }
    }

    /// The selected nodes in network order.
    pub(super) fn selection(&self) -> Vec<NodeId> {
        self.graph.nodes.iter().map(|n| n.id).filter(|id| self.is_sel(*id)).collect()
    }

    pub(super) fn select_all(&mut self) {
        self.net.multi = self.graph.nodes.iter().map(|n| n.id).collect();
        self.selected = self.net.multi.last().copied();
        self.net.item = None;
    }

    pub(super) fn copy_selection(&mut self, ctx: &egui::Context) {
        let ids = self.selection();
        if ids.is_empty() {
            return;
        }
        let text = serde_json::to_string(&self.graph.copy(&ids)).unwrap_or_default();
        ctx.copy_text(text.clone());
        self.net.clip = Some(text);
        self.status = format!("Copied {} node(s)", ids.len());
    }

    /// Pastes nodes from clipboard text; `at` is the graph position for the top-left node.
    pub(super) fn paste_text(&mut self, text: &str, at: Option<[f32; 2]>) -> bool {
        let Ok(clip) = serde_json::from_str::<Clip>(text) else { return false };
        if clip.format != CLIP_FORMAT || clip.nodes.is_empty() {
            return false;
        }
        let min = clip.nodes.iter().fold([f32::MAX, f32::MAX], |m, n| [m[0].min(n.pos[0]), m[1].min(n.pos[1])]);
        let offset = match at {
            Some(p) => [p[0] - min[0], p[1] - min[1]],
            None => [40.0, 40.0],
        };
        let new = self.graph.paste(&clip, offset);
        self.net.multi = new.clone();
        self.selected = new.last().copied();
        self.net.item = None;
        self.status = format!("Pasted {} node(s)", new.len());
        true
    }

    pub(super) fn duplicate_selection(&mut self) {
        let ids = self.selection();
        if ids.is_empty() {
            return;
        }
        let clip = self.graph.copy(&ids);
        let text = serde_json::to_string(&clip).unwrap_or_default();
        self.paste_text(&text, None);
    }

    pub(super) fn layout_selection(&mut self) {
        let mut ids = self.selection();
        if ids.len() < 2 {
            ids = self.graph.nodes.iter().map(|n| n.id).collect();
        }
        self.graph.layout(&ids);
        self.status = format!("Laid out {} node(s)", ids.len());
    }

    pub(super) fn add_note(&mut self, at: [f32; 2]) {
        let id = self.graph.alloc_id();
        self.graph.notes.push(Note { id, pos: at, size: [200.0, 90.0], text: "Note".into() });
        self.clear_sel();
        self.net.item = Some(Item::Note(id));
    }

    /// A network box around the selected nodes (or an empty one at `at`).
    pub(super) fn add_box(&mut self, at: [f32; 2]) {
        let sel = self.selection();
        let (pos, size) = if sel.is_empty() {
            (at, [320.0, 200.0])
        } else {
            let ns: Vec<_> = sel.iter().filter_map(|i| self.graph.node(*i)).collect();
            let mn = ns.iter().fold([f32::MAX, f32::MAX], |m, n| [m[0].min(n.pos[0]), m[1].min(n.pos[1])]);
            let mx = ns.iter().fold([f32::MIN, f32::MIN], |m, n| [m[0].max(n.pos[0] + NODE_W + 80.0), m[1].max(n.pos[1] + NODE_H)]);
            ([mn[0] - 20.0, mn[1] - 20.0 - HEADER_H], [mx[0] - mn[0] + 40.0, mx[1] - mn[1] + 40.0 + HEADER_H])
        };
        let id = self.graph.alloc_id();
        self.graph.boxes.push(NetBox { id, pos, size, title: "Network box".into(), color: [70, 90, 130] });
        self.clear_sel();
        self.net.item = Some(Item::Box(id));
    }

    fn center_on(&mut self, id: NodeId) {
        if let Some(n) = self.graph.node(id) {
            let size = self.net_size;
            self.net.offset = size * 0.5 - (vec2(n.pos[0], n.pos[1]) + vec2(NODE_W, NODE_H) * 0.5) * self.net.zoom;
        }
    }

    pub(super) fn network_ui(&mut self, ui: &mut egui::Ui) {
        let rect = ui.available_rect_before_wrap();
        let origin = rect.min;
        self.net.origin = origin;
        self.net_size = rect.size();
        self.sync_selection();
        let bg = ui.interact(rect, Id::new("net_bg"), Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, Color32::from_rgb(40, 42, 46));

        if self.net.pending_frame {
            self.frame_network(rect);
        }

        // background dot grid
        let step = 24.0 * self.net.zoom;
        if step > 8.0 {
            let start = origin + vec2(self.net.offset.x.rem_euclid(step), self.net.offset.y.rem_euclid(step));
            let mut y = start.y;
            while y < rect.bottom() {
                let mut x = start.x;
                while x < rect.right() {
                    painter.circle_filled(pos2(x, y), 1.0, Color32::from_gray(58));
                    x += step;
                }
                y += step;
            }
        }

        // pan (middle drag, or Alt + drag) & zoom
        let mods = ui.input(|i| i.modifiers);
        let hover = ui.input(|i| i.pointer.hover_pos()).filter(|p| rect.contains(*p));
        if bg.dragged_by(PointerButton::Primary) && mods.alt {
            self.net.offset += bg.drag_delta();
        }
        if hover.is_some() && ui.input(|i| i.pointer.middle_down()) {
            self.net.offset += ui.input(|i| i.pointer.delta());
        }
        if let Some(hp) = hover {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll != 0.0 && self.tab_menu.is_none() && self.net.find.is_none() {
                let old = self.net.zoom;
                let new = (old * (scroll * 0.002).exp()).clamp(0.3, 2.5);
                let anchor = hp - origin;
                self.net.offset = anchor - (anchor - self.net.offset) / old * new;
                self.net.zoom = new;
            }
        }
        let zoom = self.net.zoom;

        // ---- network boxes (behind everything) ----
        let mut box_moves: Vec<(u64, Vec2)> = vec![];
        let mut box_resize: Vec<(u64, Vec2)> = vec![];
        let mut picked_item: Option<Item> = None;
        for b in &self.graph.boxes {
            let r = self.net.item_rect(origin, b.pos, b.size);
            let [cr, cg, cb] = b.color;
            let sel = self.net.item == Some(Item::Box(b.id));
            painter.rect_filled(r, 6, Color32::from_rgba_unmultiplied(cr, cg, cb, 45));
            painter.rect_stroke(r, 6, Stroke::new(if sel { 2.0_f32 } else { 1.0_f32 }, if sel { Color32::from_rgb(255, 230, 120) } else { Color32::from_rgb(cr, cg, cb) }), StrokeKind::Inside);
            let header = Rect::from_min_size(r.min, vec2(r.width(), HEADER_H * zoom));
            painter.rect_filled(header, CornerRadius { nw: 6, ne: 6, sw: 0, se: 0 }, Color32::from_rgba_unmultiplied(cr, cg, cb, 150));
            painter.text(header.left_center() + vec2(8.0, 0.0), Align2::LEFT_CENTER, &b.title, FontId::proportional(12.5 * zoom), Color32::WHITE);
            let h = ui.interact(header, Id::new(("boxh", b.id)), Sense::click_and_drag());
            if h.dragged_by(PointerButton::Primary) {
                box_moves.push((b.id, h.drag_delta() / zoom));
            }
            if h.clicked() || h.drag_started() {
                picked_item = Some(Item::Box(b.id));
            }
            let grip = Rect::from_min_size(r.max - vec2(14.0, 14.0), vec2(14.0, 14.0));
            painter.text(grip.center(), Align2::CENTER_CENTER, "//", FontId::monospace(9.0), Color32::from_gray(170));
            let g = ui.interact(grip, Id::new(("boxg", b.id)), Sense::drag());
            if g.dragged() {
                box_resize.push((b.id, g.drag_delta() / zoom));
            }
        }

        // ---- sticky notes ----
        let mut note_moves: Vec<(u64, Vec2)> = vec![];
        let mut note_resize: Vec<(u64, Vec2)> = vec![];
        for n in &self.graph.notes {
            let r = self.net.item_rect(origin, n.pos, n.size);
            let sel = self.net.item == Some(Item::Note(n.id));
            painter.rect_filled(r, 3, Color32::from_rgb(214, 196, 110));
            painter.rect_stroke(r, 3, Stroke::new(if sel { 2.0_f32 } else { 1.0_f32 }, if sel { Color32::from_rgb(255, 245, 190) } else { Color32::from_rgb(120, 105, 50) }), StrokeKind::Outside);
            let galley = painter.layout(n.text.clone(), FontId::proportional(12.0 * zoom), Color32::from_rgb(40, 35, 20), (r.width() - 12.0).max(10.0));
            painter.with_clip_rect(r.shrink(2.0)).galley(r.min + vec2(6.0, 5.0), galley, Color32::BLACK);
            let body = ui.interact(r, Id::new(("note", n.id)), Sense::click_and_drag());
            if body.dragged_by(PointerButton::Primary) {
                note_moves.push((n.id, body.drag_delta() / zoom));
            }
            if body.clicked() || body.drag_started() || body.double_clicked() {
                picked_item = Some(Item::Note(n.id));
            }
            let grip = Rect::from_min_size(r.max - vec2(12.0, 12.0), vec2(12.0, 12.0));
            let g = ui.interact(grip, Id::new(("noteg", n.id)), Sense::drag());
            if g.dragged() {
                note_resize.push((n.id, g.drag_delta() / zoom));
            }
        }

        // geometry of each node this frame
        let rects: Vec<(NodeId, Rect)> = self.graph.nodes.iter().map(|n| (n.id, self.net.node_rect(origin, n.pos))).collect();
        let rect_of = |id: NodeId| rects.iter().find(|(i, _)| *i == id).map(|(_, r)| *r);

        // wires (remembered for "drop a node on a wire")
        let mut wires: Vec<(NodeId, usize, NodeId, [Pos2; 4])> = vec![];
        for n in &self.graph.nodes {
            let Some(r) = rect_of(n.id) else { continue };
            for (slot, inp) in n.inputs.iter().enumerate() {
                if let Some(up) = inp {
                    if let Some(ur) = rect_of(*up) {
                        let (a, b) = (output_pos(ur), input_pos(r, slot, n.inputs.len()));
                        let hot = self.is_sel(n.id) || self.is_sel(*up);
                        let col = if hot { Color32::from_rgb(235, 200, 110) } else { Color32::from_gray(150) };
                        wire(&painter, a, b, col, 1.6 * zoom.max(0.7));
                        wires.push((n.id, slot, *up, bezier(a, b)));
                    }
                }
            }
        }

        // ---- node interaction ----
        enum Click {
            Only(NodeId),
            Toggle(NodeId),
            Add(NodeId),
        }
        let mut click: Option<Click> = None;
        let mut toggle_display: Option<NodeId> = None;
        let mut toggle_bypass: Option<NodeId> = None;
        let mut set_color: Option<(NodeId, Option<[u8; 3]>)> = None;
        let mut delete = false;
        let mut group_delta = Vec2::ZERO;
        let mut dropped_node: Option<NodeId> = None;
        let mut start_wire: Option<NodeId> = None;
        let mut detach: Option<(NodeId, usize, NodeId)> = None;
        let mut hovered_err: Option<String> = None;
        let mut dive_into: Option<NodeId> = None;
        let additive = mods.shift || mods.ctrl;
        for n in &self.graph.nodes {
            let r = rect_of(n.id).unwrap();
            let body = ui.interact(r, Id::new(("node", n.id)), Sense::click_and_drag());
            if body.drag_started_by(PointerButton::Primary) && !self.is_sel(n.id) {
                click = Some(if additive { Click::Add(n.id) } else { Click::Only(n.id) });
            }
            if body.dragged_by(PointerButton::Primary) {
                group_delta = body.drag_delta() / zoom;
            }
            if body.drag_stopped() {
                dropped_node = Some(n.id);
            }
            if body.clicked() {
                click = Some(if additive { Click::Toggle(n.id) } else { Click::Only(n.id) });
            }
            if body.double_clicked() && matches!(n.kind, NodeKind::Subnet { .. }) {
                dive_into = Some(n.id);
            }
            if body.secondary_clicked() && !self.is_sel(n.id) {
                click = Some(Click::Only(n.id));
            }
            if body.hovered() {
                if let Some(Err(e)) = self.cooker.status(n.id) {
                    hovered_err = Some(e.clone());
                }
            }
            body.context_menu(|ui| {
                if ui.button("Set display flag").clicked() {
                    toggle_display = Some(n.id);
                    ui.close_menu();
                }
                if ui.button(if n.bypass { "Un-bypass" } else { "Bypass" }).clicked() {
                    toggle_bypass = Some(n.id);
                    ui.close_menu();
                }
                ui.menu_button("Colour", |ui| {
                    for (name, c) in SWATCHES {
                        if ui.button(*name).clicked() {
                            set_color = Some((n.id, Some(*c)));
                            ui.close_menu();
                        }
                    }
                    ui.separator();
                    if ui.button("Default").clicked() {
                        set_color = Some((n.id, None));
                        ui.close_menu();
                    }
                });
                ui.separator();
                if ui.button("Delete").clicked() {
                    delete = true;
                    ui.close_menu();
                }
            });
            let fw = FLAG_W * zoom;
            let byp = Rect::from_min_size(r.min, vec2(fw, r.height()));
            let disp = Rect::from_min_max(pos2(r.right() - fw, r.top()), r.max);
            if ui.interact(byp, Id::new(("byp", n.id)), Sense::click()).on_hover_text("Bypass").clicked() {
                toggle_bypass = Some(n.id);
            }
            if ui.interact(disp, Id::new(("disp", n.id)), Sense::click()).on_hover_text("Display flag").clicked() {
                toggle_display = Some(n.id);
            }
            let port = Vec2::splat((PORT_R * 2.8 * zoom).max(10.0));
            let out = ui.interact(Rect::from_center_size(output_pos(r), port), Id::new(("out", n.id)), Sense::drag());
            if out.drag_started() {
                start_wire = Some(n.id);
            }
            let count = n.inputs.len();
            for slot in 0..count {
                let ir = Rect::from_center_size(input_pos(r, slot, count), port);
                let resp = ui.interact(ir, Id::new(("in", n.id, slot)), Sense::drag());
                if resp.drag_started() {
                    if let Some(up) = n.inputs[slot] {
                        detach = Some((n.id, slot, up));
                    }
                }
            }
        }
        if let Some(e) = hovered_err {
            egui::show_tooltip_at_pointer(ui.ctx(), ui.layer_id(), Id::new("net_err_tip"), |ui| {
                ui.colored_label(Color32::from_rgb(240, 110, 100), e);
            });
        }

        // ---- apply ----
        if let Some(id) = dive_into {
            self.dive(id);
            return;
        }
        match click {
            Some(Click::Only(id)) => self.select_only(id),
            Some(Click::Toggle(id)) => self.toggle_sel(id),
            Some(Click::Add(id)) => {
                if !self.net.multi.contains(&id) {
                    self.net.multi.push(id);
                }
                self.selected = Some(id);
                self.net.item = None;
            }
            None => {}
        }
        if group_delta != Vec2::ZERO {
            for id in self.selection() {
                if let Some(n) = self.graph.node_mut(id) {
                    n.pos[0] += group_delta.x;
                    n.pos[1] += group_delta.y;
                }
            }
        }
        for (id, d) in box_moves {
            let Some(b) = self.graph.boxes.iter().find(|b| b.id == id).cloned() else { continue };
            let inside = |p: [f32; 2]| p[0] >= b.pos[0] && p[1] >= b.pos[1] && p[0] + NODE_W * 0.5 <= b.pos[0] + b.size[0] && p[1] + NODE_H * 0.5 <= b.pos[1] + b.size[1];
            for n in self.graph.nodes.iter_mut().filter(|n| inside(n.pos)) {
                n.pos = [n.pos[0] + d.x, n.pos[1] + d.y];
            }
            for n in self.graph.notes.iter_mut().filter(|n| inside(n.pos)) {
                n.pos = [n.pos[0] + d.x, n.pos[1] + d.y];
            }
            if let Some(b) = self.graph.boxes.iter_mut().find(|b| b.id == id) {
                b.pos = [b.pos[0] + d.x, b.pos[1] + d.y];
            }
        }
        for (id, d) in box_resize {
            if let Some(b) = self.graph.boxes.iter_mut().find(|b| b.id == id) {
                b.size = [(b.size[0] + d.x).max(120.0), (b.size[1] + d.y).max(60.0)];
            }
        }
        for (id, d) in note_moves {
            if let Some(n) = self.graph.notes.iter_mut().find(|n| n.id == id) {
                n.pos = [n.pos[0] + d.x, n.pos[1] + d.y];
            }
        }
        for (id, d) in note_resize {
            if let Some(n) = self.graph.notes.iter_mut().find(|n| n.id == id) {
                n.size = [(n.size[0] + d.x).max(80.0), (n.size[1] + d.y).max(40.0)];
            }
        }
        if let Some(it) = picked_item {
            self.selected = None;
            self.net.multi.clear();
            self.net.item = Some(it);
        }
        // drop a lone, unwired node onto a wire to splice it in
        if let Some(id) = dropped_node {
            let lone = self.selection().len() == 1
                && self.graph.node(id).is_some_and(|n| !n.inputs.is_empty() && n.inputs.iter().all(|i| i.is_none()))
                && self.graph.outputs_of(id).is_empty();
            if lone {
                if let Some(r) = rect_of(id) {
                    let hit = wires.iter().filter(|(to, _, up, _)| *to != id && *up != id).map(|(to, slot, _, pts)| (*to, *slot, bezier_distance(*pts, r.center()))).filter(|w| w.2 < 14.0 * zoom.max(0.6)).min_by(|a, b| a.2.total_cmp(&b.2));
                    if let Some((to, slot, _)) = hit {
                        self.status = match self.graph.insert_into_wire(id, to, slot) {
                            Ok(()) => "Inserted the node into the wire".into(),
                            Err(e) => e,
                        };
                    }
                }
            }
        }
        if bg.clicked() {
            self.clear_sel();
        }
        if let Some(id) = toggle_display {
            self.graph.display = Some(id);
        }
        if let Some(id) = toggle_bypass {
            if let Some(n) = self.graph.node_mut(id) {
                n.bypass = !n.bypass;
            }
        }
        if let Some((id, c)) = set_color {
            let targets = if self.is_sel(id) { self.selection() } else { vec![id] };
            for t in targets {
                if let Some(n) = self.graph.node_mut(t) {
                    n.color = c;
                }
            }
        }
        if delete {
            self.delete_selected();
        }
        if let Some(id) = start_wire {
            self.wire_from = Some(id);
        }
        if let Some((to, slot, up)) = detach {
            self.graph.disconnect(to, slot);
            self.wire_from = Some(up);
        }

        // ---- box select (left drag on empty space) ----
        if bg.drag_started_by(PointerButton::Primary) && !mods.alt {
            self.net.box_start = bg.interact_pointer_pos();
        }
        if let Some(start) = self.net.box_start {
            let cur = ui.input(|i| i.pointer.interact_pos()).unwrap_or(start);
            let sel_rect = Rect::from_two_pos(start, cur);
            painter.rect(sel_rect, 0, Color32::from_rgba_unmultiplied(120, 170, 255, 25), Stroke::new(1.0_f32, Color32::from_rgb(120, 170, 255)), StrokeKind::Inside);
            if !ui.input(|i| i.pointer.primary_down()) {
                self.net.box_start = None;
                let hits: Vec<NodeId> = rects.iter().filter(|(_, r)| r.intersects(sel_rect)).map(|(id, _)| *id).collect();
                if !(mods.shift || mods.ctrl) {
                    self.net.multi.clear();
                }
                for id in hits {
                    if !self.net.multi.contains(&id) {
                        self.net.multi.push(id);
                    }
                }
                self.selected = self.net.multi.last().copied();
                self.net.item = None;
            }
        }

        // live wire + drop
        if let Some(from) = self.wire_from {
            let pointer = ui.input(|i| i.pointer.interact_pos());
            if let (Some(fr), Some(p)) = (rect_of(from), pointer) {
                wire(&painter, output_pos(fr), p, Color32::from_rgb(250, 210, 90), 2.0);
            }
            if ui.input(|i| i.pointer.any_released()) {
                self.wire_from = None;
                if let Some(p) = pointer {
                    self.drop_wire(from, p, &rects);
                }
            }
        }

        // ---- nodes on top of wires ----
        for n in &self.graph.nodes {
            let r = self.net.node_rect(origin, n.pos);
            let rad = (4.0 * zoom) as u8;
            let fill = if n.bypass {
                Color32::from_rgb(110, 95, 40)
            } else {
                n.color.map(|[r, g, b]| Color32::from_rgb(r, g, b)).unwrap_or_else(|| category_color(n.kind.category()))
            };
            painter.rect_filled(r, rad, fill);
            let fw = FLAG_W * zoom;
            let byp = Rect::from_min_size(r.min, vec2(fw, r.height()));
            let disp = Rect::from_min_max(pos2(r.right() - fw, r.top()), r.max);
            let left = CornerRadius { nw: rad, sw: rad, ne: 0, se: 0 };
            let right = CornerRadius { nw: 0, sw: 0, ne: rad, se: rad };
            painter.rect_filled(byp, left, if n.bypass { Color32::from_rgb(240, 200, 60) } else { Color32::from_black_alpha(60) });
            let is_display = self.graph.display == Some(n.id);
            painter.rect_filled(disp, right, if is_display { Color32::from_rgb(70, 150, 255) } else { Color32::from_black_alpha(60) });
            let err = matches!(self.cooker.status(n.id), Some(Err(_)));
            let stroke = if self.selected == Some(n.id) {
                Stroke::new(2.5_f32, Color32::from_rgb(255, 230, 120))
            } else if self.is_sel(n.id) {
                Stroke::new(1.5_f32, Color32::from_rgb(255, 230, 120))
            } else if err {
                Stroke::new(2.0_f32, Color32::from_rgb(230, 70, 60))
            } else {
                Stroke::new(1.0_f32, Color32::from_gray(20))
            };
            painter.rect_stroke(r, rad, stroke, StrokeKind::Outside);
            let font = FontId::proportional(12.5 * zoom);
            painter.text(r.center(), Align2::CENTER_CENTER, n.kind.type_name(), font.clone(), Color32::WHITE);
            painter.text(pos2(r.right() + 8.0 * zoom, r.center().y), Align2::LEFT_CENTER, &n.name, font, Color32::from_gray(205));
            if err {
                painter.text(pos2(r.left() - 8.0 * zoom, r.center().y), Align2::RIGHT_CENTER, "!", FontId::proportional(16.0 * zoom), Color32::from_rgb(240, 90, 80));
            }
            let pr = PORT_R * zoom.max(0.6);
            let count = n.inputs.len();
            for slot in 0..count {
                let col = if n.inputs[slot].is_some() { Color32::from_gray(210) } else { Color32::from_gray(110) };
                painter.circle(input_pos(r, slot, count), pr, col, Stroke::new(1.0_f32, Color32::from_gray(20)));
            }
            painter.circle(output_pos(r), pr, Color32::from_gray(210), Stroke::new(1.0_f32, Color32::from_gray(20)));
        }

        if self.graph.nodes.is_empty() {
            painter.text(rect.center(), Align2::CENTER_CENTER, "Press Tab (or right-click) to add a node", FontId::proportional(15.0), Color32::from_gray(150));
        }
        // path bar: root / subnet / ... (click a level to go back up to it)
        let names = self.path_names();
        let mut x = rect.left() + 8.0;
        let mut go_up: Option<usize> = None;
        for (depth, name) in names.iter().enumerate() {
            let last = depth + 1 == names.len();
            let col = if last { Color32::from_gray(200) } else { Color32::from_rgb(120, 170, 255) };
            let r = painter.text(pos2(x, rect.top() + 6.0), Align2::LEFT_TOP, name, FontId::proportional(13.0), col);
            if !last && ui.interact(r, Id::new(("path", depth)), Sense::click()).on_hover_text("Go back up to this network").clicked() {
                go_up = Some(depth);
            }
            x = r.right() + 4.0;
            if !last {
                let s = painter.text(pos2(x, rect.top() + 6.0), Align2::LEFT_TOP, "/", FontId::proportional(13.0), Color32::from_gray(110));
                x = s.right() + 4.0;
            }
        }
        let n_sel = self.net.multi.len();
        if n_sel > 1 {
            painter.text(pos2(x + 10.0, rect.top() + 6.0), Align2::LEFT_TOP, format!("{n_sel} selected"), FontId::proportional(13.0), Color32::from_gray(140));
        }
        if let Some(d) = go_up {
            self.climb_to(d);
            return;
        }

        // ---- keyboard + menu triggers ----
        let typing = ui.ctx().wants_keyboard_input();
        if let Some(hp) = hover {
            let tab = ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Key { key: Key::Tab, pressed: true, .. })));
            if ((tab && self.tab_menu.is_none()) || bg.secondary_clicked()) && self.net.find.is_none() {
                if tab {
                    // Tab also moves keyboard focus; take it back
                    ui.ctx().memory_mut(|m| {
                        if let Some(f) = m.focused() {
                            m.surrender_focus(f);
                        }
                    });
                }
                self.open_tab_menu(hp, self.net.to_graph(origin, hp), None);
            }
            if !typing && self.tab_menu.is_none() && self.net.find.is_none() {
                let gp = self.net.to_graph(origin, hp);
                let (dive, up, collapse) = ui.input(|i| {
                    (i.modifiers.is_none() && i.key_pressed(Key::I), i.modifiers.is_none() && i.key_pressed(Key::U), i.modifiers.shift_only() && i.key_pressed(Key::C))
                });
                if dive {
                    if let Some(id) = self.selected.filter(|id| matches!(self.graph.node(*id).map(|n| &n.kind), Some(NodeKind::Subnet { .. }))) {
                        self.dive(id);
                        return;
                    }
                }
                if up && !self.levels.is_empty() {
                    self.climb();
                    return;
                }
                if collapse {
                    self.collapse_selection();
                }
                let (del, f, l, n, b) = ui.input(|i| {
                    let plain = i.modifiers.is_none();
                    (
                        i.key_pressed(Key::Delete) || i.key_pressed(Key::Backspace),
                        plain && i.key_pressed(Key::F),
                        plain && i.key_pressed(Key::L),
                        plain && i.key_pressed(Key::N),
                        plain && i.key_pressed(Key::B),
                    )
                });
                if del {
                    self.delete_selected();
                }
                if f {
                    self.net.pending_frame = true;
                }
                if l {
                    self.layout_selection();
                }
                if n {
                    self.add_note(gp);
                }
                if b {
                    self.add_box(gp);
                }
                let (select_all, dup, find) = ui.input_mut(|i| {
                    (
                        i.consume_key(Modifiers::COMMAND, Key::A),
                        i.consume_key(Modifiers::COMMAND, Key::D),
                        i.consume_key(Modifiers::COMMAND, Key::F),
                    )
                });
                if select_all {
                    self.select_all();
                }
                if dup {
                    self.duplicate_selection();
                }
                if find {
                    self.net.find = Some(FindState { query: String::new(), focus: true });
                }
                // Ctrl+C / Ctrl+V arrive as clipboard events
                let events = ui.input(|i| i.events.clone());
                for e in events {
                    match e {
                        egui::Event::Copy => self.copy_selection(ui.ctx()),
                        egui::Event::Paste(text) => {
                            if !self.paste_text(&text, Some(gp)) {
                                self.status = "The clipboard doesn't hold ProcForge nodes".into();
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        self.find_ui(ui.ctx(), rect);
    }

    fn find_ui(&mut self, ctx: &egui::Context, rect: Rect) {
        let Some(find) = &mut self.net.find else { return };
        let mut pick: Option<NodeId> = None;
        let mut close = ctx.input(|i| i.key_pressed(Key::Escape));
        let q = find.query.to_ascii_lowercase();
        let matches: Vec<(NodeId, String)> = self
            .graph
            .nodes
            .iter()
            .filter(|n| q.is_empty() || n.name.to_ascii_lowercase().contains(&q) || n.kind.type_name().to_ascii_lowercase().contains(&q))
            .take(12)
            .map(|n| (n.id, format!("{}  ({})", n.name, n.kind.type_name())))
            .collect();
        egui::Area::new(Id::new("net_find")).fixed_pos(rect.left_top() + vec2(10.0, 26.0)).order(egui::Order::Foreground).show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_width(240.0);
                let te = ui.add(egui::TextEdit::singleline(&mut find.query).hint_text("Find node by name or type"));
                if find.focus {
                    te.request_focus();
                    find.focus = false;
                }
                if te.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    pick = matches.first().map(|m| m.0);
                    if pick.is_none() {
                        close = true;
                    }
                }
                for (id, label) in &matches {
                    if ui.selectable_label(false, label).clicked() {
                        pick = Some(*id);
                    }
                }
                if matches.is_empty() {
                    ui.label("No match");
                }
            });
        });
        if let Some(id) = pick {
            self.net.find = None;
            self.select_only(id);
            self.center_on(id);
        } else if close {
            self.net.find = None;
        }
    }

    fn drop_wire(&mut self, from: NodeId, p: Pos2, rects: &[(NodeId, Rect)]) {
        // nearest input port, else the node under the pointer
        let mut best: Option<(NodeId, usize, f32)> = None;
        for (id, r) in rects {
            if *id == from {
                continue;
            }
            let count = self.graph.node(*id).map_or(0, |n| n.inputs.len());
            for slot in 0..count {
                let d = input_pos(*r, slot, count).distance(p);
                if d < 18.0 && best.is_none_or(|b| d < b.2) {
                    best = Some((*id, slot, d));
                }
            }
        }
        if best.is_none() {
            if let Some((id, _)) = rects.iter().find(|(id, r)| *id != from && r.expand(6.0).contains(p)) {
                if let Some(n) = self.graph.node(*id) {
                    let slot = n.inputs.iter().position(|i| i.is_none()).unwrap_or(0);
                    if !n.inputs.is_empty() {
                        best = Some((*id, slot, 0.0));
                    } else {
                        self.status = format!("{} has no inputs", n.name);
                        return;
                    }
                }
            }
        }
        match best {
            Some((to, slot, _)) => {
                if let Err(e) = self.graph.connect(from, to, slot) {
                    self.status = e;
                }
            }
            None => {
                // dropped on empty space: offer a new node wired to this output
                let origin = self.net.to_graph(self.net.origin, p);
                let display = self.graph.display == Some(from);
                self.open_tab_menu(p, origin, Some(from));
                if let Some(m) = &mut self.tab_menu {
                    m.take_display = display;
                }
            }
        }
    }

    fn open_tab_menu(&mut self, screen: Pos2, graph_pos: [f32; 2], connect_from: Option<NodeId>) {
        let take_display = connect_from.is_none() && self.selected.is_some() && self.selected == self.graph.display;
        let connect_from = connect_from.or(self.selected);
        let assets = crate::assets::list(&crate::assets::default_dir());
        self.tab_menu = Some(TabMenu { assets, screen, graph_pos, filter: String::new(), focus: true, connect_from, take_display });
    }

    fn frame_network(&mut self, rect: Rect) {
        self.net.pending_frame = false;
        if self.graph.nodes.is_empty() {
            self.net.offset = vec2(40.0, 40.0);
            return;
        }
        let mut mn = vec2(f32::MAX, f32::MAX);
        let mut mx = vec2(f32::MIN, f32::MIN);
        for n in &self.graph.nodes {
            mn = mn.min(vec2(n.pos[0], n.pos[1]));
            mx = mx.max(vec2(n.pos[0] + NODE_W + 70.0, n.pos[1] + NODE_H));
        }
        for b in &self.graph.boxes {
            mn = mn.min(vec2(b.pos[0], b.pos[1]));
            mx = mx.max(vec2(b.pos[0] + b.size[0], b.pos[1] + b.size[1]));
        }
        let size = (mx - mn).max(vec2(1.0, 1.0));
        let avail = rect.size() - vec2(60.0, 60.0);
        self.net.zoom = (avail.x / size.x).min(avail.y / size.y).clamp(0.3, 1.2);
        let center = (mn + mx) * 0.5;
        self.net.offset = rect.size() * 0.5 - center * self.net.zoom;
    }

    /// The floating "Tab" menu listing node types by category, with a filter box.
    pub(super) fn tab_menu_ui(&mut self, ctx: &egui::Context) {
        let Some(menu) = &mut self.tab_menu else { return };
        let mut chosen: Option<NodeKind> = None;
        let mut special: Option<&str> = None;
        let mut asset_error: Option<String> = None;
        let mut close = ctx.input(|i| i.key_pressed(Key::Escape));
        let area = egui::Area::new(Id::new("tab_menu")).fixed_pos(menu.screen).order(egui::Order::Foreground).show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_width(220.0);
                let te = ui.add(egui::TextEdit::singleline(&mut menu.filter).hint_text("Type to search nodes..."));
                if menu.focus {
                    te.request_focus();
                    menu.focus = false;
                }
                let f = menu.filter.to_ascii_lowercase();
                let matches: Vec<NodeKind> = NodeKind::catalog()
                    .into_iter()
                    .filter(|k| f.is_empty() || k.type_name().to_ascii_lowercase().contains(&f) || k.description().to_ascii_lowercase().contains(&f))
                    .collect();
                if te.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    chosen = matches.first().cloned();
                }
                egui::ScrollArea::vertical().max_height(380.0).show(ui, |ui| {
                    for cat in CATEGORIES {
                        let in_cat: Vec<&NodeKind> = matches.iter().filter(|k| k.category() == cat).collect();
                        if in_cat.is_empty() {
                            continue;
                        }
                        ui.label(egui::RichText::new(cat).small().color(category_color(cat)));
                        for k in in_cat {
                            if ui.selectable_label(false, k.type_name()).on_hover_text(k.description()).clicked() {
                                chosen = Some(k.clone());
                            }
                        }
                    }
                    let assets: Vec<&String> = menu.assets.iter().filter(|a| f.is_empty() || a.to_ascii_lowercase().contains(&f)).collect();
                    if !assets.is_empty() {
                        ui.label(egui::RichText::new("Assets").small().color(Color32::from_rgb(200, 160, 230)));
                        for a in assets {
                            if ui.selectable_label(false, a.as_str()).on_hover_text("An instance of your library asset").clicked() {
                                match crate::assets::instance(&crate::assets::default_dir(), a) {
                                    Ok(k) => chosen = Some(k),
                                    Err(e) => asset_error = Some(e),
                                }
                            }
                        }
                    }
                    let extras = [("Sticky Note", "note", "N"), ("Network Box", "box", "B")];
                    let shown: Vec<_> = extras.iter().filter(|(l, _, _)| f.is_empty() || l.to_ascii_lowercase().contains(&f)).collect();
                    if !shown.is_empty() {
                        ui.label(egui::RichText::new("Organize").small().color(Color32::from_gray(160)));
                        for (label, key, hint) in shown {
                            if ui.selectable_label(false, *label).on_hover_text(format!("Shortcut: {hint}")).clicked() {
                                special = Some(key);
                            }
                        }
                    }
                    if matches.is_empty() {
                        ui.label("No matching node");
                    }
                });
            });
        });
        let clicked_outside = ctx.input(|i| i.pointer.any_pressed())
            && ctx.input(|i| i.pointer.interact_pos()).is_some_and(|p| !area.response.rect.contains(p));
        if clicked_outside {
            close = true;
        }
        if let Some(e) = asset_error {
            self.status = e;
        }
        if let Some(kind) = chosen {
            let menu = self.tab_menu.take().unwrap();
            self.create_node(kind, menu);
        } else if let Some(s) = special {
            let menu = self.tab_menu.take().unwrap();
            if s == "note" {
                self.add_note(menu.graph_pos);
            } else {
                self.add_box(menu.graph_pos);
            }
        } else if close {
            self.tab_menu = None;
        }
    }

    fn create_node(&mut self, kind: NodeKind, menu: TabMenu) {
        let has_inputs = !matches!(kind.inputs(), crate::nodes::Inputs::Fixed(&[]));
        let mut pos = menu.graph_pos;
        let from = menu.connect_from.filter(|f| has_inputs && self.graph.node(*f).is_some());
        // appending to the selected node: place it underneath like Houdini does
        if let (Some(f), true) = (from, menu.connect_from == self.selected) {
            if let Some(n) = self.graph.node(f) {
                pos = [n.pos[0], n.pos[1] + 70.0];
            }
        }
        let name = match &kind {
            NodeKind::Subnet { asset: Some(a), .. } => a.clone(),
            k => k.type_name().to_string(),
        };
        let asset_name = matches!(&kind, NodeKind::Subnet { asset: Some(_), .. }).then(|| name.clone());
        let id = self.graph.add(kind, pos);
        if let Some(a) = asset_name {
            self.graph.rename(id, &a.to_ascii_lowercase().replace(' ', "_"));
        }
        if let Some(f) = from {
            let _ = self.graph.connect(f, id, 0);
            if menu.take_display || self.graph.display == Some(f) {
                self.graph.display = Some(id);
            }
        }
        self.select_only(id);
        self.status = format!("Added {name}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bezier_distance_finds_the_curve() {
        let pts = bezier(pos2(0.0, 0.0), pos2(0.0, 200.0));
        assert!(bezier_distance(pts, pos2(0.0, 100.0)) < 1.0);
        assert!(bezier_distance(pts, pos2(50.0, 100.0)) > 45.0);
    }
}
