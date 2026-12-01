//! Node types: their parameters (serialized into the network file), inputs
//! and the cook function that turns input geometry into output geometry.

use crate::geo::Geo;
use crate::{io, ops, prims};
use glam::Vec3;
use serde::{Deserialize, Serialize};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type")]
pub enum NodeKind {
    Box { size: [f32; 3], center: [f32; 3], divisions: u32 },
    Sphere { radius: f32, center: [f32; 3], rows: u32, cols: u32 },
    Tube { radius_bottom: f32, radius_top: f32, height: f32, center: [f32; 3], cols: u32, rows: u32, caps: bool },
    Torus { radius_major: f32, radius_minor: f32, center: [f32; 3], rows: u32, cols: u32 },
    Grid { size: [f32; 2], center: [f32; 3], rows: u32, cols: u32 },
    Circle { radius: f32, divisions: u32, center: [f32; 3] },
    Line { origin: [f32; 3], direction: [f32; 3], length: f32, points: u32 },
    /// A smooth curve through control points.
    Curve { points: Vec<[f32; 3]>, closed: bool, smooth: u32 },
    File { path: String, reload: u32 },
    Transform { translate: [f32; 3], rotate: [f32; 3], scale: [f32; 3], uniform: f32 },
    Mountain { height: f32, frequency: f32, offset: [f32; 3], octaves: u32, seed: u32 },
    Twist { angle: f32 },
    Subdivide { iterations: u32 },
    PolyExtrude { distance: f32, inset: f32, output_back: bool },
    PolyBevel { distance: f32, segments: u32 },
    /// Breaks a solid into Voronoi pieces around `count` random points (or input 2's points).
    VoronoiFracture { count: u32, seed: u32, inner_color: [f32; 3] },
    /// Profile (input 2, or a circle) swept along a path (input 1).
    Sweep { radius: f32, divisions: u32, twist: f32, end_scale: f32, caps: bool },
    Revolve { axis: u32, angle: f32, divisions: u32, caps: bool },
    /// 0 union, 1 subtract (A minus B), 2 intersect
    Boolean { operation: u32 },
    Color { color: [f32; 3], random: bool, seed: u32 },
    Mirror { axis: u32, keep_original: bool },
    Fuse { distance: f32 },
    Reverse,
    Normal,
    AttribCreate { name: String, vector: bool, value: [f32; 3] },
    AttribRandomize { name: String, vector: bool, min: [f32; 3], max: [f32; 3], seed: u32 },
    /// Per-point expression: sets `target` ("P.y", "pscale", "N.x", a new attribute) on every point.
    PointExpression { target: String, expr: String },
    Scatter { count: u32, seed: u32 },
    CopyToPoints {
        scale: f32,
        scale_jitter: f32,
        seed: u32,
        /// Turn each copy so its +Y follows the target point's N (off in older files).
        #[serde(default)]
        align: bool,
    },
    CopyTransform { copies: u32, translate: [f32; 3], rotate: [f32; 3], scale: f32 },
    Merge,
    Switch { index: u32 },
    Null,
    /// A node containing its own network; `params` are its promoted parameters and
    /// `asset` names the library asset it is an instance of.
    Subnet {
        #[serde(default)]
        asset: Option<String>,
        graph: Box<crate::graph::Graph>,
        #[serde(default)]
        params: std::collections::BTreeMap<String, f32>,
    },
    /// Inside a subnet: the geometry wired into the subnet's input `index` (0 = first).
    SubnetInput { index: u32 },
}

/// A new subnet: input1 -> OUT.
pub fn default_subnet() -> NodeKind {
    let mut g = crate::graph::Graph::default();
    let i = g.add(NodeKind::SubnetInput { index: 0 }, [0.0, 0.0]);
    g.rename(i, "input1");
    let o = g.add(NodeKind::Null, [0.0, 80.0]);
    g.rename(o, "OUT");
    let _ = g.connect(i, o, 0);
    g.display = Some(o);
    NodeKind::Subnet { asset: None, graph: Box::new(g), params: Default::default() }
}

/// What a node accepts on its input side.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Inputs {
    /// Fixed inputs, with a label for each.
    Fixed(&'static [&'static str]),
    /// Any number of inputs (an empty slot is always offered at the end).
    Variadic,
}

pub const CATEGORIES: [&str; 5] = ["Generate", "Modify", "Attribute", "Copy", "Combine"];

