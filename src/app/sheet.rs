//! The geometry spreadsheet: points (position and attributes) or polygons of the
//! selected node, sortable by any column; the clicked row is highlighted in the viewport.

use super::App;
use crate::camera::View;
use crate::geo::{AttrData, Geo};
use eframe::egui::{self, vec2, Color32, Id, RichText, Sense, Stroke};
use std::sync::Arc;

#[derive(Default)]
pub struct SheetState {
    pub open: bool,
    pub prims: bool,
    /// (column, descending)
    pub sort: Option<(usize, bool)>,
    /// (prims?, element index) picked in the table.
    pub pick: Option<(bool, usize)>,
    /// Sorted row order, cached per geometry / mode / sort.
    cache: Option<(usize, bool, Option<(usize, bool)>, Vec<usize>)>,
}

/// A column: its title and how to read row `i`.
pub struct Column<'a> {
    pub title: String,
    pub get: Box<dyn Fn(usize) -> f32 + 'a>,
    pub int: bool,
}

pub fn point_columns(g: &Geo) -> Vec<Column<'_>> {
    let mut cols: Vec<Column> = vec![Column { title: "#".into(), get: Box::new(|i| i as f32), int: true }];
    for (k, axis) in ["x", "y", "z"].iter().enumerate() {
        cols.push(Column { title: format!("P[{axis}]"), get: Box::new(move |i| g.points[i][k]), int: false });
    }
    for (name, a) in &g.attrs {
        match a {
            AttrData::Float(v) => cols.push(Column { title: name.clone(), get: Box::new(move |i| v[i]), int: false }),
            AttrData::Vec3(v) => {
                for (k, axis) in ["x", "y", "z"].iter().enumerate() {
                    cols.push(Column { title: format!("{name}[{axis}]"), get: Box::new(move |i| v[i][k]), int: false });
                }
            }
        }
    }
    cols
}

pub fn prim_columns(g: &Geo) -> Vec<Column<'_>> {
    let mut cols: Vec<Column> = vec![
        Column { title: "#".into(), get: Box::new(|i| i as f32), int: true },
        Column { title: "verts".into(), get: Box::new(move |i| g.prims[i].verts.len() as f32), int: true },
        Column { title: "closed".into(), get: Box::new(move |i| g.prims[i].closed as u8 as f32), int: true },
    ];
    for (k, ch) in ["r", "g", "b"].iter().enumerate() {
        cols.push(Column { title: format!("Cd[{ch}]"), get: Box::new(move |i| g.prims[i].color[k]), int: false });
    }
    cols.push(Column { title: "area".into(), get: Box::new(move |i| if g.prims[i].closed { g.newell(&g.prims[i]).length() * 0.5 } else { 0.0 }), int: false });
    cols
}

/// Row order for a sort (stable, so ties keep index order).
pub fn sorted_rows(cols: &[Column], n: usize, sort: Option<(usize, bool)>) -> Vec<usize> {
    let mut rows: Vec<usize> = (0..n).collect();
    if let Some((c, desc)) = sort {
        if let Some(col) = cols.get(c) {
            let keys: Vec<f32> = (0..n).map(|i| (col.get)(i)).collect();
            rows.sort_by(|a, b| {
                let o = keys[*a].total_cmp(&keys[*b]);
                if desc {
                    o.reverse()
                } else {
                    o
                }
            });
        }
    }
    rows
}

impl App {
    /// Geometry of the selected node (cooked on demand).
    fn sheet_geo(&mut self) -> Option<Arc<Geo>> {
        let id = self.selected?;
        if self.cooker.status(id).is_none() {
            let _ = self.cooker.cook(&self.graph, id);
        }
        self.cooker.status(id).and_then(|r| r.as_ref().ok().cloned())
    }

