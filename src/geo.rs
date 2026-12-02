//! Polygon geometry: points plus polygon / polyline primitives. This is the data
//! that flows along the wires of the node network.
//!
//! Conventions: Y is up, closed polygons wind counter-clockwise when seen from
//! outside (right-hand rule gives the outward normal).

use glam::{Mat3, Mat4, Vec3};
use std::collections::{BTreeMap, HashMap};

pub const DEFAULT_COLOR: [f32; 3] = [0.80, 0.80, 0.82];

#[derive(Clone, Debug, PartialEq)]
pub struct Prim {
    pub verts: Vec<u32>,
    /// `true` for a closed polygon, `false` for an open polyline.
    pub closed: bool,
    pub color: [f32; 3],
}

/// Values of one point attribute, one per point.
#[derive(Clone, Debug, PartialEq)]
pub enum AttrData {
    Float(Vec<f32>),
    Vec3(Vec<Vec3>),
}

impl AttrData {
    pub fn len(&self) -> usize {
        match self {
            AttrData::Float(v) => v.len(),
            AttrData::Vec3(v) => v.len(),
        }
    }

    pub fn is_vector(&self) -> bool {
        matches!(self, AttrData::Vec3(_))
    }

    /// The value new points get: 1 for `pscale`, -1 for `piece` (not part of any Voronoi
    /// piece, so merged scenery doesn't join piece 0), 0 otherwise.
    pub fn default_for(name: &str) -> f32 {
        match name {
            "pscale" => 1.0,
            "piece" => -1.0,
            _ => 0.0,
        }
    }

    /// An attribute of the same type as `like`, filled with defaults.
    pub fn filled(like: &AttrData, name: &str, n: usize) -> AttrData {
        let d = Self::default_for(name);
        match like {
            AttrData::Float(_) => AttrData::Float(vec![d; n]),
            AttrData::Vec3(_) => AttrData::Vec3(vec![Vec3::splat(d); n]),
        }
    }

    fn push_default(&mut self, name: &str) {
        let d = Self::default_for(name);
        match self {
            AttrData::Float(v) => v.push(d),
            AttrData::Vec3(v) => v.push(Vec3::splat(d)),
        }
    }

    fn extend_from(&mut self, other: Option<&AttrData>, name: &str, n: usize) {
        match (self, other) {
            (AttrData::Float(a), Some(AttrData::Float(b))) => a.extend_from_slice(b),
            (AttrData::Vec3(a), Some(AttrData::Vec3(b))) => a.extend_from_slice(b),
            (me, _) => {
                for _ in 0..n {
                    me.push_default(name);
                }
            }
        }
    }

    /// The values at the given point indices, in that order.
    pub fn gather(&self, idx: &[usize]) -> AttrData {
        match self {
            AttrData::Float(v) => AttrData::Float(idx.iter().map(|&i| v[i]).collect()),
            AttrData::Vec3(v) => AttrData::Vec3(idx.iter().map(|&i| v[i]).collect()),
        }
    }

    pub fn float(&self, i: usize) -> f32 {
        match self {
            AttrData::Float(v) => v[i],
            AttrData::Vec3(v) => v[i].x,
        }
    }