impl NodeKind {
    /// Every node type with its default parameters, in menu order.
    pub fn catalog() -> Vec<NodeKind> {
        use NodeKind::*;
        vec![
            Box { size: [1.0, 1.0, 1.0], center: [0.0, 0.5, 0.0], divisions: 1 },
            Sphere { radius: 0.5, center: [0.0, 0.5, 0.0], rows: 16, cols: 24 },
            Tube { radius_bottom: 0.5, radius_top: 0.5, height: 1.0, center: [0.0, 0.5, 0.0], cols: 24, rows: 1, caps: true },
            Torus { radius_major: 1.0, radius_minor: 0.25, center: [0.0, 0.25, 0.0], rows: 16, cols: 32 },
            Grid { size: [4.0, 4.0], center: [0.0, 0.0, 0.0], rows: 10, cols: 10 },
            Circle { radius: 0.5, divisions: 24, center: [0.0, 0.0, 0.0] },
            Line { origin: [0.0, 0.0, 0.0], direction: [0.0, 1.0, 0.0], length: 1.0, points: 10 },
            Curve { points: vec![[0.0, 0.0, 0.0], [0.6, 0.5, 0.0], [0.0, 1.0, 0.4], [0.5, 1.6, 0.0]], closed: false, smooth: 8 },
            File { path: String::new(), reload: 0 },
            Transform { translate: [0.0; 3], rotate: [0.0; 3], scale: [1.0; 3], uniform: 1.0 },
            Mountain { height: 0.3, frequency: 1.0, offset: [0.0; 3], octaves: 4, seed: 0 },
            Twist { angle: 90.0 },
            Subdivide { iterations: 1 },
            PolyExtrude { distance: 0.2, inset: 0.0, output_back: false },
            PolyBevel { distance: 0.05, segments: 1 },
            VoronoiFracture { count: 20, seed: 1, inner_color: [0.55, 0.5, 0.45] },
            Sweep { radius: 0.1, divisions: 16, twist: 0.0, end_scale: 1.0, caps: true },
            Revolve { axis: 1, angle: 360.0, divisions: 32, caps: true },
            Boolean { operation: 1 },
            Color { color: [0.9, 0.55, 0.2], random: false, seed: 0 },
            Mirror { axis: 0, keep_original: true },
            Fuse { distance: 0.001 },
            Reverse,
            Normal,
            AttribCreate { name: "pscale".into(), vector: false, value: [1.0, 0.0, 0.0] },
            AttribRandomize { name: "pscale".into(), vector: false, min: [0.5; 3], max: [1.5; 3], seed: 0 },
            PointExpression { target: "P.y".into(), expr: "@P.y + 0.2 * sin($TX * 4)".into() },
            Scatter { count: 100, seed: 0 },
            CopyToPoints { scale: 1.0, scale_jitter: 0.0, seed: 0, align: true },
            CopyTransform { copies: 5, translate: [1.0, 0.0, 0.0], rotate: [0.0; 3], scale: 1.0 },
            Merge,
            Switch { index: 0 },
            Null,
            default_subnet(),
            SubnetInput { index: 0 },
        ]
    }

    #[allow(dead_code)] // used by tests and the scripting / copilot layer
    pub fn from_type_name(name: &str) -> Option<NodeKind> {
        Self::catalog().into_iter().find(|k| k.type_name().eq_ignore_ascii_case(name))
    }

