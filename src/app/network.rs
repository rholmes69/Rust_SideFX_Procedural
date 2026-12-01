//! The network editor: nodes as boxes, wires flowing top to bottom, Tab menu
//! to add nodes, flags for bypass (left strip) and display (right strip).

use super::App;
use crate::graph::NodeId;
use crate::nodes::{NodeKind, CATEGORIES};
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CornerRadius, FontId, Id, Key, PointerButton, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2,
};

pub const NODE_W: f32 = 120.0;
pub const NODE_H: f32 = 30.0;
const FLAG_W: f32 = 14.0;
const PORT_R: f32 = 5.0;

pub struct NetView {
    pub offset: Vec2,
    pub zoom: f32,
    pub pending_frame: bool,
    /// Top-left of the editor on screen (last frame).
    pub origin: Pos2,
}

impl Default for NetView {
    fn default() -> Self {
        Self { offset: vec2(40.0, 40.0), zoom: 1.0, pending_frame: true, origin: Pos2::ZERO }
    }
}

pub struct TabMenu {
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
}

fn input_pos(r: Rect, i: usize, count: usize) -> Pos2 {
    pos2(r.left() + r.width() * (i as f32 + 1.0) / (count as f32 + 1.0), r.top())
}

fn output_pos(r: Rect) -> Pos2 {
    pos2(r.center().x, r.bottom())
}

fn wire(painter: &egui::Painter, a: Pos2, b: Pos2, color: Color32, width: f32) {
    let dy = ((b.y - a.y).abs() * 0.5).max(30.0);
    let shape = egui::epaint::CubicBezierShape::from_points_stroke(
        [a, a + vec2(0.0, dy), b - vec2(0.0, dy), b],
        false,
        Color32::TRANSPARENT,
        Stroke::new(width, color),
    );
    painter.add(shape);
}