    /// The top of the right column: Parameters or Spreadsheet.
    pub(super) fn right_top_ui(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui.selectable_label(!self.sheet.open, "Parameters").clicked() {
                self.sheet.open = false;
            }
            if ui.selectable_label(self.sheet.open, "Spreadsheet").clicked() {
                self.sheet.open = true;
            }
        });
        if self.sheet.open && self.net.item.is_none() {
            self.sheet_ui(ui);
        } else {
            self.params_ui(ui);
        }
    }

    fn sheet_ui(&mut self, ui: &mut egui::Ui) {
        let Some(geo) = self.sheet_geo() else {
            ui.label(RichText::new("Select a node that cooks to see its points and polygons.").weak());
            return;
        };
        let name = self.selected.and_then(|id| self.graph.node(id)).map(|n| n.name.clone()).unwrap_or_default();
        ui.horizontal(|ui| {
            ui.label(RichText::new(&name).strong());
            let before = self.sheet.prims;
            ui.selectable_value(&mut self.sheet.prims, false, format!("Points ({})", geo.points.len()));
            ui.selectable_value(&mut self.sheet.prims, true, format!("Primitives ({})", geo.prims.len()));
            if before != self.sheet.prims {
                self.sheet.sort = None;
                self.sheet.pick = None;
            }
        });
        let prims = self.sheet.prims;
        let cols = if prims { prim_columns(&geo) } else { point_columns(&geo) };
        let n = if prims { geo.prims.len() } else { geo.points.len() };
        let key = Arc::as_ptr(&geo) as usize;
        let rows = match &self.sheet.cache {
            Some((k, p, s, r)) if *k == key && *p == prims && *s == self.sheet.sort => r.clone(),
            _ => {
                let r = sorted_rows(&cols, n, self.sheet.sort);
                self.sheet.cache = Some((key, prims, self.sheet.sort, r.clone()));
                r
            }
        };
        let w = 74.0;
        let row_h = 18.0;
        let mut new_sort = None;
        let mut new_pick = None;
        // stay inside the panel's height (an unbounded table would grow the panel)
        let table_h = (ui.available_height() - 24.0).max(60.0);
        egui::ScrollArea::horizontal().id_salt("sheet_h").max_height(table_h).show(ui, |ui| {
            ui.horizontal(|ui| {
                for (c, col) in cols.iter().enumerate() {
                    let arrow = match self.sheet.sort {
                        Some((s, true)) if s == c => " v",
                        Some((s, false)) if s == c => " ^",
                        _ => "",
                    };
                    let b = ui.add_sized([w, row_h], egui::Button::new(RichText::new(format!("{}{arrow}", col.title)).small().strong()).frame(false));
                    if b.on_hover_text("Click to sort").clicked() {
                        new_sort = Some(match self.sheet.sort {
                            Some((s, false)) if s == c => Some((c, true)),
                            Some((s, true)) if s == c => None,
                            _ => Some((c, false)),
                        });
                    }
                }
            });
            ui.separator();
            egui::ScrollArea::vertical().id_salt("sheet_v").max_height((table_h - row_h - 12.0).max(40.0)).auto_shrink([false, false]).show_rows(ui, row_h, rows.len(), |ui, range| {
                for r in range {
                    let i = rows[r];
                    let picked = self.sheet.pick == Some((prims, i));
                    let resp = ui.horizontal(|ui| {
                        for col in &cols {
                            let v = (col.get)(i);
                            let text = if col.int { format!("{}", v as i64) } else { format!("{v:.4}") };
                            let mut rt = RichText::new(text).monospace().small();
                            if picked {
                                rt = rt.color(Color32::from_rgb(255, 230, 120));
                            }
                            ui.add_sized([w, row_h], egui::Label::new(rt).truncate());
                        }
                    });
                    let click = ui.interact(resp.response.rect, Id::new(("sheet_row", r)), Sense::click());
                    if picked {
                        ui.painter().rect_stroke(resp.response.rect.expand(1.0), 2, Stroke::new(1.0_f32, Color32::from_rgb(255, 230, 120)), egui::StrokeKind::Inside);
                    }
                    if click.clicked() {
                        new_pick = Some(if picked { None } else { Some((prims, i)) });
                    }
                }
            });
        });
        if let Some(s) = new_sort {
            self.sheet.sort = s;
        }
        if let Some(p) = new_pick {
            self.sheet.pick = p;
        }
        if n == 0 {
            ui.label(RichText::new("No elements.").weak());
        }
        ui.add_space(2.0);
        ui.label(RichText::new("Click a row to highlight it in the viewport.").small().weak());
    }

    /// Draws the picked point / polygon over the viewport.
    pub(super) fn sheet_highlight(&mut self, painter: &egui::Painter, view: &View) {
        let Some((prims, i)) = self.sheet.pick else { return };
        if !self.sheet.open {
            return;
        }
        let Some(geo) = self.sheet_geo() else { return };
        let col = Color32::from_rgb(255, 230, 120);
        if !prims {
            if let Some(p) = geo.points.get(i).and_then(|p| view.project(*p)) {
                painter.circle_stroke(p, 7.0, Stroke::new(2.0_f32, col));
                painter.circle_filled(p, 2.5, col);
                painter.text(p + vec2(9.0, -9.0), egui::Align2::LEFT_BOTTOM, format!("point {i}"), egui::FontId::proportional(12.0), col);
            }
        } else if let Some(prim) = geo.prims.get(i) {
            let pts: Vec<egui::Pos2> = prim.verts.iter().filter_map(|v| view.project(geo.points[*v as usize])).collect();
            if pts.len() == prim.verts.len() && pts.len() >= 2 {
                let mut line = pts.clone();
                if prim.closed {
                    line.push(pts[0]);
                }
                painter.add(egui::Shape::line(line, Stroke::new(2.5_f32, col)));
                if let Some(c) = view.project(geo.centroid(prim)) {
                    painter.text(c, egui::Align2::CENTER_CENTER, format!("prim {i}"), egui::FontId::proportional(12.0), col);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops;
    use glam::Vec3;

    #[test]
    fn columns_cover_position_and_attributes() {
        let g = ops::scatter(&crate::prims::make_grid(2.0, 2.0, Vec3::ZERO, 1, 1), 5, 1).unwrap();
        let cols = point_columns(&g);
        let titles: Vec<&str> = cols.iter().map(|c| c.title.as_str()).collect();
        assert_eq!(titles, ["#", "P[x]", "P[y]", "P[z]", "N[x]", "N[y]", "N[z]", "pscale"]);
        assert_eq!((cols[2].get)(3), g.points[3].y);
        assert_eq!((cols[7].get)(0), 1.0);
        let b = crate::prims::make_box(Vec3::ONE, Vec3::ZERO, 1);
        let pc = prim_columns(&b);
        assert_eq!((pc[1].get)(0), 4.0);
        assert!(((pc[6].get)(0) - 1.0).abs() < 1e-5, "unit box faces have area 1");
    }

    #[test]
    fn sorting_is_stable_both_ways() {
        let g = ops::attrib_randomize(&crate::prims::make_box(Vec3::ONE, Vec3::ZERO, 2), "w", false, Vec3::ZERO, Vec3::ONE, 4).unwrap();
        let cols = point_columns(&g);
        let w = cols.iter().position(|c| c.title == "w").unwrap();
        let n = g.points.len();
        let up = sorted_rows(&cols, n, Some((w, false)));
        let down = sorted_rows(&cols, n, Some((w, true)));
        let vals = |r: &[usize]| r.iter().map(|i| (cols[w].get)(*i)).collect::<Vec<_>>();
        assert!(vals(&up).windows(2).all(|p| p[0] <= p[1]));
        assert!(vals(&down).windows(2).all(|p| p[0] >= p[1]));
        assert_eq!(sorted_rows(&cols, n, None), (0..n).collect::<Vec<_>>());
    }
}