    pub fn type_name(&self) -> &'static str {
        use NodeKind::*;
        match self {
            Box { .. } => "Box",
            Sphere { .. } => "Sphere",
            Tube { .. } => "Tube",
            Torus { .. } => "Torus",
            Grid { .. } => "Grid",
            Circle { .. } => "Circle",
            Line { .. } => "Line",
            Curve { .. } => "Curve",
            File { .. } => "File",
            Transform { .. } => "Transform",
            Mountain { .. } => "Mountain",
            Twist { .. } => "Twist",
            Subdivide { .. } => "Subdivide",
            PolyExtrude { .. } => "PolyExtrude",
            PolyBevel { .. } => "PolyBevel",
            VoronoiFracture { .. } => "VoronoiFracture",
            Sweep { .. } => "Sweep",
            Revolve { .. } => "Revolve",
            Boolean { .. } => "Boolean",
            Color { .. } => "Color",
            Mirror { .. } => "Mirror",
            Fuse { .. } => "Fuse",
            Reverse => "Reverse",
            Normal => "Normal",
            AttribCreate { .. } => "AttribCreate",
            AttribRandomize { .. } => "AttribRandomize",
            PointExpression { .. } => "PointExpression",
            Scatter { .. } => "Scatter",
            CopyToPoints { .. } => "CopyToPoints",
            CopyTransform { .. } => "CopyTransform",
            Merge => "Merge",
            Switch { .. } => "Switch",
            Null => "Null",
            Subnet { .. } => "Subnet",
            SubnetInput { .. } => "SubnetInput",
        }
    }

    pub fn category(&self) -> &'static str {
        use NodeKind::*;
        match self {
            Box { .. } | Sphere { .. } | Tube { .. } | Torus { .. } | Grid { .. } | Circle { .. } | Line { .. } | Curve { .. } | File { .. } => "Generate",
            Boolean { .. } => "Combine",
            Scatter { .. } | CopyToPoints { .. } | CopyTransform { .. } => "Copy",
            Normal | AttribCreate { .. } | AttribRandomize { .. } | PointExpression { .. } => "Attribute",
            Merge | Switch { .. } | Null | Subnet { .. } | SubnetInput { .. } => "Combine",
            _ => "Modify",
        }
    }

    pub fn description(&self) -> &'static str {
        use NodeKind::*;
        match self {
            Box { .. } => "A box with optional face divisions",
            Sphere { .. } => "A polar sphere",
            Tube { .. } => "A tube, cylinder or cone along Y",
            Torus { .. } => "A ring-shaped torus",
            Grid { .. } => "A flat grid of quads on the ground plane",
            Circle { .. } => "A filled circle polygon",
            Line { .. } => "An open polyline",
            Curve { .. } => "A smooth curve through control points (open or closed)",
            File { .. } => "Loads an OBJ or STL file",
            Transform { .. } => "Translate, rotate and scale",
            Mountain { .. } => "Displaces points by fractal noise",
            Twist { .. } => "Twists around the Y axis",
            Subdivide { .. } => "Catmull-Clark smoothing subdivision",
            PolyExtrude { .. } => "Extrudes each polygon along its normal",
            PolyBevel { .. } => "Bevels every edge of a closed mesh (1 segment = chamfer, more = rounded)",
            VoronoiFracture { .. } => "Breaks a closed solid into Voronoi pieces (cracks, rubble, shattered glass); writes piece and center",
            Sweep { .. } => "Sweeps a profile (input 2, or a circle) along a path curve (input 1)",
            Revolve { .. } => "Spins a profile curve around an axis (vases, wheels, bottles)",
            Boolean { .. } => "Union, subtract (A minus B) or intersect two closed meshes",
            Color { .. } => "Sets a colour, or random colours per polygon",
            Mirror { .. } => "Mirrors across the X, Y or Z plane",
            Fuse { .. } => "Welds points that are close together",
            Reverse => "Flips polygon winding (normals)",
            Normal => "Computes point normals into the N attribute",
            AttribCreate { .. } => "Sets a point attribute to a constant",
            AttribRandomize { .. } => "Random point attribute values between min and max",
            PointExpression { .. } => "Sets P, a component or an attribute on every point from an expression ($PT, $TX, @attr)",
            Scatter { .. } => "Random points on the surface (with N and pscale)",
            CopyToPoints { .. } => "Copies input 1 onto the points of input 2, using their pscale and N",
            CopyTransform { .. } => "Makes copies with a cumulative transform",
            Merge => "Combines any number of inputs",
            Switch { .. } => "Passes through one of its inputs",
            Null => "Does nothing; a handy output marker",
            Subnet { .. } => "A node holding its own network (dive in with I or double-click)",
            SubnetInput { .. } => "Inside a subnet: the geometry wired into the subnet's input",
        }
    }

    pub fn inputs(&self) -> Inputs {
        use NodeKind::*;
        match self {
            Box { .. } | Sphere { .. } | Tube { .. } | Torus { .. } | Grid { .. } | Circle { .. } | Line { .. } | Curve { .. } | File { .. } => Inputs::Fixed(&[]),
            Boolean { .. } => Inputs::Fixed(&["A", "B"]),
            Sweep { .. } => Inputs::Fixed(&["Path", "Profile (optional)"]),
            Revolve { .. } => Inputs::Fixed(&["Profile"]),
            VoronoiFracture { .. } => Inputs::Fixed(&["Geometry", "Points (optional)"]),
            CopyToPoints { .. } => Inputs::Fixed(&["Geometry to copy", "Target points"]),
            Merge | Switch { .. } | Subnet { .. } => Inputs::Variadic,
            SubnetInput { .. } => Inputs::Fixed(&[]),
            _ => Inputs::Fixed(&["Input"]),
        }
    }

    /// Does the node read the frame by itself (not through a parameter expression)?
    pub fn uses_time(&self) -> bool {
        match self {
            NodeKind::PointExpression { expr, .. } => crate::expr::uses_time(expr),
            NodeKind::Subnet { graph, .. } => graph.uses_time(),
            _ => false,
        }
    }

    /// Hash of anything outside the parameters that changes the result
    /// (the File node's timestamp), so edits on disk trigger a recook.
    pub fn hash_external(&self, h: &mut impl Hasher) {
        if let NodeKind::File { path, .. } = self {
            if let Ok(t) = std::fs::metadata(path).and_then(|m| m.modified()) {
                t.hash(h);
            }
        }
        if let NodeKind::Subnet { graph, .. } = self {
            for n in &graph.nodes {
                n.kind.hash_external(h);
            }
        }
    }
}