    pub fn vec3(&self, i: usize) -> Vec3 {
        match self {
            AttrData::Float(v) => Vec3::splat(v[i]),
            AttrData::Vec3(v) => v[i],
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Geo {
    pub points: Vec<Vec3>,
    pub prims: Vec<Prim>,
    /// Point attributes (`N`, `pscale`, user attributes), one value per point.
    pub attrs: BTreeMap<String, AttrData>,
}

impl Geo {
    pub fn add_point(&mut self, p: Vec3) -> u32 {
        self.points.push(p);
        for (name, a) in self.attrs.iter_mut() {
            a.push_default(name);
        }
        (self.points.len() - 1) as u32
    }

    /// Sets a point attribute; it must have one value per point.
    pub fn set_attr(&mut self, name: &str, data: AttrData) -> Result<(), String> {
        if data.len() != self.points.len() {
            return Err(format!("attribute {name} has {} values for {} points", data.len(), self.points.len()));
        }
        self.attrs.insert(name.to_string(), data);
        Ok(())
    }

    /// Every attribute has exactly one value per point.
    pub fn attrs_consistent(&self) -> bool {
        self.attrs.values().all(|a| a.len() == self.points.len())
    }

    pub fn add_poly(&mut self, verts: Vec<u32>) {
        self.prims.push(Prim { verts, closed: true, color: DEFAULT_COLOR });
    }

    pub fn add_polyline(&mut self, verts: Vec<u32>) {
        self.prims.push(Prim { verts, closed: false, color: DEFAULT_COLOR });
    }

    pub fn polygon_count(&self) -> usize {
        self.prims.iter().filter(|p| p.closed).count()
    }

    pub fn merge(&mut self, other: &Geo) {
        let off = self.points.len() as u32;
        let (n0, n1) = (self.points.len(), other.points.len());
        // attributes only the other side has start with defaults here
        for (name, a) in &other.attrs {
            if !self.attrs.contains_key(name) {
                self.attrs.insert(name.clone(), AttrData::filled(a, name, n0));
            }
        }
        for (name, a) in self.attrs.iter_mut() {
            a.extend_from(other.attrs.get(name), name, n1);
        }
        self.points.extend_from_slice(&other.points);
        self.prims.extend(other.prims.iter().map(|p| Prim {
            verts: p.verts.iter().map(|v| v + off).collect(),
            closed: p.closed,
            color: p.color,
        }));
    }

    /// Applies an affine transform. A mirroring transform flips the winding so
    /// normals keep pointing outwards.
    pub fn transform(&mut self, m: Mat4) {
        for p in &mut self.points {
            *p = m.transform_point3(*p);
        }
        if let Some(AttrData::Vec3(n)) = self.attrs.get_mut("N") {
            let nm = Mat3::from_mat4(m).inverse().transpose();
            for v in n.iter_mut() {
                *v = (nm * *v).normalize_or_zero();
            }
        }
        if Mat3::from_mat4(m).determinant() < 0.0 {
            self.reverse();
        }
    }

    pub fn reverse(&mut self) {
        for p in &mut self.prims {
            if p.closed {
                p.verts.reverse();
            }
        }
    }

    pub fn bounds(&self) -> Option<(Vec3, Vec3)> {
        let first = *self.points.first()?;
        Some(self.points.iter().fold((first, first), |(a, b), p| (a.min(*p), b.max(*p))))
    }

    /// Unnormalized Newell normal: its length is twice the polygon area.
    pub fn newell(&self, prim: &Prim) -> Vec3 {
        let mut n = Vec3::ZERO;
        let k = prim.verts.len();
        for i in 0..k {
            let a = self.points[prim.verts[i] as usize];
            let b = self.points[prim.verts[(i + 1) % k] as usize];
            n.x += (a.y - b.y) * (a.z + b.z);
            n.y += (a.z - b.z) * (a.x + b.x);
            n.z += (a.x - b.x) * (a.y + b.y);
        }
        n
    }

    pub fn poly_normal(&self, prim: &Prim) -> Vec3 {
        self.newell(prim).normalize_or_zero()
    }

    pub fn centroid(&self, prim: &Prim) -> Vec3 {
        if prim.verts.is_empty() {
            return Vec3::ZERO;
        }
        prim.verts.iter().map(|&v| self.points[v as usize]).sum::<Vec3>() / prim.verts.len() as f32
    }

    /// Fan triangulation of every closed polygon: (primitive index, triangle).
    pub fn triangles(&self) -> Vec<(usize, [u32; 3])> {
        let mut out = Vec::new();
        for (pi, p) in self.prims.iter().enumerate() {
            if !p.closed || p.verts.len() < 3 {
                continue;
            }
            for i in 1..p.verts.len() - 1 {
                out.push((pi, [p.verts[0], p.verts[i], p.verts[i + 1]]));
            }
        }
        out
    }

    /// Area-weighted point normals (points not on any polygon get +Y).
    pub fn point_normals(&self) -> Vec<Vec3> {
        let mut n = vec![Vec3::ZERO; self.points.len()];
        for p in self.prims.iter().filter(|p| p.closed && p.verts.len() >= 3) {
            let fn_ = self.newell(p);
            for &v in &p.verts {
                n[v as usize] += fn_;
            }
        }
        n.into_iter().map(|v| v.normalize_or(Vec3::Y)).collect()
    }

    pub fn area(&self) -> f32 {
        self.prims.iter().filter(|p| p.closed).map(|p| self.newell(p).length() * 0.5).sum()
    }

    /// Signed volume (positive for a closed, outward-facing surface).
    pub fn volume(&self) -> f32 {
        self.triangles()
            .iter()
            .map(|(_, t)| {
                let [a, b, c] = t.map(|i| self.points[i as usize]);
                a.dot(b.cross(c)) / 6.0
            })
            .sum()
    }

    /// True when every edge is shared by exactly two polygons with opposite
    /// directions, i.e. a watertight, consistently oriented surface.
    pub fn is_closed_manifold(&self) -> bool {
        if self.prims.is_empty() || self.prims.iter().any(|p| !p.closed) {
            return false;
        }
        let mut edges: HashMap<(u32, u32), u32> = HashMap::new();
        for p in &self.prims {
            let k = p.verts.len();
            for i in 0..k {
                *edges.entry((p.verts[i], p.verts[(i + 1) % k])).or_insert(0) += 1;
            }
        }
        edges.iter().all(|(&(a, b), &c)| c == 1 && edges.get(&(b, a)) == Some(&1))
    }

    /// Merges points closer than `dist`, then drops degenerate primitives.
    /// Unreferenced points are kept (point clouds pass through untouched).
    pub fn fuse(&mut self, dist: f32) {
        let d = dist.max(1e-6);
        let cell = |p: Vec3| ((p.x / d).floor() as i64, (p.y / d).floor() as i64, (p.z / d).floor() as i64);
        let mut grid: HashMap<(i64, i64, i64), Vec<u32>> = HashMap::new();
        let mut new_pts: Vec<Vec3> = Vec::with_capacity(self.points.len());
        let mut first_of: Vec<usize> = Vec::with_capacity(self.points.len());
        let mut remap = vec![0u32; self.points.len()];
        for (i, &p) in self.points.iter().enumerate() {
            let c = cell(p);
            let mut found = None;
            'search: for dx in -1..=1 {
                for dy in -1..=1 {
                    for dz in -1..=1 {
                        if let Some(list) = grid.get(&(c.0 + dx, c.1 + dy, c.2 + dz)) {
                            for &j in list {
                                if new_pts[j as usize].distance(p) <= d {
                                    found = Some(j);
                                    break 'search;
                                }
                            }
                        }
                    }
                }
            }
            remap[i] = match found {
                Some(j) => j,
                None => {
                    let j = new_pts.len() as u32;
                    new_pts.push(p);
                    first_of.push(i);
                    grid.entry(c).or_default().push(j);
                    j
                }
            };
        }
        self.points = new_pts;
        // a welded point keeps the attributes of the first point merged into it
        for a in self.attrs.values_mut() {
            *a = a.gather(&first_of);
        }
        let mut prims = Vec::with_capacity(self.prims.len());
        for mut p in std::mem::take(&mut self.prims) {
            let mut v: Vec<u32> = Vec::with_capacity(p.verts.len());
            for &x in &p.verts {
                let y = remap[x as usize];
                if v.last() != Some(&y) {
                    v.push(y);
                }
            }
            if p.closed {
                while v.len() > 1 && v.first() == v.last() {
                    v.pop();
                }
            }
            let min = if p.closed { 3 } else { 2 };
            if v.len() >= min {
                p.verts = v;
                prims.push(p);
            }
        }
        self.prims = prims;
    }

    /// Flips closed polygons whose normal points towards `inner(centroid)`.
    pub fn orient_outward(&mut self, inner: impl Fn(Vec3) -> Vec3) {
        for i in 0..self.prims.len() {
            if !self.prims[i].closed {
                continue;
            }
            let n = self.newell(&self.prims[i]);
            let c = self.centroid(&self.prims[i]);
            if n.dot(c - inner(c)) < 0.0 {
                self.prims[i].verts.reverse();
            }
        }
    }

    pub fn set_color(&mut self, c: [f32; 3]) {
        for p in &mut self.prims {
            p.color = c;
        }
    }
}

/// Small deterministic random generator (xorshift64*), so procedural results
/// are repeatable for a given seed.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407) | 1)
    }

