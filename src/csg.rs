//! Boolean operations on closed polygon meshes using BSP trees (the classic csg.js
//! algorithm, in f64), adapted from Rust TinkerCad. Results are welded and their
//! T-junctions split so they come out watertight.

use crate::geo::Geo;
use glam::{DVec3, Vec3};
use std::collections::HashMap;

const EPS: f64 = 1e-5;
const COPLANAR: u8 = 0;
const FRONT: u8 = 1;
const BACK: u8 = 2;
const SPANNING: u8 = 3;

#[derive(Clone, Copy, Debug)]
struct Plane {
    n: DVec3,
    w: f64,
}

impl Plane {
    fn flip(&mut self) {
        self.n = -self.n;
        self.w = -self.w;
    }
}

#[derive(Clone, Debug)]
pub struct Poly {
    verts: Vec<DVec3>,
    plane: Plane,
    color: [f32; 3],
}

impl Poly {
    /// Plane from the Newell normal (robust to collinear first vertices).
    fn new(verts: Vec<DVec3>, color: [f32; 3]) -> Option<Poly> {
        let k = verts.len();
        if k < 3 {
            return None;
        }
        let mut n = DVec3::ZERO;
        for i in 0..k {
            let (a, b) = (verts[i], verts[(i + 1) % k]);
            n += DVec3::new((a.y - b.y) * (a.z + b.z), (a.z - b.z) * (a.x + b.x), (a.x - b.x) * (a.y + b.y));
        }
        let l = n.length();
        if l < 1e-14 {
            return None;
        }
        let n = n / l;
        let c = verts.iter().copied().sum::<DVec3>() / k as f64;
        Some(Poly { verts, plane: Plane { n, w: n.dot(c) }, color })
    }

    fn flip(&mut self) {
        self.verts.reverse();
        self.plane.flip();
    }
}

fn split(plane: &Plane, poly: Poly, cf: &mut Vec<Poly>, cb: &mut Vec<Poly>, f: &mut Vec<Poly>, b: &mut Vec<Poly>) {
    let mut ptype = 0u8;
    let types: Vec<u8> = poly
        .verts
        .iter()
        .map(|v| {
            let t = plane.n.dot(*v) - plane.w;
            let ty = if t < -EPS {
                BACK
            } else if t > EPS {
                FRONT
            } else {
                COPLANAR
            };
            ptype |= ty;
            ty
        })
        .collect();
    match ptype {
        COPLANAR => {
            if plane.n.dot(poly.plane.n) > 0.0 {
                cf.push(poly)
            } else {
                cb.push(poly)
            }
        }
        FRONT => f.push(poly),
        BACK => b.push(poly),
        _ => {
            let n = poly.verts.len();
            let mut fv = Vec::with_capacity(n + 1);
            let mut bv = Vec::with_capacity(n + 1);
            for i in 0..n {
                let j = (i + 1) % n;
                let (ti, tj) = (types[i], types[j]);
                let (vi, vj) = (poly.verts[i], poly.verts[j]);
                if ti != BACK {
                    fv.push(vi);
                }
                if ti != FRONT {
                    bv.push(vi);
                }
                if (ti | tj) == SPANNING {
                    let t = (plane.w - plane.n.dot(vi)) / plane.n.dot(vj - vi);
                    let v = vi.lerp(vj, t);
                    fv.push(v);
                    bv.push(v);
                }
            }
            if fv.len() >= 3 {
                f.push(Poly { verts: fv, plane: poly.plane, color: poly.color });
            }
            if bv.len() >= 3 {
                b.push(Poly { verts: bv, plane: poly.plane, color: poly.color });
            }
        }
    }
}

#[derive(Default)]
struct Node {
    plane: Option<Plane>,
    front: Option<Box<Node>>,
    back: Option<Box<Node>>,
    polys: Vec<Poly>,
}

impl Node {
    fn new(polys: Vec<Poly>) -> Node {
        let mut n = Node::default();
        n.build(polys);
        n
    }

    fn invert(&mut self) {
        for p in &mut self.polys {
            p.flip();
        }
        if let Some(pl) = &mut self.plane {
            pl.flip();
        }
        if let Some(f) = &mut self.front {
            f.invert();
        }
        if let Some(b) = &mut self.back {
            b.invert();
        }
        std::mem::swap(&mut self.front, &mut self.back);
    }