impl App {
    pub(super) fn network_ui(&mut self, ui: &mut egui::Ui) {
        let rect = ui.available_rect_before_wrap();
        let origin = rect.min;
        self.net.origin = origin;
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

        // pan & zoom
        let hover = ui.input(|i| i.pointer.hover_pos()).filter(|p| rect.contains(*p));
        if bg.dragged_by(PointerButton::Primary) {
            self.net.offset += bg.drag_delta();
        }
        if hover.is_some() && ui.input(|i| i.pointer.middle_down()) {
            self.net.offset += ui.input(|i| i.pointer.delta());
        }
        if let Some(hp) = hover {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll != 0.0 && self.tab_menu.is_none() {
                let old = self.net.zoom;
                let new = (old * (scroll * 0.002).exp()).clamp(0.3, 2.5);
                let anchor = hp - origin;
                self.net.offset = anchor - (anchor - self.net.offset) / old * new;
                self.net.zoom = new;
            }
        }
        let zoom = self.net.zoom;

        // geometry of each node this frame
        let rects: Vec<(NodeId, Rect)> = self.graph.nodes.iter().map(|n| (n.id, self.net.node_rect(origin, n.pos))).collect();
        let rect_of = |id: NodeId| rects.iter().find(|(i, _)| *i == id).map(|(_, r)| *r);

        // wires
        for n in &self.graph.nodes {
            let Some(r) = rect_of(n.id) else { continue };
            for (slot, inp) in n.inputs.iter().enumerate() {
                if let Some(up) = inp {
                    if let Some(ur) = rect_of(*up) {
                        let hot = self.selected == Some(n.id) || self.selected == Some(*up);
                        let col = if hot { Color32::from_rgb(235, 200, 110) } else { Color32::from_gray(150) };
                        wire(&painter, output_pos(ur), input_pos(r, slot, n.inputs.len()), col, 1.6 * zoom.max(0.7));
                    }
                }
            }
        }

        // interaction
        let mut clicked: Option<NodeId> = None;
        let mut toggle_display: Option<NodeId> = None;
        let mut toggle_bypass: Option<NodeId> = None;
        let mut delete: Option<NodeId> = None;
        let mut moves: Vec<(NodeId, Vec2)> = Vec::new();
        let mut start_wire: Option<NodeId> = None;
        let mut detach: Option<(NodeId, usize, NodeId)> = None;
        let mut hovered_err: Option<String> = None;
        for n in &self.graph.nodes {
            let r = rect_of(n.id).unwrap();
            let body = ui.interact(r, Id::new(("node", n.id)), Sense::click_and_drag());
            if body.dragged_by(PointerButton::Primary) {
                moves.push((n.id, body.drag_delta() / zoom));
            }
            if body.clicked() || body.drag_started() || body.secondary_clicked() {
                clicked = Some(n.id);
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
                if ui.button("Delete").clicked() {
                    delete = Some(n.id);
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

        // apply
        for (id, d) in moves {
            if let Some(n) = self.graph.node_mut(id) {
                n.pos[0] += d.x;
                n.pos[1] += d.y;
            }
        }
        if let Some(id) = clicked {
            self.selected = Some(id);
        }
        if bg.clicked() {
            self.selected = None;
        }
        if let Some(id) = toggle_display {
            self.graph.display = Some(id);
        }
        if let Some(id) = toggle_bypass {
            if let Some(n) = self.graph.node_mut(id) {
                n.bypass = !n.bypass;
            }
        }
        if let Some(id) = delete {
            self.selected = Some(id);
            self.delete_selected();
        }
        if let Some(id) = start_wire {
            self.wire_from = Some(id);
        }
        if let Some((to, slot, up)) = detach {
            self.graph.disconnect(to, slot);
            self.wire_from = Some(up);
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

        // nodes on top of wires
        for n in &self.graph.nodes {
            let r = rect_of(n.id).unwrap();
            let rad = (4.0 * zoom) as u8;
            let fill = if n.bypass { Color32::from_rgb(110, 95, 40) } else { category_color(n.kind.category()) };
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
                Stroke::new(2.0_f32, Color32::from_rgb(255, 230, 120))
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
        painter.text(rect.left_top() + vec2(8.0, 6.0), Align2::LEFT_TOP, "Network", FontId::proportional(13.0), Color32::from_gray(140));

        // keyboard + menu triggers
        let typing = ui.ctx().wants_keyboard_input();
        if let Some(hp) = hover {
            let tab = ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Key { key: Key::Tab, pressed: true, .. })));
            if (tab && self.tab_menu.is_none()) || bg.secondary_clicked() {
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
            if !typing && self.tab_menu.is_none() {
                if ui.input(|i| i.key_pressed(Key::Delete) || i.key_pressed(Key::Backspace)) {
                    self.delete_selected();
                }
                if ui.input(|i| i.key_pressed(Key::F)) {
                    self.net.pending_frame = true;
                }
            }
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
                let origin = self.net_origin_hint(p);
                let display = self.graph.display == Some(from);
                self.open_tab_menu(p, origin, Some(from));
                if let Some(m) = &mut self.tab_menu {
                    m.take_display = display;
                }
            }
        }
    }

    /// Graph position for a screen point, using the last network rect.
    fn net_origin_hint(&self, p: Pos2) -> [f32; 2] {
        self.net.to_graph(self.net.origin, p)
    }

    fn open_tab_menu(&mut self, screen: Pos2, graph_pos: [f32; 2], connect_from: Option<NodeId>) {
        let take_display = connect_from.is_none() && self.selected.is_some() && self.selected == self.graph.display;
        let connect_from = connect_from.or(self.selected);
        self.tab_menu = Some(TabMenu { screen, graph_pos, filter: String::new(), focus: true, connect_from, take_display });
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
        if let Some(kind) = chosen {
            let menu = self.tab_menu.take().unwrap();
            self.create_node(kind, menu);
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
        let name = kind.type_name();
        let id = self.graph.add(kind, pos);
        if let Some(f) = from {
            let _ = self.graph.connect(f, id, 0);
            if menu.take_display || self.graph.display == Some(f) {
                self.graph.display = Some(id);
            }
        }
        self.selected = Some(id);
        self.status = format!("Added {name}");
    }
}
