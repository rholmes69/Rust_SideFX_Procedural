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

/// Keeps the part of a convex polyhedron (outward-wound faces) where `n·x <= w`, closing the
/// cut with a cap facing +n. Returns the faces unchanged when the plane misses them.
fn clip_convex(faces: Vec<Vec<DVec3>>, n: DVec3, w: f64, eps: f64) -> Vec<Vec<DVec3>> {
    if faces.iter().flatten().all(|v| n.dot(*v) - w <= eps) {
        return faces;
    }
    let mut out = Vec::with_capacity(faces.len() + 1);
    let mut cut: Vec<DVec3> = vec![];
    for f in faces {
        let d: Vec<f64> = f.iter().map(|v| n.dot(*v) - w).collect();
        let mut kept = vec![];
        for i in 0..f.len() {
            let j = (i + 1) % f.len();
            let (a, b, da, db) = (f[i], f[j], d[i], d[j]);
            if da <= eps {
                kept.push(a);
                if da.abs() <= eps {
                    cut.push(a);
                }
            }
            if (da < -eps && db > eps) || (da > eps && db < -eps) {
                let p = a + (b - a) * (da / (da - db));
                kept.push(p);
                cut.push(p);
            }
        }
        if kept.len() >= 3 {
            out.push(kept);
        }
    }
    // the cap: unique cut points sorted around their centre, wound to face +n
    let mut pts: Vec<DVec3> = vec![];
    for p in cut {
        if !pts.iter().any(|q| q.distance_squared(p) <= eps * eps * 4.0) {
            pts.push(p);
        }
    }
    if pts.len() >= 3 {
        let c = pts.iter().copied().sum::<DVec3>() / pts.len() as f64;
        let u = n.any_orthonormal_vector();
        let v = n.cross(u);
        pts.sort_by(|a, b| {
            let (pa, pb) = (*a - c, *b - c);
            pa.dot(v).atan2(pa.dot(u)).total_cmp(&pb.dot(v).atan2(pb.dot(u)))
        });
        out.push(pts);
    }
    out
}

/// The six outward-wound faces of an axis-aligned box.
fn box_faces(mn: DVec3, mx: DVec3) -> Vec<Vec<DVec3>> {
    let c = |x: bool, y: bool, z: bool| DVec3::new(if x { mx.x } else { mn.x }, if y { mx.y } else { mn.y }, if z { mx.z } else { mn.z });
    let (f, t) = (false, true);
    vec![
        vec![c(t, f, f), c(t, t, f), c(t, t, t), c(t, f, t)], // +x
        vec![c(f, f, f), c(f, f, t), c(f, t, t), c(f, t, f)], // -x
        vec![c(f, t, f), c(f, t, t), c(t, t, t), c(t, t, f)], // +y
        vec![c(f, f, f), c(t, f, f), c(t, f, t), c(f, f, t)], // -y
        vec![c(f, f, t), c(t, f, t), c(t, t, t), c(f, t, t)], // +z
        vec![c(f, f, f), c(f, t, f), c(t, t, f), c(t, f, f)], // -z
    ]
}