    pub fn next_u32(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        (x.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 32) as u32
    }

    /// Uniform in [0, 1].
    pub fn f32(&mut self) -> f32 {
        self.next_u32() as f32 / u32::MAX as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quad() -> Geo {
        let mut g = Geo::default();
        for p in [Vec3::ZERO, Vec3::X, Vec3::new(1.0, 1.0, 0.0), Vec3::Y] {
            g.add_point(p);
        }
        g.add_poly(vec![0, 1, 2, 3]);
        g
    }

    #[test]
    fn newell_normal_and_area() {
        let g = quad();
        assert!((g.poly_normal(&g.prims[0]) - Vec3::Z).length() < 1e-6);
        assert!((g.area() - 1.0).abs() < 1e-6);
    }

    #[test]
    fn mirror_transform_keeps_normals_outward() {
        let mut g = quad();
        g.transform(Mat4::from_scale(Vec3::new(1.0, 1.0, -1.0)));
        // the quad lies in z=0, so mirroring z leaves points, but the winding flips
        assert!((g.poly_normal(&g.prims[0]) + Vec3::Z).length() < 1e-6);
    }

    #[test]
    fn fuse_welds_and_drops_degenerate() {
        let mut g = quad();
        g.add_point(Vec3::new(1.0 + 1e-5, 0.0, 0.0));
        g.add_poly(vec![0, 1, 4]); // collapses to a segment
        g.fuse(1e-3);
        assert_eq!(g.points.len(), 4);
        assert_eq!(g.prims.len(), 1);
    }

    #[test]
    fn attributes_follow_points_through_edits() {
        let mut a = quad();
        a.set_attr("pscale", AttrData::Float(vec![2.0; 4])).unwrap();
        a.set_attr("N", AttrData::Vec3(vec![Vec3::Z; 4])).unwrap();
        assert!(a.set_attr("bad", AttrData::Float(vec![1.0])).is_err());
        // new points get defaults (pscale 1)
        let i = a.add_point(Vec3::ONE);
        assert_eq!(a.attrs["pscale"].float(i as usize), 1.0);
        a.points.pop();
        for v in a.attrs.values_mut() {
            *v = v.gather(&[0, 1, 2, 3]);
        }
        // merging with geometry that lacks the attribute fills defaults
        let mut m = quad();
        m.set_attr("Cd2", AttrData::Float(vec![5.0; 4])).unwrap();
        m.merge(&a);
        assert!(m.attrs_consistent());
        assert_eq!(m.attrs["pscale"].float(0), 1.0);
        assert_eq!(m.attrs["pscale"].float(4), 2.0);
        assert_eq!(m.attrs["Cd2"].float(5), 0.0);
        // a rotation turns normals with it
        let mut r = a.clone();
        r.transform(Mat4::from_rotation_x(std::f32::consts::FRAC_PI_2));
        assert!((r.attrs["N"].vec3(0) - Vec3::new(0.0, -1.0, 0.0)).length() < 1e-5);
        // welding keeps one value per point
        let mut w = a.clone();
        w.merge(&a);
        w.fuse(1e-4);
        assert_eq!(w.points.len(), 4);
        assert!(w.attrs_consistent());
    }

    #[test]
    fn rng_is_deterministic() {
        let a: Vec<u32> = { let mut r = Rng::new(7); (0..5).map(|_| r.next_u32()).collect() };
        let b: Vec<u32> = { let mut r = Rng::new(7); (0..5).map(|_| r.next_u32()).collect() };
        assert_eq!(a, b);
        let mut r = Rng::new(1);
        assert!((0..100).map(|_| r.f32()).all(|v| (0.0..=1.0).contains(&v)));
    }
}