    fn clip_polygons(&self, polys: Vec<Poly>) -> Vec<Poly> {
        let Some(plane) = self.plane else { return polys };
        let (mut f, mut b) = (Vec::new(), Vec::new());
        let (mut cf, mut cb) = (Vec::new(), Vec::new());
        for p in polys {
            split(&plane, p, &mut cf, &mut cb, &mut f, &mut b);
            f.append(&mut cf);
            b.append(&mut cb);
        }
        let mut f = match &self.front {
            Some(n) => n.clip_polygons(f),
            None => f,
        };
        if let Some(n) = &self.back {
            f.extend(n.clip_polygons(b));
        }
        f
    }

    fn clip_to(&mut self, bsp: &Node) {
        self.polys = bsp.clip_polygons(std::mem::take(&mut self.polys));
        if let Some(f) = &mut self.front {
            f.clip_to(bsp);
        }
        if let Some(b) = &mut self.back {
            b.clip_to(bsp);
        }
    }

    fn all_polygons(&self, out: &mut Vec<Poly>) {
        out.extend(self.polys.iter().cloned());
        if let Some(f) = &self.front {
            f.all_polygons(out);
        }
        if let Some(b) = &self.back {
            b.all_polygons(out);
        }
    }

    fn into_polygons(self) -> Vec<Poly> {
        let mut v = Vec::new();
        self.all_polygons(&mut v);
        v
    }

    fn build(&mut self, polys: Vec<Poly>) {
        if polys.is_empty() {
            return;
        }
        let plane = *self.plane.get_or_insert(polys[0].plane);
        let (mut f, mut b) = (Vec::new(), Vec::new());
        let (mut cf, mut cb) = (Vec::new(), Vec::new());
        for p in polys {
            split(&plane, p, &mut cf, &mut cb, &mut f, &mut b);
        }
        self.polys.append(&mut cf);
        self.polys.append(&mut cb);
        if !f.is_empty() {
            self.front.get_or_insert_with(Default::default).build(f);
        }
        if !b.is_empty() {
            self.back.get_or_insert_with(Default::default).build(b);
        }
    }
}

fn bbox(polys: &[Poly]) -> (DVec3, DVec3) {
    let mut mn = DVec3::splat(f64::INFINITY);
    let mut mx = DVec3::splat(f64::NEG_INFINITY);
    for p in polys {
        for v in &p.verts {
            mn = mn.min(*v);
            mx = mx.max(*v);
        }
    }
    (mn, mx)
}

fn overlap(a: &[Poly], b: &[Poly]) -> bool {
    let (amn, amx) = bbox(a);
    let (bmn, bmx) = bbox(b);
    (0..3).all(|k| amn[k] <= bmx[k] + EPS && bmn[k] <= amx[k] + EPS)
}

fn union(a: Vec<Poly>, b: Vec<Poly>) -> Vec<Poly> {
    if a.is_empty() {
        return b;
    }
    if b.is_empty() {
        return a;
    }
    if !overlap(&a, &b) {
        let mut a = a;
        a.extend(b);
        return a;
    }
    let mut a = Node::new(a);
    let mut b = Node::new(b);
    a.clip_to(&b);
    b.clip_to(&a);
    b.invert();
    b.clip_to(&a);
    b.invert();
    a.build(b.into_polygons());
    a.into_polygons()
}

fn subtract(a: Vec<Poly>, b: Vec<Poly>) -> Vec<Poly> {
    if a.is_empty() || b.is_empty() || !overlap(&a, &b) {
        return a;
    }
    let mut a = Node::new(a);
    let mut b = Node::new(b);
    a.invert();
    a.clip_to(&b);
    b.clip_to(&a);
    b.invert();
    b.clip_to(&a);
    b.invert();
    a.build(b.into_polygons());
    a.invert();
    a.into_polygons()
}

fn intersect(a: Vec<Poly>, b: Vec<Poly>) -> Vec<Poly> {
    if a.is_empty() || b.is_empty() || !overlap(&a, &b) {
        return Vec::new();
    }
    let mut a = Node::new(a);
    let mut b = Node::new(b);
    a.invert();
    b.clip_to(&a);
    b.invert();
    a.clip_to(&b);
    b.clip_to(&a);
    a.build(b.into_polygons());
    a.invert();
    a.into_polygons()
}