/// Breaks a closed mesh into Voronoi pieces around `sites`: every piece is the part of the
/// mesh closer to its site than to any other. Outside faces keep their colour, the new
/// inside faces get `inner`. Each point gets `piece` (the piece number) and `center` (the
/// piece's centre), so later nodes can move whole pieces.
pub fn voronoi_fracture(g: &Geo, sites: &[Vec3], inner: [f32; 3]) -> Result<Geo, String> {
    let Some((mn, mx)) = g.bounds() else { return Ok(Geo::default()) };
    if sites.is_empty() {
        return Ok(g.clone());
    }
    let src = from_geo(g);
    if src.is_empty() {
        return Err("Voronoi Fracture needs closed polygons (a solid) to break".into());
    }
    let (mn, mx) = (mn.as_dvec3(), mx.as_dvec3());
    let pad = (mx - mn).length().max(1e-3) * 0.05;
    let (bmn, bmx) = (mn - DVec3::splat(pad), mx + DVec3::splat(pad));
    let eps = (bmx - bmn).length() * 1e-9;
    // repeated sites would make empty cells: keep the first of each
    let mut uniq: Vec<DVec3> = vec![];
    for s in sites.iter().map(|s| s.as_dvec3()) {
        if !uniq.iter().any(|q| q.distance_squared(s) < 1e-12) {
            uniq.push(s);
        }
    }
    let pieces = std::thread::Builder::new()
        .name("fracture".into())
        .stack_size(256 << 20)
        .spawn(move || {
            let mut pieces = vec![];
            for (i, &s) in uniq.iter().enumerate() {
                let mut cell = box_faces(bmn, bmx);
                // nearest sites first: they shrink the cell fastest, so later planes are skipped
                let mut others: Vec<DVec3> = uniq.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, q)| *q).collect();
                others.sort_by(|a, b| a.distance_squared(s).total_cmp(&b.distance_squared(s)));
                for q in others {
                    let n = (q - s).normalize();
                    cell = clip_convex(cell, n, n.dot((s + q) * 0.5), eps);
                    if cell.len() < 4 {
                        break;
                    }
                }
                let cell: Vec<Poly> = cell.into_iter().filter_map(|f| Poly::new(f, inner)).collect();
                if cell.len() < 4 {
                    continue;
                }
                let polys = intersect(src.clone(), cell);
                if !polys.is_empty() {
                    pieces.push(polys);
                }
            }
            pieces
        })
        .map_err(|e| format!("could not start the fracture: {e}"))?
        .join()
        .map_err(|_| "the fracture failed on this geometry".to_string())?;
    let mut out = Geo::default();
    for (k, polys) in pieces.iter().enumerate() {
        let mut piece = to_geo(polys);
        let n = piece.points.len();
        if n == 0 {
            continue;
        }
        let center = piece.points.iter().copied().sum::<Vec3>() / n as f32;
        piece.set_attr("piece", crate::geo::AttrData::Float(vec![k as f32; n]))?;
        piece.set_attr("center", crate::geo::AttrData::Vec3(vec![center; n]))?;
        out.merge(&piece);
    }
    Ok(out)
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

    /// Splits a fractured geo back into its pieces by the `piece` attribute.
    fn pieces_of(g: &Geo) -> Vec<Geo> {
        let ids = match &g.attrs["piece"] {
            crate::geo::AttrData::Float(v) => v.clone(),
            _ => panic!("piece is a float"),
        };
        let n = ids.iter().fold(0.0f32, |a, b| a.max(*b)) as usize + 1;
        (0..n)
            .map(|k| {
                let mut p = Geo::default();
                let mut map = HashMap::new();
                for prim in g.prims.iter().filter(|pr| ids[pr.verts[0] as usize] as usize == k) {
                    let verts = prim.verts.iter().map(|v| *map.entry(*v).or_insert_with(|| p.add_point(g.points[*v as usize]))).collect();
                    p.add_poly(verts);
                    p.prims.last_mut().unwrap().color = prim.color;
                }
                p
            })
            .collect()
    }

    #[test]
    fn voronoi_pieces_fill_the_solid_exactly() {
        let slab = make_box(Vec3::new(4.0, 0.5, 3.0), Vec3::ZERO, 1);
        let mut rng = crate::geo::Rng::new(5);
        let sites: Vec<Vec3> = (0..12).map(|_| Vec3::new(rng.f32() * 4.0 - 2.0, rng.f32() * 0.5 - 0.25, rng.f32() * 3.0 - 1.5)).collect();
        let red = [0.9, 0.1, 0.1];
        let f = voronoi_fracture(&slab, &sites, red).unwrap();
        assert!(f.attrs_consistent());
        let pieces = pieces_of(&f);
        assert_eq!(pieces.len(), 12, "every site inside the slab makes one piece");
        let mut total = 0.0;
        for p in &pieces {
            assert!(p.is_closed_manifold(), "each piece is a closed solid");
            assert!(p.volume() > 0.0, "and faces outward");
            total += p.volume();
        }
        assert!((total - slab.volume()).abs() < 1e-3 * slab.volume(), "pieces add up: {total} vs {}", slab.volume());
        // the new inside faces get the inner colour, the old outside keeps its own
        assert!(f.prims.iter().any(|p| p.color == red));
        assert!(f.prims.iter().any(|p| p.color == crate::geo::DEFAULT_COLOR));
        // centre is the same for every point of a piece and lies inside the slab's bounds
        let c = &f.attrs["center"];
        assert!(c.is_vector() && c.vec3(0).x.abs() <= 2.0);
    }

    #[test]
    fn voronoi_fracture_handles_holes_and_curved_solids() {
        let plate = boolean(&make_box(Vec3::new(4.0, 0.4, 4.0), Vec3::ZERO, 1), &crate::prims::make_tube(1.0, 1.0, 2.0, Vec3::ZERO, 24, 1, true), BoolOp::Subtract).unwrap();
        let sites = [Vec3::new(-1.5, 0.0, -1.5), Vec3::new(1.5, 0.0, -1.5), Vec3::new(-1.5, 0.0, 1.5), Vec3::new(1.5, 0.0, 1.5), Vec3::ZERO];
        let f = voronoi_fracture(&plate, &sites, [0.5; 3]).unwrap();
        let pieces = pieces_of(&f);
        assert_eq!(pieces.len(), 5, "the centre cell reaches past the hole, so it keeps a ring of plate");
        assert!(pieces.iter().all(|p| p.volume() > 0.0));
        let total: f32 = pieces.iter().map(|p| p.volume()).sum();
        assert!((total - plate.volume()).abs() < 2e-3 * plate.volume(), "{total} vs {}", plate.volume());
        assert!(pieces.iter().all(|p| p.is_closed_manifold()));

        let ball = make_sphere(1.0, Vec3::ZERO, 12, 16);
        let f = voronoi_fracture(&ball, &[Vec3::new(-0.3, 0.0, 0.0), Vec3::new(0.4, 0.1, 0.0), Vec3::new(0.0, -0.2, 0.5)], [0.5; 3]).unwrap();
        let total: f32 = pieces_of(&f).iter().map(|p| p.volume()).sum();
        assert!((total - ball.volume()).abs() < 2e-3 * ball.volume());
        // no sites: unchanged; open geometry: a clear error
        assert_eq!(voronoi_fracture(&ball, &[], [0.5; 3]).unwrap().prims.len(), ball.prims.len());
        let grid = crate::prims::make_grid(1.0, 1.0, Vec3::ZERO, 2, 2);
        let mut open = grid.clone();
        open.prims.iter_mut().for_each(|p| p.closed = false);
        assert!(voronoi_fracture(&open, &[Vec3::ZERO], [0.5; 3]).is_err());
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