fn v3(a: [f32; 3]) -> Vec3 {
    Vec3::from_array(a)
}

fn input<'a>(inputs: &'a [Option<Arc<Geo>>], i: usize) -> Result<&'a Geo, String> {
    inputs.get(i).and_then(|g| g.as_deref()).ok_or_else(|| format!("input {} is not connected", i + 1))
}

/// Runs one node at frame 1.
#[cfg(test)]
pub fn cook(kind: &NodeKind, inputs: &[Option<Arc<Geo>>]) -> Result<Geo, String> {
    cook_at(kind, inputs, 1.0)
}

/// Runs one node at a frame (only per-point expressions read it directly).
pub fn cook_at(kind: &NodeKind, inputs: &[Option<Arc<Geo>>], frame: f32) -> Result<Geo, String> {
    use NodeKind::*;
    let g = match kind {
        Box { size, center, divisions } => prims::make_box(v3(*size), v3(*center), *divisions),
        Sphere { radius, center, rows, cols } => prims::make_sphere(*radius, v3(*center), *rows, *cols),
        Tube { radius_bottom, radius_top, height, center, cols, rows, caps } => {
            prims::make_tube(*radius_bottom, *radius_top, *height, v3(*center), *cols, *rows, *caps)
        }
        Torus { radius_major, radius_minor, center, rows, cols } => prims::make_torus(*radius_major, *radius_minor, v3(*center), *rows, *cols),
        Grid { size, center, rows, cols } => prims::make_grid(size[0], size[1], v3(*center), *rows, *cols),
        Circle { radius, divisions, center } => prims::make_circle(*radius, *divisions, v3(*center)),
        Line { origin, direction, length, points } => prims::make_line(v3(*origin), v3(*direction), *length, *points),
        Curve { points, closed, smooth } => crate::shape_ops::make_curve(points, *closed, *smooth)?,
        File { path, .. } => {
            if path.trim().is_empty() {
                return Err("choose a file to load".into());
            }
            io::load_geometry(std::path::Path::new(path))?
        }
        Transform { translate, rotate, scale, uniform } => {
            let mut g = input(inputs, 0)?.clone();
            g.transform(ops::srt(v3(*translate), v3(*rotate), v3(*scale) * *uniform));
            g
        }
        Mountain { height, frequency, offset, octaves, seed } => ops::mountain(input(inputs, 0)?, *height, *frequency, v3(*offset), *octaves, *seed),
        Twist { angle } => ops::twist(input(inputs, 0)?, *angle),
        Subdivide { iterations } => {
            let mut g = input(inputs, 0)?.clone();
            let it = (*iterations).min(6);
            let corners: usize = g.prims.iter().filter(|p| p.closed).map(|p| p.verts.len()).sum();
            if corners.saturating_mul(4usize.pow(it.saturating_sub(1))) > ops::MAX_POINTS {
                return Err("too many polygons; lower the iterations".into());
            }
            for _ in 0..it {
                g = ops::subdivide(&g);
            }
            g
        }
        PolyExtrude { distance, inset, output_back } => ops::poly_extrude(input(inputs, 0)?, *distance, *inset, *output_back),
        PolyBevel { distance, segments } => crate::shape_ops::poly_bevel(input(inputs, 0)?, *distance, *segments)?,
        VoronoiFracture { count, seed, inner_color } => {
            let g = input(inputs, 0)?;
            let sites: Vec<Vec3> = match inputs.get(1).and_then(|o| o.as_deref()) {
                Some(pts) => pts.points.clone(),
                None => match g.bounds() {
                    Some((mn, mx)) => {
                        let mut rng = crate::geo::Rng::new(*seed as u64);
                        (0..(*count).min(2000)).map(|_| mn + (mx - mn) * Vec3::new(rng.f32(), rng.f32(), rng.f32())).collect()
                    }
                    None => vec![],
                },
            };
            if sites.len() > 2000 {
                return Err(format!("{} fracture points is too many (2000 at most)", sites.len()));
            }
            crate::csg::voronoi_fracture(g, &sites, *inner_color)?
        }
        Sweep { radius, divisions, twist, end_scale, caps } => {
            let profile = inputs.get(1).and_then(|g| g.as_deref());
            crate::shape_ops::sweep(input(inputs, 0)?, profile, *radius, *divisions, *twist, *end_scale, *caps)?
        }
        Revolve { axis, angle, divisions, caps } => crate::shape_ops::revolve(input(inputs, 0)?, *axis, *angle, *divisions, *caps)?,
        Boolean { operation } => {
            let op = match operation {
                0 => crate::csg::BoolOp::Union,
                2 => crate::csg::BoolOp::Intersect,
                _ => crate::csg::BoolOp::Subtract,
            };
            crate::csg::boolean(input(inputs, 0)?, input(inputs, 1)?, op)?
        }
        Color { color, random, seed } => {
            let mut g = input(inputs, 0)?.clone();
            if *random {
                ops::random_colors(&mut g, *seed);
            } else {
                g.set_color(*color);
            }
            g
        }
        Mirror { axis, keep_original } => ops::mirror(input(inputs, 0)?, *axis, *keep_original),
        Fuse { distance } => {
            let mut g = input(inputs, 0)?.clone();
            g.fuse(*distance);
            g
        }
        Reverse => {
            let mut g = input(inputs, 0)?.clone();
            g.reverse();
            g
        }
        Normal => ops::compute_normals(input(inputs, 0)?),
        AttribCreate { name, vector, value } => ops::attrib_create(input(inputs, 0)?, name, *vector, v3(*value))?,
        AttribRandomize { name, vector, min, max, seed } => ops::attrib_randomize(input(inputs, 0)?, name, *vector, v3(*min), v3(*max), *seed)?,
        PointExpression { target, expr } => ops::point_expression(input(inputs, 0)?, target, expr, frame)?,
        Scatter { count, seed } => ops::scatter(input(inputs, 0)?, *count, *seed)?,
        CopyToPoints { scale, scale_jitter, seed, align } => ops::copy_to_points(input(inputs, 0)?, input(inputs, 1)?, *scale, *scale_jitter, *seed, *align)?,
        CopyTransform { copies, translate, rotate, scale } => ops::copy_transform(input(inputs, 0)?, *copies, v3(*translate), v3(*rotate), *scale)?,
        Merge => {
            let mut g = Geo::default();
            for i in inputs.iter().flatten() {
                g.merge(i);
            }
            g
        }
        Switch { index } => {
            let connected: Vec<&Arc<Geo>> = inputs.iter().flatten().collect();
            match connected.get(*index as usize) {
                Some(g) => (***g).clone(),
                None if connected.is_empty() => return Err("connect at least one input".into()),
                None => return Err(format!("index {} is out of range (0..{})", index, connected.len() - 1)),
            }
        }
        Null => input(inputs, 0).cloned().unwrap_or_default(),
        Subnet { graph, params, .. } => {
            let mut inner = (**graph).clone();
            inner.parent_params = params.clone();
            let out = inner.output_node().ok_or("the subnet is empty")?;
            let mut c = crate::graph::Cooker::default();
            c.frame = frame;
            c.subnet_inputs = inputs.to_vec();
            let name = inner.node(out).map(|n| n.name.clone()).unwrap_or_default();
            (*c.cook(&inner, out).map_err(|e| format!("inside ({name}): {e}"))?).clone()
        }
        SubnetInput { .. } => return Err("SubnetInput only works inside a subnet".into()),
    };
    if !g.attrs_consistent() {
        return Err("internal error: a point attribute has the wrong number of values".into());
    }
    if g.points.len() > ops::MAX_POINTS {
        return Err(format!("{} points is over the {} point limit", g.points.len(), ops::MAX_POINTS));
    }
    Ok(g)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_names_are_unique_and_roundtrip() {
        let cat = NodeKind::catalog();
        for k in &cat {
            assert_eq!(NodeKind::from_type_name(k.type_name()).as_ref(), Some(k));
            assert!(CATEGORIES.contains(&k.category()));
            let json = serde_json::to_string(k).unwrap();
            let back: NodeKind = serde_json::from_str(&json).unwrap();
            assert_eq!(&back, k);
        }
        let mut names: Vec<_> = cat.iter().map(|k| k.type_name()).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), cat.len());
    }

    #[test]
    fn every_generator_cooks_without_inputs() {
        for k in NodeKind::catalog() {
            if k.inputs() == Inputs::Fixed(&[]) && !matches!(k, NodeKind::File { .. } | NodeKind::SubnetInput { .. }) {
                let g = cook(&k, &[]).unwrap_or_else(|e| panic!("{}: {e}", k.type_name()));
                assert!(!g.points.is_empty(), "{}", k.type_name());
            }
        }
    }

    #[test]
    fn every_modifier_cooks_on_a_box_or_reports_missing_input() {
        let b = Arc::new(cook(&NodeKind::from_type_name("Box").unwrap(), &[]).unwrap());
        for k in NodeKind::catalog() {
            if let Inputs::Fixed(labels) = k.inputs() {
                if labels.is_empty() {
                    continue;
                }
                assert!(cook(&k, &[]).is_err() || matches!(k, NodeKind::Null), "{} should need an input", k.type_name());
                let ins: Vec<Option<Arc<Geo>>> = labels.iter().map(|_| Some(b.clone())).collect();
                cook(&k, &ins).unwrap_or_else(|e| panic!("{}: {e}", k.type_name()));
            }
        }
    }

    #[test]
    fn switch_and_merge() {
        let a = Arc::new(cook(&NodeKind::from_type_name("Box").unwrap(), &[]).unwrap());
        let s = Arc::new(cook(&NodeKind::from_type_name("Sphere").unwrap(), &[]).unwrap());
        let ins = vec![Some(a.clone()), None, Some(s.clone())];
        let m = cook(&NodeKind::Merge, &ins).unwrap();
        assert_eq!(m.points.len(), a.points.len() + s.points.len());
        assert_eq!(cook(&NodeKind::Switch { index: 1 }, &ins).unwrap(), *s);
        assert!(cook(&NodeKind::Switch { index: 5 }, &ins).is_err());
    }

    #[test]
    fn older_copy_to_points_files_load_without_align() {
        let k: NodeKind = serde_json::from_str(r#"{"type":"CopyToPoints","scale":1.0,"scale_jitter":0.0,"seed":0}"#).unwrap();
        assert_eq!(k, NodeKind::CopyToPoints { scale: 1.0, scale_jitter: 0.0, seed: 0, align: false });
    }

    #[test]
    fn file_node_reports_problems() {
        assert!(cook(&NodeKind::File { path: String::new(), reload: 0 }, &[]).is_err());
        assert!(cook(&NodeKind::File { path: "nope.xyz".into(), reload: 0 }, &[]).is_err());
    }

    #[test]
    fn voronoi_fracture_node_uses_count_or_points() {
        let slab = Arc::new(cook(&NodeKind::Box { size: [6.0, 0.4, 6.0], center: [0.0, -0.2, 0.0], divisions: 1 }, &[]).unwrap());
        let pieces = |g: &Geo| match &g.attrs["piece"] {
            crate::geo::AttrData::Float(v) => v.iter().fold(0.0f32, |a, b| a.max(*b)) as usize + 1,
            _ => 0,
        };
        let k = NodeKind::VoronoiFracture { count: 15, seed: 4, inner_color: [0.5; 3] };
        let a = cook(&k, &[Some(slab.clone())]).unwrap();
        assert_eq!(pieces(&a), 15);
        assert_eq!(a, cook(&k, &[Some(slab.clone())]).unwrap(), "same seed, same cracks");
        assert!((a.volume() - slab.volume()).abs() < 1e-3 * slab.volume());
        // points from a Scatter on the top face: one piece per point
        let top = cook(&NodeKind::Grid { size: [6.0, 6.0], center: [0.0, 0.0, 0.0], rows: 2, cols: 2 }, &[]).unwrap();
        let pts = Arc::new(cook(&NodeKind::Scatter { count: 30, seed: 2 }, &[Some(Arc::new(top))]).unwrap());
        let b = cook(&k, &[Some(slab.clone()), Some(pts)]).unwrap();
        assert_eq!(pieces(&b), 30);
    }
}