/// Polygons for the BSP. A polygon whose corners leave its plane is split into triangles:
/// a non-planar splitter would cut itself again and again (endless recursion).
pub fn from_geo(g: &Geo) -> Vec<Poly> {
    let mut out = vec![];
    for p in g.prims.iter().filter(|p| p.closed && p.verts.len() >= 3) {
        let verts: Vec<DVec3> = p.verts.iter().map(|&v| g.points[v as usize].as_dvec3()).collect();
        let Some(poly) = Poly::new(verts.clone(), p.color) else { continue };
        let planar = verts.iter().all(|v| (poly.plane.n.dot(*v) - poly.plane.w).abs() < EPS * 0.1);
        if planar {
            out.push(poly);
        } else {
            for i in 1..verts.len() - 1 {
                if let Some(t) = Poly::new(vec![verts[0], verts[i], verts[i + 1]], p.color) {
                    out.push(t);
                }
            }
        }
    }
    out
}

/// Back to geometry: weld coincident corners, then split edges at T-junctions.
pub fn to_geo(polys: &[Poly]) -> Geo {
    let mut g = Geo::default();
    for p in polys {
        let verts = p.verts.iter().map(|v| g.add_point(v.as_vec3())).collect();
        g.add_poly(verts);
        g.prims.last_mut().unwrap().color = p.color;
    }
    let diag = g.bounds().map(|(a, b)| (b - a).length()).unwrap_or(1.0).max(1e-6);
    g.fuse(diag * 1e-6);
    fix_t_junctions(&mut g, diag * 1e-5);
    g
}

