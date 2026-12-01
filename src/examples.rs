//! Built-in example networks (Examples menu), also used as test fixtures.

use crate::graph::{Graph, NodeId};
use crate::nodes::NodeKind;

pub type Example = (&'static str, fn() -> Graph);

pub const EXAMPLES: &[Example] = &[
    ("Scattered spheres on terrain", scattered_spheres),
    ("Spiral staircase", spiral_staircase),
    ("Twisted tower", twisted_tower),
    ("Smooth creature blob", creature_blob),
    ("Drilled plate (boolean, bevel)", drilled_plate),
    ("Vase (curve, revolve)", vase),
];

fn add(g: &mut Graph, kind: NodeKind, x: f32, y: f32) -> NodeId {
    g.add(kind, [x, y])
}

fn wire(g: &mut Graph, from: NodeId, to: NodeId, slot: usize) {
    g.connect(from, to, slot).expect("example wiring is valid");
}

pub fn scattered_spheres() -> Graph {
    use NodeKind::*;
    let mut g = Graph::default();
    let grid = add(&mut g, Grid { size: [6.0, 6.0], center: [0.0; 3], rows: 40, cols: 40 }, 0.0, 0.0);
    let mtn = add(&mut g, Mountain { height: 0.8, frequency: 0.5, offset: [0.0; 3], octaves: 4, seed: 3 }, 0.0, 70.0);
    let col = add(&mut g, Color { color: [0.42, 0.62, 0.36], random: false, seed: 0 }, 0.0, 140.0);
    let sc = add(&mut g, Scatter { count: 60, seed: 7 }, 170.0, 140.0);
    let sph = add(&mut g, Sphere { radius: 0.15, center: [0.0, 0.1, 0.0], rows: 10, cols: 16 }, 340.0, 70.0);
    let scol = add(&mut g, Color { color: [0.95, 0.55, 0.2], random: false, seed: 0 }, 340.0, 140.0);
    let copy = add(&mut g, CopyToPoints { scale: 1.0, scale_jitter: 0.5, seed: 1, align: true }, 260.0, 210.0);
    let merge = add(&mut g, Merge, 90.0, 280.0);
    let out = add(&mut g, Null, 90.0, 350.0);
    wire(&mut g, grid, mtn, 0);
    wire(&mut g, mtn, col, 0);
    wire(&mut g, mtn, sc, 0);
    wire(&mut g, sph, scol, 0);
    wire(&mut g, scol, copy, 0);
    wire(&mut g, sc, copy, 1);
    wire(&mut g, col, merge, 0);
    wire(&mut g, copy, merge, 1);
    wire(&mut g, merge, out, 0);
    g.rename(out, "OUT");
    g.display = Some(out);
    g
}

pub fn spiral_staircase() -> Graph {
    use NodeKind::*;
    let mut g = Graph::default();
    let step = add(&mut g, Box { size: [1.2, 0.1, 0.45], center: [0.0; 3], divisions: 1 }, 0.0, 0.0);
    let off = add(&mut g, Transform { translate: [0.85, 0.05, 0.0], rotate: [0.0; 3], scale: [1.0; 3], uniform: 1.0 }, 0.0, 70.0);
    let copies = add(&mut g, CopyTransform { copies: 28, translate: [0.0, 0.14, 0.0], rotate: [0.0, 14.0, 0.0], scale: 1.0 }, 0.0, 140.0);
    let col = add(&mut g, Color { color: [0.75, 0.55, 0.35], random: false, seed: 0 }, 0.0, 210.0);
    let pole = add(&mut g, Tube { radius_bottom: 0.25, radius_top: 0.25, height: 4.1, center: [0.0, 2.05, 0.0], cols: 32, rows: 1, caps: true }, 220.0, 140.0);
    let pcol = add(&mut g, Color { color: [0.55, 0.58, 0.65], random: false, seed: 0 }, 220.0, 210.0);
    let merge = add(&mut g, Merge, 100.0, 280.0);
    let out = add(&mut g, Null, 100.0, 350.0);
    wire(&mut g, step, off, 0);
    wire(&mut g, off, copies, 0);
    wire(&mut g, copies, col, 0);
    wire(&mut g, pole, pcol, 0);
    wire(&mut g, col, merge, 0);
    wire(&mut g, pcol, merge, 1);
    wire(&mut g, merge, out, 0);
    g.rename(out, "OUT");
    g.display = Some(out);
    g
}

pub fn twisted_tower() -> Graph {
    use NodeKind::*;
    let mut g = Graph::default();
    let b = add(&mut g, Box { size: [1.0, 4.0, 1.0], center: [0.0, 2.0, 0.0], divisions: 8 }, 0.0, 0.0);
    let ex = add(&mut g, PolyExtrude { distance: 0.06, inset: 0.25, output_back: false }, 0.0, 70.0);
    let tw = add(&mut g, Twist { angle: 180.0 }, 0.0, 140.0);
    let col = add(&mut g, Color { color: [0.6, 0.7, 0.9], random: true, seed: 4 }, 0.0, 210.0);
    wire(&mut g, b, ex, 0);
    wire(&mut g, ex, tw, 0);
    wire(&mut g, tw, col, 0);
    g.display = Some(col);
    g
}

pub fn creature_blob() -> Graph {
    use NodeKind::*;
    let mut g = Graph::default();
    let b = add(&mut g, Box { size: [1.4, 1.0, 1.0], center: [0.0, 0.8, 0.0], divisions: 2 }, 0.0, 0.0);
    let ex = add(&mut g, PolyExtrude { distance: 0.35, inset: 0.3, output_back: false }, 0.0, 70.0);
    let sub = add(&mut g, Subdivide { iterations: 2 }, 0.0, 140.0);
    let mtn = add(&mut g, Mountain { height: 0.08, frequency: 3.0, offset: [0.0; 3], octaves: 3, seed: 11 }, 0.0, 210.0);
    let col = add(&mut g, Color { color: [0.55, 0.75, 0.45], random: false, seed: 0 }, 0.0, 280.0);
    wire(&mut g, b, ex, 0);
    wire(&mut g, ex, sub, 0);
    wire(&mut g, sub, mtn, 0);
    wire(&mut g, mtn, col, 0);
    g.display = Some(col);
    g
}

pub fn drilled_plate() -> Graph {
    use NodeKind::*;
    let mut g = Graph::default();
    let plate = add(&mut g, Box { size: [3.0, 0.4, 2.0], center: [0.0, 0.2, 0.0], divisions: 1 }, 0.0, 0.0);
    let bevel = add(&mut g, PolyBevel { distance: 0.08, segments: 3 }, 0.0, 70.0);
    let drill = add(&mut g, Tube { radius_bottom: 0.25, radius_top: 0.25, height: 1.0, center: [-0.9, 0.2, 0.0], cols: 32, rows: 1, caps: true }, 220.0, 0.0);
    let row = add(&mut g, CopyTransform { copies: 3, translate: [0.9, 0.0, 0.0], rotate: [0.0; 3], scale: 1.0 }, 220.0, 70.0);
    let cut = add(&mut g, Boolean { operation: 1 }, 100.0, 140.0);
    let col = add(&mut g, Color { color: [0.62, 0.66, 0.72], random: false, seed: 0 }, 100.0, 210.0);
    let out = add(&mut g, Null, 100.0, 280.0);
    wire(&mut g, plate, bevel, 0);
    wire(&mut g, drill, row, 0);
    wire(&mut g, bevel, cut, 0);
    wire(&mut g, row, cut, 1);
    wire(&mut g, cut, col, 0);
    wire(&mut g, col, out, 0);
    g.rename(out, "OUT");
    g.display = Some(out);
    g
}

pub fn vase() -> Graph {
    use NodeKind::*;
    let mut g = Graph::default();
    let profile = add(
        &mut g,
        Curve { points: vec![[0.0, 0.0, 0.0], [0.45, 0.02, 0.0], [0.7, 0.5, 0.0], [0.4, 1.3, 0.0], [0.32, 1.75, 0.0], [0.45, 2.0, 0.0], [0.0, 2.0, 0.0]], closed: false, smooth: 10 },
        0.0,
        0.0,
    );
    let rev = add(&mut g, Revolve { axis: 1, angle: 360.0, divisions: 48, caps: true }, 0.0, 70.0);
    let col = add(&mut g, Color { color: [0.35, 0.55, 0.8], random: false, seed: 0 }, 0.0, 140.0);
    wire(&mut g, profile, rev, 0);
    wire(&mut g, rev, col, 0);
    g.display = Some(col);
    g
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::Cooker;

    #[test]
    fn every_example_cooks_cleanly() {
        for (name, make) in EXAMPLES {
            let g = make();
            let mut c = Cooker::default();
            let geo = c.cook(&g, g.display.unwrap()).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(!geo.prims.is_empty(), "{name}");
        }
    }

    #[test]
    fn new_shape_examples_are_watertight_solids() {
        for g in [drilled_plate(), vase()] {
            let geo = Cooker::default().cook(&g, g.display.unwrap()).unwrap();
            assert!(geo.is_closed_manifold());
            assert!(geo.volume() > 0.0);
        }
        // three holes of radius 0.25 through a 0.4 plate (minus a little bevel)
        let g = drilled_plate();
        let v = Cooker::default().cook(&g, g.display.unwrap()).unwrap().volume();
        assert!(v < 3.0 * 0.4 * 2.0 - 3.0 * 0.19 * 0.4 && v > 2.0, "{v}");
    }

    #[test]
    fn creature_blob_is_watertight() {
        let g = creature_blob();
        let geo = Cooker::default().cook(&g, g.display.unwrap()).unwrap();
        assert!(geo.is_closed_manifold());
        assert!(geo.volume() > 0.0);
    }
}