/// Inserts points that lie on the inside of a polygon edge into that edge, so that
/// neighbouring polygons share every vertex (needed for a watertight mesh).
pub fn fix_t_junctions(g: &mut Geo, eps: f32) {
    let Some((mn, mx)) = g.bounds() else { return };
    let cell = ((mx - mn).length() / 48.0).max(eps * 4.0);
    let key = |p: Vec3| (((p.x - mn.x) / cell) as i32, ((p.y - mn.y) / cell) as i32, ((p.z - mn.z) / cell) as i32);
    let mut grid: HashMap<(i32, i32, i32), Vec<u32>> = HashMap::new();
    for (i, p) in g.points.iter().enumerate() {
        grid.entry(key(*p)).or_default().push(i as u32);
    }
    let pts = &g.points;
    for prim in g.prims.iter_mut().filter(|p| p.closed) {
        let k = prim.verts.len();
        let mut out = Vec::with_capacity(k);
        for i in 0..k {
            let (a, b) = (prim.verts[i], prim.verts[(i + 1) % k]);
            out.push(a);
            let (pa, pb) = (pts[a as usize], pts[b as usize]);
            let d = pb - pa;
            let len2 = d.length_squared();
            if len2 < eps * eps {
                continue;
            }
            let (lo, hi) = (key(pa.min(pb) - Vec3::splat(eps)), key(pa.max(pb) + Vec3::splat(eps)));
            let mut on: Vec<(f32, u32)> = vec![];
            for x in lo.0..=hi.0 {
                for y in lo.1..=hi.1 {
                    for z in lo.2..=hi.2 {
                        let Some(list) = grid.get(&(x, y, z)) else { continue };
                        for &c in list {
                            if c == a || c == b {
                                continue;
                            }
                            let pc = pts[c as usize];
                            let t = (pc - pa).dot(d) / len2;
                            if t <= 1e-4 || t >= 1.0 - 1e-4 {
                                continue;
                            }
                            if (pa + d * t).distance(pc) < eps {
                                on.push((t, c));
                            }
                        }
                    }
                }
            }
            on.sort_by(|x, y| x.0.total_cmp(&y.0));
            on.dedup_by_key(|x| x.1);
            out.extend(on.into_iter().map(|(_, c)| c));
        }
        prim.verts = out;
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BoolOp {
    Union,
    Subtract,
    Intersect,
}

/// A op B. BSP recursion can get deep, so it runs on a thread with a big stack.
pub fn boolean(a: &Geo, b: &Geo, op: BoolOp) -> Result<Geo, String> {
    let (pa, pb) = (from_geo(a), from_geo(b));
    let polys = std::thread::Builder::new()
        .name("csg".into())
        .stack_size(256 << 20)
        .spawn(move || match op {
            BoolOp::Union => union(pa, pb),
            BoolOp::Subtract => subtract(pa, pb),
            BoolOp::Intersect => intersect(pa, pb),
        })
        .map_err(|e| format!("could not start the boolean: {e}"))?
        .join()
        .map_err(|_| "the boolean failed on this geometry".to_string())?;
    Ok(to_geo(&polys))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prims::{make_box, make_sphere};

    fn cube(x: f32) -> Geo {
        make_box(Vec3::splat(2.0), Vec3::new(x, 0.0, 0.0), 1)
    }

    #[test]
    fn overlapping_cubes() {
        let (a, b) = (cube(0.0), cube(1.0));
        let u = boolean(&a, &b, BoolOp::Union).unwrap();
        assert!((u.volume() - 12.0).abs() < 1e-3, "union {}", u.volume());
        let s = boolean(&a, &b, BoolOp::Subtract).unwrap();
        assert!((s.volume() - 4.0).abs() < 1e-3, "subtract {}", s.volume());
        let i = boolean(&a, &b, BoolOp::Intersect).unwrap();
        assert!((i.volume() - 4.0).abs() < 1e-3, "intersect {}", i.volume());
        for g in [&u, &s, &i] {
            assert!(g.is_closed_manifold(), "boolean result must be watertight");
        }
    }

    #[test]
    fn drilling_a_hole_through_a_box() {
        let plate = make_box(Vec3::new(4.0, 1.0, 4.0), Vec3::ZERO, 1);
        let drill = crate::prims::make_tube(0.5, 0.5, 3.0, Vec3::ZERO, 32, 1, true);
        let r = boolean(&plate, &drill, BoolOp::Subtract).unwrap();
        let hole = std::f32::consts::PI * 0.25 * 1.0;
        assert!((r.volume() - (16.0 - hole * 0.995)).abs() < 0.05, "{}", r.volume());
        assert!(r.is_closed_manifold());
    }

    #[test]
    fn disjoint_and_empty_inputs() {
        let (a, far) = (cube(0.0), cube(10.0));
        assert!((boolean(&a, &far, BoolOp::Union).unwrap().volume() - 16.0).abs() < 1e-3);
        assert!(boolean(&a, &far, BoolOp::Intersect).unwrap().prims.is_empty());
        assert!((boolean(&a, &Geo::default(), BoolOp::Subtract).unwrap().volume() - 8.0).abs() < 1e-3);
        let s = make_sphere(1.2, Vec3::ZERO, 12, 16);
        assert!(boolean(&a, &s, BoolOp::Subtract).unwrap().volume() < 8.0);
    }

    #[test]
    fn non_planar_input_does_not_recurse_forever() {
        // a rounded bevel has curved (non-planar) corner patches
        let rounded = crate::shape_ops::poly_bevel(&cube(0.0), 0.3, 4).unwrap();
        let r = boolean(&rounded, &cube(1.5), BoolOp::Subtract).unwrap();
        assert!(r.volume() > 0.0 && r.volume() < rounded.volume());
        assert!(r.is_closed_manifold());
    }

    #[test]
    fn t_junctions_are_split() {
        // a 2x1 strip: the big quad's top edge has the middle point of two small quads
        let mut g = Geo::default();
        let p: Vec<u32> = [[0.0, 0.0], [2.0, 0.0], [2.0, 1.0], [1.0, 1.0], [0.0, 1.0], [0.0, 2.0], [1.0, 2.0], [2.0, 2.0]]
            .iter()
            .map(|[x, y]| g.add_point(Vec3::new(*x, *y, 0.0)))
            .collect();
        g.add_poly(vec![p[0], p[1], p[2], p[4]]);
        fix_t_junctions(&mut g, 1e-4);
        assert_eq!(g.prims[0].verts, vec![p[0], p[1], p[2], p[3], p[4]]);
    }
}
